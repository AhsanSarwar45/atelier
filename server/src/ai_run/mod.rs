//! Short AI runs (docs/designs/sift.md, "AI run service"): one prompt to
//! one of the providers, with no chat, and one answer back.
//!
//! Dropping the future [`run`] returns cancels the run: its processes end and
//! its record says `cancelled`.

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio::sync::oneshot;

use crate::db::Database;
use crate::provider_cli::failure::Kind;
use crate::provider_cli::one_shot::{Asked, Heard, OneShot};
use crate::provider_cli::{self, Account, CliAdapter, ProviderId, Run, Support};
use crate::workbench::{profiles, repository_trust, usage_stop};

mod places;
mod process;
pub(crate) mod records;
mod schema;
#[cfg(test)]
mod tests;

pub use records::{mark_interrupted, records};

/// How many runs one account has at once. Others wait for a place, and those
/// the user is waiting for go first.
pub const MOST_AT_ONCE: usize = 8;

/// What a run is asked, and which agent it runs on.
#[derive(Clone, Debug)]
pub struct Request {
    /// The feature that asks, as its record names it: `commit-message`.
    pub feature: &'static str,
    /// The provider's name; the first installed when unset.
    pub provider: Option<String>,
    /// The account; the computer's own when unset.
    pub profile: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Replaces the provider's own system prompt. The account's instructions,
    /// hooks and servers are then left out too.
    pub system: Option<String>,
    pub prompt: String,
    pub images: Vec<Image>,
    /// The JSON Schema the answer must match.
    pub schema: Option<Value>,
    pub tools: Tools,
    pub time_limit: Duration,
    /// The user is waiting for the answer.
    pub waited_for: bool,
    /// When memory runs out, the system ends this run before Atelier.
    pub first_to_stop: bool,
}

impl Request {
    /// `prompt` for `feature`, with no tools, on the first installed agent.
    pub fn new(feature: &'static str, prompt: impl Into<String>) -> Self {
        Self {
            feature,
            provider: None,
            profile: None,
            model: None,
            effort: None,
            system: None,
            prompt: prompt.into(),
            images: Vec::new(),
            schema: None,
            tools: Tools::None,
            time_limit: Duration::from_secs(120),
            waited_for: false,
            first_to_stop: false,
        }
    }

    /// The account asked for; `None` for the computer's own.
    fn profile(&self) -> Option<&str> {
        self.profile.as_deref().filter(|profile| !profile.is_empty())
    }
}

#[derive(Clone, Debug)]
pub struct Image {
    /// `image/jpeg`, `image/png`, `image/webp` or `image/gif`.
    pub media_type: String,
    pub bytes: Vec<u8>,
}

/// What a run may use besides its prompt.
#[derive(Clone, Debug)]
pub enum Tools {
    None,
    /// Web search and reading web pages.
    Web,
    /// One of Atelier's own MCP servers.
    Server { name: String, url: String, token: String },
}

#[derive(Clone, Debug)]
pub struct Reply {
    pub provider: String,
    pub text: String,
    /// The answer, checked against the request's schema.
    pub answer: Option<Value>,
    /// The web pages the run found or read.
    pub sources: Vec<Source>,
    pub tokens: Option<Tokens>,
    /// In dollars; `None` when the provider does not state it.
    pub cost: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub title: Option<String>,
    pub url: String,
    /// The run read the page itself, and did not only see it among the results
    /// of a search.
    pub opened: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
}

#[derive(Clone, Debug)]
pub struct Failure {
    pub kind: FailureKind,
    /// The reason, for the user.
    pub message: String,
    /// When a usage limit resets, in the provider's words.
    pub resets: Option<String>,
}

impl Failure {
    fn new(kind: FailureKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), resets: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    UsageLimit,
    /// The account is at the stop level the user set for it.
    StopLevel,
    SignedOut,
    ModelUnavailable,
    Offline,
    TimedOut,
    WrongFormat,
    Refused,
    /// The agent is not installed, or cannot do what was asked.
    Unavailable,
    /// Something else ended its process, such as the system when memory ran out.
    Stopped,
    Failed,
}

/// A run as Atelier's database keeps it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub feature: String,
    pub provider: String,
    /// The account: a profile, or `system` for the computer's own.
    pub account: String,
    /// `None` when none was chosen and the provider did not name the one it used.
    pub model: Option<String>,
    /// `running`, `done`, `cancelled`, or what it failed on: `usage-limit`,
    /// `stop-level`, `signed-out`, `model-unavailable`, `offline`,
    /// `timed-out`, `wrong-format`, `refused`, `stopped`, `failed`.
    pub outcome: String,
    pub tokens: Option<Tokens>,
    pub cost: Option<f64>,
}

/// How the name of a run's folder begins.
pub const FOLDER: &str = "atelier-ai-run-";

/// The account `request` runs on, for its provider.
fn account(provider: &str, request: &Request) -> Result<(profiles::Profiles, Account), Failure> {
    let unavailable = |why: String| Failure::new(FailureKind::Unavailable, why);
    let accounts = profiles::ambient().ok_or_else(|| unavailable("The folder that holds the accounts could not be found.".into()))?;
    let account = accounts.account(provider, request.profile()).map_err(unavailable)?;
    if let Some(refused) = usage_stop::refusal(provider, request.profile()) {
        return Err(Failure::new(FailureKind::StopLevel, refused));
    }
    Ok((accounts, account))
}

/// The provider that would answer `request`, or why it cannot start.
pub fn answers(request: &Request) -> Result<&'static str, Failure> {
    let provider = chosen(request)?.cli.about().id;
    account(provider, request).map(|_| provider)
}

/// What is heard of a run. The conversation it leaves with its provider is
/// removed when this is dropped, however the run ended.
struct Listening {
    once: &'static dyn OneShot,
    account: Account,
    heard: Heard,
    /// Ends once the program has ended.
    gone: oneshot::Receiver<()>,
}

impl Listening {
    fn new(once: &'static dyn OneShot, account: Account) -> (Self, oneshot::Sender<()>) {
        let (ended, gone) = oneshot::channel();
        (Self { once, account, heard: Heard::default(), gone }, ended)
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        let Some(conversation) = self.heard.conversation.take() else { return };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        let (once, account) = (self.once, self.account.clone());
        let gone = std::mem::replace(&mut self.gone, oneshot::channel().1);
        runtime.spawn(async move {
            let _ = gone.await;
            once.forget(account, conversation).await;
        });
    }
}

/// Run `request` and keep its record in `records`.
///
/// The time limit starts with the program, not while the run waits for a
/// place on its account. A run that never starts leaves no record.
pub async fn run(records: Option<Arc<Database>>, request: Request) -> Result<Reply, Failure> {
    let chosen = chosen(&request)?;
    let provider = chosen.cli.about().id;
    let profile = request.profile();
    account(provider, &request)?;
    let unavailable = |why: String| Failure::new(FailureKind::Unavailable, why);
    provider_cli::fetch(chosen.cli).await.map_err(unavailable)?;
    let key = usage_stop::account_key(provider, profile);
    let _place = places::take(&key, request.waited_for).await;
    let (accounts, runs_as) = account(provider, &request)?;

    let failed = |error: std::io::Error| Failure::new(FailureKind::Failed, format!("The agent could not be started: {error}"));
    // An empty folder, so the agent reads no project's instructions, and one
    // no other user of the computer can look into: it holds the prompt.
    let mut folder = tempfile::Builder::new();
    #[cfg(unix)]
    folder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let folder = folder.prefix(FOLDER).tempdir().map_err(failed)?;
    repository_trust::free_of_code(chosen.cli, folder.path()).map_err(|refused| Failure::new(FailureKind::Failed, refused))?;
    let home = accounts.chat_dir(provider, profile);
    let mut prompted = Run::new(chosen.cli).map_err(unavailable)?;
    let input = chosen.once.prepare(&mut prompted, &Asked { request: &request, folder: folder.path(), account: &home }).map_err(failed)?;
    let ready = prompted.on(&runs_as).await.map_err(|refusal| {
        Failure::new(if refusal.sign_in { FailureKind::SignedOut } else { FailureKind::Unavailable }, refusal.message)
    })?;
    let mut command = ready.command(crate::launch::Purpose::Tool);
    command.current_dir(folder.path());

    let named = profile.unwrap_or(profiles::SYSTEM);
    if request.first_to_stop {
        crate::launch::first_to_stop(&mut command);
    }
    let record = records::Open::new(records, &request, provider, named);
    let (mut listening, ended) = Listening::new(chosen.once, runs_as);
    let ended = tokio::select! {
        ended = process::talk(command, input, chosen.once, request.time_limit, &mut listening.heard, ended) => ended,
        refused = usage_stop::until_stopped(key) => Err(Failure::new(FailureKind::StopLevel, refused)),
    };
    let conversation = listening.heard.conversation.take();
    let heard = std::mem::replace(&mut listening.heard, Heard { conversation, ..Heard::default() });
    drop(listening);
    let (model, tokens, cost) = (heard.model.clone(), heard.tokens, heard.cost);
    let reply = ended.and_then(|status| reply(provider, &request, heard, status));
    record.close(records::End { failed: reply.as_ref().err().map(|failure| failure.kind), model, tokens, cost });
    reply
}

/// The provider that answers a run.
struct Chosen {
    cli: &'static dyn CliAdapter,
    once: &'static dyn OneShot,
}

/// The provider named, or else the first installed one that can do what is asked.
fn chosen(request: &Request) -> Result<Chosen, Failure> {
    let unavailable = |message: String| Failure::new(FailureKind::Unavailable, message);
    let Some(named) = request.provider.as_deref() else {
        return provider_cli::all().iter().copied()
            .find_map(|cli| {
                let once = cli.one_shot().yes().filter(|once| once.supports().missing(request).is_none())?;
                provider_cli::installed_at(cli).map(|_| Chosen { cli, once })
            })
            .ok_or_else(|| unavailable("No agent that can do this is installed.".into()));
    };
    let cli = provider_cli::find(&ProviderId::stored(named)).map_err(|unknown| unavailable(unknown.to_string()))?;
    let once = match cli.one_shot() {
        Support::Yes(once) => once,
        Support::No(why) => return Err(unavailable(format!("{why} Choose another agent."))),
    };
    if let Some(what) = once.supports().missing(request) {
        return Err(unavailable(format!("{} cannot {what} without a chat. Choose another agent.", cli.about().name)));
    }
    provider_cli::can_run(cli).map_err(unavailable)?;
    Ok(Chosen { cli, once })
}

/// What the run answered, or why it did not.
fn reply(provider: &str, request: &Request, heard: Heard, status: process::Status) -> Result<Reply, Failure> {
    if let Some(failed) = heard.failed {
        return Err(told(provider, failed.kind, &failed.message));
    }
    if status.killed {
        return Err(Failure::new(FailureKind::Stopped, "The agent's process was ended from outside."));
    }
    if !status.success {
        return Err(told(provider, None, &status.errors));
    }
    let wrong = |why: String| Failure::new(FailureKind::WrongFormat, format!("The answer has the wrong format: {why}."));
    let answer = match &request.schema {
        None => None,
        Some(schema) => {
            let answer = match heard.answer {
                Some(answer) => answer,
                None => serde_json::from_str(heard.text.trim()).map_err(|_| wrong("it is not JSON".into()))?,
            };
            schema::check(schema, &answer).map_err(wrong)?;
            Some(answer)
        }
    };
    Ok(Reply {
        provider: provider.to_string(),
        text: heard.text,
        answer,
        sources: heard.sources,
        tokens: heard.tokens,
        cost: heard.cost,
    })
}

/// A failure from the provider's own words.
fn told(provider: &str, kind: Option<FailureKind>, message: &str) -> Failure {
    let read = provider_cli::reader_of(provider).failure(message.trim());
    let message = read.as_ref().map_or(message, |read| &read.text).trim();
    let kind = kind.unwrap_or(match read.as_ref().map(|read| read.kind) {
        Some(Kind::Limit | Kind::Balance | Kind::RateLimit) => FailureKind::UsageLimit,
        Some(Kind::SignIn) => FailureKind::SignedOut,
        Some(Kind::ModelUnavailable) => FailureKind::ModelUnavailable,
        Some(Kind::Network | Kind::Overloaded) => FailureKind::Offline,
        _ => FailureKind::Failed,
    });
    let name = provider_cli::name_of(provider);
    let said: String = message.chars().take(2_000).collect();
    Failure {
        kind,
        message: match kind {
            // Its own words can name a command of its terminal, or nothing to do.
            FailureKind::SignedOut if said.is_empty() => format!("{name} is signed out. Sign in to it again."),
            FailureKind::SignedOut => format!("{}. Sign in to {name} again.", said.trim_end_matches('.')),
            _ if said.is_empty() => format!("{name} stopped without an answer."),
            _ => said,
        },
        resets: read.filter(|_| kind == FailureKind::UsageLimit).and_then(|read| read.resets).map(|resets| resets.time()),
    }
}

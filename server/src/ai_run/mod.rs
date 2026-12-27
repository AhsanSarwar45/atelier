//! Short AI runs (docs/designs/sift.md, "AI run service"): one prompt to
//! one of the providers, with no chat, and one answer back.
//!
//! Dropping the future [`run`] returns cancels the run: its processes end and
//! its record says `cancelled`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::db::Database;
use crate::provider_cli::one_shot::{Asked, Heard, OneShot};
use crate::provider_cli::{self, CliAdapter};
use crate::workbench::{profiles, sdk_error_text, usage_stop};

mod places;
mod process;
pub(crate) mod records;
mod schema;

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

/// Run `request` and keep its record in `records`.
///
/// The time limit starts with the program, not while the run waits for a
/// place on its account. A run that never starts leaves no record.
pub async fn run(records: Option<Arc<Database>>, request: Request) -> Result<Reply, Failure> {
    let chosen = chosen(&request)?;
    let provider = chosen.cli.provider();
    let profile = request.profile.as_deref();
    let stopped = || match usage_stop::refusal(provider, profile) {
        Some(refused) => Err(Failure::new(FailureKind::StopLevel, refused)),
        None => Ok(()),
    };
    stopped()?;
    let account = usage_stop::account_key(provider, profile);
    let _place = places::take(&account, request.waited_for).await;
    stopped()?;

    let failed = |error: std::io::Error| Failure::new(FailureKind::Failed, format!("The agent could not be started: {error}"));
    // An empty folder, so the agent reads no project's instructions, and one
    // no other user of the computer can look into: it holds the prompt.
    let mut folder = tempfile::Builder::new();
    #[cfg(unix)]
    folder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let folder = folder.prefix("atelier-ai-run-").tempdir().map_err(failed)?;
    let system = profiles::system_dir(provider).unwrap_or_default();
    let home = profiles::chat_dir(provider, profile, &system);
    let mut command = crate::launch::command(crate::launch::Purpose::Tool, &chosen.program);
    command.current_dir(folder.path());
    if let Some(variable) = profiles::variable(provider).filter(|_| !home.as_os_str().is_empty()) {
        command.env(variable, &home);
    }
    let input = chosen.once.prepare(&mut command, &Asked { request: &request, folder: folder.path(), account: &home }).map_err(failed)?;

    let named = profile.filter(|profile| !profile.is_empty()).unwrap_or(profiles::SYSTEM);
    if request.first_to_stop {
        crate::launch::first_to_stop(&mut command);
    }
    let record = records::Open::new(records, &request, provider, named);
    let (heard, ended) = tokio::select! {
        ended = process::talk(command, input, chosen.once, request.time_limit) => ended,
        refused = usage_stop::until_stopped(account) => (Heard::default(), Err(Failure::new(FailureKind::StopLevel, refused))),
    };
    let (model, tokens, cost) = (heard.model.clone(), heard.tokens, heard.cost);
    let reply = ended.and_then(|status| reply(provider, &request, heard, status));
    record.close(records::End { failed: reply.as_ref().err().map(|failure| failure.kind), model, tokens, cost });
    reply
}

/// The provider that answers a run, and its program.
struct Chosen {
    cli: &'static dyn CliAdapter,
    once: &'static dyn OneShot,
    program: PathBuf,
}

/// The provider named, or else the first installed one that can do what is asked.
fn chosen(request: &Request) -> Result<Chosen, Failure> {
    let unavailable = |message: String| Failure::new(FailureKind::Unavailable, message);
    let found = |cli: &'static dyn CliAdapter, once| Some(Chosen { cli, once, program: crate::routes::find_tool(cli.provider(), &[])? });
    let Some(named) = request.provider.as_deref() else {
        return provider_cli::ADAPTERS.iter().copied()
            .find_map(|cli| cli.one_shot().filter(|once| once.supports().missing(request).is_none()).and_then(|once| found(cli, once)))
            .ok_or_else(|| unavailable("No agent that can do this is installed.".into()));
    };
    let Some((cli, once)) = provider_cli::find(named).and_then(|cli| Some((cli, cli.one_shot()?))) else {
        return Err(unavailable(format!("{named} cannot answer without a chat. Choose another agent.")));
    };
    if let Some(what) = once.supports().missing(request) {
        return Err(unavailable(format!("{named} cannot {what} without a chat. Choose another agent.")));
    }
    found(cli, once).ok_or_else(|| unavailable(format!("{named} is not installed.")))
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
    let message = message.trim();
    let signal = sdk_error_text::condition(provider, message);
    let named = signal.as_ref().and_then(|signal| signal["kind"].as_str());
    let kind = kind.unwrap_or(match named {
        Some("usage_limit" | "rate_limit") => FailureKind::UsageLimit,
        Some("authentication") => FailureKind::SignedOut,
        Some("model_unavailable") => FailureKind::ModelUnavailable,
        Some("network" | "service_unavailable") => FailureKind::Offline,
        _ => FailureKind::Failed,
    });
    Failure {
        kind,
        message: if message.is_empty() { format!("{provider} stopped without an answer.") } else { message.chars().take(2_000).collect() },
        resets: (kind == FailureKind::UsageLimit).then(|| sdk_error_text::reset_time(provider, message)).flatten(),
    }
}

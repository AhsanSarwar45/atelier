//! Antigravity CLI. It speaks ACP itself, so the user's own program is the
//! agent. An account is a Gemini folder, `~/.gemini` for the user's own.

mod calls;
mod context;
mod conversations;
mod driving;
mod failure;
mod files;
mod local;
mod maintenance;
mod marketplaces;
mod mcp;
mod mcp_signin;
mod models;
mod once;
mod plugins;
mod project_code;
mod reader;
mod reading;
#[cfg(test)]
mod recorded;
mod records;
mod releases;
mod replay;
mod rules;
mod settings;
mod signin;
mod spend;
mod summaries;
mod terminal;
mod transcript;
mod usage;
mod words;
mod workflows;

use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use serde_json::{json, Value};

use crate::provider_cli::about::{About, Asks, Badge, Mode, ModeBy, Modes, Program, Ran, Said};
use crate::provider_cli::account::{Account, Run};
use crate::provider_cli::capabilities::{Accounts, AgentFiles, AlwaysAllow, Apis, ContextBreakdown, Controls, Defaults, Maintenance, PlanByMessage, Plugins, Records, Releases, Settings, SignIn, SignOut, Steer, StopSubagent, TerminalChats, Usage, Who};
use crate::provider_cli::guidance::Guidance;
use crate::provider_cli::lines::{reread, Message};
use crate::provider_cli::launch::{AgentProcess, Ask, Bundled, Launch};
use crate::provider_cli::managed::Managed;
use crate::provider_cli::mcp::{Mcp, Served};
use crate::provider_cli::models::Models;
use crate::provider_cli::one_shot::OneShot;
use crate::provider_cli::project_code::ProjectCode;
use crate::provider_cli::reader::Reader;
use crate::provider_cli::support::Support;
use crate::provider_cli::{Availability, CliAdapter, Failure};

pub struct Antigravity;

static ABOUT: About = About {
    id: "antigravity",
    name: "Gemini",
    spoken: "Gemini",
    cli_name: "Antigravity CLI",
    program: Some(Program { name: "agy", variable: "AGY_PATH", ran: RAN, env: &[NO_UPDATE] }),
    install_page: "https://antigravity.google/docs/getting-started/?tab=cli",
    icon: include_str!("icon.svg"),
    hue: 220,
    aliases: &["google", "gemini"],
    badge: Badge::Name,
};

const RAN: Ran = Ran {
    kind: "run",
    says: &[
        Said { with: &["acp"], said: "Ran Antigravity CLI's ACP server", kind: None },
        Said { with: &[], said: "Ran Antigravity CLI {1}", kind: None },
    ],
};

static MODES: Modes = Modes {
    start: "default",
    known: &[
        Mode { id: "default", label: "Default", asks: Asks::Always, by: ModeBy::Request("default") },
        Mode { id: "accept-edits", label: "Accept edits", asks: Asks::Some, by: ModeBy::Request("accept-edits") },
        Mode { id: "plan", label: "Plan", asks: Asks::Always, by: ModeBy::Request("plan") },
        Mode { id: "auto", label: "Auto", asks: Asks::Some, by: ModeBy::Request("auto") },
        // Not a mode it can be asked for: it is a flag of the program.
        Mode { id: "skip-permissions", label: "Skip permissions", asks: Asks::Never, by: ModeBy::Restart },
    ],
};

/// The size of the context window, which the agent says of every model.
const CONTEXT_WINDOW: i64 = 1_048_576;

static PLAN: PlanByMessage = PlanByMessage { mode: "plan", approved: "Proceed" };

/// Any command may replace the program with a newer release, also while a chat
/// runs on it. Atelier shows the release and updates it instead.
const NO_UPDATE: (&str, &str) = ("AGY_CLI_DISABLE_AUTO_UPDATE", "1");

impl CliAdapter for Antigravity {
    fn about(&self) -> &'static About {
        &ABOUT
    }

    fn availability(&self) -> BoxFuture<'_, Availability> {
        Box::pin(async { crate::workbench::acp::adapter::availability(self) })
    }

    fn modes(&self) -> &'static Modes {
        &MODES
    }

    fn models(&self) -> &'static dyn Models {
        &Antigravity
    }

    fn controls(&self) -> Controls {
        Controls {
            steer: Support::Yes(&Steer::SecondPrompt),
            stop_main: Support::No("Antigravity CLI stops a turn only as a whole."),
            stop_all: Support::No("Antigravity CLI ends the turn and each subagent by itself."),
            stop_subagent: Support::Yes(&StopSubagent::Cancel),
            context_breakdown: Support::Yes(&ContextBreakdown::Recorded(context::window)),
            always_allow: Support::Yes(&AlwaysAllow::Kept(&Antigravity)),
            plan_by_message: Support::Yes(&PLAN),
        }
    }

    fn guidance(&self) -> Guidance {
        Guidance::SessionMeta(|text, _| json!({ "antigravity": { "systemPrompt": { "append": text } } }))
    }

    fn bundled(&self) -> Option<&'static Bundled> {
        None
    }

    fn managed(&self) -> Option<&'static Managed> {
        None
    }

    fn launch(&self, ask: &Ask) -> Result<Launch, String> {
        let mut args = vec!["acp".into()];
        if ask.mode.is_some() && ask.mode == MODES.full_access_mode() {
            args.push("--dangerously-skip-permissions".into());
        }
        Ok(Launch { args, env: Vec::new(), agent: AgentProcess::Itself })
    }

    fn reader(&self) -> Box<dyn Reader> {
        Box::<reader::AntigravityReader>::default()
    }

    fn after_turn<'a>(&'a self, account: &'a Account, _: Option<&'a str>, told: Option<Failure>) -> BoxFuture<'a, Option<Failure>> {
        Box::pin(usage::with_the_reset(account, told))
    }

    fn stored(&self, item: &mut Value) {
        reread(item, calls::call, |_, text, _| Message::plain(text));
    }

    fn releases(&self) -> Support<dyn Releases> {
        Support::Yes(&Antigravity)
    }

    fn accounts(&self) -> Support<dyn Accounts> {
        Support::Yes(&Antigravity)
    }

    fn apis(&self) -> Support<dyn Apis> {
        Support::No("Antigravity CLI's agent has no way to choose another API. Its own settings and environment choose it.")
    }

    fn usage(&self) -> Support<dyn Usage> {
        Support::Yes(&Antigravity)
    }

    fn defaults(&self) -> Support<dyn Defaults> {
        Support::Yes(&Antigravity)
    }

    fn settings(&self) -> Support<dyn Settings> {
        Support::Yes(&Antigravity)
    }

    fn connectors(&self) -> Served {
        Served::Request
    }

    fn mcp(&self) -> Support<dyn Mcp> {
        Support::Yes(&Antigravity)
    }

    fn plugins(&self) -> Support<dyn Plugins> {
        Support::Yes(&Antigravity)
    }

    fn agent_files(&self) -> Support<dyn AgentFiles> {
        Support::Yes(&Antigravity)
    }

    fn project_code(&self) -> Support<dyn ProjectCode> {
        Support::Yes(&Antigravity)
    }

    fn records(&self) -> Support<dyn Records> {
        Support::Yes(&Antigravity)
    }

    fn terminal_chats(&self) -> Support<dyn TerminalChats> {
        Support::Yes(&Antigravity)
    }

    fn maintenance(&self) -> Support<dyn Maintenance> {
        Support::Yes(&Antigravity)
    }

    fn one_shot(&self) -> Support<dyn OneShot> {
        Support::Yes(&Antigravity)
    }
}

fn run(args: &[&str]) -> Result<Run, String> {
    let mut run = Run::new(&Antigravity)?;
    run.args(args);
    Ok(run)
}

impl Accounts for Antigravity {
    fn several(&self) -> Support<()> {
        Support::Yes(&())
    }

    fn system_folder(&self, home: &Path) -> PathBuf {
        std::env::var_os(signin::HOME).map(PathBuf::from).unwrap_or_else(|| home.join(".gemini"))
    }

    fn point(&self, folder: &Path, run: &mut Run) -> std::io::Result<()> {
        signin::keep_login_in(folder)?;
        signin::use_folder(folder, run);
        Ok(())
    }

    fn point_at_system(&self, run: &mut Run) {
        if let Some(folder) = std::env::var_os(signin::HOME) {
            signin::use_folder(Path::new(&folder), run);
        }
    }

    fn sign_in(&self) -> &'static SignIn {
        &signin::SIGN_IN
    }

    /// `agy logout` in the folder of an added account could also remove the
    /// login of the user's own account.
    fn sign_out(&self, account: &Account) -> SignOut {
        match account {
            Account::System => SignOut::Run(&["logout"]),
            Account::Added(_) => SignOut::Remove(signin::TOKEN),
        }
    }

    fn who(&self) -> &'static Who {
        &signin::WHO
    }

    fn plan(&self, opened: &Value) -> Option<String> {
        opened["antigravity"]["tier"]["name"].as_str().map(str::to_string)
    }

    /// Its program may go back to the login of the user's own account.
    fn confirm_every_start(&self) -> bool {
        true
    }
}

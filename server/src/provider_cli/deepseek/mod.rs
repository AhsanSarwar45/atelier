//! DeepSeek Harness (`dsh`), the agent DeepSeek makes for its own models.
//! Atelier downloads the program and starts it with a plugin of its own, in
//! `plugin/`, which speaks ACP. An account is a dsh home folder, `~/.dsh` for
//! the user's own.

mod calls;
mod defaults;
mod failure;
mod files;
mod maintenance;
mod mcp;
mod models;
mod once;
mod program;
mod reader;
mod rules;
mod settings;
mod signin;
mod usage;

use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use serde_json::{json, Value};

use crate::provider_cli::about::{About, Asks, Badge, Mode, ModeBy, Modes};
use crate::provider_cli::account::{Account, Run};
use crate::provider_cli::capabilities::{Accounts, AgentFiles, AlwaysAllow, Apis, ContextBreakdown, Controls, Defaults, Maintenance, Plugins, Records, Releases, Settings, SignIn, SignOut, Steer, StopSubagent, TerminalChats, Usage, Who};
use crate::provider_cli::guidance::Guidance;
use crate::provider_cli::launch::{AgentProcess, Ask, Bundled, Launch};
use crate::provider_cli::managed::Managed;
use crate::provider_cli::mcp::{Mcp, Served};
use crate::provider_cli::models::Models;
use crate::provider_cli::one_shot::OneShot;
use crate::provider_cli::project_code::ProjectCode;
use crate::provider_cli::reader::Reader;
use crate::provider_cli::support::Support;
use crate::provider_cli::{Availability, CliAdapter, Failure};

pub struct DeepSeek;

static ABOUT: About = About {
    id: "deepseek",
    name: "DeepSeek",
    spoken: "DeepSeek",
    cli_name: "DeepSeek Harness",
    program: None,
    install_page: "https://github.com/deepseek-ai/deepseek-harness",
    icon: include_str!("icon.svg"),
    hue: 231,
    aliases: &["dsh"],
    badge: Badge::Name,
};

/// The presets of `atelier.patch.yml`.
static MODES: Modes = Modes {
    start: "workspace-write",
    known: &[
        Mode { id: "read-only", label: "Read only", asks: Asks::Some, by: ModeBy::Request("read-only") },
        Mode { id: "workspace-write", label: "Workspace write", asks: Asks::Some, by: ModeBy::Request("workspace-write") },
        Mode { id: "plan", label: "Plan", asks: Asks::Some, by: ModeBy::Request("plan") },
        Mode { id: "danger-full-access", label: "Full access", asks: Asks::Never, by: ModeBy::Request("danger-full-access") },
    ],
};

/// What Atelier keeps in the account's folder. `dsh.mjs` has the same name.
fn kept(account: &Path, name: &str) -> PathBuf {
    account.join("atelier").join(name)
}

impl CliAdapter for DeepSeek {
    fn about(&self) -> &'static About {
        &ABOUT
    }

    /// The program need not be here yet: the first chat downloads it.
    fn availability(&self) -> BoxFuture<'_, Availability> {
        let reason = program::MANAGED.for_this_platform().err();
        Box::pin(async move { Availability { available: reason.is_none(), path: program::MANAGED.installed(), adapter: None, reason, models: Vec::new() } })
    }

    fn modes(&self) -> &'static Modes {
        &MODES
    }

    fn models(&self) -> &'static dyn Models {
        &models::MODELS
    }

    fn controls(&self) -> Controls {
        Controls {
            steer: Support::Yes(&Steer::Method("_atelier/session/steer")),
            stop_main: Support::Yes(&()),
            stop_all: Support::Yes(&()),
            stop_subagent: Support::Yes(&StopSubagent::Asked),
            context_breakdown: Support::Yes(&ContextBreakdown::Asked(reader::context)),
            always_allow: Support::Yes(&AlwaysAllow::Kept(&DeepSeek)),
            plan_by_message: Support::No("DeepSeek waits for the answer to a plan."),
        }
    }

    fn guidance(&self) -> Guidance {
        Guidance::SessionMeta(|text, _| json!({ "deepseek": { "systemPrompt": { "append": text } } }))
    }

    fn bundled(&self) -> Option<&'static Bundled> {
        None
    }

    fn managed(&self) -> Option<&'static Managed> {
        Some(&program::MANAGED)
    }

    fn launch(&self, _: &Ask) -> Result<Launch, String> {
        Ok(Launch { args: vec![program::CHAT.into()], env: Vec::new(), agent: AgentProcess::Itself })
    }

    fn reader(&self) -> Box<dyn Reader> {
        Box::new(reader::DeepSeekReader)
    }

    fn after_turn<'a>(&'a self, _: &'a Account, _: Option<&'a str>, told: Option<Failure>) -> BoxFuture<'a, Option<Failure>> {
        Box::pin(async move { told })
    }

    fn stored(&self, _: &mut Value) {}

    fn releases(&self) -> Support<dyn Releases> {
        Support::No("Atelier downloads the version of DeepSeek Harness that it works with.")
    }

    fn accounts(&self) -> Support<dyn Accounts> {
        Support::Yes(&DeepSeek)
    }

    fn apis(&self) -> Support<dyn Apis> {
        Support::No("DeepSeek's models are used through DeepSeek's own API.")
    }

    fn usage(&self) -> Support<dyn Usage> {
        Support::Yes(&DeepSeek)
    }

    fn defaults(&self) -> Support<dyn Defaults> {
        Support::Yes(&DeepSeek)
    }

    fn settings(&self) -> Support<dyn Settings> {
        Support::Yes(&DeepSeek)
    }

    fn connectors(&self) -> Served {
        Served::Request
    }

    fn mcp(&self) -> Support<dyn Mcp> {
        Support::Yes(&DeepSeek)
    }

    fn plugins(&self) -> Support<dyn Plugins> {
        Support::No("DeepSeek has no plugins in Atelier.")
    }

    fn agent_files(&self) -> Support<dyn AgentFiles> {
        Support::Yes(&DeepSeek)
    }

    fn project_code(&self) -> Support<dyn ProjectCode> {
        Support::No("DeepSeek Harness runs nothing from a repository by itself.")
    }

    fn records(&self) -> Support<dyn Records> {
        Support::No("Chats from DeepSeek Harness itself cannot be imported.")
    }

    fn terminal_chats(&self) -> Support<dyn TerminalChats> {
        Support::No("DeepSeek chats cannot be opened in a terminal.")
    }

    fn maintenance(&self) -> Support<dyn Maintenance> {
        Support::Yes(&DeepSeek)
    }

    fn one_shot(&self) -> Support<dyn OneShot> {
        Support::Yes(&DeepSeek)
    }
}

impl Accounts for DeepSeek {
    fn several(&self) -> Support<()> {
        Support::Yes(&())
    }

    fn system_folder(&self, home: &Path) -> PathBuf {
        std::env::var_os(program::HOME).filter(|folder| !folder.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(".dsh"))
    }

    /// The key of the user's own environment is not this account's.
    fn point(&self, folder: &Path, run: &mut Run) -> std::io::Result<()> {
        run.env(program::HOME, folder).env_remove(signin::KEY).env_remove(program::ADDRESS);
        if let Some(server) = program::server() {
            run.env(program::ADDRESS, server);
        }
        Ok(())
    }

    fn point_at_system(&self, _: &mut Run) {}

    fn sign_in(&self) -> &'static SignIn {
        &signin::SIGN_IN
    }

    fn sign_out(&self, _: &Account) -> SignOut {
        SignOut::Run(&["sign-out"])
    }

    fn who(&self) -> &'static Who {
        &signin::WHO
    }

    fn plan(&self, _: &Value) -> Option<String> {
        None
    }

    fn confirm_every_start(&self) -> bool {
        false
    }
}

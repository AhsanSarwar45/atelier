//! Codex CLI: its releases, and its `config.toml`.

mod calls;
mod failure;
pub mod history;
mod listing;
mod maintenance;
mod mcp;
pub mod normalize;
mod once;
mod plans;
mod plugins;
mod reader;
mod records;
mod script;
mod signin;
mod sweep;
mod terminal;
pub mod transport;
mod usage;
mod words;

use std::fs;
use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use serde_json::{json, Value};

use crate::provider_cli::about::{About, Asks, Badge, Mode, ModeBy, Modes, Program, Ran, Said};
use crate::provider_cli::account::{Account, Run};
use crate::provider_cli::capabilities::{Accounts, AgentFiles, AlwaysAllow, Apis, Controls, Defaults, Maintenance, Plugins, Records, Releases, Settings, SignIn, SignOut, Steer, StopSubagent, TerminalChats, Usage, Who};
use crate::provider_cli::files::{At, Files, Format, Place, SettingsFile, SettingsOf};
use crate::provider_cli::guidance::Guidance;
use crate::provider_cli::launch::{AgentProcess, Ask, Bundled, Launch};
use crate::provider_cli::lines::{reread, COMPACTED};
use crate::provider_cli::managed::Managed;
use crate::provider_cli::mcp::{Mcp, Served};
use crate::provider_cli::models::{AsOffered, Models};
use crate::provider_cli::one_shot::OneShot;
use crate::provider_cli::project_code::ProjectCode;
use crate::provider_cli::reader::Reader;
use crate::provider_cli::support::Support;
use crate::provider_cli::{plain, Availability, CliAdapter, Failure};
use crate::workbench::provider_defaults::{OwnerSettings, ProviderDefaults};
use crate::workbench::provider_settings::rewrite;

pub struct Codex;

static ABOUT: About = About {
    id: "codex",
    name: "ChatGPT",
    spoken: "ChatGPT",
    cli_name: "Codex CLI",
    program: Some(Program { name: "codex", variable: PROGRAM, ran: RAN, env: &[] }),
    install_page: "https://developers.openai.com/codex/cli",
    icon: include_str!("icon.svg"),
    hue: 160,
    aliases: &["openai"],
    badge: Badge::Name,
};

const RAN: Ran = Ran {
    kind: "run",
    says: &[
        Said { with: &["app-server", "generate-json-schema"], said: "Generated the Codex CLI protocol schema", kind: Some("build") },
        Said { with: &["app-server", "generate-ts"], said: "Generated the Codex CLI protocol types", kind: Some("build") },
        Said { with: &["app-server", "--stdio"], said: "Started the Codex CLI app server", kind: None },
        Said { with: &["app-server"], said: "Ran the Codex CLI app server", kind: None },
        Said { with: &[], said: "Ran Codex CLI {1}", kind: None },
    ],
};

/// Its approval policies. Its ACP program calls the same modes by the sandbox
/// each one runs in.
static MODES: Modes = Modes {
    start: "on-request",
    known: &[
        Mode { id: "untrusted", label: "Untrusted", asks: Asks::Always, by: ModeBy::Request("read-only") },
        Mode { id: "on-request", label: "On request", asks: Asks::Some, by: ModeBy::Request("agent") },
        Mode { id: "never", label: "Never", asks: Asks::Never, by: ModeBy::Request("agent-full-access") },
    ],
};

static BUNDLED: Bundled = Bundled { name: "codex", version: "1.8.0" };

/// The variable that names the user's program, for Atelier and for the bundled
/// program alike.
const PROGRAM: &str = "CODEX_PATH";

/// The variable that names the folder of its account.
const HOME: &str = "CODEX_HOME";

/// The settings file, in an account's folder, that holds its defaults.
const CONFIG: &str = "config.toml";

static PLACES: &[Place] = &[
    Place::new(At::Account, "instructions", "", Files::Named(&["AGENTS.md", "AGENTS.override.md"])).creates("AGENTS.md"),
    Place::new(At::Project, "instructions", "", Files::Everywhere(&["AGENTS.md", "AGENTS.override.md"])).creates("AGENTS.md"),
    Place::new(At::Account, "settings", "", Files::Named(&["config.toml", "hooks.json"])).creates("config.toml"),
    // One file for each of its profiles.
    Place::new(At::Account, "settings", "", Files::Ending(&[".config.toml"])),
    Place::new(At::Project, "settings", ".codex", Files::Named(&["config.toml", "hooks.json"])).creates("config.toml"),
    Place::new(At::Account, "agents", "agents", Files::Ending(&[".toml"])),
    Place::new(At::Project, "agents", ".codex/agents", Files::Ending(&[".toml"])),
    // `CODEX_HOME` does not move them: `codex` looks for them from `HOME`
    // alone, so every account on the computer has the same ones.
    Place::new(At::Home, "skills", ".agents/skills", Files::Skills),
    Place::new(At::Project, "skills", ".agents/skills", Files::Skills),
    Place::new(At::Account, "rules", "rules", Files::Ending(&[".rules"])),
    Place::new(At::Project, "rules", ".codex/rules", Files::Ending(&[".rules"])),
];

impl CliAdapter for Codex {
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
        &AsOffered { recommended: Some("default") }
    }

    fn controls(&self) -> Controls {
        Controls {
            steer: Support::Yes(&Steer::Method("_session/steering")),
            stop_main: Support::No("Codex CLI stops a turn only as a whole."),
            stop_all: Support::Yes(&()),
            stop_subagent: Support::Yes(&StopSubagent::Asked),
            context_breakdown: Support::No("Codex CLI does not say what fills the context window."),
            always_allow: Support::Yes(&AlwaysAllow::Offered),
            plan_by_message: Support::No("A plan of ChatGPT is part of its answer."),
        }
    }

    fn guidance(&self) -> Guidance {
        // Its own plugin chooser shows the user cards that only Codex's app
        // draws. Atelier's guidance has the agent use Atelier's.
        Guidance::SessionMeta(|text, _| json!({"atelier": {"sessionPolicy": text, "config": {"plugins": {plugins::CHOOSER: {"enabled": false}}}}}))
    }

    fn bundled(&self) -> Option<&'static Bundled> {
        Some(&BUNDLED)
    }

    fn managed(&self) -> Option<&'static Managed> {
        None
    }

    fn launch(&self, ask: &Ask) -> Result<Launch, String> {
        let program = ask.program.ok_or("Codex CLI is not installed.")?;
        Ok(Launch { args: Vec::new(), env: vec![(PROGRAM.into(), program.into())], agent: AgentProcess::Child })
    }

    fn reader(&self) -> Box<dyn Reader> {
        Box::new(reader::CodexReader)
    }

    fn after_turn<'a>(&'a self, _: &'a Account, _: Option<&'a str>, told: Option<Failure>) -> BoxFuture<'a, Option<Failure>> {
        Box::pin(async { told })
    }

    fn stored(&self, item: &mut Value) {
        // What older builds called the note of a compaction.
        if item["kind"] == "note" && matches!(item["noteKind"].as_str(), Some("compact" | "thread/compacted")) {
            item["noteKind"] = Value::from(COMPACTED);
        }
        reread(item, calls::call, plans::message);
    }

    fn releases(&self) -> Support<dyn Releases> {
        Support::Yes(&Codex)
    }

    fn accounts(&self) -> Support<dyn Accounts> {
        Support::Yes(&Codex)
    }

    fn apis(&self) -> Support<dyn Apis> {
        Support::Yes(&Codex)
    }

    fn usage(&self) -> Support<dyn Usage> {
        Support::Yes(&Codex)
    }

    fn defaults(&self) -> Support<dyn Defaults> {
        Support::Yes(&Codex)
    }

    fn settings(&self) -> Support<dyn Settings> {
        Support::Yes(&Codex)
    }

    fn connectors(&self) -> Served {
        Served::Request
    }

    fn mcp(&self) -> Support<dyn Mcp> {
        Support::Yes(&Codex)
    }

    fn plugins(&self) -> Support<dyn Plugins> {
        Support::Yes(&Codex)
    }

    fn agent_files(&self) -> Support<dyn AgentFiles> {
        Support::Yes(&Codex)
    }

    fn project_code(&self) -> Support<dyn ProjectCode> {
        Support::No("Codex CLI starts in every folder by its own rules for a repository's code, and Atelier does not ask about it.")
    }

    fn records(&self) -> Support<dyn Records> {
        Support::Yes(&Codex)
    }

    fn terminal_chats(&self) -> Support<dyn TerminalChats> {
        Support::Yes(&Codex)
    }

    fn maintenance(&self) -> Support<dyn Maintenance> {
        Support::Yes(&Codex)
    }

    fn one_shot(&self) -> Support<dyn OneShot> {
        Support::Yes(&once::CodexOnce)
    }
}

impl Releases for Codex {
    fn channel(&self) -> String {
        "latest".into()
    }

    fn latest(&self, channel: String) -> BoxFuture<'static, Result<String, String>> {
        Box::pin(async move { plain::npm_release("@openai/codex", &channel).await })
    }

    fn update(&self) -> &'static [&'static str] {
        &["update"]
    }

    fn version(&self, printed: &str) -> Option<String> {
        plain::first_version(printed)
    }
}

impl Accounts for Codex {
    fn several(&self) -> Support<()> {
        Support::Yes(&())
    }

    fn system_folder(&self, home: &Path) -> PathBuf {
        std::env::var_os(HOME).map(PathBuf::from).unwrap_or_else(|| home.join(".codex"))
    }

    fn point(&self, folder: &Path, run: &mut Run) -> std::io::Result<()> {
        run.env(HOME, folder);
        Ok(())
    }

    fn point_at_system(&self, _: &mut Run) {}

    fn sign_in(&self) -> &'static SignIn {
        &signin::SIGN_IN
    }

    fn sign_out(&self, _: &Account) -> SignOut {
        SignOut::Run(&["logout"])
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

/// Codex names its API and not the address, so any `openai` is its usual one.
impl Apis for Codex {
    fn ordinary(&self, api_type: &str, _base_url: &str) -> bool {
        self.own(api_type)
    }

    fn own(&self, api_type: &str) -> bool {
        api_type.eq_ignore_ascii_case("openai")
    }
}

impl Settings for Codex {
    /// From Codex 0.153.4, read on 13 September 2026. `approval_policy` is a
    /// word or a table, `{granular = {…}}`. The sandbox settings cannot be
    /// combined with `default_permissions`, which names a profile that holds
    /// them all.
    fn pages(&self) -> &'static str {
        include_str!("settings.json")
    }

    fn files(&self, of: SettingsOf) -> Vec<SettingsFile> {
        let (layer, path) = match of {
            SettingsOf::Account(folder) => ("user", folder.join(CONFIG)),
            SettingsOf::Project(folder) => ("project", folder.join(".codex").join(CONFIG)),
        };
        vec![SettingsFile { layer, path, format: Format::Toml, writable: true }]
    }
}

impl AgentFiles for Codex {
    fn places(&self) -> &'static [Place] {
        PLACES
    }

    fn agents(&self, account: &Path, project: &Path) -> Vec<Value> {
        history::agent_definitions(account, project)
    }
}

impl Defaults for Codex {
    fn read(&self, account: &Path) -> Result<ProviderDefaults, String> {
        let text = fs::read_to_string(account.join(CONFIG)).unwrap_or_default();
        Ok(ProviderDefaults {
            model: top_level_toml(&text, "model"),
            effort: top_level_toml(&text, "model_reasoning_effort"),
            permission_mode: top_level_toml(&text, "approval_policy"),
        })
    }

    fn write(&self, account: &Path, kind: &str, value: Option<&str>, _models: &[Value]) -> Result<(), String> {
        let key = match kind {
            "model" => "model",
            "effort" => "model_reasoning_effort",
            _ => "approval_policy",
        };
        rewrite(&account.join(CONFIG), |text| Ok(set_top_level_toml(text.unwrap_or_default(), key, value).into_bytes()))
    }

    fn refuses(&self, _kind: &str, _value: &str) -> Option<&'static str> {
        None
    }

    fn mode_is_for_every_chat(&self, _mode: &str) -> bool {
        false
    }

    fn asks_less(&self, _account: &Path, _mode: &str) -> Option<&'static str> {
        None
    }

    fn effort_is_of_its_model(&self) -> bool {
        false
    }

    fn for_chat(&self, account: &Path, _project: &Path) -> OwnerSettings {
        Defaults::read(self, account).map(OwnerSettings::from).unwrap_or_default()
    }

    fn row_for<'a>(&self, _models: &'a [Value], _saved: &str) -> Option<&'a Value> {
        None
    }
}

fn top_level_toml(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            break;
        }
        let Some((name, value)) = trimmed.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        let value = value.split('#').next()?.trim();
        if value.len() >= 2
            && matches!(value.as_bytes()[0], b'\'' | b'"')
            && value.as_bytes().last() == value.as_bytes().first()
        {
            return Some(value[1..value.len() - 1].to_string());
        }
    }
    None
}

fn set_top_level_toml(text: &str, key: &str, value: Option<&str>) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let table = lines
        .iter()
        .position(|line| line.trim_start().starts_with('['))
        .unwrap_or(lines.len());
    if let Some(at) = lines[..table].iter().position(|line| {
        line.split_once('=')
            .is_some_and(|(name, _)| name.trim() == key)
    }) {
        lines.remove(at);
    }
    if let Some(value) = value {
        let table = lines
            .iter()
            .position(|line| line.trim_start().starts_with('['))
            .unwrap_or(lines.len());
        let encoded = serde_json::to_string(value).unwrap();
        lines.insert(table, format!("{key} = {encoded}"));
    }
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    }
}

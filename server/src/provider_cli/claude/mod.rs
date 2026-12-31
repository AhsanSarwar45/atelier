//! Claude Code: its releases, its settings files, and how it spells a model.

pub mod context;
pub mod doing_hook;
mod endings;
pub mod failure;
pub mod history;
mod lines;
mod maintenance;
mod mcp;
mod once;
mod plugins;
mod reader;
mod records;
pub mod record_scan;
mod signin;
mod terminal;
pub mod transport;
mod usage;
pub mod workflows;

use std::fs;
use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use serde_json::{json, Map, Value};

use crate::provider_cli::about::{About, Asks, Badge, Mode, ModeBy, Modes, Program, Ran};
use crate::provider_cli::account::{Account, Run};
use crate::provider_cli::capabilities::{Accounts, AgentFiles, AlwaysAllow, Apis, ContextBreakdown, Controls, Defaults, Maintenance, Plugins, Records, Releases, Settings, SignIn, SignOut, Steer, StopSubagent, TerminalChats, Usage, Who};
use crate::provider_cli::files::{At, Files, Format, Place, SettingsFile, SettingsOf};
use crate::provider_cli::guidance::Guidance;
use crate::provider_cli::launch::{AgentProcess, Ask, Bundled, Launch};
use crate::provider_cli::managed::Managed;
use crate::provider_cli::mcp::{Mcp, Served, ServedServer};
use crate::provider_cli::models::{AsOffered, Models};
use crate::provider_cli::one_shot::OneShot;
use crate::provider_cli::project_code::ProjectCode;
use crate::provider_cli::reader::Reader;
use crate::provider_cli::support::Support;
use crate::provider_cli::{plain, Availability, CliAdapter, Failure};
use crate::workbench::provider_defaults::{OwnerSettings, ProviderDefaults};
use crate::workbench::provider_settings::rewrite_json;

pub struct Claude;

static ABOUT: About = About {
    id: "claude",
    name: "Claude",
    spoken: "Claude",
    cli_name: "Claude Code",
    program: Some(Program { name: "claude", variable: "CLAUDE_PATH", ran: Ran { kind: "agent", says: &[] }, env: &[] }),
    install_page: "https://docs.anthropic.com/en/docs/claude-code",
    icon: include_str!("icon.svg"),
    hue: 25,
    aliases: &["anthropic"],
    badge: Badge::Name,
};

static MODES: Modes = Modes {
    start: "default",
    known: &[
        Mode { id: "default", label: "Default", asks: Asks::Always, by: ModeBy::Request("default") },
        Mode { id: "acceptEdits", label: "Accept edits", asks: Asks::Some, by: ModeBy::Request("acceptEdits") },
        Mode { id: "plan", label: "Plan mode", asks: Asks::Always, by: ModeBy::Request("plan") },
        Mode { id: "auto", label: "Auto", asks: Asks::Some, by: ModeBy::Request("auto") },
        // It denies what was not approved before, so nothing new runs unasked.
        Mode { id: "dontAsk", label: "Don't ask", asks: Asks::Some, by: ModeBy::Request("dontAsk") },
        Mode { id: "bypassPermissions", label: "Bypass permissions", asks: Asks::Never, by: ModeBy::Request("bypassPermissions") },
    ],
};

static BUNDLED: Bundled = Bundled { name: "claude", version: "0.73.0" };

/// The variable that names the folder of its account.
const CONFIG_DIR: &str = "CLAUDE_CONFIG_DIR";

/// The settings file, in an account's folder, that holds its defaults.
const SETTINGS: &str = "settings.json";

/// Its settings files in a project's folder, the shared one first.
const PROJECT_SETTINGS: [(&str, &str); 2] = [("project", ".claude/settings.json"), ("local", ".claude/settings.local.json")];

static PLACES: &[Place] = &[
    Place::new(At::Account, "instructions", "", Files::Named(&["CLAUDE.md"])).creates("CLAUDE.md"),
    Place::new(At::Project, "instructions", "", Files::Named(&["CLAUDE.md", ".claude/CLAUDE.md"])).creates("CLAUDE.md"),
    Place::new(At::ProjectLocal, "instructions", "", Files::Named(&["CLAUDE.local.md"])),
    Place::new(At::Account, "settings", "", Files::Named(&["settings.json"])).creates("settings.json"),
    Place::new(At::Project, "settings", ".claude", Files::Named(&["settings.json"])).creates("settings.json"),
    Place::new(At::ProjectLocal, "settings", ".claude", Files::Named(&["settings.local.json"])).creates("settings.local.json"),
    Place::new(At::Account, "agents", "agents", Files::Ending(&[".md"])),
    Place::new(At::Project, "agents", ".claude/agents", Files::Ending(&[".md"])),
    // Skills do what commands did.
    Place::new(At::Account, "commands", "commands", Files::Ending(&[".md"])).legacy(),
    Place::new(At::Project, "commands", ".claude/commands", Files::Ending(&[".md"])).legacy(),
    Place::new(At::Account, "skills", "skills", Files::Skills),
    Place::new(At::Project, "skills", ".claude/skills", Files::Skills),
    Place::new(At::Account, "output-styles", "output-styles", Files::Ending(&[".md"])),
    Place::new(At::Project, "output-styles", ".claude/output-styles", Files::Ending(&[".md"])),
    Place::new(At::Account, "rules", "rules", Files::Ending(&[".md"])),
    Place::new(At::Project, "rules", ".claude/rules", Files::Ending(&[".md"])),
];

/// Claude's own word for a long time (`claude` 2.1.358 names it in its error).
const DAYS_KEPT: u64 = 3650;

/// How long Claude keeps the conversations of an account, as a setting of one
/// process. At its start it deletes the older ones of every project: those
/// older than 30 days, or than a project's settings say. Atelier still has
/// those chats, so only the account's own settings can say less.
fn days_kept(account: &Path) -> Value {
    let chosen = json_settings(&account.join(SETTINGS)).ok().and_then(|settings| settings.get("cleanupPeriodDays")?.as_u64());
    json!({"cleanupPeriodDays": chosen.filter(|days| *days > 0).unwrap_or(DAYS_KEPT)})
}

/// The settings of one process that holds a chat. The user's settings files
/// stay as they are.
fn chat_settings(account: &Path) -> Value {
    let mut settings = days_kept(account);
    settings["outputStyle"] = json!("default");
    settings
}

/// The bundled program takes the text at the end of Claude's own system prompt.
/// It hands `claudeCode.options` to the SDK.
fn session_meta(text: &str, account: &Path) -> Value {
    json!({
        "atelier":{"sessionPolicy":text},
        "claudeCode":{"options":{"settings":chat_settings(account)}},
        "systemPrompt":{"type":"preset", "preset":"claude_code", "append":text}
    })
}

/// The SDK hands a server's headers to Claude on its command line, which every
/// program of the user's can read. A command that prints them is told instead.
fn served(servers: &[ServedServer]) -> Value {
    let entry = |server: &ServedServer| {
        let print = format!("cat '{}'", server.token_file.to_string_lossy().replace('\'', r"'\''"));
        (server.name.clone(), json!({"type": "http", "url": server.url, "headersHelper": print}))
    };
    json!({"claudeCode": {"options": {"mcpServers": servers.iter().map(entry).collect::<serde_json::Map<_, _>>()}}})
}

impl CliAdapter for Claude {
    fn review_args(&self, name: &str) -> Option<Vec<String>> {
        Some(["--agent", name, "-p", "--output-format", "json", "--no-session-persistence",
              "--setting-sources", "user", "--tools", "Read,Grep,Glob", "--strict-mcp-config",
              "--json-schema", r#"{"type":"object","required":["verdict","summary","findings"],"properties":{"verdict":{"enum":["PASS","NEEDS_WORK"]},"summary":{"type":"string"},"findings":{"type":"array","items":{"type":"object"}}}}"#]
            .into_iter().map(str::to_string).collect())
    }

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
            stop_main: Support::Yes(&()),
            stop_all: Support::Yes(&()),
            stop_subagent: Support::Yes(&StopSubagent::Asked),
            context_breakdown: Support::Yes(&ContextBreakdown::Asked(context::window_now)),
            always_allow: Support::Yes(&AlwaysAllow::Offered),
            plan_by_message: Support::No("Claude waits for the answer to a plan."),
        }
    }

    fn guidance(&self) -> Guidance {
        Guidance::SessionMeta(session_meta)
    }

    fn bundled(&self) -> Option<&'static Bundled> {
        Some(&BUNDLED)
    }

    fn managed(&self) -> Option<&'static Managed> {
        None
    }

    fn launch(&self, ask: &Ask) -> Result<Launch, String> {
        let program = ask.program.ok_or("Claude Code is not installed.")?;
        Ok(Launch {
            args: Vec::new(),
            env: vec![
                ("CLAUDE_CODE_EXECUTABLE".into(), program.into()),
                // The checklist panel is drawn from ACP `plan` updates, which
                // the bundled program makes out of the checklist tools. Claude
                // withholds those tools from its newer models without this.
                ("CLAUDE_CODE_ENABLE_TODO_TOOLS".into(), "1".into()),
            ],
            agent: AgentProcess::Child,
        })
    }

    fn reader(&self) -> Box<dyn Reader> {
        Box::new(reader::ClaudeReader)
    }

    fn after_turn<'a>(&'a self, _: &'a Account, _: Option<&'a str>, told: Option<Failure>) -> BoxFuture<'a, Option<Failure>> {
        Box::pin(async { told })
    }

    fn stored(&self, item: &mut Value) {
        if item["kind"] == "note" {
            return lines::stored_note(item);
        }
        crate::provider_cli::lines::reread(item, reader::call, lines::message);
    }

    fn releases(&self) -> Support<dyn Releases> {
        Support::Yes(&Claude)
    }

    fn accounts(&self) -> Support<dyn Accounts> {
        Support::Yes(&Claude)
    }

    fn apis(&self) -> Support<dyn Apis> {
        Support::Yes(&Claude)
    }

    fn usage(&self) -> Support<dyn Usage> {
        Support::Yes(&Claude)
    }

    fn defaults(&self) -> Support<dyn Defaults> {
        Support::Yes(&Claude)
    }

    fn settings(&self) -> Support<dyn Settings> {
        Support::Yes(&Claude)
    }

    fn connectors(&self) -> Served {
        Served::Meta(served)
    }

    fn mcp(&self) -> Support<dyn Mcp> {
        Support::Yes(&Claude)
    }

    fn plugins(&self) -> Support<dyn Plugins> {
        Support::Yes(&Claude)
    }

    fn agent_files(&self) -> Support<dyn AgentFiles> {
        Support::Yes(&Claude)
    }

    fn project_code(&self) -> Support<dyn ProjectCode> {
        Support::No("Claude Code starts in every folder with the repository's own hooks and MCP servers, and Atelier does not ask about them.")
    }

    fn records(&self) -> Support<dyn Records> {
        Support::Yes(&Claude)
    }

    fn terminal_chats(&self) -> Support<dyn TerminalChats> {
        Support::Yes(&Claude)
    }

    fn maintenance(&self) -> Support<dyn Maintenance> {
        Support::Yes(&Claude)
    }

    fn one_shot(&self) -> Support<dyn OneShot> {
        Support::Yes(&once::ClaudeOnce)
    }
}

impl Releases for Claude {
    /// `claude update` installs the newest release of the channel in the
    /// user's settings, so that channel's release is the latest here.
    fn channel(&self) -> String {
        let account = crate::workbench::profiles::ambient().map(|accounts| accounts.chat_dir(ABOUT.id, None));
        [Some(managed_settings()), account.map(|folder| folder.join(SETTINGS))]
            .into_iter()
            .flatten()
            .filter_map(|file| json_settings(&file).ok())
            .find_map(|settings| settings.get("autoUpdatesChannel")?.as_str().map(str::to_string))
            .filter(|channel| channel == "stable")
            .unwrap_or_else(|| "latest".into())
    }

    fn latest(&self, channel: String) -> BoxFuture<'static, Result<String, String>> {
        Box::pin(async move { plain::npm_release("@anthropic-ai/claude-code", &channel).await })
    }

    fn update(&self) -> &'static [&'static str] {
        &["update"]
    }

    fn version(&self, printed: &str) -> Option<String> {
        plain::first_version(printed)
    }
}

impl Accounts for Claude {
    fn several(&self) -> Support<()> {
        Support::Yes(&())
    }

    fn system_folder(&self, home: &Path) -> PathBuf {
        std::env::var_os(CONFIG_DIR).map(PathBuf::from).unwrap_or_else(|| home.join(".claude"))
    }

    /// The system account is never pointed at: `CLAUDE_CONFIG_DIR=~/.claude`
    /// makes Claude look for `~/.claude/.claude.json`, which is beside that
    /// folder and not in it, and answer for nobody.
    fn point(&self, folder: &Path, run: &mut Run) -> std::io::Result<()> {
        run.env(CONFIG_DIR, folder);
        Ok(())
    }

    fn point_at_system(&self, _: &mut Run) {}

    fn sign_in(&self) -> &'static SignIn {
        &signin::SIGN_IN
    }

    fn sign_out(&self, _: &Account) -> SignOut {
        SignOut::Run(&["auth", "logout"])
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

impl Apis for Claude {
    fn ordinary(&self, api_type: &str, base_url: &str) -> bool {
        self.own(api_type) && base_url == "https://api.anthropic.com"
    }

    fn own(&self, api_type: &str) -> bool {
        api_type == "anthropic"
    }
}

impl Settings for Claude {
    /// From Claude Code 2.1.268, read on 13 September 2026. A project cannot
    /// choose the modes `auto` and `bypassPermissions`: Claude honours them in
    /// the account's file only. `sandbox.allowUnsandboxedCommands` is on
    /// unless it is set; off is the strict sandbox. `cleanupPeriodDays` is at
    /// least 1 and has no maximum.
    fn pages(&self) -> &'static str {
        include_str!("settings.json")
    }

    fn files(&self, of: SettingsOf) -> Vec<SettingsFile> {
        let file = |layer, path, writable| SettingsFile { layer, path, format: Format::Json, writable };
        match of {
            SettingsOf::Account(folder) => vec![file("user", folder.join(SETTINGS), true), file("managed", managed_settings(), false)],
            SettingsOf::Project(folder) => PROJECT_SETTINGS.map(|(layer, path)| file(layer, folder.join(path), true)).into(),
        }
    }
}

impl AgentFiles for Claude {
    fn places(&self) -> &'static [Place] {
        PLACES
    }

    fn agents(&self, _account: &Path, _project: &Path) -> Vec<Value> {
        Vec::new()
    }
}

impl Defaults for Claude {
    fn read(&self, account: &Path) -> Result<ProviderDefaults, String> {
        let settings = json_settings(&account.join(SETTINGS))?;
        let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_string);
        Ok(ProviderDefaults {
            model: text(settings.get("model")),
            effort: text(settings.get("effortLevel")),
            permission_mode: text(settings.get("permissions").and_then(|permissions| permissions.get("defaultMode"))),
        })
    }

    fn write(&self, account: &Path, kind: &str, value: Option<&str>, _models: &[Value]) -> Result<(), String> {
        rewrite_json(&account.join(SETTINGS), |settings| {
            let (section, key) = match kind {
                "permission" => (
                    settings
                        .entry("permissions")
                        .or_insert_with(|| Value::Object(Map::new()))
                        .as_object_mut()
                        .ok_or("Claude Code permissions setting is not an object")?,
                    "defaultMode",
                ),
                "model" => (settings, "model"),
                _ => (settings, "effortLevel"),
            };
            match value {
                Some(value) => section.insert(key.into(), Value::String(value.into())),
                None => section.remove(key),
            };
            Ok(())
        })
    }

    fn refuses(&self, kind: &str, value: &str) -> Option<&'static str> {
        match (kind, value) {
            ("effort", "max") => Some("Claude supports Max for the current session only; it cannot be saved as the system default"),
            // Ultracode is a session switch, not a level `effortLevel` holds.
            ("effort", "ultracode") => Some("Claude supports Ultracode for the current session only; it cannot be saved as the system default"),
            _ => None,
        }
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

    fn for_chat(&self, account: &Path, project: &Path) -> OwnerSettings {
        read_owner_settings(account, project)
    }

    /// Settings hold a model as an alias (`opus`), an exact id, or either with
    /// a context window written `[1m]` or `-1m`. An exact id may end in its
    /// release date. A version that no row has is no match: a saved Opus 4.6
    /// must not become whatever `opus` means now.
    fn row_for<'a>(&self, models: &'a [Value], saved: &str) -> Option<&'a Value> {
        let saved = canonical(saved);
        let saved = match saved.strip_prefix("opusplan") {
            Some(window) => format!("opus{window}"),
            None => saved,
        };
        let spellings: [fn(&str) -> String; 3] =
            [canonical, |id| undated(&canonical(id)), |id| undated(without_window(&canonical(id)))];
        spellings.iter().find_map(|spelled| {
            let wanted = spelled(&saved);
            let has = |row: &&Value, key: &str| row[key].as_str().is_some_and(|id| spelled(id) == wanted);
            models
                .iter()
                .find(|row| has(row, "value"))
                .or_else(|| models.iter().find(|row| row["value"] != "default" && has(row, "resolvedModel")))
                .or_else(|| models.iter().find(|row| has(row, "resolvedModel")))
        })
    }
}

/// A model id in one spelling: lower case, its context window as `[1m]`.
fn canonical(id: &str) -> String {
    let id = id.trim().to_lowercase();
    match id.rsplit_once('-') {
        Some((model, window))
            if window.strip_suffix('m').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) =>
        {
            format!("{model}[{window}]")
        }
        _ => id,
    }
}

fn without_window(id: &str) -> &str {
    if id.ends_with(']') { id.split('[').next().unwrap_or(id) } else { id }
}

/// `claude-opus-4-1-20250805` without its release date, keeping a window.
fn undated(id: &str) -> String {
    let model = without_window(id);
    let window = &id[model.len()..];
    match model.rsplit_once('-') {
        Some((model, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => format!("{model}{window}"),
        _ => id.to_string(),
    }
}

/// The settings of the computer's administrator, which outrank every other.
fn managed_settings() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        return PathBuf::from("/Library/Application Support/ClaudeCode/managed-settings.json");
    }
    #[cfg(target_os = "windows")]
    {
        return std::env::var_os("PROGRAMDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
            .join("ClaudeCode/managed-settings.json");
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        PathBuf::from("/etc/claude-code/managed-settings.json")
    }
}

/// Claude's settings for a new chat on one account: the account's own
/// `settings.json`, then the project's, then managed settings, lowest
/// precedence first. Read only: steering one chat must never rewrite the
/// owner's config.
fn read_owner_settings(account: &Path, project: &Path) -> OwnerSettings {
    let own = std::iter::once(account.join(SETTINGS));
    let of_project = PROJECT_SETTINGS.map(|(_, path)| project.join(path));
    let mut answer = OwnerSettings::default();
    for path in own.chain(of_project).chain([managed_settings()]) {
        let Some(settings) = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|value| value.as_object().cloned())
        else {
            continue;
        };
        if let Some(value) = settings
            .get("model")
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
        {
            answer.model = Some(value.to_string());
        }
        if let Some(value) = settings
            .get("effortLevel")
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
        {
            answer.effort = Some(value.to_string());
        }
        if let Some(value) = settings
            .get("permissions")
            .and_then(Value::as_object)
            .and_then(|permissions| permissions.get("defaultMode"))
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
        {
            answer.permission_mode = Some(value.to_string());
        }
    }
    answer
}

fn json_settings(path: &Path) -> Result<Map<String, Value>, String> {
    if !path.exists() {
        return Ok(Map::new());
    }
    serde_json::from_slice::<Value>(&fs::read(path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?
        .as_object()
        .cloned()
        .ok_or_else(|| format!("{} is not a settings object", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_settings_are_the_account_s_the_project_s_and_the_computer_s() {
        let named = |of| Claude.files(of).into_iter().map(|file| (file.layer, file.path, file.writable)).collect::<Vec<_>>();
        assert_eq!(
            named(SettingsOf::Account(Path::new("/account"))),
            [("user", "/account/settings.json".into(), true), ("managed", managed_settings(), false)]
        );
        assert_eq!(
            named(SettingsOf::Project(Path::new("/project"))),
            [("project", "/project/.claude/settings.json".into(), true), ("local", "/project/.claude/settings.local.json".into(), true)]
        );
    }

    #[test]
    fn a_chat_uses_ateliers_style_and_leaves_the_users_settings_alone() {
        let account = tempfile::tempdir().unwrap();
        let meta = session_meta("shared policy", account.path());
        assert_eq!(meta["atelier"]["sessionPolicy"], "shared policy");
        assert_eq!(meta["claudeCode"]["options"]["settings"]["outputStyle"], "default");
        assert_eq!(meta["systemPrompt"], json!({"type":"preset", "preset":"claude_code", "append":"shared policy"}));
    }

    /// Claude deletes the conversations of the whole account that are older
    /// than `cleanupPeriodDays`: 30 days when nothing sets it, and a project's
    /// settings can set it. What a process is started with comes before both.
    #[test]
    fn only_the_account_says_how_long_its_conversations_are_kept() {
        let account = tempfile::tempdir().unwrap();
        let kept = || {
            let chat = session_meta("", account.path())["claudeCode"]["options"]["settings"]["cleanupPeriodDays"].clone();
            let args = transport::ClaudeSessionOptions::default().command_args(account.path());
            let started = args.windows(2).find(|pair| pair[0] == "--settings").unwrap()[1].clone();
            assert_eq!(serde_json::from_str::<Value>(&started).unwrap()["cleanupPeriodDays"], chat, "every process of an account says the same");
            chat
        };
        assert_eq!(kept(), 3650, "CONVERSATIONS_DELETED Claude's own limit applies");
        fs::write(account.path().join(SETTINGS), r#"{"cleanupPeriodDays":90}"#).unwrap();
        assert_eq!(kept(), 90, "the account's own limit is kept");
    }

    #[test]
    fn a_saved_model_is_found_however_it_is_spelled() {
        let models = json!([
            {"value": "default", "resolvedModel": "claude-opus-5-6"},
            {"value": "opus", "resolvedModel": "claude-opus-5-6"},
            {"value": "claude-opus-5-5", "resolvedModel": "claude-opus-5-5"},
            {"value": "sonnet[1m]", "resolvedModel": "claude-sonnet-5-6[1m]"},
            {"value": "sonnet", "resolvedModel": "claude-sonnet-5-6"},
            {"value": "haiku", "resolvedModel": "claude-haiku-4-5-20251001"},
        ]);
        let row = |saved: &str| {
            Claude.row_for(models.as_array().unwrap(), saved).map(|row| row["value"].as_str().unwrap().to_string())
        };
        for (saved, value) in [
            ("Opus", "opus"),
            ("opus[1m]", "opus"),
            ("opusplan", "opus"),
            ("claude-opus-5-6", "opus"),
            ("claude-opus-5-5-1m", "claude-opus-5-5"),
            ("sonnet-1m", "sonnet[1m]"),
            ("claude-sonnet-5-6[1m]", "sonnet[1m]"),
            ("claude-sonnet-5-6", "sonnet"),
            ("claude-haiku-4-5", "haiku"),
            ("default", "default"),
        ] {
            assert_eq!(row(saved).as_deref(), Some(value), "{saved}");
        }
        assert_eq!(row("claude-opus-4-6"), None, "an older version is not what the alias means now");
    }
}

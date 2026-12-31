//! The two providers of `made_up_provider.rs`: one adapter each, and nothing
//! else anywhere.
//!
//! [`serve`] is not a test. `made_up_provider.rs` starts this program again
//! with its name, because the providers of a process are fixed when it starts.
use atelier::ai_run::FailureKind;
use atelier::launch::Purpose;
use atelier::provider_cli::about::{About, Asks, Badge, Mode, ModeBy, Modes, Program, Ran};
use atelier::provider_cli::account::{Run, Standing};
use atelier::provider_cli::capabilities::{
    Accounts, AgentFiles, Apis, Controls, Defaults, Maintenance, Mcp, Plugins, Prompt, Records, Releases, Settings, SignIn, SignOut, Steer, TerminalChats, Usage, Who,
};
use atelier::provider_cli::failure::Kind;
use atelier::provider_cli::files::{At, Files, Format, Place, SettingsFile, SettingsOf};
use atelier::provider_cli::guidance::Guidance;
use atelier::provider_cli::launch::{AgentProcess, Ask, Bundled, Launch};
use atelier::provider_cli::lines::Message;
use atelier::provider_cli::managed::Managed;
use atelier::provider_cli::mcp::Served;
use atelier::provider_cli::models::{AsOffered, Models};
use atelier::provider_cli::one_shot::{Asked, Failed, Heard, Input, ModelSize, OneShot, Supports};
use atelier::provider_cli::project_code::{CodeFile, ProjectCode};
use atelier::provider_cli::reader::{Form, Plain, Reader, Report, Run as WorkflowRun, Said, TokenTally, Working};
use atelier::provider_cli::usage::{Breakdown, Miss, PlanUsage, PlanWindow, Resets, Severity};
use atelier::provider_cli::{self, installed_at, plain, Account, Availability, CliAdapter, Failure, Support, ADAPTERS};
use atelier::workbench::provider_defaults::{OwnerSettings, ProviderDefaults};
use futures::future::BoxFuture;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[test]
#[ignore = "started by made_up_provider.rs"]
fn serve() {
    let mut providers = ADAPTERS.to_vec();
    providers.extend([&MadeUp as &dyn CliAdapter, &Bare]);
    provider_cli::install(providers).unwrap();
    atelier::app::run(atelier::app::serve(|_| None, false));
}

/// Its program is all a chat needs: it speaks ACP itself.
fn speaks_acp() -> Launch {
    Launch { args: vec!["serve".into()], env: Vec::new(), agent: AgentProcess::Itself }
}

fn here(cli: &dyn CliAdapter) -> Availability {
    let path = installed_at(cli);
    Availability {
        available: path.is_some(),
        reason: path.is_none().then(|| format!("{} is not installed.", cli.about().name)),
        path,
        ..Availability::default()
    }
}

const RAN: Ran = Ran { kind: "run", says: &[] };

struct MadeUp;

static MADE_UP: About = About {
    id: "made-up",
    name: "Made Up",
    spoken: "Made Up",
    cli_name: "Made Up CLI",
    program: Some(Program { name: "mkup", variable: "MKUP_PATH", ran: RAN, env: &[] }),
    install_page: "https://example.com/made-up",
    icon: r#"<svg viewBox="0 0 24 24"><path d="M4 4h16v16H4z"/></svg>"#,
    hue: 300,
    aliases: &["mkup"],
    badge: Badge::Name,
};

static MADE_UP_MODES: Modes = Modes {
    start: "ask",
    known: &[
        Mode { id: "ask", label: "Ask", asks: Asks::Always, by: ModeBy::Request("careful") },
        Mode { id: "reckless", label: "Reckless", asks: Asks::Never, by: ModeBy::Restart },
    ],
};

impl CliAdapter for MadeUp {
    fn about(&self) -> &'static About {
        &MADE_UP
    }

    fn availability(&self) -> BoxFuture<'_, Availability> {
        Box::pin(async { here(self) })
    }

    fn bundled(&self) -> Option<&'static Bundled> {
        None
    }

    fn managed(&self) -> Option<&'static Managed> {
        None
    }

    fn launch(&self, ask: &Ask) -> Result<Launch, String> {
        let mut launch = speaks_acp();
        launch.args.extend((ask.mode == MADE_UP_MODES.full_access_mode()).then(|| "--reckless".into()));
        Ok(launch)
    }

    fn modes(&self) -> &'static Modes {
        &MADE_UP_MODES
    }

    fn apis(&self) -> Support<dyn Apis> {
        Support::No("Made Up has one API.")
    }

    fn models(&self) -> &'static dyn Models {
        &AsOffered { recommended: None }
    }

    fn controls(&self) -> Controls {
        Controls {
            steer: Support::Yes(&Steer::SecondPrompt),
            stop_main: Support::No("Made Up has no subagents."),
            stop_all: Support::No("Made Up has no subagents."),
            stop_subagent: Support::No("Made Up has no subagents."),
            context_breakdown: Support::No("Made Up does not say what fills the context."),
            always_allow: Support::No("Made Up asks every time."),
            plan_by_message: Support::No("Made Up makes no plans."),
        }
    }

    fn guidance(&self) -> Guidance {
        Guidance::FirstMessage
    }

    fn reader(&self) -> Box<dyn Reader> {
        Box::new(MadeUpReader)
    }

    fn after_turn<'a>(&'a self, _: &'a Account, _: Option<&'a str>, told: Option<Failure>) -> BoxFuture<'a, Option<Failure>> {
        Box::pin(async { told })
    }

    fn stored(&self, _: &mut Value) {}

    fn releases(&self) -> Support<dyn Releases> {
        Support::Yes(&MadeUp)
    }

    fn accounts(&self) -> Support<dyn Accounts> {
        Support::Yes(&MadeUp)
    }

    fn usage(&self) -> Support<dyn Usage> {
        Support::Yes(&MadeUp)
    }

    fn defaults(&self) -> Support<dyn Defaults> {
        Support::Yes(&MadeUp)
    }

    fn settings(&self) -> Support<dyn Settings> {
        Support::Yes(&MadeUp)
    }

    fn connectors(&self) -> Served {
        Served::Request
    }

    fn mcp(&self) -> Support<dyn Mcp> {
        Support::No("Made Up has no MCP servers of its own.")
    }

    fn plugins(&self) -> Support<dyn Plugins> {
        Support::No("Made Up has no plugins.")
    }

    fn agent_files(&self) -> Support<dyn AgentFiles> {
        Support::Yes(&MadeUp)
    }

    fn project_code(&self) -> Support<dyn ProjectCode> {
        Support::Yes(&MadeUp)
    }

    fn records(&self) -> Support<dyn Records> {
        Support::No("Made Up keeps no chats that can be read.")
    }

    fn terminal_chats(&self) -> Support<dyn TerminalChats> {
        Support::No("Made Up has no terminal chats.")
    }

    fn maintenance(&self) -> Support<dyn Maintenance> {
        Support::No("Made Up needs no maintenance.")
    }

    fn one_shot(&self) -> Support<dyn OneShot> {
        Support::Yes(&MadeUp)
    }
}

/// Its releases come from a file, named in `MKUP_RELEASED`.
impl Releases for MadeUp {
    fn channel(&self) -> String {
        "latest".into()
    }

    fn latest(&self, _: String) -> BoxFuture<'static, Result<String, String>> {
        Box::pin(async {
            let file = std::env::var_os("MKUP_RELEASED").ok_or("Made Up has no list of releases.")?;
            std::fs::read_to_string(file).map(|version| version.trim().to_string()).map_err(|error| error.to_string())
        })
    }

    fn update(&self) -> &'static [&'static str] {
        &["update"]
    }

    fn version(&self, printed: &str) -> Option<String> {
        plain::first_version(printed)
    }
}

static SIGN_IN: SignIn = SignIn {
    args: &["login"],
    prepare: None,
    page: "https://example.com/",
    one_time_code: |_| None,
    prompts: &[Prompt::code("type the code here:")],
    choice: |_| None,
};

static WHO: Who = Who::Program { args: &["whoami"], in_a_terminal: false, read: whoever };

/// The account is a flag in front of everything else.
impl Accounts for MadeUp {
    fn several(&self) -> Support<()> {
        Support::Yes(&())
    }

    fn system_folder(&self, home: &Path) -> PathBuf {
        home.join(".mkup")
    }

    fn point(&self, folder: &Path, run: &mut Run) -> std::io::Result<()> {
        run.args.insert(0, format!("--home={}", folder.display()).into());
        Ok(())
    }

    fn point_at_system(&self, _: &mut Run) {}

    fn sign_in(&self) -> &'static SignIn {
        &SIGN_IN
    }

    fn sign_out(&self, _: &Account) -> SignOut {
        SignOut::Run(&["logout"])
    }

    fn who(&self) -> &'static Who {
        &WHO
    }

    fn plan(&self, _: &Value) -> Option<String> {
        None
    }

    fn confirm_every_start(&self) -> bool {
        true
    }
}

fn whoever(said: &str, _: &Account) -> Standing {
    match said.trim().strip_prefix("You are ").and_then(|who| who.strip_suffix('.')) {
        Some("nobody") => Standing::SignedOut,
        Some(who) => Standing::SignedIn { who: Some(who.into()), plan: None, how: None },
        None => Standing::Unknown("Made Up did not say who it is.".into()),
    }
}

/// `mkup usage` prints one window a line: its name, then the percent used.
impl Usage for MadeUp {
    fn max_age(&self) -> Duration {
        Duration::from_secs(60)
    }

    fn read<'a>(&'a self, account: &'a Account, _: &'a Path) -> BoxFuture<'a, Result<PlanUsage, Miss>> {
        Box::pin(async move {
            let mut asked = Run::new(&MadeUp)?;
            asked.arg("usage");
            let ready = asked.on(account).await?;
            let answered = ready.command(Purpose::Probe).output().await.map_err(|error| error.to_string())?;
            let windows = String::from_utf8_lossy(&answered.stdout)
                .lines()
                .filter_map(|line| {
                    let (label, percent) = line.rsplit_once(' ')?;
                    let percent = percent.parse().ok()?;
                    Some(PlanWindow {
                        key: label.to_lowercase(),
                        label: label.into(),
                        chip: None,
                        percent: Some(percent),
                        resets_at: None,
                        severity: Severity::of(Some(percent), 80.0, 95.0),
                        span_seconds: None,
                    })
                })
                .collect();
            Ok(PlanUsage { available: true, windows, ..PlanUsage::none(None, "2026-12-01T10:00:00Z".into()) })
        })
    }

    fn saved(&self, _: &Path) -> Option<PlanUsage> {
        None
    }

    fn limits(&self) -> Support<()> {
        Support::Yes(&())
    }

    fn breakdown(&self) -> Support<dyn Breakdown> {
        Support::No("Made Up does not say what the usage was spent on.")
    }

    fn reset(&self) -> Support<dyn Resets> {
        Support::No("Made Up has no usage resets.")
    }
}

/// `shop.json` in the account's folder, and nothing for a project.
impl Settings for MadeUp {
    fn pages(&self) -> &'static str {
        r#"{
            "layers": [{ "id": "shop", "name": "Shop" }],
            "writes": { "account": [{ "layer": "shop", "label": "Shop" }], "project": [] },
            "pages": [{ "id": "counter", "label": "Counter", "groups": [{ "id": "beans", "title": "Beans", "settings": [
                { "key": "grind", "label": "Grind", "control": { "kind": "choice", "choices": [{ "value": "fine", "label": "Fine" }, { "value": "coarse", "label": "Coarse" }] } }
            ] }] }]
        }"#
    }

    fn files(&self, of: SettingsOf) -> Vec<SettingsFile> {
        match of {
            SettingsOf::Account(folder) => vec![SettingsFile { layer: "shop", path: folder.join("shop.json"), format: Format::Json, writable: true }],
            SettingsOf::Project(_) => Vec::new(),
        }
    }
}

impl AgentFiles for MadeUp {
    fn places(&self) -> &'static [Place] {
        static PLACES: &[Place] = &[
            Place::new(At::Account, "instructions", "", Files::Named(&["MADEUP.md"])).creates("MADEUP.md"),
            Place::new(At::Project, "instructions", "", Files::Named(&["MADEUP.md"])).creates("MADEUP.md"),
        ];
        PLACES
    }

    fn agents(&self, _: &Path, _: &Path) -> Vec<Value> {
        Vec::new()
    }
}

/// Each line of `madeup.run` in a repository is a command it runs at the start.
impl ProjectCode for MadeUp {
    fn in_folder(&self, _: &Path, root: &Path) -> Vec<CodeFile> {
        let path = root.join("madeup.run");
        let commands: Vec<_> = std::fs::read_to_string(&path).unwrap_or_default().lines().map(str::to_string).collect();
        if commands.is_empty() { Vec::new() } else { vec![CodeFile { path, commands }] }
    }

    fn leave_out(&self) -> Support<[&'static str]> {
        Support::Yes(&["--no-project-code"])
    }
}

/// `shop.json` in the account's folder.
fn shop(account: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(account.join("shop.json")) {
        Ok(text) => serde_json::from_str(&text).map_err(|error| error.to_string()),
        Err(_) => Ok(json!({})),
    }
}

impl Defaults for MadeUp {
    fn read(&self, account: &Path) -> Result<ProviderDefaults, String> {
        Ok(ProviderDefaults { model: shop(account)?["model"].as_str().map(str::to_string), effort: None, permission_mode: None })
    }

    fn write(&self, account: &Path, kind: &str, value: Option<&str>, _: &[Value]) -> Result<(), String> {
        let mut settings = shop(account)?;
        let all = settings.as_object_mut().ok_or("shop.json holds no settings.")?;
        match value {
            Some(value) => all.insert(kind.into(), json!(value)),
            None => all.remove(kind),
        };
        std::fs::create_dir_all(account).map_err(|error| error.to_string())?;
        std::fs::write(account.join("shop.json"), settings.to_string()).map_err(|error| error.to_string())
    }

    fn refuses(&self, _: &str, _: &str) -> Option<&'static str> {
        None
    }

    fn mode_is_for_every_chat(&self, _: &str) -> bool {
        false
    }

    fn asks_less(&self, _: &Path, _: &str) -> Option<&'static str> {
        None
    }

    fn effort_is_of_its_model(&self) -> bool {
        false
    }

    fn for_chat(&self, account: &Path, _: &Path) -> OwnerSettings {
        OwnerSettings { model: Defaults::read(self, account).ok().and_then(|saved| saved.model), permission_mode: None, effort: None }
    }

    fn row_for<'a>(&self, _: &'a [Value], _: &str) -> Option<&'a Value> {
        None
    }
}

/// Its agent ends a turn that failed like any other, and tells of the failure
/// in words.
struct MadeUpReader;

const EMPTY: &str = "The jar is empty until noon.";

impl Reader for MadeUpReader {
    fn read(&mut self, update: &Value) -> Said {
        Plain.read(update)
    }

    fn message<'a>(&self, role: &str, text: &'a str, over: bool) -> Message<'a> {
        Plain.message(role, text, over)
    }

    fn spent(&self, answer: &Value) -> Option<(TokenTally, &'static str)> {
        Plain.spent(answer)
    }

    fn failure(&self, error: &str) -> Option<Failure> {
        (error == EMPTY).then(|| Failure::new(Kind::Limit, error))
    }

    fn turn_ended(&mut self, _: &Value, said: &str) -> Option<Failure> {
        self.failure(said)
    }

    fn form(&self, schema: &Value) -> Form {
        Plain.form(schema)
    }

    fn kept_in(&mut self, account: &Path, chat: &str) {
        Plain.kept_in(account, chat);
    }

    fn subagents(&mut self, calls: &[String]) -> HashMap<String, Report> {
        Plain.subagents(calls)
    }

    fn working(&mut self, call: &str) -> Working {
        Plain.working(call)
    }

    fn follows(&self) -> bool {
        Plain.follows()
    }

    fn followed(&mut self) -> Vec<WorkflowRun> {
        Plain.followed()
    }
}

/// `mkup once MODEL` reads the prompt and prints the answer.
impl OneShot for MadeUp {
    fn supports(&self) -> Supports {
        Supports::default()
    }

    fn model(&self, _: ModelSize) -> Option<&'static str> {
        None
    }

    fn without_effort(&self) -> &'static [&'static str] {
        &[]
    }

    fn prepare(&self, run: &mut Run, asked: &Asked) -> std::io::Result<Input> {
        run.args(["once", asked.request.model.as_deref().unwrap_or("large-one")]);
        Ok(Input::Whole(asked.request.prompt.clone().into_bytes()))
    }

    fn read(&self, line: &str, heard: &mut Heard) {
        if line == EMPTY {
            heard.failed = Some(Failed { kind: Some(FailureKind::UsageLimit), message: line.into() });
        } else {
            heard.text.push_str(line);
        }
    }

    fn forget(&self, _: Account, _: String) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }
}

/// A provider that can only chat.
struct Bare;

static BARE: About = About {
    id: "bare",
    name: "Bare",
    spoken: "Bare",
    cli_name: "Bare CLI",
    program: Some(Program { name: "bare", variable: "BARE_PATH", ran: RAN, env: &[] }),
    install_page: "https://example.com/bare",
    icon: r#"<svg viewBox="0 0 24 24"><path d="M12 2v20"/></svg>"#,
    hue: 60,
    aliases: &[],
    badge: Badge::Name,
};

static BARE_MODES: Modes = Modes { start: "ask", known: &[Mode { id: "ask", label: "Ask", asks: Asks::Always, by: ModeBy::Request("careful") }] };

impl CliAdapter for Bare {
    fn about(&self) -> &'static About {
        &BARE
    }

    fn availability(&self) -> BoxFuture<'_, Availability> {
        Box::pin(async { here(self) })
    }

    fn bundled(&self) -> Option<&'static Bundled> {
        None
    }

    fn managed(&self) -> Option<&'static Managed> {
        None
    }

    fn launch(&self, _: &Ask) -> Result<Launch, String> {
        Ok(speaks_acp())
    }

    fn modes(&self) -> &'static Modes {
        &BARE_MODES
    }

    fn apis(&self) -> Support<dyn Apis> {
        Support::No("Bare has one API.")
    }

    fn models(&self) -> &'static dyn Models {
        &AsOffered { recommended: None }
    }

    fn controls(&self) -> Controls {
        Controls {
            steer: Support::No("Bare takes one message at a time."),
            stop_main: Support::No("Bare has no subagents."),
            stop_all: Support::No("Bare has no subagents."),
            stop_subagent: Support::No("Bare has no subagents."),
            context_breakdown: Support::No("Bare does not say what fills the context."),
            always_allow: Support::No("Bare asks every time."),
            plan_by_message: Support::No("Bare makes no plans."),
        }
    }

    fn guidance(&self) -> Guidance {
        Guidance::No("Bare takes no instructions from Atelier.")
    }

    fn reader(&self) -> Box<dyn Reader> {
        Box::new(Plain)
    }

    fn after_turn<'a>(&'a self, _: &'a Account, _: Option<&'a str>, told: Option<Failure>) -> BoxFuture<'a, Option<Failure>> {
        Box::pin(async { told })
    }

    fn stored(&self, _: &mut Value) {}

    fn releases(&self) -> Support<dyn Releases> {
        Support::No("Bare is updated by hand.")
    }

    fn accounts(&self) -> Support<dyn Accounts> {
        Support::No("Bare has no accounts.")
    }

    fn usage(&self) -> Support<dyn Usage> {
        Support::No("Bare has no usage limits.")
    }

    fn defaults(&self) -> Support<dyn Defaults> {
        Support::No("Bare keeps no defaults.")
    }

    fn settings(&self) -> Support<dyn Settings> {
        Support::No("Bare has no settings.")
    }

    fn connectors(&self) -> Served {
        Served::Request
    }

    fn mcp(&self) -> Support<dyn Mcp> {
        Support::No("Bare has no MCP servers of its own.")
    }

    fn plugins(&self) -> Support<dyn Plugins> {
        Support::No("Bare has no plugins.")
    }

    fn agent_files(&self) -> Support<dyn AgentFiles> {
        Support::No("Bare reads no instruction files.")
    }

    fn project_code(&self) -> Support<dyn ProjectCode> {
        Support::No("Bare runs nothing from a repository.")
    }

    fn records(&self) -> Support<dyn Records> {
        Support::No("Bare keeps no chats.")
    }

    fn terminal_chats(&self) -> Support<dyn TerminalChats> {
        Support::No("Bare keeps no chats.")
    }

    fn maintenance(&self) -> Support<dyn Maintenance> {
        Support::No("Bare needs no maintenance.")
    }

    fn one_shot(&self) -> Support<dyn OneShot> {
        Support::No("Bare cannot answer outside a chat.")
    }
}

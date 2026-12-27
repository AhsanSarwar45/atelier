//! The two providers of `made_up_provider.rs`: one adapter each, and nothing
//! else anywhere.
//!
//! [`serve`] is not a test. `made_up_provider.rs` starts this program again
//! with its name, because the providers of a process are fixed when it starts.
use atelier::ai_run::FailureKind;
use atelier::provider_cli::about::{About, Asks, Badge, Mode, Modes, Program};
use atelier::provider_cli::capabilities::{Accounts, AgentFiles, Controls, Defaults, Mcp, Plugins, Releases, Settings, Usage};
use atelier::provider_cli::one_shot::{Asked, Failed, Heard, OneShot, Supports};
use atelier::provider_cli::{self, installed_at, plain, Availability, CliAdapter, Support, ADAPTERS};
use atelier::workbench::provider_defaults::{OwnerSettings, ProviderDefaults};
use futures::future::BoxFuture;
use serde_json::{json, Value};
use std::path::Path;

#[test]
#[ignore = "started by made_up_provider.rs"]
fn serve() {
    let mut providers = ADAPTERS.to_vec();
    providers.extend([&MadeUp as &dyn CliAdapter, &Bare]);
    provider_cli::install(providers).unwrap();
    atelier::app::run(atelier::app::serve(false));
}

/// Its program is all a chat needs: it speaks ACP itself.
fn here(cli: &dyn CliAdapter) -> Availability {
    let path = installed_at(cli);
    Availability {
        available: path.is_some(),
        reason: path.is_none().then(|| format!("{} is not installed.", cli.about().name)),
        path,
        ..Availability::default()
    }
}

struct MadeUp;

static MADE_UP: About = About {
    id: "made-up",
    name: "Made Up",
    spoken: "Made Up",
    cli_name: "Made Up CLI",
    program: Some(Program { name: "mkup", variable: "MKUP_PATH" }),
    install_page: "https://example.com/made-up",
    icon: r#"<svg viewBox="0 0 24 24"><path d="M4 4h16v16H4z"/></svg>"#,
    hue: 300,
    aliases: &["mkup"],
    badge: Badge::Name,
};

static MADE_UP_MODES: Modes = Modes {
    start: "ask",
    known: &[
        Mode { id: "ask", label: "Ask", asks: Asks::Always },
        Mode { id: "reckless", label: "Reckless", asks: Asks::Never },
    ],
};

impl CliAdapter for MadeUp {
    fn about(&self) -> &'static About {
        &MADE_UP
    }

    fn availability(&self) -> BoxFuture<'_, Availability> {
        Box::pin(async { here(self) })
    }

    fn modes(&self) -> &'static Modes {
        &MADE_UP_MODES
    }

    fn controls(&self) -> Controls {
        Controls {
            steer: Support::Yes(&()),
            stop_subagent: Support::No("Made Up has no subagents."),
            context_breakdown: Support::No("Made Up does not say what fills the context."),
            always_allow: Support::No("Made Up asks every time."),
        }
    }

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

    fn mcp(&self) -> Support<dyn Mcp> {
        Support::No("Made Up has no MCP servers of its own.")
    }

    fn plugins(&self) -> Support<dyn Plugins> {
        Support::No("Made Up has no plugins.")
    }

    fn agent_files(&self) -> Support<dyn AgentFiles> {
        Support::Yes(&MadeUp)
    }

    fn records(&self) -> Support<()> {
        Support::No("Made Up keeps no chats that can be read.")
    }

    fn terminal_chats(&self) -> Support<()> {
        Support::No("Made Up has no terminal chats.")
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

impl Accounts for MadeUp {
    fn several(&self) -> Support<()> {
        Support::Yes(&())
    }
}

impl Usage for MadeUp {
    fn breakdown(&self) -> Support<()> {
        Support::No("Made Up does not say what the usage was spent on.")
    }

    fn reset(&self) -> Support<()> {
        Support::No("Made Up has no usage resets.")
    }
}

impl Settings for MadeUp {
    fn page(&self) -> &'static str {
        MADE_UP.name
    }
}

impl AgentFiles for MadeUp {
    fn instructions(&self) -> &'static [&'static str] {
        &["MADEUP.md"]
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

    fn write(&self, account: &Path, kind: &str, value: Option<&str>) -> Result<(), String> {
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

    fn for_chat(&self, account: &Path, _: &Path) -> OwnerSettings {
        OwnerSettings { model: Defaults::read(self, account).ok().and_then(|saved| saved.model), permission_mode: None, effort: None }
    }

    fn row_for<'a>(&self, _: &'a [Value], _: &str) -> Option<&'a Value> {
        None
    }
}

/// `mkup once MODEL` reads the prompt and prints the answer.
impl OneShot for MadeUp {
    fn supports(&self) -> Supports {
        Supports::default()
    }

    fn prepare(&self, command: &mut tokio::process::Command, asked: &Asked) -> std::io::Result<Vec<u8>> {
        command.args(["once", asked.request.model.as_deref().unwrap_or("large-one")]);
        Ok(asked.request.prompt.clone().into_bytes())
    }

    fn read(&self, line: &str, heard: &mut Heard) {
        if line == "The jar is empty until noon." {
            heard.failed = Some(Failed { kind: Some(FailureKind::UsageLimit), message: line.into() });
        } else {
            heard.text.push_str(line);
        }
    }
}

/// A provider that can only chat.
struct Bare;

static BARE: About = About {
    id: "bare",
    name: "Bare",
    spoken: "Bare",
    cli_name: "Bare CLI",
    program: Some(Program { name: "bare", variable: "BARE_PATH" }),
    install_page: "https://example.com/bare",
    icon: r#"<svg viewBox="0 0 24 24"><path d="M12 2v20"/></svg>"#,
    hue: 60,
    aliases: &[],
    badge: Badge::Name,
};

static BARE_MODES: Modes = Modes { start: "ask", known: &[Mode { id: "ask", label: "Ask", asks: Asks::Always }] };

impl CliAdapter for Bare {
    fn about(&self) -> &'static About {
        &BARE
    }

    fn availability(&self) -> BoxFuture<'_, Availability> {
        Box::pin(async { here(self) })
    }

    fn modes(&self) -> &'static Modes {
        &BARE_MODES
    }

    fn controls(&self) -> Controls {
        Controls {
            steer: Support::No("Bare takes one message at a time."),
            stop_subagent: Support::No("Bare has no subagents."),
            context_breakdown: Support::No("Bare does not say what fills the context."),
            always_allow: Support::No("Bare asks every time."),
        }
    }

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

    fn mcp(&self) -> Support<dyn Mcp> {
        Support::No("Bare has no MCP servers of its own.")
    }

    fn plugins(&self) -> Support<dyn Plugins> {
        Support::No("Bare has no plugins.")
    }

    fn agent_files(&self) -> Support<dyn AgentFiles> {
        Support::No("Bare reads no instruction files.")
    }

    fn records(&self) -> Support<()> {
        Support::No("Bare keeps no chats.")
    }

    fn terminal_chats(&self) -> Support<()> {
        Support::No("Bare keeps no chats.")
    }

    fn one_shot(&self) -> Support<dyn OneShot> {
        Support::No("Bare cannot answer outside a chat.")
    }
}

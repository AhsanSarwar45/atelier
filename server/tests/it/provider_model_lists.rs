//! The model lists follow the installed provider CLI. Whenever a CLI changes,
//! through the app or outside it, every place that offers its models offers
//! the new ones: a chat on screen, connected or stopped, a working chat once
//! its turn ends, and the lists for workers and settings.
//!
//! The real app runs against stand-in CLIs and the stand-in agent in
//! `tests/fixtures/provider-models`, which offers the models of the CLI it was
//! started on. Nothing here opens the chat again or sends it a message after
//! the CLI changes.
use futures::StreamExt;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const OLD: &[&str] = &["model-old", "model-kept"];
const NEW: &[&str] = &["model-new", "model-kept"];
/// Long enough for the app to notice a changed CLI and ask it for its models.
const SOON: Duration = Duration::from_secs(25);

pub(crate) struct App {
    running: Child,
    port: u16,
    tools: PathBuf,
    pub(crate) project: Value,
    _scratch: tempfile::TempDir,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.running.kill();
        let _ = self.running.wait();
    }
}

/// A CLI that prints its version and models, and whose `update` installs the
/// program beside it named `<name>.next`.
fn write_cli(path: &Path, version: &str, models: &[&str]) {
    write_cli_rows(path, version, &json!(models));
}

fn write_cli_rows(path: &Path, version: &str, models: &Value) {
    let script = format!(
        "#!/bin/sh\ncase \"$1\" in\n  --version) echo '{version}' ;;\n  models) echo '{}' ;;\n  update) mv \"$0.next\" \"$0\" ;;\n  *) exit 2 ;;\nesac\n",
        models
    );
    let fresh = path.with_extension("fresh");
    std::fs::write(&fresh, script).unwrap();
    std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::rename(&fresh, path).unwrap();
}

pub(crate) async fn app() -> App {
    let scratch = tempfile::tempdir().unwrap();
    let [data, home, tools, folder] = ["data", "home", "tools", "project"].map(|name| scratch.path().join(name));
    for path in [&data, &home.join(".claude"), &home.join(".codex"), &tools, &folder] {
        std::fs::create_dir_all(path).unwrap();
    }
    crate::database_fixture::seed(&data);
    write_cli(&tools.join("claude"), "1.0.0", OLD);
    write_cli(&tools.join("codex"), "0.5.0", OLD);
    let agent = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/provider-models/agent");
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut program = Command::new(env!("CARGO_BIN_EXE_atelier"));
    for (name, _) in std::env::vars() {
        if ["ATELIER_", "BEADS_", "CLAUDE", "CODEX", "ANTHROPIC_"].iter().any(|prefix| name.starts_with(prefix)) {
            program.env_remove(name);
        }
    }
    let mut running = program
        .args(["run", "--no-browser"])
        .envs(crate::no_installed_programs())
        .env("ATELIER_DATA_DIR", &data)
        .env("XDG_DATA_HOME", &data)
        .env("HOME", &home)
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("CODEX_HOME", home.join(".codex"))
        .env("CLAUDE_PATH", tools.join("claude"))
        .env("CODEX_PATH", tools.join("codex"))
        .env("ATELIER_ACP_CLAUDE_PATH", &agent)
        .env("ATELIER_ACP_CODEX_PATH", &agent)
        // Nothing listens here: these checks need no latest version.
        .env("ATELIER_NPM_REGISTRY", "http://127.0.0.1:9")
        .env("BEADS_WEB_HOST", "127.0.0.1")
        .env("BEADS_WEB_PORT", port.to_string())
        .env("ATELIER_PORT", port.to_string())
        .stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().unwrap();
    let out = running.stdout.take().unwrap();
    let (tell, said) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if tell.send(line).is_err() {
                return;
            }
        }
    });
    while !said.recv_timeout(Duration::from_secs(90)).expect("the app says Ready.").contains("Ready.") {}
    let mut app = App { running, port, tools, project: Value::Null, _scratch: scratch };
    let made = reqwest::Client::new().post(app.url("/api/projects"))
        .json(&json!({"name": "Model lists", "path": folder, "isTest": true})).send().await.unwrap();
    app.project = made.json().await.unwrap();
    app
}

impl App {
    pub(crate) fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub(crate) async fn command(&self, body: Value) -> Value {
        let response = reqwest::Client::new().post(self.url("/api/workbench/command")).json(&body).send().await.unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        assert!(status.is_success(), "{body} answered {status} {text}");
        serde_json::from_str(&text).unwrap()
    }

    /// A connected chat, idle, whose agent runs the CLI installed now.
    pub(crate) async fn chat(&self, provider: &str) -> String {
        let made = self.command(json!({
            "type": "session.start", "provider": provider, "projectId": self.project["id"],
            "projectPath": self.project["path"], "cwd": self.project["path"], "permissionMode": "default",
        })).await;
        made["id"].as_str().or(made["sessionId"].as_str()).unwrap_or_else(|| panic!("no chat id in {made}")).to_string()
    }

    /// Someone updates the CLI in a terminal.
    fn install(&self, provider: &str, models: &[&str]) {
        write_cli(&self.tools.join(provider), "1.1.0", models);
    }

    /// The same, for rows that are aliases.
    pub(crate) fn install_rows(&self, provider: &str, models: &Value) {
        write_cli_rows(&self.tools.join(provider), "1.1.0", models);
    }

    pub(crate) fn home(&self) -> PathBuf {
        self._scratch.path().join("home")
    }

    /// What the agents of this app wrote down.
    pub(crate) fn agents(&self) -> Vec<Value> {
        std::fs::read_to_string(self.tools.join("agent.log")).unwrap_or_default()
            .lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    pub(crate) async fn worker_models(&self, chat: &str, provider: &str) -> Vec<String> {
        names(&self.command(json!({"type": "workers.models", "sessionId": chat, "provider": provider, "profileId": null})).await["models"])
    }

    /// What the chat list does: asks every provider for its saved chats.
    pub(crate) async fn list_saved_chats(&self) {
        let path = self.project["path"].as_str().unwrap();
        let answer = reqwest::Client::new().get(self.url("/api/workbench/restore")).query(&[("path", path)]).send().await.unwrap();
        assert!(answer.status().is_success(), "the chat list answered {}", answer.status());
    }

    pub(crate) async fn watch(&self, query: &str) -> Screen {
        let (socket, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{}/api/live?{query}", self.port)).await.unwrap();
        Screen { socket }
    }

    /// A window told of every change from now on.
    pub(crate) async fn window(&self) -> Screen {
        let mut screen = self.watch("changes=1").await;
        screen.until("the first revision", SOON, |tag, said| (tag == "changes" && said["rev"].is_number()).then_some(())).await;
        screen
    }
}

fn names(models: &Value) -> Vec<String> {
    models.as_array().map(|list| list.iter().filter_map(|model| model["value"].as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// The connection of a window that is open on something.
pub(crate) struct Screen {
    socket: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
}

impl Screen {
    /// Reads frames until `found` answers, or says what it waited for.
    async fn until<T>(&mut self, what: &str, within: Duration, mut found: impl FnMut(&str, &Value) -> Option<T>) -> T {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let frame = tokio::time::timeout(left, self.socket.next()).await.unwrap_or_else(|_| panic!("never saw {what}"));
            let Ok(text) = frame.expect("the connection stays open").unwrap().into_text() else { continue };
            let Ok(frame) = serde_json::from_str::<Value>(&text) else { continue };
            let said = serde_json::from_str::<Value>(frame["data"].as_str().unwrap_or_default()).unwrap_or(Value::Null);
            if let Some(answer) = found(frame["tag"].as_str().unwrap_or_default(), &said) {
                return answer;
            }
        }
    }

    /// The next change of a provider's models this window is told of.
    pub(crate) async fn models_change(&mut self) -> Value {
        self.until("a models change", SOON, |tag, said| {
            (tag == "changes").then(|| said["changed"].as_array()?.iter().find(|change| change["kind"] == "models").cloned()).flatten()
        }).await
    }

    /// Waits until the chat's model menu offers exactly `models`.
    async fn offers(&mut self, models: &[&str]) {
        let mut last = Vec::new();
        self.until(&format!("the model menu offer {models:?}"), SOON, |_, said| {
            let menu = if said["type"] == "session.menu" { said } else { said.get("menu")? };
            let offered = names(&menu["models"]);
            if !offered.is_empty() {
                last = offered;
            }
            (last == models).then_some(())
        }).await;
    }
}

pub(crate) async fn eventually(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    let deadline = Instant::now() + SOON;
    while !ready().await {
        assert!(Instant::now() < deadline, "never saw {what}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn connected_chat_follows(provider: &str) {
    let app = app().await;
    let chat = app.chat(provider).await;
    let mut screen = app.watch(&format!("chat={chat}&since=0")).await;
    screen.offers(OLD).await;
    app.install(provider, NEW);
    screen.offers(NEW).await;
    let last = app.agents().pop().unwrap();
    assert_eq!(last["event"], "resume", "the same conversation continues on the new CLI: {last}");
    assert!(app.agents().iter().all(|entry| entry["event"] != "prompt"), "an idle chat is sent nothing");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connected_claude_chat_on_screen_offers_the_new_models() {
    connected_chat_follows("claude").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connected_codex_chat_on_screen_offers_the_new_models() {
    connected_chat_follows("codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_chat_on_screen_offers_the_new_models() {
    let app = app().await;
    let chat = app.chat("claude").await;
    app.command(json!({"type": "session.stop", "sessionId": chat})).await;
    let mut screen = app.watch(&format!("chat={chat}&since=0")).await;
    screen.offers(OLD).await;
    // Opening it may have asked the old CLI already; that answer has to be in,
    // or it would be the new CLI's by accident.
    let mut asked = usize::MAX;
    eventually("the first questions answered", async || {
        tokio::time::sleep(Duration::from_secs(2)).await;
        std::mem::replace(&mut asked, app.agents().len()) == app.agents().len()
    }).await;
    app.install("claude", NEW);
    screen.offers(NEW).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_chat_opened_later_offers_the_new_models() {
    let app = app().await;
    let chat = app.chat("claude").await;
    app.command(json!({"type": "session.stop", "sessionId": chat})).await;
    app.install("claude", NEW);
    app.watch(&format!("chat={chat}&since=0")).await.offers(NEW).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_working_chat_finishes_its_turn_before_it_offers_the_new_models() {
    let app = app().await;
    let chat = app.chat("claude").await;
    let mut screen = app.watch(&format!("chat={chat}&since=0")).await;
    screen.offers(OLD).await;
    app.command(json!({"type": "prompt.send", "sessionId": chat, "text": "hold"})).await;
    eventually("the turn start", async || app.agents().iter().any(|entry| entry["event"] == "prompt")).await;
    let before = app.agents().len();

    app.install("claude", NEW);
    // The app has noticed once another reader of the same list has the new one.
    eventually("the new models for workers", async || app.worker_models(&chat, "claude").await == NEW).await;
    let meanwhile: Vec<Value> = app.agents().split_off(before).into_iter()
        .filter(|entry| entry["event"] == "steer" || entry["event"] == "cancel").collect();
    assert!(meanwhile.is_empty(), "a working chat is not interrupted: {meanwhile:?}");
    // Its agent still runs the old CLI and has announced itself again since.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(app.worker_models(&chat, "claude").await, NEW, "an agent on the old CLI does not bring the old models back");

    std::fs::write(app.tools.join("finish"), "").unwrap();
    screen.offers(NEW).await;
    let agents = app.agents();
    assert!(agents.iter().any(|entry| entry["event"] == "finished"), "the turn ran to its end: {agents:?}");
    assert_eq!(agents.iter().filter(|entry| entry["event"] == "prompt").count(), 1, "nothing was sent for the user: {agents:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn updating_through_the_app_offers_the_new_models() {
    let app = app().await;
    let chat = app.chat("claude").await;
    let mut screen = app.watch(&format!("chat={chat}&since=0")).await;
    screen.offers(OLD).await;
    write_cli(&app.tools.join("claude.next"), "1.1.0", NEW);
    let started = reqwest::Client::new().post(app.url("/api/providers/claude/update")).send().await.unwrap();
    assert_eq!(started.status(), 202, "the update starts");
    screen.offers(NEW).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_lists_for_workers_and_settings_come_from_the_installed_cli() {
    let app = app().await;
    let chat = app.chat("claude").await;
    eventually("the first models for workers", async || app.worker_models(&chat, "claude").await == OLD).await;
    app.command(json!({"type": "session.stop", "sessionId": chat})).await;
    app.install("claude", NEW);
    assert_eq!(app.worker_models(&chat, "claude").await, NEW, "the list for workers");
    let settings = app.command(json!({"type": "provider.models", "provider": "claude", "profileId": null})).await;
    assert_eq!(names(&settings["models"]), NEW, "the list for settings");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_window_is_told_when_a_cli_changes() {
    let app = app().await;
    let mut screen = app.window().await;
    app.install("codex", NEW);
    let changed = screen.models_change().await;
    assert_eq!(changed["key"], "codex", "only the CLI that changed is named: {changed}");
}

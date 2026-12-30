//! The real app with Antigravity's CLI installed, for the `agy_*` tests.
//!
//! Only the CLI is a stand-in: `tests/fixtures/agy/agy` answers with the
//! messages the real one sent. No network, account or model is needed, and
//! nothing outside a temporary folder is read or written.
use futures::StreamExt;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

pub(crate) const PROVIDER: &str = "antigravity";
/// Who the computer's own account is signed in as.
pub(crate) const FIRST: &str = "first@example.com";
pub(crate) const SECOND: &str = "second@example.com";
const SOON: Duration = Duration::from_secs(20);

pub(crate) struct App {
    running: Child,
    client: reqwest::Client,
    pub(crate) port: u16,
    pub(crate) root: PathBuf,
    pub(crate) project: Value,
    _scratch: tempfile::TempDir,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.running.kill();
        let _ = self.running.wait();
    }
}

/// An app whose computer is signed in to Antigravity.
pub(crate) async fn app() -> App {
    app_with(|_| {}).await
}

/// The same, after `prepare` changed the folder everything lives in:
/// `home` with `project` in it, `agy` (what the stand-in keeps), `tools`, and
/// `bin`, whose programs are found before the computer's own.
pub(crate) async fn app_with(prepare: impl FnOnce(&Path)) -> App {
    let app = any_app(prepare).await;
    let offered = app.command(json!({"type": "providers.list"})).await;
    assert!(
        offered["providers"].as_array().unwrap().iter().any(|provider| provider["provider"] == PROVIDER),
        "Atelier does not offer the provider {PROVIDER}"
    );
    app
}

/// The app, whichever providers it offers.
pub(crate) async fn any_app(prepare: impl FnOnce(&Path)) -> App {
    let mut program = Command::new(env!("CARGO_BIN_EXE_atelier"));
    program.args(["run", "--no-browser"]);
    app_from(program, |root, _| prepare(root)).await.expect("the app says Ready.")
}

/// The app as `program` starts it, or nothing when it ends before it is ready.
pub(crate) async fn app_from(program: Command, prepare: impl FnOnce(&Path, &mut Command)) -> Option<App> {
    app_at(tempfile::tempdir().unwrap(), program, prepare).await
}

/// The same, in a folder of the caller's.
pub(crate) async fn app_at(scratch: tempfile::TempDir, mut program: Command, prepare: impl FnOnce(&Path, &mut Command)) -> Option<App> {
    let root = scratch.path().canonicalize().unwrap();
    for folder in ["data", "home/.claude", "home/.codex", "home/.gemini", "home/project", "tools", "bin", "agy"] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
    }
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::copy(fixtures.join("agy/agy"), root.join("tools/agy")).unwrap();
    for (tool, version) in [("claude", "1.0.0"), ("codex", "0.5.0")] {
        let program = root.join("tools").join(tool);
        std::fs::write(&program, format!("#!/bin/sh\ncase \"$1\" in\n  --version) echo '{version}' ;;\n  models) echo '[\"model-one\"]' ;;\n  *) exit 2 ;;\nesac\n")).unwrap();
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    write(&root.join("agy/keyring.json"), &json!({"email": FIRST, "plan": "Google AI Pro"}).to_string());
    let git = Command::new("git").args(["init", "-q", "-b", "main"]).arg(root.join("home/project")).status().unwrap();
    assert!(git.success(), "the project is a repository");
    prepare(&root, &mut program);
    crate::database_fixture::seed(&root.join("data"));

    let maker = maker(root.join("agy"));
    let other_agent = fixtures.join("provider-models/agent");
    for (name, _) in std::env::vars() {
        if ["ATELIER_", "BEADS_", "CLAUDE", "CODEX", "ANTHROPIC_", "AGY_", "GEMINI_", "GOOGLE_"].iter().any(|prefix| name.starts_with(prefix)) {
            program.env_remove(name);
        }
    }
    let path = std::env::join_paths(std::iter::once(root.join("bin")).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))).unwrap();
    program
        .envs(crate::no_installed_programs())
        .env("PATH", path)
        .env("ATELIER_DATA_DIR", root.join("data"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("HOME", root.join("home"))
        .env("CLAUDE_CONFIG_DIR", root.join("home/.claude"))
        .env("CODEX_HOME", root.join("home/.codex"))
        .env("CLAUDE_PATH", root.join("tools/claude"))
        .env("CODEX_PATH", root.join("tools/codex"))
        .env("ATELIER_ACP_CLAUDE_PATH", &other_agent)
        .env("ATELIER_ACP_CODEX_PATH", &other_agent)
        .env("AGY_PATH", root.join("tools/agy"))
        .env("AGY_FAKE_DIR", root.join("agy"))
        .env("ATELIER_AGY_RELEASES", format!("{maker}/latest"))
        .env("ATELIER_AGY_MARKETPLACE", format!("{maker}/marketplace.md"))
        .env("ATELIER_NPM_REGISTRY", "http://127.0.0.1:9")
        .env("BEADS_WEB_HOST", "127.0.0.1")
        .stdout(Stdio::piped());
    let (running, port) = loop {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let log = root.join("app.log");
        program.env("BEADS_WEB_PORT", port.to_string()).env("ATELIER_PORT", port.to_string()).stderr(std::fs::File::create(&log).unwrap());
        if let Some(running) = ready(program.spawn().unwrap()) {
            break (running, port);
        }
        // Another test can take the port before the app does.
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            eprintln!("the app ended: {}", std::fs::read_to_string(log).unwrap_or_default());
            return None;
        }
    };
    let mut app = App {
        running, port, root, client: reqwest::Client::new(), project: Value::Null, _scratch: scratch,
    };
    app.project = app.post("/api/projects", json!({"name": "Antigravity", "path": app.work(), "isTest": true})).await;
    Some(app)
}

/// The app once it says it is ready, or nothing when it ends before that.
fn ready(mut running: Child) -> Option<Child> {
    let out = running.stdout.take().unwrap();
    let (tell, said) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if tell.send(line).is_err() {
                return;
            }
        }
    });
    loop {
        match said.recv_timeout(Duration::from_secs(60)) {
            Ok(line) if line.contains("Ready.") => return Some(running),
            Ok(_) => {}
            Err(_) => {
                let _ = running.kill();
                let _ = running.wait();
                return None;
            }
        }
    }
}

/// The maker's addresses: the newest release, and the page of the marketplaces
/// when the test wrote one.
fn maker(held: PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().map_while(Result::ok) {
            let mut asked = [0; 4096];
            let length = stream.read(&mut asked).unwrap_or(0);
            let (kind, body) = if asked[..length].starts_with(b"GET /marketplace.md") {
                ("text/markdown", std::fs::read_to_string(held.join("marketplace.md")).unwrap_or_default())
            } else {
                let newest = std::fs::read_to_string(held.join("latest")).unwrap_or_else(|_| "1.6.4".into());
                ("application/json", json!({"version": newest.trim(), "url": "http://127.0.0.1:9/agy", "sha512": ""}).to_string())
            };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    address
}

pub(crate) fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

pub(crate) fn read_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|why| panic!("{}: {why}", path.display()));
    serde_json::from_str(&text).unwrap()
}

pub(crate) async fn eventually(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    let deadline = Instant::now() + SOON;
    while !ready().await {
        assert!(Instant::now() < deadline, "never saw {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

impl App {
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// What the app answers, refusals included.
    pub(crate) async fn ask(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = self.client.request(method, self.url(path));
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }

    pub(crate) async fn get(&self, path: &str) -> Value {
        let (status, answer) = self.ask(reqwest::Method::GET, path, None).await;
        assert!((200..300).contains(&status), "GET {path} answered {status} {answer}");
        answer
    }

    pub(crate) async fn post(&self, path: &str, body: Value) -> Value {
        let (status, answer) = self.ask(reqwest::Method::POST, path, Some(body.clone())).await;
        assert!((200..300).contains(&status), "{path} {body} answered {status} {answer}");
        answer
    }

    pub(crate) async fn command(&self, body: Value) -> Value {
        self.post("/api/workbench/command", body).await
    }

    /// A command about Antigravity's computer account.
    pub(crate) async fn account(&self, kind: &str, more: Value) -> Value {
        let mut body = json!({"type": kind, "provider": PROVIDER, "scope": "account"});
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.command(body).await
    }

    /// The same command about the project.
    pub(crate) async fn in_project(&self, kind: &str, more: Value) -> Value {
        let mut about = json!({"scope": "project", "projectPath": self.project["path"]});
        about.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.account(kind, about).await
    }

    /// The error a command is refused with.
    pub(crate) async fn refusal(&self, body: Value) -> String {
        let (status, answer) = self.ask(reqwest::Method::POST, "/api/workbench/command", Some(body.clone())).await;
        assert!(status >= 400, "{body} was not refused: {answer}");
        answer["error"].as_str().unwrap_or_default().to_string()
    }

    /// What the stand-in wrote down, one entry for each thing that happened.
    pub(crate) fn log(&self) -> Vec<Value> {
        std::fs::read_to_string(self.root.join("agy/log.jsonl")).unwrap_or_default()
            .lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    pub(crate) fn events(&self, event: &str) -> Vec<Value> {
        self.log().into_iter().filter(|entry| entry["event"] == event).collect()
    }

    /// Read the chats into the search index now. The app does it in the
    /// background, from a minute after it started.
    pub(crate) fn index_chats(&self) {
        let data = self.root.join("data");
        let index = atelier::workbench::search_index::SearchIndex::open(&data.join("search.db"), &data.join("workbench.db"), std::sync::Arc::new(|_| Vec::new()));
        index.unwrap().refresh().unwrap();
    }

    /// The project's folder.
    pub(crate) fn work(&self) -> PathBuf {
        self.root.join("home/project")
    }

    /// The folder of the computer's own account.
    pub(crate) fn gemini(&self) -> PathBuf {
        self.root.join("home/.gemini")
    }

    pub(crate) fn start_command(&self, more: Value) -> Value {
        let mut body = json!({
            "type": "session.start", "provider": PROVIDER, "projectId": self.project["id"],
            "projectPath": self.project["path"], "cwd": self.project["path"], "permissionMode": "default",
        });
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        body
    }

    pub(crate) async fn chat(&self) -> Chat<'_> {
        self.chat_with(json!({})).await
    }

    /// A started chat, open on a screen.
    pub(crate) async fn chat_with(&self, more: Value) -> Chat<'_> {
        let made = self.command(self.start_command(more)).await;
        self.open(made["id"].as_str().unwrap_or_else(|| panic!("no chat id in {made}"))).await
    }

    pub(crate) async fn open(&self, id: &str) -> Chat<'_> {
        let address = format!("ws://127.0.0.1:{}/api/live?chat={id}&since=0", self.port);
        let (socket, _) = tokio_tungstenite::connect_async(address).await.unwrap();
        let mut chat = Chat { app: self, id: id.to_string(), socket, drawn: Value::Null, busy: false };
        while chat.drawn.is_null() {
            let (tag, said) = chat.frame("the chat").await;
            assert_ne!(tag, "chat.error", "{said}");
            if tag == "chat.snapshot" {
                chat.drawn = said;
            }
        }
        chat
    }

    /// The chat as a window that opens it now draws it.
    pub(crate) async fn drawn(&self, id: &str) -> Value {
        self.open(id).await.drawn
    }

    pub(crate) async fn saved(&self, id: &str) -> Value {
        self.get("/api/workbench/sessions").await.as_array().unwrap().iter()
            .find(|row| row["id"] == id).cloned().unwrap_or(Value::Null)
    }

    /// Adds an account and signs it in with the code from the browser.
    pub(crate) async fn second_account(&self) -> String {
        let made = self.command(json!({"type": "profile.create", "provider": PROVIDER, "name": "Second"})).await;
        let id = made["profile"]["id"].as_str().unwrap().to_string();
        self.sign_in(&id, "second").await;
        id
    }

    pub(crate) async fn sign_in(&self, account: &str, person: &str) {
        let step = |kind: &str| json!({"type": kind, "provider": PROVIDER, "profileId": account});
        self.command(step("profile.signin.start")).await;
        eventually("the link to sign in", async || {
            let now = self.command(step("profile.signin.read")).await;
            assert_ne!(now["state"], "failed", "{now}");
            now["state"] == "paste-the-code" && now["url"].as_str().is_some_and(|url| url.starts_with("https://accounts.google.com/"))
        }).await;
        let mut paste = step("profile.signin.paste");
        paste["code"] = json!(format!("code-for-{person}"));
        self.command(paste).await;
        let mut asked = Value::Null;
        eventually("the question which plan", async || {
            asked = self.command(step("profile.signin.read")).await;
            assert_ne!(asked["state"], "failed", "{asked}");
            asked["state"] == "choose"
        }).await;
        let mut choose = step("profile.signin.paste");
        choose["code"] = asked["choice"]["options"][0]["answer"].clone();
        self.command(choose).await;
        eventually("the account signed in", async || {
            let now = self.command(step("profile.signin.read")).await;
            assert_ne!(now["state"], "failed", "{now}");
            now["state"] == "signed-in"
        }).await;
    }

    /// A step of an account's sign-in.
    pub(crate) async fn sign_in_step(&self, kind: &str, account: &str, more: Value) -> Value {
        let mut body = json!({"type": format!("profile.signin.{kind}"), "provider": PROVIDER, "profileId": account});
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.command(body).await
    }

    /// The sign-in once it is in this state.
    pub(crate) async fn sign_in_at(&self, account: &str, state: &str) -> Value {
        let mut now = Value::Null;
        eventually(&format!("the sign-in at {state}"), async || {
            now = self.sign_in_step("read", account, json!({})).await;
            now["state"] == state
        }).await;
        now
    }

    pub(crate) async fn standing(&self, account: &str) -> Value {
        self.command(json!({"type": "profiles.standing", "provider": PROVIDER})).await["standing"][account].clone()
    }

    /// The Gemini folder Atelier gave an added account.
    pub(crate) fn folder_of(&self, account: &str) -> PathBuf {
        self.log().iter().rev()
            .flat_map(|entry| entry["argv"].as_array().unwrap().clone())
            .find_map(|word| {
                let folder = word.as_str()?.strip_prefix("--gemini-dir=").or(word.as_str()?.strip_prefix("--gemini_dir="))?.to_string();
                folder.contains(account).then(|| PathBuf::from(folder))
            })
            .unwrap_or_else(|| panic!("agy never ran in a folder of the account {account}"))
    }
}

/// Asks once in a terminal, in the project's folder, and returns the conversation.
pub(crate) fn conversation_in_a_terminal(root: &Path) -> String {
    conversation_in_a_terminal_on(root, "gemini-4-neon-high")
}

pub(crate) fn conversation_in_a_terminal_on(root: &Path, model: &str) -> String {
    let run = Command::new(root.join("tools/agy")).args(["-p", "Tidy the garden shed", "--output-format", "json", "--model", model])
        .env("AGY_FAKE_DIR", root.join("agy")).env("HOME", root.join("home")).current_dir(root.join("home/project")).output().unwrap();
    serde_json::from_slice::<Value>(&run.stdout).unwrap()["conversation_id"].as_str().unwrap().to_string()
}

/// Makes a file look last changed at another time.
pub(crate) fn date(path: &Path, when: SystemTime) {
    std::fs::File::options().write(true).open(path).unwrap().set_modified(when).unwrap();
}

/// A chat open in a window.
pub(crate) struct Chat<'a> {
    pub(crate) app: &'a App,
    pub(crate) id: String,
    pub(crate) drawn: Value,
    /// A turn is running, by the last state the window was told.
    busy: bool,
    socket: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
}

impl Chat<'_> {
    async fn frame(&mut self, what: &str) -> (String, Value) {
        loop {
            let frame = tokio::time::timeout(SOON, self.socket.next()).await.unwrap_or_else(|_| panic!("never saw {what}"));
            let Ok(text) = frame.expect("the connection stays open").unwrap().into_text() else { continue };
            let Ok(frame) = serde_json::from_str::<Value>(&text) else { continue };
            let Ok(said) = serde_json::from_str::<Value>(frame["data"].as_str().unwrap_or_default()) else { continue };
            return (frame["tag"].as_str().unwrap_or_default().to_string(), said);
        }
    }

    /// Reads on until an event `found` answers.
    pub(crate) async fn until<T>(&mut self, what: &str, mut found: impl FnMut(&Value) -> Option<T>) -> T {
        let deadline = Instant::now() + SOON;
        loop {
            assert!(Instant::now() < deadline, "never saw {what}");
            let event = self.frame(what).await.1;
            if event["type"] == "session.state" {
                match event["state"].as_str().unwrap_or_default() {
                    // A message sent now stops the turn and goes on in the next.
                    "idle" if event["continues"] == true => {}
                    "idle" | "errored" | "stopped" | "dormant" => self.busy = false,
                    "starting" => {}
                    _ => self.busy = true,
                }
            }
            if let Some(answer) = found(&event) {
                return answer;
            }
        }
    }

    /// The agent has begun to answer.
    pub(crate) async fn answering(&mut self) {
        let mut users = Vec::new();
        self.until("the start of an answer", |event| {
            if event["type"] == "message.started" && event["role"] == "user" {
                users.push(event["messageId"].clone());
            }
            (event["type"] == "text.delta" && !users.contains(&event["messageId"])).then_some(())
        }).await;
    }

    pub(crate) async fn event(&mut self, kind: &str) -> Value {
        self.until(kind, |event| (event["type"] == kind).then(|| event.clone())).await
    }

    /// Every event up to the end of the turn that is running, or of the next one.
    pub(crate) async fn rest(&mut self) -> Vec<Value> {
        let mut seen = Vec::new();
        loop {
            let was = self.busy;
            seen.push(self.until("the end of the turn", |event| Some(event.clone())).await);
            if was && !self.busy {
                return seen;
            }
        }
    }

    pub(crate) async fn command(&self, kind: &str, more: Value) -> Value {
        let mut body = json!({"type": kind, "sessionId": self.id});
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.app.command(body).await
    }

    pub(crate) async fn send(&self, text: &str) {
        self.command("prompt.send", json!({"text": text})).await;
    }

    /// Answers the next permission request with the option of this kind.
    pub(crate) async fn permit(&mut self, kind: &str) -> Value {
        let asked = self.event("ask.permission").await;
        self.answer(&asked, kind).await;
        asked
    }

    pub(crate) async fn answer(&self, asked: &Value, kind: &str) {
        self.command("ask.answer", json!({"askId": asked["askId"], "optionId": option(asked, kind)["id"]})).await;
    }

    /// The answers of the agent, without those of its subagents, as a window
    /// that opens the chat now draws them.
    pub(crate) async fn answers(&self) -> Vec<String> {
        let drawn = self.app.drawn(&self.id).await;
        drawn["items"].as_array().unwrap().iter()
            .filter(|item| item["role"] == "assistant" && item["parentId"].is_null()).filter_map(|item| item["text"].as_str().map(str::to_string)).collect()
    }
}

/// The answer of this kind that a permission request offers.
pub(crate) fn option<'a>(asked: &'a Value, kind: &str) -> &'a Value {
    asked["options"].as_array().unwrap().iter().find(|option| option["kind"] == kind)
        .unwrap_or_else(|| panic!("no {kind} among {}", asked["options"]))
}

pub(crate) fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events.iter().filter(|event| event["type"] == kind).collect()
}

/// The words of every answer among these events.
pub(crate) fn text(events: &[Value]) -> String {
    let by_the_user: Vec<_> = of_type(events, "message.started").iter().filter(|event| event["role"] == "user").map(|event| &event["messageId"]).collect();
    of_type(events, "text.delta").iter().filter(|event| !by_the_user.contains(&&event["messageId"])).filter_map(|event| event["text"].as_str()).collect()
}

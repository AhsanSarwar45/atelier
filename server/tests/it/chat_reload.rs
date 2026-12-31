//! Run the real chat and settings routes. The provider reads its configuration
//! when it attaches and reports the loaded context through window_now.
use atelier::routes::workbench::{router, WorkbenchState};
use atelier::connectors::{chat, gateway};
use atelier::workbench::{
    actor::ChatDb,
    library, session_policy,
    protocol::{Command, CommandKind},
    registry::{DriverFuture, LaunchFuture, LaunchedSession, ProviderDriver, RegistryPaths, SessionFactory, WorkbenchRegistry},
    store::Session,
};
use axum::{body::Body, http::Request};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::{fs, future::Future, path::PathBuf, sync::Arc, time::Duration};
use tower::ServiceExt;

struct Provider(PathBuf);
struct Connection {
    context: Value,
    /// The chat's place at the gateway, for as long as its agent runs.
    _opened: gateway::Opened,
}

impl SessionFactory for Provider {
    fn launch<'a>(&'a self, db: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
        Box::pin(async move {
            let id = command.fields["sessionId"].as_str().unwrap().to_owned();
            let session = db.get_session(id.clone()).await?.ok_or("missing chat")?;
            let account = session.profile.as_ref().map(|p| self.0.join("profiles/claude").join(p))
                .unwrap_or_else(|| self.0.clone());
            let read = |name| fs::read(account.join(name)).ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or_default();
            let place = chat::Place::of(&session);
            let plan = chat::start(&place);
            let context = json!({
                "chrome": plan.chrome,
                "connection": uuid::Uuid::new_v4().to_string(),
                "thread": session.external_id,
                "guidance": session_policy::build(std::path::Path::new(&session.cwd))?,
                "plugin": read("settings.json")["enabledPlugins"]["notes@office"],
                "server": read(".claude.json")["mcpServers"]["notes"]["url"],
                "signedIn": read(".credentials.json")["mcpOAuth"]["notes"]["accessToken"].is_string(),
                "prompts": [],
            });
            // Long enough to write to one of several chats while they start.
            if id.starts_with("slow") {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            Ok(LaunchedSession {
                session_id: id,
                reply: json!(session),
                driver: Some(Box::new(Connection { context, _opened: gateway::start(place, plan)? })),
            })
        })
    }
}

impl ProviderDriver for Connection {
    fn provider(&self) -> &'static str { "claude" }
    fn window_now<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async { Ok(self.context.clone()) })
    }
    fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
        match command.kind {
            CommandKind::PromptSend => self.context["prompts"].as_array_mut().unwrap().push(json!(command.fields)),
            CommandKind::SessionStop | CommandKind::SessionStopMain | CommandKind::SessionInterrupt => self.context["interrupted"] = json!(true),
            _ => {}
        }
        Box::pin(async { Ok(json!({"ok":true})) })
    }
    fn close<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async { Ok(json!({"ok":true})) })
    }
}

struct Fixture {
    state: WorkbenchState,
    app: axum::Router,
    home: PathBuf,
    project: atelier::db::Project,
}

// The provider executable override and the settings directory are process-wide.
// Give each case its own process so other tests cannot read or change them.
fn isolated<F: Future<Output = ()>>(case: impl FnOnce(Fixture) -> F) {
    let name = std::thread::current().name().unwrap().to_owned();
    if std::env::var("RELOAD_TEST").as_deref() != Ok(name.as_str()) {
        let temp = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let program = temp.path().join("claude");
        fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/chat-reload/claude"), &program).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture"])
            .env("RELOAD_TEST", &name)
            .env("HOME", temp.path())
            .env("TMPDIR", temp.path())
            .env("XDG_DATA_HOME", temp.path().join("data"))
            .env("CLAUDE_CONFIG_DIR", temp.path())
            .env("CLAUDE_PATH", program)
            .env("CODEX_HOME", temp.path().join("codex"))
            .env_remove("ATELIER_PORT")
            .env_remove("ATELIER_CHAT_SESSION_ID")
            .env_remove("CLAUDE_SECURESTORAGE_CONFIG_DIR")
            .env_remove("ATELIER_DATA_DIR")
            .status().unwrap();
        assert!(status.success(), "{name} failed");
        return;
    }
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert!(library::data_dir().unwrap().starts_with(&home));
        let db = ChatDb::open(&home.join("chats.db")).unwrap();
        let paths = RegistryPaths {
            home: home.clone(), system: std::collections::BTreeMap::from([("claude", home.clone()), ("codex", home.join("codex"))]),
            profiles: home.join("profiles"), media: home.join("media"),
        };
        let registry = WorkbenchRegistry::new(db, paths, Arc::new(Provider(home.clone())));
        let projects = Arc::new(atelier::db::Database::new_in_memory().unwrap());
        let path = home.join("project");
        fs::create_dir(&path).unwrap();
        let project = projects.create_project(atelier::db::CreateProjectInput {
            name: "Reload".to_owned(), path: path.display().to_string(), local_path: None, is_test: true,
        }).unwrap();
        let state = WorkbenchState::new(registry).with_projects(projects.clone());
        let app = router(state.clone())
            .merge(atelier::routes::library::routes().with_state(projects.clone()))
            .merge(atelier::routes::projects::project_routes().with_state(projects));
        let f = Fixture { state, app, home, project };
        f.open("one", None).await;
        case(f).await;
    });
}

impl Fixture {
    async fn request(&self, method: &str, path: &str, body: Value) -> Value {
        let req = Request::builder().method(method).uri(path).header("host", "localhost")
            .header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        assert!(status.is_success(), "{method} {path} returned {status} {}", String::from_utf8_lossy(&bytes));
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn command(&self, body: Value) -> Value {
        self.request("POST", "/command", body).await
    }

    async fn send(&self, id: &str, text: &str) {
        self.command(json!({"type":"prompt.send", "sessionId":id, "text":text})).await;
    }

    /// Take the built-in Chrome connector away from the account of the chats.
    async fn without_chrome(&self) {
        self.command(json!({"type":"connectors.set-account", "id":"chrome", "provider":"claude", "profileId":"system", "projects":null})).await;
    }

    async fn open(&self, id: &str, profile: Option<&str>) {
        let now = chrono::Utc::now().to_rfc3339();
        let session: Session = serde_json::from_value(json!({
            "id":id, "provider":"claude", "externalId":format!("thread-{id}"), "projectId":self.project.id,
            "cwd":self.project.path, "projectPath":self.project.path, "permissionMode":"default", "profile":profile,
            "state":"idle", "origin":"app", "createdAt":now, "lastActiveAt":now
        })).unwrap();
        self.state.database().create_session(session).await.unwrap();
        self.command(json!({"type":"session.resume", "sessionId":id})).await;
    }

    async fn state(&self, state: &str) {
        self.state.database().append(serde_json::from_value(json!({
            "type":"session.state", "sessionId":"one", "seq":0,
            "at":chrono::Utc::now().to_rfc3339(), "state":state, "label":state
        })).unwrap()).await.unwrap();
    }

    async fn context(&self, id: &str) -> Value {
        self.state.registry().window_now(id).await.transpose().unwrap().unwrap_or_default()
    }

    async fn wait_for(&self, ready: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(1500);
        let mut loaded;
        loop {
            loaded = self.context("one").await;
            if loaded["thread"] == "thread-one" && ready(&loaded) { return loaded; }
            if tokio::time::Instant::now() >= deadline { break; }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if let Some(context) = loaded.as_object_mut() { context.remove("guidance"); }
        panic!("expected updated context in the original chat, got {loaded}");
    }
}

#[test]
fn agent_can_discover_the_reload_command() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_atelier"))
        .args(["commands", "--json"]).output().unwrap();
    assert!(output.status.success());
    let commands: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
    assert!(commands.iter().any(|c| c["path"] == "chat reload"), "atelier chat reload is missing");
}

#[test]
fn reload_keeps_the_conversation() {
    isolated(|f| async move {
        let original = f.context("one").await;
        f.command(json!({"type":"session.reload", "sessionId":"one"})).await;
        let current = f.wait_for(|c| c["connection"] != original["connection"]).await;
        assert_eq!(current["prompts"], json!([]), "an idle chat must stay idle");
    });
}

#[test]
fn a_message_reaches_the_agent_with_the_connectors_the_chat_gets_now() {
    isolated(|f| async move {
        let chats = ["slow-1", "slow-2", "slow-3", "slow-4", "slow-5", "slow-6"];
        for chat in chats {
            f.open(chat, None).await;
        }
        atelier::routes::workbench::watch_connectors(f.state.clone());
        tokio::task::yield_now().await;
        f.without_chrome().await;
        for chat in chats {
            f.send(chat, "Hello").await;
        }
        for chat in chats {
            let context = f.context(chat).await;
            assert_eq!((&context["chrome"], context["prompts"].as_array().map(Vec::len)), (&json!(false), Some(1)), "{chat}");
        }
    });
}

#[test]
fn a_chat_stopped_before_it_reconnected_gets_its_connectors_with_the_next_message() {
    isolated(|f| async move {
        atelier::routes::workbench::watch_connectors(f.state.clone());
        tokio::task::yield_now().await;
        f.state("running_tool").await;
        f.without_chrome().await;
        // The change is followed, a reconnect waits for this turn to end, and
        // Stop cancels it.
        tokio::time::sleep(Duration::from_millis(500)).await;
        f.command(json!({"type":"session.stop", "sessionId":"one"})).await;
        f.state("stopped").await;
        assert_eq!(f.context("one").await["chrome"], true, "the chat was still on its old connectors");
        f.send("one", "Go on.").await;
        let context = f.context("one").await;
        assert_eq!((&context["chrome"], &context["prompts"][0]["text"]), (&json!(false), &json!("Go on.")));
    });
}

#[test]
fn a_chat_whose_turn_failed_follows_a_change_of_its_connectors() {
    isolated(|f| async move {
        atelier::routes::workbench::watch_connectors(f.state.clone());
        tokio::task::yield_now().await;
        f.state("errored").await;
        f.without_chrome().await;
        let context = f.wait_for(|c| c["chrome"] == false).await;
        assert_eq!(context["prompts"], json!([]), "nothing was sent to it");
    });
}

#[test]
fn messages_sent_during_a_reconnect_are_read_in_order() {
    isolated(|f| async move {
        f.open("slow", None).await;
        f.without_chrome().await;
        let second = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            f.send("slow", "Second").await;
        };
        tokio::join!(f.send("slow", "First"), second);
        let context = f.context("slow").await;
        let read: Vec<_> = context["prompts"].as_array().unwrap().iter().map(|prompt| prompt["text"].clone()).collect();
        assert_eq!((&context["chrome"], read), (&json!(false), vec![json!("First"), json!("Second")]));
    });
}

#[test]
fn a_queued_message_is_read_with_the_connectors_the_chat_gets_now() {
    isolated(|f| async move {
        f.state("running_tool").await;
        f.command(json!({"type":"prompt.queue", "sessionId":"one", "text":"Then review it."})).await;
        f.without_chrome().await;
        f.state("idle").await;
        let context = f.wait_for(|c| c["prompts"][0].is_object()).await;
        assert_eq!((&context["chrome"], &context["prompts"][0]["text"]), (&json!(false), &json!("Then review it.")));
    });
}

#[test]
fn agent_reload_continues_once_after_the_tool_finishes() {
    isolated(|f| async move {
        f.state("running_tool").await;
        let original = f.context("one").await;
        f.request("POST", "/team", json!({"action":"reload", "session":"one"})).await;
        f.command(json!({"type":"session.reload", "sessionId":"one"})).await;
        let busy = f.context("one").await;
        assert_eq!(busy["connection"], original["connection"]);
        assert_ne!(busy["interrupted"], true);
        f.state("idle").await;
        let resumed = f.wait_for(|c| c["connection"] != original["connection"] && c["prompts"][0].is_object()).await;
        assert_eq!(resumed["prompts"].as_array().unwrap().len(), 1);
        assert!(resumed["prompts"][0]["text"].as_str().is_some_and(|text| !text.trim().is_empty()));
        assert!(f.state.database().queued_messages("one".into()).await.unwrap().is_empty());
    });
}

#[test]
fn sending_a_message_during_reload_delivers_it_to_the_updated_agent() {
    isolated(|f| async move {
        f.state("running_tool").await;
        let original = f.context("one").await;
        f.command(json!({"type":"session.reload", "sessionId":"one"})).await;
        let text = "Check the updated tools.";
        f.command(json!({"type":"prompt.send", "sessionId":"one", "text":text})).await;
        f.state("idle").await;
        let result = f.wait_for(|c| c["prompts"][0]["text"] == text).await;
        assert_ne!(result["connection"], original["connection"]);
        assert_eq!(result["prompts"].as_array().unwrap().len(), 1);
    });
}

#[test]
fn stopping_the_chat_cancels_a_pending_reload() {
    isolated(|f| async move {
        f.state("running_tool").await;
        let original = f.context("one").await;
        f.command(json!({"type":"session.reload", "sessionId":"one"})).await;
        f.command(json!({"type":"session.stop", "sessionId":"one"})).await;
        f.state("idle").await;
        let text = "Start another review.";
        f.command(json!({"type":"prompt.queue", "sessionId":"one", "text":text})).await;
        let result = f.wait_for(|c| c["prompts"][0]["text"] == text).await;
        assert_eq!(result["connection"], original["connection"]);
        assert_eq!(result["prompts"].as_array().unwrap().len(), 1);
    });
}

#[test]
fn manual_reload_preserves_a_pending_approval_and_queued_message() {
    isolated(|f| async move {
        f.state("waiting_permission").await;
        let original = f.context("one").await;
        let text = "Check the release notes.";
        f.command(json!({"type":"prompt.queue", "sessionId":"one", "text":text})).await;
        f.command(json!({"type":"session.reload", "sessionId":"one"})).await;
        let waiting = f.context("one").await;
        assert_eq!(waiting["connection"], original["connection"]);
        assert_ne!(waiting["interrupted"], true);
        assert_eq!(f.state.database().get_session("one".into()).await.unwrap().unwrap().state, "waiting_permission");
        assert_eq!(f.state.database().queued_messages("one".into()).await.unwrap()[0]["text"], text);
        f.state("idle").await;
        let resumed = f.wait_for(|c| c["connection"] != original["connection"]
            && c["prompts"].as_array().is_some_and(|p| p.iter().any(|msg| msg["text"] == text))).await;
        assert_eq!(resumed["prompts"].as_array().unwrap().iter().filter(|msg| msg["text"] == text).count(), 1);
    });
}

#[test]
fn guidance_save_updates_the_connected_chat() {
    isolated(|f| async move {
        let old = f.request("GET", "/settings/library", Value::Null).await;
        let mut library = old["library"].clone();
        library["general_instructions"] = json!("Always report temperatures in Celsius.");
        f.request("PUT", "/settings/library", json!({
            "library":library, "revision":old["revision"], "source_revision":old["source_revision"]
        })).await;
        f.wait_for(|c| c["guidance"].as_str().is_some_and(|s| s.contains("Always report temperatures in Celsius."))).await;
    });
}

#[test]
fn project_instructions_update_the_connected_chat() {
    isolated(|f| async move {
        let path = format!("/projects/{}/settings", f.project.id);
        let mut settings = f.request("GET", &path, Value::Null).await["manifest"].clone();
        settings["instructions"] = json!("Follow the accessibility checklist.");
        f.request("PATCH", &path, settings).await;
        f.wait_for(|c| c["guidance"].as_str().is_some_and(|s| s.contains("Follow the accessibility checklist."))).await;
    });
}

#[test]
fn enabling_a_plugin_updates_only_its_account() {
    isolated(|f| async move {
        let account = f.command(json!({"type":"profile.create","provider":"claude","name":"Other"})).await;
        f.open("two", Some(account["profile"]["id"].as_str().unwrap())).await;
        let other = f.context("two").await;
        let answer = f.command(json!({"type":"plugin.set-enabled","provider":"claude","scope":"account",
                                     "id":"notes@office","enabled":true})).await;
        assert_eq!(answer["ok"], true);
        f.wait_for(|c| c["plugin"] == true).await;
        assert_eq!(f.context("two").await, other, "another account was reloaded");
    });
}

#[test]
fn installed_plugin_is_available_in_the_open_chat() {
    isolated(|f| async move {
        let answer = f.command(json!({"type":"plugin.install","provider":"claude","scope":"account",
                                     "id":"notes@office"})).await;
        assert_eq!(answer["ok"], true);
        f.wait_for(|c| c["plugin"] == true).await;
    });
}

#[test]
fn added_mcp_server_is_available_in_the_open_chat() {
    isolated(|f| async move {
        let url = "https://example.test/mcp";
        f.command(json!({"type":"mcp.add","provider":"claude","scope":"account","source":"user",
                         "id":"notes","config":{"url":url}})).await;
        f.wait_for(|c| c["server"] == url).await;
    });
}

#[test]
fn sign_in_updates_the_chat_only_after_authorization() {
    isolated(|f| async move {
        let original = f.context("one").await;
        let started = f.command(json!({"type":"mcp.login","provider":"claude","scope":"account","id":"notes"})).await;
        assert_eq!(started["url"], "https://example.test/authorize");
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(f.context("one").await, original, "the sign-in link alone triggered a reload");
        fs::write(f.home.join("authorized"), "").unwrap();
        f.wait_for(|c| c["signedIn"] == true).await;
    });
}

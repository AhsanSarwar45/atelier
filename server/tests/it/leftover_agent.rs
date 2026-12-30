//! One agent per chat. An agent whose start was interrupted must not stay
//! behind holding the conversation: the next one is then refused with
//! "already has an active writer", and the chat cannot be used.
//!
//! The provider is the only thing faked. Like Codex, it takes an exclusive
//! lock on the conversation, refuses a second writer, and its connection
//! outlives a start that nobody waits for any more.

use atelier::routes::workbench::{router, WorkbenchState};
use atelier::workbench::{
    actor::ChatDb,
    protocol::{Command, CommandKind},
    registry::{DriverFuture, LaunchFuture, LaunchedSession, ProviderDriver, RegistryPaths, SessionFactory, WorkbenchRegistry},
    store::Session,
};
use axum::body::Body;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{atomic::{AtomicU64, AtomicUsize, Ordering}, Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

const STARTS_IN: Duration = Duration::from_millis(400);

#[derive(Clone)]
struct Agent {
    lock: PathBuf,
    starts_in: Arc<AtomicU64>,
    started: Arc<AtomicUsize>,
    messages: Arc<Mutex<Vec<String>>>,
}

struct Driver {
    agent: Agent,
    close: Arc<tokio::sync::Notify>,
}

impl ProviderDriver for Driver {
    fn provider(&self) -> &'static str {
        "codex"
    }
    fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
        if command.kind == CommandKind::PromptSend {
            self.agent.messages.lock().unwrap().push(command.at("text").as_str().unwrap_or_default().to_string());
        }
        Box::pin(async { Ok(json!({"ok": true, "messageId": "message-1"})) })
    }
    fn close<'a>(&'a mut self) -> DriverFuture<'a> {
        self.close.notify_one();
        Box::pin(async { Ok(json!({"ok": true})) })
    }
}

impl SessionFactory for Agent {
    fn launch<'a>(&'a self, database: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
        Box::pin(async move {
            let id = command.at("sessionId").as_str().unwrap_or_default().to_string();
            let session = database.get_session(id).await?.ok_or("no chat")?;
            let writer = std::fs::File::create(&self.lock).map_err(|error| error.to_string())?;
            if writer.try_lock().is_err() {
                return Err("thread already has an active writer".to_string());
            }
            // The connection is a task of its own: only closing it ends it.
            let close = Arc::new(tokio::sync::Notify::new());
            let closed = close.clone();
            tokio::spawn(async move {
                closed.notified().await;
                drop(writer);
            });
            self.started.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(self.starts_in.load(Ordering::SeqCst))).await;
            Ok(LaunchedSession {
                session_id: session.id.clone(),
                reply: serde_json::to_value(&session).unwrap(),
                driver: Some(Box::new(Driver { agent: self.clone(), close })),
            })
        })
    }
}

struct Fixture {
    directory: tempfile::TempDir,
    state: WorkbenchState,
    agent: Agent,
    chat: String,
    thread: String,
}

/// A saved chat with no agent attached. Its ids are its own, so nothing
/// else on the machine can be taken for its agent.
async fn fixture() -> Fixture {
    fixture_of("codex").await
}

async fn fixture_of(provider: &str) -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("project").display().to_string();
    std::fs::create_dir_all(&folder).unwrap();
    crate::database_fixture::seed_workbench(directory.path());
    let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
    let paths = RegistryPaths {
        home: directory.path().to_path_buf(),
        system: std::collections::BTreeMap::from([("claude", directory.path().join("claude")), ("codex", directory.path().join("codex"))]),
        profiles: directory.path().join("profiles"),
        media: directory.path().join("media"),
    };
    let agent = Agent {
        lock: directory.path().join("thread.lock"),
        starts_in: Arc::default(),
        started: Arc::default(),
        messages: Arc::default(),
    };
    let registry = WorkbenchRegistry::new(database, paths, Arc::new(agent.clone()));
    let (chat, thread) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
    let row: Session = serde_json::from_value(json!({
        "id": chat, "provider": provider, "externalId": thread, "projectId": "project-1",
        "projectPath": folder, "cwd": folder, "model": null, "permissionMode": "default",
        "effort": null, "collaborationMode": null, "profile": null, "title": "Saved chat",
        // A terminal's chat is not filed under a topic, which would ask a model.
        "state": "dormant", "origin": "terminal",
        "createdAt": "2026-11-14T00:00:00.000Z", "lastActiveAt": "2026-11-14T00:00:00.000Z",
        "lastSpokeAt": null, "begunBy": "person",
    })).unwrap();
    let state = WorkbenchState::new(registry);
    state.database().create_session(row).await.unwrap();
    Fixture { directory, state, agent, chat, thread }
}

async fn post(state: WorkbenchState, body: Value) -> (u16, String) {
    let request = axum::http::Request::post("/command")
        .header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    let answer = router(state).oneshot(request).await.unwrap();
    let status = answer.status().as_u16();
    let bytes = answer.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

impl Fixture {
    fn message(&self, text: &str) -> Value {
        json!({"type": "prompt.send", "sessionId": self.chat, "text": text, "images": []})
    }
    async fn send(&self, text: &str) -> (u16, String) {
        post(self.state.clone(), self.message(text)).await
    }
    fn messages(&self) -> Vec<String> {
        self.agent.messages.lock().unwrap().clone()
    }
    /// Send `body` and return the request once the agent has begun to start.
    async fn begin(&self, body: Value) -> tokio::task::JoinHandle<(u16, String)> {
        self.agent.starts_in.store(STARTS_IN.as_millis() as u64, Ordering::SeqCst);
        let request = tokio::spawn(post(self.state.clone(), body));
        for _ in 0..500 {
            if self.agent.started.load(Ordering::SeqCst) > 0 {
                return request;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the agent never began to start");
    }
}

#[tokio::test]
async fn a_message_still_arrives_when_its_page_closes_while_the_agent_starts() {
    let fixture = fixture().await;
    let request = fixture.begin(fixture.message("first")).await;
    request.abort();
    let _ = request.await;
    tokio::time::sleep(STARTS_IN * 2).await;

    let (status, answer) = fixture.send("second").await;
    assert_eq!(status, 200, "PAGE_CLOSED the next message was refused: {answer}");
    assert_eq!(fixture.messages(), ["first", "second"], "PAGE_CLOSED the agent did not get both messages");
    assert_eq!(fixture.agent.started.load(Ordering::SeqCst), 1, "PAGE_CLOSED a second agent was started");
}

#[tokio::test]
async fn a_chat_whose_resume_was_interrupted_takes_the_next_message() {
    let fixture = fixture().await;
    let request = fixture.begin(json!({"type": "session.resume", "sessionId": fixture.chat})).await;
    request.abort();
    let _ = request.await;
    tokio::time::sleep(STARTS_IN * 2).await;

    let (status, answer) = fixture.send("hello").await;
    assert_eq!(status, 200, "RESUME_CLOSED the next message was refused: {answer}");
    assert_eq!(fixture.messages(), ["hello"], "RESUME_CLOSED the message did not arrive");
}

#[tokio::test]
async fn a_message_sent_while_the_agent_starts_waits_for_that_agent() {
    let fixture = fixture().await;
    let first = fixture.begin(fixture.message("first")).await;
    let (status, answer) = fixture.send("second").await;
    assert_eq!(status, 200, "STARTING the second message was refused: {answer}");
    assert_eq!(first.await.unwrap().0, 200, "STARTING the first message was refused");
    let mut messages = fixture.messages();
    messages.sort();
    assert_eq!(messages, ["first", "second"], "STARTING the agent did not get both messages");
    assert_eq!(fixture.agent.started.load(Ordering::SeqCst), 1, "STARTING a second agent was started");
}

#[cfg(target_os = "linux")]
mod processes {
    use super::*;
    use atelier::workbench::external::{owner_token, OWNER_ENV};
    use std::io::BufRead as _;
    use std::os::unix::process::CommandExt as _;
    use std::process::{Child, Stdio};

    /// An adapter leading its own process group, with the Codex app server
    /// below it, as Atelier starts them.
    struct Adapter {
        child: Child,
        app_server: u32,
    }
    impl Drop for Adapter {
        fn drop(&mut self) {
            unsafe { libc::kill(-(self.child.id() as i32), libc::SIGKILL) };
            let _ = self.child.wait();
        }
    }

    fn running(pid: u32) -> bool {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let state = stat.rsplit(')').next().and_then(|rest| rest.split_whitespace().next());
        !matches!(state, None | Some("Z" | "X"))
    }

    fn adapter(fixture: &Fixture, chat: &str, owner: &str, lock: &str) -> Adapter {
        let folder = fixture.directory.path();
        // Written once: bash reads a script as it runs it, so writing it again
        // would end an adapter that started before.
        let script = folder.join("app-server");
        if !script.exists() {
            std::fs::write(&script, "exec 9>\"$LOCK\"\nflock 9\necho $$\nsleep 300 >/dev/null 9>&- &\nwait\n").unwrap();
        }
        let mut child = std::process::Command::new("bash")
            .args(["-c", "(exec -a codex bash app-server --stdio) & wait"])
            .current_dir(folder)
            .env("LOCK", folder.join(lock))
            .env(OWNER_ENV, owner)
            .env("ATELIER_CHAT_SESSION_ID", chat)
            .process_group(0)
            .stdout(Stdio::piped())
            .spawn().unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let app_server = line.trim().parse().expect("the app server did not start");
        assert!(running(app_server));
        Adapter { child, app_server }
    }

    #[tokio::test]
    async fn a_message_replaces_the_agent_left_behind_by_an_earlier_start() {
        let fixture = fixture().await;
        let left = adapter(&fixture, &fixture.chat, owner_token(), "thread.lock");
        let (status, answer) = fixture.send("hello").await;
        assert_eq!(status, 200, "LEFT_BEHIND the message was refused: {answer}");
        assert_eq!(fixture.messages(), ["hello"], "LEFT_BEHIND the message did not arrive");
        assert!(!running(left.app_server), "LEFT_BEHIND the old agent still runs");
    }

    /// Claude's process names its conversation in a file. A second message
    /// took the process of an agent that was still starting for one left
    /// behind, and ended it; the chat then failed with "Session not found".
    #[tokio::test]
    async fn a_second_message_does_not_end_the_agent_that_is_starting() {
        let fixture = fixture_of("claude").await;
        let first = fixture.begin(fixture.message("first")).await;
        let starting = adapter(&fixture, &fixture.chat, owner_token(), "claude.lock");
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", starting.app_server)).unwrap();
        let began = stat.rsplit(')').next().unwrap().split_whitespace().nth(19).unwrap();
        let sessions = fixture.directory.path().join("claude/sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(
            sessions.join(format!("{}.json", starting.app_server)),
            json!({"sessionId": fixture.thread, "pid": starting.app_server, "cwd": "/project", "startedAt": 1,
                "procStart": began, "entrypoint": "sdk-ts", "kind": "interactive", "status": "idle"}).to_string(),
        ).unwrap();

        let (_, answer) = fixture.send("second").await;
        let _ = first.await;
        assert!(running(starting.app_server), "STILL_STARTING the second message ended the starting agent: {answer}");
    }

    #[tokio::test]
    async fn stopping_or_closing_a_chat_ends_the_agent_left_behind() {
        for kind in ["session.stop", "session.close"] {
            let fixture = fixture().await;
            let left = adapter(&fixture, &fixture.chat, owner_token(), "thread.lock");
            let (_, answer) = post(fixture.state.clone(), json!({"type": kind, "sessionId": fixture.chat})).await;
            assert!(!running(left.app_server), "STOP_LEFT_BEHIND {kind} left the old agent running: {answer}");
        }
    }

    /// Only the chat's own agent is replaced: not another chat's, not another
    /// Atelier's, and not a program the chat's agent left running on purpose.
    #[tokio::test]
    async fn a_message_leaves_every_other_process_running() {
        let fixture = fixture().await;
        let other_chat = adapter(&fixture, &uuid::Uuid::new_v4().to_string(), owner_token(), "other-chat.lock");
        let other_atelier = adapter(&fixture, &fixture.chat, "another-atelier", "other-atelier.lock");
        let started = std::process::Command::new("sh")
            .args(["-c", "setsid sleep 300 >/dev/null 2>&1 & echo $!"])
            .env(OWNER_ENV, owner_token())
            .env("ATELIER_CHAT_SESSION_ID", &fixture.chat)
            .output().unwrap();
        let background: u32 = String::from_utf8(started.stdout).unwrap().trim().parse().unwrap();

        let (status, answer) = fixture.send("hello").await;
        let survived = (running(other_chat.app_server), running(other_atelier.app_server), running(background));
        unsafe { libc::kill(background as i32, libc::SIGKILL) };
        assert_eq!(status, 200, "the message was refused: {answer}");
        assert_eq!(survived, (true, true, true), "ended another chat's agent, another Atelier's, or a background program");
    }
}

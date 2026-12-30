//! A question a chat asked stays open after the chat stops: it can still be
//! answered, and the answer reaches the agent as a message. It closes when the
//! user answers it or sends something else instead.
//!
//! The provider is the only thing faked: a driver that records what it is
//! sent, puts a message in the transcript as the real ones do, says it no
//! longer holds any question, and ends when it is told to.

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
use std::sync::{atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering}, Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

const CHAT: &str = "asker";

#[derive(Clone, Default)]
struct Agent {
    seen: Arc<Mutex<Vec<(String, Value)>>>,
    /// Set to end the agent's process, as a crash does.
    ended: Arc<tokio::sync::Notify>,
    /// Set when the agent cannot be started.
    unavailable: Arc<AtomicBool>,
    /// How long the agent takes to start, in milliseconds.
    starts_in: Arc<AtomicU64>,
    /// How many times it was started.
    started: Arc<AtomicUsize>,
    /// Set when the agent refuses messages.
    refuses: Arc<AtomicBool>,
    /// Set when the agent's process ends as it is given its next message.
    ends_on_message: Arc<AtomicBool>,
}

struct Driver(Agent, ChatDb);

/// A user message as the transcript records it.
fn message(text: &str, from: &Value) -> Vec<Value> {
    let id = format!("message-{}", uuid::Uuid::new_v4());
    let mut started = json!({"type": "message.started", "messageId": id, "role": "user", "composedHere": true});
    if from.is_object() {
        started["from"] = from.clone();
    }
    vec![started, json!({"type": "text.delta", "messageId": id, "text": text}), json!({"type": "message.completed", "messageId": id})]
}

async fn append(database: &ChatDb, mut event: Value) {
    event["sessionId"] = json!(CHAT);
    event["seq"] = json!(0);
    event["at"] = json!("2026-11-14T00:00:01.000Z");
    database.append(serde_json::from_value(event).unwrap()).await.unwrap();
}

impl ProviderDriver for Driver {
    fn provider(&self) -> &'static str {
        "claude"
    }
    fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
        let kind = format!("{:?}", command.kind);
        let ends = kind == "PromptSend" && self.0.ends_on_message.swap(false, Ordering::SeqCst);
        if ends {
            self.0.ended.notify_one();
        }
        if ends || (kind == "PromptSend" && self.0.refuses.load(Ordering::SeqCst)) {
            return Box::pin(async { Err("the agent took no message".to_string()) });
        }
        // What a driver answers when its agent no longer waits for the question.
        let reply = if kind == "QuestionAnswer" { json!({"ok": false, "pending": false}) } else { json!({"ok": true, "messageId": "message-1"}) };
        self.0.seen.lock().unwrap().push((kind, Value::Object(command.fields.clone())));
        let spoken = match command.kind {
            CommandKind::PromptSend => message(command.at("text").as_str().unwrap_or_default(), command.at("from")),
            _ => Vec::new(),
        };
        Box::pin(async move {
            for event in spoken {
                append(&self.1, event).await;
            }
            Ok(reply)
        })
    }
    fn next<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async {
            self.0.ended.notified().await;
            Err("the agent's process ended".to_string())
        })
    }
    fn close<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async { Ok(json!({"ok": true})) })
    }
}

impl SessionFactory for Agent {
    fn launch<'a>(&'a self, database: ChatDb, _: &'a Command) -> LaunchFuture<'a> {
        Box::pin(async move {
            if self.unavailable.load(Ordering::SeqCst) {
                return Err("the agent could not be started".to_string());
            }
            self.started.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(self.starts_in.load(Ordering::SeqCst))).await;
            let session = database.get_session(CHAT.to_string()).await?.ok_or("no chat")?;
            Ok(LaunchedSession {
                session_id: session.id.clone(),
                reply: serde_json::to_value(&session).unwrap(),
                driver: Some(Box::new(Driver(self.clone(), database))),
            })
        })
    }
}

struct Fixture {
    _directory: tempfile::TempDir,
    state: WorkbenchState,
    agent: Agent,
}

/// One chat in `state`, with no agent running.
async fn chat_in(state: &str) -> Fixture {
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
    let agent = Agent::default();
    let registry = WorkbenchRegistry::new(database, paths, Arc::new(agent.clone()));
    let fixture = Fixture { _directory: directory, state: WorkbenchState::new(registry), agent };
    let row: Session = serde_json::from_value(json!({
        "id": CHAT, "provider": "claude", "externalId": null, "projectId": "project-1",
        "projectPath": folder, "cwd": folder, "model": null, "permissionMode": "default",
        "effort": null, "collaborationMode": null, "profile": null, "title": "Pick a database",
        "state": state, "origin": "app",
        "createdAt": "2026-11-14T00:00:00.000Z", "lastActiveAt": "2026-11-14T00:00:00.000Z",
        "lastSpokeAt": null, "begunBy": "person",
    })).unwrap();
    fixture.state.database().create_session(row).await.unwrap();
    fixture
}

impl Fixture {
    async fn say(&self, event: Value) {
        append(self.state.database(), event).await;
    }

    /// The chat asks which database and which checks.
    async fn asks(&self, request: &str, secret: bool) {
        self.say(json!({"type": "question.requested", "requestId": request, "blocking": true, "questions": [
            {"id": "db", "header": "Database", "prompt": "Which database?", "selection": "single", "allowCustom": true, "secret": secret,
             "options": [{"id": "pg", "label": "Postgres"}, {"id": "lite", "label": "SQLite"}]},
            {"id": "checks", "header": "Checks", "prompt": "Which checks?", "selection": "multiple", "allowCustom": true, "secret": false,
             "options": [{"id": "unit", "label": "Unit tests"}, {"id": "e2e", "label": "Browser tests"}]},
        ]})).await;
    }

    async fn call(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let request = axum::http::Request::builder().method(method).uri(path)
            .header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
        let answer = router(self.state.clone()).oneshot(request).await.unwrap();
        let status = answer.status().as_u16();
        let bytes = answer.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes)})))
    }

    /// Answers `request` as the question card does.
    async fn answer(&self, request: &str) -> (u16, Value) {
        self.call("POST", "/command", json!({"type": "question.answer", "sessionId": CHAT, "requestId": request, "response": {"answers": [
            {"questionId": "db", "optionIds": [], "customText": "CockroachDB"},
            {"questionId": "checks", "optionIds": ["unit", "e2e"], "note": "Run them on CI"},
        ]}})).await
    }

    /// A message to the chat: the user's own, or another chat's.
    async fn message(&self, text: &str, from: Value) {
        let mut command = json!({"type": "prompt.send", "sessionId": CHAT, "text": text, "images": []});
        if from.is_object() {
            command["from"] = from;
        }
        self.state.registry().execute(&serde_json::from_value(command).unwrap()).await.unwrap();
    }

    /// The messages the agent was sent.
    fn messages(&self) -> Vec<String> {
        self.agent.seen.lock().unwrap().iter()
            .filter(|(kind, _)| kind == "PromptSend")
            .map(|(_, fields)| fields["text"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    /// The card `id` as the transcript shows it.
    async fn card(&self, id: &str) -> Value {
        let page = self.state.database().transcript_items(CHAT.into(), None, 100).await.unwrap();
        page.items.into_iter().find(|item| item["id"] == id).unwrap_or_else(|| panic!("no card {id}"))
    }

    async fn open(&self, id: &str) -> bool {
        let card = self.card(id).await;
        card["answers"].is_null() && card["unanswered"] != true
    }

    /// The questions on the list of what needs the user.
    async fn waiting(&self) -> Vec<String> {
        let (_, items) = self.call("GET", "/waiting", Value::Null).await;
        items.as_array().unwrap().iter().map(|item| item["ask"]["id"].as_str().unwrap_or_default().to_string()).collect()
    }

    /// The answer is in the transcript and reached the agent as one message.
    async fn answered_with_a_message(&self, request: &str) {
        let (status, answer) = self.answer(request).await;
        assert_eq!(status, 200, "ANSWER REFUSED: {answer}");
        let messages = self.messages();
        assert_eq!(messages.len(), 1, "ANSWER NOT SENT to the agent as one message: {messages:?}");
        for line in ["Database: CockroachDB", "Checks: Unit tests, Browser tests", "Run them on CI"] {
            assert!(messages[0].contains(line), "the message leaves out {line:?}: {:?}", messages[0]);
        }
        let card = self.card(request).await;
        assert_eq!(card["answers"][1]["optionIds"], json!(["unit", "e2e"]), "the card does not show the answer: {card}");
        assert_eq!(self.waiting().await, Vec::<String>::new(), "an answered question still waits");
    }
}

#[tokio::test]
async fn a_stopped_chats_question_is_answered_with_a_message() {
    for state in ["stopped", "dormant", "errored"] {
        let fixture = chat_in(state).await;
        fixture.asks("question-1", false).await;
        fixture.answered_with_a_message("question-1").await;
    }
}

/// Stop and Interrupt keep the agent running but end its wait for the answer.
#[tokio::test]
async fn an_answer_the_running_agent_no_longer_waits_for_is_sent_as_a_message() {
    let fixture = chat_in("idle").await;
    fixture.message("Hello", json!({"kind": "chat", "label": "Another chat"})).await;
    fixture.agent.seen.lock().unwrap().clear();
    fixture.asks("question-1", false).await;
    fixture.answered_with_a_message("question-1").await;
}

#[tokio::test]
async fn an_answer_that_cannot_be_sent_leaves_the_question_open() {
    let fixture = chat_in("stopped").await;
    fixture.asks("question-1", false).await;
    fixture.agent.unavailable.store(true, Ordering::SeqCst);
    let (status, answer) = fixture.answer("question-1").await;
    assert!(
        status >= 400 && answer.to_string().contains("the agent could not be started"),
        "WRONG REASON for a failed answer: {status} {answer}"
    );
    assert!(fixture.open("question-1").await, "the question closed although its answer was never sent");
    fixture.agent.unavailable.store(false, Ordering::SeqCst);
    fixture.answered_with_a_message("question-1").await;
}

#[tokio::test]
async fn a_question_closes_when_the_user_sends_something_else() {
    let fixture = chat_in("stopped").await;
    fixture.asks("question-1", false).await;
    fixture.message("Tests passed.", json!({"kind": "chat", "label": "Another chat"})).await;
    assert!(fixture.open("question-1").await, "another chat's message closed the user's question");
    fixture.message("Forget that, fix the login first.", Value::Null).await;
    assert!(!fixture.open("question-1").await, "QUESTION STILL OPEN after the user sent something else");
    let (status, answer) = fixture.answer("question-1").await;
    assert!(status >= 400, "a closed question was answered: {answer}");
    assert_eq!(fixture.messages().len(), 2, "the answer to a closed question was sent");
}

#[tokio::test]
async fn a_restart_keeps_a_question_open() {
    let fixture = chat_in("waiting_permission").await;
    fixture.asks("moved-on", false).await;
    for event in message("Fix the login first.", &Value::Null) {
        fixture.say(event).await;
    }
    fixture.asks("secret", true).await;
    fixture.asks("question-1", false).await;
    fixture.state.database().close_open_asks().await.unwrap();
    assert!(!fixture.open("moved-on").await, "a question the user moved on from is open after a restart");
    assert!(!fixture.open("secret").await, "a question for a secret is open after a restart");
    assert!(fixture.open("question-1").await, "QUESTION CLOSED by a restart");
    assert_eq!(fixture.waiting().await, ["question-1"], "the open question is not on the list of what needs the user");
}

/// The agent's process ends by itself. What only that process could take an
/// answer to is closed; its question stays.
#[tokio::test]
async fn an_ended_agent_leaves_only_its_question_open() {
    let fixture = chat_in("idle").await;
    fixture.message("Hello", json!({"kind": "chat", "label": "Another chat"})).await;
    fixture.asks("question-1", false).await;
    fixture.asks("secret", true).await;
    fixture.say(json!({"type": "ask.permission", "askId": "ask-1", "toolName": "Bash", "title": "rm -rf build", "input": {},
        "options": [{"id": "allow-once", "label": "Allow once", "kind": "allow_once"}]})).await;
    fixture.say(json!({"type": "plan.proposed", "proposalId": "plan-1", "markdown": "Move the cache first.",
        "actions": [{"id": "approve", "kind": "approve", "label": "Approve"}]})).await;
    fixture.agent.ended.notify_one();
    for _ in 0..60 {
        if !fixture.card("ask-1").await["chosen"].is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(fixture.card("ask-1").await["chosen"], "provider_stopped", "PERMISSION STILL OPEN after its agent ended");
    assert_eq!(fixture.card("plan-1").await["status"], "dismissed", "a plan is still open after its agent ended");
    assert!(!fixture.open("secret").await, "a question for a secret is still open after its agent ended");
    assert!(fixture.open("question-1").await, "the question closed when its agent ended");
}

/// Two windows answer at the same moment, or two questions are answered one
/// right after the other, while the chat's agent is still starting.
#[tokio::test]
async fn answers_given_at_once_start_the_agent_once_and_are_each_sent_once() {
    let fixture = chat_in("stopped").await;
    fixture.asks("question-1", false).await;
    fixture.asks("question-2", false).await;
    fixture.agent.starts_in.store(100, Ordering::SeqCst);
    let (first, again, second) = tokio::join!(fixture.answer("question-1"), fixture.answer("question-1"), fixture.answer("question-2"));
    let taken = [first.0, again.0].iter().filter(|status| **status == 200).count();
    assert_eq!(taken, 1, "ONE QUESTION ANSWERED {taken} TIMES: {first:?} {again:?}");
    assert_eq!(second.0, 200, "the answer to the second question was refused: {second:?}");
    assert_eq!(fixture.messages().len(), 2, "each answer goes once: {:?}", fixture.messages());
    assert_eq!(fixture.agent.started.load(Ordering::SeqCst), 1, "the agent was started more than once");
    assert_eq!(fixture.waiting().await, Vec::<String>::new(), "an answered question still waits");
}

/// The user closes the page, or its connection drops, while the agent starts.
#[tokio::test]
async fn an_answer_is_sent_and_recorded_when_its_request_is_cut_off() {
    let fixture = chat_in("stopped").await;
    fixture.asks("question-1", false).await;
    fixture.agent.starts_in.store(200, Ordering::SeqCst);
    let cut_off = tokio::time::timeout(Duration::from_millis(50), fixture.answer("question-1")).await;
    assert!(cut_off.is_err(), "the request ended before it could be cut off");
    for _ in 0..60 {
        if !fixture.open("question-1").await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(fixture.messages().len(), 1, "ANSWER LOST with its request");
    assert!(!fixture.card("question-1").await["answers"].is_null(), "the answer was sent and not recorded");
}

/// The chat is in the middle of a turn, and the agent was already running.
async fn busy_chat() -> Fixture {
    let fixture = chat_in("idle").await;
    fixture.message("Hello", json!({"kind": "chat", "label": "Another chat"})).await;
    fixture.agent.seen.lock().unwrap().clear();
    fixture.say(json!({"type": "session.state", "state": "streaming", "label": "Working"})).await;
    fixture.asks("question-1", false).await;
    fixture
}

#[tokio::test]
async fn an_answer_the_agent_ended_on_starts_it_again() {
    let fixture = busy_chat().await;
    fixture.agent.ends_on_message.store(true, Ordering::SeqCst);
    fixture.answered_with_a_message("question-1").await;
    assert_eq!(fixture.agent.started.load(Ordering::SeqCst), 2, "the agent was not started again");
}

#[tokio::test]
async fn an_answer_a_busy_agent_refuses_waits_in_the_queue() {
    let fixture = busy_chat().await;
    fixture.agent.refuses.store(true, Ordering::SeqCst);
    let (status, answer) = fixture.answer("question-1").await;
    assert_eq!(status, 200, "ANSWER REFUSED: {answer}");
    let queued = fixture.state.database().queued_messages(CHAT.into()).await.unwrap();
    assert_eq!(queued.len(), 1, "ANSWER NOT QUEUED: {queued:?}");
    assert!(queued[0]["text"].as_str().unwrap().contains("Database: CockroachDB"), "{queued:?}");
    assert!(!fixture.open("question-1").await, "the question is open although its answer is on its way");
    let interrupted = fixture.agent.seen.lock().unwrap().iter().any(|(kind, _)| kind == "SessionInterrupt");
    assert!(!interrupted, "TURN INTERRUPTED to send the answer");
}

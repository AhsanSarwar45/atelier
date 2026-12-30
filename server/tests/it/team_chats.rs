//! Chats working as a team (docs/designs/team-chats.md).
//!
//! - Any chat can message any other chat, in this project or another, through
//!   `atelier tool chat send`. A message to a chat in the middle of a turn goes
//!   in after its current tool call; `--urgent` interrupts the turn, as the
//!   user's Send now does, and `--queue` waits for the turn to end.
//! - `atelier tool chat who` lists the other chats in this project that are
//!   active, with their folder and the files each edited recently.
//! - When a chat edits a file another active chat edited recently, both are
//!   told: in the same worktree on every such edit, in another worktree once
//!   per file, as a possible merge conflict.
//!
//! The provider is the only thing faked, as in worker_chats.rs.

use atelier::routes::workbench::{router, WorkbenchState};
use atelier::workbench::{
    actor::ChatDb,
    protocol::Command,
    registry::{DriverFuture, LaunchFuture, LaunchedSession, ProviderDriver, RegistryPaths, SessionFactory, WorkbenchRegistry},
    store::Session,
};
use axum::body::Body;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

type Seen = Arc<Mutex<Vec<(String, Value)>>>;

fn seen(command: &Command) -> (String, Value) {
    (format!("{:?}", command.kind), Value::Object(command.fields.clone()))
}

struct Recording {
    seen: Seen,
}

impl ProviderDriver for Recording {
    fn provider(&self) -> &'static str {
        "codex"
    }
    fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
        self.seen.lock().unwrap().push(seen(command));
        Box::pin(async { Ok(json!({"ok": true, "messageId": "message-1"})) })
    }
    fn close<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async { Ok(json!({"ok": true})) })
    }
}

struct Provider {
    seen: Seen,
}

impl SessionFactory for Provider {
    fn launch<'a>(&'a self, database: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
        self.seen.lock().unwrap().push(seen(command));
        let seen = self.seen.clone();
        Box::pin(async move {
            let field = |key: &str| command.fields.get(key).cloned().unwrap_or(Value::Null);
            let kept = match field("sessionId").as_str() {
                Some(id) => database.get_session(id.to_string()).await?,
                None => None,
            };
            let session: Session = match kept {
                Some(session) => session,
                None => {
                    let path = field("projectPath");
                    let row = json!({
                        "id": field("sessionId"), "provider": field("provider"), "externalId": null,
                        "projectId": field("projectId"), "projectPath": path,
                        "cwd": if field("cwd").is_null() { path.clone() } else { field("cwd") },
                        "model": field("model"), "permissionMode": "default", "effort": field("effort"),
                        "collaborationMode": null, "profile": field("profileId"), "title": field("title"),
                        "state": "idle", "origin": "app",
                        "createdAt": now(), "lastActiveAt": now(),
                        "lastSpokeAt": null, "begunBy": "person",
                        "parentSessionId": field("parentSessionId"), "workers": field("workers"),
                    });
                    let session: Session = serde_json::from_value(row).map_err(|error| error.to_string())?;
                    database.create_session(session.clone()).await?;
                    session
                }
            };
            Ok(LaunchedSession {
                session_id: session.id.clone(),
                reply: serde_json::to_value(&session).unwrap(),
                driver: Some(Box::new(Recording { seen })),
            })
        })
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

struct Fixture {
    _directory: tempfile::TempDir,
    state: WorkbenchState,
    seen: Seen,
    folder: String,
    worktree: String,
}

fn chat(id: &str, project: &str, folder: &str, cwd: &str, extra: Value) -> Session {
    let mut row = json!({
        "id": id, "provider": "claude", "externalId": null, "projectId": project,
        "projectPath": folder, "cwd": cwd, "model": null, "permissionMode": "default",
        "effort": null, "collaborationMode": null, "profile": null, "title": format!("{id} work"),
        "state": "idle", "origin": "app",
        "createdAt": now(), "lastActiveAt": now(),
        "lastSpokeAt": null, "begunBy": "person",
    });
    for (key, value) in extra.as_object().cloned().unwrap_or_default() {
        row[key] = value;
    }
    serde_json::from_value(row).unwrap()
}

/// In project-1: `alpha`, `beta` and orchestrator `orch` in the project's
/// folder, `gamma` in its worktree `b`, and `old`, last active a week ago.
/// In project-2: `far`.
async fn fixture() -> Fixture {
    // A chat's first message runs the topic picker; it reaches the stand-in
    // model, never a real one.
    let fake = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/watchers/claude");
    atelier::routes::set_tool_override("claude", Some(fake));
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("project").display().to_string();
    let worktree = directory.path().join("project/worktrees/b").display().to_string();
    let other = directory.path().join("other").display().to_string();
    for path in [&folder, &worktree, &other] {
        std::fs::create_dir_all(path).unwrap();
    }
    let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
    let paths = RegistryPaths {
        home: directory.path().to_path_buf(),
        system: std::collections::BTreeMap::from([("claude", directory.path().join("claude")), ("codex", directory.path().join("codex"))]),
        profiles: directory.path().join("profiles"),
        media: directory.path().join("media"),
    };
    let seen: Seen = Arc::default();
    let registry = WorkbenchRegistry::new(database, paths, Arc::new(Provider { seen: seen.clone() }));
    let state = WorkbenchState::new(registry);
    let week_ago = (chrono::Utc::now() - chrono::Duration::days(7)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let workers = json!({"workers": {"provider": "codex", "profileId": "work-account", "model": "gpt-test"}});
    let rows = [
        chat("alpha", "project-1", &folder, &folder, json!({})),
        chat("beta", "project-1", &folder, &folder, json!({})),
        chat("orch", "project-1", &folder, &folder, workers),
        chat("gamma", "project-1", &folder, &worktree, json!({})),
        chat("old", "project-1", &folder, &folder, json!({"lastActiveAt": week_ago})),
        chat("far", "project-2", &other, &other, json!({})),
    ];
    for row in rows {
        state.database().create_session(row).await.unwrap();
    }
    Fixture { _directory: directory, state, seen, folder, worktree }
}

async fn post(fixture: &Fixture, path: &str, body: Value) -> (u16, Value) {
    let request = axum::http::Request::post(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let answer = router(fixture.state.clone()).oneshot(request).await.unwrap();
    let status = answer.status().as_u16();
    let bytes = answer.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes)}));
    (status, json)
}

/// `atelier tool chat ACTION` as chat `session`.
async fn team(fixture: &Fixture, body: Value) -> (u16, Value) {
    post(fixture, "/team", body).await
}

async fn send(fixture: &Fixture, from: &str, to: &str, text: &str) -> (u16, Value) {
    team(fixture, json!({"action": "send", "session": from, "to": to, "text": text})).await
}

/// Every message chat `id` was told, sent or queued, with where it came from.
async fn told(fixture: &Fixture, id: &str, wait_ms: u64) -> Vec<(String, Value)> {
    let mut found = Vec::new();
    for _ in 0..(wait_ms / 50).max(1) {
        found = fixture
            .seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(k, fields)| k == "PromptSend" && fields["sessionId"] == id)
            .map(|(_, fields)| (fields["text"].as_str().unwrap_or_default().to_string(), fields["from"].clone()))
            .collect();
        for queued in fixture.state.database().queued_messages(id.to_string()).await.unwrap_or_default() {
            found.push((queued["text"].as_str().unwrap_or_default().to_string(), queued["from"].clone()));
        }
        if !found.is_empty() {
            return found;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    found
}

fn texts(found: &[(String, Value)]) -> String {
    found.iter().map(|(text, _)| text.as_str()).collect::<Vec<_>>().join("\n---\n")
}

fn interrupts(fixture: &Fixture, id: &str) -> usize {
    fixture.seen.lock().unwrap().iter().filter(|(k, fields)| k == "SessionInterrupt" && fields["sessionId"] == id).count()
}

async fn set_state(fixture: &Fixture, id: &str, state: &str) {
    let event = json!({"type": "session.state", "sessionId": id, "seq": 0, "at": chrono::Utc::now().to_rfc3339(), "state": state, "label": ""});
    fixture.state.database().append(serde_json::from_value(event).unwrap()).await.unwrap();
}

/// Chat `id`'s agent is running, as it is for any chat in a turn.
async fn wake(fixture: &Fixture, id: &str) {
    let (status, answer) = post(fixture, "/command", json!({"type": "session.resume", "sessionId": id})).await;
    assert_eq!(status, 200, "{id} could not be woken: {answer}");
}

/// Chat `id` is in the middle of a turn, in `state`.
async fn busy(fixture: &Fixture, id: &str, state: &str) {
    wake(fixture, id).await;
    set_state(fixture, id, state).await;
}

/// The user sends chat `id` a message, as the chat's Send button does.
/// The fields its agent got.
async fn person_sends(fixture: &Fixture, id: &str, text: &str) -> Value {
    let (status, answer) = post(fixture, "/command", json!({"type": "prompt.send", "sessionId": id, "text": text, "images": []})).await;
    assert_eq!(status, 200, "the message to {id} was refused: {answer}");
    let seen = fixture.seen.lock().unwrap();
    let (_, fields) = seen
        .iter()
        .rev()
        .find(|(k, fields)| k == "PromptSend" && fields["sessionId"] == id && fields["text"] == text)
        .unwrap_or_else(|| panic!("{id}'s agent did not get the message"));
    fields.clone()
}

fn error_of(answer: &Value) -> String {
    answer["error"].as_str().unwrap_or_default().to_lowercase()
}

/// Chat `id` edits `path` (absolute), as its provider reports a finished
/// edit. A chat edits in a turn, so it is running a tool.
async fn edits(fixture: &Fixture, id: &str, call: &str, path: &str) {
    busy(fixture, id, "running_tool").await;
    for event in [
        json!({"type": "tool.started", "sessionId": id, "seq": 0, "at": now(), "toolCallId": call, "name": "Edit",
            "title": format!("Edit {path}"), "parentToolCallId": null, "acpKind": "edit",
            "input": {"file_path": path}, "locations": [{"path": path}]}),
        json!({"type": "tool.completed", "sessionId": id, "seq": 0, "at": now(), "toolCallId": call, "ok": true, "output": "edited"}),
    ] {
        let event: atelier::workbench::protocol::Event = serde_json::from_value(event).unwrap();
        fixture.state.database().append(event).await.unwrap();
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
}

// ---- Messages ----

#[tokio::test]
async fn a_plain_chat_can_message_another_chat() {
    let fixture = fixture().await;
    let (status, answer) = send(&fixture, "alpha", "beta", "I renamed login() to sign_in() in src/auth.ts.").await;
    assert_eq!(status, 200, "send answered {status}: {answer}");
    assert_eq!(answer["delivery"], "sent", "{answer}");
    let found = told(&fixture, "beta", 2000).await;
    let (text, from) = found.iter().find(|(text, _)| text.contains("sign_in()")).unwrap_or_else(|| panic!("beta was not told: {found:?}"));
    assert_eq!(from["kind"], "chat", "the message does not say a chat sent it: {from}");
    assert!(from["label"].as_str().unwrap_or_default().contains("alpha work"), "the label does not name the sender: {from}");
    assert!(text.contains("<atelier_chat_message") && text.contains("alpha"), "the message does not name the sending chat: {text}");
    assert!(text.contains("atelier tool chat send"), "the message does not say how to reply: {text}");
}

/// The driver of chat `id` was handed a prompt containing `text`: it went
/// into the running turn, not into the app's queue.
fn steered(fixture: &Fixture, id: &str, text: &str) -> bool {
    fixture.seen.lock().unwrap().iter().any(|(k, fields)| {
        k == "PromptSend" && fields["sessionId"] == id && fields["text"].as_str().is_some_and(|t| t.contains(text))
    })
}

async fn queued_texts(fixture: &Fixture, id: &str) -> Vec<String> {
    fixture.state.database().queued_messages(id.to_string()).await.unwrap_or_default().iter()
        .filter_map(|queued| queued["text"].as_str().map(str::to_string))
        .collect()
}

#[tokio::test]
async fn a_message_to_a_busy_chat_goes_in_after_its_current_tool_call() {
    let fixture = fixture().await;
    busy(&fixture, "beta", "running_tool").await;
    let (status, answer) = send(&fixture, "alpha", "beta", "When you are done, rebase on my branch.").await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["delivery"], "afterToolCall", "a message to a busy chat was not delivered after its tool call: {answer}");
    assert!(steered(&fixture, "beta", "rebase on my branch"), "the message did not go into beta's running turn");
    assert_eq!(interrupts(&fixture, "beta"), 0, "a plain message interrupted the busy chat");
    assert!(queued_texts(&fixture, "beta").await.is_empty(), "a plain message waited in the queue for the turn to end");
}

#[tokio::test]
async fn a_queued_message_waits_for_the_turn_to_end() {
    let fixture = fixture().await;
    busy(&fixture, "beta", "running_tool").await;
    let (status, answer) = team(&fixture, json!({"action": "send", "session": "alpha", "to": "beta", "text": "Later: rebase on my branch.", "queue": true})).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["delivery"], "queued", "--queue did not queue: {answer}");
    assert!(!steered(&fixture, "beta", "rebase on my branch"), "a queued message went into the running turn");
    assert_eq!(interrupts(&fixture, "beta"), 0, "a queued message interrupted the busy chat");
}

#[tokio::test]
async fn an_urgent_message_interrupts_a_busy_chat() {
    let fixture = fixture().await;
    busy(&fixture, "beta", "streaming").await;
    let (status, answer) = team(&fixture, json!({"action": "send", "session": "alpha", "to": "beta", "text": "Stop: I am migrating the schema.", "urgent": true})).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["delivery"], "interrupted", "--urgent did not interrupt: {answer}");
    assert_eq!(interrupts(&fixture, "beta"), 1, "--urgent did not end the running turn");
}

#[tokio::test]
async fn the_users_send_now_still_interrupts_the_turn() {
    let fixture = fixture().await;
    busy(&fixture, "beta", "running_tool").await;
    let (status, answer) = post(&fixture, "/command", json!({"type": "prompt.send", "sessionId": "beta", "text": "Stop and look at this.", "images": []})).await;
    assert_eq!(status, 200, "the user's message was refused: {answer}");
    assert_eq!(interrupts(&fixture, "beta"), 1, "the user's Send now no longer ends the running turn");
}

#[tokio::test]
async fn an_orchestrators_message_to_its_worker_goes_in_after_its_tool_call() {
    let fixture = fixture().await;
    let (status, answer) = post(&fixture, "/workers", json!({"action": "start", "session": "orch", "title": "login form", "text": "Fix the login form."})).await;
    assert_eq!(status, 200, "{answer}");
    let worker = answer["workerId"].as_str().unwrap().to_string();
    set_state(&fixture, &worker, "running_tool").await;
    let (status, answer) = send(&fixture, "orch", &worker, "Use the other form.").await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["delivery"], "afterToolCall", "the orchestrator's message was not delivered after the tool call: {answer}");
    assert_eq!(interrupts(&fixture, &worker), 0, "the orchestrator's plain message interrupted its worker");
}

#[tokio::test]
async fn a_worker_can_message_its_orchestrator() {
    let fixture = fixture().await;
    let (_, answer) = post(&fixture, "/workers", json!({"action": "start", "session": "orch", "title": "login form", "text": "Fix the login form."})).await;
    let worker = answer["workerId"].as_str().unwrap().to_string();
    let before = told(&fixture, "orch", 50).await.len();
    let (status, answer) = send(&fixture, &worker, "orch", "Should the form keep the remember-me box?").await;
    assert_eq!(status, 200, "{answer}");
    let found = told(&fixture, "orch", 2000).await;
    assert!(found.iter().skip(before).any(|(text, _)| text.contains("remember-me")), "the orchestrator was not told: {found:?}");
}

#[tokio::test]
async fn a_chat_in_another_project_can_be_messaged() {
    let fixture = fixture().await;
    let (status, answer) = send(&fixture, "alpha", "far", "Your API now returns 404 for /v1/users.").await;
    assert_eq!(status, 200, "{answer}");
    let found = told(&fixture, "far", 2000).await;
    assert!(found.iter().any(|(text, _)| text.contains("/v1/users")), "the other project's chat was not told: {found:?}");
}

#[tokio::test]
async fn a_reply_names_the_message_it_answers() {
    let fixture = fixture().await;
    let (_, first) = send(&fixture, "alpha", "beta", "Which port does the test server use?").await;
    let asked = first["messageId"].as_str().unwrap_or_else(|| panic!("send gave no message ID: {first}")).to_string();
    let (status, answer) = team(&fixture, json!({"action": "send", "session": "beta", "to": "alpha", "text": "Port 3018.", "replyTo": asked})).await;
    assert_eq!(status, 200, "{answer}");
    let found = told(&fixture, "alpha", 2000).await;
    let (text, _) = found.iter().find(|(text, _)| text.contains("Port 3018")).unwrap_or_else(|| panic!("alpha was not told: {found:?}"));
    assert!(text.contains(&asked), "the reply does not name the message it answers: {text}");
}

#[tokio::test]
async fn a_message_to_an_unknown_chat_or_to_itself_is_refused() {
    let fixture = fixture().await;
    let (status, answer) = send(&fixture, "alpha", "nobody", "hello").await;
    assert!(status >= 400, "a message to an unknown chat was accepted: {answer}");
    assert!(error_of(&answer).contains("nobody"), "the refusal does not name the chat: {answer}");
    let (status, answer) = send(&fixture, "alpha", "alpha", "hello").await;
    assert!(status >= 400, "a chat messaged itself: {answer}");
    let (status, answer) = send(&fixture, "alpha", "beta", "   ").await;
    assert!(status >= 400, "an empty message was accepted: {answer}");
}

#[tokio::test]
async fn a_chat_that_floods_another_is_stopped() {
    let fixture = fixture().await;
    let mut refused = None;
    for n in 0..30 {
        let (status, answer) = send(&fixture, "alpha", "beta", &format!("ping {n}")).await;
        if status >= 400 {
            refused = Some((n, answer));
            break;
        }
    }
    let (n, answer) = refused.unwrap_or_else(|| panic!("thirty messages in a row to one chat were all accepted"));
    assert!(n >= 5, "the limit stopped ordinary use after {n} messages: {answer}");
    assert!(error_of(&answer).contains("too many"), "the refusal does not say why: {answer}");
    let (status, answer) = send(&fixture, "alpha", "gamma", "a different chat").await;
    assert_eq!(status, 200, "the limit on one chat stopped messages to another: {answer}");
}

// ---- Who ----

#[tokio::test]
async fn who_lists_this_projects_other_active_chats() {
    let fixture = fixture().await;
    wake(&fixture, "beta").await;
    set_state(&fixture, "beta", "running_tool").await;
    let (status, answer) = team(&fixture, json!({"action": "who", "session": "alpha"})).await;
    assert_eq!(status, 200, "{answer}");
    let chats = answer["chats"].as_array().unwrap_or_else(|| panic!("who gave no chats: {answer}"));
    let ids: Vec<&str> = chats.iter().filter_map(|chat| chat["id"].as_str()).collect();
    for id in ["beta", "orch", "gamma"] {
        assert!(ids.contains(&id), "who left out {id}: {ids:?}");
    }
    for id in ["alpha", "far", "old"] {
        assert!(!ids.contains(&id), "who listed {id}: {ids:?}");
    }
    let beta = chats.iter().find(|chat| chat["id"] == "beta").unwrap();
    assert_eq!(beta["state"], "running_tool", "{beta}");
    assert_eq!(beta["title"], "beta work", "{beta}");
    assert_eq!(beta["cwd"], fixture.folder.as_str(), "{beta}");
    let gamma = chats.iter().find(|chat| chat["id"] == "gamma").unwrap();
    assert_eq!(gamma["cwd"], fixture.worktree.as_str(), "{gamma}");
    let (_, all) = team(&fixture, json!({"action": "who", "session": "alpha", "all": true})).await;
    assert!(all["chats"].as_array().unwrap().iter().any(|chat| chat["id"] == "old"), "who --all left out an old chat: {all}");
}

#[tokio::test]
async fn who_shows_the_files_each_chat_edited_recently() {
    let fixture = fixture().await;
    edits(&fixture, "beta", "t1", &format!("{}/src/auth.ts", fixture.folder)).await;
    let (_, answer) = team(&fixture, json!({"action": "who", "session": "alpha"})).await;
    let beta = answer["chats"].as_array().unwrap().iter().find(|chat| chat["id"] == "beta").cloned().unwrap();
    let files: Vec<&str> = beta["files"].as_array().map(|f| f.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    assert_eq!(files, vec!["src/auth.ts"], "who does not show beta's edit relative to its folder: {beta}");
}

// ---- Edit notes ----

#[tokio::test]
async fn an_edit_in_the_same_worktree_tells_the_chat_that_edited_the_file_before() {
    let fixture = fixture().await;
    let file = format!("{}/src/auth.ts", fixture.folder);
    edits(&fixture, "alpha", "t1", &file).await;
    edits(&fixture, "beta", "t2", &file).await;
    let found = told(&fixture, "alpha", 3000).await;
    let (text, from) = found.iter().find(|(text, _)| text.contains("src/auth.ts")).unwrap_or_else(|| panic!("alpha was not told: {found:?}"));
    assert!(text.contains("beta work"), "the note does not name the chat that edited it: {text}");
    assert!(text.to_lowercase().contains("read it again"), "the note does not say to read the file again: {text}");
    assert_eq!(from["kind"], "team", "{from}");
}

#[tokio::test]
async fn an_edit_in_the_same_worktree_tells_the_editor_who_edited_the_file_before() {
    let fixture = fixture().await;
    let file = format!("{}/src/auth.ts", fixture.folder);
    edits(&fixture, "alpha", "t1", &file).await;
    edits(&fixture, "beta", "t2", &file).await;
    let found = told(&fixture, "beta", 3000).await;
    let (text, _) = found.iter().find(|(text, _)| text.contains("src/auth.ts")).unwrap_or_else(|| panic!("beta was not told: {found:?}"));
    assert!(text.contains("alpha work"), "the note does not name the chat that edited it before: {text}");
}

#[tokio::test]
async fn a_chat_is_never_told_about_its_own_edits() {
    let fixture = fixture().await;
    let file = format!("{}/src/auth.ts", fixture.folder);
    edits(&fixture, "alpha", "t1", &file).await;
    edits(&fixture, "alpha", "t2", &file).await;
    edits(&fixture, "beta", "t3", &file).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let found = told(&fixture, "alpha", 2000).await;
    let notes: Vec<&String> = found.iter().map(|(text, _)| text).filter(|text| text.contains("src/auth.ts")).collect();
    assert_eq!(notes.len(), 1, "alpha was not told exactly once, about beta's edit: {notes:?}");
    assert!(notes[0].contains("beta work") && !notes[0].contains("alpha work"), "the note is about the chat's own edit: {}", notes[0]);
}

#[tokio::test]
async fn a_chat_that_stopped_is_not_told() {
    let fixture = fixture().await;
    let file = format!("{}/src/auth.ts", fixture.folder);
    edits(&fixture, "alpha", "t1", &file).await;
    edits(&fixture, "beta", "t2", &file).await;
    set_state(&fixture, "alpha", "stopped").await;
    let before = told(&fixture, "alpha", 2000).await.len();
    edits(&fixture, "orch", "t3", &file).await;
    let found = told(&fixture, "beta", 3000).await;
    assert!(found.iter().any(|(text, _)| text.contains("orch work")), "the active chat was not told: {}", texts(&found));
    let stopped = told(&fixture, "alpha", 500).await;
    assert_eq!(stopped.len(), before, "a stopped chat was told: {}", texts(&stopped));
}

#[tokio::test]
async fn an_edit_note_never_interrupts_a_turn() {
    let fixture = fixture().await;
    let file = format!("{}/src/auth.ts", fixture.folder);
    edits(&fixture, "alpha", "t1", &file).await;
    set_state(&fixture, "alpha", "running_tool").await;
    edits(&fixture, "beta", "t2", &file).await;
    let found = told(&fixture, "alpha", 3000).await;
    assert!(found.iter().any(|(text, _)| text.contains("src/auth.ts")), "the busy chat was not told: {found:?}");
    assert_eq!(interrupts(&fixture, "alpha"), 0, "an edit note interrupted the chat's turn");
}

#[tokio::test]
async fn a_note_for_a_chat_between_turns_waits_for_its_next_message() {
    let fixture = fixture().await;
    let file = format!("{}/src/auth.ts", fixture.folder);
    edits(&fixture, "alpha", "t1", &file).await;
    set_state(&fixture, "alpha", "idle").await;
    edits(&fixture, "beta", "t2", &file).await;
    let early = told(&fixture, "alpha", 500).await;
    assert!(early.is_empty(), "a chat between turns was woken for an edit note: {}", texts(&early));
    let fields = person_sends(&fixture, "alpha", "continue").await;
    let notes = fields["teamNotes"].as_array().map(|notes| notes.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    assert!(notes.contains("src/auth.ts") && notes.contains("beta work"), "the next message did not carry the edit note: {fields}");
    let again = person_sends(&fixture, "alpha", "and this").await;
    assert!(again.get("teamNotes").is_none(), "an edit note was carried twice: {again}");
}

#[tokio::test]
async fn a_chat_is_told_when_another_starts_editing_in_its_folder() {
    let fixture = fixture().await;
    wake(&fixture, "alpha").await;
    edits(&fixture, "beta", "t1", &format!("{}/src/settings.ts", fixture.folder)).await;
    edits(&fixture, "beta", "t2", &format!("{}/src/other.ts", fixture.folder)).await;
    let fields = person_sends(&fixture, "alpha", "continue").await;
    let notes: Vec<&str> = fields["teamNotes"].as_array().map(|notes| notes.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let started: Vec<&&str> = notes.iter().filter(|note| note.contains("beta work")).collect();
    assert_eq!(started.len(), 1, "alpha was not told once that beta works in its folder: {fields}");
    assert!(started[0].contains("atelier tool chat who"), "the note does not say how to see the team: {}", started[0]);
    let gamma = person_sends(&fixture, "gamma", "continue").await;
    assert!(gamma.get("teamNotes").is_none(), "a chat in another worktree was told: {gamma}");
}

#[tokio::test]
async fn an_edit_in_another_worktree_gives_one_merge_conflict_note_per_file() {
    let fixture = fixture().await;
    edits(&fixture, "alpha", "t1", &format!("{}/src/auth.ts", fixture.folder)).await;
    edits(&fixture, "gamma", "t2", &format!("{}/src/auth.ts", fixture.worktree)).await;
    edits(&fixture, "gamma", "t3", &format!("{}/src/auth.ts", fixture.worktree)).await;
    edits(&fixture, "alpha", "t4", &format!("{}/src/auth.ts", fixture.folder)).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    for (id, other) in [("alpha", "gamma work"), ("gamma", "alpha work")] {
        let found = told(&fixture, id, 2000).await;
        let notes: Vec<&String> = found.iter().map(|(text, _)| text).filter(|text| text.contains("src/auth.ts")).collect();
        assert_eq!(notes.len(), 1, "{id} was not told exactly once: {notes:?}");
        assert!(notes[0].contains("merge conflict"), "the note does not warn of a merge conflict: {}", notes[0]);
        assert!(notes[0].contains(other), "the note does not name the other chat: {}", notes[0]);
        assert!(!notes[0].to_lowercase().contains("read it again"), "a chat in another worktree was told to read its own copy again: {}", notes[0]);
    }
}

// ---- The tool and the guidance ----

#[tokio::test]
async fn the_chat_tool_has_send_and_who() {
    let outcome = atelier::rules::tool("chat", &["help".to_string()]).await;
    assert_eq!(outcome, Ok(0), "`atelier tool chat help` is not a working tool: {outcome:?}");
}

#[test]
fn every_chat_is_told_it_works_in_a_team() {
    let text = include_str!("../../../machinery/skills/atelier/SKILL.md");
    for needed in ["atelier tool chat who", "atelier tool chat send", "## Team"] {
        assert!(text.contains(needed), "the Atelier guidance misses {needed:?}");
    }
}

#[tokio::test]
async fn a_message_to_a_chat_on_a_stopped_account_waits_and_says_why() {
    use atelier::workbench::usage_stop;
    let fixture = fixture().await;
    let folder = fixture.folder.clone();
    let on_stopped = chat("delta", "project-1", &folder, &folder, json!({"profile": "team-stopped-account"}));
    fixture.state.database().create_session(on_stopped).await.unwrap();
    usage_stop::stop_account(fixture.state.registry(), "claude", "team-stopped-account", 75).await;
    let (status, answer) = send(&fixture, "alpha", "delta", "Rebase on my branch.").await;
    let queued = queued_texts(&fixture, "delta").await;
    usage_stop::release("claude", "team-stopped-account");
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["delivery"], "stopped", "the sender was not told the chat's account is stopped: {answer}");
    assert!(answer["note"].as_str().unwrap_or("").contains("75%"), "the note does not say why it waits: {answer}");
    assert_eq!(queued.len(), 1, "the message did not wait in the queue once: {queued:?}");
}

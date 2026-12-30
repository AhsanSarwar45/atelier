//! Stop and Close mean the same for every chat, workers included. Stop: the
//! agent's process runs and the agent does nothing. Close: the process ended.
//!
//! A status says what is true now, so each of these looks at the real process
//! of a stand-in agent, not only at the word the app gives.
use crate::agy_app::{eventually, text, App, Chat};
use crate::made_up_provider::{app, log};
use atelier::routes::workbench::{router, WorkbenchState};
use atelier::workbench::{
    actor::ChatDb,
    protocol::Command,
    registry::{LaunchFuture, RegistryPaths, SessionFactory, WorkbenchRegistry},
};
use axum::body::Body;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;

/// Longer than the app waits for an agent to obey Stop.
const OBEYED: Duration = Duration::from_secs(12);

/// Whether the process runs. One that ended and was not yet collected does not.
fn runs(pid: u64) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|stat| stat.rsplit(')').next().is_some_and(|rest| !rest.trim_start().starts_with('Z')))
}

/// The state every list shows for the chat.
async fn state(app: &App, id: &str) -> String {
    app.saved(id).await["state"].as_str().unwrap_or_default().to_string()
}

/// The state once it is `wanted`, or the last one seen.
async fn settles(app: &App, id: &str, wanted: &str) -> String {
    let deadline = Instant::now() + OBEYED;
    loop {
        let now = state(app, id).await;
        if now == wanted || Instant::now() > deadline {
            return now;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A chat in the middle of a turn, and the process of its agent.
async fn working<'a>(app: &'a App, prompt: &str) -> (Chat<'a>, u64) {
    let mut chat = app.chat_with(json!({"provider": "made-up", "permissionMode": "ask"})).await;
    chat.send(prompt).await;
    chat.answering().await;
    let pid = log(app, "prompt")[0]["pid"].as_u64().unwrap();
    assert!(runs(pid), "the agent works");
    (chat, pid)
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_keeps_the_process_and_the_same_agent_goes_on() {
    let app = app().await;
    let (mut chat, pid) = working(&app, "WAIT").await;
    chat.command("session.stop", json!({})).await;
    let shown = settles(&app, &chat.id, "stopped").await;
    assert!(shown == "stopped" && runs(pid), "STOP_ENDED_THE_PROCESS shown {shown}, process runs: {}", runs(pid));
    chat.rest().await;
    chat.send("Hello").await;
    assert_eq!(text(&chat.rest().await), "Hello from Made Up.");
    assert_eq!(log(&app, "prompt")[1]["pid"].as_u64(), Some(pid), "another agent was started");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_does_not_obey_stop_is_ended_and_the_chat_is_closed() {
    let app = app().await;
    let (chat, pid) = working(&app, "WAIT STUBBORN").await;
    chat.command("session.stop", json!({})).await;
    eventually("the end of the process", async || !runs(pid)).await;
    let shown = settles(&app, &chat.id, "dormant").await;
    assert_eq!(shown, "dormant", "NOT_SHOWN_CLOSED the process ended");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_chat_can_be_closed_which_ends_its_process() {
    let app = app().await;
    let (chat, pid) = working(&app, "WAIT").await;
    chat.command("session.stop", json!({})).await;
    settles(&app, &chat.id, "stopped").await;
    assert!(runs(pid), "STOP_ENDED_THE_PROCESS before Close");
    chat.command("session.close", json!({})).await;
    eventually("the end of the process", async || !runs(pid)).await;
    assert_eq!(settles(&app, &chat.id, "dormant").await, "dormant");
}

/// Nothing tells the app that a process ended but the process.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_chat_whose_process_ends_by_itself_is_closed() {
    let app = app().await;
    let (chat, pid) = working(&app, "WAIT").await;
    chat.command("session.stop", json!({})).await;
    settles(&app, &chat.id, "stopped").await;
    let ended = std::process::Command::new("kill").args(["-9", &pid.to_string()]).stderr(std::process::Stdio::null()).status();
    let _ = ended.unwrap();
    eventually("the end of the process", async || !runs(pid)).await;
    let shown = settles(&app, &chat.id, "dormant").await;
    assert_eq!(shown, "dormant", "NOT_SHOWN_CLOSED the process ended");
}

/// A message waits until the user sends one, as a stop is not a reason to go on.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_message_stays_queued_after_stop() {
    let app = app().await;
    let (chat, _) = working(&app, "WAIT").await;
    chat.command("prompt.queue", json!({"text": "Next thing"})).await;
    chat.command("session.stop", json!({})).await;
    settles(&app, &chat.id, "stopped").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let prompts = log(&app, "prompt");
    assert_eq!(prompts.len(), 1, "the queued message was sent: {prompts:?}");
}

/// The stand-in's subagents go on when only the main turn is cancelled.
#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_the_subagents_too_and_keeps_the_process() {
    let app = crate::agy_app::app().await;
    let chat = app.chat().await;
    chat.send("SCENE-SUBAGENTS").await;
    eventually("both at work", async || app.events("subagent").len() == 2).await;
    let subagents = app.events("subagent");
    let pid = subagents[0]["pid"].as_u64().unwrap();
    chat.command("session.stop", json!({})).await;
    let shown = settles(&app, &chat.id, "stopped").await;
    assert!(shown == "stopped" && runs(pid), "STOP_ENDED_THE_PROCESS shown {shown}, process runs: {}", runs(pid));
    let told: Vec<Value> = app.events("cancel").into_iter().map(|one| one["sessionId"].clone()).collect();
    for subagent in &subagents {
        assert!(told.contains(&subagent["conversation"]), "a subagent works on: {subagent}, cancelled {told:?}");
    }
}

/// Starts nothing: these chats have no agent.
struct Nobody;

impl SessionFactory for Nobody {
    fn launch<'a>(&'a self, _: ChatDb, _: &'a Command) -> LaunchFuture<'a> {
        Box::pin(async { Err("no agent here".to_string()) })
    }
}

fn opened(folder: &Path) -> WorkbenchState {
    let paths = RegistryPaths {
        home: folder.to_path_buf(),
        system: std::collections::BTreeMap::from([("claude", folder.join("claude")), ("codex", folder.join("codex"))]),
        profiles: folder.join("profiles"),
        media: folder.join("media"),
    };
    let database = ChatDb::open(&folder.join("workbench.db")).unwrap();
    WorkbenchState::new(WorkbenchRegistry::new(database, paths, Arc::new(Nobody)))
}

async fn call(state: &WorkbenchState, method: &str, path: &str, body: Value) -> (u16, Value) {
    let request = axum::http::Request::builder().method(method).uri(path)
        .header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    let answer = router(state.clone()).oneshot(request).await.unwrap();
    let status = answer.status().as_u16();
    let bytes = answer.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes)})))
}

/// Chats of an earlier run of the app, each last heard of in another state.
#[tokio::test]
async fn a_chat_without_an_agent_is_closed_whatever_it_did_last() {
    let folder = tempfile::tempdir().unwrap();
    let project = folder.path().join("project").display().to_string();
    std::fs::create_dir_all(&project).unwrap();
    let before = opened(folder.path());
    let last = ["stopped", "errored", "idle", "running_tool"];
    for state in last {
        before.database().create_session(serde_json::from_value(json!({
            "id": state, "provider": "claude", "externalId": format!("thread-{state}"), "projectId": "project-1",
            "projectPath": project, "cwd": project, "model": null, "permissionMode": "default",
            "effort": null, "collaborationMode": null, "profile": null, "title": state, "state": state, "origin": "app",
            "createdAt": "2026-11-14T00:00:00.000Z", "lastActiveAt": "2026-11-14T00:00:00.000Z",
            "lastSpokeAt": "2026-11-14T00:00:00.000Z", "begunBy": "person",
        })).unwrap()).await.unwrap();
    }
    drop(before);
    let state = opened(folder.path());
    let (_, rows) = call(&state, "GET", "/sessions", Value::Null).await;
    let shown: Vec<_> = last.iter().map(|id| {
        let row = rows.as_array().unwrap().iter().find(|row| row["id"] == *id).unwrap_or_else(|| panic!("no {id} in {rows}"));
        (*id, row["state"].as_str().unwrap_or_default().to_string())
    }).collect();
    assert!(shown.iter().all(|(_, state)| state == "dormant"), "NOT_SHOWN_CLOSED {shown:?}");
}

/// Chats that were made and never used: nothing runs for them either. One of
/// them still waits for the user to choose its model.
#[tokio::test]
async fn a_chat_that_was_never_used_is_closed() {
    let folder = tempfile::tempdir().unwrap();
    let project = folder.path().join("project").display().to_string();
    std::fs::create_dir_all(&project).unwrap();
    let state = opened(folder.path());
    let mut shown = Vec::new();
    for provider in ["claude", "codex", "local"] {
        state.database().create_session(serde_json::from_value(json!({
            "id": provider, "provider": provider, "externalId": null, "projectId": "project-1",
            "projectPath": project, "cwd": project, "model": null, "permissionMode": "default",
            "effort": null, "collaborationMode": null, "profile": null, "title": null, "state": "idle", "origin": "app",
            "createdAt": "2026-11-14T00:00:00.000Z", "lastActiveAt": "2026-11-14T00:00:00.000Z", "begunBy": "person",
        })).unwrap()).await.unwrap();
        shown.push((provider, state.database().get_session(provider.into()).await.unwrap().unwrap().state));
    }
    assert!(shown.iter().all(|(_, state)| state == "dormant"), "NOT_SHOWN_CLOSED {shown:?}");
}

/// A saved status is out of date as soon as the process changes, so there is
/// no place to save one.
#[test]
fn no_status_is_saved() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("workbench.db");
    drop(ChatDb::open(&file).unwrap());
    let database = rusqlite::Connection::open(&file).unwrap();
    let mut columns = database.prepare("SELECT name FROM pragma_table_info('session')").unwrap();
    let saved: Vec<String> = columns.query_map([], |row| row.get(0)).unwrap().map(Result::unwrap)
        .filter(|name: &String| name == "state" || name.starts_with("said_")).collect();
    assert!(saved.is_empty(), "STATUS_IS_SAVED in {saved:?}");
}

#[tokio::test]
async fn an_orchestrator_closes_its_own_worker_and_no_other() {
    let fixture = crate::worker_chats::fixture().await;
    let worker = crate::worker_chats::started(&fixture, "orch-a", "login form").await;
    let close = |session: &str| json!({"action": "close", "session": session, "worker": worker});
    let (status, answer) = call(&fixture.state, "POST", "/workers", close("orch-b")).await;
    assert!((400..500).contains(&status) && answer.to_string().contains("not your worker"), "CLOSE_REFUSAL {status} {answer}");
    let (status, answer) = call(&fixture.state, "POST", "/workers", close("orch-a")).await;
    assert_eq!(status, 200, "{answer}");
    let (_, listed) = call(&fixture.state, "POST", "/workers", json!({"action": "list", "session": "orch-a"})).await;
    assert_eq!(listed["workers"][0]["state"], "dormant", "{listed}");
}

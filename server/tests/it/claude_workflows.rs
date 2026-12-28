//! Claude's dynamic workflows (the `Workflow` tool, used in ultracode): one
//! run with phases and agents, shown while it runs, when it ends, and after a
//! reload.
//!
//! `fixtures/claude-workflow` is what Claude Code 2.1.358 wrote for a
//! two-agent workflow on 2026-12-26: the chat's transcript, the run's own
//! file and each agent's transcript.

use atelier::provider_cli::{self, records::{Records, SavedChat}, ProviderId};
use atelier::routes::workbench::{router, WorkbenchState};
use atelier::workbench::{
    acp::normalize::AcpNormalizer,
    actor::ChatDb,
    records,
    protocol::{Command, Event},
    registry::{LaunchFuture, RegistryPaths, SessionFactory, WorkbenchRegistry},
    status,
    store::Session,
};
use axum::body::Body;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tower::ServiceExt;

const CHAT: &str = "0de089a4-e2d4-4c20-aeb5-f7f639a66357";
const RUN: &str = "we90zo3l4";
const CALL: &str = "toolu_016nNTVkXwVZY8bgpcV8oVWD";
const FIRST_AGENT: &str = "a8216c0683aae7548";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude-workflow")
}

fn its_records() -> &'static dyn Records {
    provider_cli::find(&ProviderId::stored("claude")).unwrap().records().yes().unwrap()
}

/// Lays the recorded chat out as Claude does; its transcript.
fn recorded(config: &Path) -> PathBuf {
    let project = config.join("projects/-work-project");
    let beside = project.join(CHAT);
    let agents = beside.join("subagents/workflows/wf_02081a63-3d3");
    fs::create_dir_all(beside.join("workflows")).unwrap();
    fs::create_dir_all(&agents).unwrap();
    for entry in fs::read_dir(fixtures()).unwrap().flatten() {
        let name = entry.file_name().into_string().unwrap();
        let to = match name.as_str() {
            "chat.jsonl" => project.join(format!("{CHAT}.jsonl")),
            "run.json" => beside.join("workflows/wf_02081a63-3d3.json"),
            _ => agents.join(&name),
        };
        fs::copy(entry.path(), to).unwrap();
    }
    project.join(format!("{CHAT}.jsonl"))
}

fn chat() -> Session {
    serde_json::from_value(json!({
        "id": "chat-1", "provider": "claude", "externalId": CHAT, "projectId": "project-1",
        "projectPath": "/work/project", "cwd": "/work/project", "model": null, "permissionMode": "default",
        "effort": null, "collaborationMode": null, "profile": null, "title": "Echoes",
        "state": "idle", "origin": "app",
        "createdAt": "2026-12-26T09:00:00.000Z", "lastActiveAt": "2026-12-26T09:00:00.000Z",
        "lastSpokeAt": null, "begunBy": "person",
    }))
    .unwrap()
}

fn event(mut fields: Value) -> Event {
    for (key, value) in [("sessionId", json!("chat-1")), ("seq", json!(0)), ("at", json!("2026-12-26T09:20:25.906Z"))] {
        if fields.get(key).is_none() {
            fields[key] = value;
        }
    }
    serde_json::from_value(fields).unwrap()
}

/// The run's row as the chat was told of it when the tool answered.
fn launched() -> Event {
    event(json!({
        "type": "agent.started", "agentId": RUN, "toolCallId": CALL, "kind": "run",
        "what": "Two agents each run one short command", "agentType": "local_workflow", "model": null
    }))
}

async fn row(database: &ChatDb) -> Value {
    database
        .projected_agents("chat-1".into())
        .await
        .unwrap()
        .into_iter()
        .find(|agent| agent["id"] == RUN)
        .expect("the workflow has no row")
}

fn agents(workflow: &Value) -> Vec<(String, String, i64)> {
    workflow["agents"]
        .as_array()
        .unwrap_or_else(|| panic!("the workflow has no agents: {workflow}"))
        .iter()
        .map(|agent| {
            (
                agent["label"].as_str().unwrap_or_default().to_string(),
                agent["state"].as_str().unwrap_or_default().to_string(),
                agent["tokens"].as_i64().unwrap_or_default(),
            )
        })
        .collect()
}

fn both_done() -> Vec<(String, String, i64)> {
    vec![("first-echo".into(), "done".into(), 18623), ("second-echo".into(), "done".into(), 18623)]
}

#[tokio::test]
async fn a_running_workflow_shows_its_phases_and_agents() {
    let directory = tempfile::tempdir().unwrap();
    let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
    database.create_session(chat()).await.unwrap();
    database.append(launched()).await.unwrap();
    let mut normalizer = AcpNormalizer::default();
    let events = normalizer.update("chat-1", "claude", &json!({"sessionId": CHAT, "update": {
        "sessionUpdate": "async_task_progress", "asyncTaskId": RUN, "description": "Second: second-echo",
        "usage": {"totalTokens": 18623, "toolUses": 1, "durationMs": 5900},
        "_meta": {"atelier.dev/workflow": [
            {"type": "workflow_phase", "index": 1, "title": "First"},
            {"type": "workflow_phase", "index": 2, "title": "Second"},
            {"type": "workflow_agent", "index": 1, "label": "first-echo", "phaseIndex": 1, "agentId": FIRST_AGENT,
             "model": "claude-haiku-5-5", "state": "done", "startedAt": 1798276825914_i64, "tokens": 18623,
             "toolCalls": 1, "durationMs": 5875, "resultPreview": "ONE"},
            {"type": "workflow_agent", "index": 2, "label": "second-echo", "phaseIndex": 2, "agentId": "a14e392bcd5eaab5b",
             "model": "claude-haiku-5-5", "state": "start", "startedAt": 1798276831791_i64}
        ]}
    }}));
    database.append_many(events).await.unwrap();

    let row = row(&database).await;
    assert_eq!(row["state"], "running", "{row}");
    assert_eq!(row["tokens"], 18623, "{row}");
    let workflow = &row["workflow"];
    assert_eq!(workflow["phases"], json!([{"index": 1, "title": "First"}, {"index": 2, "title": "Second"}]), "phases missing from the row: {row}");
    assert_eq!(agents(workflow), vec![("first-echo".into(), "done".into(), 18623), ("second-echo".into(), "running".into(), 0)]);
    let first = &workflow["agents"][0];
    assert_eq!(first["id"], FIRST_AGENT);
    assert_eq!(first["phase"], 1);
    assert_eq!(first["model"], "claude-haiku-5-5");
    assert_eq!(first["seconds"], 6);
    assert_eq!(first["calls"], 1);
    assert_eq!(first["result"], "ONE");
}

#[tokio::test]
async fn a_finished_workflow_ends_with_its_totals_and_agents() {
    let directory = tempfile::tempdir().unwrap();
    let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
    database.create_session(chat()).await.unwrap();
    database.append(launched()).await.unwrap();
    let record = recorded(directory.path());

    status::settle_background(&database, &chat(), true, Some(&record), chrono::Utc::now()).await.unwrap();

    let row = row(&database).await;
    assert_eq!(row["state"], "done", "{row}");
    assert_eq!(row["tokens"], 37246, "the finished workflow has no totals: {row}");
    assert_eq!(row["calls"], 2, "{row}");
    assert_eq!(agents(&row["workflow"]), both_done());
}

#[tokio::test]
async fn an_imported_chat_has_its_workflow() {
    let directory = tempfile::tempdir().unwrap();
    recorded(directory.path());
    let session = chat();
    let saved = SavedChat { session: &session, id: CHAT, account: directory.path() };
    let events = its_records().read(saved).await.unwrap().unwrap().events;
    let of_run: Vec<&Value> = events.iter().filter(|event| event["agentId"] == RUN).collect();
    assert_eq!(of_run.first().map(|event| &event["type"]), Some(&json!("agent.started")), "{of_run:?}");
    let last = of_run.iter().rev().find(|event| event["type"] == "agent.finished").expect("the workflow never ends");
    assert_eq!(last["state"], "done");
    let workflow = of_run
        .iter()
        .rev()
        .map(|event| &event["workflow"])
        .find(|workflow| !workflow.is_null())
        .unwrap_or_else(|| panic!("no event carries the workflow's agents: {of_run:?}"));
    assert_eq!(agents(workflow), both_done());
}

struct NoProvider;

impl SessionFactory for NoProvider {
    fn launch<'a>(&'a self, _: ChatDb, _: &'a Command) -> LaunchFuture<'a> {
        Box::pin(async { Err("nothing is started here".to_string()) })
    }
}

#[tokio::test]
async fn a_workflow_agents_transcript_opens() {
    let directory = tempfile::tempdir().unwrap();
    let paths = RegistryPaths {
        home: directory.path().to_path_buf(),
        system: std::collections::BTreeMap::from([("claude", directory.path().join("claude")), ("codex", directory.path().join("codex"))]),
        profiles: directory.path().join("profiles"),
        media: directory.path().join("media"),
    };
    recorded(&paths.system["claude"]);
    let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
    let state = WorkbenchState::new(WorkbenchRegistry::new(database, paths, Arc::new(NoProvider)));
    state.database().create_session(chat()).await.unwrap();

    let request = axum::http::Request::get(format!("/history?session=chat-1&parent={FIRST_AGENT}"))
        .body(Body::empty())
        .unwrap();
    let answer = router(state).oneshot(request).await.unwrap();
    assert_eq!(answer.status().as_u16(), 200);
    let bytes = answer.into_body().collect().await.unwrap().to_bytes();
    let page: Value = serde_json::from_slice(&bytes).unwrap();
    let items = page["items"].as_array().unwrap();
    assert!(!items.is_empty(), "the workflow agent's transcript is empty");
    assert!(items.iter().any(|item| item["kind"] == "tool" && item.to_string().contains("sleep 4; echo one")), "{page}");
    assert!(items.iter().any(|item| item["kind"] != "tool" && item.to_string().contains("ONE")), "{page}");
}

/// Writes a transcript last changed `age` ago.
fn transcript(config: &Path, project: &str, id: &str, age: Duration) -> PathBuf {
    let path = config.join("projects").join(project).join(format!("{id}.jsonl"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "").unwrap();
    File::options().write(true).open(&path).unwrap().set_modified(SystemTime::now() - age).unwrap();
    path
}

const DAY: Duration = Duration::from_secs(86_400);

/// A chat moved to another folder leaves a copy of its transcript in the old
/// one. The copy is never written again, so every ending after the move was
/// missed. Tried both ways round: folders are listed in no fixed order.
#[test]
fn a_moved_chats_current_transcript_is_the_one_read() {
    let directory = tempfile::tempdir().unwrap();
    let config = directory.path();
    let other = "2a2c9d17-43a2-41b7-873c-f000e9d9810d";
    transcript(config, "-work-one", CHAT, 6 * DAY);
    let current = transcript(config, "-work-two", CHAT, Duration::ZERO);
    let other_current = transcript(config, "-work-one", other, Duration::ZERO);
    transcript(config, "-work-two", other, 6 * DAY);
    let found = (its_records().find(config, CHAT), its_records().find(config, other));
    assert_eq!(found, (Some(current), Some(other_current)), "a stale transcript was read");
}

#[test]
fn a_chat_moved_while_the_app_runs_is_followed_to_its_new_transcript() {
    let directory = tempfile::tempdir().unwrap();
    let config = directory.path();
    let before = transcript(config, "-work-one", CHAT, DAY);
    assert_eq!(records::find_lately("claude", config, CHAT), Some(before));
    let after = transcript(config, "-work-two", CHAT, Duration::ZERO);
    assert_eq!(records::find_lately("claude", config, CHAT), Some(after), "the old transcript is still read");
}

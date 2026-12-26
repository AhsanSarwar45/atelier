//! Everything that can need the user is on one list, and each item says only
//! how important it is. What that means on screen (pinned, counted, announced)
//! follows from the importance alone, by one rule, so no kind of request can
//! be left out of the pins by forgetting to add it there.
//!
//! `fixtures/pins.json` holds the rule and one item of every kind. The app's
//! pins are held to the same file (pins-by-importance.test.tsx).

use axum::body::Body;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use tower::ServiceExt;

use crate::worker_chats::{fixture, goes, started, Fixture};

fn contract() -> Value {
    serde_json::from_str(include_str!("../fixtures/pins.json")).unwrap()
}

/// `item` declares `importance`, and shows where that importance says.
pub(crate) fn declares(item: &Value, importance: &str) {
    assert_eq!(item["importance"], importance, "the item does not declare its importance: {item}");
    assert_eq!(item["shows"], contract()["importance"][importance], "{importance} is not shown by the one rule: {item}");
}

async fn waiting(fixture: &Fixture) -> Vec<Value> {
    let request = axum::http::Request::get("/waiting").body(Body::empty()).unwrap();
    let answer = atelier::routes::workbench::router(fixture.state.clone()).oneshot(request).await.unwrap();
    let bytes = answer.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn say(fixture: &Fixture, event: Value) {
    fixture.state.database().append(serde_json::from_value(event).unwrap()).await.unwrap();
}

/// A chat stopped on `asked` has one item of `kind` on the list, equal to the
/// contract's, until `answered`.
async fn waits_until_answered(kind: &str, asked: Value, answered: Value) {
    let fixture = fixture().await;
    let chat = started(&fixture, "orch-a", "login form").await;
    let stamped = |mut event: Value| {
        event["sessionId"] = json!(chat);
        event["seq"] = json!(0);
        event["at"] = json!("2026-11-14T00:00:01.000Z");
        event
    };
    goes(&fixture, &chat, &["thinking", "running_tool"]).await;
    say(&fixture, stamped(asked)).await;
    goes(&fixture, &chat, &["waiting_permission"]).await;

    let items = waiting(&fixture).await;
    assert_eq!(items.len(), 1, "the {kind} is not on the waiting list: {items:?}");
    let contract = contract();
    let expected = contract["items"].as_array().unwrap().iter().find(|item| item["kind"] == kind).unwrap();
    assert_eq!(items[0]["kind"], kind);
    assert_eq!(items[0]["sessionId"], chat.as_str());
    assert_eq!(items[0]["says"], expected["says"]);
    assert_eq!(items[0]["ask"]["id"], expected["ask"]["id"], "the item does not carry what is asked");
    declares(&items[0], expected["importance"].as_str().unwrap());

    say(&fixture, stamped(answered)).await;
    goes(&fixture, &chat, &["running_tool"]).await;
    assert_eq!(waiting(&fixture).await, Vec::<Value>::new(), "an answered {kind} still waits");
}

#[tokio::test]
async fn a_tool_permission_is_on_the_list_until_it_is_answered() {
    waits_until_answered(
        "permission",
        json!({"type": "ask.permission", "askId": "ask-1", "toolName": "Bash", "title": "rm -rf build", "input": {},
               "options": [{"id": "allow-once", "label": "Allow once", "kind": "allow_once"}, {"id": "reject", "label": "Reject", "kind": "reject_once"}]}),
        json!({"type": "ask.resolved", "askId": "ask-1", "chosen": "allow-once"}),
    )
    .await;
}

#[tokio::test]
async fn a_question_is_on_the_list_until_it_is_answered() {
    waits_until_answered(
        "question",
        json!({"type": "question.requested", "requestId": "question-1", "blocking": true,
               "questions": [{"id": "db", "header": "Database", "prompt": "Which database?", "selection": "single",
                              "options": [{"id": "pg", "label": "Postgres"}], "allowCustom": false, "secret": false}]}),
        json!({"type": "question.resolved", "requestId": "question-1", "answers": [{"questionId": "db", "optionIds": ["pg"]}]}),
    )
    .await;
}

#[tokio::test]
async fn a_proposed_plan_is_on_the_list_until_it_is_answered() {
    waits_until_answered(
        "plan",
        json!({"type": "plan.proposed", "proposalId": "plan-1", "markdown": "Move the cache first.",
               "actions": [{"id": "approve", "kind": "approve", "label": "Approve"}]}),
        json!({"type": "plan.resolved", "proposalId": "plan-1", "status": "approved", "actionId": "approve"}),
    )
    .await;
}

/// Root access is asked for through the root helper, which is stubbed here at
/// its socket: the grant waits, is approved and live, then ends.
#[tokio::test(flavor = "multi_thread")]
async fn root_access_is_on_the_list_from_the_request_until_it_ends() {
    use crate::done_needs_merge::{chat, start_with, CHAT};
    let scratch = tempfile::tempdir().unwrap();
    let (data, home, repo) = (scratch.path().join("data"), scratch.path().join("home"), scratch.path().join("repo"));
    for folder in [&data, &home, &repo] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let socket = scratch.path().join("root.sock");
    let state = std::sync::Arc::new(std::sync::Mutex::new("waiting"));
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let told = state.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().map_while(Result::ok) {
            let mut line = String::new();
            let _ = BufReader::new(&stream).read_line(&mut line);
            let grant = json!({"id": "g1", "title": "Fix audio", "why": "it crashes", "minutes": 60, "scope": "listed",
                "rollback": "undo", "state": *told.lock().unwrap(), "challenge": "Y2g", "nonce": "bg", "createdAt": 1, "changes": []});
            let _ = writeln!(stream, "{}", json!({"ok": true, "grant": grant, "grants": [grant]}));
        }
    });

    let (mut first, port) = start_with(&data, &home, &[]);
    let created: Value = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{port}/api/projects"))
        .json(&json!({"name": "Root test", "path": repo.display().to_string()}))
        .send().await.unwrap().json().await.unwrap();
    let _ = first.kill();
    let _ = first.wait();
    {
        let database = atelier::workbench::actor::ChatDb::open(&data.join("workbench.db")).unwrap();
        let mut row = chat(&repo, &repo, created["id"].as_str().unwrap());
        row.id = CHAT.into();
        row.project_id = created["id"].as_str().unwrap().into();
        database.create_session(row).await.unwrap();
        for event in [
            json!({"type": "tool.started", "toolCallId": "t1", "name": "Bash", "input": {"command": "atelier sudo request"}, "title": "Ask for root access", "parentToolCallId": null}),
            json!({"type": "tool.completed", "toolCallId": "t1", "ok": true, "output": "", "title": "Ask for root access", "presented": [{"type": "root-grant", "id": "g1"}]}),
        ] {
            let mut event = event;
            event["sessionId"] = json!(CHAT);
            event["seq"] = json!(0);
            event["at"] = json!("2026-11-14T00:00:01.000Z");
            database.append(serde_json::from_value(event).unwrap()).await.unwrap();
        }
    }
    let (mut app, port) = start_with(&data, &home, &[("ATELIER_SUDO_SOCKET", &socket)]);
    let mut seen = Vec::new();
    for now in ["waiting", "approved", "ended"] {
        *state.lock().unwrap() = now;
        let items: Vec<Value> = reqwest::get(format!("http://127.0.0.1:{port}/api/workbench/waiting")).await.unwrap().json().await.unwrap();
        seen.push(items);
    }
    let _ = app.kill();
    let _ = app.wait();
    assert_eq!(seen[0].len(), 1, "the root access request is not on the waiting list: {seen:?}");
    for (items, importance) in seen.iter().zip(["blocking", "ongoing"]) {
        assert_eq!(items[0]["kind"], "root-access");
        assert_eq!(items[0]["sessionId"], CHAT);
        assert_eq!(items[0]["grant"], "g1");
        assert_eq!(items[0]["says"], "Root access: Fix audio");
        declares(&items[0], importance);
    }
    assert_eq!(seen[2], Vec::<Value>::new(), "root access that ended is still on the list");
}

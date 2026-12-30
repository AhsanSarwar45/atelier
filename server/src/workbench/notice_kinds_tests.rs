//! Which chats are announced to the user, and the kind each notification is.
//!
//! A worker reports to its orchestrator, so nothing it finishes is announced
//! to the user. The kinds are the ones in `tests/fixtures/notification-kinds.json`.

use super::*;
use crate::workbench::store::Session;
use serde_json::{json, Value};

const WHEN: &str = "2026-01-01T00:00:01Z";

struct Board {
    chats: ChatDb,
    projects: Database,
    project: String,
    _directory: tempfile::TempDir,
}

impl Board {
    fn new() -> Board {
        let directory = tempfile::tempdir().unwrap();
        let projects = Database::new_in_memory().unwrap();
        let project = projects
            .create_project(crate::db::CreateProjectInput {
                name: "keystone".into(),
                path: "/work/keystone".into(),
                local_path: None,
                is_test: false,
            })
            .unwrap()
            .id;
        Board { chats: ChatDb::open(&directory.path().join("workbench.db")).unwrap(), projects, project, _directory: directory }
    }

    async fn chat(&self, id: &str, state: &str, more: Value) {
        let mut chat = json!({
            "id": id, "provider": "codex", "projectId": self.project, "projectPath": "/work/keystone", "cwd": "/work/keystone",
            "permissionMode": "default", "title": format!("Chat {id}"), "state": state, "origin": "app",
            "createdAt": WHEN, "lastActiveAt": WHEN,
        });
        chat.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.chats.create_session(serde_json::from_value::<Session>(chat).unwrap()).await.unwrap();
    }

    async fn says(&self, event: Value) {
        self.chats.append(serde_json::from_value(event).unwrap()).await.unwrap();
    }

    /// The tray's rows, as the page is sent them.
    async fn tray(&self) -> Vec<Value> {
        let rows = worth_saying(&self.chats, &self.projects, false).await.unwrap();
        rows.iter().map(|row| serde_json::to_value(row).unwrap()).collect()
    }

    async fn chats_in_tray(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.tray().await.iter().map(|row| row["id"].as_str().unwrap().to_string()).collect();
        ids.sort();
        ids
    }

    async fn pushes(&self, id: &str, state: &str) -> bool {
        worth_pushing(&self.chats, &self.projects, id, state).await.unwrap().is_some()
    }
}

fn permission(chat: &str) -> Value {
    json!({
        "type": "ask.permission", "sessionId": chat, "seq": 0, "at": WHEN, "askId": "ask-1",
        "toolName": "Bash", "title": "rm -rf build", "input": {}, "options": [],
    })
}

fn question(chat: &str) -> Value {
    json!({
        "type": "question.requested", "sessionId": chat, "seq": 0, "at": WHEN, "requestId": "question-1", "blocking": true,
        "questions": [{"id": "db", "header": "Database", "prompt": "Which database?", "selection": "single", "options": [], "allowCustom": true, "secret": false}],
    })
}

#[tokio::test]
async fn a_worker_that_ends_is_not_announced() {
    let board = Board::new();
    board.chat("orchestrator", "idle", json!({})).await;
    for state in ["idle", "stopped", "errored"] {
        board.chat(&format!("worker-{state}"), state, json!({"parentSessionId": "orchestrator"})).await;
    }
    assert_eq!(board.chats_in_tray().await, ["orchestrator"], "a worker is in the tray");
    assert!(board.pushes("orchestrator", "idle").await, "the orchestrator's own reply is not pushed");
    for state in ["idle", "stopped", "errored"] {
        assert!(!board.pushes(&format!("worker-{state}"), state).await, "a worker that is {state} was pushed");
    }
}

#[tokio::test]
async fn a_watchers_own_chat_is_not_announced() {
    let board = Board::new();
    board.chat("chat", "idle", json!({})).await;
    board.chat("watcher", "errored", json!({"parentSessionId": "chat", "origin": "watcher"})).await;
    assert_eq!(board.chats_in_tray().await, ["chat"], "a watcher's chat is in the tray");
    assert!(!board.pushes("watcher", "errored").await, "a watcher's chat was pushed");
}

/// Nobody else hears of a worker whose orchestrator was deleted.
#[tokio::test]
async fn a_worker_without_its_orchestrator_is_announced() {
    let board = Board::new();
    board.chat("orchestrator", "idle", json!({})).await;
    board.chat("worker", "idle", json!({"parentSessionId": "orchestrator"})).await;
    assert_eq!(board.chats_in_tray().await, ["orchestrator"], "a worker is in the tray");
    board.chats.delete_session("orchestrator".into()).await.unwrap();
    assert_eq!(board.chats_in_tray().await, ["worker"]);
    assert!(board.pushes("worker", "idle").await);
}

#[tokio::test]
async fn each_chat_notification_names_its_kind() {
    let board = Board::new();
    board.chat("finished", "idle", json!({})).await;
    board.chat("failed", "errored", json!({})).await;
    board.chat("permission", "waiting_permission", json!({})).await;
    board.says(permission("permission")).await;
    board.chat("question", "waiting_permission", json!({})).await;
    board.says(question("question")).await;
    // A question outlives its agent, and is then a row of its own.
    board.chat("asked", "dormant", json!({})).await;
    board.says(question("asked")).await;
    board.chat("orchestrator", "thinking", json!({})).await;
    board.chat("worker", "waiting_permission", json!({"parentSessionId": "orchestrator"})).await;
    board.says(permission("worker")).await;

    let rows = board.tray().await;
    let kind = |id: &str| rows.iter().find(|row| row["id"] == id).map(|row| row["kind"].clone()).unwrap_or_default();
    for (chat, expected) in [
        ("finished", "finished"),
        ("failed", "error"),
        ("permission", "permission"),
        ("question", "question"),
        ("asked", "question"),
        ("worker", "worker"),
    ] {
        assert_eq!(kind(chat), expected, "the kind of the {chat} chat's notification");
    }
    let pushed = worth_pushing(&board.chats, &board.projects, "question", "waiting_permission").await.unwrap().unwrap();
    assert_eq!(serde_json::to_value(&pushed).unwrap()["kind"], "question", "the push names another kind than the tray");
}

#[tokio::test]
async fn each_task_notification_names_its_kind() {
    let board = Board::new();
    for chat in ["reviewed", "amended", "merging", "proposing"] {
        board.chat(chat, "thinking", json!({})).await;
    }
    let project = board.project.clone();
    board
        .chats
        .write_tasks(move |store| {
            store.connection().execute_batch(&format!(
                "INSERT INTO task (project_id, number, type, title, why, status, session_id, plan, pending_amend, merge_permission, created_at, updated_at)
                   VALUES ('{project}', 1, 'chore', 'Tidy', 'w', 'review', 'reviewed', '{{}}', NULL, NULL, 1, 1000),
                          ('{project}', 2, 'chore', 'Refresh', 'w', 'in_progress', 'amended', '{{}}', '{{}}', NULL, 1, 2000),
                          ('{project}', 3, 'chore', 'Merge', 'w', 'in_progress', 'merging', '{{}}', NULL, '{{\"id\":\"r1\",\"granted\":false}}', 1, 3000);
                 INSERT INTO task_proposal (project_id, id, session_id, type, title, why, plan, status, created_at)
                   VALUES ('{project}', 1, 'proposing', 'chore', 'Search filters', 'w', '{{}}', 'pending', 4000);"
            ))
        })
        .await
        .unwrap()
        .unwrap();
    let kinds: Vec<Value> = board.tray().await.iter().map(|row| row["kind"].clone()).collect();
    // The newest first. A plan change is a proposal too.
    assert_eq!(kinds, ["proposal", "merge", "proposal", "review"], "the kinds of the task notifications");
}

/// Everything that can need the user has a kind that can be turned off.
#[test]
fn everything_that_needs_the_user_has_a_kind() {
    let kinds: Value = serde_json::from_str(include_str!("../../tests/fixtures/notification-kinds.json")).unwrap();
    let pins: Value = serde_json::from_str(include_str!("../../tests/fixtures/pins.json")).unwrap();
    let known: Vec<&str> = kinds["needsAction"].as_array().unwrap().iter().filter_map(|kind| kind["kind"].as_str()).collect();
    for item in pins["items"].as_array().unwrap() {
        let kind = item["kind"].as_str().unwrap();
        assert!(known.contains(&kind), "a {kind} has no notification kind");
    }
}

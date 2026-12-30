//! The change log: every write to what a window keeps a copy of (tasks,
//! proposals, grids, workflow runs) names what changed, in the same
//! transaction as the write, whichever code made it.

use super::*;
use crate::workbench::store::{Session, Store};
use rusqlite::Connection;

fn a_store() -> (tempfile::TempDir, Store) {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(&directory.path().join("workbench.db")).unwrap();
    (directory, store)
}

fn a_task(connection: &Connection, project: &str, number: i64, session: Option<&str>) {
    connection
        .execute(
            "INSERT INTO task (project_id, number, type, title, why, status, session_id, plan, created_at, updated_at)
             VALUES (?1, ?2, 'bug', 'A task', 'Because', 'in_progress', ?3, '{}', 1, 1)",
            rusqlite::params![project, number, session],
        )
        .unwrap();
}

fn named(changes: &[Change], kind: &str, key: &str, detail: Option<&str>) -> bool {
    changes
        .iter()
        .any(|change| change.kind == kind && change.key == key && change.detail.as_deref() == detail)
}

fn a_chat(id: &str) -> Session {
    Session {
        id: id.into(),
        provider: "codex".into(),
        external_id: None,
        project_id: "p1".into(),
        project_path: "/work/p1".into(),
        cwd: "/work/p1".into(),
        model: None,
        permission_mode: "default".into(),
        effort: None,
        collaboration_mode: None,
        profile: None,
        title: None,
        state: "dormant".into(),
        origin: "app".into(),
        created_at: "2026-12-20T00:00:00.000Z".into(),
        last_active_at: "2026-12-20T00:00:00.000Z".into(),
        last_spoke_at: None,
        begun_by: None,
        named_by_owner: false,
        auto_approve: false,
        parent_session_id: None,
        workers: None,
    }
}

/// Plain SQL, as any code in the server (or a person with sqlite3) might
/// write it: no route, no announcement. The log still names each thing.
#[test]
fn every_write_to_tasks_grids_and_runs_names_what_changed() {
    let (_directory, store) = a_store();
    let connection = store.connection();
    let before = latest(connection).unwrap();

    a_task(connection, "p1", 1, None);
    connection
        .execute(
            "INSERT INTO task_proposal (project_id, id, session_id, type, title, why, plan, status, created_at)
             VALUES ('p2', 1, 's1', 'bug', 'A proposal', 'Because', '{}', 'pending', 1)",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO grid (project_id, slug, title, area, status, row_search, created_at, updated_at)
             VALUES ('p3', 'auth', 'Auth', 'Auth', 'draft', '', 1, 1)",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO workflow_run (id, project_id, project_path, workflow_id, item, item_key, stage, status, created_at, updated_at)
             VALUES ('run-1', 'p4', '/work/p4', 'wf', '{}', 'k', 'build', 'running', 1, 1)",
            [],
        )
        .unwrap();

    let changed = since(connection, before).unwrap();
    assert!(latest(connection).unwrap() > before, "the revision did not move: {changed:?}");
    assert!(named(&changed, "tasks", "p1", None), "a task write was not named: {changed:?}");
    assert!(named(&changed, "tasks", "p2", None), "a proposal write was not named: {changed:?}");
    assert!(named(&changed, "grids", "p3", Some("auth")), "a grid write was not named: {changed:?}");
    assert!(named(&changed, "runs", "/work/p4", None), "a workflow run write was not named: {changed:?}");

    // An update and a delete are changes too.
    let after_inserts = latest(connection).unwrap();
    connection.execute("UPDATE task SET status = 'done' WHERE project_id = 'p1'", []).unwrap();
    connection.execute("DELETE FROM grid WHERE project_id = 'p3'", []).unwrap();
    let changed = since(connection, after_inserts).unwrap();
    assert!(named(&changed, "tasks", "p1", None), "a task update was not named: {changed:?}");
    assert!(named(&changed, "grids", "p3", Some("auth")), "a grid delete was not named: {changed:?}");
}

/// Deleting a chat hands its tasks back inside the store, far from any task
/// route. That change is named like any other.
#[test]
fn deleting_a_chat_that_held_a_task_names_its_project() {
    let (_directory, mut store) = a_store();
    store.create_session(&a_chat("chat-1")).unwrap();
    a_task(store.connection(), "p1", 7, Some("chat-1"));
    let before = latest(store.connection()).unwrap();

    store.delete_session("chat-1").unwrap();

    let changed = since(store.connection(), before).unwrap();
    assert!(named(&changed, "tasks", "p1", None), "releasing a deleted chat's task was not named: {changed:?}");
}

/// A question can be answered after its chat stopped, so it is on the waiting
/// list of a chat in any state: asking, settling and removing one are named. A
/// permission is named as well: whether its chat still waits for the answer is
/// not in the database.
#[test]
fn a_stopped_chats_question_names_its_project_whenever_it_changes() {
    let (_directory, mut store) = a_store();
    store.create_session(&a_chat("chat-1")).unwrap();
    let write = |store: &Store, sql: &str| {
        let before = latest(store.connection()).unwrap();
        store.connection().execute(sql, []).unwrap();
        named(&since(store.connection(), before).unwrap(), "asks", "p1", None)
    };
    let insert = |key: &str| {
        format!("INSERT INTO transcript_item (session_id, item_key, position, updated_seq, visible, json) VALUES ('chat-1', '{key}', 1 + (SELECT count(*) FROM transcript_item), 1, 1, '{{}}')")
    };

    assert!(write(&store, &insert("question:q1")), "asking was not named");
    assert!(write(&store, "UPDATE transcript_item SET json = '{\"answers\":[]}' WHERE item_key = 'question:q1'"), "answering was not named");
    assert!(write(&store, "DELETE FROM transcript_item WHERE item_key = 'question:q1'"), "removing was not named");
    assert!(write(&store, &insert("ask:a1")), "asking a permission was not named");

    store.connection().execute(&insert("question:q2"), []).unwrap();
    let before = latest(store.connection()).unwrap();
    store.delete_session("chat-1").unwrap();
    let changed = since(store.connection(), before).unwrap();
    assert!(named(&changed, "asks", "p1", None), "deleting a chat with an open question was not named: {changed:?}");
}

/// Task types and the tasks switch are kept in files, where no trigger sees
/// them. Recording their change puts them in the same log.
#[test]
fn a_change_kept_in_a_file_is_named_like_one_in_the_database() {
    let (_directory, store) = a_store();
    let before = latest(store.connection()).unwrap();

    record(store.connection(), "taskTypes", "p1", None).unwrap();

    let changed = since(store.connection(), before).unwrap();
    assert!(named(&changed, "taskTypes", "p1", None), "a recorded change was not named: {changed:?}");
}

/// A window that asks what changed is told each thing once, at its last
/// change, however many writes it took.
#[test]
fn what_changed_since_a_revision_names_each_thing_once_at_its_last_change() {
    let (_directory, store) = a_store();
    let connection = store.connection();
    a_task(connection, "p1", 1, None);
    let before = latest(connection).unwrap();
    for status in ["blocked", "in_progress", "review"] {
        connection.execute("UPDATE task SET status = ?1 WHERE project_id = 'p1'", [status]).unwrap();
    }

    let changed = since(connection, before).unwrap();
    let tasks: Vec<_> = changed.iter().filter(|change| change.kind == "tasks" && change.key == "p1").collect();
    assert_eq!(tasks.len(), 1, "one thing changed three times is named once: {changed:?}");
    assert_eq!(tasks[0].rev, latest(connection).unwrap(), "it is named at its last change");
}

/// A menu is announced again and again. Only a list that differs, or that
/// another CLI build told, makes the windows read theirs again.
#[test]
fn a_kept_model_list_names_its_provider_when_it_changes() {
    let (_directory, store) = a_store();
    store.create_session(&a_chat("chat")).unwrap();
    let mut from = latest(store.connection()).unwrap();
    let mut told = |models: &[&str], build: &str| {
        let models: Vec<_> = models.iter().map(|value| serde_json::json!({ "value": value })).collect();
        let menu = serde_json::json!({"at": "2026-12-20T00:00:00Z", "models": models});
        store.remember_catalogue_from(&a_chat("chat"), &menu, Some(build)).unwrap();
        let changes = since(store.connection(), std::mem::replace(&mut from, latest(store.connection()).unwrap())).unwrap();
        named(&changes, "models", "codex", None)
    };
    assert!(told(&["one"], "a"), "the first list");
    assert!(!told(&["one"], "a"), "the same list again");
    assert!(told(&["one", "two"], "a"), "another list");
    assert!(told(&["one", "two"], "b"), "the same list from another build");
}

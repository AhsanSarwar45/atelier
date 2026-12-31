//! Tasks: work the app owns, tied to the chat session that holds it
//! (docs/tasks.md).
//!
//! Task changes run on the database writer, inside one transaction, and
//! append one `task_event` row. The route and CLI gather external facts first — which
//! commits exist in the session's repository, which evidence files were
//! uploaded — and hand it in.

pub mod catalog;
pub mod checks;
pub mod cli;
pub mod check_state;
pub mod errors;
pub mod switch;
pub mod git;
pub mod types;
pub mod visual;
#[cfg(test)]
mod lock_scope_tests;
#[cfg(test)]
mod unlocked_tests;

use super::store::{legacy_names, Store};
use errors::Errors;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS task (
  project_id TEXT NOT NULL,
  number INTEGER NOT NULL,
  type TEXT NOT NULL,
  title TEXT NOT NULL,
  why TEXT NOT NULL,
  status TEXT NOT NULL,
  session_id TEXT,
  created_by TEXT,
  plan TEXT NOT NULL,
  result TEXT,
  unmet_criteria INTEGER NOT NULL DEFAULT 0,
  blocked TEXT,
  cancel_reason TEXT,
  pending_amend TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  started_at INTEGER,
  finished_at INTEGER,
  PRIMARY KEY (project_id, number)
);
CREATE INDEX IF NOT EXISTS task_by_session ON task(session_id) WHERE session_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS task_one_in_progress ON task(session_id)
  WHERE status = 'in_progress' AND session_id IS NOT NULL;
CREATE TABLE IF NOT EXISTS task_event (
  project_id TEXT NOT NULL,
  number INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  at INTEGER NOT NULL,
  kind TEXT NOT NULL,
  session_id TEXT,
  actor TEXT NOT NULL,
  payload TEXT,
  PRIMARY KEY (project_id, number, seq)
);
CREATE TABLE IF NOT EXISTS task_proposal (
  project_id TEXT NOT NULL,
  id INTEGER NOT NULL,
  session_id TEXT NOT NULL,
  type TEXT NOT NULL,
  title TEXT NOT NULL,
  why TEXT NOT NULL,
  plan TEXT NOT NULL,
  status TEXT NOT NULL,
  task_number INTEGER,
  created_at INTEGER NOT NULL,
  decided_at INTEGER,
  PRIMARY KEY (project_id, id)
);
CREATE INDEX IF NOT EXISTS task_proposal_by_session ON task_proposal(session_id, status);
"#;

pub const AGENT_ACTIONS: &[&str] = &["create", "propose", "start", "check", "block", "unblock", "amend", "done", "cancel", "take", "note", "release"];
pub const OWNER_ACTIONS: &[&str] = &["approve", "approve_merge", "reopen", "undo_amend", "cancel", "release", "answer_proposal", "create", "note"];
/// The user's answers to a proposal (`propose`); `changes` (Request
/// changes, with a note) is answered by `request_changes`.
pub const PROPOSAL_CHOICES: &[&str] = &["create", "just_do_it", "cancel"];
pub const STATUSES: &[&str] = &["todo", "in_progress", "blocked", "review", "done", "cancelled"];

/// Create the task tables, and the column a task keeps its checked plan items
/// in (`atelier task check`), added to a database made before it.
pub fn ensure_schema(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(SCHEMA)?;
    let has_checks = connection
        .prepare("SELECT 1 FROM pragma_table_info('task') WHERE name = 'checks'")?
        .exists([])?;
    if !has_checks {
        connection.execute_batch("ALTER TABLE task ADD COLUMN checks TEXT;")?;
    }
    // Test-first checks (checks.rs): the task's check state (what approval
    // locked, the runs, the flags) and the proposal's flags. Editable types
    // (catalog.rs): the reason given for each type, and a custom type's
    // {description, code, review} as it was at create.
    legacy_names::rename_check_state_column(connection)?;
    for (table, column) in [
        ("task", "check_state"), ("task_proposal", "flags"),
        ("task", "decisions"), ("task", "type_def"), ("task_proposal", "decisions"), ("task_proposal", "type_def"),
        // The user's note when they ask for changes to a proposal.
        ("task_proposal", "note"),
        // The check state's file hashes, kept apart (see `CHECK_HASHES`).
        ("task", "check_hashes"),
        ("task", "merge_permission"),
    ] {
        let has = connection
            .prepare(&format!("SELECT 1 FROM pragma_table_info('{table}') WHERE name = '{column}'"))?
            .exists([])?;
        if !has {
            connection.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} TEXT;"))?;
        }
    }
    // Hashes stored inside the check state before they had a column of their own.
    connection.execute_batch(
        "UPDATE task SET check_hashes = json_extract(check_state, '$.hashes'),
                         check_state = json_remove(check_state, '$.hashes')
          WHERE check_hashes IS NULL AND json_type(check_state, '$.hashes') IS NOT NULL;",
    )?;
    // visual_bug was split into ui_bug and render_bug; every task made as a
    // visual_bug was a bug on a screen, the shape ui_bug keeps.
    connection.execute_batch(
        "UPDATE task SET type = 'ui_bug' WHERE type = 'visual_bug';
         UPDATE task_proposal SET type = 'ui_bug' WHERE type = 'visual_bug';",
    )?;
    Ok(())
}

/// When a session is deleted its open tasks become unassigned, each with a
/// `released` event. Runs inside the session delete's own transaction.
pub fn release_session(connection: &Connection, session_id: &str, now: i64) -> rusqlite::Result<Vec<(String, i64)>> {
    let mut statement = connection.prepare(
        "SELECT project_id, number FROM task
          WHERE session_id = ?1 AND status NOT IN ('done', 'cancelled')",
    )?;
    let open: Vec<(String, i64)> = statement
        .query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);
    for (project, number) in &open {
        connection.execute(
            "UPDATE task SET session_id = NULL, merge_permission = NULL, updated_at = ?3 WHERE project_id = ?1 AND number = ?2",
            params![project, number, now],
        )?;
        append_event(connection, project, *number, now, "released", Some(session_id), "owner",
            &json!({"from": session_id, "reason": "session deleted"}))?;
    }
    // A proposal waits on the chat that made it; with the chat gone nobody
    // would hear the user's answer.
    connection.execute(
        "UPDATE task_proposal SET status = 'cancelled', decided_at = ?2 WHERE session_id = ?1 AND status = 'pending'",
        params![session_id, now],
    )?;
    Ok(open)
}

#[derive(Debug)]
pub enum TaskError {
    /// The caller asked for something the rules refuse (HTTP 400).
    Refused(String),
    /// The database failed.
    Failed(String),
}

impl From<rusqlite::Error> for TaskError {
    fn from(error: rusqlite::Error) -> Self {
        TaskError::Failed(error.to_string())
    }
}

impl From<String> for TaskError {
    fn from(message: String) -> Self {
        TaskError::Refused(message)
    }
}

impl TaskError {
    pub fn message(&self) -> &str {
        match self {
            TaskError::Refused(message) | TaskError::Failed(message) => message,
        }
    }
}

/// A task's type's `code` or `review`: the built-in table's, or a custom
/// type's as it was when the task was made.
fn type_flag(task: &TaskRow, flag: &str) -> Result<bool, TaskError> {
    if let Some(kind) = types::find(&task.kind) {
        return Ok(if flag == "code" { kind.code } else { kind.review });
    }
    task.type_def
        .as_ref()
        .and_then(|def| def[flag].as_bool())
        .ok_or_else(|| TaskError::Refused(format!("unknown type {}", task.kind)))
}

fn refuse<T>(message: impl Into<String>) -> Result<T, TaskError> {
    Err(TaskError::Refused(message.into()))
}

/// One stored task, as read.
#[derive(Clone, Debug)]
pub struct TaskRow {
    pub project_id: String,
    pub number: i64,
    pub kind: String,
    pub title: String,
    pub why: String,
    pub status: String,
    pub session_id: Option<String>,
    pub created_by: Option<String>,
    pub plan: Value,
    pub result: Option<Value>,
    pub unmet_criteria: bool,
    pub blocked: Option<Value>,
    pub cancel_reason: Option<String>,
    pub pending_amend: Option<Value>,
    pub created_at: i64,
    pub updated_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    /// Plan items checked while the work goes on (`atelier task check`), as a
    /// partial result: `{<result list key>: [entry, …]}` in plan order. `done`
    /// merges them into its result and clears them.
    pub checks: Option<Value>,
    /// A task under the check rules (checks.rs): `{hashes: {files, harness},
    /// runs: {ITEM: {CHECK: run}}, flags: [flag], startCommit, baseline:
    /// {ITEM: {CHECK: {p50, samples}}}}`. None for a task made before checks.
    pub check_state: Option<Value>,
    /// `{TYPE: reason}`: why the agent chose the task's type and declined
    /// each other one (Null for a task made before, or by the user).
    pub decisions: Value,
    /// A custom type's `{name, description, code, review}` as it was when
    /// the task was made; None for a built-in type.
    pub type_def: Option<Value>,
    pub(crate) merge_permission: Option<MergePermission>,
}

const COLUMNS: &str = "project_id, number, type, title, why, status, session_id, created_by, plan, result,
    unmet_criteria, blocked, cancel_reason, pending_amend, created_at, updated_at, started_at, finished_at, checks, check_state,
    decisions, type_def, merge_permission";

/// The check state's `hashes`, a digest of every file a task's checks rely
/// on, are kept in a column of their own. They are most of a task's stored
/// size — megabytes over a project's tasks — and only running a check reads
/// them, so the task list, which every open project asks for, leaves them
/// out. One task read whole (`get`) has them back inside its check state.
const CHECK_HASHES: &str = "check_hashes";

fn json_column(row: &Row, index: usize) -> rusqlite::Result<Option<Value>> {
    Ok(row
        .get::<_, Option<String>>(index)?
        .and_then(|text| serde_json::from_str(&text).ok()))
}

fn task_row(row: &Row) -> rusqlite::Result<TaskRow> {
    Ok(TaskRow {
        project_id: row.get(0)?,
        number: row.get(1)?,
        kind: row.get(2)?,
        title: row.get(3)?,
        why: row.get(4)?,
        status: row.get(5)?,
        session_id: row.get(6)?,
        created_by: row.get(7)?,
        plan: json_column(row, 8)?.unwrap_or(Value::Null),
        result: json_column(row, 9)?,
        unmet_criteria: row.get::<_, i64>(10)? != 0,
        blocked: json_column(row, 11)?,
        cancel_reason: row.get(12)?,
        pending_amend: json_column(row, 13)?,
        created_at: row.get(14)?,
        updated_at: row.get(15)?,
        started_at: row.get(16)?,
        finished_at: row.get(17)?,
        checks: json_column(row, 18)?,
        check_state: json_column(row, 19)?,
        decisions: json_column(row, 20)?.unwrap_or(Value::Null),
        type_def: json_column(row, 21)?,
        merge_permission: row.get::<_, Option<String>>(22)?.and_then(|text| serde_json::from_str(&text).ok()),
    })
}

pub fn get(connection: &Connection, project: &str, number: i64) -> rusqlite::Result<Option<TaskRow>> {
    connection
        .query_row(
            &format!("SELECT {COLUMNS}, {CHECK_HASHES} FROM task WHERE project_id = ?1 AND number = ?2"),
            params![project, number],
            |row| {
                let mut task = task_row(row)?;
                if let (Some(state), Some(hashes)) = (task.check_state.as_mut(), json_column(row, 23)?) {
                    state["hashes"] = hashes;
                }
                Ok(task)
            },
        )
        .optional()
}

/// A project's tasks, or one session's, newest first; their check states
/// without the file hashes (`CHECK_HASHES`).
pub fn list(connection: &Connection, project: Option<&str>, session: Option<&str>) -> rusqlite::Result<Vec<TaskRow>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {COLUMNS} FROM task
          WHERE (?1 IS NULL OR project_id = ?1) AND (?2 IS NULL OR session_id = ?2)
          ORDER BY project_id, number DESC"
    ))?;
    let rows = statement
        .query_map(params![project, session], task_row)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

pub fn events(connection: &Connection, project: &str, number: i64) -> rusqlite::Result<Vec<Value>> {
    let mut statement = connection.prepare(
        "SELECT seq, at, kind, session_id, actor, payload FROM task_event
          WHERE project_id = ?1 AND number = ?2 ORDER BY seq",
    )?;
    let rows = statement
        .query_map(params![project, number], |row| {
            Ok(json!({
                "seq": row.get::<_, i64>(0)?,
                "at": row.get::<_, i64>(1)?,
                "kind": row.get::<_, String>(2)?,
                "sessionId": row.get::<_, Option<String>>(3)?,
                "actor": row.get::<_, String>(4)?,
                "payload": json_column(row, 5)?.unwrap_or(Value::Null),
            }))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

fn append_event(
    connection: &Connection,
    project: &str,
    number: i64,
    at: i64,
    kind: &str,
    session: Option<&str>,
    actor: &str,
    payload: &Value,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO task_event (project_id, number, seq, at, kind, session_id, actor, payload)
         VALUES (?1, ?2, (SELECT COALESCE(MAX(seq), 0) + 1 FROM task_event WHERE project_id = ?1 AND number = ?2),
                 ?3, ?4, ?5, ?6, ?7)",
        params![project, number, at, kind, session, actor, payload.to_string()],
    )?;
    Ok(())
}

fn save(connection: &Connection, task: &TaskRow) -> rusqlite::Result<()> {
    let text = |value: &Option<Value>| value.as_ref().map(Value::to_string);
    // The hashes go in their own column; a state that has none (a row read by
    // `list`) leaves the stored ones as they were.
    let mut state = task.check_state.clone();
    let hashes = state.as_mut().and_then(Value::as_object_mut).and_then(|state| state.remove("hashes"));
    connection.execute(
        &format!(
            "INSERT OR REPLACE INTO task ({COLUMNS}, {CHECK_HASHES})
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,
                     COALESCE(?24, (SELECT {CHECK_HASHES} FROM task WHERE project_id = ?1 AND number = ?2)))"
        ),
        params![
            task.project_id, task.number, task.kind, task.title, task.why, task.status,
            task.session_id, task.created_by, task.plan.to_string(), text(&task.result),
            task.unmet_criteria as i64, text(&task.blocked), task.cancel_reason, text(&task.pending_amend),
            task.created_at, task.updated_at, task.started_at, task.finished_at, text(&task.checks),
            text(&state), (!task.decisions.is_null()).then(|| task.decisions.to_string()), text(&task.type_def),
            task.merge_permission.as_ref().map(|permission| json!(permission).to_string()),
            hashes.map(|hashes| hashes.to_string()),
        ],
    )?;
    Ok(())
}

pub const NOTE_MAX: usize = 4000;

/// A task's notes, oldest first: `{actor, sessionId, at, text}`.
pub fn notes(connection: &Connection, project: &str, number: i64) -> rusqlite::Result<Vec<Value>> {
    let mut statement = connection.prepare(
        "SELECT at, session_id, actor, payload FROM task_event
          WHERE project_id = ?1 AND number = ?2 AND kind = 'note' ORDER BY seq",
    )?;
    let rows = statement
        .query_map(params![project, number], |row| {
            let payload = json_column(row, 3)?.unwrap_or(Value::Null);
            Ok(json!({
                "at": row.get::<_, i64>(0)?,
                "sessionId": row.get::<_, Option<String>>(1)?,
                "actor": row.get::<_, String>(2)?,
                "text": payload["text"],
            }))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// The HTTP shape of a task (camelCase), with the name of the session it is assigned to.
pub fn to_json(store: &Store, task: &TaskRow) -> Value {
    let review = if task.result.is_some() && type_flag(task, "review").unwrap_or(false) {
        latest_review(store.connection(), task).unwrap_or_default()
    } else {
        None
    };
    let session_title = task.session_id.as_ref().and_then(|id| {
        store
            .get_session(id)
            .ok()
            .flatten()
            .map(|session| crate::workbench::chat_name::name_session(&session))
    });
    json!({
        "projectId": task.project_id, "number": task.number, "type": task.kind,
        "title": task.title, "why": task.why, "status": task.status,
        "sessionId": task.session_id, "sessionTitle": session_title, "createdBy": task.created_by,
        "plan": task.plan, "result": task.result, "unmetCriteria": task.unmet_criteria,
        "decisions": task.decisions, "typeDef": task.type_def, "shape": types::shape(&task.kind),
        "blocked": task.blocked, "cancelReason": task.cancel_reason, "pendingAmend": task.pending_amend,
        "mergePermission": task.merge_permission.as_ref().filter(|permission| !permission.granted).map(MergePermission::public),
        "review": review,
        "createdAt": task.created_at, "updatedAt": task.updated_at,
        "startedAt": task.started_at, "finishedAt": task.finished_at,
        "checks": task.checks,
        "checked": task.check_state.is_some() || checks::is_checked(&task.plan),
        "checkRuns": task.check_state.as_ref().map(|state| state["runs"].clone()).filter(|runs| !runs.is_null()).unwrap_or_else(|| json!({})),
        "checkFlags": task.check_state.as_ref().map(|state| state["flags"].clone()).filter(|flags| !flags.is_null()).unwrap_or_else(|| json!([])),
        "checkMet": task.check_state.as_ref().map(|state| state["met"].clone()).filter(|met| !met.is_null()).unwrap_or_else(|| json!({})),
        "checkBaseline": task.check_state.as_ref().map(|state| state["baseline"].clone()).unwrap_or(Value::Null),
        "startCommit": task.check_state.as_ref().map(|state| state["startCommit"].clone()).unwrap_or(Value::Null),
        "testCommandRun": task.check_state.as_ref().map(|state| state["testCommand"].clone()).unwrap_or(Value::Null),
        "cells": super::grids::task_cells(store.connection(), &task.project_id, task.number).unwrap_or_default(),
        "claimShape": super::grids::cell_shape(store.connection(), &task.project_id, task.number).unwrap_or(Value::Null),
        "notes": notes(store.connection(), &task.project_id, task.number).unwrap_or_default(),
    })
}

/// Who is asking, already resolved by the route.
#[derive(Default)]
pub struct Request {
    pub action: String,
    /// `agent` or `owner`.
    pub actor: String,
    /// The calling session (agents), with the folder its commits are checked in.
    pub session: Option<String>,
    pub project: String,
    pub number: Option<i64>,
    pub payload: Value,
    /// Commits named in the payload that the session's repository does not
    /// have (worked out before the write, with git).
    pub missing_commits: HashSet<String>,
    /// The session's folder, for messages about missing commits.
    pub cwd: Option<String>,
    /// The files the payload's commits change that show on screen
    /// (`visual::visual_files`), worked out before the write with git: a
    /// `feature` or `bug` that changes any must carry screenshots.
    pub visual_files: Vec<String>,
    /// For a task under the check rules: what the route ran and hashed
    /// before the write (checks.rs, `CheckResults`).
    pub check_results: Option<checks::CheckResults>,
    /// The types the project offers (catalog.rs), read by the route.
    pub types: catalog::Catalog,
    /// The user turned Require approval off (`switch::approval`): an
    /// agent's create needs no `@task`.
    pub approval_off: bool,
    /// Require merge is on (`switch::merge_rule`) and the action is a done
    /// or an approval of a task with commits: where the commits stand
    /// against the target branch, worked out before the write with git.
    pub merge: Option<MergeState>,
    pub now: i64,
}

/// Permission covers one task's commits and its source and target checkouts.
/// The task row supplies the project and number. Reassignment clears it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct MergeScope {
    branch: String,
    checkout: String,
    source: String,
    folder: String,
    commits: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct MergePermission {
    id: String,
    scope: MergeScope,
    granted: bool,
}

impl MergePermission {
    fn request(scope: MergeScope) -> Self {
        Self { id: uuid::Uuid::new_v4().to_string(), scope, granted: false }
    }

    fn public(&self) -> Value {
        json!({"id": self.id, "branch": self.scope.branch})
    }

    pub(crate) fn commits(&self) -> &[String] {
        &self.scope.commits
    }
}

/// Where a task's commits stand against Require merge's target branch.
#[derive(Clone, Debug, Default)]
pub struct MergeState {
    pub branch: String,
    /// The commits not in `branch` yet.
    pub unmerged: Vec<String>,
    /// Why git could not tell (no such branch, no repository); the task then
    /// waits as if unmerged.
    pub error: Option<String>,
    pub commits: Vec<String>,
    pub head: String,
    pub facts: Option<git::MergeFacts>,
}

impl MergeState {
    /// Whether the task must still wait on the merge.
    pub fn waits(&self) -> bool {
        self.error.is_some() || !self.unmerged.is_empty()
    }

    /// Only a known dirty checkout on another branch can be authorized.
    fn scope(&self) -> Option<MergeScope> {
        let facts = self.facts.as_ref()?;
        let source = facts.branch.as_ref()?;
        if !facts.worktrees_known || facts.base_clean != Some(false) || facts.base.as_ref() != Some(&self.branch) || source == &self.branch {
            return None;
        }
        Some(MergeScope {
            branch: self.branch.clone(),
            checkout: facts.base_checkout.clone()?,
            source: source.clone(),
            folder: facts.cwd.clone(),
            commits: self.commits.clone(),
        })
    }

    pub(crate) fn steps(&self, granted: bool) -> String {
        self.facts.as_ref().map(|facts| git::merge_steps(&self.head, facts, granted)).unwrap_or_default()
    }

    /// The refusal of a done that cannot finish yet, if it cannot.
    fn refusal(&self, task: &TaskRow) -> Option<String> {
        let number = task.number;
        if let Some(error) = &self.error {
            return Some(format!("Require merge is on: #{number} is done only once its commits are in {}, but {error}. Tell the user.", self.branch));
        }
        let granted = task.merge_permission.as_ref().is_some_and(|permission| {
            permission.granted && self.scope().as_ref() == Some(&permission.scope)
        });
        (!self.unmerged.is_empty()).then(|| format!("{}\n\nWhen the merge is done, run `atelier task done {number}` again.", self.steps(granted)))
    }
}

/// The submission event identifies the review even if the agent edits the
/// summary after merging. Reopening a result requires a new submission.
#[derive(Serialize)]
struct Review {
    submission: i64,
    approved: bool,
}

fn latest_review(connection: &Connection, task: &TaskRow) -> rusqlite::Result<Option<Review>> {
    connection.query_row(
        "SELECT s.seq, EXISTS(
            SELECT 1 FROM task_event WHERE project_id = ?1 AND number = ?2
            AND seq > s.seq AND kind = 'approved'
         ) FROM task_event s
         WHERE s.project_id = ?1 AND s.number = ?2 AND s.kind = 'submitted'
         ORDER BY s.seq DESC LIMIT 1",
        params![task.project_id, task.number],
        |row| Ok(Review { submission: row.get(0)?, approved: row.get(1)? }),
    ).optional()
}

/// Review precedes any request for permission to merge.
fn done_goes_to_review(connection: &Connection, task: &TaskRow) -> Result<bool, TaskError> {
    Ok(type_flag(task, "review")? && !latest_review(connection, task)?.is_some_and(|review| review.approved))
}

pub struct Outcome {
    pub task: TaskRow,
    pub summary: String,
    /// The grids whose cells the change references.
    pub grids: Vec<String>,
    /// What the change's event recorded, for the card's one-line summary.
    pub detail: Value,
}

/// The sentence telling the agent which skills the task's type names, read
/// before the work; empty when it names none.
fn skills_to_read(types: &catalog::Catalog, kind: &str) -> String {
    let skills = types.find(kind).map(|entry| entry.skills.clone()).unwrap_or_default();
    if skills.is_empty() {
        return String::new();
    }
    let names = skills.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", ");
    format!(" Before the work, read the skill{} {kind} tasks use: {names} (use your skill tool, or `atelier tool skills read` as your instructions say).",
        if skills.len() == 1 { "" } else { "s" })
}

fn payload_text<'a>(payload: &'a Value, key: &str, what: &str) -> Result<&'a str, String> {
    match payload.get(key) {
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(text),
        Some(Value::String(_)) => Err(format!("{key} is blank: {what}")),
        Some(Value::Null) | None => Err(format!("{key} is required: {what}")),
        Some(_) => Err(format!("{key} must be text: {what}")),
    }
}

/// An error for each field of a payload that `action` does not take.
/// `ignored` fields are accepted and have no effect.
fn unknown_payload_fields(payload: &serde_json::Map<String, Value>, action: &str, allowed: &[&str], ignored: &[&str], errors: &mut Errors) {
    for unknown in payload.keys().filter(|key| !allowed.contains(&key.as_str()) && !ignored.contains(&key.as_str())) {
        errors.add(format!("{unknown} is not a {action} field (allowed: {})", allowed.join(", ")));
    }
}

/// A refusal, added to `errors`; a database failure is returned at once.
fn collect_refusal(result: Result<(), TaskError>, errors: &mut Errors) -> Result<(), TaskError> {
    match result {
        Err(TaskError::Refused(message)) => {
            errors.add(message);
            Ok(())
        }
        other => other,
    }
}

fn assigned_to(task: &TaskRow, session: &str) -> Result<(), TaskError> {
    match task.session_id.as_deref() {
        Some(assignee) if assignee == session => Ok(()),
        Some(assignee) => refuse(format!(
            "#{} is assigned to session {assignee}, not this one; run `atelier task take {}` to move it here",
            task.number, task.number
        )),
        None => refuse(format!(
            "#{} is unassigned; run `atelier task take {}` to move it to this session",
            task.number, task.number
        )),
    }
}

fn status_is(task: &TaskRow, allowed: &[&str], action: &str) -> Result<(), TaskError> {
    if allowed.contains(&task.status.as_str()) {
        return Ok(());
    }
    refuse(format!(
        "#{} is {}; {action} needs a task that is {}",
        task.number,
        task.status,
        allowed.join(" or ")
    ))
}

fn in_progress_elsewhere(connection: &Connection, session: &str, task: &TaskRow) -> rusqlite::Result<Option<i64>> {
    connection
        .query_row(
            "SELECT number FROM task WHERE session_id = ?1 AND status = 'in_progress'
               AND NOT (project_id = ?2 AND number = ?3)",
            params![session, task.project_id, task.number],
            |row| row.get(0),
        )
        .optional()
}

fn one_in_progress(connection: &Connection, session: &str, task: &TaskRow) -> Result<(), TaskError> {
    if let Some(other) = in_progress_elsewhere(connection, session, task)? {
        return refuse(format!(
            "this session already has #{other} in progress; a session holds one in-progress task at a time. Finish, block or cancel #{other} first"
        ));
    }
    Ok(())
}

/// The commit SHAs a done payload lists.
fn done_commits(task: &TaskRow, request: &Request, errors: &mut Errors) -> Result<Vec<String>, TaskError> {
    let given = match request.payload.get("commits") {
        None | Some(Value::Null) => &[],
        Some(Value::Array(items)) => items.as_slice(),
        Some(_) => {
            errors.add("commits must be a list of commit SHAs");
            return Ok(Vec::new());
        }
    };
    if type_flag(task, "code")? && given.is_empty() {
        errors.add(format!(
            "commits is required for a {} task: list the SHAs of the commits that make this change (git log --format=%H)",
            task.kind
        ));
    }
    let mut commits = Vec::new();
    for (index, item) in given.iter().enumerate() {
        let Some(sha) = item.as_str().map(|sha| sha.trim().to_ascii_lowercase()) else {
            errors.add(format!("commits[{index}] must be a commit SHA (text)"));
            continue;
        };
        if !(7..=40).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            errors.add(format!("commits[{index}] \"{sha}\" is not a commit SHA (7 to 40 hex characters)"));
        } else if request.missing_commits.contains(&sha) {
            errors.add(format!(
                "commits[{index}] \"{sha}\" is not a commit in the session's repository ({}); commit the work first",
                request.cwd.as_deref().unwrap_or("unknown folder")
            ));
        }
        commits.push(sha);
    }
    Ok(commits)
}

/// The done payload, checked: the shared fields plus the type's result, as
/// stored, and what was not met.
fn check_done(connection: &Connection, task: &TaskRow, request: &Request) -> Result<(Value, Vec<String>), TaskError> {
    let payload = request
        .payload
        .as_object()
        .ok_or_else(|| TaskError::Refused("the done payload must be an object: {summary, commits?, followups?, result}".into()))?;
    let mut errors = Errors::default();
    unknown_payload_fields(payload, "done", &["summary", "commits", "followups", "result", "cells"], &[], &mut errors);
    let summary = errors.check(payload_text(&request.payload, "summary", "say in a sentence or two what was done"));
    let commits = done_commits(task, request, &mut errors)?;
    let followups = match payload.get("followups") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items.clone(),
        Some(_) => {
            errors.add("followups must be a list of {type, title, why}");
            Vec::new()
        }
    };
    for (index, item) in followups.iter().enumerate() {
        types::check_suggestion(item, &format!("followups[{index}]"), &mut errors);
    }
    let given = payload.get("result").filter(|value| !value.is_null());
    let result = match (given, &task.checks) {
        // A task with checks: its items were ticked by their checks, not by entries.
        (given, Some(_)) if checks::is_checked(&task.plan) && !types::is_visual(&task.kind) => given.cloned(),
        (given, Some(checks)) => Some(merge_checks(&task.kind, &task.plan, given.cloned().unwrap_or_else(|| json!({})), checks)),
        (given, None) => given.cloned(),
    };
    let mut unmet = Vec::new();
    match &result {
        None => errors.add(format!(
            "result is required: the {} result is {} (see `atelier task types {}`)",
            task.kind, types::find(types::shape(&task.kind)).map_or("", |kind| kind.result), task.kind
        )),
        Some(result) => {
            let mut found = Errors::default();
            unmet = types::collect_result(&task.kind, &task.plan, result, &mut found);
            for error in found.into_list() {
                // Name the items still open the way the agent records them.
                errors.add(if error.contains("does not cover plan id") {
                    format!("{error}. Still open: {}", open_items(task, result).join(", "))
                } else {
                    error
                });
            }
        }
    }
    let screens = result.as_ref().and_then(|result| result.get("screens"));
    let without_screens = screens.is_none_or(|screens| screens.is_null() || screens.as_array().is_some_and(Vec::is_empty));
    if matches!(task.kind.as_str(), "feature" | "bug") && !request.visual_files.is_empty() && without_screens {
        errors.add(visual_refusal(&task.kind, &request.visual_files));
    }
    let cells = super::grids::collect_cells(payload.get("cells"), true, &mut errors);
    for cell in &cells {
        let referenced = super::grids::check_done_cells(connection, &request.project, task.number, std::slice::from_ref(cell));
        collect_refusal(referenced, &mut errors)?;
    }
    let mut stored = json!({"summary": summary, "commits": commits, "followups": followups});
    for (key, value) in result.iter().filter_map(Value::as_object).flatten() {
        stored[key] = value.clone();
    }
    if !cells.is_empty() {
        stored["cells"] = json!(cells.iter().map(super::grids::CellRef::to_json).collect::<Vec<_>>());
    }
    Ok(errors.finish(Some((stored, unmet)))?)
}

/// Why a `feature` or `bug` whose commits change what shows on screen is
/// refused without screenshots, and what to do instead.
fn visual_refusal(kind: &str, files: &[String]) -> String {
    const NAMED: usize = 5;
    let mut named = files.iter().take(NAMED).cloned().collect::<Vec<_>>().join(", ");
    if files.len() > NAMED {
        named.push_str(&format!(" and {} more", files.len() - NAMED));
    }
    format!(
        "the commits change visual files ({named}), so a {kind} result needs screenshots: add \"screens\": [{{\"name\", \"before\"?, \"after\"}}] to the result, with after a screenshot or render of what changed (and before where it existed; two different images). Work that shows on screen should use a visual type: {}",
        types::VISUAL_TYPES.join(", ")
    )
}

/// A done result with the entries `atelier task check` recorded added in: an
/// entry the result gives for an item wins over the recorded one. The list
/// is put in plan order. A result whose list is not a list is left for the
/// checks to refuse.
fn merge_checks(kind: &str, plan: &Value, mut result: Value, checks: &Value) -> Value {
    let Some((_, key)) = types::item_lists(kind) else { return result };
    let Some(row) = result.as_object_mut() else { return result };
    let recorded = checks[key].as_array().cloned().unwrap_or_default();
    let mut entries = match row.get(key) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items.clone(),
        Some(_) => return result,
    };
    let given: HashSet<String> = entries.iter().filter_map(|e| e["id"].as_str().map(str::to_string)).collect();
    entries.extend(recorded.into_iter().filter(|e| e["id"].as_str().is_some_and(|id| !given.contains(id))));
    let order = types::item_ids(kind, plan);
    entries.sort_by_key(|e| e["id"].as_str().and_then(|id| order.iter().position(|o| o == id)).unwrap_or(usize::MAX));
    row.insert(key.to_string(), Value::Array(entries));
    result
}

/// The plan ids a result (or the recorded checks) has no entry for yet.
fn open_items(task: &TaskRow, result: &Value) -> Vec<String> {
    let Some((_, key)) = types::item_lists(&task.kind) else { return Vec::new() };
    let have: HashSet<&str> = result[key].as_array().into_iter().flatten().filter_map(|e| e["id"].as_str()).collect();
    types::item_ids(&task.kind, &task.plan)
        .into_iter()
        .filter(|id| !have.contains(id.as_str()))
        .map(|id| format!("\"{id}\""))
        .collect()
}

/// Record one checked item in a task's checks, replacing an earlier entry
/// for it, in plan order. Returns how many items are recorded.
fn record_check(task: &mut TaskRow, entry: Value) -> usize {
    let Some((_, key)) = types::item_lists(&task.kind) else { return 0 };
    let id = entry["id"].as_str().unwrap_or_default().to_string();
    let mut entries: Vec<Value> = task
        .checks
        .as_ref()
        .and_then(|checks| checks[key].as_array().cloned())
        .unwrap_or_default();
    entries.retain(|e| e["id"].as_str() != Some(id.as_str()));
    entries.push(entry);
    let order = types::item_ids(&task.kind, &task.plan);
    entries.sort_by_key(|e| e["id"].as_str().and_then(|id| order.iter().position(|o| o == id)).unwrap_or(usize::MAX));
    let count = entries.len();
    task.checks = Some(json!({ key: entries }));
    count
}

/// Drop checked entries for items an approved plan no longer has.
fn prune_checks(task: &mut TaskRow) {
    let Some((_, key)) = types::item_lists(&task.kind) else {
        task.checks = None;
        return;
    };
    let ids = types::item_ids(&task.kind, &task.plan);
    let kept: Vec<Value> = task
        .checks
        .as_ref()
        .and_then(|checks| checks[key].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e["id"].as_str().is_some_and(|id| ids.iter().any(|i| i == id)))
        .collect();
    task.checks = (!kept.is_empty()).then(|| json!({ key: kept }));
}

/// A checked `{type, title, why, plan, cells?}`: what `create` and `propose` take.
pub struct Draft {
    pub kind: String,
    pub title: String,
    pub why: String,
    pub plan: Value,
    /// Grid cells the task works on; it references them, and they do not depend on it.
    pub cells: Vec<super::grids::CellRef>,
    /// `{TYPE: reason}`, from a proposal made while tasks explained the types
    /// they did not choose (Null otherwise).
    pub decisions: Value,
    /// A custom type's definition (Task.type_def).
    pub type_def: Option<Value>,
}

/// Who wrote a draft: an agent answers every default item of its type; the
/// server, building the user's task from grid cells, adds the default items
/// for the agent to answer at start.
#[derive(Clone, Copy, PartialEq)]
enum Author {
    Agent,
    Owner,
}

/// Validate what `create` and `propose` take. The refusal lists every error
/// in the payload, with the cells that do not exist and the check files that
/// are missing.
fn check_draft(
    connection: &Connection,
    project: &str,
    payload: &Value,
    action: &str,
    catalog: &catalog::Catalog,
    author: Author,
    check_results: Option<&checks::CheckResults>,
) -> Result<Draft, TaskError> {
    let object = payload.as_object().ok_or_else(|| {
        TaskError::Refused(format!("the {action} payload must be an object: {{type, title, why, plan}}"))
    })?;
    let mut errors = Errors::default();
    // A chat opened with earlier instructions still sends `decisions`.
    unknown_payload_fields(object, action, &["type", "title", "why", "plan", "cells"], &["decisions"], &mut errors);
    let names = catalog.names().join(", ");
    let entry = errors.check(payload_text(payload, "type", &format!("one of {names}")).and_then(|kind| {
        catalog.find(kind).ok_or_else(|| format!("type \"{kind}\" is not a task type here (types: {names})"))
    }));
    let title = errors.check(payload_text(payload, "title", "a short title, up to 120 characters"));
    if let Some(title) = title {
        types::check_title(title, "title", &mut errors);
    }
    let why = errors.check(payload_text(payload, "why", "one line, up to 300 characters"));
    if let Some(why) = why {
        types::check_why(why, "why", &mut errors);
    }
    let plan = object.get("plan").filter(|plan| !plan.is_null());
    match (plan, entry) {
        (Some(plan), Some(entry)) => collect_draft_plan(plan, entry, author, &mut errors),
        // Which fields a plan takes depends on the type.
        (Some(_), None) => {}
        (None, Some(entry)) => errors.add(format!(
            "plan is required: the {} plan is {} (see `atelier task types {}`)",
            entry.name, types::find(types::shape(&entry.name)).unwrap().plan, entry.name
        )),
        (None, None) => errors.add("plan is required: `atelier task types TYPE` shows its fields"),
    }
    let cells = super::grids::collect_cells(object.get("cells"), false, &mut errors);
    for cell in &cells {
        collect_refusal(super::grids::check_cells(connection, project, std::slice::from_ref(cell)), &mut errors)?;
    }
    if let (Some(plan), Some(check_results)) = (plan, check_results) {
        if checks::is_checked(plan) {
            collect_refusal(missing_check_files(check_results), &mut errors)?;
        }
    }
    let draft = match (entry, title, why, plan) {
        (Some(entry), Some(title), Some(why), Some(plan)) => Some(Draft {
            kind: entry.name.clone(),
            title: title.trim().to_string(),
            why: why.trim().to_string(),
            plan: plan.clone(),
            cells,
            decisions: Value::Null,
            type_def: entry
                .custom
                .then(|| json!({"name": entry.name, "description": entry.description, "code": entry.code, "review": entry.review})),
        }),
        _ => None,
    };
    Ok(errors.finish(draft)?)
}

/// A draft's plan: its fields, its type's default items, and a check on
/// every item.
fn collect_draft_plan(plan: &Value, entry: &catalog::Entry, author: Author, errors: &mut Errors) {
    types::collect_plan(types::shape(&entry.name), plan, errors);
    if plan.is_object() {
        answers_defaults(plan, entry, author, errors);
        checks::require_checks(&entry.name, plan, errors);
    }
}

/// Every default item of the type that is on must be in `plan.requirements`;
/// an agent's must each have checks or a declined reason.
fn answers_defaults(plan: &Value, entry: &catalog::Entry, author: Author, errors: &mut Errors) {
    let given: Vec<&str> = match &plan["requirements"] {
        Value::Null => Vec::new(),
        Value::Array(items) => items.iter().filter_map(|item| item["id"].as_str()).collect(),
        // Not a list, which types::collect_plan reports.
        _ => return,
    };
    let missing: Vec<String> = entry
        .items
        .iter()
        .filter_map(|item| item["id"].as_str())
        .filter(|id| !given.contains(id))
        .map(|id| format!("\"{id}\""))
        .collect();
    if !missing.is_empty() {
        errors.add(format!(
            "plan.requirements has no entry for {}: every default item of {kind} needs {{id, text, checks}} or {{id, text, declined: reason}} (see `atelier task types {kind}`)",
            missing.join(", "), kind = entry.name
        ));
    }
    if author == Author::Agent {
        let open = types::unanswered(plan);
        if !open.is_empty() {
            errors.add(format!(
                "plan.requirements {} needs checks, or declined with a reason it does not apply",
                open.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(", ")
            ));
        }
    }
}

/// A new task's check state (checks.rs): for a plan with checks, what approval
/// locks (the files' hashes, from the route) and the lint's flags. Refused
/// while a check file is missing: the agent writes the checks first.
fn approved_check_state(plan: &Value, check_results: Option<&checks::CheckResults>, flags: Vec<Value>) -> Result<Option<Value>, TaskError> {
    if !checks::is_checked(plan) {
        return Ok(None);
    }
    let found = check_results.cloned().unwrap_or_default();
    missing_check_files(&found)?;
    Ok(Some(json!({
        "hashes": checks::approved_hashes(&found.hashes, &found.harness),
        "runs": {}, "flags": flags,
    })))
}

fn missing_check_files(check_results: &checks::CheckResults) -> Result<(), TaskError> {
    if check_results.missing.is_empty() {
        return Ok(());
    }
    refuse(format!(
        "check files are missing from the chat's folder: {}. Write each check's files first; approval locks them",
        check_results.missing.join(", ")
    ))
}

fn insert_task(
    connection: &Connection,
    project: &str,
    session: Option<&str>,
    draft: &Draft,
    now: i64,
    actor: &str,
    mut payload: Value,
    check_state: Option<Value>,
) -> Result<TaskRow, TaskError> {
    let number: i64 = connection.query_row(
        "SELECT COALESCE(MAX(number), 0) + 1 FROM task WHERE project_id = ?1",
        [project],
        |row| row.get(0),
    )?;
    let task = TaskRow {
        project_id: project.to_string(),
        number,
        kind: draft.kind.clone(),
        title: draft.title.clone(),
        why: draft.why.clone(),
        status: "todo".into(),
        session_id: session.map(str::to_string),
        created_by: session.map(str::to_string),
        plan: draft.plan.clone(),
        result: None,
        unmet_criteria: false,
        blocked: None,
        cancel_reason: None,
        pending_amend: None,
        created_at: now,
        updated_at: now,
        started_at: None,
        finished_at: None,
        checks: None,
        check_state,
        decisions: draft.decisions.clone(),
        type_def: draft.type_def.clone(),
        merge_permission: None,
    };
    save(connection, &task)?;
    payload["type"] = json!(task.kind);
    payload["title"] = json!(task.title);
    if !draft.cells.is_empty() {
        payload["cells"] = json!(draft.cells.iter().map(super::grids::CellRef::to_json).collect::<Vec<_>>());
    }
    append_event(connection, project, number, now, "created", session, actor, &payload)?;
    Ok(task)
}

/// Whether the user's latest message in this chat asks for a task with a
/// bare `@task`. Only then may an agent create one; otherwise it proposes.
pub fn owner_asked_for_a_task(connection: &Connection, session: &str) -> rusqlite::Result<bool> {
    let latest: Option<String> = connection
        .query_row(
            "SELECT text FROM message WHERE session_id = ?1 AND role = 'user'
              ORDER BY at DESC, rowid DESC LIMIT 1",
            [session],
            |row| row.get(0),
        )
        .optional()?;
    Ok(latest.is_some_and(|text| {
        let words = super::metadata::persons_words(&text);
        super::references::find(&words)
            .iter()
            .any(|found| found.kind == super::references::Kind::Task && found.id.is_empty() && !found.run)
    }))
}

/* ------------------------------------------------------------------ proposals */

/// A task an agent asked the user about (`atelier task propose`). It is not a
/// task: it has no number and is in no list until the user says Create task.
#[derive(Clone, Debug)]
pub struct ProposalRow {
    pub project_id: String,
    pub id: i64,
    pub session_id: String,
    pub kind: String,
    pub title: String,
    pub why: String,
    pub plan: Value,
    /// `pending`, then `created`, `just_do_it`, `cancelled`,
    /// `changes_requested` (the user sent it back with a note) or
    /// `superseded` (the chat proposed again before the user answered).
    pub status: String,
    pub task_number: Option<i64>,
    pub created_at: i64,
    pub decided_at: Option<i64>,
    /// `[{grid, row, col}]`: the cells the task would reference.
    pub cells: Value,
    /// The weak-check lint's flags, for the card (checks.rs, `lint`).
    pub flags: Value,
    /// `{TYPE: reason}` (Task.decisions).
    pub decisions: Value,
    /// A custom type's definition (Task.type_def).
    pub type_def: Option<Value>,
    /// What the user asked to change (`changes_requested`).
    pub note: Option<String>,
}

const PROPOSAL_COLUMNS: &str =
    "project_id, id, session_id, type, title, why, plan, status, task_number, created_at, decided_at";
/// The columns read: the stored ones plus the cells.
const PROPOSAL_READ: &str =
    "project_id, id, session_id, type, title, why, plan, status, task_number, created_at, decided_at, cells, flags,
     decisions, type_def, note";

fn proposal_row(row: &Row) -> rusqlite::Result<ProposalRow> {
    Ok(ProposalRow {
        project_id: row.get(0)?,
        id: row.get(1)?,
        session_id: row.get(2)?,
        kind: row.get(3)?,
        title: row.get(4)?,
        why: row.get(5)?,
        plan: json_column(row, 6)?.unwrap_or(Value::Null),
        status: row.get(7)?,
        task_number: row.get(8)?,
        created_at: row.get(9)?,
        decided_at: row.get(10)?,
        cells: json_column(row, 11)?.unwrap_or_else(|| json!([])),
        flags: json_column(row, 12)?.unwrap_or_else(|| json!([])),
        decisions: json_column(row, 13)?.unwrap_or(Value::Null),
        type_def: json_column(row, 14)?,
        note: row.get(15)?,
    })
}

pub fn get_proposal(connection: &Connection, project: &str, id: i64) -> rusqlite::Result<Option<ProposalRow>> {
    connection
        .query_row(
            &format!("SELECT {PROPOSAL_READ} FROM task_proposal WHERE project_id = ?1 AND id = ?2"),
            params![project, id],
            proposal_row,
        )
        .optional()
}

/// A chat's proposals still waiting for the user, oldest first.
pub fn pending_proposals(connection: &Connection, session: &str) -> rusqlite::Result<Vec<ProposalRow>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {PROPOSAL_READ} FROM task_proposal WHERE session_id = ?1 AND status = 'pending' ORDER BY id"
    ))?;
    let rows = statement.query_map([session], proposal_row)?.collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

pub fn proposal_json(proposal: &ProposalRow) -> Value {
    json!({
        "cells": proposal.cells, "checkFlags": proposal.flags,
        "projectId": proposal.project_id, "id": proposal.id, "sessionId": proposal.session_id,
        "type": proposal.kind, "title": proposal.title, "why": proposal.why, "plan": proposal.plan,
        "status": proposal.status, "taskNumber": proposal.task_number,
        "createdAt": proposal.created_at, "decidedAt": proposal.decided_at,
        "decisions": proposal.decisions, "typeDef": proposal.type_def, "shape": types::shape(&proposal.kind),
        "note": proposal.note,
    })
}

/// The card `atelier task propose` prints: the draft and the user's three buttons.
pub fn proposal_widget(proposal: &Value) -> Result<String, String> {
    super::media::widget_block(&json!({"type": "task", "event": "propose", "proposal": proposal}))
}

/// Store a proposal. The same checks as `create`; nothing else changes.
pub fn propose(
    store: &Store,
    project: &str,
    session: &str,
    payload: &Value,
    check_results: Option<&checks::CheckResults>,
    now: i64,
    types: &catalog::Catalog,
) -> Result<(ProposalRow, String), TaskError> {
    let connection = store.connection();
    let draft = check_draft(connection, project, payload, "propose", types, Author::Agent, check_results)?;
    let flags = check_results.map(|results| results.flags.clone()).unwrap_or_default();
    let cells = (!draft.cells.is_empty())
        .then(|| json!(draft.cells.iter().map(super::grids::CellRef::to_json).collect::<Vec<_>>()).to_string());
    let id: i64 = connection.query_row(
        "SELECT COALESCE(MAX(id), 0) + 1 FROM task_proposal WHERE project_id = ?1",
        [project],
        |row| row.get(0),
    )?;
    let proposal = ProposalRow {
        project_id: project.to_string(),
        id,
        session_id: session.to_string(),
        kind: draft.kind,
        title: draft.title,
        why: draft.why,
        plan: draft.plan,
        status: "pending".into(),
        task_number: None,
        created_at: now,
        decided_at: None,
        cells: json!(draft.cells.iter().map(super::grids::CellRef::to_json).collect::<Vec<_>>()),
        flags: json!(flags),
        decisions: draft.decisions,
        type_def: draft.type_def,
        note: None,
    };
    // A chat proposing again replaces its proposal still waiting: the newest
    // plan is the one the user answers.
    connection.execute(
        "UPDATE task_proposal SET status = 'superseded', decided_at = ?3
         WHERE project_id = ?1 AND session_id = ?2 AND status = 'pending'",
        params![project, session, now],
    )?;
    connection.execute(
        &format!("INSERT INTO task_proposal ({PROPOSAL_COLUMNS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)"),
        params![
            proposal.project_id, proposal.id, proposal.session_id, proposal.kind, proposal.title,
            proposal.why, proposal.plan.to_string(), proposal.status, proposal.task_number,
            proposal.created_at, proposal.decided_at,
        ],
    )?;
    connection.execute(
        "UPDATE task_proposal SET cells = ?3, flags = ?4, decisions = ?5, type_def = ?6 WHERE project_id = ?1 AND id = ?2",
        params![
            proposal.project_id, proposal.id, cells, proposal.flags.to_string(), proposal.decisions.to_string(),
            proposal.type_def.as_ref().map(Value::to_string),
        ],
    )?;
    let summary = "Proposed a task; it replaces any proposal of this chat still waiting. The user answers on the card \
        with Create task, Work without a task, Cancel or Request changes. Stop here and end your turn without starting the work. The user's answer arrives as your next message."
        .to_string();
    Ok((proposal, summary))
}

/// The user's answer to a proposal. `create` makes it a todo task in the
/// chat that proposed it; `just_do_it` and `cancel` discard it.
pub fn answer_proposal(
    store: &Store,
    project: &str,
    id: i64,
    choice: &str,
    check_results: Option<&checks::CheckResults>,
    now: i64,
) -> Result<(ProposalRow, Option<TaskRow>, Vec<String>), TaskError> {
    if !PROPOSAL_CHOICES.contains(&choice) {
        return refuse(format!("choice must be one of {}, not \"{choice}\"", PROPOSAL_CHOICES.join(", ")));
    }
    let connection = store.connection();
    let transaction = connection.unchecked_transaction()?;
    let mut proposal = get_proposal(&transaction, project, id)?
        .ok_or_else(|| TaskError::Refused(format!("there is no proposal {id} in this project")))?;
    if proposal.status != "pending" {
        return refuse(format!("this proposal is already answered ({})", proposal.status.replace('_', " ")));
    }
    let mut grids = Vec::new();
    let task = if choice == "create" {
        let draft = Draft {
            kind: proposal.kind.clone(),
            title: proposal.title.clone(),
            why: proposal.why.clone(),
            plan: proposal.plan.clone(),
            cells: super::grids::parse_cells(Some(&proposal.cells), false)?,
            decisions: proposal.decisions.clone(),
            type_def: proposal.type_def.clone(),
        };
        // A cell's row or column may have gone since the proposal was made.
        super::grids::check_cells(&transaction, project, &draft.cells).map_err(|error| match error {
            TaskError::Refused(why) => TaskError::Refused(format!("the task cannot be created: {why}")),
            other => other,
        })?;
        let flags = proposal.flags.as_array().cloned().unwrap_or_default();
        let locked = approved_check_state(&draft.plan, check_results, flags).map_err(|error| match error {
            TaskError::Refused(why) => TaskError::Refused(format!("the task cannot be created: {why}")),
            other => other,
        })?;
        let task = insert_task(&transaction, project, Some(&proposal.session_id), &draft, now, "owner",
            json!({"proposal": id}), locked)?;
        grids = super::grids::link(&transaction, project, task.number, &draft.cells)?;
        proposal.task_number = Some(task.number);
        proposal.status = "created".into();
        Some(task)
    } else {
        proposal.status = if choice == "cancel" { "cancelled" } else { "just_do_it" }.into();
        None
    };
    proposal.decided_at = Some(now);
    transaction.execute(
        "UPDATE task_proposal SET status = ?3, task_number = ?4, decided_at = ?5 WHERE project_id = ?1 AND id = ?2",
        params![project, id, proposal.status, proposal.task_number, proposal.decided_at],
    )?;
    transaction.commit()?;
    Ok((proposal, task, grids))
}

/// The user's Request changes: the proposal closes with their note, and
/// the chat's agent is told to propose again.
pub fn request_changes(store: &Store, project: &str, id: i64, note: &str, now: i64) -> Result<ProposalRow, TaskError> {
    let note = note.trim();
    if note.is_empty() {
        return refuse("a change request needs a note: say what should change");
    }
    let connection = store.connection();
    let mut proposal = get_proposal(connection, project, id)?
        .ok_or_else(|| TaskError::Refused(format!("there is no proposal {id} in this project")))?;
    if proposal.status != "pending" {
        return refuse(format!("this proposal is already answered ({})", proposal.status.replace('_', " ")));
    }
    proposal.status = "changes_requested".into();
    proposal.decided_at = Some(now);
    proposal.note = Some(note.to_string());
    connection.execute(
        "UPDATE task_proposal SET status = ?3, decided_at = ?4, note = ?5 WHERE project_id = ?1 AND id = ?2",
        params![project, id, proposal.status, now, proposal.note],
    )?;
    Ok(proposal)
}

/// What the proposing chat's agent is told of the user's answer.
pub fn answer_prompt(proposal: &ProposalRow) -> String {
    match (proposal.status.as_str(), proposal.task_number) {
        ("changes_requested", _) => format!(
            "Owner asked for changes to proposal \"{}\": {}\nRevise the plan and its checks, then propose again with `atelier task propose`.",
            proposal.title,
            proposal.note.as_deref().unwrap_or("")
        ),
        ("created", Some(number)) => format!(
            "Owner chose Create task for proposal \"{}\": task #{number} created. Start it with `atelier task start {number}` and do the work.",
            proposal.title
        ),
        ("just_do_it", _) => format!(
            "Owner chose Work without a task for proposal \"{}\": do the work without a task.",
            proposal.title
        ),
        _ => format!("Owner chose Cancel for proposal \"{}\": don't do this work.", proposal.title),
    }
}

/// The user's Create task on the Grids screen: a todo task, assigned to
/// `session`, for the cells of `pick` that need work, which it references. The
/// task, the grids touched, and what the chat is told.
pub fn create_from_pick(
    store: &Store,
    project: &str,
    session: &str,
    pick: &super::grids::Pick,
    prints: &super::grids::Prints,
    check_results: Option<&checks::CheckResults>,
    now: i64,
    types: &catalog::Catalog,
) -> Result<(TaskRow, Vec<String>, String), TaskError> {
    let connection = store.connection();
    let transaction = connection.unchecked_transaction()?;
    let (mut payload, label) = super::grids::picked_task(&transaction, project, pick, prints)?;
    // The type's default items, for the agent to answer before it starts:
    // those that come with checks carry them already.
    let kind = payload["type"].as_str().unwrap_or_default().to_string();
    let defaults: Vec<Value> = types.find(&kind).map(|entry| entry.items.clone()).unwrap_or_default();
    if !defaults.is_empty() {
        payload["plan"]["requirements"] = json!(defaults);
    }
    let draft = check_draft(&transaction, project, &payload, "create", types, Author::Owner, check_results)?;
    let locked = approved_check_state(&draft.plan, check_results, Vec::new())?;
    let task = insert_task(&transaction, project, Some(session), &draft, now, "owner", json!({"grid": pick.slug}), locked)?;
    let grids = super::grids::link(&transaction, project, task.number, &draft.cells)?;
    transaction.commit()?;
    let number = task.number;
    let prompt = format!(
        "The user created task #{number} from the {} grid ({}). Read the skill `atelier-grids`, start the task with \
         `atelier task start {number}` and work through its cells: prove each with `atelier grid prove`, and mark N/A with `atelier grid na` where a requirement \
         does not apply.",
        pick.slug,
        label.words()
    );
    Ok((task, grids, prompt))
}

/// The user actions the assigned chat's agent is told of (`owner_prompt`).
pub const TOLD_ACTIONS: &[&str] = &["approve", "approve_merge", "reopen", "undo_amend"];

/// The chat to tell of an action that succeeded: the assigned chat, when the
/// owner approved or reopened the task or answered its plan change.
pub fn told_chat<'a>(actor: &str, action: &str, task: &'a TaskRow) -> Option<&'a str> {
    (actor == "owner" && TOLD_ACTIONS.contains(&action)).then_some(())?;
    if action == "approve" && task.merge_permission.is_some() {
        // Wake this chat once, with the user's permission and merge steps.
        return None;
    }
    task.session_id.as_deref()
}

/// A note as the end of a sentence: a full stop added unless it has one.
fn sentence(note: &str) -> String {
    let note = note.trim();
    if note.ends_with(['.', '!', '?']) { note.to_string() } else { format!("{note}.") }
}

/// What the assigned chat is told when the workflow approves its task. Like
/// the user's approval, it says nothing about merging or branches: merging
/// is the user's own call (`@merge`) or a workflow stage's.
pub fn workflow_approval(task: &TaskRow) -> String {
    format!("The workflow approved task #{} \"{}\".", task.number, task.title)
}

/// What the assigned chat's agent is told when the user approves or reopens
/// its task, or answers its plan change. `task` is the task after the action;
/// `note` is the user's, if any. An approval says only that: nothing about
/// merging, branches or a base branch, which git can only guess. None for any
/// other action.
pub fn owner_prompt(action: &str, task: &TaskRow, note: &str) -> Option<String> {
    let number = task.number;
    let named = format!("task #{number} \"{}\"", task.title);
    let note = note.trim();
    Some(match action {
        "approve" => format!("Owner approved {named}."),
        "approve_merge" => format!("The user allowed the merge for {named}."),
        "reopen" => {
            let said = if note.is_empty() { format!("Owner reopened {named}.") } else { format!("Owner reopened {named}: {}", sentence(note)) };
            if task.status == "todo" {
                format!("{said} Start it again with `atelier task start {number}`, continue the work and run done again.")
            } else {
                format!("{said} Continue the work and run done again.")
            }
        }
        "undo_amend" => format!("Owner undid the plan change for {named}: continue with the plan as it was before."),
        _ => return None,
    })
}

/// What a chat is told of its open tasks when its agent is connected: one line
/// each, or nothing when there are none.
/// The open tasks chat `session` holds, each as its title and why.
pub fn open_asks(connection: &Connection, session: &str) -> rusqlite::Result<Vec<String>> {
    Ok(list(connection, None, Some(session))?
        .iter()
        .rev()
        .filter(|task| ["todo", "in_progress", "blocked", "review"].contains(&task.status.as_str()))
        .map(|task| format!("Task #{} ({}): {}. Why: {}", task.number, task.kind, task.title, task.why))
        .collect())
}

pub fn open_section(connection: &Connection, session: &str) -> rusqlite::Result<String> {
    let mut lines = Vec::new();
    for task in list(connection, None, Some(session))?.iter().rev() {
        if ["todo", "in_progress", "blocked", "review"].contains(&task.status.as_str()) {
            lines.push(format!("#{} [{}] {}: {}", task.number, task.status, task.kind, task.title));
        }
    }
    for proposal in pending_proposals(connection, session)? {
        lines.push(format!("proposal [awaiting the user's answer] {}: {}", proposal.kind, proposal.title));
    }
    let grid_lines = super::grids::open_lines(connection, session)?;
    let mut sections = Vec::new();
    if !lines.is_empty() {
        sections.push(format!("Your open tasks in this chat:\n{}", lines.join("\n")));
    }
    if !grid_lines.is_empty() {
        sections.push(grid_lines.join("\n"));
    }
    Ok(sections.join("\n"))
}

/// A permission request outlives a refused done. Keep it and its event
/// together, including when a changed target invalidates an old request.
fn save_permission(connection: &Connection, task: &mut TaskRow, request: &Request, kind: &str) -> Result<(), TaskError> {
    let transaction = connection.unchecked_transaction()?;
    task.updated_at = request.now;
    save(&transaction, task)?;
    let payload = task.merge_permission.as_ref().map(MergePermission::public).unwrap_or_default();
    append_event(&transaction, &task.project_id, task.number, request.now, kind, task.session_id.as_deref(), &request.actor, &payload)?;
    transaction.commit()?;
    Ok(())
}

/// Validate the original request again on the writer. A click on an old
/// card must never approve or dismiss a newer request.
fn approve_merge(connection: &Connection, request: &Request) -> Result<Outcome, TaskError> {
    let number = request.number.ok_or_else(|| TaskError::Refused("A task number is required.".into()))?;
    let id = payload_text(&request.payload, "requestId", "the merge permission request")?;
    let mut task = get(connection, &request.project, number)?
        .ok_or_else(|| TaskError::Refused(format!("There is no task #{number} in this project.")))?;
    status_is(&task, &["in_progress", "todo"], "approve_merge")?;
    let Some(permission) = task.merge_permission.as_mut().filter(|p| p.id == id && !p.granted) else {
        return refuse(format!("The merge request for #{number} is no longer pending."));
    };
    if task.session_id.is_none() || request.merge.as_ref().and_then(MergeState::scope).as_ref() != Some(&permission.scope) {
        task.merge_permission = None;
        save_permission(connection, &mut task, request, "merge_request_expired")?;
        return refuse(format!("The merge target or checkout changed. Run `atelier task done {number}` again."));
    }
    permission.granted = true;
    let summary = format!("The user allowed #{number} to merge into {}.", permission.scope.branch);
    save_permission(connection, &mut task, request, "merge_allowed")?;
    Ok(Outcome { task, summary, grids: Vec::new(), detail: json!({}) })
}

/// What `done` checks in its payload, without running anything: the route
/// calls this before the checks run, so a malformed done is refused at once
/// instead of after every check and the test command. Return the waiting
/// task when the CLI needs to print a permission button and exit nonzero.
pub fn precheck_done(store: &Store, request: &Request) -> Result<Option<TaskRow>, TaskError> {
    let connection = store.connection();
    let number = request.number.ok_or_else(|| TaskError::Refused("number is required for done".into()))?;
    let mut task = get(connection, &request.project, number)?
        .ok_or_else(|| TaskError::Refused(format!("there is no task #{number} in this project")))?;
    let caller = request.session.as_deref().ok_or_else(|| TaskError::Refused("session is required for done".into()))?;
    assigned_to(&task, caller)?;
    status_is(&task, &["in_progress"], "done")?;
    check_done(connection, &task, request)?;
    let Some(merge) = request.merge.as_ref().filter(|merge| merge.waits()) else {
        // A successful done clears any permission with the normal done event.
        return Ok(None);
    };
    if done_goes_to_review(connection, &task)? {
        return Ok(None);
    }
    let scope = merge.scope();
    if task.merge_permission.as_ref().map(|p| &p.scope) != scope.as_ref() {
        task.merge_permission = scope.map(MergePermission::request);
        let kind = if task.merge_permission.is_some() { "merge_requested" } else { "merge_request_expired" };
        save_permission(connection, &mut task, request, kind)?;
    }
    if task.merge_permission.as_ref().is_some_and(|p| !p.granted) {
        return Ok(Some(task));
    }
    if let Some(refusal) = merge.refusal(&task) {
        return refuse(refusal);
    }
    Ok(None)
}

pub fn apply(store: &Store, request: &Request) -> Result<Outcome, TaskError> {
    let connection = store.connection();
    if request.actor == "owner" && request.action == "approve_merge" {
        return approve_merge(connection, request);
    }
    let transaction = connection.unchecked_transaction()?;
    let outcome = apply_in(&transaction, request)?;
    transaction.commit()?;
    Ok(outcome)
}

fn apply_in(connection: &Connection, request: &Request) -> Result<Outcome, TaskError> {
    let action = request.action.as_str();
    let now = request.now;
    let owner = match request.actor.as_str() {
        "agent" => {
            if !AGENT_ACTIONS.contains(&action) {
                return refuse(format!("{action} is not an agent action (agent actions: {})", AGENT_ACTIONS.join(", ")));
            }
            false
        }
        "owner" => {
            if !OWNER_ACTIONS.contains(&action) {
                return refuse(format!("{action} is not an owner action (owner actions: {})", OWNER_ACTIONS.join(", ")));
            }
            true
        }
        other => return refuse(format!("actor must be agent or owner, not \"{other}\"")),
    };
    let caller = request.session.as_deref();
    if !owner && caller.is_none() {
        return refuse("session is required for agent actions");
    }
    let actor = request.actor.as_str();

    if action == "create" {
        if owner {
            return refuse("the user creates a task from grid cells with {grid, chat}, on its own route");
        }
        let draft =
            check_draft(connection, &request.project, &request.payload, "create", &request.types, Author::Agent, request.check_results.as_ref())?;
        if !request.approval_off && !owner_asked_for_a_task(connection, caller.unwrap())? {
            return refuse(
                "the user has not asked for a task: their latest message has no @task. Do not create one yourself. \
                 Run `atelier task propose` with this same payload and stop; the user answers Create task, Work without a task or \
                 Cancel, and the answer comes back to you as a message.",
            );
        }
        let flags = request.check_results.as_ref().map(|check_results| check_results.flags.clone()).unwrap_or_default();
        let locked = approved_check_state(&draft.plan, request.check_results.as_ref(), flags)?;
        let task = insert_task(connection, &request.project, caller, &draft, now, actor, json!({}), locked)?;
        let number = task.number;
        let grids = super::grids::link(connection, &request.project, number, &draft.cells)?;
        let mut summary = format!(
            "Created #{number} ({}): {} — todo. Start it with `atelier task start {number}`.",
            task.kind, task.title
        );
        summary.push_str(&skills_to_read(&request.types, &task.kind));
        if !draft.cells.is_empty() {
            summary.push_str(&format!(
                " It references {} grid cell{}. Read the skill `atelier-grids`, then prove each with `atelier grid prove`.",
                draft.cells.len(),
                if draft.cells.len() == 1 { "" } else { "s" }
            ));
        }
        return Ok(Outcome { task, summary, grids, detail: json!({}) });
    }
    if action == "propose" || action == "answer_proposal" {
        return refuse(format!("{action} is answered by its own route, not as a task change"));
    }

    let number = request
        .number
        .ok_or_else(|| TaskError::Refused(format!("number is required for {action}")))?;
    let mut task = get(connection, &request.project, number)?
        .ok_or_else(|| TaskError::Refused(format!("there is no task #{number} in this project")))?;
    if action == "note" {
        // Anyone may leave a note on any task, in any state; it changes nothing else.
        let text = match request.payload.get("text") {
            Some(Value::String(text)) if !text.trim().is_empty() => text.trim().to_string(),
            Some(Value::String(_)) | Some(Value::Null) | None => return refuse("text is required: what the note says"),
            Some(_) => return refuse("text must be text: what the note says"),
        };
        let count = text.chars().count();
        if count > NOTE_MAX {
            return refuse(format!("text is {count} characters; at most {NOTE_MAX}"));
        }
        let payload = json!({"text": text});
        append_event(connection, &task.project_id, number, now, "note", caller, actor, &payload)?;
        return Ok(Outcome { task, summary: format!("Note added to #{number}."), grids: Vec::new(), detail: payload });
    }
    let before_session = task.session_id.clone();
    let grids = Vec::new();
    let event_session = |task: &TaskRow| caller.map(str::to_string).or_else(|| task.session_id.clone());
    let (kind, payload, summary): (&str, Value, String) = match (owner, action) {
        (false, "start") => {
            let session = caller.unwrap();
            assigned_to(&task, session)?;
            if task.status == "in_progress" {
                return refuse(format!("#{number} is already in progress"));
            }
            if task.status == "blocked" {
                return refuse(format!("#{number} is blocked; run `atelier task unblock {number}` once the cause is resolved"));
            }
            status_is(&task, &["todo"], "start")?;
            let open = types::unanswered(&task.plan);
            if !open.is_empty() {
                return refuse(format!(
                    "#{number} cannot start: its type's default item{} {} need{} checks, or declined with a reason it does not apply. \
                     Add them to plan.requirements with `atelier task amend {number}`",
                    if open.len() == 1 { "" } else { "s" },
                    open.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(", "),
                    if open.len() == 1 { "s" } else { "" },
                ));
            }
            one_in_progress(connection, session, &task)?;
            // A task with checks starts only when every check is red.
            let payload = if check_state::has_checks(&task) { check_state::start(&mut task, request.check_results.as_ref())? } else { json!({}) };
            task.status = "in_progress".into();
            task.started_at.get_or_insert(now);
            let said = match payload["red"].as_u64() {
                Some(red) => {
                    let kept = payload["kept"].as_u64().unwrap_or(0);
                    let failing = match red {
                        1 => "The 1 check fails for its stated reason".to_string(),
                        _ => format!("All {red} checks fail for their stated reasons"),
                    };
                    let failing = match (red, kept) {
                        (0, 1) => "The characterisation check passes".to_string(),
                        (0, _) => format!("All {kept} characterisation checks pass"),
                        (_, 0) => failing,
                        (_, 1) => format!("{failing}, and the characterisation check passes"),
                        _ => format!("{failing}, and the {kept} characterisation checks pass"),
                    };
                    format!(
                        "#{number} is in progress. {failing} on the starting commit; tick each item with `atelier task check {number} ITEM` once its checks pass."
                    )
                }
                None => format!("#{number} is in progress."),
            };
            let said = said + &skills_to_read(&request.types, &task.kind);
            ("started", payload, said)
        }
        (false, "check") => {
            assigned_to(&task, caller.unwrap())?;
            if task.status == "blocked" {
                return refuse(format!(
                    "#{number} is blocked; run `atelier task unblock {number}` once the cause is resolved, then check items as you meet them"
                ));
            }
            status_is(&task, &["in_progress"], "check")?;
            let item = payload_text(&request.payload, "item", "the plan item's id (atelier task check N ITEM)")?.trim().to_string();
            if check_state::has_checks(&task) {
                if request.payload.get("entry").is_some_and(|entry| !entry.is_null()) {
                    return refuse(format!(
                        "#{number} has checks, so check takes no entry: the server runs the item's checks and ticks it when every one passes. Run `atelier task check {number} {item}` with no input"
                    ));
                }
                let found = check_state::check(&mut task, &item, request.check_results.as_ref())?;
                let (ticked, items) = check_state::ticked(&task);
                let mut payload = json!({"item": item, "met": found.met, "passed": found.passed, "total": found.total});
                let said = if found.met {
                    let rest = if ticked == items {
                        format!(" All {items} items are ticked; finish with `atelier task done {number}`.")
                    } else {
                        format!(" {ticked} of {items} items ticked.")
                    };
                    format!("#{number}: \"{item}\" is met: {} of {} checks pass.{rest}{}", found.passed, found.total, check_state::edited_warning(&found.edited))
                } else {
                    let why = found.problems.join("; ");
                    payload["reason"] = json!(why);
                    format!("#{number}: \"{item}\" is not met: {} of {} checks pass. {why}", found.passed, found.total)
                };
                ("checked", payload, said)
            } else {
            let given = request.payload.get("entry").filter(|v| !v.is_null()).ok_or_else(|| {
                TaskError::Refused(format!(
                    "entry is required: the item's result entry as JSON on stdin (see `atelier task types {}`)",
                    task.kind
                ))
            })?;
            let (entry, reason) = types::check_one(&task.kind, &task.plan, &item, given)?;
            let recorded = record_check(&mut task, entry.clone());
            let ids = types::item_ids(&task.kind, &task.plan);
            let have: HashSet<String> = task
                .checks
                .as_ref()
                .and_then(|checks| types::item_lists(&task.kind).and_then(|(_, key)| checks[key].as_array().cloned()))
                .unwrap_or_default()
                .iter()
                .filter_map(|e| e["id"].as_str().map(str::to_string))
                .collect();
            let open: Vec<String> = ids.iter().filter(|id| !have.contains(*id)).map(|id| format!("\"{id}\"")).collect();
            let state = match &reason {
                None => "met".to_string(),
                Some(why) => format!("not met ({why})"),
            };
            let rest = if open.is_empty() {
                format!(" All {} items are recorded; finish with `atelier task done {number}`.", ids.len())
            } else {
                format!(" {recorded} of {} recorded; still open: {}.", ids.len(), open.join(", "))
            };
            let mut payload = json!({"item": item, "met": reason.is_none(), "entry": entry});
            if let Some(why) = &reason {
                payload["reason"] = json!(why);
            }
            ("checked", payload, format!("#{number}: \"{item}\" is {state}.{rest}"))
            }
        }
        (false, "block") => {
            assigned_to(&task, caller.unwrap())?;
            status_is(&task, &["in_progress"], "block")?;
            let cause = payload_text(&request.payload, "cause", "what outside your control stops the work (--cause)")?;
            let needed = payload_text(&request.payload, "needed_to_resume", "what has to happen before work can resume (--needs)")?;
            let blocked = json!({"cause": cause, "needed_to_resume": needed});
            task.status = "blocked".into();
            task.blocked = Some(blocked.clone());
            ("blocked", blocked, format!("#{number} is blocked: {cause}"))
        }
        (false, "unblock") => {
            let session = caller.unwrap();
            assigned_to(&task, session)?;
            status_is(&task, &["blocked"], "unblock")?;
            one_in_progress(connection, session, &task)?;
            task.status = "in_progress".into();
            task.blocked = None;
            ("unblocked", json!({}), format!("#{number} is unblocked and in progress."))
        }
        (false, "amend") => {
            assigned_to(&task, caller.unwrap())?;
            status_is(&task, &["todo", "in_progress", "blocked"], "amend")?;
            let plan = request.payload.get("plan").filter(|v| !v.is_null()).ok_or_else(|| {
                TaskError::Refused("plan is required: amend takes {plan} with the whole new plan".into())
            })?;
            if *plan == task.plan {
                return refuse(format!("the proposed plan is the same as #{number}'s current plan"));
            }
            let mut errors = Errors::default();
            types::collect_plan(types::shape(&task.kind), plan, &mut errors);
            let reason = request.payload.get("reason").and_then(Value::as_str).map(str::trim).filter(|r| !r.is_empty());
            // What the change replaces, so the user can undo it.
            let previous = json!({"plan": task.plan, "checkState": task.check_state, "checks": task.checks});
            let weakens = checks::may_weaken(&task.kind, &task.plan, plan);
            let checked = check_state::has_checks(&task);
            if checked {
                // A check is changed only for a reason the user reads.
                if reason.is_none() {
                    errors.add("reason is required: amend takes {plan, reason}, with why a check is wrong or impossible as approved");
                }
                if plan.is_object() {
                    checks::require_checks(&task.kind, plan, &mut errors);
                }
                if let Some(found) = &request.check_results {
                    checks::collect_missing_files(&task.kind, &task.plan, plan, &found.hashes, &mut errors);
                }
            }
            errors.finish(Some(()))?;
            if checked {
                check_state::apply_amend(&mut task, plan, request.check_results.as_ref())?;
            }
            task.plan = plan.clone();
            task.pending_amend = None;
            prune_checks(&mut task);
            let mut payload = json!({"plan": plan, "previous": previous});
            if let Some(reason) = reason {
                payload["reason"] = json!(reason);
            }
            let mut summary = format!("#{number}: the plan is changed.");
            if !weakens.is_empty() {
                payload["weakens"] = json!(weakens);
                summary.push_str(&format!(
                    " It may weaken what the user approved: {}. Make sure it doesn't: the approved checks are the proof the work is done. If it does, amend it back.",
                    weakens.join("; ")
                ));
            }
            ("amended", payload, summary)
        }
        (false, "done") => {
            assigned_to(&task, caller.unwrap())?;
            status_is(&task, &["in_progress"], "done")?;
            let (result, unmet) = check_done(connection, &task, request)?;
            let review = done_goes_to_review(connection, &task)?;
            if !review {
                if let Some(refusal) = request.merge.as_ref().and_then(|merge| merge.refusal(&task)) {
                    return refuse(refusal);
                }
            }
            let edited = if check_state::has_checks(&task) { check_state::done(&mut task, request.check_results.as_ref())? } else { Vec::new() };
            let dropped = task.pending_amend.take();
            task.result = Some(result);
            task.checks = None;
            task.unmet_criteria = !unmet.is_empty();
            let mut payload = json!({"unmet": unmet});
            if let Some(plan) = dropped {
                payload["droppedAmend"] = plan;
            }
            if review {
                task.status = "review".into();
                ("submitted", payload, format!("#{number} is submitted for review; the user approves it or reopens it with a note, and their answer arrives as your next message.{}", check_state::edited_warning(&edited)))
            } else {
                task.status = "done".into();
                task.finished_at = Some(now);
                let summary = if unmet.is_empty() {
                    format!("#{number} is done.{}", check_state::edited_warning(&edited))
                } else {
                    format!("#{number} is done with unmet criteria: {}{}", unmet.join("; "), check_state::edited_warning(&edited))
                };
                ("done", payload, summary)
            }
        }
        (_, "cancel") => {
            if !owner {
                if let Some(assignee) = task.session_id.as_deref() {
                    if Some(assignee) != caller {
                        assigned_to(&task, caller.unwrap())?;
                    }
                }
            }
            status_is(&task, &["todo", "in_progress", "blocked", "review"], "cancel")?;
            let reason = payload_text(&request.payload, "reason", "why the task is cancelled (--reason)")?;
            task.status = "cancelled".into();
            task.cancel_reason = Some(reason.to_string());
            task.finished_at = Some(now);
            task.pending_amend = None;
            ("cancelled", json!({"reason": reason}), format!("#{number} is cancelled: {reason}"))
        }
        (false, "take") => {
            let session = caller.unwrap();
            if task.session_id.as_deref() == Some(session) {
                return refuse(format!("#{number} is already assigned to this session"));
            }
            status_is(&task, &["todo", "in_progress", "blocked", "review"], "take")?;
            let was = task.status.clone();
            if task.status == "in_progress" {
                task.status = "todo".into();
            }
            task.session_id = Some(session.to_string());
            let from = before_session.clone();
            let note = if was == "in_progress" { " It was in progress elsewhere and is now todo." } else { "" };
            ("taken", json!({"from": from}), format!("#{number} is now assigned to this session ({}).{note}", task.status))
        }
        (true, "approve") => {
            status_is(&task, &["review"], "approve")?;
            match request.merge.as_ref().filter(|merge| merge.waits()) {
                // Require merge: approved, and back with its chat to merge.
                Some(merge) => {
                    let free = match task.session_id.as_deref() {
                        Some(session) => in_progress_elsewhere(connection, session, &task)?.is_none(),
                        None => false,
                    };
                    task.status = if free { "in_progress" } else { "todo" }.into();
                    task.finished_at = None;
                    let branch = merge.branch.clone();
                    let mut detail = json!({"mergeInto": branch});
                    if task.session_id.is_some() {
                        task.merge_permission = merge.scope().map(MergePermission::request);
                        if let Some(permission) = &task.merge_permission {
                            detail["mergePermission"] = permission.public();
                        }
                    }
                    ("approved", detail, format!("#{number} is approved. It is done once its commits are merged into {branch}."))
                }
                None => {
                    task.status = "done".into();
                    task.finished_at = Some(now);
                    ("approved", json!({}), format!("#{number} is approved and done."))
                }
            }
        }
        (true, "reopen") => {
            status_is(&task, &["review"], "reopen")?;
            let note = payload_text(&request.payload, "note", "what needs to change")?;
            // In progress again for its session, unless that session has been removed or
            // already has another task in progress; then it waits as todo.
            let free = match task.session_id.as_deref() {
                Some(session) => in_progress_elsewhere(connection, session, &task)?.is_none(),
                None => false,
            };
            task.status = if free { "in_progress" } else { "todo" }.into();
            task.finished_at = None;
            ("reopened", json!({"note": note}), format!("#{number} is reopened ({}): {note}", task.status))
        }
        (true, "undo_amend") => {
            status_is(&task, &["todo", "in_progress", "blocked"], "undo_amend")?;
            let last = events(connection, &task.project_id, number)?
                .into_iter()
                .filter(|event| matches!(event["kind"].as_str(), Some("amended" | "amend_undone")))
                .next_back();
            let previous = match last {
                Some(event) if event["kind"] == "amended" && event["payload"]["plan"] == task.plan => event["payload"]["previous"].clone(),
                _ => return refuse(format!("#{number} has no plan change to undo")),
            };
            task.plan = previous["plan"].clone();
            task.check_state = legacy_names::previous_check_state(&previous).filter(|state| !state.is_null()).cloned();
            task.checks = previous.get("checks").filter(|checks| !checks.is_null()).cloned();
            ("amend_undone", json!({}), format!("#{number}: the plan change is undone; the plan is as it was before."))
        }
        (_, "release") => {
            if !owner { assigned_to(&task, caller.unwrap())?; }
            status_is(&task, &["todo", "in_progress", "blocked", "review"], "release")?;
            if task.session_id.is_none() {
                return refuse(format!("#{number} is already unassigned"));
            }
            if task.status == "in_progress" {
                task.status = "todo".into();
            }
            task.session_id = None;
            ("released", json!({"from": before_session}), format!("#{number} is unassigned."))
        }
        _ => return refuse(format!("{action} is not a task action")),
    };
    if !matches!(action, "approve" | "start" | "check") {
        task.merge_permission = None;
    }
    task.updated_at = now;
    let session = event_session(&task).or(before_session);
    save(connection, &task).map_err(|error| match error {
        rusqlite::Error::SqliteFailure(failure, _) if failure.code == rusqlite::ErrorCode::ConstraintViolation => {
            TaskError::Refused("this session already has a task in progress; a session holds one at a time".into())
        }
        other => other.into(),
    })?;
    append_event(connection, &task.project_id, number, now, kind, session.as_deref(), actor, &payload)?;
    Ok(Outcome { task, summary, grids, detail: widget_detail(&payload) })
}

/// What a card says of its own change beside the task: the event's payload
/// without the plans and the entry, which the task itself carries (an
/// amend's plan is the task's `pendingAmend`). For a check, `{item, met,
/// reason?}`; for a block, `{cause, needed_to_resume}`; for done, `{unmet}`.
pub fn widget_detail(payload: &Value) -> Value {
    let mut detail = payload.clone();
    if let Some(row) = detail.as_object_mut() {
        for heavy in ["plan", "droppedAmend", "entry"] {
            row.remove(heavy);
        }
        // A plan change keeps the plan it replaced, for its diff; the stored
        // check state and checks stay with the event.
        if let Some(previous) = row.get("previous").map(|previous| previous["plan"].clone()) {
            row.insert("previous".into(), previous);
        }
    }
    detail
}

/// The `atelier-widget` block for a task card. `detail` is what the change
/// recorded (`widget_detail`); an empty one is left out.
pub fn widget(event: &str, task: &Value, detail: &Value) -> Result<String, String> {
    let mut card = json!({"type": "task", "event": event, "task": task});
    if detail.as_object().is_some_and(|row| !row.is_empty()) {
        card["detail"] = detail.clone();
    }
    super::media::widget_block(&card)
}

/// Every string in a result that names an image or video, depth first.
pub fn media_strings(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(text) if types::looks_like_media(text) => found.push(text.trim().to_string()),
        Value::Array(items) => items.iter().for_each(|item| media_strings(item, found)),
        Value::Object(row) => row.values().for_each(|item| media_strings(item, found)),
        _ => {}
    }
}

/// Replace uploaded paths in a result with their served addresses.
pub fn replace_strings(value: &mut Value, stored: &std::collections::HashMap<String, String>) {
    match value {
        Value::String(text) => {
            if let Some(served) = stored.get(text.trim()) {
                *text = served.clone();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| replace_strings(item, stored)),
        Value::Object(row) => row.values_mut().for_each(|item| replace_strings(item, stored)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        (directory, store)
    }

    fn ask(store: &Store, actor: &str, session: Option<&str>, action: &str, number: Option<i64>, payload: Value) -> Result<Outcome, TaskError> {
        let task = number.and_then(|number| get(store.connection(), "p", number).ok().flatten());
        apply(store, &Request { types: Default::default(), approval_off: false, merge: None,
            check_results: check_state::tests::simulated(task.as_ref(), action),
            action: action.into(),
            actor: actor.into(),
            session: session.map(str::to_string),
            project: "p".into(),
            number,
            payload,
            missing_commits: HashSet::new(),
            visual_files: Vec::new(),
            cwd: Some("/repo".into()),
           
            now: 1,
        })
    }

    fn agent(store: &Store, session: &str, action: &str, number: Option<i64>, payload: Value) -> Result<Outcome, TaskError> {
        ask(store, "agent", Some(session), action, number, payload)
    }

    fn owner(store: &Store, action: &str, number: i64, payload: Value) -> Result<Outcome, TaskError> {
        ask(store, "owner", None, action, Some(number), payload)
    }

    fn refused(result: Result<Outcome, TaskError>) -> String {
        match result {
            Err(TaskError::Refused(message)) => message,
            Err(TaskError::Failed(message)) => panic!("failed, not refused: {message}"),
            Ok(outcome) => panic!("accepted: {}", outcome.summary),
        }
    }

    /// The user sends a message in a chat.
    fn owner_says(store: &Store, session: &str, text: &str) {
        let count: i64 = store.connection().query_row("SELECT COUNT(*) FROM message", [], |row| row.get(0)).unwrap();
        let id = format!("m{count}");
        store.open_message(session, &id, "user", &format!("2026-01-01T00:{:02}:{:02}Z", count / 60, count % 60)).unwrap();
        store.grow_message(session, &id, text).unwrap();
    }

    fn draft(kind: &str) -> Value {
        let plan = types::example(kind).unwrap()["create"]["plan"].clone();
        json!({"type": kind, "title": "T", "why": "W", "plan": plan})
    }

    /// A task with checks, as an agent creates one now.
    fn create_checked(store: &Store, session: &str, kind: &str) -> i64 {
        owner_says(store, session, "@task do it");
        let plan = types::example(kind).unwrap()["create"]["plan"].clone();
        agent(store, session, "create", None, json!({"type": kind, "title": "T", "why": "W", "plan": plan}))
            .unwrap()
            .task
            .number
    }

    /// A task made before checks: its plan has none and it has no check state, so
    /// it keeps the old rules (an entry per item at check and done).
    fn create(store: &Store, session: &str, kind: &str) -> i64 {
        let number = create_checked(store, session, kind);
        let mut task = get(store.connection(), "p", number).unwrap().unwrap();
        task.plan = without_checks(&task.plan);
        task.check_state = None;
        save(store.connection(), &task).unwrap();
        number
    }

    fn without_checks(plan: &Value) -> Value {
        let mut plan = plan.clone();
        if let Some(row) = plan.as_object_mut() {
            row.remove("checks");
            for value in row.values_mut() {
                for item in value.as_array_mut().into_iter().flatten() {
                    if let Some(item) = item.as_object_mut() {
                        item.remove("checks");
                    }
                }
            }
        }
        plan
    }

    /// The done payload of a task made before checks: every item's entry.
    fn done_payload(kind: &str) -> Value {
        let mut done = types::example(kind).unwrap()["done"].clone();
        done["result"] = types::examples(kind).1;
        if done.get("commits").is_some() {
            done["commits"] = json!(["abcdef1"]);
        }
        done
    }

    #[test]
    fn numbers_count_from_one_per_project_and_every_change_is_an_event() {
        let (_d, store) = store();
        assert_eq!(create(&store, "s1", "chore"), 1);
        assert_eq!(create(&store, "s1", "chore"), 2);
        agent(&store, "s1", "start", Some(1), json!({})).unwrap();
        agent(&store, "s1", "done", Some(1), done_payload("chore")).unwrap();
        let kinds: Vec<String> = events(store.connection(), "p", 1).unwrap().iter().map(|e| e["kind"].as_str().unwrap().to_string()).collect();
        assert_eq!(kinds, vec!["created", "started", "done"]);
        let task = get(store.connection(), "p", 1).unwrap().unwrap();
        assert_eq!(task.status, "done");
        assert_eq!(task.result.as_ref().unwrap()["summary"], done_payload("chore")["summary"]);
        assert_eq!(task.result.as_ref().unwrap()["steps"][0]["id"], "deps");
    }

    #[test]
    fn a_session_holds_one_task_in_progress() {
        let (_d, store) = store();
        let one = create(&store, "s1", "chore");
        let two = create(&store, "s1", "chore");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        let message = refused(agent(&store, "s1", "start", Some(two), json!({})));
        assert!(message.contains("already has #1 in progress"), "{message}");
        agent(&store, "s1", "block", Some(one), json!({"cause": "c", "needed_to_resume": "n"})).unwrap();
        agent(&store, "s1", "start", Some(two), json!({})).unwrap();
        let message = refused(agent(&store, "s1", "unblock", Some(one), json!({})));
        assert!(message.contains("already has #2 in progress"), "{message}");
        // Another session is not limited by this one.
        let three = create(&store, "s2", "chore");
        agent(&store, "s2", "start", Some(three), json!({})).unwrap();
    }

    #[test]
    fn transitions_are_checked() {
        let (_d, store) = store();
        let one = create(&store, "s1", "chore");
        assert!(refused(agent(&store, "s1", "done", Some(one), done_payload("chore"))).contains("#1 is todo; done needs a task that is in_progress"));
        assert!(refused(agent(&store, "s1", "block", Some(one), json!({"cause": "c", "needed_to_resume": "n"}))).contains("block needs"));
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        assert_eq!(refused(agent(&store, "s1", "block", Some(one), json!({"cause": "c"}))),
            "needed_to_resume is required: what has to happen before work can resume (--needs)");
        assert!(refused(agent(&store, "s2", "start", Some(one), json!({}))).contains("is assigned to session s1"));
        assert!(refused(owner(&store, "approve", one, json!({}))).contains("approve needs a task that is review"));
        assert!(refused(agent(&store, "s1", "approve", Some(one), json!({}))).contains("not an agent action"));
        assert!(refused(owner(&store, "start", one, json!({}))).contains("not an owner action"));
        agent(&store, "s1", "cancel", Some(one), json!({"reason": "r"})).unwrap();
        assert!(refused(agent(&store, "s1", "cancel", Some(one), json!({"reason": "r"}))).contains("cancel needs"));
        let two = create(&store, "s1", "chore");
        agent(&store, "s1", "start", Some(two), json!({})).unwrap();
        agent(&store, "s1", "done", Some(two), done_payload("chore")).unwrap();
        assert!(refused(owner(&store, "cancel", two, json!({"reason": "r"}))).contains("#2 is done"));
    }

    #[test]
    fn code_types_need_commits_that_exist() {
        let (_d, store) = store();
        let one = create(&store, "s1", "feature");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        let mut done = done_payload("feature");
        done.as_object_mut().unwrap().remove("commits");
        assert!(refused(agent(&store, "s1", "done", Some(one), done.clone())).starts_with("commits is required for a feature task"));
        done["commits"] = json!(["xyz"]);
        assert!(refused(agent(&store, "s1", "done", Some(one), done.clone())).contains("is not a commit SHA"));
        let mut request = Request { types: Default::default(), approval_off: false, merge: None,
            check_results: None,
            action: "done".into(), actor: "agent".into(), session: Some("s1".into()), project: "p".into(),
            number: Some(one), payload: done_payload("feature"), missing_commits: HashSet::from(["abcdef1".to_string()]),
            cwd: Some("/repo".into()), visual_files: Vec::new(), now: 2,
        };
        assert!(refused(apply(&store, &request)).contains("\"abcdef1\" is not a commit in the session's repository (/repo)"));
        request.missing_commits.clear();
        let outcome = apply(&store, &request).unwrap();
        assert_eq!(outcome.task.status, "done");
        assert!(outcome.task.unmet_criteria, "the example misses one criterion");
        assert!(outcome.summary.contains("done with unmet criteria"));
    }

    #[test]
    fn a_feature_or_bug_whose_commits_change_visual_files_needs_screenshots() {
        let (_d, store) = store();
        let shot = |c: char| json!(format!("{}{}.png", types::SERVED, c.to_string().repeat(64)));
        for (index, kind) in ["feature", "bug"].iter().enumerate() {
            let session = format!("n{index}");
            let one = create(&store, &session, kind);
            agent(&store, &session, "start", Some(one), json!({})).unwrap();
            let mut request = Request { types: Default::default(), approval_off: false, merge: None,
                check_results: None,
                action: "done".into(), actor: "agent".into(), session: Some(session.clone()), project: "p".into(),
                number: Some(one), payload: done_payload(kind), missing_commits: HashSet::new(),
                cwd: Some("/repo".into()), visual_files: vec!["src/card.tsx".into(), "shaders/sky.wgsl".into()],
                now: 2,
            };
            let error = refused(apply(&store, &request));
            assert!(error.contains("the commits change visual files (src/card.tsx, shaders/sky.wgsl)"), "{error}");
            assert!(error.contains("\"screens\""), "{error}");
            assert!(error.contains("ui_change, ui_feature, ui_bug, render_change, render_feature, render_bug"), "{error}");
            // Screenshots are checked against the image rule.
            request.payload["result"]["screens"] = json!([{"name": "Card", "before": shot('a'), "after": shot('a')}]);
            assert!(refused(apply(&store, &request)).contains("same image"), "{kind}");
            request.payload["result"]["screens"] = json!([{"name": "Card", "after": shot('b')}]);
            let outcome = apply(&store, &request).unwrap();
            assert_eq!(outcome.task.status, "done", "{kind}");
            assert_eq!(outcome.task.result.as_ref().unwrap()["screens"][0]["name"], "Card");
        }
        // Without visual files, no screenshots are needed.
        let two = create(&store, "n9", "bug");
        agent(&store, "n9", "start", Some(two), json!({})).unwrap();
        agent(&store, "n9", "done", Some(two), done_payload("bug")).unwrap();
    }

    #[test]
    fn review_types_go_to_review_and_the_owner_decides() {
        let (_d, store) = store();
        let one = create(&store, "s1", "plan");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        let outcome = agent(&store, "s1", "done", Some(one), done_payload("plan")).unwrap();
        assert_eq!(outcome.task.status, "review");
        let first = to_json(&store, &outcome.task)["review"].clone();
        assert_eq!(first["approved"], false);
        assert_eq!(refused(owner(&store, "reopen", one, json!({}))), "note is required: what needs to change");
        let outcome = owner(&store, "reopen", one, json!({"note": "more detail"})).unwrap();
        assert_eq!(outcome.task.status, "in_progress");
        let second = agent(&store, "s1", "done", Some(one), done_payload("plan")).unwrap();
        let submitted = to_json(&store, &second.task)["review"].clone();
        assert_ne!(submitted["submission"], first["submission"]);
        let outcome = owner(&store, "approve", one, json!({})).unwrap();
        let approved = to_json(&store, &outcome.task)["review"].clone();
        assert_eq!(approved["submission"], submitted["submission"]);
        assert_eq!(approved["approved"], true);
        assert_eq!(outcome.task.status, "done");
        assert!(outcome.task.finished_at.is_some());
    }

    /// An approval never brings up merging or names a base branch, in any
    /// chat and whatever git says: merging is the user's own call (`@merge`),
    /// and a guessed base such as `main` can be the wrong one.
    #[test]
    fn an_approval_never_talks_about_merging() {
        let (_d, store) = store();
        let one = create(&store, "s1", "plan");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        agent(&store, "s1", "done", Some(one), done_payload("plan")).unwrap();
        let task = owner(&store, "approve", one, json!({})).unwrap().task;
        let said = [owner_prompt("approve", &task, "").unwrap(), workflow_approval(&task)];
        for text in said {
            let lower = text.to_lowercase();
            assert!(
                !lower.contains("merge") && !lower.contains("main") && !lower.contains("branch"),
                "an approval talks about merging: {text}"
            );
        }
    }

    #[test]
    fn the_owners_approve_reopen_and_plan_answers_are_told_to_the_holding_chat() {
        let (_d, store) = store();
        let one = create(&store, "s1", "plan");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        let done = agent(&store, "s1", "done", Some(one), done_payload("plan")).unwrap();
        assert_eq!(told_chat("agent", "done", &done.task), None, "only the user's answers are told");

        let reopened = owner(&store, "reopen", one, json!({"note": "more detail"})).unwrap();
        assert_eq!(told_chat("owner", "reopen", &reopened.task), Some("s1"));
        assert_eq!(
            owner_prompt("reopen", &reopened.task, "more detail").unwrap(),
            "Owner reopened task #1 \"T\": more detail. Continue the work and run done again."
        );
        assert_eq!(
            owner_prompt("reopen", &reopened.task, "  ").unwrap(),
            "Owner reopened task #1 \"T\". Continue the work and run done again."
        );
        let mut waiting = reopened.task.clone();
        waiting.status = "todo".into();
        assert_eq!(
            owner_prompt("reopen", &waiting, "Fix it!").unwrap(),
            "Owner reopened task #1 \"T\": Fix it! Start it again with `atelier task start 1`, continue the work and run done again."
        );

        let plan = types::example("plan").unwrap()["create"]["plan"].clone();
        let mut changed = plan.clone();
        changed["scope"] = json!("Server only");
        agent(&store, "s1", "amend", Some(one), json!({"plan": changed})).unwrap();
        let undone = owner(&store, "undo_amend", one, json!({})).unwrap();
        assert_eq!(told_chat("owner", "undo_amend", &undone.task), Some("s1"));
        assert_eq!(
            owner_prompt("undo_amend", &undone.task, "").unwrap(),
            "Owner undid the plan change for task #1 \"T\": continue with the plan as it was before."
        );

        agent(&store, "s1", "done", Some(one), done_payload("plan")).unwrap();
        let task = owner(&store, "approve", one, json!({})).unwrap().task;
        assert_eq!(told_chat("owner", "approve", &task), Some("s1"));
        assert_eq!(owner_prompt("approve", &task, "").unwrap(), "Owner approved task #1 \"T\".");

        // Nothing for the other owner actions, nor for a task no chat holds.
        assert_eq!(owner_prompt("cancel", &task, ""), None);
        assert_eq!(told_chat("owner", "release", &task), None);
        let mut unassigned = task.clone();
        unassigned.session_id = None;
        assert_eq!(told_chat("owner", "approve", &unassigned), None);
    }

    #[test]
    fn an_amend_applies_at_once_and_done_uses_the_new_plan() {
        let (_d, store) = store();
        let one = create(&store, "s1", "general");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        let plan = json!({"outcome": "o", "done_when": [{"id": "posted", "text": "t"}, {"id": "shared", "text": "u"}]});
        assert!(refused(owner(&store, "undo_amend", one, json!({}))).contains("no plan change to undo"));
        assert!(refused(owner(&store, "undo_amend", 99, json!({}))).contains("no task #99"));
        let amended = agent(&store, "s1", "amend", Some(one), json!({"plan": plan})).unwrap();
        assert_eq!((amended.task.plan.clone(), amended.task.pending_amend.clone()), (plan.clone(), None));
        let message = refused(agent(&store, "s1", "done", Some(one), done_payload("general")));
        assert!(message.starts_with("result.done_when does not cover plan id \"shared\": every plan id needs exactly one entry"), "{message}");
        assert!(message.ends_with("Still open: \"shared\""), "{message}");
        assert!(refused(agent(&store, "s1", "amend", Some(one), json!({"plan": {"outcome": "o"}}))).contains("done_when is required"));
    }

    #[test]
    fn take_moves_a_task_and_an_in_progress_one_becomes_todo() {
        let (_d, store) = store();
        let one = create(&store, "s1", "chore");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        let outcome = agent(&store, "s2", "take", Some(one), json!({})).unwrap();
        assert_eq!(outcome.task.status, "todo");
        assert_eq!(outcome.task.session_id.as_deref(), Some("s2"));
        assert!(refused(agent(&store, "s1", "done", Some(one), done_payload("chore"))).contains("assigned to session s2"));
        let outcome = owner(&store, "release", one, json!({})).unwrap();
        assert_eq!(outcome.task.session_id, None);
        assert!(refused(agent(&store, "s1", "start", Some(one), json!({}))).contains("is unassigned"));
    }

    #[test]
    fn deleting_a_session_unassigns_its_open_tasks() {
        let (_d, mut store) = store();
        let one = create(&store, "s1", "chore");
        let two = create(&store, "s1", "chore");
        agent(&store, "s1", "cancel", Some(two), json!({"reason": "r"})).unwrap();
        let mut waiting = get(store.connection(), "p", one).unwrap().unwrap();
        waiting.merge_permission = Some(MergePermission::request(MergeScope {
            branch: "main".into(), checkout: "/repo".into(), source: "work".into(),
            folder: "/repo/work".into(), commits: vec!["abcdef0".into()],
        }));
        save(store.connection(), &waiting).unwrap();
        store.delete_session("s1").unwrap();
        let released = get(store.connection(), "p", one).unwrap().unwrap();
        assert_eq!(released.session_id, None);
        assert!(released.merge_permission.is_none());
        assert_eq!(get(store.connection(), "p", two).unwrap().unwrap().session_id.as_deref(), Some("s1"));
        let last = events(store.connection(), "p", one).unwrap().pop().unwrap();
        assert_eq!(last["kind"], "released");
    }

    #[test]
    fn create_checks_its_fields() {
        let (_d, store) = store();
        assert!(refused(agent(&store, "s1", "create", None, json!({"type": "epic", "title": "t", "why": "w", "plan": {}}))).contains("\"epic\" is not a task type"));
        assert!(refused(agent(&store, "s1", "create", None, json!({"type": "chore", "title": "x".repeat(121), "why": "w", "plan": {}}))).contains("title is 121 characters"));
        assert!(refused(agent(&store, "s1", "create", None, json!({"type": "chore", "title": "t", "why": "a\nb", "plan": {}}))).contains("why must be one line"));
        assert!(refused(agent(&store, "s1", "create", None, json!({"type": "chore", "title": "t", "why": "w"}))).starts_with("plan is required"));
        let mut plan = draft("chore")["plan"].clone();
        let id = plan["steps"][0]["id"].as_str().unwrap().to_string();
        plan["steps"][0].as_object_mut().unwrap().remove("text");
        assert_eq!(refused(agent(&store, "s1", "create", None, json!({"type": "chore", "title": "t", "why": "w", "plan": plan}))),
            format!("plan.steps[0] (id \"{id}\"): text is required (text)"));
    }

    #[test]
    fn an_agent_creates_a_task_only_when_the_owners_latest_message_says_task() {
        let (_d, store) = store();
        let message = refused(agent(&store, "s1", "create", None, draft("chore")));
        assert!(message.contains("atelier task propose") && message.contains("@task"), "{message}");
        owner_says(&store, "s1", "please fix the login, it loops");
        assert!(refused(agent(&store, "s1", "create", None, draft("chore"))).contains("atelier task propose"));
        owner_says(&store, "s1", "write `@task` in code, it is not a request");
        assert!(refused(agent(&store, "s1", "create", None, draft("chore"))).contains("atelier task propose"));
        owner_says(&store, "s1", "@task fix the login loop");
        agent(&store, "s1", "create", None, draft("chore")).unwrap();
        // Only the latest message counts, and only in this chat.
        assert!(refused(agent(&store, "s2", "create", None, draft("chore"))).contains("atelier task propose"));
        owner_says(&store, "s1", "thanks, now the other thing");
        assert!(refused(agent(&store, "s1", "create", None, draft("chore"))).contains("atelier task propose"));
        // What Atelier added after the user's words is not the user asking.
        owner_says(&store, "s1", &format!("hello{}", crate::workbench::metadata::added_by_atelier(
            crate::workbench::metadata::REFERENCES, "@task — The user asks you to create a task")));
        assert!(refused(agent(&store, "s1", "create", None, draft("chore"))).contains("atelier task propose"));
    }

    #[test]
    fn a_proposal_made_before_checks_still_becomes_a_task_under_the_old_rules() {
        let (_d, store) = store();
        propose(&store, "p", "s1", &draft("chore"), None, 1, &Default::default()).unwrap();
        // As stored before checks: the plan has none.
        let old = without_checks(&draft("chore")["plan"]);
        assert!(!checks::is_checked(&old));
        store.connection().execute("UPDATE task_proposal SET plan = ?1 WHERE id = 1", [old.to_string()]).unwrap();
        let (_, task, _) = answer_proposal(&store, "p", 1, "create", None, 2).unwrap();
        let task = task.unwrap();
        assert!(task.check_state.is_none(), "nothing is locked for a plan without checks");
        assert_eq!(to_json(&store, &task)["checked"], false);
        // It starts without a red run and takes an entry per item.
        agent(&store, "s1", "start", Some(task.number), json!({})).unwrap();
        check(&store, "s1", task.number, "deps", json!({"done": true, "output": "ok"})).unwrap();
        agent(&store, "s1", "done", Some(task.number), done_payload("chore")).unwrap();
        assert_eq!(get(store.connection(), "p", task.number).unwrap().unwrap().status, "done");
    }

    #[test]
    fn a_proposal_waits_for_the_owner_and_create_makes_it_a_task_in_that_chat() {
        let (_d, store) = store();
        assert!(refused_proposal(propose(&store, "p", "s1", &json!({"type": "epic"}), None, 1, &Default::default())).contains("not a task type"));
        let (proposal, summary) = propose(&store, "p", "s1", &draft("feature"), None, 1, &Default::default()).unwrap();
        assert_eq!((proposal.id, proposal.status.as_str()), (1, "pending"));
        assert!(summary.contains("Stop here"), "{summary}");
        assert!(list(store.connection(), Some("p"), None).unwrap().is_empty(), "a proposal is not a task");
        let block = proposal_widget(&proposal_json(&proposal)).unwrap();
        assert_eq!(super::super::media::widget_specs(&block)[0]["proposal"]["id"], 1);

        let (answered, task, _) = answer_proposal(&store, "p", 1, "create", None, 2).unwrap();
        let task = task.unwrap();
        assert_eq!((task.number, task.status.as_str(), task.session_id.as_deref()), (1, "todo", Some("s1")));
        assert_eq!((answered.status.as_str(), answered.task_number), ("created", Some(1)));
        assert!(answer_prompt(&answered).starts_with("Owner chose Create task for proposal \"T\": task #1 created"));
        assert_eq!(events(store.connection(), "p", 1).unwrap()[0]["actor"], "owner");
        assert!(refused_proposal(answer_proposal(&store, "p", 1, "cancel", None, 3)).contains("already answered"));
        // The new task is the chat's like any other.
        agent(&store, "s1", "start", Some(1), json!({})).unwrap();
    }

    /// Check results for `draft`'s plan, worked out in `folder` as the routes do.
    fn check_results_in(folder: &std::path::Path, payload: &Value) -> checks::CheckResults {
        checks::draft_check_results(folder, payload["type"].as_str().unwrap(), &payload["plan"], &["Cargo.toml".to_string()])
    }

    #[test]
    fn a_new_task_needs_checks_and_their_files_and_approval_hashes_them() {
        let (_d, store) = store();
        owner_says(&store, "s1", "@task do it");
        let old_style = json!({"type": "feature", "title": "T", "why": "W", "plan": without_checks(&draft("feature")["plan"])});
        let message = refused(agent(&store, "s1", "create", None, old_style));
        for id in ["export", "images"] {
            assert!(message.contains(&format!("\n- plan.criteria[] (id \"{id}\") has no checks")), "{message}");
        }
        let message = refused(agent(&store, "s1", "create", None, json!({"type": "bug", "title": "T", "why": "W",
            "plan": without_checks(&draft("bug")["plan"])})));
        assert!(message.starts_with("plan.checks has no checks"), "{message}");

        let folder = tempfile::tempdir().unwrap();
        let payload = draft("feature");
        let mut request = Request { types: Default::default(),
            action: "create".into(), actor: "agent".into(), session: Some("s1".into()), project: "p".into(),
            payload: payload.clone(), check_results: Some(check_results_in(folder.path(), &payload)), now: 1, ..Default::default()
        };
        let message = refused(apply(&store, &request));
        assert!(message.starts_with("check files are missing from the chat's folder: tests/export.rs, tests/images.rs"), "{message}");
        std::fs::create_dir(folder.path().join("tests")).unwrap();
        for name in ["export", "images"] {
            std::fs::write(folder.path().join(format!("tests/{name}.rs")), format!("#[test] fn {name}() {{ assert_eq!(2, 1 + 1); }}")).unwrap();
        }
        std::fs::write(folder.path().join("Cargo.toml"), "[package]").unwrap();
        request.check_results = Some(check_results_in(folder.path(), &payload));
        let task = apply(&store, &request).unwrap().task;
        let check_state = task.check_state.clone().unwrap();
        assert_eq!(check_state["hashes"]["files"]["tests/export.rs"].as_str().unwrap().len(), 64);
        assert_eq!(check_state["hashes"]["files"]["Cargo.toml"].as_str().unwrap().len(), 64);
        assert_eq!(check_state["hashes"]["harness"], json!(["Cargo.toml"]));
        let shown = to_json(&store, &task);
        assert_eq!((shown["checked"].clone(), shown["checkRuns"].clone(), shown["checkFlags"].clone()), (json!(true), json!({}), json!([])));
        // A task made before checks is not checked.
        let old = create(&store, "s2", "feature");
        assert_eq!(to_json(&store, &get(store.connection(), "p", old).unwrap().unwrap())["checked"], false);
    }

    // The hashes are most of a task's stored size and only running a check
    // reads them; the list every open project asks for leaves them out.
    #[test]
    fn the_task_list_leaves_out_the_check_hashes_and_a_task_read_whole_has_them() {
        let (_d, store) = store();
        let number = create(&store, "s1", "feature");
        let mut task = get(store.connection(), "p", number).unwrap().unwrap();
        let hashes = json!({"files": {"tests/export.rs": "ab".repeat(32)}, "harness": ["Cargo.toml"]});
        task.check_state = Some(json!({"hashes": hashes, "runs": {}, "flags": [], "met": {"export": true}}));
        save(store.connection(), &task).unwrap();

        let stored: String = store.connection()
            .query_row("SELECT check_state FROM task WHERE number = ?1", [number], |row| row.get(0)).unwrap();
        assert!(!stored.contains("tests/export.rs"), "{stored}");
        let listed = list(store.connection(), Some("p"), None).unwrap().remove(0);
        assert!(listed.check_state.as_ref().unwrap().get("hashes").is_none());
        assert_eq!(listed.check_state.as_ref().unwrap()["met"], json!({"export": true}));
        assert_eq!(get(store.connection(), "p", number).unwrap().unwrap().check_state.unwrap()["hashes"], hashes);

        // A row read by the list and saved again keeps the hashes it had.
        save(store.connection(), &listed).unwrap();
        assert_eq!(get(store.connection(), "p", number).unwrap().unwrap().check_state.unwrap()["hashes"], hashes);
    }

    #[test]
    fn hashes_kept_inside_the_check_state_move_to_their_own_column_on_open() {
        let (_d, store) = store();
        let number = create(&store, "s1", "feature");
        let hashes = json!({"files": {"a.rs": "cd".repeat(32)}, "harness": []});
        store.connection().execute(
            "UPDATE task SET check_hashes = NULL, check_state = ?1 WHERE number = ?2",
            rusqlite::params![json!({"hashes": hashes, "runs": {}}).to_string(), number],
        ).unwrap();
        ensure_schema(store.connection()).unwrap();
        let listed = list(store.connection(), Some("p"), None).unwrap().remove(0);
        assert_eq!(listed.check_state.unwrap(), json!({"runs": {}}));
        assert_eq!(get(store.connection(), "p", number).unwrap().unwrap().check_state.unwrap()["hashes"], hashes);
    }

    #[test]
    fn a_proposal_carries_the_weak_check_lint_to_the_owner_and_the_task_keeps_it() {
        let (_d, store) = store();
        let folder = tempfile::tempdir().unwrap();
        let mut payload = draft("feature");
        payload["plan"]["criteria"][0]["checks"][0]["command"] = json!("true");
        payload["plan"]["criteria"][1]["checks"][0]["files"] = json!([]);
        payload["plan"]["criteria"][0]["checks"][0]["files"] = json!([]);
        let check_results = check_results_in(folder.path(), &payload);
        let (proposal, _) = propose(&store, "p", "s1", &payload, Some(&check_results), 1, &Default::default()).unwrap();
        let flags = proposal_json(&proposal)["checkFlags"].clone();
        assert_eq!(flags[0]["kind"], "weak");
        assert_eq!((flags[0]["item"].clone(), flags[0]["check"].clone()), (json!("export"), json!("export-works")));
        assert!(flags[0]["text"].as_str().unwrap().contains("always passes"), "{flags}");
        // Missing check files are refused at propose too.
        let mut missing = draft("feature");
        missing["plan"]["criteria"][1]["checks"][0]["files"] = json!([]);
        let message = refused_proposal(propose(&store, "p", "s1", &missing, Some(&check_results_in(folder.path(), &missing)), 1, &Default::default()));
        assert!(message.contains("tests/export.rs"), "{message}");
        let (_, task, _) = answer_proposal(&store, "p", 1, "create", Some(&check_results_in(folder.path(), &payload)), 2).unwrap();
        let task = task.unwrap();
        assert_eq!(to_json(&store, &task)["checkFlags"], flags);
    }

    #[test]
    fn just_do_it_and_cancel_discard_a_proposal() {
        let (_d, store) = store();
        propose(&store, "p", "s1", &draft("chore"), None, 1, &Default::default()).unwrap();
        propose(&store, "p", "s2", &draft("chore"), None, 1, &Default::default()).unwrap();
        assert!(refused_proposal(answer_proposal(&store, "p", 1, "maybe", None, 2)).contains("choice must be one of"));
        let (one, task, _) = answer_proposal(&store, "p", 1, "just_do_it", None, 2).unwrap();
        assert!(task.is_none());
        assert_eq!(answer_prompt(&one), "Owner chose Work without a task for proposal \"T\": do the work without a task.");
        let (two, task, _) = answer_proposal(&store, "p", 2, "cancel", None, 2).unwrap();
        assert!(task.is_none());
        assert_eq!(answer_prompt(&two), "Owner chose Cancel for proposal \"T\": don't do this work.");
        assert!(list(store.connection(), Some("p"), None).unwrap().is_empty());
        assert!(pending_proposals(store.connection(), "s1").unwrap().is_empty());
        assert!(refused_proposal(answer_proposal(&store, "p", 9, "create", None, 2)).contains("no proposal 9"));
    }

    #[test]
    fn a_new_proposal_replaces_the_chats_pending_one() {
        let (_d, store) = store();
        propose(&store, "p", "s1", &draft("chore"), None, 1, &Default::default()).unwrap();
        propose(&store, "p", "s2", &draft("chore"), None, 1, &Default::default()).unwrap();
        let (newer, _) = propose(&store, "p", "s1", &draft("chore"), None, 2, &Default::default()).unwrap();
        let older = get_proposal(store.connection(), "p", 1).unwrap().unwrap();
        assert_eq!((older.status.as_str(), older.decided_at), ("superseded", Some(2)), "the chat's earlier proposal was not replaced");
        let waiting: Vec<i64> = pending_proposals(store.connection(), "s1").unwrap().iter().map(|p| p.id).collect();
        assert_eq!(waiting, [newer.id], "only the newest proposal waits");
        assert_eq!(get_proposal(store.connection(), "p", 2).unwrap().unwrap().status, "pending", "another chat's proposal is left alone");
        assert!(refused_proposal(answer_proposal(&store, "p", 1, "create", None, 3)).contains("already answered"));
    }

    #[test]
    fn a_reconnected_chat_is_told_its_open_tasks_and_pending_proposals() {
        let (_d, store) = store();
        assert_eq!(open_section(store.connection(), "s1").unwrap(), "");
        let one = create(&store, "s1", "chore");
        let two = create(&store, "s1", "bug");
        let three = create(&store, "s1", "chore");
        create(&store, "s2", "chore");
        agent(&store, "s1", "start", Some(two), json!({})).unwrap();
        agent(&store, "s1", "cancel", Some(three), json!({"reason": "r"})).unwrap();
        propose(&store, "p", "s1", &draft("docs"), None, 1, &Default::default()).unwrap();
        let section = open_section(store.connection(), "s1").unwrap();
        assert_eq!(
            section,
            format!("Your open tasks in this chat:\n#{one} [todo] chore: T\n#{two} [in_progress] bug: T\nproposal [awaiting the user's answer] docs: T")
        );
        let guidance = crate::workbench::session_policy::with_open_tasks("RULES".into(), &section);
        assert!(guidance.starts_with("RULES\n\nYour open tasks in this chat:"), "{guidance}");
        assert_eq!(crate::workbench::session_policy::with_open_tasks("RULES".into(), ""), "RULES");
    }

    fn check(store: &Store, session: &str, number: i64, item: &str, entry: Value) -> Result<Outcome, TaskError> {
        agent(store, session, "check", Some(number), json!({"item": item, "entry": entry}))
    }

    fn checks_of(store: &Store, number: i64) -> Option<Value> {
        get(store.connection(), "p", number).unwrap().unwrap().checks
    }

    #[test]
    fn check_records_one_item_and_a_rerun_replaces_it() {
        let (_d, store) = store();
        let one = create(&store, "s1", "feature");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        let outcome = check(&store, "s1", one, "images", json!({"met": true, "evidence": "e2e images.spec.ts"})).unwrap();
        assert_eq!(outcome.summary, "#1: \"images\" is met. 1 of 2 recorded; still open: \"export\".");
        assert_eq!(outcome.task.status, "in_progress");
        assert!(outcome.task.result.is_none(), "a check is not a result");
        let outcome = check(&store, "s1", one, "export", json!({"id": "export", "met": false, "evidence": "no button yet", "reason": "Menu is being redrawn"})).unwrap();
        assert!(outcome.summary.contains("\"export\" is not met (Menu is being redrawn). All 2 items are recorded; finish with `atelier task done 1`"), "{}", outcome.summary);
        // Kept in plan order, whatever order they were checked in.
        let ids: Vec<String> = checks_of(&store, one).unwrap()["criteria"].as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(ids, ["export", "images"]);
        // Running it again replaces the entry.
        check(&store, "s1", one, "export", json!({"met": true, "evidence": "chat-export.spec.ts"})).unwrap();
        let checks = checks_of(&store, one).unwrap();
        assert_eq!(checks["criteria"].as_array().unwrap().len(), 2);
        assert_eq!(checks["criteria"][0], json!({"id": "export", "met": true, "evidence": "chat-export.spec.ts"}));
        // Each check is in the history, and the HTTP shape carries the checks.
        let history = events(store.connection(), "p", one).unwrap();
        let checked: Vec<&Value> = history.iter().filter(|e| e["kind"] == "checked").collect();
        assert_eq!(checked.len(), 3);
        assert_eq!(checked[1]["payload"]["item"], "export");
        assert_eq!(checked[1]["payload"]["met"], false);
        assert_eq!(checked[1]["payload"]["reason"], "Menu is being redrawn");
        let shown = to_json(&store, &get(store.connection(), "p", one).unwrap().unwrap());
        assert_eq!(shown["checks"]["criteria"][1]["id"], "images");
        let block = widget("check", &shown, &outcome_detail(&history[history.len() - 1]["payload"])).unwrap();
        let spec = &super::super::media::widget_specs(&block)[0];
        assert_eq!(spec["event"], "check");
        // The card names the item it checked, without carrying the entry again.
        assert_eq!(spec["detail"], json!({"item": "export", "met": true}));
    }

    #[test]
    fn check_uses_the_types_own_entry_checks() {
        let (_d, store) = store();
        let one = create(&store, "s1", "feature");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        assert_eq!(refused(check(&store, "s1", one, "images", json!({"met": false, "evidence": "e"}))),
            "criteria entry (id \"images\"): reason is required because met is false");
        assert_eq!(refused(check(&store, "s1", one, "nope", json!({"met": true, "evidence": "e"}))),
            "\"nope\" is not an item in the plan (plan criteria ids: export, images)");
        assert!(refused(check(&store, "s1", one, "images", json!({"met": true, "evidence": "e", "extra": 1}))).contains("extra is not a field here"));
        assert!(refused(check(&store, "s1", one, "images", json!({"id": "export", "met": true, "evidence": "e"}))).contains("the command names \"images\""));
        assert!(refused(check(&store, "s1", one, "images", json!(null))).starts_with("entry is required"));
        assert!(checks_of(&store, one).is_none(), "nothing is written on refusal");
    }

    #[test]
    fn check_works_for_every_type_with_plan_items() {
        let (_d, store) = store();
        for (index, kind) in types::TYPES.iter().enumerate() {
            let session = format!("s{index}");
            let number = create(&store, &session, kind.name);
            agent(&store, &session, "start", Some(number), json!({})).unwrap();
            let example = types::example(kind.name).unwrap();
            match types::item_lists(kind.name) {
                Some((_, key)) => {
                    let mut entry = types::examples(kind.name).1[key][0].clone();
                    if types::is_visual(kind.name) {
                        entry["before"] = json!(format!("{}{}.png", types::SERVED, "a".repeat(64)));
                        entry["after"] = json!(format!("{}{}.png", types::SERVED, "b".repeat(64)));
                        if entry.get("reference").is_some() {
                            entry["reference"] = json!(format!("{}{}.png", types::SERVED, "c".repeat(64)));
                        }
                    }
                    let id = entry["id"].as_str().unwrap().to_string();
                    assert_eq!(example["check"]["command"], format!("atelier task check N {id}"), "{}", kind.name);
                    check(&store, &session, number, &id, entry).unwrap_or_else(|e| panic!("{}: {}", kind.name, e.message()));
                    assert_eq!(checks_of(&store, number).unwrap()[key][0]["id"], json!(id), "{}", kind.name);
                }
                None => {
                    let message = refused(check(&store, &session, number, "x", json!({})));
                    assert!(message.contains("has no plan items to check"), "{}: {message}", kind.name);
                }
            }
        }
    }

    #[test]
    fn ui_change_checks_need_stored_images() {
        let (_d, store) = store();
        let one = create(&store, "s1", "ui_change");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        let message = refused(check(&store, "s1", one, "settings", json!({"before": "a.png", "after": "b.png"})));
        for side in ["before", "after"] {
            assert!(message.contains(&format!("\n- screens entry (id \"settings\"): {side} must be a path to a PNG")), "{message}");
        }
    }

    #[test]
    fn optimization_checks_work_out_met_from_the_target() {
        let (_d, store) = store();
        let one = create(&store, "s1", "optimization");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        assert_eq!(refused(check(&store, "s1", one, "p95", json!({"before": 140, "after": 120, "runs": 50}))),
            "targets entry (id \"p95\"): failure_reason is required because after 120 does not meet target 100");
        let outcome = check(&store, "s1", one, "p95", json!({"before": 140, "after": 120, "runs": 50, "failure_reason": "IO bound"})).unwrap();
        assert!(outcome.summary.contains("not met (IO bound)"), "{}", outcome.summary);
    }

    #[test]
    fn check_is_only_for_the_holding_chat_while_in_progress() {
        let (_d, store) = store();
        let one = create(&store, "s1", "chore");
        let entry = json!({"done": true, "output": "ok"});
        assert_eq!(refused(check(&store, "s1", one, "deps", entry.clone())), "#1 is todo; check needs a task that is in_progress");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        assert!(refused(check(&store, "s2", one, "deps", entry.clone())).contains("is assigned to session s1"));
        assert!(refused(ask(&store, "owner", None, "check", Some(one), json!({"item": "deps", "entry": entry}))).contains("not an owner action"));
        agent(&store, "s1", "block", Some(one), json!({"cause": "c", "needed_to_resume": "n"})).unwrap();
        assert!(refused(check(&store, "s1", one, "deps", entry.clone())).contains("is blocked; run `atelier task unblock 1`"));
        agent(&store, "s1", "unblock", Some(one), json!({})).unwrap();
        check(&store, "s1", one, "deps", entry.clone()).unwrap();
        agent(&store, "s1", "done", Some(one), json!({"summary": "s", "commits": ["abcdef1"]})).unwrap();
        assert!(refused(check(&store, "s1", one, "deps", entry)).contains("#1 is done; check needs"));
    }

    #[test]
    fn done_merges_checked_items_and_its_own_entries_win() {
        let (_d, store) = store();
        let one = create(&store, "s1", "feature");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        check(&store, "s1", one, "export", json!({"met": false, "evidence": "e", "reason": "later"})).unwrap();
        check(&store, "s1", one, "images", json!({"met": true, "evidence": "linked.spec.ts"})).unwrap();
        // The payload's entry for "export" wins; "images" comes from the check.
        let outcome = agent(&store, "s1", "done", Some(one), json!({"summary": "s", "commits": ["abcdef1"],
            "result": {"criteria": [{"id": "export", "met": true, "evidence": "chat-export.spec.ts"}]}})).unwrap();
        let result = outcome.task.result.unwrap();
        assert_eq!(result["criteria"], json!([
            {"id": "export", "met": true, "evidence": "chat-export.spec.ts"},
            {"id": "images", "met": true, "evidence": "linked.spec.ts"}]));
        assert!(!outcome.task.unmet_criteria);
        assert!(outcome.task.checks.is_none(), "the result holds them now");

        // With every item checked, done needs no result at all; a missed one is a unmet criterion.
        let two = create(&store, "s1", "general");
        agent(&store, "s1", "start", Some(two), json!({})).unwrap();
        check(&store, "s1", two, "posted", json!({"met": false, "evidence": "e", "reason": "site down"})).unwrap();
        let outcome = agent(&store, "s1", "done", Some(two), json!({"summary": "s"})).unwrap();
        assert!(outcome.task.unmet_criteria);
        assert_eq!(outcome.summary, "#2 is done with unmet criteria: posted: site down");
    }

    #[test]
    fn done_is_refused_while_an_item_has_no_entry_and_names_it() {
        let (_d, store) = store();
        let one = create(&store, "s1", "general");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        let plan = json!({"outcome": "o", "done_when": [{"id": "posted", "text": "t"}, {"id": "shared", "text": "u"}, {"id": "linked", "text": "v"}]});
        agent(&store, "s1", "amend", Some(one), json!({"plan": plan})).unwrap();
        check(&store, "s1", one, "shared", json!({"met": true, "evidence": "e"})).unwrap();
        let message = refused(agent(&store, "s1", "done", Some(one), json!({"summary": "s"})));
        assert!(message.contains("does not cover plan ids \"posted\", \"linked\""), "{message}");
        assert!(message.ends_with("Still open: \"posted\", \"linked\""), "{message}");
        assert!(checks_of(&store, one).is_some(), "a refused done keeps the checks");
        // A type with an item list and other fields still needs those.
        let two = create(&store, "s1", "optimization");
        agent(&store, "s1", "block", Some(one), json!({"cause": "c", "needed_to_resume": "n"})).unwrap();
        agent(&store, "s1", "start", Some(two), json!({})).unwrap();
        check(&store, "s1", two, "p95", json!({"before": 140, "after": 90, "runs": 50, "why_faster": "cached"})).unwrap();
        assert_eq!(refused(agent(&store, "s1", "done", Some(two), json!({"summary": "s", "commits": ["abcdef1"]}))),
            "result: method is required (text)");
        agent(&store, "s1", "done", Some(two), json!({"summary": "s", "commits": ["abcdef1"], "result": {"method": "Cached the fold"}})).unwrap();
    }

    #[test]
    fn an_amend_drops_checks_for_removed_items_and_an_undo_brings_them_back() {
        let (_d, store) = store();
        let one = create(&store, "s1", "general");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        check(&store, "s1", one, "posted", json!({"met": true, "evidence": "e"})).unwrap();
        let plan = json!({"outcome": "o", "done_when": [{"id": "posted", "text": "t"}, {"id": "shared", "text": "u"}]});
        agent(&store, "s1", "amend", Some(one), json!({"plan": plan})).unwrap();
        assert_eq!(checks_of(&store, one).unwrap()["done_when"][0]["id"], "posted", "kept");
        let plan = json!({"outcome": "o", "done_when": [{"id": "shared", "text": "u"}]});
        agent(&store, "s1", "amend", Some(one), json!({"plan": plan})).unwrap();
        assert!(checks_of(&store, one).is_none(), "posted is no longer in the plan");
        owner(&store, "undo_amend", one, json!({})).unwrap();
        assert_eq!(checks_of(&store, one).unwrap()["done_when"][0]["id"], "posted", "the undo brings the check back");
        assert!(refused(owner(&store, "undo_amend", one, json!({}))).contains("no plan change to undo"), "only the last change is undone");
        agent(&store, "s1", "amend", Some(one), json!({"plan": plan})).unwrap();
        check(&store, "s1", one, "shared", json!({"met": true, "evidence": "e"})).unwrap();
        let plan = json!({"outcome": "o", "done_when": [{"id": "shared", "text": "u"}, {"id": "new", "text": "w"}]});
        agent(&store, "s1", "amend", Some(one), json!({"plan": plan})).unwrap();
        assert_eq!(checks_of(&store, one).unwrap()["done_when"], json!([{"id": "shared", "met": true, "evidence": "e"}]));
    }

    fn refused_proposal<T>(result: Result<T, TaskError>) -> String {
        match result {
            Err(TaskError::Refused(message)) => message,
            Err(TaskError::Failed(message)) => panic!("failed, not refused: {message}"),
            Ok(_) => panic!("accepted"),
        }
    }

    #[test]
    fn the_task_widget_is_a_valid_block() {
        let (_d, store) = store();
        let one = create(&store, "s1", "chore");
        let task = to_json(&store, &get(store.connection(), "p", one).unwrap().unwrap());
        let block = widget("create", &task, &json!({})).unwrap();
        let specs = super::super::media::widget_specs(&block);
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0]["task"]["number"], 1);
        assert!(specs[0].get("detail").is_none(), "an empty detail is left out");

        // A type a project made draws its card too.
        let mut custom = task.clone();
        custom["type"] = json!("api_change");
        let specs = super::super::media::widget_specs(&widget("create", &custom, &json!({})).unwrap());
        assert_eq!(specs.len(), 1, "a custom type's card is drawn");
        assert!(widget("create", &json!({"projectId": "p", "number": 1, "type": "Not A Type", "title": "t", "status": "todo"}), &json!({})).is_err());
    }

    fn outcome_detail(payload: &Value) -> Value {
        widget_detail(payload)
    }

    #[test]
    fn a_change_says_what_it_recorded_without_the_plans() {
        let (_d, store) = store();
        let one = create(&store, "s1", "general");
        agent(&store, "s1", "start", Some(one), json!({})).unwrap();
        let blocked = agent(&store, "s1", "block", Some(one), json!({"cause": "No key", "needed_to_resume": "A key"})).unwrap();
        assert_eq!(blocked.detail, json!({"cause": "No key", "needed_to_resume": "A key"}));
        agent(&store, "s1", "unblock", Some(one), json!({})).unwrap();
        let before = get(store.connection(), "p", one).unwrap().unwrap().plan;
        let plan = json!({"outcome": "o", "done_when": [{"id": "posted", "text": "t"}]});
        let amended = agent(&store, "s1", "amend", Some(one), json!({"plan": plan})).unwrap();
        assert_eq!(amended.detail, json!({"previous": before}), "the new plan is the task's; the old one is kept for the diff");
        let checked = agent(&store, "s1", "check", Some(one), json!({"item": "posted", "entry": {"met": false, "evidence": "e", "reason": "r"}})).unwrap();
        assert_eq!(checked.detail, json!({"item": "posted", "met": false, "reason": "r"}));
        let done = agent(&store, "s1", "done", Some(one), json!({"summary": "s"})).unwrap();
        assert_eq!(done.detail, json!({"unmet": ["posted: r"]}));
    }

    #[test]
    fn visual_tasks_are_refused_without_two_different_images() {
        let (_d, store) = store();
        let shot = |c: char| json!(format!("{}{}.png", types::SERVED, c.to_string().repeat(64)));
        for (index, kind) in ["ui_change", "ui_bug", "render_change", "render_bug"].iter().enumerate() {
            let session = format!("v{index}");
            let one = create(&store, &session, kind);
            agent(&store, &session, "start", Some(one), json!({})).unwrap();
            let key = types::item_lists(kind).unwrap().1;
            let mut entry = types::example(kind).unwrap()["done"]["result"][key][0].clone();
            let id = entry.as_object_mut().unwrap().remove("id").unwrap();
            let id = id.as_str().unwrap().to_string();
            if entry.get("reference").is_some() {
                entry["reference"] = shot('c');
            }
            // A file that was not uploaded: missing, or not an image.
            entry["before"] = json!("shots/gone.png");
            entry["after"] = shot('b');
            assert!(refused(check(&store, &session, one, &id, entry.clone())).contains("missing, or not an image"), "{kind}");
            entry["before"] = shot('b');
            assert!(refused(check(&store, &session, one, &id, entry.clone())).contains("same image"), "{kind}");
            // done is checked against the same rule.
            let mut done = done_payload(kind);
            done["result"][key][0]["before"] = shot('a');
            done["result"][key][0]["after"] = shot('a');
            if done["result"][key][0].get("reference").is_some() {
                done["result"][key][0]["reference"] = shot('c');
            }
            assert!(refused(agent(&store, &session, "done", Some(one), done.clone())).contains("same image"), "{kind}");
            done["result"][key][0]["after"] = shot('b');
            let outcome = agent(&store, &session, "done", Some(one), done).unwrap();
            assert_eq!(outcome.task.status, "review", "{kind} is a review type");
        }
    }
}

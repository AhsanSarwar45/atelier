//! A chat's own request to merge: `@merge` when the target branch's checkout
//! has uncommitted changes. The user answers it with **Allow merge** or
//! **Deny** (docs/tasks.md, "Uncommitted changes"). A finished task asks the
//! same through its own permission (`tasks::MergePermission`); this one belongs
//! to the chat, which need not have a task.
//!
//! A chat has at most one request. It covers one branch, target branch and
//! checkout, and is removed when it is answered, so it is used at most once.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;

use super::actor::ChatDb;
use super::tasks::git::{self, MergeFacts};
use super::tasks::switch;

/// `project_id` names the change topic (`changes.rs`).
const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS merge_request (
  session_id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL,
  id TEXT NOT NULL,
  scope TEXT NOT NULL,
  at INTEGER NOT NULL
);
"#;

pub fn ensure_schema(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(SCHEMA)
}

/// What the user allows: this branch, from this folder, into that branch where
/// it is checked out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Scope {
    folder: String,
    branch: String,
    base: String,
    checkout: String,
}

impl Scope {
    fn of(facts: &MergeFacts) -> Option<Scope> {
        let (branch, base) = (facts.branch.clone()?, facts.base.clone()?);
        (branch != base).then_some(Scope { folder: facts.cwd.clone(), branch, base, checkout: facts.base_checkout.clone()? })
    }
}

/// One request that waits on the user.
pub struct Open {
    pub id: String,
    pub project_id: String,
    pub session_id: String,
    /// The chat's title, when it has one.
    pub title: Option<String>,
    /// The target branch.
    pub base: String,
    pub at: i64,
}

pub fn open(connection: &Connection, project: Option<&str>) -> rusqlite::Result<Vec<Open>> {
    let mut statement = connection.prepare_cached(
        "SELECT m.id, s.project_id, s.id, NULLIF(s.title, ''), json_extract(m.scope, '$.base'), m.at
           FROM merge_request m JOIN session s ON s.id = m.session_id
          WHERE ?1 IS NULL OR s.project_id = ?1",
    )?;
    let rows = statement.query_map([project], |row| {
        Ok(Open { id: row.get(0)?, project_id: row.get(1)?, session_id: row.get(2)?, title: row.get(3)?, base: row.get(4)?, at: row.get(5)? })
    })?;
    rows.collect()
}

/// Ask for `scope`. The same request sent again keeps its id, so a pin the
/// user is about to answer still answers it.
fn ask(connection: &Connection, session: &str, project: &str, scope: &Scope) -> rusqlite::Result<()> {
    let scope = serde_json::to_string(scope).map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    connection.execute(
        "INSERT INTO merge_request (session_id, project_id, id, scope, at) VALUES (?1, ?2, ?3, ?4, ?5)
           ON CONFLICT (session_id) DO UPDATE
             SET project_id = excluded.project_id, id = excluded.id, scope = excluded.scope, at = excluded.at
           WHERE scope <> excluded.scope",
        params![session, project, uuid::Uuid::new_v4().to_string(), scope, chrono::Utc::now().timestamp_millis()],
    )?;
    Ok(())
}

/// Remove request `id` of the chat, or whichever it has. Whether it had one.
fn remove(connection: &Connection, session: &str, id: Option<&str>) -> rusqlite::Result<bool> {
    let removed = connection.execute("DELETE FROM merge_request WHERE session_id = ?1 AND (?2 IS NULL OR id = ?2)", params![session, id])?;
    Ok(removed > 0)
}

/// What `@merge` in this chat tells its agent. Uncommitted changes in the
/// target branch's checkout ask the user first.
pub async fn mentioned(database: &ChatDb, session: &str, project: &str, project_path: &Path, cwd: &Path) -> String {
    let facts = git::merge_facts(cwd, switch::merge_branch_for(project_path).as_deref()).await;
    let scope = Scope::of(&facts).filter(|_| facts.base_clean == Some(false));
    let (chat, project, asks) = (session.to_string(), project.to_string(), scope.is_some());
    let written = database
        .write_tasks(move |store| match &scope {
            Some(scope) => ask(store.connection(), &chat, &project, scope),
            // An earlier request is out of date.
            None => remove(store.connection(), &chat, None).map(|_| ()),
        })
        .await;
    match written {
        Ok(Ok(())) if asks => git::merge_awaits_permission(&facts),
        _ => git::merge_instructions(&facts),
    }
}

/// The user's answer to request `id`: the merge steps for the chat's agent
/// when it is allowed, with the target branch.
pub async fn answer(database: &ChatDb, session: &str, id: &str, allow: bool) -> Result<Option<(String, String)>, String> {
    const ENDED: &str = "This merge request is no longer open.";
    let (chat, request) = (session.to_string(), id.to_string());
    // Taken as it is read, so two answers cannot both use it.
    let asked: Option<String> = database
        .write_tasks(move |store| {
            let connection = store.connection();
            let scope = connection
                .query_row("SELECT scope FROM merge_request WHERE session_id = ?1 AND id = ?2", [&chat, &request], |row| row.get(0))
                .optional()?;
            remove(connection, &chat, Some(&request))?;
            Ok::<_, rusqlite::Error>(scope)
        })
        .await?
        .map_err(|error| error.to_string())?;
    let asked: Scope = serde_json::from_str(&asked.ok_or(ENDED)?).map_err(|error| error.to_string())?;
    if !allow {
        return Ok(None);
    }
    let row = database.get_session(session.to_string()).await?.ok_or("This chat no longer exists.")?;
    let named = switch::merge_branch_for(Path::new(&row.project_path));
    let facts = git::merge_facts(Path::new(&row.cwd), named.as_deref()).await;
    if Scope::of(&facts).as_ref() != Some(&asked) {
        return Err("The branch or checkout has changed since this request. Send @merge again.".into());
    }
    Ok(Some((git::merge_allowed(&facts), asked.base)))
}

//! The change log: what a window keeps a copy of, and when each piece last
//! changed.
//!
//! A window keeps copies of tasks, proposals, what waits on the user, grids
//! and workflow runs. It must learn of every change to them, however it was
//! made and however slow or disconnected the window was at the time. So the
//! database itself records the change: a trigger on each table bumps one
//! revision counter and stamps the changed topic (`tasks` of a project, a
//! grid of a project, the runs of a project folder) with it, in the same
//! transaction as the write. No route has to remember to announce anything,
//! and no write can slip past.
//!
//! There is one row per topic, holding the revision of its last change, so
//! "what changed since revision R" is one indexed query and the table never
//! grows past the number of topics. A window that was away for a day is
//! caught up exactly, with no log to trim and nothing to lose
//! (routes/live.rs, `relay_changes`).
//!
//! Task types and the tasks switch live in files, and a provider's CLI outside
//! the app, where no trigger sees them; their writers, and the watcher of the
//! CLIs, call `record` instead. The models a CLI told are kept in the database,
//! so windows also learn of a list that arrives after the CLI's change did.

use rusqlite::{params, Connection};
use serde::Serialize;

/// One thing that changed, at the revision of its last change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    #[serde(skip)]
    pub rev: i64,
    /// `tasks`, `grids`, `runs`, `asks`, `rootAccess`, `taskTypes`,
    /// `tasksSwitch` or `models`.
    pub kind: String,
    /// The project id; for `runs`, the project folder; for `rootAccess`, the
    /// chat; for `models`, the provider.
    pub key: String,
    /// The grid slug, for a change to one grid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Every table a window keeps a copy of, and the topic a row of it belongs
/// to: (table, kind, key column, detail column).
const WATCHED: &[(&str, &str, &str, Option<&str>)] = &[
    ("task", "tasks", "project_id", None),
    ("task_event", "tasks", "project_id", None),
    ("task_proposal", "tasks", "project_id", None),
    ("grid", "grids", "project_id", Some("slug")),
    ("grid_column", "grids", "project_id", Some("slug")),
    ("grid_row", "grids", "project_id", Some("slug")),
    ("grid_cell", "grids", "project_id", Some("slug")),
    ("grid_event", "grids", "project_id", Some("slug")),
    ("grid_task_cell", "grids", "project_id", Some("slug")),
    // A template is shared by every grid of the project.
    ("grid_template", "grids", "project_id", None),
    ("workflow_run", "runs", "project_path", None),
    ("root_grant_chat", "rootAccess", "session_id", None),
    ("merge_request", "asks", "project_id", None),
];

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS change_counter (
  id INTEGER PRIMARY KEY CHECK (id = 0),
  rev INTEGER NOT NULL
);
INSERT OR IGNORE INTO change_counter (id, rev) VALUES (0, 0);
CREATE TABLE IF NOT EXISTS change_topic (
  kind TEXT NOT NULL,
  key TEXT NOT NULL,
  detail TEXT NOT NULL DEFAULT '',
  rev INTEGER NOT NULL,
  PRIMARY KEY (kind, key, detail)
);
CREATE INDEX IF NOT EXISTS change_topic_by_rev ON change_topic(rev);
"#;

/// The statements that stamp one topic: the counter moves, then the topic
/// takes the new revision.
fn stamp(kind: &str, key: &str, detail: &str) -> String {
    format!(
        "UPDATE change_counter SET rev = rev + 1 WHERE id = 0;
         INSERT INTO change_topic (kind, key, detail, rev)
           VALUES ('{kind}', {key}, {detail}, (SELECT rev FROM change_counter WHERE id = 0))
           ON CONFLICT (kind, key, detail) DO UPDATE SET rev = excluded.rev;"
    )
}

/// A chat stopping on a permission or plan, being released, and asking or
/// settling one while stopped, and a question being asked, settled or removed
/// in any chat: when what the chat asks the user changes (`waiting.rs`), and at
/// no other write to these busy tables.
/// (trigger, when it fires, the project it belongs to.)
const ASKS: &[(&str, &str, &str)] = &[
    (
        "change_asks_state",
        "UPDATE OF state ON session WHEN (OLD.state = 'waiting_permission') <> (NEW.state = 'waiting_permission')",
        "NEW.project_id",
    ),
    ("change_asks_deleted", "DELETE ON session WHEN OLD.state = 'waiting_permission'", "OLD.project_id"),
    ("change_asks_insert", "INSERT ON transcript_item WHEN", ASKING_PROJECT),
    ("change_asks_update", "UPDATE ON transcript_item WHEN", ASKING_PROJECT),
    // A deleted chat's cards go before the chat itself does.
    (
        "change_asks_removed",
        "DELETE ON transcript_item WHEN OLD.item_key >= 'question:' AND OLD.item_key < 'question;'
           AND EXISTS (SELECT 1 FROM session WHERE id = OLD.session_id)",
        "(SELECT project_id FROM session WHERE id = OLD.session_id)",
    ),
];
const ASKING_PROJECT: &str = "(SELECT project_id FROM session WHERE id = NEW.session_id)";
const ASKING_ITEM: &str = "substr(NEW.item_key, 1, instr(NEW.item_key, ':')) IN ('ask:', 'question:', 'plan:')
    AND EXISTS (SELECT 1 FROM session WHERE id = NEW.session_id
                  AND (state = 'waiting_permission' OR NEW.item_key >= 'question:' AND NEW.item_key < 'question;'))";

/// Create the log and (re)create its triggers, so a changed definition
/// applies to a database made before it. Runs after every watched table
/// exists (store.rs, `reconcile_capabilities`).
pub fn ensure_schema(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(SCHEMA)?;
    let mut batch = String::new();
    for (table, kind, key, detail) in WATCHED {
        for (op, row) in [("INSERT", "NEW"), ("UPDATE", "NEW"), ("DELETE", "OLD")] {
            let name = format!("change_{table}_{}", op.to_ascii_lowercase());
            let key = format!("{row}.{key}");
            let detail = detail.map_or("''".to_string(), |column| format!("COALESCE({row}.{column}, '')"));
            batch.push_str(&format!(
                "DROP TRIGGER IF EXISTS {name};
                 CREATE TRIGGER {name} AFTER {op} ON {table} BEGIN {} END;\n",
                stamp(kind, &key, &detail)
            ));
        }
    }
    for (name, fires, project) in ASKS {
        let when = if fires.ends_with("WHEN") { ASKING_ITEM } else { "" };
        batch.push_str(&format!(
            "DROP TRIGGER IF EXISTS {name}; CREATE TRIGGER {name} AFTER {fires} {when} BEGIN {} END;\n",
            stamp("asks", project, "''")
        ));
    }
    // A provider announces its menu often and mostly unchanged, so only a
    // different model list, or one told by another CLI build, is a change.
    let other = |field: &str| format!("json_extract(OLD.json, '$.{field}') IS NOT json_extract(NEW.json, '$.{field}')");
    for (op, when) in [
        ("INSERT", String::new()),
        ("UPDATE", format!("WHEN {} OR {}", other("models"), other(super::store::CATALOGUE_BUILD))),
    ] {
        let name = format!("change_provider_catalogue_{}", op.to_ascii_lowercase());
        batch.push_str(&format!(
            "DROP TRIGGER IF EXISTS {name};
             CREATE TRIGGER {name} AFTER {op} ON provider_catalogue {when} BEGIN {} END;\n",
            stamp("models", "NEW.provider", "''")
        ));
    }
    connection.execute_batch(&batch)
}

/// The revision of the last change.
pub fn latest(connection: &Connection) -> rusqlite::Result<i64> {
    connection.query_row("SELECT rev FROM change_counter WHERE id = 0", [], |row| row.get(0))
}

/// Every topic changed after `rev`, each once, at its last change, oldest
/// first.
pub fn since(connection: &Connection, rev: i64) -> rusqlite::Result<Vec<Change>> {
    let mut statement = connection
        .prepare_cached("SELECT kind, key, detail, rev FROM change_topic WHERE rev > ?1 ORDER BY rev")?;
    let rows = statement.query_map([rev], |row| {
        let detail: String = row.get(2)?;
        Ok(Change {
            kind: row.get(0)?,
            key: row.get(1)?,
            detail: (!detail.is_empty()).then_some(detail),
            rev: row.get(3)?,
        })
    })?;
    rows.collect()
}

/// Record a change no trigger can see: one kept in a file.
pub fn record(connection: &Connection, kind: &str, key: &str, detail: Option<&str>) -> rusqlite::Result<()> {
    let transaction = connection.unchecked_transaction()?;
    transaction.execute("UPDATE change_counter SET rev = rev + 1 WHERE id = 0", [])?;
    transaction.execute(
        "INSERT INTO change_topic (kind, key, detail, rev)
           VALUES (?1, ?2, ?3, (SELECT rev FROM change_counter WHERE id = 0))
           ON CONFLICT (kind, key, detail) DO UPDATE SET rev = excluded.rev",
        params![kind, key, detail.unwrap_or("")],
    )?;
    transaction.commit()
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;

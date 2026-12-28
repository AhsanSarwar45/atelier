//! Names that older builds wrote to disk and that have since been renamed.
//!
//! Databases, archives and settings saved by an older build still use these
//! names. They are read here, once, and renamed to the current ones. No other
//! module refers to the old names.

use rusqlite::Connection;

/// The old name of the provider column (`claude`, `codex`, `local`) and of
/// the JSON key that held the same value. It is now `provider`.
const OLD_PROVIDER: &str = "brand";

/// The tables of the chat database whose provider column used the old name.
const PROVIDER_TABLES: &[&str] = &[
    "session",
    "turn",
    "session_external_alias",
    "provider_catalogue",
    "archived_external",
];

/// JSON columns of the chat database that stored the provider under the old
/// key, as `(table, column, JSON path of the object that contains the key)`.
/// `view_event` keeps `session.started` events (provider at the top level) and
/// `session.pinned` events (provider under `workers`). `event` is the event
/// table of a database that has not been converted to rows yet.
const PROVIDER_KEYS: &[(&str, &str, &str)] = &[
    ("session", "workers", "$"),
    ("view_event", "json", "$"),
    ("view_event", "json", "$.workers"),
    ("event", "json", "$"),
    ("event", "json", "$.workers"),
    ("watcher", "config", "$.runsOn"),
];

/// The old name of the `compacting` chat state. Older builds of `atelier hook
/// doing` wrote it into the status files of external sessions, where it is
/// still read.
pub(crate) const OLD_COMPACTING_STATE: &str = "summarising";

fn columns(connection: &Connection, table: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info(\"{table}\")"))?;
    let names = statement.query_map([], |row| row.get::<_, String>(1))?;
    names.collect()
}

/// Rename the provider column of each table in `PROVIDER_TABLES`, and the
/// provider key in the JSON columns in `PROVIDER_KEYS`. Called on every open
/// before any other migration step; it does nothing on a database that has
/// already been renamed. SQLite updates indexes that use a renamed column.
pub fn rename_provider_columns(connection: &Connection) -> rusqlite::Result<()> {
    let mut renamed = false;
    for table in PROVIDER_TABLES {
        let names = columns(connection, table)?;
        if names.iter().any(|name| name == OLD_PROVIDER) && !names.iter().any(|name| name == "provider") {
            connection.execute_batch(&format!(
                "ALTER TABLE \"{table}\" RENAME COLUMN \"{OLD_PROVIDER}\" TO provider;"
            ))?;
            renamed = true;
        }
    }
    // Only a database written by an older build has JSON with the old key,
    // and that database also had the old session column.
    if renamed {
        for (table, column, path) in PROVIDER_KEYS {
            if columns(connection, table)?.iter().any(|name| name == column) {
                rename_json_key(connection, table, column, path)?;
            }
        }
    }
    Ok(())
}

/// Move `{path}.<old key>` to `{path}.provider` in every row of `table.column`.
fn rename_json_key(connection: &Connection, table: &str, column: &str, path: &str) -> rusqlite::Result<()> {
    let old = format!("{path}.{OLD_PROVIDER}");
    let new = format!("{path}.provider");
    connection.execute(
        &format!(
            "UPDATE \"{table}\" SET \"{column}\" = json_set(json_remove(\"{column}\", ?1), ?2, json_extract(\"{column}\", ?1))
             WHERE json_valid(\"{column}\") AND json_type(\"{column}\", ?1) IS NOT NULL"
        ),
        [&old, &new],
    )?;
    Ok(())
}

/// Rename the provider key in the JSON stored under `key` in the app's
/// `settings` table (the new-chat workers choice).
pub fn rename_provider_setting(connection: &Connection, key: &str) -> rusqlite::Result<()> {
    let old = format!("$.{OLD_PROVIDER}");
    connection.execute(
        "UPDATE settings SET value = json_set(json_remove(value, ?2), '$.provider', json_extract(value, ?2))
         WHERE key = ?1 AND json_valid(value) AND json_type(value, ?2) IS NOT NULL",
        [key, &old],
    )?;
    Ok(())
}

/// Tables of the chat database that older builds created under another
/// name, as `(old table, current table, [(old column, current column)])`.
/// `held_message` kept the queued messages; `held_piece` kept streamed text
/// not yet merged into its transcript item.
const RENAMED_TABLES: &[(&str, &str, &[(&str, &str)])] = &[
    (
        "held_message",
        "queued_message",
        &[("held_at", "queued_at")],
    ),
    ("held_piece", "pending_delta", &[]),
];

/// Indexes that older builds created on the renamed tables. The current
/// schema creates them again under their current names.
const OLD_INDEXES: &[&str] = &["held_message_in_order"];

fn table_exists(connection: &Connection, table: &str) -> rusqlite::Result<bool> {
    connection
        .prepare("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1")?
        .exists([table])
}

/// Rename each table in `RENAMED_TABLES` and its renamed columns, keeping
/// every row. When both the old and the current table exist, the old rows are
/// copied into the current table (columns they share) and the old table is
/// dropped. Called on every open before the schema is created; it does
/// nothing on a database that has already been renamed.
pub fn rename_queue_tables(connection: &Connection) -> rusqlite::Result<()> {
    for (old, new, renamed_columns) in RENAMED_TABLES {
        if !table_exists(connection, old)? {
            continue;
        }
        for (old_column, new_column) in *renamed_columns {
            if columns(connection, old)?
                .iter()
                .any(|name| name == old_column)
            {
                connection.execute_batch(&format!(
                    "ALTER TABLE \"{old}\" RENAME COLUMN \"{old_column}\" TO \"{new_column}\";"
                ))?;
            }
        }
        if table_exists(connection, new)? {
            let current = columns(connection, new)?;
            let shared: Vec<String> = columns(connection, old)?
                .into_iter()
                .filter(|name| current.contains(name))
                .map(|name| format!("\"{name}\""))
                .collect();
            let list = shared.join(", ");
            connection.execute_batch(&format!(
                "INSERT OR IGNORE INTO \"{new}\" ({list}) SELECT {list} FROM \"{old}\"; DROP TABLE \"{old}\";"
            ))?;
        } else {
            connection.execute_batch(&format!("ALTER TABLE \"{old}\" RENAME TO \"{new}\";"))?;
        }
    }
    for index in OLD_INDEXES {
        connection.execute_batch(&format!("DROP INDEX IF EXISTS \"{index}\";"))?;
    }
    Ok(())
}

/// The file, beside the shared media store, in which older builds listed the
/// stored files each copy of the app references, and its table. It is now
/// `.references.db` with the table `asset_reference`.
const OLD_REFERENCES_FILE: &str = ".holders.db";
const OLD_REFERENCES_TABLE: &str = "held";

/// Rename the old references file in `media` to `current`, once, together
/// with its WAL and shared-memory files. Does nothing when the current file
/// already exists or the old one does not.
pub fn rename_asset_reference_file(media: &std::path::Path, current: &str) {
    let old = media.join(OLD_REFERENCES_FILE);
    let new = media.join(current);
    if new.exists() || !old.exists() {
        return;
    }
    for suffix in ["-wal", "-shm", ""] {
        let from = media.join(format!("{OLD_REFERENCES_FILE}{suffix}"));
        if from.exists() {
            let _ = std::fs::rename(&from, media.join(format!("{current}{suffix}")));
        }
    }
}

/// Rename the old references table to `asset_reference` in a references
/// database moved from the old file.
pub fn rename_asset_reference_table(connection: &Connection) -> rusqlite::Result<()> {
    if table_exists(connection, OLD_REFERENCES_TABLE)?
        && !table_exists(connection, "asset_reference")?
    {
        connection.execute_batch(&format!(
            "DROP INDEX IF EXISTS \"{OLD_REFERENCES_TABLE}_by_asset\";
             ALTER TABLE \"{OLD_REFERENCES_TABLE}\" RENAME TO asset_reference;"
        ))?;
    }
    Ok(())
}

/// The stored files that other copies list in the old references file, which
/// an older build running alongside this one may still write. Empty when the
/// file does not exist or cannot be read.
pub fn old_asset_references(
    media: &std::path::Path,
    copy: &std::path::Path,
) -> std::collections::HashSet<String> {
    let path = media.join(OLD_REFERENCES_FILE);
    if !path.exists() {
        return Default::default();
    }
    let Ok(connection) =
        Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return Default::default();
    };
    let _ = connection.busy_timeout(std::time::Duration::from_secs(10));
    connection
        .prepare(&format!(
            "SELECT DISTINCT asset FROM \"{OLD_REFERENCES_TABLE}\" WHERE copy != ?1"
        ))
        .and_then(|mut statement| {
            statement
                .query_map([copy.to_string_lossy().as_ref()], |row| row.get(0))?
                .collect()
        })
        .unwrap_or_default()
}

/// The old name of a subagent. Older builds wrote it as the `kind` of an
/// `agent.started` event and of each stored agent row, and with an `s` as the
/// `transcript_projection` column that counts a chat's subagents. It is now
/// `subagent`, and the column is `subagents`.
const OLD_SUBAGENT: &str = "helper";

/// The old name of the `transcript_projection` column that counts subagents.
fn old_subagent_column() -> String {
    format!("{OLD_SUBAGENT}s")
}

/// Rename the subagent count column of `transcript_projection` and rewrite
/// the stored agent kinds that use the old name. Called on every open before
/// any other migration step; it does nothing on a database that has already
/// been renamed.
pub fn rename_subagent_names(connection: &Connection) -> rusqlite::Result<()> {
    let old_column = old_subagent_column();
    let names = columns(connection, "transcript_projection")?;
    if !names.contains(&old_column) || names.iter().any(|name| name == "subagents") {
        return Ok(());
    }
    connection.execute_batch(&format!(
        "ALTER TABLE transcript_projection RENAME COLUMN \"{old_column}\" TO subagents;"
    ))?;
    rename_subagent_kinds(connection, None)
}

/// Replace the old subagent kind with `subagent` in the stored agent rows, the
/// live agent lists and the logged `agent.started` events of one chat, or of
/// every chat when `session_id` is `None`. Also called after a chat is
/// restored from an archive an older build wrote.
pub fn rename_subagent_kinds(connection: &Connection, session_id: Option<&str>) -> rusqlite::Result<()> {
    let old_text = format!("\"kind\":\"{OLD_SUBAGENT}\"");
    if table_exists(connection, "transcript_agent")? {
        connection.execute(
            "UPDATE transcript_agent SET json = json_set(json, '$.kind', 'subagent')
              WHERE (?2 IS NULL OR session_id = ?2) AND json_valid(json)
                AND json_extract(json, '$.kind') = ?1",
            rusqlite::params![OLD_SUBAGENT, session_id],
        )?;
    }
    if columns(connection, "transcript_projection")?.iter().any(|name| name == "live_agents") {
        connection.execute(
            "UPDATE transcript_projection SET live_agents = replace(live_agents, ?1, '\"kind\":\"subagent\"')
              WHERE (?2 IS NULL OR session_id = ?2) AND instr(live_agents, ?1) > 0",
            rusqlite::params![old_text, session_id],
        )?;
    }
    if table_exists(connection, "event")? {
        connection.execute(
            "UPDATE event SET json = json_set(json, '$.kind', 'subagent')
              WHERE (?2 IS NULL OR session_id = ?2) AND type = 'agent.started' AND json_valid(json)
                AND json_extract(json, '$.kind') = ?1",
            rusqlite::params![OLD_SUBAGENT, session_id],
        )?;
    }
    Ok(())
}

/// The file, in the app's data folder, in which older builds listed the agent
/// transcripts already checked and found with no images. It is now
/// `transcripts-without-images.json`.
const OLD_IMAGE_SWEEP_FILE: &str = "records-without-pictures.json";

/// Rename the old image-sweep list beside `current` to `current`, once. Does
/// nothing when `current` already exists or the old file does not.
pub fn rename_image_sweep_file(current: &std::path::Path) {
    let Some(folder) = current.parent() else { return };
    let old = folder.join(OLD_IMAGE_SWEEP_FILE);
    if !current.exists() && old.exists() {
        let _ = std::fs::rename(&old, current);
    }
}

/// The image hook that older builds installed into projects. Its hook entry
/// and its file under `machinery/hooks/` are removed when found.
pub const OLD_IMAGE_HOOK: &str = "picture-gate.py";
pub const OLD_IMAGE_HOOK_FILE: &str = "machinery/hooks/picture-gate.py";

/// Every hook name an older build wrote into a project's `.claude/settings.json`,
/// `.codex/hooks.json`, Goose plugin or Git guard, as `atelier hook <name>` or
/// as a script path, except `doing`, which is still current. `join::tidy`
/// removes the hook entries that run one of these, and `rules::hook` exits 0
/// silently for them until it does.
pub(crate) const RETIRED_HOOKS: &[&str] = &[
    "workflow-gate", "board-actor", "board-merge-gate", "board-status-gate",
    "wait-gate", "board-touch", "board-prime", "board-push", "completion-gate",
    "board-gate", "landing-gate",
    "workflow-gate.py", "board-actor.py", "board-merge-gate.py",
    "board-status-gate.py", "wait-gate.py", "board-touch.py",
    "board-prime.py", "board-push.py", "completion-gate.py", "board-gate.py",
    "landing-gate.py",
    "report-gate.py", "publish-gate.py", "plan-doc-lint.py",
    OLD_IMAGE_HOOK,
    "agent-fence.py", "slice-gate.py", "helper-proof.py", "habit-reading.py",
];

/// Cache files in the app's data folder that older builds wrote under another
/// name, as `(old name, current name)`: the binary fingerprints
/// (`handover`) and the transcript scans (`claude::record_scan`).
const RENAMED_DATA_FILES: &[(&str, &str)] = &[
    ("program-looks.json", "binary-fingerprints.json"),
    ("record-passes.json", "transcript-scans.json"),
];

/// Rename each file in `RENAMED_DATA_FILES` in `data_dir` to its current
/// name, once. A file whose current name already exists is left alone.
pub fn rename_data_files(data_dir: &std::path::Path) {
    for (old, current) in RENAMED_DATA_FILES {
        let old = data_dir.join(old);
        let current = data_dir.join(current);
        if !current.exists() && old.exists() {
            let _ = std::fs::rename(&old, &current);
        }
    }
}

/// The old name of the `task.check_state` column, which keeps a task's
/// recorded check state (`{hashes, runs, flags, met, startCommit, baseline}`),
/// and of the key under which an `amended` task event keeps the check state
/// the amend replaced.
const OLD_CHECK_STATE: &str = "gate";

/// The old name of the `task.unmet_criteria` column.
const OLD_UNMET_CRITERIA: &str = "shortfalls";

/// Rename the old check state and unmet criteria columns of `task`. Called by
/// `tasks::ensure_schema` after the task table is created and before missing
/// columns are added; it does nothing on a database that has already been
/// renamed.
pub fn rename_check_state_column(connection: &Connection) -> rusqlite::Result<()> {
    let names = columns(connection, "task")?;
    for (old, new) in [(OLD_CHECK_STATE, "check_state"), (OLD_UNMET_CRITERIA, "unmet_criteria")] {
        if names.iter().any(|name| name == old) && !names.iter().any(|name| name == new) {
            connection.execute_batch(&format!("ALTER TABLE task RENAME COLUMN \"{old}\" TO {new};"))?;
        }
    }
    Ok(())
}

/// The check state an `amended` task event's `previous` kept: under
/// `checkState`, or under the old key in events an older build wrote.
pub fn previous_check_state(previous: &serde_json::Value) -> Option<&serde_json::Value> {
    previous.get("checkState").or_else(|| previous.get(OLD_CHECK_STATE))
}

/// The old id of the `standard-wording` default item of the UI task types,
/// and the old name of the `standard-wording` skill. Task type files saved by
/// an older build may list it in `items`, `disabled_items` or `skills`.
const OLD_STANDARD_WORDING: &str = "ui-copy";

/// The current id of a task type item or skill read from a saved task type
/// file.
pub fn current_task_type_id(id: &str) -> &str {
    if id == OLD_STANDARD_WORDING {
        "standard-wording"
    } else {
        id
    }
}

/// The current name of a column saved in an archive by an older build.
pub fn current_column(name: &str) -> &str {
    if name == OLD_PROVIDER {
        "provider"
    } else if name == old_subagent_column() {
        "subagents"
    } else {
        name
    }
}

/// Whether the app approves the chat's tool requests. It used to be a
/// permission mode of its own, `atelierAuto`, which could not be on while the
/// chat was in plan mode. A chat that was in it keeps approving, in the asking
/// mode the provider was actually left in.
pub fn take_auto_approve_out_of_the_mode(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "ALTER TABLE session ADD COLUMN auto_approve INTEGER NOT NULL DEFAULT 0;
         UPDATE session
         SET auto_approve = 1,
             permission_mode = CASE provider WHEN 'claude' THEN 'default' ELSE 'on-request' END
         WHERE permission_mode = 'atelierAuto';",
    )
}

/// `sql` (a schema that uses the current names) with the provider column
/// given its old name, for tests that build a database as an older build
/// left it.
#[cfg(test)]
pub fn with_old_provider_column(sql: &str) -> String {
    sql.replace("provider", OLD_PROVIDER)
}

/// `value` with its `provider` key given the old name, for tests of JSON
/// saved by an older build.
#[cfg(test)]
pub fn with_old_provider_key(mut value: serde_json::Value) -> serde_json::Value {
    if let Some(object) = value.as_object_mut() {
        if let Some(provider) = object.remove("provider") {
            object.insert(OLD_PROVIDER.into(), provider);
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::store::{Store, WorkersChoice};
    use serde_json::json;

    /// Give a current database the old provider column and key names, as an
    /// older build left it.
    fn make_old(connection: &Connection) {
        for table in PROVIDER_TABLES {
            if columns(connection, table).unwrap().iter().any(|name| name == "provider") {
                connection
                    .execute_batch(&format!("ALTER TABLE \"{table}\" RENAME COLUMN provider TO \"{OLD_PROVIDER}\";"))
                    .unwrap();
            }
        }
        for (table, column, path) in PROVIDER_KEYS {
            if !columns(connection, table).unwrap().iter().any(|name| name == column) {
                continue;
            }
            connection
                .execute(
                    &format!(
                        "UPDATE \"{table}\" SET \"{column}\" = json_set(json_remove(\"{column}\", ?1), ?2, json_extract(\"{column}\", ?1))
                         WHERE json_valid(\"{column}\") AND json_type(\"{column}\", ?1) IS NOT NULL"
                    ),
                    [format!("{path}.provider"), format!("{path}.{OLD_PROVIDER}")],
                )
                .unwrap();
        }
    }

    #[test]
    fn a_database_with_the_old_provider_names_is_renamed_on_open() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        {
            let store = Store::open(&path).unwrap();
            let mut session = super::super::tests::session("a", "claude", Some("ext-a"), "2026-01-01T00:00:00Z");
            session.workers = Some(WorkersChoice {
                provider: "codex".into(),
                profile_id: None,
                model: None,
                effort: None,
            });
            store.create_session(&session).unwrap();
            let connection = store.connection();
            connection
                .execute(
                    "INSERT INTO view_event (session_id, slot, seq, json) VALUES ('a', 'session.started', 1, ?1), ('a', 'pin:workers', 2, ?2)",
                    [
                        json!({"type": "session.started", "provider": "claude"}).to_string(),
                        json!({"type": "session.pinned", "workers": {"provider": "codex"}}).to_string(),
                    ],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO watcher (session, id, config, created_at) VALUES ('a', 'w', ?1, '2026-01-01T00:00:00Z')",
                    [json!({"runsOn": {"provider": "codex"}}).to_string()],
                )
                .unwrap();
            make_old(connection);
            assert!(columns(connection, "session").unwrap().iter().any(|name| name == OLD_PROVIDER));
        }

        let store = Store::open(&path).unwrap();
        let connection = store.connection();
        for table in ["session", "turn", "session_external_alias", "provider_catalogue"] {
            let names = columns(connection, table).unwrap();
            assert!(names.iter().any(|name| name == "provider"), "{table}: {names:?}");
            assert!(!names.iter().any(|name| name == OLD_PROVIDER), "{table}: {names:?}");
        }
        let session = store.get_session("a").unwrap().unwrap();
        assert_eq!(session.provider, "claude");
        assert_eq!(session.workers.unwrap().provider, "codex");
        let json = |sql: &str| -> serde_json::Value {
            serde_json::from_str(&connection.query_row(sql, [], |row| row.get::<_, String>(0)).unwrap()).unwrap()
        };
        assert_eq!(
            json("SELECT json FROM view_event WHERE slot = 'session.started'"),
            json!({"type": "session.started", "provider": "claude"})
        );
        assert_eq!(
            json("SELECT json FROM view_event WHERE slot = 'pin:workers'"),
            json!({"type": "session.pinned", "workers": {"provider": "codex"}})
        );
        assert_eq!(json("SELECT config FROM watcher WHERE id = 'w'"), json!({"runsOn": {"provider": "codex"}}));
        assert_eq!(json("SELECT workers FROM session WHERE id = 'a'")["provider"], "codex");
    }

    #[test]
    fn saved_json_with_the_old_provider_key_still_reads() {
        let saved = with_old_provider_key(json!({"provider": "codex", "profileId": "work"}));
        assert!(saved.get("provider").is_none());
        let choice: WorkersChoice = serde_json::from_value(saved).unwrap();
        assert_eq!(choice.provider, "codex");
        assert_eq!(choice.profile_id.as_deref(), Some("work"));
    }

    #[test]
    fn the_old_asset_references_file_is_renamed_and_keeps_its_rows() {
        use crate::workbench::storage_index::AssetReferences;
        let media = tempfile::tempdir().unwrap();
        {
            let old = Connection::open(media.path().join(OLD_REFERENCES_FILE)).unwrap();
            old.execute_batch(&format!(
                "CREATE TABLE \"{OLD_REFERENCES_TABLE}\" (copy TEXT NOT NULL, asset TEXT NOT NULL, PRIMARY KEY (copy, asset)) WITHOUT ROWID;
                 CREATE INDEX \"{OLD_REFERENCES_TABLE}_by_asset\" ON \"{OLD_REFERENCES_TABLE}\"(asset);
                 INSERT INTO \"{OLD_REFERENCES_TABLE}\" VALUES ('/other/workbench.db', 'a.png');"
            ))
            .unwrap();
        }
        let references = AssetReferences::beside(media.path());
        let elsewhere = references
            .elsewhere(std::path::Path::new("/this/workbench.db"))
            .unwrap();
        assert!(elsewhere.contains("a.png"), "{elsewhere:?}");
        assert!(!media.path().join(OLD_REFERENCES_FILE).exists());
        assert!(media.path().join(AssetReferences::FILE).exists());
    }

    #[test]
    fn the_old_image_sweep_list_is_renamed_once() {
        let folder = tempfile::tempdir().unwrap();
        let current = folder.path().join("transcripts-without-images.json");
        std::fs::write(folder.path().join(OLD_IMAGE_SWEEP_FILE), b"[]").unwrap();
        rename_image_sweep_file(&current);
        assert_eq!(std::fs::read(&current).unwrap(), b"[]");
        assert!(!folder.path().join(OLD_IMAGE_SWEEP_FILE).exists());

        std::fs::write(folder.path().join(OLD_IMAGE_SWEEP_FILE), b"[1]").unwrap();
        rename_image_sweep_file(&current);
        assert_eq!(std::fs::read(&current).unwrap(), b"[]", "an existing list is kept");
    }

    #[test]
    fn a_database_with_the_old_check_state_column_is_renamed_on_open() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let state = json!({"hashes": {"files": {}, "harness": []}, "runs": {}, "flags": [], "met": {"export": true}});
        {
            let store = Store::open(&path).unwrap();
            let connection = store.connection();
            connection
                .execute_batch(&format!("ALTER TABLE task RENAME COLUMN check_state TO \"{OLD_CHECK_STATE}\";"))
                .unwrap();
            connection
                .execute(
                    &format!(
                        "INSERT INTO task (project_id, number, type, title, why, status, plan, created_at, updated_at, \"{OLD_CHECK_STATE}\")
                         VALUES ('p', 1, 'feature', 'T', 'W', 'todo', '{{}}', 1, 1, ?1)"
                    ),
                    [state.to_string()],
                )
                .unwrap();
        }

        let store = Store::open(&path).unwrap();
        let connection = store.connection();
        let names = columns(connection, "task").unwrap();
        assert!(names.iter().any(|name| name == "check_state"), "{names:?}");
        assert!(!names.iter().any(|name| name == OLD_CHECK_STATE), "{names:?}");
        let task = crate::workbench::tasks::get(connection, "p", 1).unwrap().unwrap();
        assert_eq!(task.check_state, Some(state));
    }

    #[test]
    fn a_database_with_the_old_unmet_criteria_column_is_renamed_on_open() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        {
            let store = Store::open(&path).unwrap();
            let connection = store.connection();
            connection
                .execute_batch(&format!("ALTER TABLE task RENAME COLUMN unmet_criteria TO \"{OLD_UNMET_CRITERIA}\";"))
                .unwrap();
            connection
                .execute(
                    &format!(
                        "INSERT INTO task (project_id, number, type, title, why, status, plan, created_at, updated_at, \"{OLD_UNMET_CRITERIA}\")
                         VALUES ('p', 1, 'feature', 'T', 'W', 'done', '{{}}', 1, 1, 1)"
                    ),
                    [],
                )
                .unwrap();
        }

        let store = Store::open(&path).unwrap();
        let connection = store.connection();
        let names = columns(connection, "task").unwrap();
        assert!(names.iter().any(|name| name == "unmet_criteria"), "{names:?}");
        assert!(!names.iter().any(|name| name == OLD_UNMET_CRITERIA), "{names:?}");
        let task = crate::workbench::tasks::get(connection, "p", 1).unwrap().unwrap();
        assert!(task.unmet_criteria);
    }

    #[test]
    fn an_amend_event_with_the_old_check_state_key_still_reads() {
        let state = json!({"met": {"a": true}});
        assert_eq!(previous_check_state(&json!({"checkState": state})), Some(&state));
        assert_eq!(previous_check_state(&json!({OLD_CHECK_STATE: state})), Some(&state));
        assert_eq!(previous_check_state(&json!({"plan": {}})), None);
    }

    #[test]
    fn the_old_standard_wording_id_takes_its_current_name() {
        assert_eq!(current_task_type_id(OLD_STANDARD_WORDING), "standard-wording");
        assert_eq!(current_task_type_id("web-qa"), "web-qa");
    }

    #[test]
    fn a_task_types_file_with_the_old_standard_wording_id_still_loads() {
        use crate::workbench::tasks::catalog::{self, Catalog};
        let install = tempfile::tempdir().unwrap();
        let saved = json!({
            "items": {"ui_feature": [{"id": OLD_STANDARD_WORDING, "text": "Text follows the wording rules"}]},
            "skills": {"ui_feature": [OLD_STANDARD_WORDING, "web-qa"]},
            "disabled_items": {"ui_bug": [OLD_STANDARD_WORDING]},
        });
        std::fs::write(install.path().join(catalog::FILE), saved.to_string()).unwrap();
        let types = Catalog::load(install.path(), None).unwrap();
        let feature = types.find("ui_feature").unwrap();
        let wording: Vec<&serde_json::Value> = feature.items.iter().filter(|item| item["id"] == "standard-wording").collect();
        assert_eq!(wording.len(), 1, "the saved item replaces the built-in one: {:?}", feature.items);
        assert_eq!(wording[0]["text"], "Text follows the wording rules");
        assert!(!feature.items.iter().any(|item| item["id"] == OLD_STANDARD_WORDING));
        assert_eq!(feature.skills, ["standard-wording", "web-qa"]);
        assert!(!types.items("ui_bug").iter().any(|id| id == "standard-wording"), "the old id turns the item off");

        catalog::change(install.path(), None, &json!({"action": "enable", "scope": "install", "name": "ui_bug", "item": "standard-wording"})).unwrap();
        let types = Catalog::load(install.path(), None).unwrap();
        assert!(types.items("ui_bug").iter().any(|id| id == "standard-wording"), "turning it on removes the old id");
    }

    #[test]
    fn old_archive_columns_take_their_current_names() {
        assert_eq!(current_column(OLD_PROVIDER), "provider");
        assert_eq!(current_column(&old_subagent_column()), "subagents");
        assert_eq!(current_column("external_id"), "external_id");
    }

    #[test]
    fn a_database_with_the_old_subagent_names_is_renamed_on_open() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let old_agent = json!({"agentId": "a", "kind": OLD_SUBAGENT, "what": "Inspect"});
        let shell = json!({"agentId": "b", "kind": "command", "what": "Build"});
        {
            let store = Store::open(&path).unwrap();
            let connection = store.connection();
            connection
                .execute_batch(&format!(
                    "ALTER TABLE transcript_projection RENAME COLUMN subagents TO \"{}\";",
                    old_subagent_column()
                ))
                .unwrap();
            connection
                .execute(
                    &format!(
                        "INSERT INTO transcript_projection (session_id, projected_seq, reset_seq, \"{}\", live_agents)
                         VALUES ('chat', 0, 0, 3, ?1)",
                        old_subagent_column()
                    ),
                    [json!([old_agent, shell]).to_string()],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO transcript_agent (session_id, agent_id, tool_call_id, json) VALUES ('chat', 'a', 't', ?1)",
                    [old_agent.to_string()],
                )
                .unwrap();
        }

        let store = Store::open(&path).unwrap();
        let connection = store.connection();
        let names = columns(connection, "transcript_projection").unwrap();
        assert!(names.iter().any(|name| name == "subagents"), "{names:?}");
        assert!(!names.contains(&old_subagent_column()), "{names:?}");
        let text = |sql: &str| connection.query_row(sql, [], |row| row.get::<_, String>(0)).unwrap();
        let count: i64 = connection
            .query_row("SELECT subagents FROM transcript_projection WHERE session_id = 'chat'", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 3);
        let live: serde_json::Value =
            serde_json::from_str(&text("SELECT live_agents FROM transcript_projection WHERE session_id = 'chat'")).unwrap();
        assert_eq!(live[0]["kind"], "subagent");
        assert_eq!(live[1]["kind"], "command");
        let agent: serde_json::Value =
            serde_json::from_str(&text("SELECT json FROM transcript_agent WHERE agent_id = 'a'")).unwrap();
        assert_eq!(agent["kind"], "subagent");
    }
}

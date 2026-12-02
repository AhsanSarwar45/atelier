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
/// key, as `(table, column, JSON path of the object holding the key)`.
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

/// The current name of a column saved in an archive by an older build.
pub fn current_column(name: &str) -> &str {
    if name == OLD_PROVIDER {
        "provider"
    } else {
        name
    }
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
    fn old_archive_columns_take_their_current_names() {
        assert_eq!(current_column(OLD_PROVIDER), "provider");
        assert_eq!(current_column("external_id"), "external_id");
    }
}

//! Renaming the queue tables keeps every row a user already has.
//!
//! The chat database used to keep queued messages in `held_message` and the
//! streamed text that has not been merged into its item yet in `held_piece`.
//! Opening a database with the old names moves the rows to `queued_message`
//! and `pending_delta` and drops the old tables.

use atelier::workbench::store::Store;
use rusqlite::Connection;

fn tables(connection: &Connection) -> Vec<String> {
    let mut statement = connection
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    statement.query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect()
}

#[test]
fn opening_an_old_database_renames_the_queue_tables_and_keeps_their_rows() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("chats.db");
    {
        let old = Connection::open(&path).unwrap();
        old.execute_batch(
            "CREATE TABLE held_message (
               id TEXT PRIMARY KEY, session_id TEXT NOT NULL, position INTEGER NOT NULL,
               text TEXT NOT NULL, images TEXT NOT NULL, parts TEXT, held_at TEXT NOT NULL,
               sending INTEGER NOT NULL DEFAULT 0, pushed INTEGER NOT NULL DEFAULT 0, origin TEXT);
             INSERT INTO held_message (id, session_id, position, text, images, held_at)
               VALUES ('m1', 's1', 0, 'queued text', '[]', '2026-12-01T00:00:00Z');
             CREATE TABLE held_piece (
               session_id TEXT NOT NULL, seq INTEGER NOT NULL, item_key TEXT NOT NULL,
               text TEXT NOT NULL, PRIMARY KEY (session_id, seq)) WITHOUT ROWID;
             INSERT INTO held_piece VALUES ('s1', 7, 'message:a', 'streamed text');",
        )
        .unwrap();
    }

    drop(Store::open(&path).expect("the old database opens"));

    let connection = Connection::open(&path).unwrap();
    let names = tables(&connection);
    assert!(!names.iter().any(|name| name.starts_with("held")), "old tables remain: {names:?}");
    let queued: String = connection
        .query_row("SELECT text FROM queued_message WHERE id = 'm1'", [], |row| row.get(0))
        .expect("queued_message keeps the row");
    assert_eq!(queued, "queued text");
    let pending: String = connection
        .query_row("SELECT text FROM pending_delta WHERE session_id = 's1' AND seq = 7", [], |row| row.get(0))
        .expect("pending_delta keeps the row");
    assert_eq!(pending, "streamed text");
}

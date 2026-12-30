//! What the background jobs read from the disk for a chat that changed a
//! little. Each reads the new rows, not the chat's whole history: a long
//! chat's tool output is read once, when it is written, and never again by
//! search, the storage measure or the check for unfinished tools.

use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::Arc;

use serde_json::json;

use crate::workbench::protocol::Event;
use crate::workbench::search_index::SearchIndex;
use crate::workbench::storage_index::StorageIndex;
use crate::workbench::store::{Session, Store};

/// A chat of `calls` finished tool calls with long output, a message after
/// each, and one call still running at the end.
fn a_long_chat(store: &Store, id: &str, calls: usize) {
    store
        .create_session(&Session {
            id: id.into(), provider: "claude".into(), external_id: Some(format!("thread-{id}")),
            project_id: "project".into(), project_path: "/project".into(), cwd: "/project".into(),
            model: None, permission_mode: "default".into(), effort: None,
            collaboration_mode: None, profile: None, title: None, state: "idle".into(),
            origin: "app".into(), created_at: "2026-12-01T00:00:00Z".into(),
            last_active_at: "2026-12-01T00:00:00Z".into(), last_spoke_at: None, begun_by: None,
            named_by_owner: false, auto_approve: false, parent_session_id: None, workers: None,
        })
        .unwrap();
    let mut seq = 0;
    let mut add = |kind: &str, fields: serde_json::Value| {
        seq += 1;
        let mut event = json!({"type": kind, "sessionId": id, "seq": seq, "at": "2026-12-01T00:00:00Z"});
        event.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        assert!(store.append_event(&serde_json::from_value::<Event>(event).unwrap()).unwrap());
    };
    let output = "a line of the build's output\n".repeat(400);
    store.begin_event_batch().unwrap();
    for call in 0..calls {
        add("tool.started", json!({"toolCallId": format!("call-{call}"), "name": "Bash", "title": "Build", "input": {"command": "cargo build"}}));
        add("tool.completed", json!({"toolCallId": format!("call-{call}"), "ok": true, "output": output}));
        add("message.started", json!({"messageId": format!("answer-{call}"), "role": "assistant"}));
        add("text.delta", json!({"messageId": format!("answer-{call}"), "text": "The build passed."}));
        add("message.completed", json!({"messageId": format!("answer-{call}")}));
    }
    add("tool.started", json!({"toolCallId": "running", "name": "Bash", "title": "Test", "input": {"command": "cargo test"}}));
    store.commit_event_batch().unwrap();
}

/// One more answer in chat `id`.
fn one_more_answer(store: &Store, id: &str) {
    let seq = store.newest_seq(id).unwrap();
    for (offset, event) in [
        json!({"type": "message.started", "messageId": "late", "role": "assistant"}),
        json!({"type": "text.delta", "messageId": "late", "text": "One more thing."}),
        json!({"type": "message.completed", "messageId": "late"}),
    ]
    .into_iter()
    .enumerate()
    {
        let mut event = event;
        event["sessionId"] = json!(id);
        event["seq"] = json!(seq + 1 + offset as i64);
        event["at"] = json!("2026-12-01T01:00:00Z");
        assert!(store.append_event(&serde_json::from_value::<Event>(event).unwrap()).unwrap());
    }
}

/// Bytes this thread read from the disk while `run` ran, with the chat
/// database's files dropped from the page cache first, so every page it
/// needs comes from the disk.
fn read_from_disk<R>(database: &Path, run: impl FnOnce() -> R) -> (R, u64) {
    for suffix in ["", "-wal"] {
        let path = format!("{}{suffix}", database.display());
        if let Ok(file) = File::open(&path) {
            file.sync_all().unwrap();
            // SAFETY: the descriptor is this open file's.
            unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
        }
    }
    let read = || {
        std::fs::read_to_string("/proc/thread-self/io")
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("read_bytes:"))
            .map(|value| value.trim().parse::<u64>().unwrap())
            .unwrap()
    };
    let before = read();
    let result = run();
    (result, read() - before)
}

const LONG_CHAT: usize = 400;
/// What a few new rows and their indexes take, far below the chat's ~5 MB.
const A_FEW_ROWS: u64 = 512 * 1024;

#[test]
fn search_reads_a_long_chats_new_answer_and_not_its_history() {
    let directory = tempfile::tempdir().unwrap();
    let chats = directory.path().join("workbench.db");
    let store = Store::open(&chats).unwrap();
    a_long_chat(&store, "long", LONG_CHAT);
    let index = SearchIndex::open(&directory.path().join("search.db"), &chats, Arc::new(|_: &str| Vec::new())).unwrap();
    index.refresh().unwrap();
    one_more_answer(&store, "long");
    let (refreshed, read) = read_from_disk(&chats, || index.refresh().unwrap());
    assert_eq!(refreshed.from_events, 1, "the chat that changed was read again");
    println!("search read {read} bytes for one new answer");
    assert!(read < A_FEW_ROWS, "search read {read} bytes from disk for one new answer: it reads the chat's history again");
}

#[test]
fn the_storage_measure_reads_a_long_chats_new_answer_and_not_its_history() {
    let directory = tempfile::tempdir().unwrap();
    let chats = directory.path().join("workbench.db");
    let store = Store::open(&chats).unwrap();
    a_long_chat(&store, "long", LONG_CHAT);
    let storage = StorageIndex::new(directory.path().join("storage.db"), chats.clone());
    storage.refresh().unwrap();
    one_more_answer(&store, "long");
    let (_, read) = read_from_disk(&chats, || storage.refresh().unwrap());
    println!("the storage measure read {read} bytes for one new answer");
    assert!(read < A_FEW_ROWS, "the storage measure read {read} bytes from disk for one new answer: it reads the chat's history again");
}

#[test]
fn finding_a_long_chats_unfinished_tools_reads_a_few_pages() {
    let directory = tempfile::tempdir().unwrap();
    let chats = directory.path().join("workbench.db");
    let store = Store::open(&chats).unwrap();
    a_long_chat(&store, "long", LONG_CHAT);
    drop(store);
    let reader = Store::open_reader(&chats, Default::default()).unwrap();
    let (unfinished, pages) = reader.pages_read(|| reader.unfinished_tools("long").unwrap());
    assert_eq!(unfinished, ["running"]);
    println!("finding unfinished tools read {pages} pages");
    assert!(pages <= 20, "finding unfinished tools read {pages} pages: it reads every tool call's output");
}

/// A large chat database for the whole-app check (`tests/checks/idle_io.sh`),
/// written to `ATELIER_SEED_DB`: one long chat, copied under 30 ids.
#[test]
#[ignore = "run by tests/checks/idle_io.sh"]
fn seed_a_large_database() {
    let path = std::path::PathBuf::from(std::env::var("ATELIER_SEED_DB").expect("ATELIER_SEED_DB names the file"));
    let store = Store::open(&path).unwrap();
    a_long_chat(&store, "long-0", LONG_CHAT);
    let connection = store.connection();
    let tables: Vec<String> = connection
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    for table in tables {
        // Stored columns only: generated ones are worked out again.
        let columns: Vec<String> = connection
            .prepare(&format!("SELECT name FROM pragma_table_xinfo('{table}') WHERE hidden = 0"))
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let key = if table == "session" { "id" } else if columns.iter().any(|c| c == "session_id") { "session_id" } else { continue };
        let list = columns.join(",");
        let chosen = columns
            .iter()
            .map(|column| if column == key || column == "external_id" { "?1".to_string() } else { column.clone() })
            .collect::<Vec<_>>()
            .join(",");
        for copy in 1..30 {
            connection
                .execute(
                    &format!("INSERT OR IGNORE INTO {table} ({list}) SELECT {chosen} FROM {table} WHERE {key}='long-0'"),
                    [format!("long-{copy}")],
                )
                .unwrap();
        }
    }
    connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
}

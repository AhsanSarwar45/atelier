//! Every transcript item carries the timestamp of when it occurred.

use atelier::workbench::projection::fold_all;
use atelier::workbench::protocol::{Event, EventKind};
use atelier::workbench::store::Store;
use chrono::DateTime;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

fn event(kind: EventKind, seq: i64, at: &str, extra: Value) -> Event {
    let mut fields = Map::new();
    fields.insert("sessionId".into(), json!("chat-1"));
    fields.insert("seq".into(), json!(seq));
    fields.insert("at".into(), json!(at));
    if let Value::Object(map) = extra {
        fields.extend(map);
    }
    Event { kind, fields }
}

fn ms(rfc3339: &str) -> i64 {
    DateTime::parse_from_rfc3339(rfc3339)
        .unwrap()
        .timestamp_millis()
}

#[test]
fn projection_records_at_on_every_transcript_item_kind() {
    let events = vec![
        event(
            EventKind::MessageStarted,
            1,
            "2026-12-29T10:00:01Z",
            json!({ "messageId": "m-1", "role": "user" }),
        ),
        event(
            EventKind::ThinkingDelta,
            2,
            "2026-12-29T10:00:02Z",
            json!({ "messageId": "t-1", "text": "Checking files" }),
        ),
        event(
            EventKind::ToolStarted,
            3,
            "2026-12-29T10:00:03Z",
            json!({ "toolCallId": "tool-1", "name": "Read", "title": "Read README.md", "input": {} }),
        ),
        // A re-announcement must keep the call's original start timestamp.
        event(
            EventKind::ToolStarted,
            4,
            "2026-12-29T10:00:09Z",
            json!({ "toolCallId": "tool-1", "name": "Read", "title": "Read README.md", "input": {} }),
        ),
        event(
            EventKind::Note,
            5,
            "2026-12-29T10:00:04Z",
            json!({ "noteId": "n-1", "rank": "note", "kind": "retry", "text": "Retrying", "family": "waiting", "audience": "you" }),
        ),
        event(
            EventKind::AskPermission,
            6,
            "2026-12-29T10:00:05Z",
            json!({ "askId": "ask-1", "toolName": "Bash", "title": "Run tests", "options": [] }),
        ),
        event(
            EventKind::QuestionRequested,
            7,
            "2026-12-29T10:00:06Z",
            json!({ "requestId": "q-1", "blocking": true, "questions": [] }),
        ),
        event(
            EventKind::PlanProposed,
            8,
            "2026-12-29T10:00:07Z",
            json!({ "proposalId": "p-1", "markdown": "Plan body", "actions": [] }),
        ),
        event(
            EventKind::ProviderMessage,
            9,
            "2026-12-29T10:00:08Z",
            json!({ "signal": { "kind": "rate_limit", "phase": "active", "severity": "warning", "detail": "Slow down" } }),
        ),
        event(
            EventKind::Notice,
            10,
            "2026-12-29T10:00:10Z",
            json!({ "text": "Context compacted", "family": "memory", "audience": "you" }),
        ),
    ];

    let projection = fold_all(&events);
    let expected = [
        ("message", "m-1", "2026-12-29T10:00:01Z"),
        ("thinking", "t-1", "2026-12-29T10:00:02Z"),
        ("tool", "tool-1", "2026-12-29T10:00:03Z"),
        ("note", "n-1", "2026-12-29T10:00:04Z"),
        ("ask", "ask-1", "2026-12-29T10:00:05Z"),
        ("question", "q-1", "2026-12-29T10:00:06Z"),
        ("plan", "p-1", "2026-12-29T10:00:07Z"),
        ("provider_message", "provider-message-9", "2026-12-29T10:00:08Z"),
        ("notice", "notice-10", "2026-12-29T10:00:10Z"),
    ];

    for (kind, id, at) in expected {
        let item = projection
            .items()
            .iter()
            .find(|row| row["kind"] == kind && row["id"] == id)
            .unwrap_or_else(|| panic!("missing projected item {kind}:{id}"));
        assert_eq!(
            item["at"].as_i64(),
            Some(ms(at)),
            "projected {kind}:{id} did not record expected timestamp"
        );
    }
}

#[test]
fn store_backfills_missing_message_timestamps_from_message_table() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("workbench.db");
    let store = Store::open(&path).expect("store opens");

    let recorded_at = "2026-12-29T11:22:33Z";
    store
        .open_message("chat-legacy", "m-legacy", "assistant", recorded_at)
        .unwrap();

    // Simulate a pre-existing transcript_item stored before `at` was projected.
    let raw = Connection::open(&path).unwrap();
    raw.execute(
        "INSERT INTO transcript_item (session_id, item_key, position, updated_seq, visible, json)
         VALUES ('chat-legacy', 'message:m-legacy', 1, 1, 1, ?1)",
        [json!({
            "kind": "message",
            "id": "m-legacy",
            "role": "assistant",
            "text": "Earlier reply",
            "images": [],
            "comparisons": [],
            "widgets": [],
            "done": true,
            "parentId": null
        })
        .to_string()],
    )
    .unwrap();

    let page = store.transcript_items("chat-legacy", None, 40).unwrap();
    let item = page
        .items
        .iter()
        .find(|row| row["kind"] == "message" && row["id"] == "m-legacy")
        .expect("legacy message returned");
    assert_eq!(
        item["at"].as_i64(),
        Some(ms(recorded_at)),
        "legacy message should inherit timestamp from message table"
    );
}

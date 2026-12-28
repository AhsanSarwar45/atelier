//! What a chat's own record says has ended: the agent's reply, a subagent's
//! reply, and the work left running in the background.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::history;

/// How much of a record's end is read. A turn's closing rows are the last ones
/// written, so the end of the file is where the question is answered.
const TAIL_BYTES: u64 = 512 * 1024;

/// The rows at the end of a JSONL record, parsed. A missing file has none.
fn tail_rows(record: &Path) -> Vec<Value> {
    let Ok(mut file) = fs::File::open(record) else {
        return Vec::new();
    };
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let start = size.saturating_sub(TAIL_BYTES);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.split('\n');
    if start > 0 {
        // Cut mid-row.
        lines.next();
    }
    lines
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// The last row of a reply, if it is the reply's ending.
///
/// Claude writes each answer as `assistant` rows carrying the API's
/// `stop_reason`; a reply that is still going ends in `tool_use` or in the
/// `user` row that answers it, and anything that wakes the model again — the
/// person, or a task notification delivered to it — is a `user` row after the
/// ending. Checked on six real records on 2026-09-15: an `end_turn` row was
/// never followed by a new assistant message without a user row between, and
/// every record's last row matched whether its chat was working. A subagent's
/// rows are all marked as a sidechain; in the parent's record they are not the
/// parent's.
fn ending_row(rows: &[Value], subagent: bool) -> Option<&Value> {
    let last = rows.iter().rev().find(|row| {
        matches!(row["type"].as_str(), Some("assistant" | "user"))
            && (subagent || row["isSidechain"] != true)
    })?;
    if last["type"] != "assistant" {
        return None;
    }
    let reason = last["message"]["stop_reason"].as_str()?;
    (reason != "tool_use").then_some(last)
}

fn row_time(row: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(row["timestamp"].as_str()?)
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

fn row_words(row: &Value) -> Option<String> {
    let words = match &row["message"]["content"] {
        Value::String(text) => text.trim().to_string(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|block| block["type"] == "text")
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string(),
        _ => String::new(),
    };
    (!words.is_empty()).then_some(words)
}

type Ending = Option<(DateTime<Utc>, Option<String>)>;

/// A reply's ending and its last words, read again only when the file changed.
fn cached_ending(record: &Path, subagent: bool) -> Ending {
    static READ: LazyLock<Mutex<HashMap<PathBuf, (u64, Ending)>>> =
        LazyLock::new(Default::default);
    let size = fs::metadata(record).map(|m| m.len()).ok()?;
    let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((seen, ended)) = read.get(record) {
        if *seen == size {
            return ended.clone();
        }
    }
    let rows = tail_rows(record);
    let ended = ending_row(&rows, subagent).and_then(|row| Some((row_time(row)?, row_words(row))));
    read.insert(record.to_path_buf(), (size, ended.clone()));
    ended
}

/// When the record says the agent's reply ended, if its last word was an ending.
pub fn record_reply_ended_at(record: &Path) -> Option<DateTime<Utc>> {
    cached_ending(record, false).map(|(at, _)| at)
}

/// When a subagent's own record ended its reply, and what it last said.
pub fn subagent_reply(record: &Path, agent_id: &str) -> Ending {
    let stem = record.file_stem()?.to_str()?;
    let subagent = record
        .with_file_name(stem)
        .join("subagents")
        .join(format!("agent-{agent_id}.jsonl"));
    cached_ending(&subagent, true)
}

/// Every ending of background work the record's notices wrote, by task.
///
/// Read forward from where the last look stopped, so a long record is read
/// through once. The first notice for a task is its ending.
pub fn record_endings(record: &Path) -> HashMap<String, Value> {
    static READ: LazyLock<Mutex<HashMap<PathBuf, (u64, HashMap<String, Value>)>>> =
        LazyLock::new(Default::default);
    let Ok(size) = fs::metadata(record).map(|m| m.len()) else {
        return HashMap::new();
    };
    let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
    let (offset, endings) = read.entry(record.to_path_buf()).or_default();
    if size < *offset {
        // Rewritten.
        *offset = 0;
        endings.clear();
    }
    if size > *offset {
        if let Ok(mut file) = fs::File::open(record) {
            let mut bytes = Vec::new();
            if file.seek(SeekFrom::Start(*offset)).is_ok() && file.read_to_end(&mut bytes).is_ok() {
                // Only whole rows; a row being written is read next time.
                let whole = bytes.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
                let rows: Vec<Value> = String::from_utf8_lossy(&bytes[..whole])
                    .split('\n')
                    .filter_map(|line| serde_json::from_str(line).ok())
                    .collect();
                for notice in history::record_notices(&rows) {
                    if let Some(task) = notice["agentId"].as_str() {
                        endings.entry(task.to_string()).or_insert_with(|| notice.clone());
                    }
                }
                *offset += whole as u64;
            }
        }
    }
    endings.clone()
}

/// Where a backgrounded command writes, as its own tool result says.
///
/// Claude answers a command it sends to the background with "Output is being
/// written to: PATH." — whether the model asked for that or the command
/// outran its timeout.
pub fn output_file(tool_output: &str) -> Option<PathBuf> {
    let (_, rest) = tool_output.split_once("Output is being written to: ")?;
    let path = rest.split_whitespace().next()?.trim_end_matches('.');
    (!path.is_empty()).then(|| PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// When these rows say that the agent's reply ended.
    fn reply_ended_at(rows: &[Value]) -> Option<DateTime<Utc>> {
        ending_row(rows, false).and_then(row_time)
    }

    fn row(kind: &str, stop: Option<&str>, at: &str) -> Value {
        json!({"type":kind,"timestamp":at,"message":{"stop_reason":stop}})
    }

    #[test]
    fn a_reply_has_ended_only_when_its_last_word_is_an_ending() {
        let ended = [
            row("user", None, "2026-09-15T14:50:38Z"),
            row("assistant", Some("tool_use"), "2026-09-15T14:50:43Z"),
            row("user", None, "2026-09-15T14:51:48Z"),
            row("assistant", Some("end_turn"), "2026-09-15T14:51:54Z"),
            json!({"type":"system","subtype":"stop_hook_summary","timestamp":"2026-09-15T14:51:55Z"}),
            json!({"type":"queue-operation","operation":"enqueue","timestamp":"2026-09-15T15:03:54Z"}),
        ];
        assert_eq!(
            reply_ended_at(&ended).unwrap().to_rfc3339(),
            "2026-09-15T14:51:54+00:00"
        );
        // Calling a tool, answered by a tool, or woken again: still going.
        assert_eq!(reply_ended_at(&ended[..2]), None);
        assert_eq!(reply_ended_at(&ended[..3]), None);
        let mut woken = ended.to_vec();
        woken.push(row("user", None, "2026-09-15T15:04:00Z"));
        assert_eq!(reply_ended_at(&woken), None);
        // A subagent's row in the parent's record says nothing about the parent.
        let mut subagent = ended.to_vec();
        subagent.push(json!({"type":"user","isSidechain":true,"timestamp":"2026-09-15T15:05:00Z"}));
        assert!(reply_ended_at(&subagent).is_some());
    }

    #[test]
    fn a_subagent_reply_is_read_from_its_own_record_with_its_last_words() {
        let directory = tempfile::tempdir().unwrap();
        let record = directory.path().join("chat.jsonl");
        fs::write(&record, "").unwrap();
        let subagents = directory.path().join("chat").join("subagents");
        fs::create_dir_all(&subagents).unwrap();
        let mut last = row("assistant", Some("end_turn"), "2026-09-15T14:51:54Z");
        last["isSidechain"] = json!(true);
        last["message"]["content"] = json!([{"type":"text","text":"Found it."}]);
        fs::write(subagents.join("agent-a1.jsonl"), format!("{last}\n")).unwrap();
        let (_, words) = subagent_reply(&record, "a1").unwrap();
        assert_eq!(words.as_deref(), Some("Found it."));
        assert!(subagent_reply(&record, "a2").is_none());
    }

    #[test]
    fn notices_are_read_forward_as_the_record_grows() {
        let directory = tempfile::tempdir().unwrap();
        let record = directory.path().join("chat.jsonl");
        let notice = |task: &str, status: &str| {
            json!({"type":"queue-operation","operation":"enqueue","timestamp":"2026-09-15T15:03:54Z",
                "content":format!("<task-notification><task-id>{task}</task-id><status>{status}</status><summary>s</summary></task-notification>")})
        };
        fs::write(&record, format!("{}\n", notice("one", "completed"))).unwrap();
        assert_eq!(record_endings(&record)["one"]["state"], "done");
        let mut file = fs::OpenOptions::new().append(true).open(&record).unwrap();
        use std::io::Write;
        write!(file, "{}\n{{\"type\":\"queue-op", notice("two", "killed")).unwrap();
        let endings = record_endings(&record);
        assert_eq!(endings["two"]["state"], "stopped");
        assert_eq!(endings.len(), 2);
    }

    #[test]
    fn a_backgrounded_command_names_its_output_file() {
        assert_eq!(
            output_file("Command did not complete within its 120s timeout and was moved to the background (ID: bo5vybw2h). Output is being written to: /tmp/claude-1000/p/s/tasks/bo5vybw2h.output. To check interim output, use Read."),
            Some(PathBuf::from("/tmp/claude-1000/p/s/tasks/bo5vybw2h.output"))
        );
        assert_eq!(output_file("port 3471 free"), None);
    }

    #[test]
    fn a_record_is_read_from_its_end() {
        let directory = tempfile::tempdir().unwrap();
        let record = directory.path().join("chat.jsonl");
        let filler = format!("{}\n", json!({"type":"user","pad":"x".repeat(4096)}));
        let mut text = filler.repeat(200);
        text.push_str(&format!("{}\n", row("assistant", Some("end_turn"), "2026-09-15T14:51:54Z")));
        fs::write(&record, text).unwrap();
        assert!(record_reply_ended_at(&record).is_some());
        assert_eq!(record_reply_ended_at(&directory.path().join("missing.jsonl")), None);
    }
}

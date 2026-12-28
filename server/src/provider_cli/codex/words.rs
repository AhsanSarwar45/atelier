//! The words said in a thread, read from its rollout for the search.

use std::fs;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

use serde_json::{json, Value};

use super::history;
use crate::provider_cli::records::Place;

/// The words written after `from`, as the events a stored chat holds.
///
/// Only `response_item` rows are read: the user's words are written twice, once
/// there and once as an `event_msg`, and the rows that are neither are
/// reasoning, token counts and tool output. A line that is still being written
/// is left for the next reading.
pub fn said(rollout: &Path, from: Place) -> (Vec<Value>, Place) {
    let mut events = Vec::new();
    let Ok(mut file) = fs::File::open(rollout) else {
        return (events, from);
    };
    if file.seek(SeekFrom::Start(from.byte)).is_err() {
        return (events, from);
    }
    let mut reader = BufReader::new(file);
    let (mut offset, mut number) = (from.byte, from.line);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match reader.read_until(b'\n', &mut bytes) {
            Ok(read) if read > 0 && bytes.ends_with(b"\n") => {
                offset += read as u64;
                number += 1;
            }
            _ => break,
        }
        let number = number - 1;
        let Ok(line) = std::str::from_utf8(&bytes) else {
            continue;
        };
        if !line.contains("\"response_item\"") {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if row["type"] != "response_item" {
            continue;
        }
        let at = row["timestamp"].as_str().unwrap_or_default();
        let payload = &row["payload"];
        let id = format!("rollout:{number}");
        match payload["type"].as_str().unwrap_or_default() {
            "message" => {
                let role = payload["role"].as_str().unwrap_or_default();
                if role != "user" && role != "assistant" {
                    continue;
                }
                let said = payload["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|part| part["text"].as_str())
                    .filter(|words| {
                        !words.trim().is_empty()
                            && (role != "user" || !history::machine_context(words))
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                if said.is_empty() {
                    continue;
                }
                events.push(json!({"type":"message.started","messageId":id,"role":role,"at":at}));
                events.push(json!({"type":"text.delta","messageId":id,"text":said,"at":at}));
            }
            kind @ ("function_call" | "custom_tool_call" | "local_shell_call") => {
                let input = match (&payload["arguments"], &payload["input"], &payload["action"]) {
                    (Value::String(arguments), _, _) => serde_json::from_str::<Value>(arguments)
                        .ok()
                        .filter(Value::is_object)
                        .unwrap_or_else(|| json!({"command": arguments})),
                    (_, Value::String(input), _) => json!({"command": input}),
                    (_, _, action) if action.is_object() => action.clone(),
                    _ => json!({}),
                };
                let call = payload["call_id"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or(id);
                events.push(json!({
                    "type":"tool.started", "toolCallId":call,
                    "name":payload["name"].as_str().unwrap_or(kind),
                    "input":input, "at":at
                }));
            }
            _ => {}
        }
    }
    (events, Place { byte: offset, line: number })
}

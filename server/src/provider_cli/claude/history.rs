//! Read Claude Code's durable conversations without an SDK or a Node runtime.
//!
//! Claude writes append-only JSONL below `<config>/projects`.  The final line
//! may be incomplete while another process is writing it, so every reader is
//! deliberately best-effort: one malformed line never hides the conversation.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;
use uuid::Uuid;

use super::lines;
use crate::provider_cli::reader::LeftRunning;
use crate::workbench::liveness::output_file;

const KEPT: usize = 4_000;
const COMMAND_KEPT: usize = 20_000;
const IMAGE_KEPT: usize = 1_000_000;
const DEFAULT_WINDOW: i64 = 200_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeSessionSummary {
    pub session_id: String,
    pub last_modified: String,
    pub name: Option<String>,
    pub cwd: Option<PathBuf>,
    pub git_branch: Option<String>,
    pub last_spoke_at: Option<String>,
    pub programmatic: bool,
    pub record: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClaudeSettings {
    pub model: Option<String>,
    pub permission_mode: Option<String>,
    pub effort: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClaudeHistory {
    pub events: Vec<Value>,
    pub settings: ClaudeSettings,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub total_tokens: i64,
    pub context_used: Option<i64>,
    pub context_window: i64,
}

fn projects_dir(config: &Path) -> PathBuf {
    if config.file_name().is_some_and(|name| name == "projects") {
        config.to_path_buf()
    } else {
        config.join("projects")
    }
}

fn valid_session_id(id: &str) -> bool {
    Uuid::parse_str(id).is_ok()
}

/// Every row of a JSONL record, in the order it was written.
///
/// A record this app opens is measured in megabytes — five for one saved chat
/// of the manager's — and reading it is the largest single cost of opening
/// that chat. Lines are independent, so past a size where threads are worth
/// their setup the parsing is split across them and stitched back in order
/// (bw-t26l.20).
fn jsonl(path: &Path) -> Vec<Value> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    jsonl_rows(&text)
}

fn jsonl_rows(text: &str) -> Vec<Value> {
    const WORTH_SPLITTING: usize = 1 << 20;
    let parse = |line: &str| serde_json::from_str::<Value>(line.trim()).ok();
    let hands = std::thread::available_parallelism()
        .map(|hands| hands.get())
        .unwrap_or(1)
        .clamp(1, 8);
    if hands <= 1 || text.len() < WORTH_SPLITTING {
        return text.lines().filter_map(parse).collect();
    }
    let lines: Vec<&str> = text.lines().collect();
    let chunk = lines.len().div_ceil(hands).max(1);
    std::thread::scope(|scope| {
        let readers: Vec<_> = lines
            .chunks(chunk)
            .map(|slice| {
                scope.spawn(move || slice.iter().filter_map(|line| parse(line)).collect::<Vec<_>>())
            })
            .collect();
        readers
            .into_iter()
            .filter_map(|reader| reader.join().ok())
            .flatten()
            .collect()
    })
}

fn byte_window(path: &Path, from: i64, limit: usize) -> Vec<Value> {
    let Ok(mut file) = fs::File::open(path) else {
        return vec![];
    };
    let size = file.metadata().map(|m| m.len()).unwrap_or_default();
    let start = if from < 0 {
        size.saturating_sub((-from) as u64)
    } else {
        from as u64
    };
    if file.seek(SeekFrom::Start(start)).is_err() {
        return vec![];
    }
    let mut bytes = Vec::new();
    if file.take(limit as u64).read_to_end(&mut bytes).is_err() {
        return vec![];
    }
    if start > 0 {
        if let Some(newline) = bytes.iter().position(|b| *b == b'\n') {
            bytes.drain(..=newline);
        } else {
            return vec![];
        }
    }
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .collect()
}
/// Who sent the chat's first prompt, read forward from the top of the record
/// to that prompt and no further; `None` when the record does not say.
///
/// Not read off the head window. That window is 128 KB, and a chat an agent
/// drives opens with far more than that in front of its first prompt: the
/// owner's review chats begin with an 80 KB attachment row and a first prompt
/// of 80 KB more, so the window ended inside the prompt, the row was dropped
/// as unparsable, and the first prompt the rule ever saw was a tool result
/// further down with no authorship on it — 75 of them read as a person's
/// after bw-p61.16 had made the rule (bw-p61.17).
fn first_prompt_by_a_person(path: &Path) -> Option<bool> {
    const WITHIN: u64 = 8 * 1024 * 1024;
    let file = fs::File::open(path).ok()?;
    let reader = std::io::BufReader::new(file.take(WITHIN));
    for line in std::io::BufRead::lines(reader) {
        let Ok(line) = line else { break };
        let Ok(row) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if row["type"] == "user" && row["isMeta"] != true && row["isSidechain"] != true {
            return row["origin"]["kind"]
                .as_str()
                .map(|kind| kind == "human")
                .or_else(|| row["promptSource"].as_str().map(|source| source != "sdk"));
        }
    }
    None
}

fn edge_jsonl(path: &Path) -> (Vec<Value>, Vec<Value>) {
    let mut rows = byte_window(path, 0, 128 * 1024);
    let mut seen: HashSet<String> = rows.iter().map(Value::to_string).collect();
    let tail = byte_window(path, -(256 * 1024), 256 * 1024);
    for row in &tail {
        if seen.insert(row.to_string()) {
            rows.push(row.clone())
        }
    }
    (rows, tail)
}

fn human_spoke_at(row: &Value) -> Option<String> {
    (visible(row) && row["type"] == "user" && human_words(&message_text(&row["message"])))
        .then(|| as_nonempty(&row["timestamp"]))
        .flatten()
}

/// The newest thing the user said, read backwards in complete JSONL rows.
/// Long command output can put that row megabytes behind the file's end; a
/// fixed tail window silently turns the agent's last write into the user's
/// clock. Blocks are joined across their boundary and reading stops at the
/// first matching row, so the common case remains one bounded tail read.
///
/// `known` is what an earlier read found for the file's first `len` bytes,
/// when those bytes are known unchanged. A record only grows, so the search
/// then stops where that read ended rather than walking back megabytes of a
/// working turn again every time a line is added (bw-xeeqg.9).
fn last_spoke_at(path: &Path, tail: &[Value], known: Option<(u64, Option<String>)>) -> Option<String> {
    const BLOCK: u64 = 256 * 1024;
    if let Some(at) = tail.iter().rev().find_map(human_spoke_at) {
        return Some(at);
    }
    let mut file = fs::File::open(path).ok()?;
    let mut end = file.metadata().ok()?.len();
    // Back far enough past the old end to take in a line it cut through.
    let floor = known
        .as_ref()
        .map_or(0, |(len, _)| len.min(&end).saturating_sub(64 * 1024));
    let mut suffix = Vec::new();
    while end > floor {
        let start = end.saturating_sub(BLOCK).max(floor);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut bytes = vec![0; (end - start) as usize];
        file.read_exact(&mut bytes).ok()?;
        bytes.extend_from_slice(&suffix);
        let complete_from = if start == 0 {
            0
        } else if let Some(newline) = bytes.iter().position(|byte| *byte == b'\n') {
            suffix = bytes[..newline].to_vec();
            newline + 1
        } else {
            suffix = bytes;
            end = start;
            continue;
        };
        let text = String::from_utf8_lossy(&bytes[complete_from..]);
        if let Some(at) = text.lines().rev().find_map(|line| {
            serde_json::from_str::<Value>(line.trim())
                .ok()
                .and_then(|row| human_spoke_at(&row))
        }) {
            return Some(at);
        }
        end = start;
    }
    known.and_then(|(_, at)| at)
}

/// A fingerprint of the bytes just before `len`, to tell a record that only
/// grew from one rewritten.
fn seam(path: &Path, len: u64) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let start = len.saturating_sub(4096);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = vec![0; (len - start) as usize];
    file.read_exact(&mut bytes).ok()?;
    Some(format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&bytes)))
}

fn record_files(config: &Path) -> Vec<PathBuf> {
    let Ok(projects) = fs::read_dir(projects_dir(config)) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for project in projects.flatten() {
        let Ok(entries) = fs::read_dir(project.path()) else {
            continue;
        };
        found.extend(entries.flatten().filter_map(|entry| {
            let path = entry.path();
            let id = path.file_stem()?.to_str()?;
            (path.extension().is_some_and(|ext| ext == "jsonl") && valid_session_id(id))
                .then_some(path)
        }));
    }
    found
}

/// Every chat record under one account, for the search index, which reads
/// them all and would otherwise list the folder once per chat.
pub(crate) fn record_paths(config: &Path) -> Vec<PathBuf> {
    record_files(config)
}

/// The words of a record as the events a stored chat holds, without the
/// subagent records, costs and notices `read_history` also gathers: the search
/// index reads every record on the computer and wants only what was said.
pub(crate) fn searchable_events(record: &Path) -> Vec<Value> {
    transcript_events(&ordered_conversation(&jsonl(record), false), None)
}

/// When each call in a record was asked and answered, by its id, as the lines
/// that carried them are dated. A replay that cannot date its own events (ACP
/// `session/load` carries no times) reads the calls' times from here, or every
/// call it replays lasted no time at all (bw-iavgo.1).
pub fn call_times(record: &Path) -> HashMap<String, (Option<String>, Option<String>)> {
    let mut times: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    for row in jsonl(record) {
        let Some(at) = row["timestamp"].as_str() else {
            continue;
        };
        for block in row["message"]["content"].as_array().into_iter().flatten() {
            let (id, asked) = match block["type"].as_str() {
                Some("tool_use") => (block["id"].as_str(), true),
                Some("tool_result") => (block["tool_use_id"].as_str(), false),
                _ => continue,
            };
            let Some(id) = id else { continue };
            let entry = times.entry(id.to_string()).or_default();
            let slot = if asked { &mut entry.0 } else { &mut entry.1 };
            slot.get_or_insert_with(|| at.to_string());
        }
    }
    times
}

pub fn find_record(config: &Path, session_id: &str) -> Option<PathBuf> {
    if !valid_session_id(session_id) {
        return None;
    }
    // A chat moved to another project leaves a transcript in the old folder
    // that is never written again; the current one is the last written.
    record_files(config)
        .into_iter()
        .filter(|path| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| stem.eq_ignore_ascii_case(session_id))
        })
        .max_by_key(|path| fs::metadata(path).and_then(|meta| meta.modified()).ok())
}

fn as_nonempty(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn message_text(message: &Value) -> String {
    match message.get("content") {
        Some(Value::String(text)) => text.trim().to_string(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|block| block["type"] == "text")
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string(),
        _ => String::new(),
    }
}

fn visible(row: &Value) -> bool {
    matches!(row["type"].as_str(), Some("user" | "assistant"))
        && row["isMeta"] != true
        && row["isSidechain"] != true
        && row.get("teamName").is_none_or(Value::is_null)
}

fn recorded_entry(row: &Value) -> bool {
    matches!(
        row["type"].as_str(),
        Some("user" | "assistant" | "progress" | "system" | "attachment")
    ) && row["uuid"].is_string()
}

fn conversation_row(row: &Value, include_sidechains: bool) -> bool {
    matches!(row["type"].as_str(), Some("user" | "assistant"))
        && row["isMeta"] != true
        && (include_sidechains || row["isSidechain"] != true)
        && (include_sidechains || row.get("teamName").is_none_or(Value::is_null))
}

fn message_api_id(row: &Value) -> Option<&str> {
    (row["type"] == "assistant")
        .then(|| row["message"]["id"].as_str())
        .flatten()
}

/// Identity used only to coalesce a UUID-less provider echo with the same
/// logical row. Different turns with the same words remain distinct because
/// their provider timestamps differ; a row with neither identity nor time is
/// retained because guessing would be data loss.
fn identityless_message_key(row: &Value) -> Option<String> {
    let role = row["type"].as_str()?;
    let message = as_nonempty(&row["message"]["id"]);
    let at = as_nonempty(&row["timestamp"]);
    if message.is_none() && at.is_none() {
        return None;
    }
    Some(format!(
        "{role}\u{1f}{}\u{1f}{}\u{1f}{}",
        message.unwrap_or_default(),
        at.unwrap_or_default(),
        message_text(&row["message"]),
    ))
}

fn tool_result_row(row: &Value) -> bool {
    row["type"] == "user"
        && row["parentUuid"].is_string()
        && row["message"]["content"]
            .as_array()
            .is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "tool_result"))
}

/// Choose the canonical branch inside one uninterrupted context segment.
/// This is the native equivalent of the final Node reader's pinned Agent SDK
/// `getSessionMessages`: repair links, choose the newest valid leaf, walk its
/// ancestry, and place streamed assistant variants/results beside the
/// canonical assistant row they belong to.
fn latest_conversation(rows: &[Value], include_sidechains: bool) -> Vec<Value> {
    let mut by_id = HashMap::<String, Value>::new();
    let mut position = HashMap::<String, usize>::new();
    let mut insertion_order = Vec::new();
    for (index, row) in rows
        .iter()
        .enumerate()
        .filter(|(_, row)| recorded_entry(row))
    {
        let id = row["uuid"].as_str().unwrap().to_string();
        if !by_id.contains_key(&id) {
            insertion_order.push(id.clone());
        }
        by_id.insert(id.clone(), row.clone());
        position.insert(id, index);
    }
    // Normal Claude records carry UUIDs and take the graph path below. Keep
    // synthetic/legacy subagent transcripts useful when every row predates that
    // identity contract; file order is the only ordering information they
    // contain, and dropping them would erase the subagent altogether.
    if by_id.is_empty() {
        return rows
            .iter()
            .filter(|row| conversation_row(row, include_sidechains))
            .cloned()
            .collect();
    }

    let compact_rows = insertion_order
        .iter()
        .filter_map(|id| by_id.get(id))
        .filter(|row| row["type"] == "system" && row["subtype"] == "compact_boundary")
        .cloned()
        .collect::<Vec<_>>();
    for row in compact_rows {
        let metadata = row
            .get("compactMetadata")
            .or_else(|| row.get("compact_metadata"))
            .unwrap_or(&Value::Null);
        if let Some(preserved) = metadata.get("preservedMessages") {
            let uuids = preserved["uuids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>();
            let Some(anchor) = preserved["anchorUuid"].as_str() else {
                continue;
            };
            if uuids.is_empty() || uuids.iter().any(|id| !by_id.contains_key(id)) {
                continue;
            }
            let mut parent = anchor.to_string();
            for id in &uuids {
                by_id.get_mut(id).unwrap()["parentUuid"] = json!(parent);
                parent = id.clone();
            }
            let first = &uuids[0];
            let tail = uuids.last().unwrap().clone();
            for (id, candidate) in &mut by_id {
                if candidate["parentUuid"] == anchor && id != first {
                    candidate["parentUuid"] = json!(tail);
                }
            }
        } else if let Some(preserved) = metadata.get("preservedSegment") {
            let (Some(head), Some(anchor), Some(tail)) = (
                preserved["headUuid"].as_str(),
                preserved["anchorUuid"].as_str(),
                preserved["tailUuid"].as_str(),
            ) else {
                continue;
            };
            if let Some(entry) = by_id.get_mut(head) {
                entry["parentUuid"] = json!(anchor);
            }
            for (id, candidate) in &mut by_id {
                if candidate["parentUuid"] == anchor && id != head {
                    candidate["parentUuid"] = json!(tail);
                }
            }
        }
    }

    let parents = by_id
        .values()
        .filter_map(|row| row["parentUuid"].as_str().map(str::to_string))
        .collect::<HashSet<_>>();
    let mut candidates = Vec::<String>::new();
    for leaf in insertion_order.iter().filter(|id| !parents.contains(*id)) {
        let mut current = Some(leaf.clone());
        let mut seen = HashSet::new();
        while let Some(id) = current {
            if !seen.insert(id.clone()) {
                break;
            }
            let Some(row) = by_id.get(&id) else {
                break;
            };
            if matches!(row["type"].as_str(), Some("user" | "assistant")) {
                candidates.push(id);
                break;
            }
            current = row["parentUuid"].as_str().map(str::to_string);
        }
    }
    let preferred = candidates
        .iter()
        .filter(|id| {
            by_id
                .get(*id)
                .is_some_and(|row| conversation_row(row, include_sidechains))
        })
        .cloned()
        .collect::<Vec<_>>();
    let eligible = if preferred.is_empty() {
        &candidates
    } else {
        &preferred
    };
    let leaf = eligible
        .iter()
        .max_by_key(|id| position.get(*id).copied().unwrap_or_default())
        .cloned();
    let Some(leaf) = leaf else {
        return Vec::new();
    };

    let mut branch = Vec::new();
    let mut branch_ids = HashSet::new();
    let mut current = Some(leaf);
    while let Some(id) = current {
        if !branch_ids.insert(id.clone()) {
            break;
        }
        let Some(row) = by_id.get(&id) else {
            break;
        };
        branch.push(row.clone());
        current = row["parentUuid"].as_str().map(str::to_string);
    }
    branch.reverse();

    let mut canonical = HashMap::<String, String>::new();
    for row in &branch {
        if let (Some(message), Some(uuid)) = (message_api_id(row), row["uuid"].as_str()) {
            canonical.insert(message.to_string(), uuid.to_string());
        }
    }
    let mut variants = HashMap::<String, Vec<Value>>::new();
    let mut results = HashMap::<String, Vec<Value>>::new();
    for row in by_id.values() {
        if let Some(message) = message_api_id(row) {
            variants
                .entry(message.to_string())
                .or_default()
                .push(row.clone());
        } else if tool_result_row(row) {
            results
                .entry(row["parentUuid"].as_str().unwrap().to_string())
                .or_default()
                .push(row.clone());
        }
    }
    let mut additions = HashMap::<String, Vec<Value>>::new();
    let mut handled = HashSet::new();
    for row in branch.iter().filter(|row| row["type"] == "assistant") {
        let Some(message) = message_api_id(row) else {
            continue;
        };
        if !handled.insert(message.to_string()) {
            continue;
        }
        let mut extra_variants = variants
            .get(message)
            .into_iter()
            .flatten()
            .filter(|candidate| {
                candidate["uuid"]
                    .as_str()
                    .is_some_and(|id| !branch_ids.contains(id))
            })
            .cloned()
            .collect::<Vec<_>>();
        let mut extra_results = variants
            .get(message)
            .into_iter()
            .flatten()
            .filter_map(|variant| variant["uuid"].as_str())
            .flat_map(|id| results.get(id).into_iter().flatten())
            .filter(|candidate| {
                candidate["uuid"]
                    .as_str()
                    .is_some_and(|id| !branch_ids.contains(id))
            })
            .cloned()
            .collect::<Vec<_>>();
        extra_variants.sort_by(|left, right| {
            left["timestamp"]
                .as_str()
                .unwrap_or_default()
                .cmp(right["timestamp"].as_str().unwrap_or_default())
        });
        extra_results.sort_by(|left, right| {
            left["timestamp"]
                .as_str()
                .unwrap_or_default()
                .cmp(right["timestamp"].as_str().unwrap_or_default())
        });
        extra_variants.extend(extra_results);
        if let Some(canonical_id) = canonical.get(message) {
            additions.insert(canonical_id.clone(), extra_variants);
        }
    }

    let mut ordered = Vec::new();
    for row in branch {
        let id = row["uuid"].as_str().unwrap_or_default().to_string();
        ordered.push(row);
        if let Some(extra) = additions.remove(&id) {
            ordered.extend(extra);
        }
    }
    let mut selected = ordered
        .into_iter()
        .filter(|row| conversation_row(row, include_sidechains))
        .filter_map(|row| {
            let at = position.get(row["uuid"].as_str()?).copied()?;
            Some((at, row))
        })
        .collect::<Vec<_>>();
    let mut semantic = selected
        .iter()
        .filter_map(|(_, row)| identityless_message_key(row))
        .collect::<HashSet<_>>();
    // SDK and legacy hosts can append ordinary conversation rows without a
    // UUID beside UUID-bearing Claude Code rows. The graph has no edge by
    // which to discover them, but file position is still exact. Dropping them
    // was why mixed external transcripts opened with only the last few rows.
    //
    // Each is placed after the last row already ordered that precedes it in
    // the file, never by sorting the whole conversation into file order: the
    // work above exists precisely because file order is wrong for rows the
    // graph does know. A streamed variant and its result are written where the
    // stream happened to end and belong beside the message they are a variant
    // of, so re-sorting by position undid every placement it had just made
    // and put the retry ahead of the answer that replaced it (bw-t26l.20).
    for (at, row) in rows.iter().enumerate() {
        if row["uuid"].is_string() || !conversation_row(row, include_sidechains) {
            continue;
        }
        if identityless_message_key(row).is_some_and(|key| !semantic.insert(key)) {
            continue;
        }
        let after = selected
            .iter()
            .rposition(|(placed, _)| *placed < at)
            .map_or(0, |index| index + 1);
        selected.insert(after, (at, row.clone()));
    }
    selected.into_iter().map(|(_, row)| row).collect()
}

/// Claude's JSONL is an append-only graph split into context-sized segments.
/// A `compact_boundary` deliberately makes the following summary a new graph
/// root. The SDK reader returns only the newest root because that is exactly
/// what a model resume needs; using it once over the whole file in a history UI
/// permanently hides everything before the latest compaction.
///
/// Canonicalize each segment independently, then concatenate them in durable
/// file order. This retains the SDK's retry/variant selection within a context
/// while recovering the complete user-visible conversation in one linear pass.
fn ordered_conversation(rows: &[Value], include_sidechains: bool) -> Vec<Value> {
    let mut ordered = Vec::new();
    let mut seen = HashSet::new();
    let mut start = 0;
    for (index, row) in rows.iter().enumerate() {
        if row["type"] != "system" || row["subtype"] != "compact_boundary" {
            continue;
        }
        ordered.extend(
            latest_conversation(&rows[start..index], include_sidechains)
                .into_iter()
                .filter(|row| {
                    row["uuid"]
                        .as_str()
                        .is_none_or(|id| seen.insert(id.to_string()))
                }),
        );
        start = index;
    }
    ordered.extend(
        latest_conversation(&rows[start..], include_sidechains)
            .into_iter()
            .filter(|row| {
                row["uuid"]
                    .as_str()
                    .is_none_or(|id| seen.insert(id.to_string()))
            }),
    );
    ordered
}

fn human_words(text: &str) -> bool {
    let text = text.trim_start();
    !text.is_empty()
        && ![
            "<task-notification",
            "<system-reminder",
            "<local-command-",
            "<command-name",
            "<command-message",
            "<command-args",
            "<user-prompt-submit-hook",
            "<function_results",
            "<budget",
        ]
        .iter()
        .any(|opening| text.starts_with(opening))
}

/// When something last happened in the chat, as the record itself says.
///
/// Not the file's modification time. A record is rewritten for reasons that
/// are not the conversation — a compaction, a copy, a tool touching it — and a
/// chat nobody has spoken in since March then reports this afternoon. The rows
/// carry the truth and this app must read it there, the same way the ACP path
/// reads `SessionInfoUpdate.updatedAt` off the wire (bw-t26l.22).
fn last_happened_at(tail: &[Value]) -> Option<String> {
    tail.iter()
        .rev()
        .find_map(|row| row["timestamp"].as_str().map(str::to_string))
}

fn modified(path: &Path) -> String {
    let time = fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    DateTime::<Utc>::from(time).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[derive(Clone, Serialize, Deserialize)]
struct CachedSummary {
    len: u64,
    modified: SystemTime,
    summary: ClaudeSessionSummary,
    #[serde(default)]
    seam: Option<String>,
}

#[derive(Default)]
struct Summaries {
    known: HashMap<PathBuf, CachedSummary>,
    /// Something was learned that the file on disk does not hold yet.
    unsaved: bool,
    saved_at: Option<std::time::Instant>,
}

static SUMMARIES: OnceLock<Mutex<Summaries>> = OnceLock::new();

/// Where the summaries are kept between runs, when the app keeps them at all.
static SUMMARY_STORE: OnceLock<PathBuf> = OnceLock::new();

/// Keep what every record said in `store`, so a restart does not read them all.
///
/// Reading a record's summary means its first and last few hundred kilobytes
/// and, for some, several megabytes more to find the first prompt. Kept only in
/// memory, that was paid for every record on the machine at every start: the
/// first chat list after a restart read gigabytes to learn what the last run
/// already knew. A record is read again only when its size or clock moved
/// (bw-69sa.3).
pub fn keep_summaries_in(store: PathBuf) {
    let _ = SUMMARY_STORE.set(store);
}

fn summaries() -> &'static Mutex<Summaries> {
    SUMMARIES.get_or_init(|| {
        Mutex::new(Summaries {
            known: SUMMARY_STORE
                .get()
                .map(|store| load_summaries(store))
                .unwrap_or_default(),
            unsaved: false,
            saved_at: None,
        })
    })
}

fn load_summaries(store: &Path) -> HashMap<PathBuf, CachedSummary> {
    fs::read(store)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<(PathBuf, CachedSummary)>>(&bytes).ok())
        .map(|known| known.into_iter().collect())
        .unwrap_or_default()
}

/// Write what is known, leaving out records that have been removed. Written beside
/// and renamed over, so a reader never finds half a file.
fn save_summaries(store: &Path, known: &HashMap<PathBuf, CachedSummary>) -> std::io::Result<()> {
    let kept: Vec<(&PathBuf, &CachedSummary)> =
        known.iter().filter(|(path, _)| path.exists()).collect();
    let bytes = serde_json::to_vec(&kept)?;
    let beside = store.with_extension("json.part");
    fs::write(&beside, bytes)?;
    fs::rename(&beside, store)
}

fn saved_summaries() {
    let Some(store) = SUMMARY_STORE.get() else {
        return;
    };
    let mut summaries = summaries()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // A busy chat moves its record every few seconds; the file is rewritten
    // at most twice a minute for it. What a crash loses is only re-read.
    let recently = summaries
        .saved_at
        .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(30));
    if !summaries.unsaved || recently {
        return;
    }
    summaries.saved_at = Some(std::time::Instant::now());
    match save_summaries(store, &summaries.known) {
        Ok(()) => summaries.unsaved = false,
        Err(error) => tracing::warn!(%error, "could not cache Claude chat summaries"),
    }
}

fn cached_summary(path: PathBuf) -> Option<ClaudeSessionSummary> {
    let metadata = fs::metadata(&path).ok()?;
    let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    let cache = summaries();
    let earlier = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .known
        .get(&path)
        .cloned();
    if let Some(cached) = &earlier {
        if cached.len == metadata.len() && cached.modified == modified {
            return Some(cached.summary.clone());
        }
    }
    let known = earlier.filter(|cached| {
        cached.len < metadata.len()
            && cached.seam.is_some()
            && seam(&path, cached.len) == cached.seam
    });
    let summary = summary(
        path.clone(),
        known.map(|cached| (cached.len, cached.summary.last_spoke_at)),
    )?;
    let path_for_seam = path.clone();
    let mut cache = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.known.insert(
        path,
        CachedSummary {
            len: metadata.len(),
            modified,
            summary: summary.clone(),
            seam: seam(&path_for_seam, metadata.len()),
        },
    );
    cache.unsaved = true;
    Some(summary)
}

fn summary(path: PathBuf, known: Option<(u64, Option<String>)>) -> Option<ClaudeSessionSummary> {
    let session_id = path.file_stem()?.to_str()?.to_string();
    let (rows, tail) = edge_jsonl(&path);
    let mut cwd = None;
    let mut branch = None;
    let mut custom_title = None;
    let mut own_title = None;
    let mut summary = None;
    let mut first_prompt = None;
    let mut has_conversation = false;
    let mut has_primary_conversation = false;
    let mut started_by_a_person = None;
    for row in &rows {
        // The folder the chat was begun in, not the last one it wandered into.
        // A `cd` moves every later row's `cwd`, and a chat begun in the home
        // folder that once stepped into a project was filed under that project
        // for good. Claude keeps the record under the folder it was begun in
        // and resumes it only from there, so that is the chat's folder.
        cwd = cwd.or_else(|| as_nonempty(&row["cwd"]).map(PathBuf::from));
        branch = as_nonempty(&row["gitBranch"]).or(branch);
        custom_title = as_nonempty(&row["customTitle"]).or(custom_title);
        own_title = as_nonempty(&row["aiTitle"]).or(own_title);
        summary = as_nonempty(&row["summary"]).or(summary);
        if matches!(row["type"].as_str(), Some("user" | "assistant"))
            && row["isMeta"] != true
            && row.get("teamName").is_none_or(Value::is_null)
        {
            has_conversation = true;
            has_primary_conversation |= row["isSidechain"] != true;
        }
        // Who sent the chat's first prompt is who started the chat, and Claude
        // marks it: an ordinary conversation opens `origin.kind: human`, and
        // one an agent drove opens `promptSource: sdk`. Read once, off the
        // first prompt that is not a subagent's and not the tool talking to
        // itself; a record too old to carry either field says nothing here and
        // falls back to the sidechain reading below (bw-p61.16).
        if started_by_a_person.is_none()
            && row["type"] == "user"
            && row["isMeta"] != true
            && row["isSidechain"] != true
        {
            started_by_a_person = row["origin"]["kind"]
                .as_str()
                .map(|kind| kind == "human")
                .or_else(|| row["promptSource"].as_str().map(|source| source != "sdk"));
        }
        if first_prompt.is_none() && visible(row) && row["type"] == "user" {
            let text = message_text(&row["message"]);
            if human_words(&text) {
                first_prompt = Some(text);
            }
        }
    }
    // The first prompt itself, wherever in the file it is; the window's
    // reading stands only for a record whose first prompt says nothing.
    let started_by_a_person = first_prompt_by_a_person(&path).or(started_by_a_person);
    // Claude's resume index does not offer a record that contains only
    // initialization metadata. Keep explicitly titled/summarized records, but
    // do not turn every abandoned process start into an external chat row.
    if !has_conversation
        && custom_title.is_none()
        && own_title.is_none()
        && summary.is_none()
        && first_prompt.is_none()
    {
        return None;
    }
    Some(ClaudeSessionSummary {
        session_id,
        last_modified: last_happened_at(&tail).unwrap_or_else(|| modified(&path)),
        // A name someone set for this chat, then the name the chat made for
        // itself, and only for a chat that has neither, one of ours cut down
        // from what was asked. Claude titles its own conversations now; naming
        // one "Reply Exactly READY" when it calls itself "READY" is the app
        // talking over it (bw-t26l.20).
        name: custom_title.or(own_title).or_else(|| {
            summary
                .as_deref()
                .and_then(crate::workbench::metadata::conversation_title)
                .or_else(|| {
                    first_prompt
                        .as_deref()
                        .and_then(crate::workbench::metadata::conversation_title)
                })
        }),
        cwd,
        git_branch: branch,
        last_spoke_at: last_spoke_at(&path, &tail, known),
        // Agent-SDK child sessions are sidechains throughout, and that was the
        // whole rule until it was measured: on the user's own data it caught
        // none of the 512 review and harness chats filling Corsetta's list,
        // because a chat an agent drives is a top-level session with ordinary
        // primary messages. Authorship is the question, and the first prompt
        // answers it directly. The sidechain reading stays as the fallback for
        // a record that does not say (bw-p61.16).
        programmatic: match started_by_a_person {
            Some(person) => !person,
            None => has_conversation && !has_primary_conversation,
        },
        record: path,
    })
}

/// List all Claude conversations whose recorded cwd is the project or one of
/// its worktrees.  Scanning records rather than guessing Claude's escaped
/// directory name also survives changes to that private encoding.
pub fn list_sessions(
    config: &Path,
    project: Option<&Path>,
    include_programmatic: bool,
) -> Vec<ClaudeSessionSummary> {
    let mut sessions: Vec<_> = record_files(config)
        .into_iter()
        .filter_map(cached_summary)
        .filter(|session| include_programmatic || !session.programmatic)
        .filter(|session| {
            project.is_none_or(|project| {
                session
                    .cwd
                    .as_deref()
                    .is_some_and(|cwd| cwd == project || cwd.starts_with(project))
            })
        })
        .collect();
    sessions.sort_by(|a, b| b.last_modified.cmp(&a.last_modified));
    saved_summaries();
    sessions
}

fn cut(text: String, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text;
    }
    let byte = text
        .char_indices()
        .nth(limit)
        .map(|(at, _)| at)
        .unwrap_or(text.len());
    let omitted = text.chars().count() - limit;
    format!("{}\n… and {omitted} more characters", &text[..byte])
}

fn trim_value(value: &Value, depth: usize, key: &str) -> Value {
    match value {
        Value::String(text) => Value::String(cut(
            text.clone(),
            if key == "command" { COMMAND_KEPT } else { KEPT },
        )),
        Value::Array(values) if depth > 0 => Value::Array(
            values
                .iter()
                .map(|value| trim_value(value, depth - 1, key))
                .collect(),
        ),
        Value::Object(values) if depth > 0 => Value::Object(
            values
                .iter()
                .map(|(key, value)| (key.clone(), trim_value(value, depth - 1, key)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

fn measured(data: Option<&str>) -> String {
    let bytes = data.map_or(0, |data| (data.len() * 3 + 2) / 4);
    if bytes >= 1024 {
        format!("{} KB", (bytes as f64 / 1024.0).round() as usize)
    } else {
        format!("{bytes} bytes")
    }
}

fn result_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .map(|block| match block["type"].as_str() {
                Some("text") => block["text"].as_str().unwrap_or_default().to_string(),
                Some("image") => format!(
                    "[{}, {}]",
                    block["source"]["media_type"].as_str().unwrap_or("image"),
                    measured(block["source"]["data"].as_str())
                ),
                Some(kind) => format!("[{kind}]"),
                None => "[unknown]".into(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn result_images(content: &Value) -> Vec<Value> {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| {
            if block["type"] != "image" {
                return None;
            }
            let source = block.get("source")?;
            let mime = source["media_type"].as_str().unwrap_or("image/*");
            let data_url = match source["type"].as_str()? {
                "base64" => format!("data:{mime};base64,{}", source["data"].as_str()?),
                "url" => source["url"].as_str()?.to_string(),
                _ => return None,
            };
            Some(json!({
                "mime": mime,
                "dataUrl": data_url,
                "alt": "Agent-produced image"
            }))
        })
        .collect()
}

fn result_image_events(call_id: &str, images: Vec<Value>, parent: Option<&str>) -> Vec<Value> {
    if images.is_empty() {
        return Vec::new();
    }
    let message_id = format!("{call_id}:images");
    let mut started = json!({
        "type":"message.started", "messageId":message_id, "role":"assistant"
    });
    if let Some(parent) = parent {
        started["parentToolCallId"] = json!(parent);
    }
    let mut events = vec![started];
    events.extend(images.into_iter().map(|image| {
        let mut event = json!({"type":"image", "messageId":message_id, "image":image});
        if let Some(parent) = parent {
            event["parentToolCallId"] = json!(parent);
        }
        event
    }));
    let mut completed = json!({"type":"message.completed", "messageId":message_id});
    if let Some(parent) = parent {
        completed["parentToolCallId"] = json!(parent);
    }
    events.push(completed);
    events
}

fn message_id(row: &Value, index: usize) -> String {
    as_nonempty(&row["uuid"])
        .or_else(|| as_nonempty(&row["message"]["id"]))
        .unwrap_or_else(|| format!("claude-message-{index}"))
}

fn images(message: &Value) -> (String, Vec<Value>) {
    let mut text = message_text(message);
    let mut images = Vec::new();
    let mut undrawn = Vec::new();
    for block in message["content"].as_array().into_iter().flatten() {
        if block["type"] != "image" {
            continue;
        }
        let mime = block["source"]["media_type"]
            .as_str()
            .unwrap_or("image/png");
        let data = block["source"]["data"].as_str();
        if block["source"]["type"] == "base64"
            && data.is_some_and(|data| data.len() <= IMAGE_KEPT)
        {
            images.push(json!({
                "mime": mime,
                "dataUrl": format!("data:{mime};base64,{}", data.unwrap()),
                "alt": format!("Image {}", images.len() + 1)
            }));
        } else {
            undrawn.push(format!("[{mime}, {}]", measured(data)));
        }
    }
    if !images.is_empty() || !undrawn.is_empty() {
        text = text
            .lines()
            .filter_map(|line| {
                if !line.contains("[Image #") {
                    return Some(line.to_string());
                }
                let mut out = line.to_string();
                while let Some(start) = out.find("[Image #") {
                    let Some(end) = out[start..].find(']') else {
                        break;
                    };
                    out.replace_range(start..start + end + 1, "");
                }
                (!out.trim().is_empty()).then(|| out.trim().to_string())
            })
            .chain(undrawn)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string();
    }
    (text, images)
}

#[derive(Clone, Default)]
struct Usage {
    input: i64,
    fresh: i64,
    cache_write: i64,
    cache_read: i64,
    output: i64,
    thinking: i64,
    total: i64,
    context: Option<i64>,
    window: i64,
}

fn usage(rows: &[Value]) -> Usage {
    let mut out = Usage {
        window: DEFAULT_WINDOW,
        ..Usage::default()
    };
    let mut seen = HashSet::new();
    for (index, row) in rows.iter().enumerate() {
        if let Some(window) = row["context_usage"]["raw_max_tokens"]
            .as_i64()
            .filter(|n| *n > 0)
        {
            out.window = window;
        }
        let message = &row["message"];
        let fields = &message["usage"];
        if !fields.is_object() {
            continue;
        }
        let fresh = fields["input_tokens"].as_i64().unwrap_or_default();
        let cache_write = fields["cache_creation_input_tokens"]
            .as_i64()
            .unwrap_or_default();
        let cache_read = fields["cache_read_input_tokens"]
            .as_i64()
            .unwrap_or_default();
        let input = fresh + cache_write + cache_read;
        let output = fields["output_tokens"].as_i64().unwrap_or_default();
        let thinking = fields["output_tokens_details"]["thinking_tokens"]
            .as_i64()
            .unwrap_or_default();
        if input + output > 0 {
            out.context = Some(input + output);
        }
        let key = as_nonempty(&message["id"]).unwrap_or_else(|| format!("line-{index}"));
        if seen.insert(key) {
            out.input += input;
            out.fresh += fresh;
            out.cache_write += cache_write;
            out.cache_read += cache_read;
            out.output += output;
            out.thinking += thinking;
            out.total += input + output;
        }
    }
    out
}

fn split_json(usage: &Usage) -> Value {
    json!({"input":usage.fresh,"cacheWrite":usage.cache_write,"cacheRead":usage.cache_read,"output":usage.output,"thinking":usage.thinking,"total":usage.total})
}
fn plus_usage(to: &mut Usage, from: &Usage) {
    to.fresh += from.fresh;
    to.cache_write += from.cache_write;
    to.cache_read += from.cache_read;
    to.input += from.input;
    to.output += from.output;
    to.thinking += from.thinking;
    to.total += from.total;
}

/// What each subagent of this chat spent, and the model it spent it on.
///
/// Their turns are written to a file apiece beside the record and appear in
/// none of its own rows, so a reading that stops at the record undercounts a
/// chat that delegated by everything it delegated (bw-t26l.20).
fn subagent_spend(record: &Path) -> Vec<(Usage, String)> {
    let Some(stem) = record.file_stem().and_then(|stem| stem.to_str()) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(record.with_file_name(stem).join("subagents")) else {
        return Vec::new();
    };
    let mut spent = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("agent-") && name.ends_with(".jsonl"))
        {
            continue;
        }
        let rows = jsonl(&path);
        let one = usage(&rows);
        if one.total == 0 {
            continue;
        }
        let model = rows
            .iter()
            .find_map(|row| as_nonempty(&row["message"]["model"]))
            .unwrap_or_else(|| "unnamed".into());
        spent.push((one, model));
    }
    spent
}

/// Exact all-time token arithmetic used by the former sidecar: each assistant
/// turn is counted once by message id, subagents come from their own records,
/// and cache/thinking categories remain separate for the token inspector.
pub fn token_spend(record: &Path) -> Option<Value> {
    let rows = jsonl(record);
    if rows.is_empty() {
        return None;
    }
    let own = usage(&rows);
    if own.total == 0 {
        return None;
    }
    let mut subagents = Usage::default();
    let mut subagent_count = 0i64;
    let mut models: HashMap<String, (Usage, i64)> = HashMap::new();
    let mut seen = HashSet::new();
    let mut turns = 0i64;
    for (index, row) in rows.iter().enumerate() {
        let message = &row["message"];
        if !message["usage"].is_object() {
            continue;
        }
        let key = as_nonempty(&message["id"]).unwrap_or_else(|| format!("line-{index}"));
        if !seen.insert(key) {
            continue;
        }
        let one = usage(std::slice::from_ref(row));
        if one.total == 0 {
            continue;
        }
        turns += 1;
        let model = as_nonempty(&message["model"]).unwrap_or_else(|| "unnamed".into());
        let entry = models.entry(model).or_default();
        plus_usage(&mut entry.0, &one);
        entry.1 += 1;
    }
    for (spent, model) in subagent_spend(record) {
        subagent_count += 1;
        plus_usage(&mut subagents, &spent);
        plus_usage(&mut models.entry(model).or_default().0, &spent);
    }
    let mut total = Usage::default();
    plus_usage(&mut total, &own);
    plus_usage(&mut total, &subagents);
    let tool_calls = rows
        .iter()
        .flat_map(|row| row["message"]["content"].as_array().into_iter().flatten())
        .filter(|block| block["type"] == "tool_use")
        .count();
    let forgettings = rows
        .iter()
        .filter(|row| row["isCompactSummary"] == true)
        .count();
    let mut model_rows:Vec<_>=models.into_iter().filter(|(_, (spend,_))|spend.total>0).map(|(model,(spend,turns))|json!({"model":model,"spend":split_json(&spend),"turns":turns})).collect();
    model_rows
        .sort_by_key(|row| std::cmp::Reverse(row["spend"]["total"].as_i64().unwrap_or_default()));
    Some(
        json!({"own":split_json(&own),"subagents":split_json(&subagents),"total":split_json(&total),"turns":turns,"toolCalls":tool_calls,"forgettings":forgettings,"subagentCount":subagent_count,"models":model_rows}),
    )
}

fn settings(rows: &[Value]) -> ClaudeSettings {
    let mut found = ClaudeSettings::default();
    for row in rows {
        found.permission_mode = as_nonempty(&row["permissionMode"]).or(found.permission_mode);
        if row["type"] == "assistant" && row["isSidechain"] != true {
            found.effort = as_nonempty(&row["effort"]).or(found.effort);
            found.model = as_nonempty(&row["message"]["model"])
                .filter(|model| model != "<synthetic>")
                .or(found.model);
        }
    }
    found
}

/**
 * A tool's answer, read for the work it handed off rather than for its words.
 *
 * The SDK reports where backgrounded work went in the tool result, in the
 * same shape on both paths: over ACP as
 * `_meta.claudeCode.toolResponse`, and in the transcript as `toolUseResult`. A
 * shell command left running names a `backgroundTaskId`; everything else the
 * SDK launches asynchronously reports `status: "async_launched"` beside its
 * `taskId` and `taskType`. Measured 2026-09-03 against the pinned adapter and
 * the record it wrote, on a turn that left one command running and launched one
 * workflow (bw-t26l.20).
 *
 * A subagent is launched by this same road and already has a row from the call
 * that sent it, so it is excluded here: two rows for one task is
 * the panel counting it twice.
 */
/**
 * The SDK's notification that backgrounded work has ended, read from the prompt
 * it queues for itself.
 *
 * ACP does not carry it: the notification is injected into the SDK's prompt queue,
 * answered by the model in ordinary prose, and nothing structured about it ever
 * reaches a client. The record keeps the block whole, which is the only place a
 * reader can be told the command it left running is done (bw-t26l.20).
 */
fn task_notification(text: &str) -> Option<Value> {
    let text = text.trim();
    if !text.starts_with("<task-notification>") {
        return None;
    }
    let field = |name: &str| -> Option<String> {
        let open = format!("<{name}>");
        let close = format!("</{name}>");
        let from = text.find(&open)? + open.len();
        let to = text[from..].find(&close)? + from;
        Some(text[from..to].trim().to_string())
    };
    let task = field("task-id").filter(|task| !task.is_empty())?;
    // No `<status>` is not an ending. A watch (the SDK's Monitor tool) writes a
    // notification for every event it relays, with a `<summary>` and an
    // `<event>` and no status at all; read as a finish, a monitor was marked
    // failed the first time it had something to say (measured 2026-09-06 on
    // a record with seven such rows, bw-3cmk.1).
    let status = field("status")?;
    // The SDK writes `completed` on success, `killed` for one the user
    // stopped, and names the fault in the summary for the rest (bw-3cmk.1).
    let state = match status.as_str() {
        "completed" => "done",
        "killed" => "stopped",
        _ => "failed",
    };
    Some(json!({
        "type":"agent.finished", "agentId":task, "state":state,
        "result":field("summary").unwrap_or_default(),
        "seconds":0, "tokens":0, "calls":0, "model":Value::Null
    }))
}

/**
 * Every completion the SDK recorded for background work, read from the
 * transcript's queue rows.
 *
 * Read on the enqueue alone: the same block is written again when the prompt
 * is delivered and again when it is removed, and a row cannot finish three
 * times (measured 2026-09-03, bw-t26l.20). Dated by the row, so an ending
 * read back later is not dated by the moment it was read.
 */
pub fn record_notices(rows: &[Value]) -> Vec<Value> {
    rows.iter()
        .filter(|row| row["type"] == "queue-operation" && row["operation"] == "enqueue")
        .filter_map(|row| {
            let mut finished = task_notification(row["content"].as_str()?)?;
            if let Some(at) = as_nonempty(&row["timestamp"]) {
                finished["at"] = json!(at);
            }
            Some(finished)
        })
        .collect()
}

/**
 * Whether a notice is about a subagent rather than a shell or a watch.
 *
 * A subagent's ending reaches the panel with its own last words — over ACP as
 * `subagent_state_update`, on import from the subagent's own record — and the
 * SDK's one-line notification for it (`Agent "…" finished`) arriving afterwards would
 * overwrite that result. Subagent notifications are identified by the summary the SDK
 * writes, the only place the notice says what kind of work it was: shells say
 * `Background command "…"`, watches `Monitor …` (measured 2026-09-06 across
 * 55 notices, bw-3cmk.1).
 */
pub fn about_a_subagent(notice: &Value) -> bool {
    notice["result"]
        .as_str()
        .is_some_and(|summary| summary.starts_with("Agent \""))
}

/// The work a call's answer says it left running, none for a subagent, which
/// has a row of its own.
pub fn handed_off(answer: &Value) -> Option<LeftRunning> {
    let shell = as_nonempty(&answer["backgroundTaskId"]);
    let launched = answer["status"]
        .as_str()
        .filter(|status| *status == "async_launched")
        .and_then(|_| as_nonempty(&answer["taskId"]));
    let task = shell.clone().or(launched)?;
    let task_type = answer["taskType"]
        .as_str()
        .unwrap_or(if shell.is_some() { "shell" } else { "task" })
        .to_string();
    if task_type.contains("agent") {
        return None;
    }
    let workflow = task_type.contains("workflow");
    let kind = if workflow {
        "run"
    } else if task_type.contains("monitor") || task_type.contains("watch") {
        "watch"
    } else if shell.is_some() || task_type.contains("shell") || task_type.contains("bash") {
        "command"
    } else {
        "run"
    };
    // Its own words for it first — a workflow's summary says what the run is
    // for, which the script carrying it does not. For a shell command the
    // call's title IS the command, which is what a reader looks for it by.
    let what = ["summary", "workflowName", "description", "name"]
        .into_iter()
        .find_map(|field| as_nonempty(&answer[field]));
    let task_type = if workflow { crate::provider_cli::tasks::WORKFLOW.into() } else { task_type };
    Some(LeftRunning { id: task, kind, what, task_type })
}

/// A call's answer, dated by the line that carried it when that line says.
fn completed(call_id: &str, ok: bool, output: String, ended: Option<String>) -> Value {
    let written_to = output_file(&output);
    let mut event = json!({
        "type":"tool.completed", "toolCallId":call_id, "ok":ok,
        "output":cut(output, KEPT)
    });
    if let Some(file) = written_to {
        event["backgroundOutput"] = json!(file);
    }
    if let Some(at) = ended {
        event["at"] = json!(at);
    }
    event
}

fn transcript_events(rows: &[Value], parent: Option<&str>) -> Vec<Value> {
    let mut results = HashMap::new();
    // The tool's answer in full, beside the words of it: what the words say
    // about work handed to the background is prose, and this is the fact.
    let mut answers: HashMap<String, Value> = HashMap::new();
    for row in rows {
        for block in row["message"]["content"].as_array().into_iter().flatten() {
            if block["type"] == "tool_result" {
                if let Some(id) = block["tool_use_id"].as_str() {
                    results.insert(
                        id.to_string(),
                        (
                            result_text(&block["content"]),
                            block["is_error"] != true,
                            result_images(&block["content"]),
                            // When the answer was written, which is when the
                            // call ended: the call's own line only says when
                            // it began, so a completion dated by it lasted no
                            // time at all (bw-iavgo.1).
                            row["timestamp"].as_str().map(str::to_string),
                        ),
                    );
                    if row["toolUseResult"].is_object() {
                        answers.insert(id.to_string(), row["toolUseResult"].clone());
                    }
                }
            }
        }
    }
    let mut events = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let from = events.len();
        let nested = parent.is_some()
            && matches!(row["type"].as_str(), Some("user" | "assistant"))
            && row["isMeta"] != true
            && row.get("teamName").is_none_or(Value::is_null);
        if !visible(row) && !nested {
            continue;
        }
        let role = row["type"].as_str().unwrap();
        let id = message_id(row, index);
        let (text, images) = images(&row["message"]);
        if human_words(&text) || !images.is_empty() {
            let mut opened = json!({"type":"message.started", "messageId":id, "role":role});
            if let Some(parent) = parent {
                opened["parentToolCallId"] = json!(parent);
            }
            events.push(opened);
            events.extend(
                images
                    .into_iter()
                    .map(|image| json!({"type":"image", "messageId":id, "image":image})),
            );
            let read = lines::message(role, &text, true);
            if !read.text.is_empty() {
                events.push(json!({"type":"text.delta", "messageId":id, "text":read.text}));
            }
            let mut ended = json!({"type":"message.completed", "messageId":id});
            read.end(&mut ended);
            events.push(ended);
            if role == "assistant" {
                // A row the SDK marked as an error, and only such a
                // row. Reading the words for a condition is a guess about one
                // vendor's habits and it belongs where the vendor has already
                // said something went wrong: run over every assistant row, it
                // filed an answer that discussed a limit — or signing in, or a
                // context window — as that condition, and replaced the answer
                // on the page with a notice naming it (bw-7pfr). The SDK writes
                // `isApiErrorMessage` on the rows that are errors; the live
                // path reads the ACP error for the same reason.
                if parent.is_none() && row["isApiErrorMessage"] == true {
                    if let Some(signal) = crate::workbench::sdk_error_text::condition("claude", &text) {
                        // Drawn beside the row it was read from, never in place
                        // of it: `sourceMessageId` meant "delete this message",
                        // and nothing may mean that (bw-by3w).
                        events.push(json!({"type":"provider.message","signal":signal}));
                    }
                }
                for widget in crate::workbench::media::widget_specs(&text) {
                    events.push(json!({"type":"widget","messageId":id,"widget":widget}));
                }
                if let Some(cwd) = rows.iter().find_map(|row| as_nonempty(&row["cwd"])) {
                    for comparison in
                        crate::workbench::media::comparison_specs(&text, Path::new(&cwd))
                    {
                        events.push(
                            json!({"type":"image.compare","messageId":id,"comparison":comparison}),
                        );
                    }
                }
            }
        }
        for block in row["message"]["content"].as_array().into_iter().flatten() {
            if block["type"] != "tool_use" {
                continue;
            }
            let Some(call_id) = block["id"].as_str() else {
                continue;
            };
            let Some(name) = block["name"].as_str() else {
                continue;
            };
            let input = trim_value(&block["input"], 4, "");
            let mut started = json!({"type":"tool.started", "toolCallId":call_id, "title":name, "parentToolCallId":parent});
            super::reader::call(name, input.as_object().cloned().unwrap_or_default().into()).put(&mut started);
            events.push(started);
            // A record being written can end at `tool_use`. No result means
            // the command is still running, not that it failed with empty
            // output. The follower will append the completion when the
            // matching `tool_result` lands.
            if let Some((output, ok, images, ended)) = results.remove(call_id) {
                events.push(completed(call_id, ok, output, ended));
                events.extend(result_image_events(call_id, images, parent));
            }
            // Work the call handed off rather than did. Only the chat's own
            // calls: the panel this feeds is the chat's, and a subagent's
            // background work belongs inside the subagent's own conversation.
            if parent.is_none() {
                let said = as_nonempty(&block["input"]["command"])
                    .or_else(|| as_nonempty(&block["input"]["description"]))
                    .unwrap_or_else(|| name.to_string());
                if let Some(left) = answers.get(call_id).and_then(handed_off) {
                    events.push(left.row(call_id, &said));
                }
            }
        }
        // Every row of a Claude record says when it happened. Say it, or the
        // events read out of a record are dated by the moment this app got
        // round to reading them, and a chat worked in this morning and noticed
        // this afternoon reads as if the user had just spoken (bw-t26l.22).
        if let Some(at) = row["timestamp"].as_str() {
            for event in &mut events[from..] {
                if let Some(object) = event.as_object_mut() {
                    object.entry("at").or_insert_with(|| json!(at));
                }
            }
        }
    }
    // Incremental following often receives the result in a later byte window
    // than its tool_use. Emit that completion by identity even when this
    // window does not repeat the start; the durable reducer joins it to the
    // row already on screen.
    let mut unmatched = results.into_iter().collect::<Vec<_>>();
    unmatched.sort_by(|a, b| a.0.cmp(&b.0));
    for (call_id, (output, ok, images, ended)) in unmatched {
        events.push(completed(&call_id, ok, output, ended));
        events.extend(result_image_events(&call_id, images, parent));
    }
    events
}

#[derive(Clone)]
struct SubagentFacts {
    tool_call_id: Option<String>,
    first_at: String,
    events: Vec<Value>,
    finish: Value,
    /// What this subagent spent, counted while its file was already open.
    spent: Usage,
    /// How long the file was when it was read, for the follower's cursor.
    size: u64,
}

fn subagent_id(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    Some(name.strip_prefix("agent-")?.strip_suffix(".jsonl")?.to_string())
}

/// Every row of one subagent record, and the byte just past the last of them —
/// where a tail picks up. A final line without its newline counts when it is
/// a whole row; one still being written is left for the tail.
fn subagent_rows(path: &Path) -> Option<(Vec<Value>, u64)> {
    Some(whole_rows(&fs::read_to_string(path).ok()?))
}

fn whole_rows(text: &str) -> (Vec<Value>, u64) {
    let mut through = text.rfind('\n').map_or(0, |newline| newline + 1);
    let last = text[through..].trim();
    if !last.is_empty() && serde_json::from_str::<serde::de::IgnoredAny>(last).is_ok() {
        through = text.len();
    }
    (jsonl_rows(&text[..through]), through as u64)
}

/// A subagent's own conversation, its rows under `parent`.
pub(super) fn subagent_transcript(path: &Path, parent: &str) -> Vec<Value> {
    transcript_events(&ordered_conversation(&jsonl(path), true), Some(parent))
}

fn subagent_facts(path: &Path) -> Option<SubagentFacts> {
    let agent_id = subagent_id(path)?;
    let (rows, size) = subagent_rows(path)?;
    Some(subagent_facts_from(path, agent_id, &rows, size))
}

/// The whole rows in only the first `size` bytes of a subagent's file, and the
/// byte just past them.
fn subagent_rows_up_to(path: &Path, size: u64) -> Option<(Vec<Value>, u64)> {
    let mut bytes = Vec::new();
    fs::File::open(path).ok()?.take(size).read_to_end(&mut bytes).ok()?;
    Some(whole_rows(&String::from_utf8_lossy(&bytes)))
}

/// Whether a raw record line holds a tool result for one of `calls`, judged
/// from the bytes of each `"tool_use_id"` value without parsing the line.
pub(super) fn names_a_result_for(line: &[u8], calls: &HashSet<String>) -> bool {
    const KEY: &[u8] = b"\"tool_use_id\"";
    let mut rest = line;
    while let Some(at) = rest.windows(KEY.len()).position(|window| window == KEY) {
        rest = &rest[at + KEY.len()..];
        let value = rest
            .iter()
            .position(|byte| *byte == b'"')
            .map(|open| &rest[open + 1..])
            .and_then(|value| {
                let close = value.iter().position(|byte| *byte == b'"')?;
                std::str::from_utf8(&value[..close]).ok()
            });
        if value.is_some_and(|id| calls.contains(id)) {
            return true;
        }
    }
    false
}

fn subagent_facts_from(path: &Path, agent_id: String, rows: &[Value], size: u64) -> SubagentFacts {
    let conversation = ordered_conversation(rows, true);
    let meta_path = path.with_file_name(format!("agent-{agent_id}.meta.json"));
    let meta: Value = fs::read_to_string(meta_path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let tool = as_nonempty(&meta["toolUseId"]);
    let (model, effort) = subagent_settings(&conversation);
    let first = rows.iter().find_map(|row| as_nonempty(&row["timestamp"]));
    let last = rows
        .iter()
        .rev()
        .find_map(|row| as_nonempty(&row["timestamp"]));
    let seconds = first
        .as_deref()
        .and_then(|first| DateTime::parse_from_rfc3339(first).ok())
        .zip(
            last.as_deref()
                .and_then(|last| DateTime::parse_from_rfc3339(last).ok()),
        )
        .map(|(first, last)| (last - first).num_seconds().max(0))
        .unwrap_or_default();
    let spent = usage(rows);
    let calls = conversation
        .iter()
        .flat_map(|row| row["message"]["content"].as_array().into_iter().flatten())
        .filter(|block| block["type"] == "tool_use")
        .count();
    let result = conversation
        .iter()
        .rev()
        .filter(|row| row["type"] == "assistant")
        .map(|row| message_text(&row["message"]))
        .find(|text| !text.is_empty())
        .and_then(|text| text.lines().next().map(str::to_string));
    let under = tool.as_deref().unwrap_or(&agent_id);
    let mut events = vec![json!({
        "type":"agent.started", "agentId":agent_id, "toolCallId":tool,
        "kind":"subagent", "what":as_nonempty(&meta["description"]).and_then(|text| text.lines().next().map(str::to_string)).unwrap_or_default(),
        "agentType":as_nonempty(&meta["agentType"]), "model":model, "effort":effort
    })];
    events.extend(transcript_events(&conversation, Some(under)));
    events.push(json!({
        "type":"agent.progress", "agentId":agent_id, "state":"running",
        "seconds":seconds, "tokens":spent.total, "calls":calls, "model":model,
        "effort":effort
    }));
    let finish = json!({
        "type":"agent.finished", "agentId":agent_id,
        "seconds":seconds, "tokens":spent.total, "calls":calls,
        "model":model, "effort":effort, "result":result
    });
    SubagentFacts {
        tool_call_id: tool,
        first_at: first.unwrap_or_default(),
        events,
        finish,
        spent,
        size,
    }
}

/// The model and effort a subagent runs on, from its own replies. Claude writes
/// both on every assistant row of the subagent's record; a stand-in reply the
/// kit writes itself names `<synthetic>` and no effort.
fn subagent_settings(rows: &[Value]) -> (Option<String>, Option<String>) {
    let mut model = None;
    let mut effort = None;
    for row in rows.iter().filter(|row| row["type"] == "assistant") {
        if model.is_none() {
            model = as_nonempty(&row["message"]["model"]).filter(|model| model != "<synthetic>");
        }
        if effort.is_none() {
            effort = as_nonempty(&row["effort"]);
        }
        if model.is_some() && effort.is_some() {
            break;
        }
    }
    (model, effort)
}

/// The model and effort one subagent runs on, from its own record: its first
/// reply names them, and the chat's record and the ACP messages do not.
pub fn settings_of_subagent(record: &Path, agent: &str) -> Option<(String, Option<String>)> {
    let subagents = record.with_file_name(record.file_stem()?).join("subagents");
    first_settings(&subagents.join(format!("agent-{agent}.jsonl")))
}

/// A subagent file read only up to its first reply that names a model.
fn first_settings(path: &Path) -> Option<(String, Option<String>)> {
    use std::io::BufRead;
    let file = fs::File::open(path).ok()?;
    for line in std::io::BufReader::new(file).lines() {
        let line = line.ok()?;
        if !line.contains("\"assistant\"") {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(&line) else { continue };
        if row["type"] != "assistant" {
            continue;
        }
        if let Some(model) = as_nonempty(&row["message"]["model"]).filter(|model| model != "<synthetic>") {
            return Some((model, as_nonempty(&row["effort"])));
        }
    }
    None
}

pub(super) fn tool_outcomes(rows: &[Value]) -> HashMap<String, bool> {
    let mut outcomes = HashMap::new();
    for row in rows {
        for block in row["message"]["content"].as_array().into_iter().flatten() {
            if block["type"] == "tool_result" {
                if let Some(id) = block["tool_use_id"].as_str() {
                    outcomes.insert(id.to_string(), block["is_error"] != true);
                }
            }
        }
    }
    outcomes
}

/// Whether a saved chat ever sent work off to a subagent.
///
/// The bundled claude ACP adapter cannot replay that. On `session/load` it
/// suppresses every `Task`/`Agent` call, meaning to send `subagent_spawned` in
/// its place, but it only knows a subagent from transcript entries that carry a
/// `parent_tool_use_id` — and this Claude writes subagent transcripts to a
/// `subagents/` directory instead, never inline. So the calls vanish and no
/// subagent takes their place. A chat that delegated is read here rather than
/// through ACP; one that did not replays faithfully (bw-t26l.20).
pub fn delegates_work(record: &Path) -> bool {
    if let Some(stem) = record.file_stem().and_then(|stem| stem.to_str()) {
        let dir = record.with_file_name(stem).join("subagents");
        if fs::read_dir(dir).is_ok_and(|mut entries| entries.any(|entry| entry.is_ok())) {
            return true;
        }
    }
    // Every open of a chat asks this; the record is read from where the
    // last answer stopped, not from its first line (`record_scan`).
    super::record_scan::delegated(record)
}

/// Read every subagent record beside one chat, several at a time.
///
/// A chat that delegated has a file per subagent, and this app's own reproduction
/// has twenty-six of them totalling twelve megabytes. Read one after another
/// they were most of the time a saved chat took to open, on a machine with
/// nothing else to do with its other cores (bw-t26l.20).
fn subagent_records(record: &Path) -> Vec<SubagentFacts> {
    let Some(stem) = record.file_stem().and_then(|stem| stem.to_str()) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(record.with_file_name(stem).join("subagents")) else {
        return Vec::new();
    };
    let paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    let hands = std::thread::available_parallelism()
        .map(|hands| hands.get())
        .unwrap_or(1)
        .clamp(1, 8)
        .min(paths.len().max(1));
    if hands <= 1 {
        return paths.iter().filter_map(|path| subagent_facts(path)).collect();
    }
    let chunk = paths.len().div_ceil(hands);
    std::thread::scope(|scope| {
        let readers: Vec<_> = paths
            .chunks(chunk)
            .map(|slice| scope.spawn(move || slice.iter().filter_map(|path| subagent_facts(path)).collect::<Vec<_>>()))
            .collect();
        readers
            .into_iter()
            .filter_map(|reader| reader.join().ok())
            .flatten()
            .collect()
    })
}

/// Every subagent turn beside one chat, and what those subagents spent.
///
/// Both, from one reading. The spend used to come from a second walk of the
/// same directory (`subagent_spend`), so importing a chat that had delegated
/// parsed its subagents' records twice — twelve megabytes twice, on a chat this
/// app's own tests open (bw-t26l.20).
fn subagent_events(facts: Vec<SubagentFacts>, outcomes: &HashMap<String, bool>) -> (Vec<Value>, i64) {
    let mut subagents = Vec::with_capacity(facts.len());
    let mut delegated = 0i64;
    for mut subagent in facts {
        delegated += subagent.spent.total;
        if let Some(ok) = subagent
            .tool_call_id
            .as_ref()
            .and_then(|call| outcomes.get(call))
        {
            subagent.finish["state"] = json!(if *ok { "done" } else { "failed" });
            subagent.events.push(subagent.finish);
        }
        subagents.push((subagent.first_at, subagent.events));
    }
    subagents.sort_by(|a, b| a.0.cmp(&b.0));
    (
        subagents.into_iter().flat_map(|(_, events)| events).collect(),
        delegated,
    )
}

/// Incremental view of the subagent records beside one externally-owned chat.
///
/// Claude writes a detached subagent's turns into its own JSONL. The parent file
/// contains only the dispatch and its eventual result, so following only that
/// file loses every child turn. A tick lists and stats the subagent directory and
/// opens only files whose size changed, reading each from where the last tick
/// stopped; normalized events are content-addressed so a growing file does not
/// replay its already-seen prefix.
///
/// This runs four times a second for every chat another process holds. It
/// used to read and parse every subagent file in full on each tick before
/// looking at its size — one chat with 127 MB of subagents kept the server
/// reading 550 MB a second, and the churn got it killed for memory pressure
/// (bw-ifjt.1).
pub struct SubagentFollower {
    record: PathBuf,
    sizes: HashMap<String, u64>,
    calls: HashMap<String, String>,
    outcomes: HashMap<String, bool>,
    ended: HashSet<String>,
    seen: HashSet<String>,
    /// The rows so far of each subagent being written, and where its file was
    /// read up to. A subagent sent to work in the background has its result
    /// the moment it starts and goes on writing, so being settled is no sign
    /// a file is done; one quiet for a minute gives its rows back instead.
    tails: HashMap<String, SubagentTail>,
    /// Subagents whose dispatch call is not known yet. Claude may write the
    /// `meta.json` naming it after the transcript stops growing, so these are
    /// asked again each tick until it appears.
    unnamed: HashSet<String>,
    /// Each subagent's latest summary, so settling one never reopens its file.
    finishes: HashMap<String, Value>,
    /// Subagents known only by their file size when following began. The rows
    /// their files contained then were imported already; they are read, to be told apart from
    /// new ones, only if the file ever grows. An old chat's subagents never do.
    unread: HashMap<String, u64>,
    #[cfg_attr(not(test), allow(dead_code))]
    bytes_read: u64,
}

struct SubagentTail {
    tail: crate::workbench::external::LineTail,
    rows: Vec<Value>,
    grew_at: std::time::Instant,
}

/// How long a subagent's file may sit unchanged before its rows are released.
const TAIL_KEPT: std::time::Duration = std::time::Duration::from_secs(60);

/// The dispatch call a subagent's `meta.json` names, if it has been written.
fn subagent_call(path: &Path, agent: &str) -> Option<String> {
    let meta = fs::read_to_string(path.with_file_name(format!("agent-{agent}.meta.json"))).ok()?;
    as_nonempty(&serde_json::from_str::<Value>(&meta).ok()?["toolUseId"])
}

impl SubagentFollower {
    fn new(record: &Path, outcomes: HashMap<String, bool>) -> Self {
        Self {
            record: record.to_path_buf(),
            sizes: HashMap::new(),
            calls: HashMap::new(),
            outcomes,
            ended: HashSet::new(),
            seen: HashSet::new(),
            tails: HashMap::new(),
            unnamed: HashSet::new(),
            finishes: HashMap::new(),
            unread: HashMap::new(),
            bytes_read: 0,
        }
    }

    /// Follow a chat whose record and subagents were imported already.
    ///
    /// Every open of a chat starts one of these, so it reads no subagent file
    /// and does not parse the chat's own record: one chat here has a 758 MB
    /// record and 218 subagents, and parsing them all took ten seconds and
    /// three gigabytes on each open. A subagent is known by its size and the
    /// call its `meta.json` names; the outcomes of those calls are found by
    /// scanning the record for their ids, from where the last scan of it
    /// stopped (`record_scan`).
    pub fn after_import(record: &Path) -> Self {
        let mut follower = Self::new(record, HashMap::new());
        for path in follower.paths() {
            let Some(agent) = subagent_id(&path) else {
                continue;
            };
            let Ok(size) = fs::metadata(&path).map(|meta| meta.len()) else {
                continue;
            };
            follower.sizes.insert(agent.clone(), size);
            follower.unread.insert(agent.clone(), size);
            match subagent_call(&path, &agent) {
                Some(call) => {
                    follower.calls.insert(call, agent);
                }
                None => {
                    follower.unnamed.insert(agent);
                }
            }
        }
        let wanted = follower.calls.keys().cloned().collect();
        follower.outcomes = super::record_scan::outcomes(record, &wanted);
        for (call, agent) in &follower.calls {
            if follower.outcomes.contains_key(call) {
                follower.ended.insert(agent.clone());
            }
        }
        follower
    }

    /// The events a subagent's file contained when following began, marked seen so that a
    /// file growing later gives only what is new. The file's rows up to that
    /// size are the ones the import already stored.
    ///
    /// Those rows are then stored as the subagent's tail, so its growth is read
    /// from where they end rather than the file being read again.
    fn seen_up_to(&mut self, path: &Path, agent: &str, size: u64) {
        let Some((rows, through)) = subagent_rows_up_to(path, size) else {
            return;
        };
        self.bytes_read += through;
        let mut subagent = subagent_facts_from(path, agent.to_string(), &rows, through);
        let mut tail = crate::workbench::external::LineTail::new(path);
        tail.seek(through);
        self.tails.insert(
            agent.to_string(),
            SubagentTail { tail, rows, grew_at: std::time::Instant::now() },
        );
        for event in &subagent.events {
            self.seen.insert(crate::workbench::protocol::record_event_id_at(
                event,
                crate::workbench::store::CLAUDE_IMPORT_RECIPE,
            ));
        }
        if let Some(ok) = subagent
            .tool_call_id
            .as_ref()
            .and_then(|call| self.outcomes.get(call))
        {
            subagent.finish["state"] = json!(if *ok { "done" } else { "failed" });
            self.seen.insert(crate::workbench::protocol::record_event_id_at(
                &subagent.finish,
                crate::workbench::store::CLAUDE_IMPORT_RECIPE,
            ));
        }
    }

    /// A provider rewrite follows a transcript reset, so all current subagent
    /// rows must be emitted into the new generation rather than treated as an
    /// already-imported prefix.
    pub fn after_reset(record: &Path) -> Self {
        Self::new(record, tool_outcomes(&jsonl(record)))
    }

    fn subagent_dir(&self) -> Option<PathBuf> {
        let stem = self.record.file_stem()?;
        Some(self.record.with_file_name(stem).join("subagents"))
    }

    fn paths(&self) -> Vec<PathBuf> {
        let Some(Ok(entries)) = self.subagent_dir().map(fs::read_dir) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("agent-") && name.ends_with(".jsonl"))
            })
            .collect()
    }

    /// One subagent's facts after its file grew: its new lines on top of the
    /// rows already stored, or the whole file the first time or after a rewrite.
    fn grown(&mut self, path: &Path, agent: &str) -> Option<SubagentFacts> {
        let mut stored = self.tails.remove(agent);
        if let Some(subagent) = stored.as_mut() {
            match subagent.tail.grown() {
                Ok(growth) if !growth.rewritten => {
                    self.bytes_read += growth.bytes_read;
                    subagent.rows.extend(
                        growth
                            .lines
                            .iter()
                            .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok()),
                    );
                }
                _ => stored = None,
            }
        }
        let mut subagent = match stored {
            Some(subagent) => subagent,
            None => {
                let (rows, through) = subagent_rows(path)?;
                self.bytes_read += fs::metadata(path).map(|meta| meta.len()).unwrap_or(through);
                let mut tail = crate::workbench::external::LineTail::new(path);
                tail.seek(through);
                SubagentTail { tail, rows, grew_at: std::time::Instant::now() }
            }
        };
        subagent.grew_at = std::time::Instant::now();
        let size = subagent.tail.through_line();
        let facts = subagent_facts_from(path, agent.to_string(), &subagent.rows, size);
        self.tails.insert(agent.to_string(), subagent);
        Some(facts)
    }

    /// The summary a subagent settles with, reading its file only if no tick
    /// has seen it yet.
    fn finish_of(&mut self, agent: &str) -> Option<Value> {
        if let Some(finish) = self.finishes.get(agent) {
            return Some(finish.clone());
        }
        let path = self.subagent_dir()?.join(format!("agent-{agent}.jsonl"));
        let subagent = subagent_facts(&path)?;
        self.bytes_read += subagent.size;
        self.finishes.insert(agent.to_string(), subagent.finish.clone());
        Some(subagent.finish)
    }

    /// New child transcript/progress events, then completions that must follow
    /// the parent `tool.completed` events supplied by this same beat.
    pub fn poll(&mut self, parent_events: &[Value]) -> (Vec<Value>, Vec<Value>) {
        for event in parent_events {
            if event["type"] == "tool.completed" {
                if let (Some(call), Some(ok)) =
                    (event["toolCallId"].as_str(), event["ok"].as_bool())
                {
                    self.outcomes.insert(call.to_string(), ok);
                }
            } else if event["type"] == "agent.finished" {
                if let Some(agent) = event["agentId"].as_str() {
                    self.ended.insert(agent.to_string());
                }
            }
        }

        let mut updates = Vec::new();
        for path in self.paths() {
            let Some(agent) = subagent_id(&path) else {
                continue;
            };
            let Ok(size) = fs::metadata(&path).map(|meta| meta.len()) else {
                continue;
            };
            if self.sizes.get(&agent) == Some(&size) {
                if self.unnamed.contains(&agent) {
                    if let Some(call) = subagent_call(&path, &agent) {
                        self.unnamed.remove(&agent);
                        self.calls.insert(call, agent);
                    }
                }
                continue;
            }
            if let Some(seeded) = self.unread.remove(&agent) {
                self.seen_up_to(&path, &agent, seeded);
            }
            let Some(subagent) = self.grown(&path, &agent) else {
                continue;
            };
            self.sizes.insert(agent.clone(), size);
            self.finishes.insert(agent.clone(), subagent.finish.clone());
            if let Some(call) = &subagent.tool_call_id {
                self.unnamed.remove(&agent);
                self.calls.insert(call.clone(), agent.clone());
            } else {
                self.unnamed.insert(agent.clone());
            }
            for event in &subagent.events {
                if self.ended.contains(&agent) && event["type"] == "agent.progress" {
                    continue;
                }
                let id = crate::workbench::protocol::record_event_id_at(
                    event,
                    crate::workbench::store::CLAUDE_IMPORT_RECIPE,
                );
                if self.seen.insert(id) {
                    updates.push(event.clone());
                }
            }
        }

        let mut finished = Vec::new();
        for (call, agent) in self.calls.clone() {
            let Some(ok) = self.outcomes.get(&call).copied() else {
                continue;
            };
            if !self.ended.insert(agent.clone()) {
                continue;
            }
            let Some(mut finish) = self.finish_of(&agent) else {
                self.ended.remove(&agent);
                continue;
            };
            finish["state"] = json!(if ok { "done" } else { "failed" });
            let id = crate::workbench::protocol::record_event_id_at(
                &finish,
                crate::workbench::store::CLAUDE_IMPORT_RECIPE,
            );
            if self.seen.insert(id) {
                finished.push(finish);
            }
        }
        self.tails.retain(|_, subagent| subagent.grew_at.elapsed() < TAIL_KEPT);
        (updates, finished)
    }
}

pub fn read_history(record: &Path) -> ClaudeHistory {
    // This is the deliberate import boundary, not list discovery and not a
    // follower tick. Read the provider record once, off the request path. The
    // durable event store pages the normalized transcript; truncating here
    // would give external chats a different, permanently incomplete history.
    // The chat's own record and its subagents' are separate files with nothing
    // to say to each other until both are read, so read them at the same time.
    let (rows, facts) = std::thread::scope(|scope| {
        let reading = scope.spawn(|| subagent_records(record));
        let rows = jsonl(record);
        (rows, reading.join().unwrap_or_default())
    });
    let spent = usage(&rows);
    let conversation = ordered_conversation(&rows, false);
    let mut events = transcript_events(&conversation, None);
    let (subagents, delegated) = subagent_events(facts, &tool_outcomes(&rows));
    events.extend(subagents);
    // The endings of shells and watches, which live in queue rows that are not
    // part of the conversation and were read by nobody here: a chat reopened
    // after its build finished showed the build still running (bw-3cmk.1).
    // Subagents already ended above, with their own last words.
    events.extend(
        record_notices(&rows)
            .into_iter()
            .filter(|notice| !about_a_subagent(notice)),
    );
    crate::provider_cli::tasks::fill_endings(&super::Claude, record, &mut events);
    if let Some(used) = spent.context {
        events.push(json!({"type":"context", "used":used, "window":spent.window}));
    }
    // What the chat spent includes what its subagents spent:
    // the chip this feeds says "including subagents", and a live chat's own
    // figure already counts them. Their turns are in none of these rows
    // (bw-t26l.20).
    if spent.total > 0 || delegated > 0 {
        events.push(json!({
            "type":"cost", "cost":{"kind":"tokens", "input":spent.input,
            "output":spent.output, "total":spent.total.saturating_add(delegated),
            "delegated":delegated}
        }));
    }
    ClaudeHistory {
        events,
        settings: settings(&rows),
        input_tokens: spent.input,
        output_tokens: spent.output,
        total_tokens: spent.total,
        context_used: spent.context,
        context_window: spent.window,
    }
}

/// Give a complete Claude-record replay the same stable identity at every
/// ingestion boundary. Opening, resuming, and following must not mint three
/// identities for the same provider event.
pub fn identified_replay(events: Vec<Value>, external_id: &str) -> Vec<Value> {
    events
        .into_iter()
        .map(|mut event| {
            let event_id = crate::workbench::protocol::provider_record_event_id("claude", &event);
            if let Some(object) = event.as_object_mut() {
                object.insert(
                    "providerEvent".into(),
                    json!({
                        "provider":"claude", "threadId":external_id,
                        "eventId":event_id, "delivery":"replay"
                    }),
                );
            }
            event
        })
        .collect()
}

/// Normalize a bounded tail window. The external follower owns byte cursors;
/// this function deliberately knows nothing about, and never opens, the full
/// record behind those newly appended lines.
pub fn replay_lines(lines: &[String]) -> Vec<Value> {
    let rows = lines
        .iter()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect::<Vec<_>>();
    let mut events = transcript_events(&rows, None);
    // Settings are conversation facts, not transport state. External Claude
    // can change them while Atelier only follows the JSONL record, so publish
    // the same pin event the native driver publishes. The durable actor owns
    // persistence and provider-event identity drops unchanged observations.
    let observed = settings(&rows);
    if observed.model.is_some() || observed.permission_mode.is_some() || observed.effort.is_some() {
        events.push(json!({
            "type":"session.pinned",
            "model":observed.model,
            "permissionMode":observed.permission_mode,
            "effort":observed.effort
        }));
    }
    // External Claude sessions report subagent lifecycle in system rows beside
    // the conversation.  A follower must translate these just as the native
    // driver does or a running subagent becomes an anonymous command until the
    // chat is reopened and its subagent record imported.
    // And the other end of backgrounded work: nothing on the wire ever says a
    // command left running has ended, because the SDK only notifies itself: it
    // adds a `<task-notification>` to its own prompt queue, and that queue is
    // recorded in the transcript.
    events.extend(record_notices(&rows));
    for row in &rows {
        if row["type"] != "system" {
            continue;
        }
        match row["subtype"].as_str() {
            Some("thinking_tokens") => events.push(json!({
                "type":"thinking.progress","tokens":row["estimated_tokens"]
            })),
            Some("task_started") => events.push(json!({
                "type":"agent.started","agentId":row["task_id"],
                "toolCallId":row.get("tool_use_id").cloned().unwrap_or(Value::Null),
                "kind":"subagent","what":row.get("description").cloned().unwrap_or(json!("")),
                "agentType":row.get("agent_type").cloned().unwrap_or(Value::Null),"model":Value::Null
            })),
            Some("task_progress") if row["tool_use_id"].is_string() => events.push(json!({
                "type":"agent.progress","agentId":row["task_id"],
                "seconds":row["usage"]["duration_ms"].as_i64().unwrap_or_default()/1000,
                "doing":row.get("summary").cloned().unwrap_or(Value::Null),
                "tokens":row["usage"]["total_tokens"],"calls":row["usage"]["tool_uses"]
            })),
            Some("task_notification") => events.push(json!({
                "type":"agent.finished","agentId":row["task_id"],
                "state":if row["status"]=="failed"{"failed"}else{"done"},
                "seconds":row["usage"]["duration_ms"].as_i64().unwrap_or_default()/1000,
                "tokens":row["usage"]["total_tokens"],"calls":row["usage"]["tool_uses"],
                "model":row.get("model").cloned().unwrap_or(Value::Null),
                "result":row.get("summary").cloned().unwrap_or(Value::Null)
            })),
            _ => {}
        }
    }
    events
}

#[cfg(test)]
mod tests {
    /// A call read out of a record ends when its answer was written, not when
    /// it was asked: dated by the asking line, every imported command lasted
    /// no time at all (bw-iavgo.1).
    #[test]
    fn an_imported_call_ends_when_its_answer_was_written() {
        let rows = vec![
            json!({"type":"assistant","timestamp":"2026-10-13T12:00:00Z","message":{"role":"assistant",
                "content":[{"type":"tool_use","id":"t","name":"Bash","input":{"command":"sleep 45"}}]}}),
            json!({"type":"user","timestamp":"2026-10-13T12:00:45Z","message":{"role":"user",
                "content":[{"type":"tool_result","tool_use_id":"t","content":"done"}]}}),
        ];
        let events = super::transcript_events(&rows, None);
        let at = |kind: &str| {
            events
                .iter()
                .find(|event| event["type"] == kind)
                .map(|event| event["at"].clone())
                .unwrap()
        };
        assert_eq!(at("tool.started"), json!("2026-10-13T12:00:00Z"));
        assert_eq!(at("tool.completed"), json!("2026-10-13T12:00:45Z"));

        // The answer alone, its call read in an earlier window.
        let events = super::transcript_events(&rows[1..], None);
        assert_eq!(events[0]["type"], "tool.completed");
        assert_eq!(events[0]["at"], json!("2026-10-13T12:00:45Z"));
    }

    /// A record that only grew is searched back for the user's last words
    /// only as far as the last search reached; one rewritten is searched whole
    /// (bw-xeeqg.9).
    #[test]
    fn a_grown_record_is_searched_only_where_it_grew() {
        let directory = tempfile::tempdir().unwrap();
        let record = directory.path().join("11111111-1111-4111-8111-111111111111.jsonl");
        let said = |at: &str, text: &str| {
            json!({"type":"user","cwd":"/work","timestamp":at,"message":{"role":"user","content":text}})
                .to_string()
                + "\n"
        };
        // Agent rows long enough to put the prompt well behind the tail window.
        let working = |count: usize| {
            let row = json!({"type":"assistant","cwd":"/work","timestamp":"2026-09-27T00:00:01Z",
                "message":{"role":"assistant","content":[{"type":"tool_use","id":"t","name":"Bash",
                "input":{"command":"x".repeat(10_000)}}]}})
            .to_string()
                + "\n";
            row.repeat(count)
        };
        fs::write(&record, said("2026-09-27T00:00:00Z", "Build it") + &working(60)).unwrap();
        let spoke = |path: &Path| cached_summary(path.to_path_buf()).unwrap().last_spoke_at;
        assert_eq!(spoke(&record).as_deref(), Some("2026-09-27T00:00:00Z"));

        // Grown: the old answer stands without the old bytes being searched.
        // Proven by changing a byte the search would have had to read to
        // find the prompt, under a seam that still matches.
        let mut file = fs::OpenOptions::new().append(true).open(&record).unwrap();
        std::io::Write::write_all(&mut file, working(40).as_bytes()).unwrap();
        drop(file);
        let text = fs::read_to_string(&record).unwrap();
        fs::write(&record, text.replacen("2026-09-27T00:00:00Z", "2026-09-27T00:00:09Z", 1)).unwrap();
        assert_eq!(spoke(&record).as_deref(), Some("2026-09-27T00:00:00Z"));

        // New words from the user are found in what was added.
        let mut file = fs::OpenOptions::new().append(true).open(&record).unwrap();
        std::io::Write::write_all(&mut file, (said("2026-09-27T00:05:00Z", "Now ship it") + &working(40)).as_bytes()).unwrap();
        drop(file);
        assert_eq!(spoke(&record).as_deref(), Some("2026-09-27T00:05:00Z"));

        // Rewritten, shorter and then longer again: the seam no longer matches,
        // so the whole record is searched and the old answer is not trusted.
        fs::write(&record, said("2026-09-27T01:00:00Z", "Start over") + &working(200)).unwrap();
        assert_eq!(spoke(&record).as_deref(), Some("2026-09-27T01:00:00Z"));
    }

    /// What the last run learned about a record is still known after a
    /// restart, and a record that has been removed is not kept (bw-69sa.3).
    #[test]
    fn summaries_outlive_a_restart() {
        let directory = tempfile::tempdir().unwrap();
        let record = directory.path().join("chat.jsonl");
        let gone = directory.path().join("gone.jsonl");
        fs::write(&record, "{}\n").unwrap();
        let entry = |path: &Path| CachedSummary {
            len: 3,
            modified: SystemTime::UNIX_EPOCH,
            summary: ClaudeSessionSummary {
                session_id: "chat".into(),
                last_modified: "2026-01-01T00:00:00Z".into(),
                name: Some("Kept".into()),
                cwd: Some("/work".into()),
                git_branch: None,
                last_spoke_at: None,
                programmatic: false,
                record: path.to_path_buf(),
            },
            seam: None,
        };
        let known = HashMap::from([
            (record.clone(), entry(&record)),
            (gone.clone(), entry(&gone)),
        ]);
        let store = directory.path().join("summaries.json");
        save_summaries(&store, &known).unwrap();
        let loaded = load_summaries(&store);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[&record].summary, entry(&record).summary);
        assert_eq!(loaded[&record].modified, SystemTime::UNIX_EPOCH);

        // A damaged file is an empty memory, not a failure.
        fs::write(&store, "not json").unwrap();
        assert!(load_summaries(&store).is_empty());
    }

    use super::*;
    use std::fs::{create_dir_all, write, OpenOptions};
    use std::io::Write as _;
    use tempfile::tempdir;

    const CHAT: &str = "123e4567-e89b-12d3-a456-426614174000";

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let home = tempdir().unwrap();
        let dir = home.path().join("projects/project");
        create_dir_all(&dir).unwrap();
        let record = dir.join(format!("{CHAT}.jsonl"));
        let lines = [
            json!({"type":"user","uuid":"u1","cwd":"/work/repo/tree","gitBranch":"ours","message":{"content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"YWJj"}},{"type":"text","text":"look [Image #1]"}]}}),
            json!({"type":"assistant","uuid":"a1","parentUuid":"u1","permissionMode":"plan","effort":"high","message":{"id":"turn-1","model":"claude-test","usage":{"input_tokens":5,"cache_read_input_tokens":7,"output_tokens":3},"content":[{"type":"text","text":"done"},{"type":"tool_use","id":"call-1","name":"Read","input":{"file_path":"/tmp/a"}}]}}),
            json!({"type":"assistant","uuid":"a2","parentUuid":"a1","message":{"id":"turn-1","usage":{"input_tokens":5,"cache_read_input_tokens":7,"output_tokens":3},"content":[]}}),
            json!({"type":"user","uuid":"u2","parentUuid":"a2","message":{"content":[{"type":"tool_result","tool_use_id":"call-1","content":"contents"}]}}),
        ];
        let mut text = lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        text.push_str("\n{half-written");
        write(&record, text).unwrap();
        (home, record)
    }

    #[test]
    fn every_claude_replay_boundary_uses_the_current_record_identity() {
        let source = json!({"type":"notice","text":"same provider event"});
        let identified = identified_replay(vec![source.clone()], CHAT);

        assert_eq!(
            identified[0]["providerEvent"]["eventId"],
            crate::workbench::protocol::record_event_id_at(
                &source,
                crate::workbench::store::CLAUDE_IMPORT_RECIPE,
            )
        );
        assert_eq!(identified[0]["providerEvent"]["threadId"], CHAT);
        assert_eq!(identified[0]["providerEvent"]["delivery"], "replay");
    }

    #[test]
    fn claude_history_uses_the_latest_primary_parent_chain_not_file_order() {
        let rows = vec![
            json!({"type":"user","uuid":"u1","message":{"content":"first"}}),
            json!({"type":"assistant","uuid":"a1","parentUuid":"u1","timestamp":"1","message":{"id":"m1","content":"answer one"}}),
            json!({"type":"user","uuid":"abandoned","parentUuid":"u1","message":{"content":"discarded retry"}}),
            json!({"type":"assistant","uuid":"a2","parentUuid":"a1","timestamp":"3","message":{"id":"m2","content":"answer two"}}),
            json!({"type":"attachment","uuid":"tail","parentUuid":"a2","attachment":{"type":"total_tokens_reminder"}}),
            json!({"type":"assistant","uuid":"subagent","isSidechain":true,"timestamp":"4","message":{"content":"sidechain leaf"}}),
        ];
        let ordered = ordered_conversation(&rows, false);
        assert_eq!(
            ordered
                .iter()
                .map(|row| row["uuid"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["u1", "a1", "a2"]
        );
    }

    #[test]
    fn claude_history_keeps_identityless_rows_beside_uuid_backed_rows() {
        let rows = vec![
            json!({"type":"user","uuid":"u1","timestamp":"1","message":{"content":"First prompt"}}),
            json!({"type":"assistant","uuid":"a1","parentUuid":"u1","timestamp":"2","message":{"id":"a","content":"First answer"}}),
            json!({"type":"user","source":"sdk-ts","timestamp":"3","message":{"content":"SDK prompt"}}),
            json!({"type":"user","source":"sdk-ts","timestamp":"3","message":{"content":"SDK prompt"}}),
            json!({"type":"assistant","source":"sdk-ts","timestamp":"4","message":{"id":"sdk-answer","content":"SDK answer"}}),
            json!({"type":"user","source":"sdk-ts","timestamp":"5","message":{"content":"SDK prompt"}}),
        ];

        let ordered = ordered_conversation(&rows, false);
        assert_eq!(
            ordered
                .iter()
                .map(|row| (row["type"].as_str().unwrap(), message_text(&row["message"])))
                .collect::<Vec<_>>(),
            [
                ("user", "First prompt".into()),
                ("assistant", "First answer".into()),
                ("user", "SDK prompt".into()),
                ("assistant", "SDK answer".into()),
                ("user", "SDK prompt".into()),
            ]
        );
    }

    #[test]
    fn claude_history_places_streamed_variants_and_results_beside_their_message() {
        let rows = vec![
            json!({"type":"user","uuid":"u1","message":{"content":"prompt"}}),
            json!({"type":"assistant","uuid":"fragment","parentUuid":"u1","timestamp":"2","message":{"id":"turn","content":"words"}}),
            json!({"type":"user","uuid":"result","parentUuid":"fragment","timestamp":"3","message":{"content":[{"type":"tool_result","tool_use_id":"call","content":"done"}]}}),
            json!({"type":"assistant","uuid":"canonical","parentUuid":"u1","timestamp":"1","message":{"id":"turn","content":[]}}),
            json!({"type":"user","uuid":"u2","parentUuid":"canonical","timestamp":"4","message":{"content":"next"}}),
        ];
        let ordered = ordered_conversation(&rows, false);
        assert_eq!(
            ordered
                .iter()
                .map(|row| row["uuid"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["u1", "canonical", "fragment", "result", "u2"]
        );
    }

    #[test]
    fn claude_history_keeps_every_canonical_compaction_segment() {
        let rows = vec![
            json!({"type":"user","uuid":"u1","message":{"content":"first"}}),
            json!({"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"id":"m1","content":"answer one"}}),
            json!({"type":"system","subtype":"compact_boundary","uuid":"boundary"}),
            json!({"type":"user","uuid":"summary","parentUuid":"boundary","isCompactSummary":true,"message":{"content":"summary"}}),
            json!({"type":"assistant","uuid":"a1","parentUuid":"summary","message":{"id":"m1","content":"answer one"}}),
            json!({"type":"user","uuid":"u2","parentUuid":"a1","message":{"content":"second"}}),
            json!({"type":"assistant","uuid":"a2","parentUuid":"u2","message":{"id":"m2","content":"answer two"}}),
        ];
        let ordered = ordered_conversation(&rows, false);
        assert_eq!(
            ordered
                .iter()
                .map(|row| row["uuid"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["u1", "a1", "summary", "u2", "a2"]
        );
    }

    #[test]
    fn native_claude_history_discovers_worktrees_and_ignores_partial_tail() {
        let (home, _) = fixture();
        let sessions = list_sessions(home.path(), Some(Path::new("/work/repo")), false);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].session_id, CHAT);
        assert_eq!(sessions[0].name.as_deref(), Some("Look Image 1"));
        assert_eq!(sessions[0].git_branch.as_deref(), Some("ours"));
        assert!(find_record(home.path(), CHAT).is_some());
        assert!(find_record(home.path(), "../../etc/passwd").is_none());
    }

    /// A chat begun in the home folder that later stepped into a project is
    /// still the home folder's: the folder it began in is where its record is
    /// kept and where it resumes from (bw-6twt.1).
    #[test]
    fn claude_discovery_files_a_chat_under_the_folder_it_was_begun_in() {
        let home = tempdir().unwrap();
        let dir = home.path().join("projects/-home-person");
        create_dir_all(&dir).unwrap();
        write(dir.join(format!("{CHAT}.jsonl")), [
            json!({"type":"user","cwd":"/home/person","message":{"content":"hello"}}),
            json!({"type":"assistant","cwd":"/home/person/dev/corsetta","message":{"content":[]}}),
        ].iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        let sessions = list_sessions(home.path(), None, false);
        assert_eq!(sessions[0].cwd.as_deref(), Some(Path::new("/home/person")));
        assert!(list_sessions(home.path(), Some(Path::new("/home/person/dev/corsetta")), false).is_empty());
    }

    #[test]
    fn claude_discovery_keeps_the_name_a_chat_has_and_only_invents_one_for_a_chat_with_none() {
        let home = tempdir().unwrap();
        let dir = home.path().join("projects/project");
        create_dir_all(&dir).unwrap();
        write(dir.join(format!("{CHAT}.jsonl")), [
            json!({"type":"summary","summary":"currently we don't have ability to close a session in this chat. fix that."}),
            json!({"type":"custom-title","customTitle":"Agent Defined Conversation Name"}),
        ].iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        let sessions = list_sessions(home.path(), None, false);
        assert_eq!(
            sessions[0].name.as_deref(),
            Some("Agent Defined Conversation Name")
        );
        // The name the chat made for itself, kept exactly as it wrote it.
        let named = home.path().join("projects/project/11111111-2222-3333-4444-555555555555.jsonl");
        write(&named, [
            json!({"type":"ai-title","aiTitle":"READY"}),
            json!({"type":"user","message":{"role":"user","content":"Reply with exactly: READY"}}),
        ].iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        assert_eq!(
            list_sessions(home.path(), None, false)
                .iter()
                .find(|session| session.session_id.starts_with("11111111"))
                .and_then(|session| session.name.as_deref()),
            Some("READY")
        );
        // And one that named itself nothing still gets a name of ours.
        let unnamed = home.path().join("projects/project/22222222-2222-3333-4444-555555555555.jsonl");
        write(&unnamed, [
            json!({"type":"user","message":{"role":"user","content":"Reply with exactly: READY"}}),
        ].iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        assert_eq!(
            list_sessions(home.path(), None, false)
                .iter()
                .find(|session| session.session_id.starts_with("22222222"))
                .and_then(|session| session.name.as_deref()),
            Some("Reply Exactly READY")
        );
        let record = dir.join(format!("{CHAT}.jsonl"));
        let mut file = OpenOptions::new().append(true).open(record).unwrap();
        writeln!(
            file,
            "\n{}",
            json!({"type":"custom-title","customTitle":"A Newer Name"})
        )
        .unwrap();
        assert_eq!(
            list_sessions(home.path(), None, false)
                .iter()
                .find(|session| session.session_id == CHAT)
                .and_then(|session| session.name.as_deref()),
            Some("A Newer Name")
        );
    }

    #[test]
    fn claude_discovery_omits_abandoned_metadata_only_starts() {
        let home = tempdir().unwrap();
        let dir = home.path().join("projects/project");
        create_dir_all(&dir).unwrap();
        write(
            dir.join(format!("{CHAT}.jsonl")),
            json!({"type":"system","cwd":"/work/repo","gitBranch":"ours"}).to_string(),
        )
        .unwrap();

        assert!(list_sessions(home.path(), None, false).is_empty());
        assert!(list_sessions(home.path(), None, true).is_empty());
    }

    #[test]
    fn claude_discovery_never_hides_a_persons_chat_for_an_api_error_or_sdk_host() {
        let home = tempdir().unwrap();
        let dir = home.path().join("projects/project");
        create_dir_all(&dir).unwrap();
        write(dir.join(format!("{CHAT}.jsonl")), [
            json!({"type":"user","isSidechain":false,"source":"sdk-ts","cwd":"/work/repo","timestamp":"2026-08-30T00:00:00Z","message":{"content":"Please continue"}}),
            json!({"type":"assistant","isSidechain":false,"isApiErrorMessage":true,"message":{"content":[{"type":"text","text":"API Error: 500"}]}}),
        ].iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();

        let sessions = list_sessions(home.path(), None, false);
        assert_eq!(sessions.len(), 1);
        assert!(!sessions[0].programmatic);
    }

    /**
     * A chat an agent drove is out of the list until the switch is enabled.
     *
     * The sidechain rule was the whole test of authorship, and on the user's
     * own data it caught none of the 512 review and harness chats filling
     * Corsetta's list: a chat Atelier's own review machinery starts is a
     * top-level session whose messages are all primary, indistinguishable from
     * their own by that reading. Claude marks the first prompt with who sent it,
     * and that is the reading now (bw-p61.16).
     */
    #[test]
    fn claude_discovery_hides_a_chat_no_person_typed_in_until_everything_is_requested() {
        let home = tempdir().unwrap();
        let dir = home.path().join("projects/project");
        create_dir_all(&dir).unwrap();
        let chats = [
            // What the review machinery leaves behind: primary throughout.
            (CHAT, json!({"type":"user","isSidechain":false,"promptSource":"sdk",
                "entrypoint":"sdk-cli","cwd":"/work/repo","timestamp":"2026-08-30T00:00:00Z",
                "message":{"content":"You are reviewing a change you did not write"}})),
            // What they start themselves.
            ("11111111-2222-3333-4444-555555555555",
                json!({"type":"user","isSidechain":false,"origin":{"kind":"human"},
                "promptSource":"typed","cwd":"/work/repo","timestamp":"2026-08-30T00:00:00Z",
                "message":{"content":"Fix both and finish this work"}})),
            // A record written before Claude marked either field at all.
            ("99999999-8888-7777-6666-555555555555",
                json!({"type":"user","isSidechain":false,"cwd":"/work/repo",
                "timestamp":"2026-08-30T00:00:00Z","message":{"content":"An older conversation"}})),
        ];
        for (id, row) in &chats {
            write(dir.join(format!("{id}.jsonl")), row.to_string()).unwrap();
        }

        let listed = |everything| {
            list_sessions(home.path(), None, everything)
                .into_iter()
                .map(|session| session.session_id)
                .collect::<std::collections::HashSet<_>>()
        };
        assert_eq!(
            listed(false),
            std::collections::HashSet::from([chats[1].0.to_string(), chats[2].0.to_string()]),
            "a chat nobody typed in is out; one too old to say stays in"
        );
        assert_eq!(listed(true).len(), 3, "the switch brings the agent's own back");
    }

    /**
     * The first prompt decides authorship however far into the record it is.
     *
     * The user's review chats open with an 80 KB attachment row and a first
     * prompt of 80 KB more, past the 128 KB head window; the window ended
     * inside the prompt, the row was dropped, and the first prompt the rule
     * saw was a tool result with no authorship on it, so 75 of them read as a
     * person's (bw-p61.17).
     */
    #[test]
    fn claude_discovery_reads_the_first_prompt_past_a_huge_opening_row() {
        let home = tempdir().unwrap();
        let dir = home.path().join("projects/project");
        create_dir_all(&dir).unwrap();
        let attachment = json!({"type":"attachment","cwd":"/work/repo","isSidechain":false,
            "attachment":{"text":"x".repeat(100 * 1024)}});
        let prompt = json!({"type":"user","isSidechain":false,"promptSource":"sdk",
            "entrypoint":"sdk-cli","cwd":"/work/repo","timestamp":"2026-08-27T13:11:37Z",
            "message":{"content":format!("You are reviewing a change you did not write {}", "y".repeat(100 * 1024))}});
        let result = json!({"type":"user","isSidechain":false,"cwd":"/work/repo",
            "timestamp":"2026-08-27T13:12:07Z",
            "message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}});
        let record = [attachment, prompt, result]
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        write(dir.join(format!("{CHAT}.jsonl")), record).unwrap();

        assert!(
            list_sessions(home.path(), None, false).is_empty(),
            "a chat an agent began is out however long its opening is"
        );
        assert!(list_sessions(home.path(), None, true)[0].programmatic);
    }

    #[test]
    fn claude_discovery_hides_sidechain_sessions_until_everything_is_requested() {
        let home = tempdir().unwrap();
        let dir = home.path().join("projects/project");
        create_dir_all(&dir).unwrap();
        write(
            dir.join(format!("{CHAT}.jsonl")),
            json!({
                "type":"user","isSidechain":true,"cwd":"/work/repo",
                "timestamp":"2026-08-30T00:00:00Z","message":{"content":"Review this change"}
            })
            .to_string(),
        )
        .unwrap();

        assert!(list_sessions(home.path(), None, false).is_empty());
        let sessions = list_sessions(home.path(), None, true);
        assert_eq!(sessions.len(), 1);
        assert!(sessions[0].programmatic);
    }

    #[test]
    fn claude_discovery_reads_the_last_human_timestamp_past_a_huge_final_turn() {
        let home = tempdir().unwrap();
        let dir = home.path().join("projects/project");
        create_dir_all(&dir).unwrap();
        let record = dir.join(format!("{CHAT}.jsonl"));
        let user = json!({
            "type":"user","cwd":"/work/repo","timestamp":"2026-08-30T00:00:00Z",
            "message":{"content":"Run the large report"}
        });
        let assistant = json!({
            "type":"assistant","timestamp":"2026-08-30T00:10:00Z",
            "message":{"content":[{"type":"tool_use","id":"large","name":"Bash","input":{
                "command":"report","output":"x".repeat(400_000)
            }}]}
        });
        write(&record, format!("{user}\n{assistant}\n")).unwrap();

        let sessions = list_sessions(home.path(), None, false);
        assert_eq!(
            sessions[0].last_spoke_at.as_deref(),
            Some("2026-08-30T00:00:00Z")
        );
    }

    #[test]
    fn native_claude_history_rebuilds_words_images_tools_settings_and_unique_usage() {
        let (_home, record) = fixture();
        let history = read_history(&record);
        assert_eq!(history.settings.model.as_deref(), Some("claude-test"));
        assert_eq!(history.settings.permission_mode.as_deref(), Some("plan"));
        assert_eq!(history.settings.effort.as_deref(), Some("high"));
        assert_eq!(
            (
                history.input_tokens,
                history.output_tokens,
                history.total_tokens
            ),
            (12, 3, 15)
        );
        let image = token_spend(&record).unwrap();
        assert_eq!(
            image["own"],
            json!({"input":5,"cacheWrite":0,"cacheRead":7,"output":3,"thinking":0,"total":15})
        );
        assert_eq!(image["turns"], 1);
        assert_eq!(image["toolCalls"], 1);
        assert!(history.events.iter().any(|event| event["type"] == "image"));
        assert!(history
            .events
            .iter()
            .any(|event| event["type"] == "text.delta" && event["text"] == "look"));
        assert!(history
            .events
            .iter()
            .any(|event| event["type"] == "tool.completed" && event["output"] == "contents"));
        assert_eq!(
            history
                .events
                .iter()
                .filter(|event| event["type"] == "cost")
                .count(),
            1
        );
    }

    /// A record with these rows, and one record for each subagent.
    fn spending(rows: &[Value], subagents: &[&[Value]]) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let written = |rows: &[Value]| rows.iter().map(|row| format!("{row}\n")).collect::<String>();
        let record = folder.path().join("chat.jsonl");
        write(&record, written(rows)).unwrap();
        let beside = folder.path().join("chat").join("subagents");
        create_dir_all(&beside).unwrap();
        for (index, rows) in subagents.iter().enumerate() {
            write(beside.join(format!("agent-{index}.jsonl")), written(rows)).unwrap();
        }
        (folder, record)
    }

    /// One line of an answer that cost 1,130 tokens.
    fn answer(id: Option<&str>, model: &str, tools: &[&str]) -> Value {
        let blocks: Vec<Value> = tools.iter().map(|name| json!({"type":"tool_use","id":format!("t-{name}"),"name":name,"input":{}})).collect();
        json!({"type":"assistant","message":{"id":id,"role":"assistant","model":model,"content":blocks,
            "usage":{"input_tokens":10,"cache_creation_input_tokens":100,"cache_read_input_tokens":1000,"output_tokens":20,
                "output_tokens_details":{"thinking_tokens":12}}}})
    }

    /// Claude writes one answer as several lines and repeats its usage on each.
    #[test]
    fn an_answer_written_as_several_lines_is_counted_once() {
        let (_folder, record) = spending(
            &[answer(Some("m1"), "opus", &[]), answer(Some("m1"), "opus", &["Bash"]), answer(Some("m1"), "opus", &["Read"])],
            &[],
        );
        let spent = token_spend(&record).unwrap();
        assert_eq!(spent["own"], json!({"input":10,"cacheWrite":100,"cacheRead":1000,"output":20,"thinking":12,"total":1130}));
        assert_eq!(spent["turns"], 1);
        // The tool calls are divided between the lines, not repeated.
        assert_eq!(spent["toolCalls"], 2);
    }

    #[test]
    fn lines_without_an_id_are_answers_of_their_own() {
        let (_folder, record) = spending(&[answer(None, "opus", &[]), answer(None, "opus", &[])], &[]);
        let spent = token_spend(&record).unwrap();
        assert_eq!((&spent["own"]["total"], &spent["turns"]), (&json!(2260), &json!(2)));
    }

    #[test]
    fn a_record_in_which_nothing_states_a_cost_has_no_spend() {
        let (_folder, record) = spending(&[json!({"type":"user","message":{"role":"user","content":"hello"}})], &[]);
        assert_eq!(token_spend(&record), None);
    }

    #[test]
    fn a_whole_record_gives_its_compactions_its_subagents_and_its_models() {
        let compacted = json!({"type":"user","isCompactSummary":true,"message":{"role":"user","content":"what happened so far"}});
        let small = json!({"type":"assistant","message":{"id":"s1","model":"haiku","content":[],"usage":{"cache_read_input_tokens":5}}});
        let free = json!({"type":"assistant","message":{"id":"s2","model":"free","content":[],"usage":{"input_tokens":0}}});
        let (_folder, record) = spending(
            &[
                answer(Some("m1"), "opus", &[]),
                answer(Some("m1"), "opus", &["Bash"]),
                compacted.clone(),
                answer(Some("m2"), "sonnet", &["Read", "Grep"]),
                compacted,
                answer(Some("m3"), "opus", &[]),
                json!({"type":"assistant","message":{"id":"m4","model":"opus","content":[]}}),
            ],
            &[&[small], &[free]],
        );
        let spent = token_spend(&record).unwrap();
        assert_eq!([&spent["turns"], &spent["toolCalls"], &spent["forgettings"], &spent["subagentCount"]], [3, 3, 2, 1]);
        assert_eq!([&spent["own"]["total"], &spent["subagents"]["total"], &spent["total"]["total"]], [3390, 5, 3395]);
        let models = spent["models"].as_array().unwrap();
        assert_eq!(
            models.iter().map(|row| json!([row["model"], row["spend"]["total"], row["turns"]])).collect::<Vec<_>>(),
            [json!(["opus", 2260, 2]), json!(["sonnet", 1130, 1]), json!(["haiku", 5, 0])]
        );
    }

    #[test]
    fn external_claude_growth_reports_conversation_settings() {
        let lines = vec![
            json!({"type":"assistant","permissionMode":"plan","effort":"high","message":{"model":"claude-sonnet","content":[]}}).to_string(),
        ];
        let events = replay_lines(&lines);
        let pinned = events
            .iter()
            .find(|event| event["type"] == "session.pinned")
            .expect("external settings are visible to the shared session actor");
        assert_eq!(pinned["model"], "claude-sonnet");
        assert_eq!(pinned["permissionMode"], "plan");
        assert_eq!(pinned["effort"], "high");
    }

    /// A replayed answer is read as an answer, and only an error as an error.
    ///
    /// The live path had the same fault and it is the same fix: read the words
    /// for a condition only where the SDK has already reported an error,
    /// never over every assistant row. Replay is the half that outlives a
    /// reload, so an answer miscategorised here came back miscategorised every
    /// time the chat was opened (bw-7pfr).
    #[test]
    fn a_replayed_answer_that_mentions_a_condition_is_not_filed_as_one() {
        let said = "You've hit your session limit · resets 9pm (Asia/Karachi)";
        let answer = vec![
            json!({"type":"assistant","uuid":"a1","message":{"content":[
                {"type":"text","text":format!("The notice reads `{said}`, which is the condition's own words.")}
            ]}})
            .to_string(),
        ];
        assert!(
            !replay_lines(&answer)
                .iter()
                .any(|event| event["type"] == "provider.message"),
            "an answer quoting a limit was replayed as one"
        );

        // The SDK's error row still reports the condition and still includes
        // the message the notice replaces.
        let failed = vec![
            json!({"type":"assistant","uuid":"a1","isApiErrorMessage":true,
                   "message":{"content":[{"type":"text","text":said}]}})
            .to_string(),
        ];
        let signal = replay_lines(&failed)
            .into_iter()
            .find(|event| event["type"] == "provider.message")
            .expect("a replayed limit went unreported");
        assert_eq!(signal["signal"]["kind"], "usage_limit");
        assert_eq!(signal["signal"]["resets"], "resets 9pm (Asia/Karachi)");
        // Beside the row, never instead of it (bw-by3w).
        assert!(signal["signal"]["sourceMessageId"].is_null());
    }

    /// Work the chat left running is on the record twice: the tool's own
    /// result says where it went, and the SDK's prompt queue says when it
    /// finished. Read as a plain call, a chat that left a build running and a chat
    /// that ran one to the end look identical (bw-t26l.20).
    #[test]
    fn a_command_left_running_opens_a_row_and_the_kits_own_note_closes_it() {
        let lines = vec![
            json!({"type":"assistant","uuid":"a1","message":{"content":[{
                "type":"tool_use","id":"call-bg","name":"Bash",
                "input":{"command":"python3 -c 'import time; time.sleep(240)'"}
            }]}}).to_string(),
            json!({"type":"user","uuid":"u1","toolUseResult":{
                "stdout":"","stderr":"","interrupted":false,"backgroundTaskId":"bvah8rxvt"
            },"message":{"content":[{
                "type":"tool_result","tool_use_id":"call-bg",
                "content":"Command running in background with ID: bvah8rxvt."
            }]}}).to_string(),
        ];
        let events = replay_lines(&lines);
        let opened = events
            .iter()
            .find(|event| event["type"] == "agent.started")
            .expect("a command left running is nowhere on the panel");
        assert_eq!(opened["agentId"], "bvah8rxvt");
        assert_eq!(opened["kind"], "command");
        assert_eq!(opened["toolCallId"], "call-bg");
        assert_eq!(opened["what"], "python3 -c 'import time; time.sleep(240)'");
        assert!(
            !events.iter().any(|event| event["type"] == "agent.finished"),
            "the command was declared over the moment it was handed off"
        );

        let note = vec![json!({"type":"queue-operation","operation":"enqueue","content":
            "<task-notification>\n<task-id>bvah8rxvt</task-id>\n<tool-use-id>call-bg</tool-use-id>\n<status>completed</status>\n<summary>Background command \"Sleep 240 seconds\" completed (exit code 0)</summary>\n</task-notification>"
        }).to_string()];
        let closed = replay_lines(&note);
        let finished = closed
            .iter()
            .find(|event| event["type"] == "agent.finished")
            .expect("nothing ever said the command came back");
        assert_eq!(finished["agentId"], "bvah8rxvt");
        assert_eq!(finished["state"], "done");
        assert!(finished["result"]
            .as_str()
            .unwrap_or_default()
            .contains("exit code 0"));
    }

    #[test]
    fn a_reopened_chat_reads_the_endings_of_its_shells_off_the_record() {
        let home = tempdir().unwrap();
        let dir = home.path().join("projects/project");
        create_dir_all(&dir).unwrap();
        let record = dir.join(format!("{CHAT}.jsonl"));
        let call = json!({
            "type":"assistant","uuid":"a1","timestamp":"2026-09-06T04:45:00Z",
            "message":{"role":"assistant","content":[{"type":"tool_use","id":"call-bg","name":"Bash",
                "input":{"command":"cargo test","run_in_background":true}}]}
        });
        let answer = json!({
            "type":"user","uuid":"u1","parentUuid":"a1","timestamp":"2026-09-06T04:45:01Z",
            "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"call-bg",
                "content":"Command running in background with ID: b3ovdktbe"}]},
            "toolUseResult":{"stdout":"","stderr":"","interrupted":false,"backgroundTaskId":"b3ovdktbe"}
        });
        let note = |operation: &str, id: &str, status: &str, summary: &str| {
            json!({
                "type":"queue-operation","operation":operation,"timestamp":"2026-09-06T04:46:29Z",
                "content":format!("<task-notification>\n<task-id>{id}</task-id>\n<status>{status}</status>\n<summary>{summary}</summary>\n</task-notification>")
            })
        };
        let shell = note("enqueue", "b3ovdktbe", "completed", "Background command \"Full cargo test\" completed (exit code 0)");
        let delivered = note("remove", "b3ovdktbe", "completed", "Background command \"Full cargo test\" completed (exit code 0)");
        let subagent = note("enqueue", "a94ba500064fc0b02", "completed", "Agent \"SSH prompt\" finished");
        let watch = json!({
            "type":"queue-operation","operation":"enqueue","timestamp":"2026-09-06T04:47:00Z",
            "content":"<task-notification>\n<task-id>b8amj484z</task-id>\n<summary>Monitor event: \"landing\"</summary>\n<event>LANDED</event>\n</task-notification>"
        });
        write(
            &record,
            format!("{call}\n{answer}\n{shell}\n{subagent}\n{watch}\n{delivered}\n"),
        )
        .unwrap();

        let events = read_history(&record).events;
        assert!(
            events.iter().any(|event| event["type"] == "agent.started" && event["agentId"] == "b3ovdktbe"),
            "the shell never reached the panel"
        );
        let finished: Vec<_> = events
            .iter()
            .filter(|event| event["type"] == "agent.finished")
            .collect();
        assert_eq!(
            finished.len(),
            1,
            "one shell ended once; the subagent's notice and the watch's event are not endings: {finished:?}"
        );
        assert_eq!(finished[0]["agentId"], "b3ovdktbe");
        assert_eq!(finished[0]["state"], "done");
        assert_eq!(finished[0]["at"], "2026-09-06T04:46:29Z");
    }

    #[test]
    fn a_stopped_shell_is_stopped_and_a_watchs_event_is_not_an_ending() {
        let killed = task_notification(
            "<task-notification>\n<task-id>b1</task-id>\n<status>killed</status>\n<summary>Background command \"x\" was stopped</summary>\n</task-notification>",
        )
        .unwrap();
        assert_eq!(killed["state"], "stopped");
        assert!(task_notification(
            "<task-notification>\n<task-id>b8amj484z</task-id>\n<summary>Monitor event: \"landing\"</summary>\n<event>LANDED</event>\n</task-notification>"
        )
        .is_none());
        assert!(about_a_subagent(&json!({"result":"Agent \"SSH prompt\" finished"})));
        assert!(!about_a_subagent(&json!({"result":"Background command \"x\" completed (exit code 0)"})));
        assert!(!about_a_subagent(&json!({"result":"Monitor \"landing\" stream ended"})));
    }

    /// A workflow says what it is for in its own answer. The script that
    /// carries it is not a name a reader can act on.
    #[test]
    fn a_workflow_launched_in_the_background_is_named_by_what_it_is_for() {
        let lines = vec![
            json!({"type":"assistant","uuid":"a1","message":{"content":[{
                "type":"tool_use","id":"call-wf","name":"Workflow","input":{"script":"export const meta = {}"}
            }]}}).to_string(),
            json!({"type":"user","uuid":"u1","toolUseResult":{
                "status":"async_launched","taskId":"wepek3i68","taskType":"local_workflow",
                "workflowName":"two-ones","summary":"Two agents each reply with the single word ONE"
            },"message":{"content":[{
                "type":"tool_result","tool_use_id":"call-wf","content":"Workflow launched in background."
            }]}}).to_string(),
        ];
        let events = replay_lines(&lines);
        let opened = events
            .iter()
            .find(|event| event["type"] == "agent.started")
            .expect("a workflow left running is nowhere on the panel");
        assert_eq!(opened["kind"], "run");
        assert_eq!(opened["agentId"], "wepek3i68");
        assert_eq!(opened["what"], "Two agents each reply with the single word ONE");
    }

    /// What a record says about when it happened outlives the reading of it.
    ///
    /// A chat followed in the background is read minutes or hours after the
    /// work in it was done. Stamping those events with the reading time makes
    /// the list say the user just spoke in a chat they left this morning
    /// (bw-t26l.22).
    #[test]
    fn replayed_claude_rows_keep_the_moment_the_record_says_they_happened() {
        let lines = vec![
            json!({"type":"user","uuid":"u1","timestamp":"2026-09-02T05:00:01.100Z",
                "message":{"role":"user","content":[{"type":"text","text":"Continue in the terminal."}]}})
            .to_string(),
            json!({"type":"assistant","uuid":"a1","timestamp":"2026-09-02T05:00:02.000Z",
                "message":{"role":"assistant","content":[{"type":"text","text":"Carrying on."}]}})
            .to_string(),
        ];
        let events = replay_lines(&lines);
        let spoke = events
            .iter()
            .find(|event| event["type"] == "message.started" && event["role"] == "user")
            .expect("the user's turn never made it out of the record");
        assert_eq!(spoke["at"], "2026-09-02T05:00:01.100Z");
        let answered = events
            .iter()
            .find(|event| event["type"] == "message.started" && event["role"] == "assistant")
            .expect("the answer never made it out of the record");
        assert_eq!(answered["at"], "2026-09-02T05:00:02.000Z");
    }

    #[test]
    fn external_claude_keeps_a_tool_running_until_its_result_exists() {
        let lines = vec![json!({
            "type":"assistant","uuid":"a1","message":{"content":[{
                "type":"tool_use","id":"call-open","name":"Bash","input":{"command":"cargo test"}
            }]}
        })
        .to_string()];
        let events = replay_lines(&lines);
        assert!(events.iter().any(|event| event["type"] == "tool.started"));
        assert!(!events.iter().any(|event| event["type"] == "tool.completed"));

        let result_only = vec![json!({
            "type":"user","uuid":"u2","message":{"content":[{
                "type":"tool_result","tool_use_id":"call-open","content":"passed"
            }]}
        })
        .to_string()];
        let completed = replay_lines(&result_only);
        assert!(completed
            .iter()
            .any(|event| event["type"] == "tool.completed"
                && event["toolCallId"] == "call-open"
                && event["ok"] == true));
    }

    #[test]
    fn claude_tool_result_images_survive_full_replay_and_follower_windows() {
        let result = json!({
            "type":"user","uuid":"result","message":{"content":[{
                "type":"tool_result","tool_use_id":"call-image","content":[
                    {"type":"text","text":"two images"},
                    {"type":"image","source":{
                        "type":"base64","media_type":"image/png","data":"YWJj"
                    }},
                    {"type":"image","source":{
                        "type":"url","media_type":"image/jpeg","url":"https://example.test/image.jpg"
                    }}
                ]
            }]}
        });
        let rows = vec![
            json!({
                "type":"assistant","uuid":"tool","message":{"content":[{
                    "type":"tool_use","id":"call-image","name":"Read","input":{}
                }]}
            }),
            result.clone(),
        ];

        for events in [
            transcript_events(&rows, None),
            transcript_events(&[result], None),
        ] {
            let image_events = events
                .iter()
                .filter(|event| {
                    event["type"] == "image" && event["messageId"] == "call-image:images"
                })
                .collect::<Vec<_>>();
            assert_eq!(image_events.len(), 2);
            assert_eq!(
                image_events[0]["image"],
                json!({
                    "mime":"image/png",
                    "dataUrl":"data:image/png;base64,YWJj",
                    "alt":"Agent-produced image"
                })
            );
            assert_eq!(
                image_events[1]["image"]["dataUrl"],
                "https://example.test/image.jpg"
            );
            assert!(events.iter().any(|event| {
                event["type"] == "message.started"
                    && event["messageId"] == "call-image:images"
                    && event["role"] == "assistant"
            }));
            assert!(events.iter().any(|event| {
                event["type"] == "message.completed" && event["messageId"] == "call-image:images"
            }));
        }
    }

    #[test]
    fn claude_settings_never_take_a_subagents_or_synthetic_model() {
        let rows = vec![
            json!({"type":"assistant","effort":"xhigh","message":{"model":"opus"}}),
            json!({"type":"assistant","isSidechain":true,"effort":"low","message":{"model":"haiku"}}),
            json!({"type":"assistant","message":{"model":"<synthetic>"}}),
        ];
        let observed = settings(&rows);
        assert_eq!(observed.model.as_deref(), Some("opus"));
        assert_eq!(observed.effort.as_deref(), Some("xhigh"));
    }

    #[test]
    fn native_claude_history_restores_subagents_under_their_dispatch_call() {
        let (_home, record) = fixture();
        let subagent_dir = record.with_file_name(CHAT).join("subagents");
        create_dir_all(&subagent_dir).unwrap();
        write(
            subagent_dir.join("agent-h1.meta.json"),
            json!({"toolUseId":"call-1","agentType":"Explore","description":"Find it\nmore"})
                .to_string(),
        )
        .unwrap();
        write(subagent_dir.join("agent-h1.jsonl"), [
            json!({"type":"user","isSidechain":true,"timestamp":"2026-08-30T00:00:00Z","message":{"content":"search"}}),
            json!({"type":"assistant","isSidechain":true,"timestamp":"2026-08-30T00:00:02Z","message":{"id":"hturn","model":"haiku","usage":{"input_tokens":2,"output_tokens":1},"content":[{"type":"text","text":"found"}]}})
        ].iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
        let history = read_history(&record);
        assert!(history
            .events
            .iter()
            .any(|event| event["type"] == "agent.started" && event["toolCallId"] == "call-1"));
        assert!(history.events.iter().any(
            |event| event["type"] == "message.started" && event["parentToolCallId"] == "call-1"
        ));
        assert!(history
            .events
            .iter()
            .any(|event| event["type"] == "text.delta" && event["text"] == "found"));
        assert!(history
            .events
            .iter()
            .any(|event| event["type"] == "agent.finished" && event["seconds"] == 2));
    }

    /// A subagent's own record names its model and effort on each reply; the
    /// replayed row carries both, and a driven chat is told them once its
    /// row is drawn (bw-q2ldn).
    #[test]
    fn a_subagents_model_and_effort_come_from_its_own_record() {
        let (_home, record) = fixture();
        let subagent_dir = record.with_file_name(CHAT).join("subagents");
        create_dir_all(&subagent_dir).unwrap();
        write(subagent_dir.join("agent-h1.meta.json"), json!({"toolUseId":"call-1"}).to_string()).unwrap();
        write(subagent_dir.join("agent-h1.jsonl"), [
            json!({"type":"user","isSidechain":true,"message":{"content":"search"}}),
            json!({"type":"assistant","isSidechain":true,"message":{"model":"<synthetic>","content":[]}}),
            json!({"type":"assistant","isSidechain":true,"effort":"low","message":{"id":"h","model":"claude-haiku-5-5","content":[{"type":"text","text":"found"}]}})
        ].iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();

        let history = read_history(&record);
        for kind in ["agent.started", "agent.finished"] {
            let event = history.events.iter().find(|event| event["type"] == kind).unwrap();
            assert_eq!(event["model"], "claude-haiku-5-5", "{kind}");
            assert_eq!(event["effort"], "low", "{kind}");
        }

        let mut settings = crate::provider_cli::tasks::SubagentSettings::new(settings_of_subagent);
        let subagent = vec!["h1".to_string()];
        assert!(settings.poll(|| Some(record.clone()), &["h2".to_string()]).is_empty(), "no record, nothing said");
        let said = settings.poll(|| panic!("the record is looked up once"), &subagent);
        assert_eq!(said, vec![json!({
            "type":"agent.identified","agentId":"h1","model":"claude-haiku-5-5","effort":"low"
        })]);
        assert!(settings.poll(|| None, &subagent).is_empty(), "said once");
    }

    #[test]
    fn a_chat_that_sent_work_off_is_read_from_the_record_not_through_acp() {
        let home = tempdir().unwrap();
        let alone = home.path().join(format!("{CHAT}.jsonl"));
        write(
            &alone,
            json!({"type":"assistant","message":{"content":[{
                "type":"tool_use","id":"call-read","name":"Read","input":{}
            }]}})
            .to_string()
                + "\n",
        )
        .unwrap();
        assert!(
            !delegates_work(&alone),
            "a chat that only read a file replays faithfully through ACP"
        );

        let started = home.path().join("11111111-1111-4111-8111-111111111111.jsonl");
        write(
            &started,
            json!({"type":"assistant","message":{"content":[{
                "type":"tool_use","id":"call-task","name":"Task","input":{}
            }]}})
            .to_string()
                + "\n",
        )
        .unwrap();
        assert!(
            delegates_work(&started),
            "the adapter drops the dispatch call, so this one is read from the record"
        );

        let transcripts = home.path().join("22222222-2222-4222-8222-222222222222.jsonl");
        write(&transcripts, "").unwrap();
        let subagent_dir = transcripts
            .with_file_name("22222222-2222-4222-8222-222222222222")
            .join("subagents");
        create_dir_all(&subagent_dir).unwrap();
        write(subagent_dir.join("subagent.jsonl"), "").unwrap();
        assert!(
            delegates_work(&transcripts),
            "a subagent transcript on disk is a subagent the replay cannot rebuild"
        );
    }

    /// The chip over a chat says "including subagents" and the record says
    /// nothing about them: a subagent's turns are in a file of their own. Read
    /// from the chat's rows alone, a chat that did most of its work by sending
    /// it away reports a fraction of its bill (bw-t26l.20).
    #[test]
    fn what_a_chat_spent_counts_its_subagents() {
        let home = tempdir().unwrap();
        let record = home.path().join(format!("{CHAT}.jsonl"));
        write(&record, json!({
            "type":"assistant","message":{"id":"own","model":"claude-opus-5","usage":{"input_tokens":100,"output_tokens":20},
            "content":[{"type":"tool_use","id":"call-sent","name":"Task","input":{"description":"Count"}}]}
        }).to_string()+"\n").unwrap();
        let subagent_dir = record.with_file_name(CHAT).join("subagents");
        create_dir_all(&subagent_dir).unwrap();
        write(subagent_dir.join("agent-counted.jsonl"), json!({
            "type":"assistant","isSidechain":true,"timestamp":"2026-08-30T00:00:00Z",
            "message":{"id":"subagent","model":"haiku","usage":{"input_tokens":700,"output_tokens":80},
            "content":[{"type":"text","text":"Counted."}]}
        }).to_string()+"\n").unwrap();

        let cost = read_history(&record)
            .events
            .into_iter()
            .find(|event| event["type"] == "cost")
            .expect("a chat that spent anything reports what it spent");
        assert_eq!(cost["cost"]["total"], json!(900), "120 of its own and 780 by its subagent");
        assert_eq!(cost["cost"]["delegated"], json!(780));
        // Its own halves stay its own, so the two readings can be told apart.
        assert_eq!(cost["cost"]["input"], json!(100));
        assert_eq!(cost["cost"]["output"], json!(20));
    }

    #[test]
    fn a_chat_delegated_only_if_its_record_calls_a_subagent() {
        let home = tempdir().unwrap();
        let record = home.path().join(format!("{CHAT}.jsonl"));
        let call = |name: &str| {
            json!({"type":"assistant","message":{"content":[
                {"type":"tool_use","id":"c","name":name,"input":{}}
            ]}})
            .to_string()
        };
        let said = json!({"type":"user","message":{"content":[
            {"type":"text","text":"a \"Task\" for an \"Agent\", no \"tool_use\" here"}
        ]}})
        .to_string();
        write(&record, format!("{said}\n{}\n", call("Read"))).unwrap();
        assert!(!delegates_work(&record));
        write(&record, format!("{said}\n{}\n{}", call("Read"), call("Agent"))).unwrap();
        assert!(delegates_work(&record), "a last line without its newline still counts");
        write(&record, format!("{}\n", call("Task"))).unwrap();
        assert!(delegates_work(&record));
    }

    #[test]
    fn following_an_imported_chat_reads_no_subagent_until_one_grows() {
        let home = tempdir().unwrap();
        let record = home.path().join(format!("{CHAT}.jsonl"));
        write(&record, [
            json!({"type":"assistant","message":{"content":[
                {"type":"tool_use","id":"call-done","name":"Agent","input":{}},
                {"type":"tool_use","id":"call-open","name":"Agent","input":{}}
            ]}}),
            json!({"type":"user","message":{"content":[
                {"type":"tool_result","tool_use_id":"call-done","content":"finished"},
                {"type":"tool_result","tool_use_id":"call-other","is_error":true,"content":"x"}
            ]}})
        ].iter().map(Value::to_string).collect::<Vec<_>>().join("\n")+"\n").unwrap();
        let subagent_dir = record.with_file_name(CHAT).join("subagents");
        create_dir_all(&subagent_dir).unwrap();
        let row = |uuid: &str, text: &str| {
            json!({
                "type":"assistant","uuid":uuid,"timestamp":"2026-08-30T00:00:01Z",
                "message":{"content":[{"type":"text","text":text}]}
            })
            .to_string()
                + "\n"
        };
        for (agent, call) in [("done", "call-done"), ("open", "call-open")] {
            write(
                subagent_dir.join(format!("agent-{agent}.meta.json")),
                json!({"toolUseId":call}).to_string(),
            )
            .unwrap();
            write(subagent_dir.join(format!("agent-{agent}.jsonl")), row(&format!("{agent}-1"), "Before")).unwrap();
        }

        let mut follower = SubagentFollower::after_import(&record);
        assert_eq!(
            follower.outcomes,
            HashMap::from([("call-done".to_string(), true)]),
            "only the outcomes of subagent calls are kept"
        );
        assert_eq!(follower.poll(&[]), (vec![], vec![]), "the finished subagent is not finished again");
        assert_eq!(follower.bytes_read, 0, "no subagent file was read to begin following");

        let open = subagent_dir.join("agent-open.jsonl");
        let mut file = OpenOptions::new().append(true).open(&open).unwrap();
        file.write_all(row("open-2", "After").as_bytes()).unwrap();
        let (growth, _) = follower.poll(&[]);
        assert!(growth.iter().any(|event| event["text"] == "After"));
        assert!(!growth.iter().any(|event| event["text"] == "Before"), "the imported rows are not replayed");
        assert_eq!(follower.bytes_read, fs::metadata(&open).unwrap().len(), "the grown file is read once");

        let (_, finished) = follower.poll(&[json!({"type":"tool.completed","toolCallId":"call-open","ok":true})]);
        assert_eq!(finished.len(), 1);
        assert_eq!(finished[0]["agentId"], "open");
        assert_eq!(finished[0]["state"], "done");
    }

    #[test]
    fn native_claude_history_does_not_finish_a_subagent_before_its_parent_result() {
        let home = tempdir().unwrap();
        let record = home.path().join(format!("{CHAT}.jsonl"));
        write(&record, json!({
            "type":"assistant","message":{"content":[{
                "type":"tool_use","id":"call-live","name":"Agent","input":{"description":"Inspect"}
            }]}
        }).to_string()+"\n").unwrap();
        let subagent_dir = record.with_file_name(CHAT).join("subagents");
        create_dir_all(&subagent_dir).unwrap();
        write(
            subagent_dir.join("agent-live.meta.json"),
            json!({
                "toolUseId":"call-live","description":"Inspect"
            })
            .to_string(),
        )
        .unwrap();
        write(subagent_dir.join("agent-live.jsonl"), json!({
            "type":"assistant","timestamp":"2026-08-30T00:00:00Z",
            "message":{"model":"haiku","content":[{"type":"tool_use","id":"inside","name":"Read","input":{}}]}
        }).to_string()+"\n").unwrap();

        let events = read_history(&record).events;
        assert!(events.iter().any(|event| event["type"] == "agent.progress"
            && event["agentId"] == "live"
            && event["state"] == "running"));
        assert!(!events
            .iter()
            .any(|event| event["type"] == "agent.finished" && event["agentId"] == "live"));
    }

    #[test]
    fn native_claude_history_uses_the_parent_result_for_subagent_failure() {
        let home = tempdir().unwrap();
        let record = home.path().join(format!("{CHAT}.jsonl"));
        write(&record, [
            json!({"type":"assistant","message":{"content":[{
                "type":"tool_use","id":"call-failed","name":"Agent","input":{}
            }]}}),
            json!({"type":"user","message":{"content":[{
                "type":"tool_result","tool_use_id":"call-failed","is_error":true,"content":"failed"
            }]}})
        ].iter().map(Value::to_string).collect::<Vec<_>>().join("\n")+"\n").unwrap();
        let subagent_dir = record.with_file_name(CHAT).join("subagents");
        create_dir_all(&subagent_dir).unwrap();
        write(
            subagent_dir.join("agent-bad.meta.json"),
            json!({"toolUseId":"call-failed"}).to_string(),
        )
        .unwrap();
        write(
            subagent_dir.join("agent-bad.jsonl"),
            json!({
                "type":"assistant","message":{"content":[{"type":"text","text":"Could not do it"}]}
            })
            .to_string()
                + "\n",
        )
        .unwrap();

        assert!(read_history(&record).events.iter().any(|event| {
            event["type"] == "agent.finished"
                && event["agentId"] == "bad"
                && event["state"] == "failed"
        }));
    }

    #[test]
    fn native_claude_subagent_follower_reads_only_growth_and_settles_by_parent_call() {
        let home = tempdir().unwrap();
        let record = home.path().join(format!("{CHAT}.jsonl"));
        write(&record, "").unwrap();
        let subagent_dir = record.with_file_name(CHAT).join("subagents");
        create_dir_all(&subagent_dir).unwrap();
        write(
            subagent_dir.join("agent-h1.meta.json"),
            json!({
                "toolUseId":"call-1","description":"Watch it"
            })
            .to_string(),
        )
        .unwrap();
        let subagent = subagent_dir.join("agent-h1.jsonl");
        write(
            &subagent,
            json!({
                "type":"user","uuid":"subagent-user","timestamp":"2026-08-30T00:00:00Z",
                "message":{"content":"Start"}
            })
            .to_string()
                + "\n",
        )
        .unwrap();
        let mut follower = SubagentFollower::after_import(&record);

        let (first, done) = follower.poll(&[]);
        assert!(first.is_empty());
        assert!(done.is_empty());

        let next = json!({
            "type":"assistant","uuid":"subagent-answer","timestamp":"2026-08-30T00:00:03Z",
            "message":{"model":"haiku","content":[{"type":"text","text":"Done"}]}
        });
        let mut file = OpenOptions::new().append(true).open(&subagent).unwrap();
        writeln!(file, "{next}").unwrap();
        let (growth, done) = follower.poll(&[]);
        assert!(done.is_empty());
        assert_eq!(
            growth
                .iter()
                .filter(|event| event["type"] == "text.delta" && event["text"] == "Start")
                .count(),
            0
        );
        assert!(growth
            .iter()
            .any(|event| event["type"] == "text.delta" && event["text"] == "Done"));

        let parent = vec![json!({
            "type":"tool.completed","toolCallId":"call-1","ok":true,"output":"Done"
        })];
        let (growth, done) = follower.poll(&parent);
        assert!(growth.is_empty());
        assert!(done.iter().any(|event| event["type"] == "agent.finished"
            && event["agentId"] == "h1"
            && event["state"] == "done"));
        assert!(follower.poll(&parent).1.is_empty());
    }

    /// A tick opens only subagent files that grew, and reads only what they
    /// added. Four ticks a second over every subagent of every followed chat
    /// otherwise re-reads and re-parses all of them without end (bw-ifjt.1).
    #[test]
    fn subagent_follower_leaves_unchanged_files_closed_and_reads_only_growth() {
        let home = tempdir().unwrap();
        let record = home.path().join(format!("{CHAT}.jsonl"));
        write(&record, "").unwrap();
        let subagent_dir = record.with_file_name(CHAT).join("subagents");
        create_dir_all(&subagent_dir).unwrap();
        let row = |uuid: &str, text: &str| {
            json!({
                "type":"assistant","uuid":uuid,"timestamp":"2026-08-30T00:00:01Z",
                "message":{"content":[{"type":"text","text":text}]}
            })
            .to_string()
                + "\n"
        };
        let still = subagent_dir.join("agent-still.jsonl");
        write(&still, row("still-1", "Resting")).unwrap();
        let busy = subagent_dir.join("agent-busy.jsonl");
        write(&busy, row("busy-1", "Begun")).unwrap();
        let mut follower = SubagentFollower::after_import(&record);

        for _ in 0..3 {
            assert_eq!(follower.poll(&[]), (vec![], vec![]));
        }
        assert_eq!(follower.bytes_read, 0, "no file changed, so none was read");

        let mut file = OpenOptions::new().append(true).open(&busy).unwrap();
        file.write_all(row("busy-2", "Second").as_bytes()).unwrap();
        let (growth, _) = follower.poll(&[]);
        assert!(growth.iter().any(|event| event["text"] == "Second"));
        let first_growth = follower.bytes_read;
        assert_eq!(first_growth, fs::metadata(&busy).unwrap().len());

        let third = row("busy-3", "Third");
        file.write_all(third.as_bytes()).unwrap();
        let (growth, _) = follower.poll(&[]);
        assert!(growth.iter().any(|event| event["text"] == "Third"));
        assert!(!growth.iter().any(|event| event["text"] == "Second"));
        assert_eq!(follower.bytes_read - first_growth, third.len() as u64);

        // A line still being written waits for its newline.
        let fourth = row("busy-4", "Fourth");
        let (head, rest) = fourth.split_at(10);
        file.write_all(head.as_bytes()).unwrap();
        assert!(!follower.poll(&[]).0.iter().any(|event| event["text"] == "Fourth"));
        file.write_all(rest.as_bytes()).unwrap();
        assert!(follower.poll(&[]).0.iter().any(|event| event["text"] == "Fourth"));

        // A rewritten file is read again from the start.
        write(&busy, row("busy-new", "Fresh")).unwrap();
        assert!(follower.poll(&[]).0.iter().any(|event| event["text"] == "Fresh"));
    }

    /// A subagent sent to work in the background has its result as soon as it
    /// starts and keeps writing. Being settled must not cost it a full read
    /// on every tick after (bw-ifjt.1).
    #[test]
    fn a_settled_subagent_that_keeps_writing_is_still_read_only_for_growth() {
        let home = tempdir().unwrap();
        let record = home.path().join(format!("{CHAT}.jsonl"));
        write(&record, "").unwrap();
        let subagent_dir = record.with_file_name(CHAT).join("subagents");
        create_dir_all(&subagent_dir).unwrap();
        write(subagent_dir.join("agent-bg.meta.json"), json!({"toolUseId":"call-bg"}).to_string()).unwrap();
        let row = |uuid: &str, text: &str| {
            json!({"type":"assistant","uuid":uuid,"timestamp":"2026-08-30T00:00:01Z",
                "message":{"content":[{"type":"text","text":text}]}})
            .to_string()
                + "\n"
        };
        let path = subagent_dir.join("agent-bg.jsonl");
        write(&path, row("bg-1", "Launched")).unwrap();
        let mut follower = SubagentFollower::after_import(&record);
        let handed_off = vec![json!({"type":"tool.completed","toolCallId":"call-bg","ok":true})];
        assert!(!follower.poll(&handed_off).1.is_empty(), "settled at once");

        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(row("bg-2", "Still going").as_bytes()).unwrap();
        assert!(follower.poll(&[]).0.iter().any(|event| event["text"] == "Still going"));
        let before = follower.bytes_read;
        let more = row("bg-3", "And more");
        file.write_all(more.as_bytes()).unwrap();
        assert!(follower.poll(&[]).0.iter().any(|event| event["text"] == "And more"));
        assert_eq!(follower.bytes_read - before, more.len() as u64);
    }

    /// The `meta.json` naming a subagent's call can land after its transcript
    /// has stopped growing; the subagent must still settle when its call does.
    #[test]
    fn a_subagent_named_after_its_transcript_stopped_still_settles() {
        let home = tempdir().unwrap();
        let record = home.path().join(format!("{CHAT}.jsonl"));
        write(&record, "").unwrap();
        let subagent_dir = record.with_file_name(CHAT).join("subagents");
        create_dir_all(&subagent_dir).unwrap();
        write(
            subagent_dir.join("agent-late.jsonl"),
            json!({"type":"assistant","uuid":"late-1","timestamp":"2026-08-30T00:00:01Z",
                "message":{"content":[{"type":"text","text":"Done"}]}})
            .to_string()
                + "\n",
        )
        .unwrap();
        let mut follower = SubagentFollower::after_import(&record);
        assert_eq!(follower.poll(&[]), (vec![], vec![]));
        write(subagent_dir.join("agent-late.meta.json"), json!({"toolUseId":"call-late"}).to_string()).unwrap();
        follower.poll(&[]);
        let parent = vec![json!({"type":"tool.completed","toolCallId":"call-late","ok":true})];
        let (_, done) = follower.poll(&parent);
        assert!(done.iter().any(|event| event["type"] == "agent.finished" && event["agentId"] == "late"));
    }

    /// A chat reads the transcript belonging to its own account.
    ///
    /// Both accounts can hold a record under the same id, and the user's own
    /// directory is the one a wrong answer would reach for. Resolving through
    /// the chat's profile is what keeps a work chat off the personal history.
    #[test]
    fn a_chat_reads_the_record_under_the_account_it_runs_on() {
        use crate::workbench::profiles::Profiles;

        let root = tempfile::tempdir().unwrap();
        let system = root.path().join("system-claude");
        let profiles = Profiles::new(
            root.path().join("profiles"),
            std::collections::BTreeMap::from([("claude", system.clone()), ("codex", root.path().join("system-codex"))]),
        );
        let work = profiles.create("claude", "Work").unwrap();

        let id = "11111111-2222-3333-4444-555555555555";
        let mut written = Vec::new();
        for config in [&system, &profiles.chat_dir("claude", Some(&work.id))] {
            let project = config.join("projects").join("-project");
            std::fs::create_dir_all(&project).unwrap();
            let record = project.join(format!("{id}.jsonl"));
            std::fs::write(&record, b"{}\n").unwrap();
            written.push(record);
        }
        let (own_record, work_record) = (&written[0], &written[1]);

        assert_eq!(
            find_record(&profiles.chat_dir("claude", Some(&work.id)), id).as_ref(),
            Some(work_record)
        );
        assert_eq!(
            find_record(&profiles.chat_dir("claude", None), id).as_ref(),
            Some(own_record),
            "a chat with no profile reads the directory the server booted with"
        );
    }
}

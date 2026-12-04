//! Read-only observation of conversations open in another provider process.
//!
//! Atelier must not offer to resume a conversation while a terminal or a
//! different host owns it. Claude publishes exact process markers; Codex does
//! not, so its CLI argv/open rollout descriptors and its own process log form
//! the equivalent signal. Nothing in this module signals or modifies those
//! processes or their files.

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

/// Process provenance carried through the ACP adapter into its provider.
///
/// A random value belongs to one running Atelier process. It survives a
/// driver-channel failure and provider reparenting, while a new Atelier process
/// receives a different value and therefore treats survivors from an older
/// instance as external.
pub const OWNER_ENV: &str = "ATELIER_PROVIDER_OWNER";

pub fn owner_token() -> &'static str {
    static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TOKEN.get_or_init(|| uuid::Uuid::new_v4().to_string())
}

fn carries_owner_token(pid: u32, proc_root: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        let Ok(environment) = fs::read(proc_root.join(pid.to_string()).join("environ")) else {
            return false;
        };
        environment.split(|byte| *byte == 0).any(|entry| {
            entry
                .strip_prefix(format!("{OWNER_ENV}=").as_bytes())
                .is_some_and(|value| value == owner_token().as_bytes())
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (pid, proc_root);
        false
    }
}

/// Whether a provider belongs to this running Atelier instance.
///
/// The explicit token is authoritative and remains readable after its adapter
/// dies. Process-group ancestry is retained as the startup fallback for an
/// adapter/provider that has not inherited the token yet.
pub fn owned_by_this_process(pid: u32, proc_root: &Path) -> bool {
    carries_owner_token(pid, proc_root) || in_a_group_this_process_started(pid, proc_root)
}

fn record_cwd(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut front = Vec::with_capacity(64_000);
    file.by_ref().take(64_000).read_to_end(&mut front).ok()?;
    String::from_utf8_lossy(&front).lines().find_map(|line| {
        let row: Value = serde_json::from_str(line).ok()?;
        row["cwd"]
            .as_str()
            .or_else(|| row["payload"]["cwd"].as_str())
            .filter(|cwd| !cwd.is_empty())
            .map(str::to_string)
    })
}

fn claude_folder_cwd(folder: &Path) -> Option<String> {
    fs::read_dir(folder).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension == "jsonl")
            .then(|| record_cwd(&path))
            .flatten()
    })
}

/// The provider's id for the chat a written record path belongs to, lowercased.
///
/// A Claude chat writes `<project>/<id>.jsonl` and its subagents write under
/// `<project>/<id>/`; a Codex rollout ends its name with the thread's id.
pub(crate) fn record_chat_id(
    path: &Path,
    claude_projects: &[PathBuf],
    codex_sessions: &[PathBuf],
) -> Option<String> {
    if let Some(relative) = claude_projects
        .iter()
        .find_map(|root| path.strip_prefix(root).ok())
    {
        let entry = Path::new(relative.components().nth(1)?.as_os_str());
        let id = entry.file_stem()?.to_str()?;
        return Some(id.to_lowercase());
    }
    if codex_sessions.iter().any(|root| path.starts_with(root)) {
        let stem = path.file_stem()?.to_str()?;
        let id = stem.get(stem.len().checked_sub(36)?..)?;
        return Some(id.to_lowercase());
    }
    None
}

/// Scope a settled burst of provider record writes to affected projects.
/// `None` means at least one path could not be placed, so consumers must
/// conservatively refresh every visible project rather than miss a chat.
pub(crate) fn changed_record_folders(
    paths: &HashSet<PathBuf>,
    claude_projects: &[PathBuf],
    codex_sessions: &[PathBuf],
    known: &mut HashMap<PathBuf, String>,
) -> Option<Vec<String>> {
    if paths.is_empty() {
        return None;
    }
    let mut moved = Vec::new();
    for path in paths {
        // Each account keeps its own record directory, so a written path is
        // placed against every one of them (bw-5ihw.8).
        let under_claude = claude_projects.iter().find_map(|root| {
            path.strip_prefix(root)
                .ok()
                .map(|relative| (root, relative))
        });
        let (key, is_claude) = if let Some((root, relative)) = under_claude {
            let project = relative.components().next()?.as_os_str();
            (root.join(project), true)
        } else if codex_sessions.iter().any(|root| path.starts_with(root)) {
            (path.clone(), false)
        } else {
            continue;
        };
        let cwd = known.get(&key).cloned().or_else(|| {
            let found = if is_claude {
                claude_folder_cwd(&key)
            } else {
                record_cwd(&key)
            }?;
            known.insert(key.clone(), found.clone());
            Some(found)
        })?;
        moved.push(cwd);
    }
    moved.sort();
    moved.dedup();
    (!moved.is_empty()).then_some(moved)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSession {
    pub id: String,
    pub client: ExternalClient,
    pub doing: ExternalDoing,
    pub detail: Option<String>,
    pub told: bool,
    pub since: Option<i64>,
    pub turn_since: Option<i64>,
    pub typical_ms: Option<i64>,
    pub pids: BTreeSet<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExternalClient {
    Terminal,
    Program,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExternalDoing {
    Unknown,
    Idle,
    Working,
    Thinking,
    Answering,
    Running,
    Compacting,
    Waiting,
    Retrying,
    Helping,
}

/** One provider-neutral reading of activity observed in a native record. */
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderActivity {
    pub doing: ExternalDoing,
    pub detail: Option<String>,
    pub since: Option<i64>,
    pub turn_since: Option<i64>,
}

impl ProviderActivity {
    fn idle() -> Self {
        Self {
            doing: ExternalDoing::Idle,
            detail: None,
            since: None,
            turn_since: None,
        }
    }
}

/// When the conversation itself last said anything, from the last line that
/// carries a clock.
///
/// Not the file's modified time. A record collects bookkeeping rows with no
/// timestamp on them — `mode`, `permission-mode`, `bridge-session` — and those
/// move the file without the conversation moving, so an mtime cannot be used to
/// decide whether a state a session announced is over.
fn record_spoke_at(path: &Path) -> Option<i64> {
    record_tail(path).spoke_at
}

/// What a record's last lines say: its last row, and the clock of the last
/// row that carries one.
#[derive(Clone, Default)]
struct RecordTail {
    row: Option<Arc<Value>>,
    spoke_at: Option<i64>,
}

const TAIL_FIRST: u64 = 65_536;
const TAIL_MOST: u64 = 1_048_576;

/// A record's tail, read again only when the file changed.
///
/// The hold beat asks this of every live chat's record and every recent
/// subagent's, every two seconds. Each ask used to read the last megabyte and
/// parse it, twice per record, whether or not a byte had been written since:
/// several megabytes a beat for a few quiet chats (bw-xeeqg.8). An unchanged
/// file now answers from memory, and a changed one is read from a small
/// window that widens only while the rows it needs are not in it yet.
fn record_tail(path: &Path) -> RecordTail {
    static SEEN: LazyLock<Mutex<HashMap<PathBuf, (u64, SystemTime, RecordTail)>>> =
        LazyLock::new(Default::default);
    let Some((size, moved)) = fs::metadata(path)
        .ok()
        .and_then(|meta| Some((meta.len(), meta.modified().ok()?)))
    else {
        return RecordTail::default();
    };
    if let Some((seen_size, seen_moved, tail)) =
        SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(path)
    {
        if (*seen_size, *seen_moved) == (size, moved) {
            return tail.clone();
        }
    }
    let tail = read_record_tail(path, size);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.len() >= 512 {
        seen.clear();
    }
    seen.insert(path.to_path_buf(), (size, moved, tail.clone()));
    tail
}

fn read_record_tail(path: &Path, size: u64) -> RecordTail {
    let mut tail = RecordTail::default();
    let Ok(mut file) = File::open(path) else {
        return tail;
    };
    let most = size.min(TAIL_MOST);
    let mut length = size.min(TAIL_FIRST);
    loop {
        let mut bytes = Vec::with_capacity(length as usize);
        if file.seek(SeekFrom::Start(size - length)).is_err()
            || (&mut file).take(length).read_to_end(&mut bytes).is_err()
        {
            return tail;
        }
        let text = String::from_utf8_lossy(&bytes);
        let mut lines: Vec<&str> = text.lines().collect();
        // A window that starts inside the file starts inside a line.
        if length < size && !lines.is_empty() {
            lines.remove(0);
        }
        for line in lines.into_iter().rev() {
            let Ok(row) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if tail.spoke_at.is_none() {
                tail.spoke_at = row["timestamp"].as_str().and_then(stamp_ms);
            }
            if tail.row.is_none() {
                tail.row = Some(Arc::new(row));
            }
            if tail.spoke_at.is_some() {
                return tail;
            }
        }
        if length >= most {
            return tail;
        }
        length = (length * 4).min(most);
        tail = RecordTail::default();
    }
}

/// An RFC 3339 stamp as milliseconds since the epoch.
fn stamp_ms(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|when| when.timestamp_millis())
}

fn last_record_row(path: &Path) -> Option<Arc<Value>> {
    record_tail(path).row
}

fn words(message: &Value) -> String {
    if let Some(text) = message["content"].as_str() {
        return text.into();
    }
    message["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

const RECORD_QUIET_MS: i64 = 10_000;
const SUBAGENT_QUIET_MS: i64 = 120_000;

fn answer_owed(row: &Value) -> bool {
    if row["type"] == "assistant" {
        let Some(content) = row["message"]["content"].as_array() else {
            return false;
        };
        let mut thought = false;
        let mut spoke = false;
        for block in content {
            match block["type"].as_str() {
                Some("tool_use") => return true,
                Some("thinking") => thought = true,
                Some("text") => spoke = true,
                _ => {}
            }
        }
        return thought && !spoke;
    }
    if row["type"] != "user" || row["isCompactSummary"] == true {
        return false;
    }
    let content = &row["message"]["content"];
    if content
        .as_array()
        .is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "tool_result"))
    {
        return true;
    }
    let spoken = if let Some(text) = content.as_str() {
        vec![text]
    } else {
        content
            .as_array()
            .into_iter()
            .flatten()
            .filter(|block| block["type"] == "text")
            .filter_map(|block| block["text"].as_str())
            .collect()
    };
    if spoken.is_empty() {
        return true;
    }
    spoken.into_iter().any(|text| {
        let text = text.replace('\n', " ");
        let text = text.trim();
        !text.is_empty()
            && !text.starts_with("[Request interrupted by user")
            && ![
                "<command-name",
                "<command-message",
                "<command-args",
                "<local-command-stdout",
                "<local-command-stderr",
            ]
            .iter()
            .any(|tag| text.starts_with(tag))
    })
}

fn subagent_brief(block: &Value) -> String {
    let text = block["input"]["description"]
        .as_str()
        .or_else(|| block["input"]["subagent_type"].as_str())
        .unwrap_or("1 subagent")
        .trim();
    if text.chars().count() <= 48 {
        return text.to_string();
    }
    let cut = text
        .char_indices()
        .take_while(|(at, _)| *at < 47)
        .filter(|(_, ch)| ch.is_whitespace())
        .map(|(at, _)| at)
        .last()
        .unwrap_or_else(|| text.char_indices().nth(47).map_or(text.len(), |(at, _)| at));
    format!("{}…", text[..cut].trim_end())
}

fn subagent_tail(row: &Value) -> Option<String> {
    let subagents = row["message"]["content"]
        .as_array()?
        .iter()
        .filter(|block| {
            block["type"] == "tool_use" && matches!(block["name"].as_str(), Some("Agent" | "Task"))
        })
        .collect::<Vec<_>>();
    match subagents.as_slice() {
        [] => None,
        [subagent] => Some(subagent_brief(subagent)),
        many => Some(format!("{} subagents", many.len())),
    }
}

fn subagents_working(path: &Path, now_ms: i64) -> (usize, Option<i64>) {
    let Some(stem) = path.file_stem() else {
        return (0, None);
    };
    let Ok(entries) = fs::read_dir(path.with_file_name(stem).join("subagents")) else {
        return (0, None);
    };
    let mut count = 0;
    let mut since = None;
    for entry in entries.flatten() {
        let subagent = entry.path();
        let Some(name) = subagent.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.starts_with("agent-") || !name.ends_with(".jsonl") {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let Some(moved) = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|time| time.as_millis() as i64)
        else {
            continue;
        };
        if now_ms - moved > SUBAGENT_QUIET_MS
            || !last_record_row(&subagent).is_some_and(|row| answer_owed(&row))
        {
            continue;
        }
        count += 1;
        let began = metadata
            .created()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|time| time.as_millis() as i64)
            .unwrap_or(moved);
        since = Some(since.map_or(began, |old: i64| old.min(began)));
    }
    (count, since)
}

fn record_doing(path: &Path, now_ms: i64) -> Option<(ExternalDoing, Option<i64>, Option<String>)> {
    let row = last_record_row(path)?;
    let moved = fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as i64;
    if row["type"] == "assistant" {
        let content = row["message"]["content"].as_array();
        if row["isApiErrorMessage"] == true {
            let text = words(&row["message"]);
            let lower = text.to_lowercase();
            if lower.contains("limit") && lower.contains("resets") {
                let detail = lower.find("resets").map(|at| {
                    text[at..]
                        .split('·')
                        .next()
                        .unwrap_or_default()
                        .split('(')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .to_string()
                });
                return Some((ExternalDoing::Retrying, Some(moved), detail));
            }
        }
        if let Some(detail) = subagent_tail(&row) {
            return Some((ExternalDoing::Helping, Some(moved), Some(detail)));
        }
        let owes = content.is_some_and(|blocks| {
            let tool = blocks.iter().any(|block| block["type"] == "tool_use");
            let thought = blocks.iter().any(|block| block["type"] == "thinking");
            let spoke = blocks.iter().any(|block| block["type"] == "text");
            tool || thought && !spoke
        });
        if owes {
            return Some((ExternalDoing::Working, Some(moved), None));
        }
    } else if row["type"] == "user" && row["isCompactSummary"] != true {
        let text = words(&row["message"]).replace('\n', " ").trim().to_string();
        let kit = text.starts_with("[Request interrupted by user")
            || [
                "<command-name",
                "<command-message",
                "<command-args",
                "<local-command-stdout",
                "<local-command-stderr",
            ]
            .iter()
            .any(|tag| text.starts_with(tag));
        let tool_result = row["message"]["content"]
            .as_array()
            .is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "tool_result"));
        if tool_result || (!text.is_empty() && !kit) {
            return Some((ExternalDoing::Working, Some(moved), None));
        }
    }
    if answer_owed(&row) {
        return Some((ExternalDoing::Working, Some(moved), None));
    }
    if now_ms - moved < RECORD_QUIET_MS {
        return Some((ExternalDoing::Working, Some(moved), None));
    }
    let (subagents, since) = subagents_working(path, now_ms);
    if subagents > 0 {
        return Some((
            ExternalDoing::Helping,
            since,
            Some(if subagents == 1 {
                "1 subagent".into()
            } else {
                format!("{subagents} subagents")
            }),
        ));
    }
    Some((ExternalDoing::Idle, None, None))
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeMarker {
    session_id: String,
    pid: u32,
    cwd: String,
    started_at: i64,
    proc_start: String,
    entrypoint: String,
    kind: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default, rename = "statusUpdatedAt")]
    status_at: Option<i64>,
}

#[derive(Clone, Debug, Deserialize)]
struct ToldDoing {
    doing: String,
    since: i64,
    #[serde(default)]
    detail: Option<String>,
}

fn proc_start(stat: &str) -> Option<&str> {
    let close = stat.rfind(')')?;
    stat[close + 1..].split_whitespace().nth(19)
}

fn valid_marker(marker: &ClaudeMarker) -> bool {
    !marker.session_id.is_empty()
        && marker.pid > 0
        && !marker.cwd.is_empty()
        && marker.started_at.is_positive()
        && !marker.proc_start.is_empty()
        && !marker.entrypoint.is_empty()
        && !marker.kind.is_empty()
}

/// Whether the process a marker names is still the one that wrote it, and
/// still running.
///
/// A provider stopped with SIGKILL cannot delete its marker, and for a moment
/// afterwards its pid is still in the process table, exiting or waiting to be
/// reaped. That process no longer has the conversation open, so the same
/// liveness rule the takeover path uses applies here too (`pid_alive`).
fn marker_alive(marker: &ClaudeMarker, proc_root: &Path) -> bool {
    // Claude's procStart is a Linux clock-tick value, which is what guards
    // against a reused pid. Other platforms have only the pid to go on, which
    // is the provider's own fallback there.
    #[cfg(target_os = "linux")]
    {
        let started = fs::read_to_string(proc_root.join(marker.pid.to_string()).join("stat"))
            .ok()
            .and_then(|line| proc_start(&line).map(str::to_string));
        if started.as_deref() != Some(marker.proc_start.as_str()) {
            return false;
        }
    }
    pid_alive(marker.pid, proc_root)
}

/// One process, told apart from any later process that reuses its pid.
///
/// The start time comes from `/proc` on Linux. Elsewhere only the pid is known,
/// which is enough for the one use this has: remembering a process between
/// scans that are two seconds apart.
pub fn process_identity(pid: u32, proc_root: &Path) -> (u32, Option<String>) {
    #[cfg(target_os = "linux")]
    {
        let started = fs::read_to_string(proc_root.join(pid.to_string()).join("stat"))
            .ok()
            .and_then(|line| proc_start(&line).map(str::to_string));
        (pid, started)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = proc_root;
        (pid, None)
    }
}

/// Whether `pid` runs in a process group this very process started.
///
/// The provider drivers this app attaches go through the ACP adapters, and
/// the adapter crate makes each adapter the leader of its own process group so
/// the whole tree can be torn down together (agent-client-protocol,
/// `spawn_process`). The provider process under it — the one that writes the
/// marker — is therefore in a group whose leader is our own child, and no
/// process anybody else started is: a chat typed at in this app's own terminal
/// pane sits in a job-control group of its own, whose leader is the `claude`
/// itself and whose parent is the shell, not us.
///
/// This is what tells our own freshly spawned process from a stranger's in the
/// seconds before the driver is registered and the chat's id written down —
/// the seconds a chat opened while it was still starting used to spend drawn as
/// somebody else's (bw-cwap). Read straight off the process table, because the
/// table is the only thing that is true from the first instant the process
/// exists.
///
/// The group leader's own pid is never "ours" by this rule — a direct child is
/// a plain child, and the takeover path counts on a plain child counting as an
/// external session (registry.rs, the takeover test). Only the members under a leader we own.
pub fn in_a_group_this_process_started(pid: u32, proc_root: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        // After the executable's name, the fields resume at 3: state, ppid, pgrp.
        fn fields(proc_root: &Path, pid: u32) -> Option<(u32, u32)> {
            let stat = fs::read_to_string(proc_root.join(pid.to_string()).join("stat")).ok()?;
            let close = stat.rfind(')')?;
            let mut after = stat[close + 1..].split_whitespace().skip(1);
            let ppid = after.next()?.parse::<u32>().ok()?;
            let pgrp = after.next()?.parse::<u32>().ok()?;
            Some((ppid, pgrp))
        }
        let Some((_, group)) = fields(proc_root, pid) else {
            return false;
        };
        if group == pid {
            return false;
        }
        fields(proc_root, group)
            .is_some_and(|(leader_parent, _)| leader_parent == std::process::id())
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let _ = proc_root;
        fn ask(pid: u32, column: &str) -> Option<u32> {
            let out = crate::launch::blocking(crate::launch::Purpose::Probe, "ps")
                .args(["-o", &format!("{column}="), "-p", &pid.to_string()])
                .output()
                .ok()?;
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse::<u32>()
                .ok()
        }
        let Some(group) = ask(pid, "pgid") else {
            return false;
        };
        if group == pid {
            return false;
        }
        ask(group, "ppid").is_some_and(|leader_parent| leader_parent == std::process::id())
    }
    #[cfg(windows)]
    {
        let _ = (pid, proc_root);
        false
    }
}

/// Whether the exact PID of a provider process that has the conversation open
/// still exists. This is intentionally separate from discovery: callers may only use PIDs already attributed to
/// the requested conversation by `external_sessions`.
pub fn pid_alive(pid: u32, proc_root: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        // An exited child remains in `/proc` as `Z` until its parent reaps it,
        // but it no longer owns files, sockets, or a provider conversation.
        // Treating that bookkeeping row as live makes takeover wait three
        // seconds and then fail even though SIGTERM worked.
        fs::read_to_string(proc_root.join(pid.to_string()).join("stat"))
            .ok()
            .is_some_and(|stat| {
                let Some(close) = stat.rfind(')') else {
                    return false;
                };
                stat[close + 1..]
                    .split_whitespace()
                    .next()
                    .is_some_and(|state| state != "Z")
            })
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let _ = proc_root;
        let Some(pid) = i32::try_from(pid).ok() else {
            return false;
        };
        if unsafe { libc::kill(pid, 0) } != 0 {
            return false;
        }
        // As on Linux, an unreaped child no longer owns the conversation.
        // `kill(pid, 0)` alone cannot distinguish that bookkeeping process.
        !crate::launch::blocking(crate::launch::Purpose::Probe, "ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .ok()
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .is_some_and(|state| state.trim_start().starts_with('Z'))
    }
    #[cfg(windows)]
    {
        let _ = proc_root;
        crate::launch::blocking(crate::launch::Purpose::Probe, "tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .ok()
            .is_some_and(|out| String::from_utf8_lossy(&out.stdout).contains(&pid.to_string()))
    }
}

/// Ask the exact provider process with the conversation open to release it.
pub fn terminate_pid(pid: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let pid = i32::try_from(pid).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "PID is outside Unix range",
            )
        })?;
        let result = unsafe { libc::kill(pid, libc::SIGTERM) };
        if result == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        let status = crate::launch::blocking(crate::launch::Purpose::Probe, "taskkill")
            .args(["/PID", &pid.to_string()])
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other(format!(
                "taskkill failed for provider process {pid}"
            )))
        }
    }
}

/// What a session said about itself, while it is still true.
///
/// `spoke_at` is when its conversation last said anything, and it is what ends
/// the claim: a state a session announces — a compaction beginning, a
/// permission prompt going up — lasts exactly until the conversation writes its
/// next line, because that line is the thing the session was not doing while it
/// was in that state. Measured on the fourteen compactions in this project's
/// own longest record: the conversation is silent for 97 to 186 seconds between
/// the line before a compaction and the boundary line that ends it, so the
/// claim stands for the whole run and dies on the boundary.
///
/// The grace is for the one line a state writes as it begins: typing `/compact`
/// writes the command to the transcript at the same instant the hook fires, and
/// either can land first. Two seconds settles it and
/// costs nothing against a run of a hundred and fifty.
///
/// This is why the hook is registered on two events rather than seven. It used
/// to announce a state and then need `PostCompact`, `Stop`, `PostToolUse`,
/// `UserPromptSubmit` and `SessionEnd` to take the announcement back, all of
/// them saying only "something happened" — which the record already says
/// (bw-t26l.20).
const TOLD_GRACE_MS: i64 = 2_000;

fn told(
    sessions: &Path,
    id: &str,
    now_ms: i64,
    spoke_at: Option<i64>,
) -> Option<(ExternalDoing, i64, Option<String>)> {
    let path = sessions.join(format!("{id}.doing.json"));
    let row: ToldDoing = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    if spoke_at.is_some_and(|at| at > row.since + TOLD_GRACE_MS) {
        return None;
    }
    // Keep the vocabulary and lifetime identical to the former shared reader:
    // every concrete status is valid, waiting has no expiry, and every other
    // claim expires after fifteen minutes. Restricting this to compacting and
    // waiting flattened thinking/running/retrying/helping back to "Working".
    let doing = marker_doing(&row.doing)?;
    if row.since > now_ms + 60_000 {
        return None;
    }
    if doing != ExternalDoing::Waiting && now_ms - row.since > 900_000 {
        return None;
    }
    Some((
        doing,
        row.since,
        row.detail.filter(|detail| !detail.is_empty()),
    ))
}

fn marker_doing(status: &str) -> Option<ExternalDoing> {
    Some(match status {
        "idle" => ExternalDoing::Idle,
        "busy" | "working" => ExternalDoing::Working,
        "thinking" => ExternalDoing::Thinking,
        "answering" => ExternalDoing::Answering,
        "running" | "running_tool" => ExternalDoing::Running,
        "compacting" | "summarizing" => ExternalDoing::Compacting,
        old if old == crate::workbench::store::legacy_names::OLD_COMPACTING_STATE => ExternalDoing::Compacting,
        "waiting" | "waiting_permission" => ExternalDoing::Waiting,
        "retrying" => ExternalDoing::Retrying,
        "helping" => ExternalDoing::Helping,
        _ => return None,
    })
}

/// Live Claude markers, with the newest marker supplying activity metadata and
/// every live marker contributing its PID. Keeping the complete PID set is
/// part of the ownership invariant: an Atelier-owned process must never hide a
/// second, genuinely external process that names the same chat.
pub fn claude_external_sessions(config: &Path, proc_root: &Path, now_ms: i64,
) -> Vec<ExternalSession> {
    let sessions = config.join("sessions");
    let Ok(entries) = fs::read_dir(&sessions) else {
        return Vec::new();
    };
    let mut sessions_by_id: HashMap<String, (ClaudeMarker, BTreeSet<u32>)> = HashMap::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.ends_with(".json") || name.ends_with(".doing.json") {
            continue;
        }
        // Claude names each marker for its process and leaves it behind when
        // the process exits, so the folder fills with hundreds of dead ones.
        // Reading and parsing each of them every beat was most of what this
        // beat read once the records were remembered; a process that has exited
        // is told from the name alone (bw-xeeqg.8).
        #[cfg(target_os = "linux")]
        if name
            .strip_suffix(".json")
            .and_then(|pid| pid.parse::<u32>().ok())
            .is_some_and(|pid| !proc_root.join(pid.to_string()).exists())
        {
            continue;
        }
        let Some(marker) = fs::read(entry.path())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<ClaudeMarker>(&bytes).ok())
            .filter(valid_marker)
            .filter(|marker| marker_alive(marker, proc_root))
        else {
            continue;
        };
        let key = marker.session_id.to_lowercase();
        sessions_by_id
            .entry(key)
            .and_modify(|(newest, pids)| {
                pids.insert(marker.pid);
                if newest.started_at < marker.started_at {
                    *newest = marker.clone();
                }
            })
            .or_insert_with(|| (marker.clone(), BTreeSet::from([marker.pid])));
    }
    let mut holds: Vec<_> = sessions_by_id
        .into_values()
        .map(|(marker, pids)| {
            let record = crate::workbench::liveness::find_record(config, &marker.session_id);
            let spoke_at = record.as_deref().and_then(record_spoke_at);
            let said = told(&sessions, &marker.session_id, now_ms, spoke_at);
            let (doing, since, detail, was_told) = if let Some((doing, since, detail)) = said {
                (doing, Some(since), detail, true)
            } else {
                let read = record
                    .as_deref()
                    .and_then(|record| record_doing(record, now_ms));
                let marked = marker.status.as_deref().and_then(marker_doing);
                // A marker's status is a claim about the moment it was
                // written; the record goes on being written after it. Where
                // the record has spoken since, it is the newer of the two and
                // answers — the same rule the announced status follows
                // above. Without it a chat whose marker last said "idle"
                // stayed Idle on the list through a whole working turn, which
                // is most of a turn: the marker is written when a turn ends
                // and the record on every line of the next one (bw-t26l.20).
                let outrun = match (spoke_at, marker.status_at) {
                    (Some(spoke), Some(at)) => spoke > at + TOLD_GRACE_MS,
                    (Some(_), None) => true,
                    _ => false,
                };
                let (doing, since, detail) = match marked {
                    Some(ExternalDoing::Working) => {
                        read.unwrap_or((ExternalDoing::Working, marker.status_at, None))
                    }
                    Some(ExternalDoing::Idle) => match read {
                        Some(read) if outrun => read,
                        _ => (ExternalDoing::Idle, None, None),
                    },
                    Some(doing) => match read {
                        Some(read) if outrun => read,
                        _ => (doing, marker.status_at, None),
                    },
                    None => read.unwrap_or((ExternalDoing::Unknown, None, None)),
                };
                (doing, since, detail, false)
            };
            ExternalSession {
                id: marker.session_id,
                client: if marker.entrypoint == "cli" {
                    ExternalClient::Terminal
                } else {
                    ExternalClient::Program
                },
                doing,
                detail,
                told: was_told,
                since,
                turn_since: None,
                typical_ms: None,
                pids,
            }
        })
        .collect();
    holds.sort_by(|a, b| a.id.cmp(&b.id));
    sweep_told(&sessions, &holds);
    holds
}

/// Remove the files left by sessions that have ended.
///
/// The hook that writes them cannot be relied on to remove them: a session that
/// is killed, or whose machine loses power, fires no final event. Reading this
/// directory shows which sessions still exist, so stale files are removed here
/// rather than left in the user's home directory (bw-t26l.20).
fn sweep_told(sessions: &Path, holds: &[ExternalSession]) {
    let Ok(entries) = fs::read_dir(sessions) else {
        return;
    };
    let alive: std::collections::HashSet<String> =
        holds.iter().map(|hold| hold.id.to_lowercase()).collect();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".doing.json"))
        else {
            continue;
        };
        if !alive.contains(&id.to_lowercase()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn uuid_in(text: &str) -> Vec<String> {
    // Deliberately validate each UUID-sized ASCII window instead of carrying a
    // regex engine for one fixed shape. This also finds `rollout-<uuid>` where
    // the prefix's hyphen is directly beside the id.
    let mut found = BTreeSet::new();
    for window in text.as_bytes().windows(36) {
        let Ok(word) = std::str::from_utf8(window) else {
            continue;
        };
        if uuid::Uuid::parse_str(word).is_ok() {
            found.insert(word.to_lowercase());
        }
    }
    found.into_iter().collect()
}

/// Where the process log of one Codex home was last read to, and the newest
/// thread each process named up to there.
#[derive(Default)]
struct CodexLogCursor {
    read_to: i64,
    threads: HashMap<u32, (i64, String)>,
}

/// Each process's newest thread in Codex's process log.
///
/// The log has no index that serves a lookup by process, so asking it afresh
/// read the whole table — about 155 MB on a 440 MB log — for every live
/// process, every two seconds. Rows are only ever added, so this reads what
/// was added since the last call and keeps the answers. The first read starts
/// where the oldest of the processes started, found through the log's time
/// index, since a process cannot have logged before it existed.
fn logged_codex_threads(
    home: &Path,
    proc_root: Option<&Path>,
    pids: &[u32],
) -> HashMap<u32, String> {
    static CURSORS: std::sync::LazyLock<std::sync::Mutex<HashMap<PathBuf, CodexLogCursor>>> =
        std::sync::LazyLock::new(Default::default);
    if pids.is_empty() {
        return HashMap::new();
    }
    let path = home.join("logs_2.sqlite");
    let Ok(db) = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return HashMap::new();
    };
    let mut cursors = CURSORS.lock().unwrap_or_else(|error| error.into_inner());
    let cursor = cursors.entry(path).or_default();
    let newest: i64 = db
        .query_row("SELECT COALESCE(MAX(id), 0) FROM logs", [], |row| row.get(0))
        .unwrap_or(0);
    if newest < cursor.read_to {
        // A log started over reuses ids; what was known of the old one has been removed.
        *cursor = CodexLogCursor::default();
    }
    if cursor.read_to == 0 {
        let started = proc_root
            .and_then(|root| {
                pids.iter()
                    .map(|pid| process_started_at(root, *pid))
                    .collect::<Option<Vec<_>>>()
            })
            .and_then(|starts| starts.into_iter().min());
        if let Some(started) = started {
            cursor.read_to = db
                .query_row(
                    "SELECT id FROM logs WHERE ts >= ?1
                     ORDER BY ts, ts_nanos, id LIMIT 1",
                    [started],
                    |row| row.get::<_, i64>(0),
                )
                .map(|id| id - 1)
                .unwrap_or(newest);
        }
    }
    if newest > cursor.read_to {
        if let Ok(mut query) = db.prepare(
            "SELECT id, process_uuid, thread_id FROM logs
             WHERE id > ?1 AND id <= ?2 AND process_uuid GLOB 'pid:*'
               AND thread_id IS NOT NULL AND thread_id != ''",
        ) {
            if let Ok(rows) = query.query_map([cursor.read_to, newest], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            }) {
                for (id, process, thread) in rows.flatten() {
                    let Some(pid) = process
                        .strip_prefix("pid:")
                        .and_then(|rest| rest.split(':').next())
                        .and_then(|pid| pid.parse::<u32>().ok())
                    else {
                        continue;
                    };
                    let known = cursor.threads.entry(pid).or_insert((id, String::new()));
                    if id >= known.0 {
                        *known = (id, thread.to_lowercase());
                    }
                }
                cursor.read_to = newest;
            }
        }
    }
    pids.iter()
        .filter_map(|pid| {
            let (_, thread) = cursor.threads.get(pid)?;
            (!thread.is_empty()).then(|| (*pid, thread.clone()))
        })
        .collect()
}

/// When a process started, in seconds since the epoch, from `/proc`.
fn process_started_at(proc_root: &Path, pid: u32) -> Option<i64> {
    let stat = fs::read_to_string(proc_root.join(pid.to_string()).join("stat")).ok()?;
    // The command name can hold spaces and brackets; fields resume after
    // its closing bracket, with the start time the 20th of them.
    let ticks: i64 = stat
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()?;
    let boot: i64 = fs::read_to_string(proc_root.join("stat"))
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()?;
    // SAFETY: sysconf reads a constant and has no preconditions.
    let hertz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    (hertz > 0).then(|| boot + ticks / hertz as i64)
}

/// Codex terminal processes from the native process table used on machines
/// without `/proc`. The first argument must itself be the Codex executable;
/// matching a later word would mistake shells, editors, and this app for the
/// conversation owner. App-server is a reader, not an interactive owner.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn codex_commands<'a>(rows: impl IntoIterator<Item = &'a str>) -> Vec<(u32, String)> {
    let mut found = Vec::new();
    for row in rows {
        let row = row.trim();
        let Some(split) = row.find(char::is_whitespace) else {
            continue;
        };
        let Ok(pid) = row[..split].parse::<u32>() else {
            continue;
        };
        let command = row[split..].trim();
        let mut argv = command.split_whitespace();
        let executable = argv
            .next()
            .map(|arg| arg.trim_matches('"'))
            .and_then(|arg| arg.rsplit(['/', '\\']).next());
        if !matches!(executable, Some("codex" | "codex.exe"))
            || argv.next().is_some_and(|arg| arg == "app-server")
        {
            continue;
        }
        found.push((pid, command.to_string()));
    }
    found
}

#[cfg(all(unix, not(target_os = "linux")))]
fn native_codex_commands() -> Vec<(u32, String)> {
    crate::launch::blocking(crate::launch::Purpose::Probe, "ps")
        .args(["-axo", "pid=,args="])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .map(|output| codex_commands(output.lines()))
        .unwrap_or_default()
}

#[cfg(windows)]
fn native_codex_commands() -> Vec<(u32, String)> {
    // PowerShell and CIM are part of every Windows version Atelier supports.
    // Tabs make the PID boundary unambiguous even when CommandLine has spaces.
    crate::launch::blocking(crate::launch::Purpose::Probe, "powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId)`t$($_.CommandLine)\" }",
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .map(|output| codex_commands(output.lines()))
        .unwrap_or_default()
}

/// What each process was found to be the last time it was looked at: its
/// program and when its command line last changed, and its arguments when it
/// is a Codex terminal.
type ProcessCommands = HashMap<(PathBuf, u32), (ProcessMark, Option<Vec<Vec<u8>>>)>;

#[derive(Clone, PartialEq)]
struct ProcessMark {
    program: Option<PathBuf>,
    changed: Option<SystemTime>,
}

/// Every process's command line, read once.
///
/// The hold beat looks for Codex terminals every two seconds, once for each
/// Codex account, and read every process's command line on the machine to
/// find them: two read calls a process, thousands of processes, three
/// accounts, thirty beats a minute — most of what an idle server read. A
/// process's command line changes only when it starts another program, which
/// changes the program its `exe` link names, so a process is read once and
/// again only after that.
static PROCESS_COMMANDS: LazyLock<Mutex<ProcessCommands>> = LazyLock::new(Default::default);

/// The arguments of process `pid` when it is a Codex terminal (not its app
/// server), from what was read before when the process has not changed.
fn codex_command(
    known: &mut ProcessCommands,
    proc_root: &Path,
    pid: u32,
    folder: &Path,
) -> Option<Vec<Vec<u8>>> {
    let mark = ProcessMark {
        program: fs::read_link(folder.join("exe")).ok(),
        changed: fs::symlink_metadata(folder.join("cmdline"))
            .and_then(|meta| meta.modified())
            .ok(),
    };
    let key = (proc_root.to_path_buf(), pid);
    if let Some((seen, argv)) = known.get(&key) {
        if *seen == mark {
            return argv.clone();
        }
    }
    let command = fs::read(folder.join("cmdline")).ok()?;
    let argv: Vec<Vec<u8>> = command
        .split(|byte| *byte == 0)
        .filter(|arg| !arg.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    let executable = argv
        .first()
        .and_then(|arg| Path::new(std::str::from_utf8(arg).ok()?).file_name())
        .and_then(|name| name.to_str());
    let codex = executable == Some("codex")
        && !argv.get(1).is_some_and(|arg| arg.as_slice() == b"app-server");
    let argv = codex.then_some(argv);
    known.insert(key, (mark, argv.clone()));
    argv
}

/// Live Codex CLI processes grouped by their current thread. App-server is
/// excluded: it can list a thread without owning an interactive turn.
pub fn codex_thread_processes(
    proc_root: &Path,
    codex_home: &Path,
) -> (BTreeMap<String, BTreeSet<u32>>, HashMap<String, PathBuf>) {
    let mut found: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut rollout_paths = HashMap::new();
    // A thread named on argv is the provider's explicit current selection.
    // Processes started as bare `codex resume` need the latest process-log
    // thread instead; their open descriptors can include old rollouts retained
    // for history and are evidence of access, not current ownership.
    let mut explicit = HashSet::new();
    #[cfg(not(target_os = "linux"))]
    if proc_root == Path::new("/proc") {
        let commands = native_codex_commands();
        let pids: Vec<_> = commands.iter().map(|(pid, _)| *pid).collect();
        for (pid, command) in commands {
            let ids = uuid_in(&command);
            if ids.len() == 1 {
                explicit.insert(pid);
            }
            for id in ids {
                found.entry(id).or_default().insert(pid);
            }
        }
        for (pid, id) in logged_codex_threads(codex_home, None, &pids) {
            if explicit.contains(&pid) {
                continue;
            }
            found.entry(id).or_default().insert(pid);
        }
        return (found, rollout_paths);
    }
    let Ok(entries) = fs::read_dir(proc_root) else {
        return (found, rollout_paths);
    };
    let mut terminal_pids = Vec::new();
    let mut listed = HashSet::new();
    let mut known = PROCESS_COMMANDS.lock().unwrap_or_else(|e| e.into_inner());
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        listed.insert(pid);
        let Some(argv) = codex_command(&mut known, proc_root, pid, &entry.path()) else {
            continue;
        };
        let argv: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
        terminal_pids.push(pid);
        let mut ids = BTreeSet::new();
        for arg in &argv {
            ids.extend(uuid_in(&String::from_utf8_lossy(arg)));
        }
        if ids.len() == 1 {
            explicit.insert(pid);
        }
        if let Ok(fds) = fs::read_dir(entry.path().join("fd")) {
            for fd in fds.flatten() {
                let Ok(target) = fs::read_link(fd.path()) else {
                    continue;
                };
                let target_text = target.to_string_lossy();
                if !target_text.to_lowercase().contains("rollout-")
                    && !target_text.to_lowercase().contains(".codex/sessions")
                {
                    continue;
                }
                for id in uuid_in(&target_text) {
                    ids.insert(id.clone());
                    rollout_paths.insert(id, target.clone());
                }
            }
        }
        for id in ids {
            found.entry(id).or_default().insert(pid);
        }
    }
    known.retain(|(root, pid), _| root != proc_root || listed.contains(pid));
    drop(known);
    for (pid, id) in logged_codex_threads(codex_home, Some(proc_root), &terminal_pids) {
        if explicit.contains(&pid) {
            continue;
        }
        for pids in found.values_mut() {
            pids.remove(&pid);
        }
        found.retain(|_, pids| !pids.is_empty());
        found.entry(id).or_default().insert(pid);
    }
    (found, rollout_paths)
}

fn event_millis(row: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(row["timestamp"].as_str()?)
        .ok()
        .map(|time| time.timestamp_millis())
}

fn short_detail(text: &str) -> Option<String> {
    const ROOM: usize = 96;
    let line = text.lines().next()?.trim();
    if line.is_empty() {
        return None;
    }
    if line.chars().count() <= ROOM {
        return Some(line.to_string());
    }
    let mut short = line.chars().take(ROOM).collect::<String>();
    if let Some(end) = short.rfind(char::is_whitespace) {
        short.truncate(end);
    }
    Some(format!("{}…", short.trim_end()))
}

fn codex_item_detail(item: &Value) -> Option<String> {
    let action = item["commandActions"]
        .as_array()
        .and_then(|rows| rows.first());
    if let Some(action) = action {
        let subject = action["query"]
            .as_str()
            .or_else(|| action["path"].as_str())
            .unwrap_or_default();
        let prefix = match action["type"].as_str() {
            Some("search") => "Searching",
            Some("read") => "Reading",
            Some("listFiles") => "Listing",
            _ => "Running",
        };
        if let Some(subject) = short_detail(subject) {
            return Some(format!("{prefix} {subject}"));
        }
    }
    let command = match &item["command"] {
        Value::Array(parts) => {
            let parts: Vec<_> = parts.iter().filter_map(Value::as_str).collect();
            if parts.len() >= 3
                && Path::new(parts[0])
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| matches!(name, "bash" | "sh" | "zsh"))
                && matches!(parts[1], "-c" | "-lc")
            {
                parts[2].to_string()
            } else {
                parts.join(" ")
            }
        }
        Value::String(command) => command.clone(),
        _ => String::new(),
    };
    short_detail(&command)
}

fn codex_tool_detail(payload: &Value) -> Option<String> {
    let name = payload["name"]
        .as_str()
        .or_else(|| payload["item"]["tool"].as_str())?;
    match name.to_ascii_lowercase().as_str() {
        // These are transport method names, not useful activity words. The
        // following CommandExecution row carries the exact command; until it
        // arrives, "Running" is the complete truthful status.
        "exec" | "exec_command" | "write_stdin" | "wait" => None,
        "apply_patch" => Some("Editing files".into()),
        "view_image" => Some("Viewing an image".into()),
        name if name.starts_with("web") => Some("Browsing the web".into()),
        _ => short_detail(name),
    }
}

pub fn codex_activity_from_lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> ProviderActivity {
    let rows: Vec<Value> = lines
        .into_iter()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let mut started = None;
    let mut turn_since = None;
    let mut ended = None;
    for (at, row) in rows.iter().enumerate() {
        let kind = row
            .pointer("/payload/type")
            .or_else(|| row.get("type"))
            .and_then(Value::as_str);
        if kind == Some("task_started") {
            started = Some(at);
            turn_since = event_millis(row);
        }
        if matches!(kind, Some("task_complete" | "turn_aborted")) {
            ended = Some(at);
        }
    }
    if ended.is_some_and(|ended| started.is_none_or(|started| ended > started)) {
        return ProviderActivity::idle();
    }
    // Long tool-heavy turns routinely exceed the bounded tail above. Their
    // task_started anchor is then outside the window while current reasoning
    // and command rows remain inside it. A completion is always written at the
    // end and is the decisive idle anchor; without one, classify the activity
    // visible in the tail instead of flattening a live turn to Idle.
    let after = started.map_or(0, |at| at + 1);
    for row in rows[after..].iter().rev() {
        let payload = row.get("payload").unwrap_or(row);
        let kind = payload
            .get("type")
            .or_else(|| row.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        let item_kind = payload
            .pointer("/item/type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        if kind.contains("approval")
            || kind.contains("permission")
            || kind.contains("request_user_input")
            || item_kind.contains("approval")
            || item_kind.contains("permission")
        {
            return ProviderActivity {
                doing: ExternalDoing::Waiting,
                detail: payload["item"]
                    .get("tool")
                    .or_else(|| payload.get("name"))
                    .and_then(Value::as_str)
                    .and_then(short_detail),
                since: event_millis(row),
                turn_since,
            };
        }
        if kind.contains("compact")
            || kind.contains("summary")
            || item_kind.contains("compact")
            || item_kind.contains("summary")
        {
            return ProviderActivity {
                doing: ExternalDoing::Compacting,
                detail: None,
                since: event_millis(row),
                turn_since,
            };
        }
        if (kind.contains("custom_tool_call") || kind.contains("function_call"))
            && !kind.ends_with("_output")
            || item_kind.contains("commandexecution")
            || item_kind.contains("filechange")
        {
            let detail = if item_kind.contains("commandexecution") {
                codex_item_detail(&payload["item"])
            } else {
                codex_tool_detail(payload)
            };
            return ProviderActivity {
                doing: ExternalDoing::Running,
                detail,
                since: event_millis(row),
                turn_since,
            };
        }
        if item_kind.contains("agentmessage") || kind == "message" {
            return ProviderActivity {
                doing: ExternalDoing::Answering,
                detail: None,
                since: event_millis(row),
                turn_since,
            };
        }
        if kind.contains("reason") || item_kind.contains("reason") {
            return ProviderActivity {
                doing: ExternalDoing::Thinking,
                detail: None,
                since: event_millis(row),
                turn_since,
            };
        }
    }
    let doing = if rows.is_empty() {
        ExternalDoing::Idle
    } else {
        ExternalDoing::Working
    };
    ProviderActivity {
        doing,
        detail: None,
        since: rows.last().and_then(event_millis),
        turn_since,
    }
}

pub fn codex_doing_from_lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> ExternalDoing {
    codex_activity_from_lines(lines).doing
}

fn tail_lines(path: &Path, limit: u64) -> Vec<String> {
    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    let Ok(size) = file.metadata().map(|meta| meta.len()) else {
        return Vec::new();
    };
    let length = size.min(limit);
    if file.seek(SeekFrom::Start(size - length)).is_err() {
        return Vec::new();
    }
    let mut bytes = Vec::with_capacity(length as usize);
    if file.read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<_> = text.lines().map(str::to_string).collect();
    if size > length && !lines.is_empty() {
        lines.remove(0);
    }
    lines
}

/// Honest activity from the bounded tail of one Codex rollout.
///
/// A resumed CLI normally closes its rollout descriptor between writes, so
/// process-FD discovery alone cannot supply this path. The caller also keeps
/// paths learned from the provider index and uses this same bounded reader,
/// matching the former runtime without loading the transcript.
pub fn codex_activity_from_path(path: &Path) -> ProviderActivity {
    // Asked of every live Codex chat every beat; a rollout that has not
    // changed answers what it answered last time instead of its last 256 KB
    // being read and parsed again (bw-xeeqg.8).
    static SEEN: LazyLock<Mutex<HashMap<PathBuf, (u64, SystemTime, ProviderActivity)>>> =
        LazyLock::new(Default::default);
    let stamp = fs::metadata(path)
        .ok()
        .and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
    if let Some((size, moved)) = stamp {
        if let Some((seen_size, seen_moved, activity)) =
            SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(path)
        {
            if (*seen_size, *seen_moved) == (size, moved) {
                return activity.clone();
            }
        }
    }
    let lines = tail_lines(path, 256 * 1024);
    let activity = codex_activity_from_lines(lines.iter().map(String::as_str));
    if let Some((size, moved)) = stamp {
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() >= 512 {
            seen.clear();
        }
        seen.insert(path.to_path_buf(), (size, moved, activity.clone()));
    }
    activity
}

pub fn codex_doing_from_path(path: &Path) -> ExternalDoing {
    codex_activity_from_path(path).doing
}

/// One provider-neutral ownership snapshot, across every account.
///
/// A UUID is case-insensitive and duplicate provider observations are merged
/// instead of drawing two owners — which is also what makes the fan-out safe:
/// one terminal chat found under two accounts' record directories is still one
/// chat, and the merge puts its pids together rather than drawing it twice.
///
/// Each provider is given every directory its accounts live in. Reading only the
/// one the server booted with meant a chat open in a terminal on the work
/// account read as nobody's (bw-5ihw.8).
pub fn external_sessions(
    claude_configs: &[PathBuf],
    proc_root: &Path,
    codex_homes: &[PathBuf],
    now_ms: i64,
) -> Vec<ExternalSession> {
    let mut holds: BTreeMap<String, ExternalSession> = BTreeMap::new();
    for config in claude_configs {
        for hold in claude_external_sessions(config, proc_root, now_ms) {
            holds
                .entry(hold.id.to_lowercase())
                .and_modify(|known| known.pids.extend(&hold.pids))
                .or_insert(hold);
        }
    }
    let mut codex: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut rollouts: HashMap<String, PathBuf> = HashMap::new();
    for home in codex_homes {
        let (threads, found) = codex_thread_processes(proc_root, home);
        for (id, pids) in threads {
            codex.entry(id).or_default().extend(pids);
        }
        rollouts.extend(found);
    }
    for (id, pids) in codex {
        let activity = rollouts
            .get(&id)
            .map(|path| codex_activity_from_path(path))
            .unwrap_or(ProviderActivity {
                doing: ExternalDoing::Unknown,
                detail: None,
                since: None,
                turn_since: None,
            });
        holds
            .entry(id.clone())
            .and_modify(|hold| hold.pids.extend(&pids))
            .or_insert(ExternalSession {
                id,
                client: ExternalClient::Terminal,
                doing: activity.doing,
                detail: activity.detail,
                told: false,
                since: activity.since,
                turn_since: activity.turn_since,
                typical_ms: None,
                pids,
            });
    }
    holds.into_values().collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineGrowth {
    pub lines: Vec<String>,
    pub rewritten: bool,
    pub bytes_read: u64,
}

/// Incremental JSONL/NDJSON follower shared by external Claude and Codex
/// records. It emits only newline-terminated records and never duplicates one.
pub struct LineTail {
    path: PathBuf,
    position: u64,
    partial: Vec<u8>,
}

impl LineTail {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            position: 0,
            partial: Vec::new(),
        }
    }
    pub fn position(&self) -> u64 {
        self.position
    }
    pub fn through_line(&self) -> u64 {
        self.position.saturating_sub(self.partial.len() as u64)
    }
    pub fn seek(&mut self, position: u64) {
        self.position = position;
        self.partial.clear();
    }
    pub fn to_end(&mut self) {
        self.position = fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        self.partial.clear();
    }

    pub fn grown(&mut self) -> std::io::Result<LineGrowth> {
        let size = match fs::metadata(&self.path) {
            Ok(metadata) => metadata.len(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(LineGrowth::default())
            }
            Err(error) => return Err(error),
        };
        if size < self.position {
            self.position = size;
            self.partial.clear();
            return Ok(LineGrowth {
                rewritten: true,
                ..LineGrowth::default()
            });
        }
        if size == self.position {
            return Ok(LineGrowth::default());
        }
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(self.position))?;
        let mut fresh = Vec::with_capacity((size - self.position) as usize);
        file.take(size - self.position).read_to_end(&mut fresh)?;
        let bytes_read = fresh.len() as u64;
        self.position += bytes_read;
        self.partial.extend(fresh);
        let mut lines = Vec::new();
        while let Some(newline) = self.partial.iter().position(|byte| *byte == b'\n') {
            let mut line: Vec<_> = self.partial.drain(..=newline).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if let Ok(line) = String::from_utf8(line) {
                lines.push(line);
            }
        }
        Ok(LineGrowth {
            lines,
            rewritten: false,
            bytes_read,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_written_record_is_placed_with_its_chat() {
        let claude = PathBuf::from("/c/projects");
        let codex = PathBuf::from("/x/sessions");
        let id = |path: &str| {
            record_chat_id(Path::new(path), std::slice::from_ref(&claude), std::slice::from_ref(&codex))
        };
        let chat = "7e57c0de-0000-4000-8000-00000000abcd";
        assert_eq!(id(&format!("/c/projects/-work/{chat}.jsonl")).as_deref(), Some(chat));
        assert_eq!(
            id(&format!("/c/projects/-work/{}/subagents/agent-1.jsonl", chat.to_uppercase())).as_deref(),
            Some(chat)
        );
        assert_eq!(
            id(&format!("/x/sessions/2026/09/27/rollout-2026-09-27T10-00-00-{chat}.jsonl")).as_deref(),
            Some(chat)
        );
        assert_eq!(id("/c/projects/-work"), None);
        assert_eq!(id("/elsewhere/a.jsonl"), None);
    }

    #[test]
    fn a_record_tail_is_read_again_only_when_the_file_changed() {
        let directory = tempfile::tempdir().unwrap();
        let record = directory.path().join("chat.jsonl");
        // The clock sits 200 KB back, behind rows that carry none, so the
        // first window misses it and the read must widen to find it.
        let mut text = String::from("{\"type\":\"user\",\"timestamp\":\"2026-09-27T00:00:00Z\"}\n");
        for _ in 0..2_000 {
            text.push_str(&format!("{{\"type\":\"mode\",\"pad\":\"{}\"}}\n", "x".repeat(100)));
        }
        fs::write(&record, &text).unwrap();
        let spoke = stamp_ms("2026-09-27T00:00:00Z");
        assert_eq!(record_spoke_at(&record), spoke);
        assert_eq!(last_record_row(&record).unwrap()["type"], "mode");

        // Same size and the same modified time: the answer comes from memory,
        // so even a different clock on disk is not read.
        let moved = fs::metadata(&record).unwrap().modified().unwrap();
        fs::write(&record, text.replacen("2026-09-27", "2026-09-28", 1)).unwrap();
        File::options().write(true).open(&record).unwrap().set_modified(moved).unwrap();
        assert_eq!(record_spoke_at(&record), spoke);

        // A written line changes the file, and the new last row answers.
        let mut file = File::options().append(true).open(&record).unwrap();
        writeln!(file, "{{\"type\":\"assistant\",\"timestamp\":\"2026-09-27T00:00:05Z\"}}").unwrap();
        drop(file);
        assert_eq!(record_spoke_at(&record), stamp_ms("2026-09-27T00:00:05Z"));
        assert_eq!(last_record_row(&record).unwrap()["type"], "assistant");
    }

    const CHAT: &str = "6f729ab8-6b7d-4ad6-a78e-5dc8cc05eddb";
    const OTHER: &str = "33f85fdf-a589-44df-88d2-46f3ef386dbc";

    fn stat(start: &str) -> String {
        let mut fields = vec!["S"; 19];
        fields.push(start);
        format!("42 (codex (worker)) {}", fields.join(" "))
    }

    #[cfg(unix)]
    #[test]
    fn provider_pid_signals_fail_closed_outside_the_unix_pid_range() {
        let error = terminate_pid(u32::MAX).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }

    /// A chat open in a terminal on a second account is still detected.
    ///
    /// Each account keeps its own `sessions/` directory of markers, and the
    /// scan used to be handed one of them — the directory the server booted
    /// with — so a terminal chat on the work account read as nobody's, and the
    /// app would have let a second driver into it (bw-5ihw.8).
    #[test]
    fn a_hold_is_found_under_whichever_account_keeps_it() {
        const WORK_CHAT: &str = "99999999-9999-4999-8999-999999999999";
        let root = tempfile::tempdir().unwrap();
        let proc_root = root.path().join("proc");
        let mine = root.path().join("claude");
        let work = root.path().join("profiles/claude/work");
        for (config, pid, chat) in [(&mine, "42", CHAT), (&work, "43", WORK_CHAT)] {
            let sessions = config.join("sessions");
            fs::create_dir_all(&sessions).unwrap();
            fs::create_dir_all(proc_root.join(pid)).unwrap();
            fs::write(proc_root.join(format!("{pid}/stat")), stat("9001")).unwrap();
            let marker = serde_json::json!({
                "sessionId": chat, "pid": pid.parse::<u32>().unwrap(), "cwd": "/project",
                "startedAt": 100, "procStart": "9001", "entrypoint": "cli",
                "kind": "interactive"
            });
            fs::write(sessions.join(format!("{pid}.json")), marker.to_string()).unwrap();
        }
        let codex_home = root.path().join("codex");
        fs::create_dir_all(&codex_home).unwrap();

        let one_account = external_sessions(
            std::slice::from_ref(&mine),
            &proc_root,
            std::slice::from_ref(&codex_home),
            1_000,
        );
        assert_eq!(one_account.len(), 1, "only the booted account was scanned");

        let open: Vec<String> = external_sessions(
            &[mine.clone(), work.clone()],
            &proc_root,
            std::slice::from_ref(&codex_home),
            1_000,
        )
        .into_iter()
        .map(|hold| hold.id.to_lowercase())
        .collect();
        assert!(open.contains(&CHAT.to_lowercase()));
        assert!(open.contains(&WORK_CHAT.to_string()));

        // The same account named twice is still one hold, which is what makes
        // walking overlapping lists safe.
        let twice = external_sessions(
            &[mine.clone(), mine.clone()],
            &proc_root,
            std::slice::from_ref(&codex_home),
            1_000,
        );
        assert_eq!(twice.len(), 1);
    }

    #[test]
    fn native_workbench_services_external_claude_markers_require_the_same_process() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("claude");
        let sessions = config.join("sessions");
        let proc_root = root.path().join("proc");
        fs::create_dir_all(&sessions).unwrap();
        fs::create_dir_all(proc_root.join("42")).unwrap();
        fs::write(proc_root.join("42/stat"), stat("9001")).unwrap();
        let marker = serde_json::json!({
            "sessionId": CHAT, "pid": 42, "cwd": "/project", "startedAt": 100,
            "procStart": "9001", "entrypoint": "cli", "kind": "interactive",
            "status": "busy", "statusUpdatedAt": 123
        });
        fs::write(sessions.join("42.json"), marker.to_string()).unwrap();
        fs::write(
            sessions.join(format!("{CHAT}.doing.json")),
            serde_json::json!({"doing":"compacting","since":500,"detail":"auto"}).to_string(),
        )
        .unwrap();

        let holds = claude_external_sessions(&config, &proc_root, 1_000);
        assert_eq!(holds.len(), 1);
        assert_eq!(holds[0].doing, ExternalDoing::Compacting);
        assert_eq!(holds[0].client, ExternalClient::Terminal);
        assert!(holds[0].told);

        for (word, expected) in [
            ("thinking", ExternalDoing::Thinking),
            ("answering", ExternalDoing::Answering),
            ("running", ExternalDoing::Running),
            ("retrying", ExternalDoing::Retrying),
            ("helping", ExternalDoing::Helping),
            ("waiting", ExternalDoing::Waiting),
        ] {
            fs::write(
                sessions.join(format!("{CHAT}.doing.json")),
                serde_json::json!({"doing":word,"since":500,"detail":"specific"}).to_string(),
            )
            .unwrap();
            let hold = claude_external_sessions(&config, &proc_root, 1_000).remove(0);
            assert_eq!(hold.doing, expected, "{word}");
            assert_eq!(hold.detail.as_deref(), Some("specific"), "{word}");
            assert!(hold.told, "{word}");
        }

        fs::write(proc_root.join("42/stat"), stat("reused")).unwrap();
        assert!(claude_external_sessions(&config, &proc_root, 1_000).is_empty());
    }

    #[test]
    fn every_live_pid_is_retained_when_markers_name_the_same_chat() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("claude");
        let sessions = config.join("sessions");
        let proc_root = root.path().join("proc");
        fs::create_dir_all(&sessions).unwrap();
        for (pid, started_at, entrypoint) in [(42_u32, 100, "cli"), (43, 200, "sdk")] {
            fs::create_dir_all(proc_root.join(pid.to_string())).unwrap();
            fs::write(proc_root.join(format!("{pid}/stat")), stat("9001")).unwrap();
            fs::write(
                sessions.join(format!("{pid}.json")),
                serde_json::json!({
                    "sessionId": CHAT, "pid": pid, "cwd": "/project",
                    "startedAt": started_at, "procStart": "9001",
                    "entrypoint": entrypoint, "kind": "interactive"
                })
                .to_string(),
            )
            .unwrap();
        }

        let holds = claude_external_sessions(&config, &proc_root, 1_000);
        assert_eq!(holds.len(), 1);
        assert_eq!(
            holds[0].client,
            ExternalClient::Program,
            "newest marker supplies metadata"
        );
        assert_eq!(holds[0].pids, BTreeSet::from([42, 43]));
    }

    /**
     * A marker that last said "idle" does not go on saying it while the chat
     * is working (bw-t26l.20).
     *
     * The marker is written when a turn ends; the record is written on every
     * line of the next one. So for most of a working turn the marker's word is
     * the older of the two, and taking it at face value drew a busy terminal
     * chat as Idle on the list — which is what the user reported seeing "in a
     * lot of situations".
     */
    #[test]
    fn native_workbench_services_an_idle_marker_loses_to_a_record_still_being_written() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("claude");
        let sessions = config.join("sessions");
        let records = config.join("projects/-project");
        let proc_root = root.path().join("proc");
        fs::create_dir_all(&sessions).unwrap();
        fs::create_dir_all(&records).unwrap();
        fs::create_dir_all(proc_root.join("42")).unwrap();
        fs::write(proc_root.join("42/stat"), stat("9001")).unwrap();
        fs::write(
            sessions.join("42.json"),
            serde_json::json!({
                "sessionId": CHAT, "pid": 42, "cwd": "/project", "startedAt": 100,
                "procStart": "9001", "entrypoint": "cli", "kind": "interactive",
                "status": "idle", "statusUpdatedAt": 1_764_000_000_000i64
            })
            .to_string(),
        )
        .unwrap();

        let record = records.join(format!("{CHAT}.jsonl"));
        let working = serde_json::json!({
            "type":"assistant","timestamp":"2026-09-03T11:00:00.000Z",
            "message":{"content":[{"type":"tool_use","name":"Bash"}]}
        });
        fs::write(&record, format!("{working}\n")).unwrap();
        let hold = claude_external_sessions(&config, &proc_root, 1_764_000_060_000).remove(0);
        assert_eq!(
            hold.doing,
            ExternalDoing::Working,
            "the record has spoken since"
        );

        // And where the record has NOT spoken since, the marker's word stands.
        let answered = serde_json::json!({
            "type":"assistant","timestamp":"2025-01-01T00:00:00.000Z",
            "message":{"content":[{"type":"text","text":"Done."}]}
        });
        fs::write(&record, format!("{answered}\n")).unwrap();
        let hold = claude_external_sessions(&config, &proc_root, 1_764_000_060_000).remove(0);
        assert_eq!(hold.doing, ExternalDoing::Idle);
    }

    #[cfg(unix)]
    #[test]
    fn native_workbench_services_external_codex_uses_argv_fds_and_latest_process_log() {
        let root = tempfile::tempdir().unwrap();
        let proc_root = root.path().join("proc");
        let home = root.path().join("codex");
        fs::create_dir_all(&home).unwrap();
        for pid in [51, 52, 53] {
            fs::create_dir_all(proc_root.join(pid.to_string()).join("fd")).unwrap();
        }
        fs::write(
            proc_root.join("51/cmdline"),
            format!("/usr/bin/codex\0resume\0{CHAT}\0"),
        )
        .unwrap();
        fs::write(proc_root.join("52/cmdline"), b"codex\0resume\0").unwrap();
        fs::write(
            proc_root.join("53/cmdline"),
            format!("codex\0app-server\0{OTHER}\0"),
        )
        .unwrap();
        let rollout = home.join(format!("sessions/rollout-{OTHER}.jsonl"));
        fs::create_dir_all(rollout.parent().unwrap()).unwrap();
        fs::write(&rollout, "{}\n").unwrap();
        std::os::unix::fs::symlink(&rollout, proc_root.join("52/fd/7")).unwrap();
        let db = Connection::open(home.join("logs_2.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE logs (id INTEGER, ts INTEGER, ts_nanos INTEGER, process_uuid TEXT, thread_id TEXT);").unwrap();
        db.execute(
            "INSERT INTO logs VALUES (1, 9, 0, ?1, ?2)",
            ("pid:52:process", CHAT),
        )
        .unwrap();
        drop(db);

        let (threads, paths) = codex_thread_processes(&proc_root, &home);
        assert_eq!(threads[&CHAT.to_string()], BTreeSet::from([51, 52]));
        assert!(!threads.contains_key(OTHER));
        assert_eq!(paths[OTHER], rollout);
    }

    /// The process log is read from where it was last read to, and first from
    /// where the process started: a process's newest thread is kept across
    /// calls and moves on when it logs another (bw-xeeqg.6).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_codex_process_log_is_read_only_where_it_grew() {
        let root = tempfile::tempdir().unwrap();
        let proc_root = root.path().join("proc");
        let home = root.path().join("codex");
        fs::create_dir_all(proc_root.join("70")).unwrap();
        fs::create_dir_all(&home).unwrap();
        let hertz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as i64;
        // Booted at 1000, started 50 s later: rows before 1050 cannot be its.
        fs::write(proc_root.join("stat"), "cpu 0\nbtime 1000\n").unwrap();
        let mut fields = vec!["0"; 18];
        let ticks = (50 * hertz).to_string();
        fields.push(&ticks);
        fs::write(
            proc_root.join("70/stat"),
            format!("70 (codex (x)) S {}", fields.join(" ")),
        )
        .unwrap();
        assert_eq!(process_started_at(&proc_root, 70), Some(1050));

        let db = Connection::open(home.join("logs_2.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE logs (id INTEGER PRIMARY KEY, ts INTEGER, ts_nanos INTEGER, process_uuid TEXT, thread_id TEXT);",
        )
        .unwrap();
        let log = |id: i64, ts: i64, thread: &str| {
            db.execute(
                "INSERT INTO logs VALUES (?1, ?2, 0, 'pid:70:p', ?3)",
                (id, ts, thread),
            )
            .unwrap();
        };
        log(1, 1040, CHAT);
        log(2, 1060, "");
        let found = logged_codex_threads(&home, Some(&proc_root), &[70]);
        assert!(found.is_empty(), "a row from before the process started is not its thread");

        log(3, 1070, OTHER);
        assert_eq!(
            logged_codex_threads(&home, Some(&proc_root), &[70]),
            HashMap::from([(70, OTHER.to_string())])
        );
        log(4, 1080, CHAT);
        assert_eq!(
            logged_codex_threads(&home, Some(&proc_root), &[70]),
            HashMap::from([(70, CHAT.to_string())]),
            "the newest thread wins, read from the rows added since"
        );

        db.execute_batch("DELETE FROM logs;").unwrap();
        log(1, 1090, OTHER);
        assert_eq!(
            logged_codex_threads(&home, Some(&proc_root), &[70]),
            HashMap::from([(70, OTHER.to_string())]),
            "a log that started over is read from its start again"
        );
    }

    #[cfg(unix)]
    #[test]
    fn native_workbench_services_external_codex_wires_rich_activity_into_provider_hold() {
        let root = tempfile::tempdir().unwrap();
        let proc_root = root.path().join("proc");
        let claude_config = root.path().join("claude");
        let codex_home = root.path().join("codex");
        let fd_root = proc_root.join("61/fd");
        fs::create_dir_all(&fd_root).unwrap();
        fs::create_dir_all(&claude_config).unwrap();
        fs::write(
            proc_root.join("61/cmdline"),
            format!("/usr/bin/codex\0resume\0{CHAT}\0"),
        )
        .unwrap();
        let rollout = codex_home.join(format!("sessions/rollout-{CHAT}.jsonl"));
        fs::create_dir_all(rollout.parent().unwrap()).unwrap();
        fs::write(
            &rollout,
            concat!(
                r#"{"timestamp":"2026-09-02T10:00:00Z","payload":{"type":"task_started"}}"#,
                "\n",
                r#"{"timestamp":"2026-09-02T10:00:03Z","payload":{"type":"item_started","item":{"type":"CommandExecution","commandActions":[{"type":"read","path":"server/src/routes/workbench.rs"}]}}}"#,
                "\n"
            ),
        )
        .unwrap();
        std::os::unix::fs::symlink(&rollout, fd_root.join("7")).unwrap();

        let hold = external_sessions(
            std::slice::from_ref(&claude_config),
            &proc_root,
            std::slice::from_ref(&codex_home),
            0,
        )
        .into_iter()
        .find(|hold| hold.id == CHAT)
        .unwrap();
        assert_eq!(hold.doing, ExternalDoing::Running);
        assert_eq!(
            hold.detail.as_deref(),
            Some("Reading server/src/routes/workbench.rs")
        );
        assert_eq!(
            hold.since
                .zip(hold.turn_since)
                .map(|(step, turn)| step - turn),
            Some(3_000)
        );
    }

    #[test]
    fn native_workbench_services_external_codex_reads_non_linux_process_rows() {
        let rows = format!(
            "  41 /opt/homebrew/bin/codex resume {CHAT}\n\
               42 /opt/homebrew/bin/codex resume\n\
               43 /opt/homebrew/bin/codex app-server {OTHER}\n\
               44 /bin/zsh -lc codex resume {OTHER}\n\
               45 C:\\tools\\codex.exe resume {OTHER}\n"
        );
        let commands = codex_commands(rows.lines());
        assert_eq!(
            commands.iter().map(|row| row.0).collect::<Vec<_>>(),
            vec![41, 42, 45]
        );
        assert_eq!(uuid_in(&commands[0].1), vec![CHAT.to_string()]);
        assert_eq!(uuid_in(&commands[2].1), vec![OTHER.to_string()]);
    }

    #[test]
    fn native_workbench_services_external_codex_activity_is_bounded_and_honest() {
        assert_eq!(
            codex_doing_from_lines([r#"{"payload":{"type":"task_started"}}"#]),
            ExternalDoing::Working
        );
        assert_eq!(
            codex_doing_from_lines([
                r#"{"payload":{"type":"task_started"}}"#,
                r#"{"payload":{"type":"reasoning"}}"#,
            ]),
            ExternalDoing::Thinking
        );

        let command = codex_activity_from_lines([
            r#"{"timestamp":"2026-09-02T10:00:00Z","payload":{"type":"task_started"}}"#,
            r#"{"timestamp":"2026-09-02T10:00:03Z","payload":{"type":"item_started","item":{"type":"CommandExecution","command":["/bin/bash","-c","rg -n status server/src"],"commandActions":[{"type":"search","query":"status","path":"server/src"}]}}}"#,
        ]);
        assert_eq!(command.doing, ExternalDoing::Running);
        assert_eq!(command.detail.as_deref(), Some("Searching status"));
        assert_eq!(
            command
                .since
                .zip(command.turn_since)
                .map(|(step, turn)| step - turn),
            Some(3_000)
        );

        let shell = codex_activity_from_lines([
            r#"{"timestamp":"2026-09-02T10:00:00Z","payload":{"type":"task_started"}}"#,
            r#"{"timestamp":"2026-09-02T10:00:04Z","payload":{"type":"item_started","item":{"type":"CommandExecution","command":["/bin/bash","-c","cargo test --manifest-path server/Cargo.toml external"]}}}"#,
        ]);
        assert_eq!(
            shell.detail.as_deref(),
            Some("cargo test --manifest-path server/Cargo.toml external")
        );
        let transport = codex_activity_from_lines([
            r#"{"timestamp":"2026-09-02T10:00:00Z","payload":{"type":"task_started"}}"#,
            r#"{"timestamp":"2026-09-02T10:00:04Z","payload":{"type":"custom_tool_call","name":"exec"}}"#,
        ]);
        assert_eq!(transport.doing, ExternalDoing::Running);
        assert_eq!(transport.detail, None);
        assert_eq!(
            codex_doing_from_lines([
                r#"{"payload":{"type":"task_started"}}"#,
                r#"{"payload":{"type":"request_user_input"}}"#,
            ]),
            ExternalDoing::Waiting
        );
        assert_eq!(
            codex_doing_from_lines([
                r#"{"payload":{"type":"task_started"}}"#,
                r#"{"payload":{"type":"task_complete"}}"#,
            ]),
            ExternalDoing::Idle
        );
        // The start of a long turn may be older than the bounded status tail.
        // Current activity without a later completion is still current.
        assert_eq!(
            codex_doing_from_lines([
                r#"{"payload":{"type":"item_completed","item":{"type":"CommandExecution"}}}"#,
                r#"{"payload":{"type":"reasoning"}}"#,
            ]),
            ExternalDoing::Thinking
        );
        assert_eq!(
            codex_doing_from_lines([
                r#"{"payload":{"type":"reasoning"}}"#,
                r#"{"payload":{"type":"task_complete"}}"#,
            ]),
            ExternalDoing::Idle
        );
    }

    #[test]
    fn native_workbench_services_external_claude_tail_keeps_rich_states() {
        let root = tempfile::tempdir().unwrap();
        let record = root.path().join("chat.jsonl");
        fs::write(&record, serde_json::json!({
            "type":"assistant","isApiErrorMessage":true,
            "message":{"content":[{"type":"text","text":"You've hit your session limit · resets 4:40pm (Asia/Karachi)"}]}
        }).to_string()+"\n").unwrap();
        let (doing, _, detail) = record_doing(&record, i64::MAX).unwrap();
        assert_eq!(doing, ExternalDoing::Retrying);
        assert_eq!(detail.as_deref(), Some("resets 4:40pm"));

        fs::write(&record, serde_json::json!({
            "type":"assistant","message":{"content":[{"type":"tool_use","name":"Agent","input":{"description":"Check the migration"}}]}
        }).to_string()+"\n").unwrap();
        let (doing, _, detail) = record_doing(&record, i64::MAX).unwrap();
        assert_eq!(doing, ExternalDoing::Helping);
        assert_eq!(detail.as_deref(), Some("Check the migration"));

        fs::write(
            &record,
            serde_json::json!({
                "type":"assistant","message":{"content":[
                    {"type":"tool_use","name":"Agent","input":{"description":"Review the driver"}},
                    {"type":"tool_use","name":"Task","input":{"description":"Review the rows"}}
                ]}
            })
            .to_string()
                + "\n",
        )
        .unwrap();
        let (_, _, detail) = record_doing(&record, i64::MAX).unwrap();
        assert_eq!(detail.as_deref(), Some("2 subagents"));

        fs::write(
            &record,
            serde_json::json!({
                "type":"assistant","message":{"content":[{"type":"tool_use","name":"Agent","input":{
                    "description":"Work out why the compacting progress bar stays at the end"
                }}]}
            })
            .to_string()
                + "\n",
        )
        .unwrap();
        let (_, _, detail) = record_doing(&record, i64::MAX).unwrap();
        assert_eq!(
            detail.as_deref(),
            Some("Work out why the compacting progress bar stays…")
        );
    }

    /// A state a session announces lasts until its conversation writes the
    /// next line — which is what let five of the seven registrations go.
    #[test]
    fn what_a_chat_said_it_was_doing_ends_when_it_speaks_again() {
        let root = tempfile::tempdir().unwrap();
        let sessions = root.path().join("sessions");
        fs::create_dir_all(&sessions).unwrap();
        let chat = "e9d5c0f6-1111-4222-8333-444455556666";
        fs::write(
            sessions.join(format!("{chat}.doing.json")),
            serde_json::json!({"doing":"compacting","since":1_800_000_000_000i64,"detail":"auto"})
                .to_string(),
        )
        .unwrap();
        let now = 1_800_000_100_000i64;

        // Silent through the compaction — measured at 97 to 186 seconds on the
        // fourteen in this project's own longest record.
        let quiet = root.path().join("quiet.jsonl");
        fs::write(
            &quiet,
            "{\"type\":\"user\",\"timestamp\":\"2027-01-15T08:00:00.000Z\"}\n",
        )
        .unwrap();
        let before = record_spoke_at(&quiet);
        let (doing, _, detail) = told(&sessions, chat, now, before).expect("the claim to stand");
        assert_eq!(doing, ExternalDoing::Compacting);
        assert_eq!(detail.as_deref(), Some("auto"));

        // The boundary line lands: the compaction is over, and nothing had to
        // fire a second hook to say so.
        let spoken = root.path().join("spoken.jsonl");
        fs::write(
            &spoken,
            "{\"type\":\"system\",\"subtype\":\"compact_boundary\",\"timestamp\":\"2027-01-15T08:05:00.000Z\"}\n",
        )
        .unwrap();
        assert_eq!(told(&sessions, chat, now, record_spoke_at(&spoken)), None);

        // Bookkeeping rows carry no clock and must not end anything: a record
        // whose last line is one of those is read past, back to the last thing
        // the conversation actually said.
        let mixed = root.path().join("mixed.jsonl");
        fs::write(
            &mixed,
            "{\"type\":\"user\",\"timestamp\":\"2027-01-15T08:00:00.000Z\"}\n{\"type\":\"bridge-session\"}\n",
        )
        .unwrap();
        assert_eq!(record_spoke_at(&mixed), before);
    }

    /// The hook cannot clean up after a session that was killed, so the
    /// directory scan does. No stale files are left in the user's home directory.
    #[test]
    fn a_line_left_by_a_chat_that_is_gone_is_taken_away() {
        let root = tempfile::tempdir().unwrap();
        let sessions = root.path().join("sessions");
        fs::create_dir_all(&sessions).unwrap();
        let living = sessions.join("11111111-1111-4111-8111-111111111111.doing.json");
        let dead = sessions.join("22222222-2222-4222-8222-222222222222.doing.json");
        let theirs = sessions.join("3903.json");
        for path in [&living, &dead, &theirs] {
            fs::write(path, "{}").unwrap();
        }

        sweep_told(
            &sessions,
            &[ExternalSession {
                id: "11111111-1111-4111-8111-111111111111".into(),
                client: ExternalClient::Terminal,
                doing: ExternalDoing::Working,
                detail: None,
                told: false,
                since: None,
                turn_since: None,
                typical_ms: None,
                pids: BTreeSet::new(),
            }],
        );

        assert!(living.exists(), "it swept a chat that is still there");
        assert!(!dead.exists(), "it left a line behind");
        assert!(theirs.exists(), "it removed the tool's own marker");
    }

    #[test]
    fn native_workbench_services_external_claude_counts_only_live_detached_subagents() {
        let root = tempfile::tempdir().unwrap();
        let record = root.path().join("chat.jsonl");
        fs::write(&record, serde_json::json!({
            "type":"assistant","message":{"content":[{"type":"text","text":"I sent those off."}]}
        }).to_string()+"\n").unwrap();
        let subagents = root.path().join("chat/subagents");
        fs::create_dir_all(&subagents).unwrap();
        fs::write(subagents.join("agent-working.jsonl"), serde_json::json!({
            "type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{}}]}
        }).to_string()+"\n").unwrap();
        fs::write(
            subagents.join("agent-finished.jsonl"),
            serde_json::json!({
                "type":"assistant","message":{"content":[{"type":"text","text":"Done."}]}
            })
            .to_string()
                + "\n",
        )
        .unwrap();
        fs::write(subagents.join("agent-working.meta.json"), "{}").unwrap();

        let moved = fs::metadata(&record)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let (doing, since, detail) = record_doing(&record, moved + RECORD_QUIET_MS + 1).unwrap();
        assert_eq!(doing, ExternalDoing::Helping);
        assert!(since.is_some());
        assert_eq!(detail.as_deref(), Some("1 subagent"));
    }

    #[test]
    fn native_workbench_services_external_claude_drops_killed_subagent_ghosts() {
        let root = tempfile::tempdir().unwrap();
        let record = root.path().join("chat.jsonl");
        fs::write(&record, serde_json::json!({
            "type":"assistant","message":{"content":[{"type":"text","text":"Waiting elsewhere."}]}
        }).to_string()+"\n").unwrap();
        let subagents = root.path().join("chat/subagents");
        fs::create_dir_all(&subagents).unwrap();
        let subagent = subagents.join("agent-killed.jsonl");
        fs::write(&subagent, serde_json::json!({
            "type":"assistant","message":{"content":[{"type":"thinking","thinking":"unfinished"}]}
        }).to_string()+"\n").unwrap();
        let moved = fs::metadata(&subagent)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let (doing, since, detail) = record_doing(&record, moved + SUBAGENT_QUIET_MS + 1).unwrap();
        assert_eq!((doing, since, detail), (ExternalDoing::Idle, None, None));
    }

    #[test]
    fn native_workbench_services_external_tail_never_duplicates_or_emits_partial_lines() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("record.jsonl");
        let mut file = File::create(&path).unwrap();
        file.write_all("one\ntw".as_bytes()).unwrap();
        file.flush().unwrap();
        let mut tail = LineTail::new(&path);
        let first = tail.grown().unwrap();
        assert_eq!(first.lines, ["one"]);
        assert_eq!(tail.through_line(), 4);
        file.write_all("o\nthree\n".as_bytes()).unwrap();
        file.flush().unwrap();
        assert_eq!(tail.grown().unwrap().lines, ["two", "three"]);
        assert!(tail.grown().unwrap().lines.is_empty());

        fs::write(&path, "x\n").unwrap();
        let rewritten = tail.grown().unwrap();
        assert!(rewritten.rewritten);
        assert!(rewritten.lines.is_empty());
    }

    #[test]
    fn native_workbench_services_external_proc_stat_uses_the_last_parenthesis() {
        assert_eq!(proc_start(&stat("12345")), Some("12345"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn explicit_owner_token_survives_without_process_ancestry() {
        let root = tempfile::tempdir().unwrap();
        let process = root.path().join("42");
        std::fs::create_dir(&process).unwrap();
        std::fs::write(
            process.join("environ"),
            format!("PATH=/bin\0{OWNER_ENV}={}\0", owner_token()),
        )
        .unwrap();

        // There is deliberately no stat file and therefore no parent or group
        // to infer from. The per-instance token alone is sufficient proof.
        assert!(!in_a_group_this_process_started(42, root.path()));
        assert!(owned_by_this_process(42, root.path()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_workbench_services_external_a_member_of_a_group_we_lead_is_ours() {
        use std::io::BufRead as _;
        use std::os::unix::process::CommandExt as _;
        // A leader we started, with a member under it: the shape the ACP
        // adapter and its provider process have.
        let mut leader = std::process::Command::new("sh")
            .args(["-c", "sleep 60 & echo $!; wait"])
            .process_group(0)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(leader.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let member: u32 = line.trim().parse().unwrap();
        let proc_root = Path::new("/proc");
        assert!(
            in_a_group_this_process_started(member, proc_root),
            "the member under our leader"
        );
        assert!(
            !in_a_group_this_process_started(leader.id(), proc_root),
            "the leader itself is a plain child"
        );
        // A plain child in our own group is not ours by this rule either.
        let mut plain = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        assert!(
            !in_a_group_this_process_started(plain.id(), proc_root),
            "a plain child"
        );
        assert!(
            !in_a_group_this_process_started(std::process::id(), proc_root),
            "ourselves"
        );
        let _ = std::process::Command::new("kill")
            .args(["-9", &member.to_string()])
            .status();
        let _ = leader.kill();
        let _ = leader.wait();
        let _ = plain.kill();
        let _ = plain.wait();
    }
}

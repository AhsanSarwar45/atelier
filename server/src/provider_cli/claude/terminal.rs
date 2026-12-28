//! Which chats Claude Code has open, and what each is doing.
//!
//! Each of its processes writes a marker, `sessions/<pid>.json`, that names its
//! chat. What the chat is doing comes from the line a hook left beside the
//! marker (`super::doing_hook`), from the marker and from the chat's record.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Deserialize;
use serde_json::Value;

use super::{doing_hook, Claude, ABOUT};
use crate::provider_cli::terminal_chats::TerminalChats;
use crate::workbench::external::{last_row, pid_alive, proc_start, spoke_at, ExternalClient, ExternalDoing, ExternalSession, ProviderActivity};
use crate::workbench::records;
use crate::workbench::store::legacy_names::OLD_COMPACTING_STATE;

impl TerminalChats for Claude {
    fn open_now(&self, accounts: &[PathBuf], proc_root: &Path, now_ms: i64) -> Vec<ExternalSession> {
        accounts.iter().flat_map(|account| open_in(account, proc_root, now_ms)).collect()
    }

    fn doing(&self) -> Option<fn(record: &Path) -> ProviderActivity> {
        None
    }

    fn hook(&self, name: &str) -> Option<fn(event: &str)> {
        (name == doing_hook::HOOK_NAME).then_some(doing_hook::run)
    }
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
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|time| time.as_millis() as i64)
        else {
            continue;
        };
        if now_ms - moved > SUBAGENT_QUIET_MS
            || !last_row(&subagent).is_some_and(|row| answer_owed(&row))
        {
            continue;
        }
        count += 1;
        let began = metadata
            .created()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|time| time.as_millis() as i64)
            .unwrap_or(moved);
        since = Some(since.map_or(began, |old: i64| old.min(began)));
    }
    (count, since)
}

fn record_doing(path: &Path, now_ms: i64) -> Option<(ExternalDoing, Option<i64>, Option<String>)> {
    let row = last_row(path)?;
    let moved = fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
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
        old if old == OLD_COMPACTING_STATE => ExternalDoing::Compacting,
        "waiting" | "waiting_permission" => ExternalDoing::Waiting,
        "retrying" => ExternalDoing::Retrying,
        "helping" => ExternalDoing::Helping,
        _ => return None,
    })
}

/// The live markers of one account, with the newest marker supplying activity metadata and
/// every live marker contributing its PID. Keeping the complete PID set is
/// part of the ownership invariant: an Atelier-owned process must never hide a
/// second, genuinely external process that names the same chat.
fn open_in(config: &Path, proc_root: &Path, now_ms: i64) -> Vec<ExternalSession> {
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
            let record = records::find_lately(ABOUT.id, config, &marker.session_id);
            let spoke = record.as_deref().and_then(spoke_at);
            let said = told(&sessions, &marker.session_id, now_ms, spoke);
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
                let outrun = match (spoke, marker.status_at) {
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
                provider: ABOUT.id,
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
    let alive: HashSet<String> =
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

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: &str = "6f729ab8-6b7d-4ad6-a78e-5dc8cc05eddb";

    fn stat(start: &str) -> String {
        let mut fields = vec!["S"; 19];
        fields.push(start);
        format!("42 (codex (worker)) {}", fields.join(" "))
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

        let holds = open_in(&config, &proc_root, 1_000);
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
            let hold = open_in(&config, &proc_root, 1_000).remove(0);
            assert_eq!(hold.doing, expected, "{word}");
            assert_eq!(hold.detail.as_deref(), Some("specific"), "{word}");
            assert!(hold.told, "{word}");
        }

        fs::write(proc_root.join("42/stat"), stat("reused")).unwrap();
        assert!(open_in(&config, &proc_root, 1_000).is_empty());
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

        let holds = open_in(&config, &proc_root, 1_000);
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
        let hold = open_in(&config, &proc_root, 1_764_000_060_000).remove(0);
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
        let hold = open_in(&config, &proc_root, 1_764_000_060_000).remove(0);
        assert_eq!(hold.doing, ExternalDoing::Idle);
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
        let before = spoke_at(&quiet);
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
        assert_eq!(told(&sessions, chat, now, spoke_at(&spoken)), None);

        // Bookkeeping rows carry no clock and must not end anything: a record
        // whose last line is one of those is read past, back to the last thing
        // the conversation actually said.
        let mixed = root.path().join("mixed.jsonl");
        fs::write(
            &mixed,
            "{\"type\":\"user\",\"timestamp\":\"2027-01-15T08:00:00.000Z\"}\n{\"type\":\"bridge-session\"}\n",
        )
        .unwrap();
        assert_eq!(spoke_at(&mixed), before);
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
                provider: ABOUT.id,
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
            .duration_since(UNIX_EPOCH)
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
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let (doing, since, detail) = record_doing(&record, moved + SUBAGENT_QUIET_MS + 1).unwrap();
        assert_eq!((doing, since, detail), (ExternalDoing::Idle, None, None));
    }
}

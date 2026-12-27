//! Claude's dynamic workflows (the `Workflow` tool): one background task that
//! runs phases of agents.
//!
//! Claude streams the phases and agents while the run goes, and writes the
//! same list to `<session>/workflows/wf_*.json` when it ends. Each agent's
//! transcript is `<session>/subagents/workflows/<run>/agent-<id>.jsonl`.

use crate::workbench::protocol::Event;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// The agent type of a workflow's row.
pub const AGENT_TYPE: &str = "workflow";

/// Claude's own name for the task type, which rows saved before had.
pub const TASK_TYPE: &str = "local_workflow";

/// Enough of a label or an answer for its row.
const SHOWN: usize = 300;

/// A run's phases and agents from Claude's progress entries, or None when the
/// entries name neither.
pub fn progress(entries: &Value) -> Option<Value> {
    let entries = entries.as_array()?;
    let of_type = |kind: &'static str| {
        let mut found: Vec<&Value> = entries.iter().filter(|entry| entry["type"] == kind).collect();
        found.sort_by_key(|entry| entry["index"].as_i64());
        found
    };
    let phases: Vec<Value> = of_type("workflow_phase")
        .into_iter()
        .map(|phase| json!({"index": phase["index"], "title": words(&phase["title"])}))
        .collect();
    let agents: Vec<Value> = of_type("workflow_agent").into_iter().map(agent).collect();
    (!phases.is_empty() || !agents.is_empty()).then(|| json!({"phases": phases, "agents": agents}))
}

fn agent(entry: &Value) -> Value {
    let state = match entry["state"].as_str() {
        Some("done") => "done",
        Some("error") => "failed",
        // Claude says `start` both for an agent waiting for a free slot and
        // for one that has begun; only the second has a start time.
        Some("start") if entry["startedAt"].is_null() => "queued",
        _ => "running",
    };
    json!({
        "id": entry["agentId"],
        "label": words(&entry["label"]),
        "phase": entry["phaseIndex"],
        "model": entry["model"],
        "state": state,
        "startedAt": entry["startedAt"],
        "seconds": seconds(&entry["durationMs"]),
        "tokens": count(&entry["tokens"]),
        "calls": count(&entry["toolCalls"]),
        "doing": words(&entry["lastToolSummary"]).or_else(|| words(&entry["lastToolName"])),
        "result": words(&entry["error"]).or_else(|| words(&entry["resultPreview"])),
    })
}

fn words(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.chars().take(SHOWN).collect())
}

fn count(value: &Value) -> i64 {
    value.as_i64().unwrap_or_default().max(0)
}

fn seconds(milliseconds: &Value) -> i64 {
    count(milliseconds).saturating_add(500) / 1000
}

/// The folders Claude keeps beside a chat's transcript, the transcript's own
/// first. A chat moved to another project keeps the runs it made before the
/// move in the folder it had there.
fn session_folders(record: &Path) -> Vec<PathBuf> {
    let own = record.with_extension("");
    let Some(id) = own.file_name().map(|name| name.to_os_string()) else {
        return Vec::new();
    };
    let projects = record.parent().and_then(Path::parent).map(fs::read_dir);
    let mut folders = vec![own];
    for project in projects.into_iter().flatten().flatten().flatten() {
        let folder = project.path().join(&id);
        if folder != folders[0] && folder.is_dir() {
            folders.push(folder);
        }
    }
    folders
}

fn entries(folder: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path())
}

/// What Claude's own file says of a finished run, as the fields of its row:
/// `state`, `seconds`, `tokens`, `calls` and `workflow`. None while it runs.
pub fn finished_run(record: &Path, task_id: &str) -> Option<Map<String, Value>> {
    let run = session_folders(record)
        .iter()
        .flat_map(|folder| entries(&folder.join("workflows")))
        .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
        .filter_map(|path| fs::read_to_string(path).ok())
        .filter(|text| text.contains(task_id))
        .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
        .find(|run| run["taskId"] == task_id)?;
    let state = match run["status"].as_str()? {
        "completed" => "done",
        "failed" | "error" => "failed",
        "killed" | "stopped" | "cancelled" | "aborted" => "stopped",
        _ => return None,
    };
    let mut fields = Map::new();
    fields.insert("state".into(), json!(state));
    fields.insert("seconds".into(), json!(seconds(&run["durationMs"])));
    fields.insert("tokens".into(), json!(count(&run["totalTokens"])));
    fields.insert("calls".into(), json!(count(&run["totalToolCalls"])));
    if let Some(workflow) = progress(&run["workflowProgress"]) {
        fields.insert("workflow".into(), workflow);
    }
    Some(fields)
}

/// Give each workflow's ending its totals and agents, which the notice Claude
/// writes in the transcript leaves out. The notice's own state is kept.
pub fn fill_endings<'a>(record: &Path, events: impl IntoIterator<Item = &'a mut Value>) {
    for event in events {
        if event["type"] != "agent.finished" || !event["workflow"].is_null() {
            continue;
        }
        let run = event["agentId"].as_str().and_then(|task| finished_run(record, task));
        for (field, value) in run.into_iter().flatten().filter(|(field, _)| field != "state") {
            event[field] = value;
        }
    }
}

/// One agent's transcript as the rows a chat's page is made of, or None when
/// no workflow of this chat has such an agent.
pub fn agent_items(record: &Path, agent_id: &str) -> Option<Vec<Value>> {
    if agent_id.is_empty() || !agent_id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
        return None;
    }
    let name = format!("agent-{agent_id}.jsonl");
    let path = session_folders(record)
        .iter()
        .flat_map(|folder| entries(&folder.join("subagents/workflows")))
        .map(|run| run.join(&name))
        .find(|path| path.is_file())?;
    let events: Vec<Event> = super::history::subagent_transcript(&path, agent_id)
        .into_iter()
        .enumerate()
        .filter_map(|(seq, mut event)| {
            let fields = event.as_object_mut()?;
            fields.insert("sessionId".into(), json!(agent_id));
            fields.insert("seq".into(), json!(seq + 1));
            fields.entry("at").or_insert_with(|| json!(""));
            serde_json::from_value(event).ok()
        })
        .collect();
    Some(crate::workbench::projection::fold_all(&events).items().to_vec())
}

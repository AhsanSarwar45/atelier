//! The work an agent has running beside its turn: subagents, and the runs of
//! its workflows. The shapes are the same for every provider.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::capabilities::{Records, SubagentSettingsOf};

/// The agent type of a workflow run's row.
pub const WORKFLOW: &str = "workflow";

/// Give each workflow's ending its totals and agents, which the notice in the
/// chat's record leaves out. The notice's own state is kept.
pub fn fill_endings<'a>(records: &dyn Records, record: &Path, events: impl IntoIterator<Item = &'a mut Value>) {
    for event in events {
        if event["type"] != "agent.finished" || !event["workflow"].is_null() {
            continue;
        }
        let run = event["agentId"].as_str().and_then(|task| records.finished_run(record, task));
        for (field, value) in run.into_iter().flatten().filter(|(field, _)| field != "state") {
            event[field] = value;
        }
    }
}

/// Model and effort for each subagent a driven chat has started.
///
/// Where the agent never says which model or effort a subagent runs on, the
/// subagent's own record does, on its first reply. The driver asks here each
/// time it hears of a subagent, until that reply is written (bw-q2ldn).
///
/// Said as `agent.identified`, not `agent.progress`: the panel keeps only each
/// subagent's newest progress, so a later count would drop it.
pub struct SubagentSettings {
    read: SubagentSettingsOf,
    record: Option<PathBuf>,
    known: HashSet<String>,
}

impl SubagentSettings {
    pub fn new(read: SubagentSettingsOf) -> Self {
        Self { read, record: None, known: HashSet::new() }
    }

    /// One event for each named subagent whose settings are newly found.
    /// `find` looks up the chat's record, once.
    pub fn poll(&mut self, find: impl FnOnce() -> Option<PathBuf>, agents: &[String]) -> Vec<Value> {
        let wanted: Vec<&String> = agents.iter().filter(|agent| !self.known.contains(*agent)).collect();
        if wanted.is_empty() {
            return Vec::new();
        }
        if self.record.is_none() {
            self.record = find();
        }
        let Some(record) = &self.record else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for agent in wanted {
            let Some((model, effort)) = (self.read)(record, agent) else {
                continue;
            };
            self.known.insert(agent.clone());
            found.push(json!({
                "type":"agent.identified", "agentId":agent, "model":model, "effort":effort
            }));
        }
        found
    }

    /// Whether any of these subagents' settings are still unknown.
    pub fn waiting(&self, agents: &[String]) -> bool {
        agents.iter().any(|agent| !self.known.contains(agent))
    }
}

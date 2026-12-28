//! What Codex's agent says beyond ACP: its additions are under `codex`.

use serde_json::Value;

use crate::provider_cli::reader::{self, Reader, Said, Standing, Subagent, TokenTally};

pub struct CodexReader;

impl Reader for CodexReader {
    fn read(&mut self, update: &Value) -> Said {
        let codex = &update["_meta"]["codex"];
        let mut said = Said { standing: standing(codex), ..reader::shared(update) };
        if let Some(tool) = codex["collaboration"]["tool"].as_str() {
            let name = match tool {
                "spawn" => "spawn_agent",
                "wait" => "wait_agent",
                "sendMessage" => "send_message",
                other => other,
            };
            said.call.name = Some(name.into());
            said.call.title = said.call.name.clone();
        }
        let input = &update["rawInput"];
        let agent = &codex["subagent"];
        if update["sessionUpdate"] == "tool_call" && !agent.is_null() {
            said.subagent = Some(Subagent {
                agent_type: agent["name"].clone(),
                model: if agent["model"].is_null() { input["model"].clone() } else { agent["model"].clone() },
                effort: input["effort"].clone(),
                ..Subagent::default()
            });
        }
        said
    }

    fn spent(&self, answer: &Value) -> Option<(TokenTally, &'static str)> {
        reader::quota(answer)
    }
}

/// The state Codex gives the chat's thread, or the filing of it.
fn standing(codex: &Value) -> Option<Standing> {
    let thread = &codex["threadStatus"];
    if thread.is_null() {
        let filed = |state, label| Standing { state, label, ends_turn: false };
        return if codex["closed"] == true || codex["archived"] == true {
            Some(filed("dormant", "Asleep"))
        } else {
            (codex["archived"] == false).then(|| filed("idle", "Ready"))
        };
    }
    let waits = thread["activeFlags"]
        .as_array()
        .is_some_and(|flags| flags.iter().any(|flag| flag == "waitingOnApproval" || flag == "waitingOnUserInput"));
    let kind = thread["type"].as_str().unwrap_or_default();
    let (state, label) = match kind {
        "active" if waits => ("waiting_permission", "Needs input"),
        "active" => ("thinking", "Working"),
        "systemError" => ("errored", "Failed"),
        "notLoaded" => ("dormant", "Asleep"),
        _ => ("idle", "Ready"),
    };
    // A typed terminal state is an ending, even if the prompt RPC never
    // returns. Unknown metadata remains non-authoritative.
    Some(Standing { state, label, ends_turn: matches!(kind, "idle" | "systemError" | "notLoaded") })
}

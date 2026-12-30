//! What Codex's agent says beyond ACP: its additions are under `codex`.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

use super::{calls, failure, plans};
use crate::provider_cli::failure::{reported, Failure};
use crate::provider_cli::lines::Message;
use crate::provider_cli::reader::{self, Form, Reader, Report, Said, Standing, Subagent, TokenTally, Working};

pub struct CodexReader;

impl Reader for CodexReader {
    fn read(&mut self, update: &Value) -> Said {
        let codex = &update["_meta"]["codex"];
        // Codex compacts in a call of its own.
        let compacted = !update["_meta"]["contextCompaction"].is_null() && update["status"] == "completed";
        let mut said = Said { standing: standing(codex), call: calls::told(update), compacted, failure: reported(update, failure::read), ..reader::shared(update) };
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

    fn message<'a>(&self, role: &str, text: &'a str, over: bool) -> Message<'a> {
        plans::message(role, text, over)
    }

    fn spent(&self, answer: &Value) -> Option<(TokenTally, &'static str)> {
        reader::quota(answer)
    }

    fn failure(&self, error: &str) -> Option<Failure> {
        failure::read(error)
    }

    fn turn_ended(&mut self, answer: &Value, said: &str) -> Option<Failure> {
        reported(answer, failure::read).or_else(|| failure::refused(said))
    }

    fn form(&self, schema: &Value) -> Form {
        let mut form = Form::default();
        for (id, field) in reader::fields(schema) {
            let codex = &field["_meta"]["codex"];
            if let Some(question) = codex["questionId"].as_str().filter(|_| codex["isOtherAnswer"] == true) {
                form.own_words.insert(question.into(), id.clone());
            }
            if codex["isSecret"] == true {
                form.secrets.insert(id.clone());
            }
            form.notes |= !codex["isOther"].is_null();
        }
        form.notes |= !form.own_words.is_empty();
        form
    }

    fn kept_in(&mut self, _: &Path, _: &str) {}

    fn subagents(&mut self, _: &[String]) -> HashMap<String, Report> {
        HashMap::new()
    }

    fn working(&mut self, _: &str) -> Working {
        Working::default()
    }

    fn follows(&self) -> bool {
        false
    }

    fn followed(&mut self) -> Vec<reader::Run> {
        Vec::new()
    }
}

/// The state Codex gives the chat's thread, or the filing of it.
fn standing(codex: &Value) -> Option<Standing> {
    let thread = &codex["threadStatus"];
    if thread.is_null() {
        let filed = |state, label| Standing { state, label, ends_turn: false };
        return if codex["closed"] == true || codex["archived"] == true {
            Some(filed("dormant", "Closed"))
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
        "notLoaded" => ("dormant", "Closed"),
        _ => ("idle", "Ready"),
    };
    // A typed terminal state is an ending, even if the prompt RPC never
    // returns. Unknown metadata remains non-authoritative.
    Some(Standing { state, label, ends_turn: matches!(kind, "idle" | "systemError" | "notLoaded") })
}

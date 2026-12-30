//! What Claude's agent says beyond ACP: its additions are under `claudeCode`.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{json, Value};

use super::{failure, history, lines, workflows};
use crate::provider_cli::failure::{reported, Failure};
use crate::provider_cli::lines::Message;
use crate::provider_cli::reader::{self, Form, Reader, Report, Said, Subagent, TokenTally, Working};
use crate::provider_cli::tasks;
use crate::provider_cli::tools::{Call, Mcp};
use crate::workbench::acp::normalize::content_words;

/// Where a workflow's phases and agents are
/// (`scripts/providers/claude/adapter/workflows.mjs`).
const WORKFLOW: &str = "atelier.dev/workflow";

pub struct ClaudeReader;

impl Reader for ClaudeReader {
    fn read(&mut self, update: &Value) -> Said {
        let claude = &update["_meta"]["claudeCode"];
        let answer = &claude["toolResponse"];
        let mut said = Said {
            parent_call: words(&claude["parentToolUseId"]),
            in_background: answer["isAsync"] == true,
            started_agent: words(&answer["agentId"]),
            left_running: history::handed_off(answer),
            failure: reported(update, failure::read),
            plan: words(&update["rawInput"]["plan"]).filter(|plan| !plan.trim().is_empty()),
            ..reader::shared(update)
        };
        // A permission request says the tool in its title alone.
        let named = words(&claude["toolName"]).or_else(|| words(&update["title"]).filter(|title| title.starts_with("mcp__")));
        said.call = named.map(|name| call(&name, update["rawInput"].clone()));
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => said.compaction = compaction(&update["content"]),
            Some("tool_call") if claude["subagent"] == true => {
                let input = &update["rawInput"];
                said.subagent = Some(Subagent {
                    agent_type: claude["subagentType"].clone(),
                    model: input["model"].clone(),
                    effort: input["effort"].clone(),
                    ..Subagent::default()
                });
            }
            Some("tool_call_update") => {
                let agent_type = words(&update["rawInput"]["subagent_type"]).or_else(|| words(&claude["subagentType"]));
                said.subagent = agent_type.map(|name| Subagent { agent_type: json!(name), ..Subagent::default() });
            }
            Some("async_task_spawned") => {
                said.task_type = (update["taskType"] == workflows::TASK_TYPE).then_some(tasks::WORKFLOW);
            }
            Some("async_task_progress") => {
                said.workflow = workflows::progress(&update["_meta"][WORKFLOW]);
                if said.workflow.is_some() {
                    // Said once is enough: the list is long and sent often.
                    let mut kept = update.clone();
                    if let Some(meta) = kept["_meta"].as_object_mut() {
                        meta.remove(WORKFLOW);
                    }
                    said.kept = Some(kept);
                }
            }
            _ => {}
        }
        said
    }

    fn message<'a>(&self, role: &str, text: &'a str, over: bool) -> Message<'a> {
        lines::message(role, text, over)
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
        let question = |field: &Value| words(&field["_meta"]["_askUserQuestionCustomAnswer"]["questionId"]);
        let own_words: HashMap<_, _> = reader::fields(schema).filter_map(|(id, field)| Some((question(field)?, id.clone()))).collect();
        Form { notes: !own_words.is_empty(), own_words, preview: Some("/_meta/_claude~1askUserQuestionOption/preview"), ..Form::default() }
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

/// A call by the name Claude has for its tool, which Atelier shares. A tool of
/// an MCP server is `mcp__<server>__<method>`.
pub fn call(name: &str, input: Value) -> Call {
    let mcp = name.strip_prefix("mcp__").and_then(|rest| rest.split_once("__")).map(|(server, method)| Mcp::new(own_name(server), method));
    Call { mcp, ..Call::new(name, input) }
}

/// A server from claude.ai or from a plugin has that in front of its own name.
fn own_name(server: &str) -> &str {
    let owner = ["claude_ai_", "plugin_"]
        .into_iter()
        .find(|owner| server.get(..owner.len()).is_some_and(|start| start.eq_ignore_ascii_case(owner)));
    &server[owner.map_or(0, str::len)..]
}

fn words(value: &Value) -> Option<String> {
    value.as_str().filter(|text| !text.is_empty()).map(str::to_string)
}

/// The compaction the adapter could only say in words, read back as the
/// update it would have sent.
///
/// ACP's compaction kinds are unstable -- `schema/v2/schema.unstable.json`,
/// "**UNSTABLE** This capability is not part of the spec yet, and may be
/// removed or changed at any point" -- so an adapter built before them has
/// nowhere to put a compaction and reports it as agent message text instead.
/// Claude's switches on the SDK's structured signal and then throws that
/// structure away at the ACP boundary:
///
/// ```js
/// case "status":
///   if (E.status === "compacting")           -> agent_message_chunk "Compacting..."
///   else if (E.compact_result === "success") -> "\n\nCompacting completed."
///   else if (E.compact_result === "failed")  -> "\n\nCompacting failed" + reason
/// ```
///
/// Left as words, those chunks are appended to whatever message is open, so
/// a fold lands in the middle of the agent's last sentence: measured on one
/// real chat as nine "Compacting..." glued to the end of "Let me follow the
/// existing spec's shape." (bw-ryh3.1).
///
/// It exists to be deleted, the day that adapter sends `compaction_update`
/// itself.
///
/// The id leads with `_`, which the schema reserves for exactly this:
/// "Values beginning with `_` are reserved for implementation-specific
/// extensions."
fn compaction(content: &Value) -> Option<Value> {
    const STOOD_IN: &str = "_claude-acp-stand-in";
    let said = content_words(content)?;
    let said = said.trim();
    if said == "Compacting..." {
        return Some(json!({"compactionId":STOOD_IN, "status":"in_progress"}));
    }
    if said == "Compacting completed." {
        return Some(json!({"compactionId":STOOD_IN, "status":"completed"}));
    }
    // "." when the SDK gave no reason, ": <reason>" when it did.
    // Anything else that merely starts with those words is the agent
    // talking about compaction, not the adapter reporting one.
    let why = said.strip_prefix("Compacting failed")?;
    if why == "." {
        return Some(json!({"compactionId":STOOD_IN, "status":"failed", "error":Value::Null}));
    }
    let why = why.strip_prefix(':')?.trim();
    Some(json!({"compactionId":STOOD_IN, "status":"failed", "error":why}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(text: &str) -> Option<Value> {
        compaction(&json!({"type":"text","text":text}))
    }

    #[test]
    fn a_compaction_that_failed_carries_the_reason() {
        let failed = said("\n\nCompacting failed: the summary would not fit").expect("the adapter's failure line to be read");
        assert_eq!(failed["status"], "failed");
        assert_eq!(failed["error"], "the summary would not fit");
        // The SDK gave no reason for this one.
        let bare = said("\n\nCompacting failed.").expect("the bare failure line to be read");
        assert_eq!(bare["error"], Value::Null);
    }

    /// These are the adapter's OWN words, and the agent is allowed to use them:
    /// a reply that talks about compaction is still a reply.
    #[test]
    fn an_agent_talking_about_compaction_is_not_compacting() {
        for words in [
            "Compacting is off in this project.",
            "I ran Compacting... twice",
            "Compacting failed for a different reason entirely",
        ] {
            assert!(said(words).is_none(), "{words:?} is the agent talking, not the adapter reporting");
        }
    }
}

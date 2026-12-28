//! Codex's names for its tools, turned into Atelier's.
//!
//! The same tool has one name in the app server, another in a rollout, and an
//! older build of Atelier stored either.

use serde_json::{json, Value};

use super::script;
use crate::provider_cli::tools::{self, Call, Mcp};

/// The call an update is about, where Codex names its tool. Most calls carry a
/// title in prose instead, and ACP says what those are.
pub fn told(update: &Value) -> Option<Call> {
    let input = &update["rawInput"];
    if let Some(tool) = update["_meta"]["codex"]["collaboration"]["tool"].as_str() {
        let mut call = collaboration(tool, input.clone());
        call.title = Some(call.name.clone());
        return Some(call);
    }
    if let (Some(server), Some(tool)) = (input["server"].as_str(), input["tool"].as_str()) {
        return Some(mcp(&format!("mcp.{server}.{tool}"), server, tool, input["arguments"].clone()));
    }
    let title = update["title"].as_str()?;
    (input["arguments"].is_object() && known(title).is_some()).then(|| call(title, input["arguments"].clone()))
}

/// A tool for working with subagents. `wait` waits for one here, and for a
/// running command everywhere else.
pub fn collaboration(tool: &str, input: Value) -> Call {
    call(if tool == "wait" { "wait_agent" } else { tool }, input)
}

/// A call by the name it has in a rollout or in a stored row.
pub fn call(name: &str, input: Value) -> Call {
    match name {
        "apply_patch" => patched(&said(&input)),
        "exec" | "exec_command" | "shell" => ran(&input),
        "wait" => Call::new(tools::WAIT, json!({})),
        tools::BASH => Call { carries: script::carries(input["command"].as_str().unwrap_or_default()), ..Call::new(name, input) },
        _ => match (known(name), server_of(name, &input)) {
            (Some(tools::READ), _) => looked(input),
            (Some(known @ (tools::WAIT | tools::WEB_SEARCH)), _) => Call::new(known, input),
            (Some(known), _) => Call::new(known, addressed(input)),
            (None, Some((server, tool))) => {
                let given = if input["arguments"].is_object() { input["arguments"].clone() } else { input };
                mcp(name, &server, &tool, given)
            }
            (None, None) if input.is_object() || input.is_null() => Call::new(name, input),
            (None, None) => Call::new(name, json!({"input":input})),
        },
    }
}

pub fn mcp(name: &str, server: &str, tool: &str, input: Value) -> Call {
    Call { mcp: Some(Mcp::new(server, tool)), ..Call::new(name, input) }
}

fn known(name: &str) -> Option<&'static str> {
    Some(match name {
        "spawn" | "spawnAgent" | "spawn_agent" => tools::AGENT,
        "sendMessage" | "send_message" | "sendInput" | "send_input" => tools::SEND_MESSAGE,
        "followup_task" => tools::FOLLOW_UP_AGENT,
        "interrupt_agent" => tools::STOP_AGENT,
        "closeAgent" | "close_agent" => tools::CLOSE_AGENT,
        "resumeAgent" | "resume_agent" => tools::RESUME_AGENT,
        "wait_agent" => tools::WAIT_FOR_AGENT,
        "list_agents" => tools::LIST_AGENTS,
        "write_stdin" => tools::WAIT,
        "request_user_input" => "AskUserQuestion",
        "view_image" | "View image" => tools::READ,
        "Web search" => tools::WEB_SEARCH,
        _ => return None,
    })
}

/// The arguments of a tool for subagents by the names the screens read.
fn addressed(mut input: Value) -> Value {
    let Some(fields) = input.as_object_mut() else {
        return json!({});
    };
    for (codex, ours) in [("message", "prompt"), ("task_name", "subagent_type"), ("target", "to"), ("id", "to"), ("receiverThreadIds", "to")] {
        let Some(value) = fields.remove(codex) else {
            continue;
        };
        let value = match value.as_array().map(Vec::as_slice) {
            Some([]) => continue,
            Some([one]) => one.clone(),
            _ => value,
        };
        fields.entry(ours).or_insert(value);
    }
    input
}

fn looked(mut input: Value) -> Call {
    if let Some(path) = input["path"].as_str().map(str::to_string) {
        input["file_path"] = json!(path);
    }
    Call::new(tools::READ, input)
}

/// `mcp.<server>.<tool>` from the app server, `<server>/<tool>` in an import.
fn server_of(name: &str, input: &Value) -> Option<(String, String)> {
    if let (Some(server), Some(tool)) = (input["server"].as_str(), input["tool"].as_str()) {
        return Some((server.into(), tool.into()));
    }
    let (server, tool) = name.strip_prefix("mcp.").and_then(|rest| rest.split_once('.')).or_else(|| name.split_once('/'))?;
    let word = |part: &str| !part.is_empty() && part.chars().all(|at| at.is_alphanumeric() || matches!(at, '_' | '-' | '.'));
    (word(server) && word(tool)).then(|| (server.into(), tool.into()))
}

/// A command, or the script code mode ran in the place of one. Only the start
/// of a long one is kept.
fn ran(input: &Value) -> Call {
    let text = said(input);
    if text.contains("tools.apply_patch(") || text.contains("*** Begin Patch") {
        return patched(&text);
    }
    let command = text.chars().take(500).collect::<String>();
    Call { carries: script::carries(&text), ..Call::new(tools::BASH, json!({"command":command})) }
}

fn patched(patch: &str) -> Call {
    let files = script::patched_files(patch);
    let input = files.first().map_or_else(|| json!({}), |first| json!({"file_path":first, "files":files}));
    let carries = if files.len() > 1 { script::edits(&files) } else { Vec::new() };
    Call { carries, ..Call::new(tools::EDIT, input) }
}

/// What the call was given, as text: the whole input, or the one argument that
/// is the command or the patch.
fn said(input: &Value) -> String {
    let given = ["cmd", "command", "input", "patch"].iter().map(|key| &input[*key]).find(|value| !value.is_null()).unwrap_or(input);
    match given {
        Value::String(text) => text.clone(),
        Value::Array(words) => words.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
        _ => given.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_has_one_name_wherever_codex_wrote_it() {
        for (codex, ours) in [
            ("spawn_agent", "Agent"),
            ("spawnAgent", "Agent"),
            ("sendInput", "SendMessage"),
            ("followup_task", "FollowUpAgent"),
            ("interrupt_agent", "StopAgent"),
            ("close_agent", "CloseAgent"),
            ("resume_agent", "ResumeAgent"),
            ("wait_agent", "WaitForAgent"),
            ("list_agents", "ListAgents"),
            ("wait", "Wait"),
            ("write_stdin", "Wait"),
            ("request_user_input", "AskUserQuestion"),
            ("Web search", "WebSearch"),
        ] {
            assert_eq!(call(codex, json!({})).name, ours, "{codex}");
            // A row this build stored is read once more with the old ones.
            assert_eq!(call(ours, json!({})).name, ours);
        }
        assert_eq!(collaboration("wait", json!({})).name, "WaitForAgent");
        assert_eq!(call("tool_of_tomorrow", json!({"a":1})), Call::new("tool_of_tomorrow", json!({"a":1})));
    }

    #[test]
    fn a_subagent_is_addressed_by_the_same_arguments() {
        let sent = call("send_message", json!({"target":"agent-1", "message":"Check it"}));
        assert_eq!(sent.input, json!({"to":"agent-1", "prompt":"Check it"}));
        let started = call("spawn_agent", json!({"task_name":"reviewer", "message":"Check it"}));
        assert_eq!(started.input, json!({"subagent_type":"reviewer", "prompt":"Check it"}));
        assert_eq!(call("Agent", started.input.clone()), started);
        assert_eq!(collaboration("wait", json!({"receiverThreadIds":["a"]})).input, json!({"to":"a"}));
        assert_eq!(collaboration("wait", json!({"receiverThreadIds":["a","b"]})).input, json!({"to":["a","b"]}));
        assert_eq!(collaboration("wait", json!({"receiverThreadIds":[]})).input, json!({}));
    }

    #[test]
    fn a_call_to_a_server_says_which() {
        let asked = Some(Mcp::new("linear", "get_issue"));
        let live = call("mcp.linear.get_issue", json!({"server":"linear", "tool":"get_issue", "arguments":{"id":"KEY-1"}}));
        assert_eq!((&live.mcp, &live.input), (&asked, &json!({"id":"KEY-1"})));
        // A row already stored with its own arguments reads the same.
        assert_eq!(call("mcp.linear.get_issue", live.input.clone()), live);
        assert_eq!(call("linear/get_issue", json!({"id":"KEY-1"})).mcp, asked);
        // A title in prose that happens to hold a slash.
        assert_eq!(call("cat /etc/hosts", json!({})).mcp, None);
    }

    #[test]
    fn a_patch_is_an_edit_of_each_file_it_names() {
        let one = call("apply_patch", json!("*** Begin Patch\n*** Update File: /w/a.rs\n@@\n*** End Patch"));
        assert_eq!((one.name.as_str(), &one.input["file_path"], one.carries.len()), ("Edit", &json!("/w/a.rs"), 0));
        let two = call("exec", json!("*** Begin Patch\n*** Add File: /w/a.rs\n*** Delete File: /w/b.rs\n*** End Patch"));
        assert_eq!(two.input["files"], json!(["/w/a.rs", "/w/b.rs"]));
        assert_eq!(two.carries.iter().map(|call| &call.input["file_path"]).collect::<Vec<_>>(), ["/w/a.rs", "/w/b.rs"]);
    }

    #[test]
    fn a_command_is_read_whichever_argument_holds_it() {
        for given in [json!("pwd"), json!({"cmd":"pwd"}), json!({"command":["pwd"]})] {
            assert_eq!(call("exec_command", given), Call::new("Bash", json!({"command":"pwd"})));
        }
    }
}

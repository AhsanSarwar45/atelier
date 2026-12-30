//! The tools of DeepSeek Harness, named as Atelier names them. `tools.mjs`
//! sends a tool's own name and arguments with its call.

use serde_json::{json, Value};

use crate::provider_cli::patch;
use crate::provider_cli::tools::{self, object, Call};

/// The call an update or a permission request is about.
pub fn told(update: &Value) -> Option<Call> {
    let said = &update["_meta"]["atelier"];
    let tool = said["tool"].as_str()?;
    let input = &update["rawInput"];
    Some(match (said["mcp"]["server"].as_str(), said["mcp"]["method"].as_str()) {
        (Some(server), Some(method)) => Call::to_server(server, method, input.clone()),
        _ => call(tool, input),
    })
}

fn call(tool: &str, input: &Value) -> Call {
    let named = |name: &str| Call::new(name, input.clone());
    let titled = |name: &str| Call::titled(name, input.clone());
    // With its own name for a title, a call is shown in Atelier's words for it.
    let known = |name: &str, input: Value| Call { title: Some(name.to_string()), ..Call::new(name, input) };
    match tool {
        // dsh has PowerShell for its shell on Windows.
        "bash" | "pwsh" => Call { title: input["command"].as_str().map(str::to_string), ..named(tools::BASH) },
        "read" | "read_image" => titled(tools::READ),
        "write" => titled(tools::WRITE),
        "edit" => titled(tools::EDIT),
        "apply_patch" => patch::call(input["input"].as_str().unwrap_or_default()),
        "glob" => named(tools::GLOB),
        "grep" => named(tools::GREP),
        "web_fetch" => titled(tools::WEB_FETCH),
        "web_search" => Call::new(tools::WEB_SEARCH, json!({"query": words(&input["queries"])})),
        "job_output" => Call::new(tools::BASH_OUTPUT, object([("bash_id", input["job_id"].clone())])),
        "job_kill" => Call::new(tools::KILL_SHELL, object([("shell_id", input["job_id"].clone())])),
        "send_message" => known(tools::SEND_MESSAGE, object([("to", input["agent"].clone()), ("prompt", input["message"].clone())])),
        "wait_agent" => known(tools::WAIT_FOR_AGENT, input.clone()),
        "list_agents" => known(tools::LIST_AGENTS, input.clone()),
        "ask_user_question" => known(tools::ASK, input.clone()),
        "skill" => known("Skill", object([("skill", input["name"].clone())])),
        "workflow" => known(tools::WORKFLOW, input.clone()),
        "subagent" | "subagent_fork" => known(tools::AGENT, input.clone()),
        _ => named(tool),
    }
}

fn words(list: &Value) -> String {
    let words: Vec<_> = list.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    words.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(tool: &str, input: Value) -> Value {
        json!({"_meta": {"atelier": {"tool": tool}}, "rawInput": input})
    }

    #[test]
    fn a_tool_has_ateliers_name_and_arguments() {
        for (tool, input, name, given) in [
            ("bash", json!({"command": "ls"}), tools::BASH, json!({"command": "ls"})),
            ("pwsh", json!({"command": "dir"}), tools::BASH, json!({"command": "dir"})),
            ("web_search", json!({"queries": ["a", "b"]}), tools::WEB_SEARCH, json!({"query": "a, b"})),
            ("job_output", json!({"job_id": "job-1", "wait": true}), tools::BASH_OUTPUT, json!({"bash_id": "job-1"})),
            ("skill", json!({"name": "review"}), "Skill", json!({"skill": "review"})),
            ("update_goal", json!({"status": "done"}), "update_goal", json!({"status": "done"})),
        ] {
            let call = told(&update(tool, input)).unwrap();
            assert_eq!((call.name.as_str(), &call.input), (name, &given), "{tool}");
        }
        assert_eq!(told(&json!({"rawInput": {}})), None);
    }

    #[test]
    fn a_call_that_only_atelier_has_words_for_is_titled_with_its_name() {
        for (tool, name) in [
            ("send_message", tools::SEND_MESSAGE),
            ("wait_agent", tools::WAIT_FOR_AGENT),
            ("list_agents", tools::LIST_AGENTS),
            ("ask_user_question", tools::ASK),
            ("skill", "Skill"),
            ("workflow", tools::WORKFLOW),
            ("subagent", tools::AGENT),
        ] {
            let call = told(&update(tool, json!({"name": "review"}))).unwrap();
            assert_eq!((call.name.as_str(), call.title.as_deref()), (name, Some(name)), "{tool}");
        }
        assert_eq!(told(&update("update_goal", json!({}))).unwrap().title, None, "the plugin's own title stays");
    }

    #[test]
    fn a_patch_is_an_edit_of_its_files() {
        let patch = "*** Begin Patch\n*** Update File: a.txt\n@@\n-one\n+two\n*** Add File: b.txt\n+three\n*** End Patch";
        let call = told(&update("apply_patch", json!({"input": patch}))).unwrap();
        assert_eq!((call.name.as_str(), &call.input["file_path"], call.carries.len()), (tools::EDIT, &json!("a.txt"), 2));
    }

    #[test]
    fn a_servers_tool_goes_to_the_server_under_the_users_name() {
        let mut update = update("mcp__my_notes_1a2b3c4d__look_up", json!({"topic": "tea"}));
        update["_meta"]["atelier"]["mcp"] = json!({"server": "my notes", "method": "look_up"});
        let mcp = told(&update).unwrap().mcp.unwrap();
        assert_eq!((mcp.server.as_str(), mcp.method.as_str()), ("my notes", "look_up"));
    }
}

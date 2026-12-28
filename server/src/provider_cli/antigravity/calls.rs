//! Antigravity's names for its tools and their arguments, turned into
//! Atelier's. A chat's record has them too, and older records have the names
//! its tools had before.

use serde_json::{json, Map, Value};

use crate::provider_cli::tools::{self, Call, Mcp};

/// The tool that writes the agent's checklist.
pub const CHECKLIST: &str = "update_steps";
/// The tool that starts a subagent.
pub const SUBAGENT: &str = "invoke_subagent";
/// The tool that runs a workflow.
pub const WORKFLOW: &str = "run_workflow";
/// The tool that starts agents which work beside each other, and that manages
/// them.
pub const SWARM: &str = "swarm";
/// The tool by which an agent of a workflow gives its answer.
pub const FINISH: &str = "finish";
pub const COMMAND: &str = "run_command";
/// The tool that calls a tool of an MCP server.
pub const TO_MCP: &str = "call_mcp_tool";

/// What the title of a call to an MCP server begins with, before the tool.
pub const MCP_TITLE: &str = "MCP Tool ";
/// What the name of an MCP server's tool begins with, where the model is given
/// the tool itself: `mcp_<server>_<tool>`.
const MCP_NAME: &str = "mcp_";

/// The type and the role of each agent that a call starts. The agents of a
/// workflow are not among them: its script starts those.
pub fn started(name: &str, input: &Value) -> Vec<(String, String)> {
    let words = |value: &Value| value.as_str().unwrap_or_default().to_string();
    match name {
        SUBAGENT => {
            let several = input["Subagents"].as_array().filter(|several| !several.is_empty());
            several.map_or(std::slice::from_ref(input), Vec::as_slice).iter().map(|one| (words(&one["TypeName"]), words(&one["Role"]))).collect()
        }
        SWARM if input["action"] == "add" => {
            let count = input["tasks"].as_array().map(Vec::len).or_else(|| input["n"].as_u64().map(|count| count as usize));
            vec![("worker".to_string(), format!("Swarm Worker ({})", words(&input["name"]))); count.unwrap_or(1).clamp(1, 100)]
        }
        _ => Vec::new(),
    }
}

/// The call an update is about.
pub fn told(update: &Value) -> Option<Call> {
    let name = name_of(update)?;
    let input = update["rawInput"].clone();
    let method = update["title"].as_str().and_then(|title| title.strip_prefix(MCP_TITLE));
    // The server and its tool are both free to have the `_` between them, and
    // the title says where the tool begins.
    let server = method.and_then(|method| name.strip_prefix(MCP_NAME)?.strip_suffix(method)?.strip_suffix('_'));
    let mut call = match (server, method) {
        (Some(server), Some(method)) => mcp(server, method, input),
        _ => call(name, input),
    };
    // Its title for a call it has no words for has its own name of the tool.
    if call.title.is_none() && call.name != name && update["title"] == format!("Run {name}") {
        call.title = Some(call.name.clone());
    }
    Some(call)
}

/// The name of the tool. A permission request comes without it, and there the
/// arguments say which of the tools that ask it is.
pub fn name_of(update: &Value) -> Option<&str> {
    let has = |argument: &str| !update["rawInput"][argument].is_null();
    update["name"].as_str().or_else(|| {
        Some(match () {
            _ if has("CommandLine") => COMMAND,
            _ if has("ServerName") && has("ToolName") => TO_MCP,
            _ if has("Path") && has("Content") => "write_file",
            _ if has("Path") && (has("Target") || has("Edits")) => "edit_file",
            _ if has("Path") => "read_file",
            _ if has("Url") => "read_url_content",
            _ => return None,
        })
    })
}

/// A call by the name it has in a record or in a stored row. One that already
/// has Atelier's name is left as it is.
pub fn call(name: &str, input: Value) -> Call {
    let input = if input.is_object() { input } else { json!({}) };
    let given = |argument: &str| input[argument].clone();
    let first = |arguments: &[&str]| arguments.iter().map(|argument| given(argument)).find(|value| !value.is_null()).unwrap_or_default();
    let path = || first(&["Path", "AbsolutePath", "TargetFile", "DirectoryPath", "SearchPath", "SearchDirectory"]);
    let (name, input) = match name {
        "read_file" | "view_file" => (tools::READ, read(path(), &input)),
        "write_file" | "write_to_file" => (tools::WRITE, object([("file_path", path()), ("content", first(&["Content", "CodeContent"]))])),
        "edit_file" | "replace_file_content" | "multi_replace_file_content" => edited(path(), &input),
        COMMAND => (tools::BASH, object([("command", given("CommandLine")), ("description", given("toolSummary")), ("cwd", given("Cwd"))])),
        "search_web" => (tools::WEB_SEARCH, object([("query", given("query")), ("domain", given("domain"))])),
        "read_url_content" => (tools::WEB_FETCH, object([("url", given("Url"))])),
        "list_dir" => (tools::GLOB, object([("pattern", path().as_str().map(|path| format!("{}/*", path.trim_end_matches('/'))).into())])),
        "find_by_name" => (tools::GLOB, object([("pattern", given("Pattern")), ("path", path())])),
        "grep_search" => (tools::GREP, object([("pattern", given("Query")), ("path", path())])),
        "manage_task" if input["Action"] == "kill" => (tools::KILL_SHELL, object([("shell_id", given("TaskId"))])),
        "manage_task" => (tools::BASH_OUTPUT, object([("bash_id", given("TaskId")), ("input", given("Input"))])),
        "schedule" if input["CronExpression"].as_str().is_some_and(|cron| !cron.is_empty()) => {
            (tools::CRON_CREATE, object([("cron", given("CronExpression")), ("prompt", given("Prompt"))]))
        }
        "schedule" => (tools::SCHEDULE_WAKEUP, object([("delaySeconds", given("DurationSeconds")), ("prompt", given("Prompt"))])),
        SUBAGENT => (tools::AGENT, subagent(&input)),
        "manage_subagents" if input["Action"] == "list" => (tools::LIST_AGENTS, json!({})),
        "manage_subagents" => (tools::STOP_AGENT, object([("to", one_or_all(given("ConversationIds")))])),
        "send_message" => (tools::SEND_MESSAGE, object([("to", given("Recipient")), ("prompt", given("Message"))])),
        "ask_question" => (tools::ASK, input),
        WORKFLOW => (tools::WORKFLOW, input),
        SWARM if input["action"] == "add" => (tools::AGENT, object([("prompt", given("brief")), ("description", given("name"))])),
        TO_MCP => return to_server(&input, given("ToolName"), given("Arguments")),
        "read_resource" | "list_resources" => return to_server(&input, name.into(), object([("uri", given("Uri"))])),
        _ => {
            return match name.strip_prefix(MCP_NAME).filter(|rest| !rest.starts_with('_')).and_then(|rest| rest.split_once('_')) {
                Some((server, method)) => mcp(server, method, input),
                None => titled(name, input),
            }
        }
    };
    titled(name, input)
}

/// A call with the title a permission request shows. The agent's own title
/// leaves out the file of a read, and whether another call reads or writes.
fn titled(name: &str, input: Value) -> Call {
    let (verb, on) = match name {
        tools::READ => ("Read", "file_path"),
        tools::WRITE => ("Write", "file_path"),
        tools::EDIT | tools::MULTI_EDIT => ("Edit", "file_path"),
        tools::WEB_FETCH => ("Fetch", "url"),
        _ => return Call::new(name, input),
    };
    Call { title: input[on].as_str().map(|on| format!("{verb} {on}")), ..Call::new(name, input) }
}

/// A call of a tool that names its MCP server in an argument.
fn to_server(input: &Value, method: Value, given: Value) -> Call {
    mcp(input["ServerName"].as_str().unwrap_or_default(), method.as_str().unwrap_or_default(), given)
}

fn mcp(server: &str, method: &str, input: Value) -> Call {
    Call { mcp: Some(Mcp::new(server, method)), ..Call::new(format!("mcp__{server}__{method}"), input) }
}

/// The arguments that were given.
fn object<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Object(fields.into_iter().filter(|(_, value)| !value.is_null()).map(|(name, value)| (name.to_string(), value)).collect::<Map<_, _>>())
}

fn read(path: Value, input: &Value) -> Value {
    let line = |argument: &str| input[argument].as_i64().filter(|line| *line > 0);
    let (start, end) = (line("StartLine"), line("EndLine"));
    let count = end.map(|end| end - start.unwrap_or(1) + 1).filter(|count| *count > 0);
    object([("file_path", path), ("offset", start.into()), ("limit", count.into())])
}

fn edited(path: Value, input: &Value) -> (&'static str, Value) {
    let edit = |edit: &Value| {
        let one = |now: &str, before: &str| if edit[now].is_null() { edit[before].clone() } else { edit[now].clone() };
        [("old_string", one("Target", "TargetContent")), ("new_string", one("Replacement", "ReplacementContent"))]
    };
    let several = [&input["Edits"], &input["ReplacementChunks"]].into_iter().find_map(|edits| edits.as_array().filter(|edits| !edits.is_empty()));
    match several.map(Vec::as_slice) {
        Some([one]) => {
            let [old, new] = edit(one);
            (tools::EDIT, object([("file_path", path), old, new]))
        }
        Some(several) => {
            let edits: Vec<Value> = several.iter().map(|one| object(edit(one))).collect();
            (tools::MULTI_EDIT, object([("file_path", path), ("edits", edits.into())]))
        }
        None => {
            let [old, new] = edit(input);
            (tools::EDIT, object([("file_path", path), old, new]))
        }
    }
}

/// The arguments of a call that starts one subagent, or several of which the
/// first gives the call its words.
fn subagent(input: &Value) -> Value {
    let one = input["Subagents"].get(0).unwrap_or(input);
    object([("prompt", one["Prompt"].clone()), ("description", one["Role"].clone()), ("subagent_type", one["TypeName"].clone())])
}

fn one_or_all(ids: Value) -> Value {
    match ids.as_array().map(Vec::as_slice) {
        Some([one]) => one.clone(),
        _ => ids,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str, input: Value) -> (String, Value) {
        let call = call(name, input);
        (call.name, call.input)
    }

    #[test]
    fn a_call_has_the_name_and_the_arguments_the_screens_read() {
        assert_eq!(named("read_file", json!({"Path": "/a.rs", "StartLine": 10, "EndLine": 19})),
            ("Read".into(), json!({"file_path": "/a.rs", "offset": 10, "limit": 10})));
        assert_eq!(named("run_command", json!({"CommandLine": "ls", "WaitMsBeforeAsync": 5000, "toolSummary": "List files"})),
            ("Bash".into(), json!({"command": "ls", "description": "List files"})));
        assert_eq!(named("edit_file", json!({"Path": "/a", "Target": "x", "Replacement": "y"})),
            ("Edit".into(), json!({"file_path": "/a", "old_string": "x", "new_string": "y"})));
        let two = json!([{"Target": "x", "Replacement": "y"}, {"Target": "p", "Replacement": "q"}]);
        assert_eq!(named("edit_file", json!({"Path": "/a", "Edits": two})).0, "MultiEdit");
        assert_eq!(named("invoke_subagent", json!({"Subagents": [{"Prompt": "Look", "Role": "Finder", "TypeName": "research"}]})),
            ("Agent".into(), json!({"prompt": "Look", "description": "Finder", "subagent_type": "research"})));
        assert_eq!(named("swarm", json!({"action": "add", "name": "kiwi", "brief": "Look"})), ("Agent".into(), json!({"prompt": "Look", "description": "kiwi"})));
        assert_eq!(named("swarm", json!({"action": "status"})), ("swarm".into(), json!({"action": "status"})));
        assert_eq!(named("view_file", json!({"AbsolutePath": "/a.rs"})), ("Read".into(), json!({"file_path": "/a.rs"})));
    }

    #[test]
    fn a_call_says_which_agents_it_starts() {
        let one = |kind: &str, role: &str| (kind.to_string(), role.to_string());
        assert_eq!(started("invoke_subagent", &json!({"TypeName": "self", "Role": "Finder"})), [one("self", "Finder")]);
        assert_eq!(started("invoke_subagent", &json!({"Subagents": [{"TypeName": "self", "Role": "A"}, {"TypeName": "research", "Role": "B"}]})), [one("self", "A"), one("research", "B")]);
        assert_eq!(started("swarm", &json!({"action": "add", "name": "kiwi", "n": 2})), [one("worker", "Swarm Worker (kiwi)"), one("worker", "Swarm Worker (kiwi)")]);
        for (name, input) in [("swarm", json!({"action": "kill", "name": "kiwi"})), ("run_workflow", json!({"Script": "x"})), ("run_command", json!({}))] {
            assert!(started(name, &input).is_empty(), "{name}");
        }
    }

    #[test]
    fn a_permission_request_says_what_is_done_to_which_file() {
        let title = |update: Value| told(&update).unwrap().title;
        assert_eq!(title(json!({"title": "Run read_file", "rawInput": {"Path": "/etc/hosts"}})).as_deref(), Some("Read /etc/hosts"));
        assert_eq!(title(json!({"title": "File a.txt", "rawInput": {"Path": "/a.txt", "Content": "x"}})).as_deref(), Some("Write /a.txt"));
        assert_eq!(title(json!({"title": "File a.txt", "rawInput": {"Path": "/a.txt", "Target": "x", "Replacement": "y"}})).as_deref(), Some("Edit /a.txt"));
        assert_eq!(title(json!({"title": "ls", "rawInput": {"CommandLine": "ls"}})), None);
    }

    #[test]
    fn a_title_with_the_programs_own_name_of_the_tool_is_not_shown() {
        let call = |name: &str, title: &str| told(&json!({"name": name, "title": title, "rawInput": {}})).map(|call| (call.name, call.title)).unwrap();
        assert_eq!(call("ask_question", "Run ask_question"), (tools::ASK.into(), Some(tools::ASK.into())));
        assert_eq!(call("invoke_subagent", "Run invoke_subagent"), (tools::AGENT.into(), Some(tools::AGENT.into())));
        // A title that says more is kept, and so is the only name there is.
        assert_eq!(call("run_command", "ls -la").1, None);
        assert_eq!(call("generate_image", "Run generate_image"), ("generate_image".into(), None));
    }

    #[test]
    fn a_call_atelier_named_is_left_as_it_is() {
        for name in ["read_file", "write_file", "edit_file", "run_command", "invoke_subagent", "send_message", "schedule", "manage_task", "generate_image"] {
            let once = call(name, json!({"Path": "/a", "CommandLine": "ls", "Content": "x", "Prompt": "p", "Recipient": "r", "DurationSeconds": 5}));
            assert_eq!(call(&once.name, once.input.clone()), once, "{name}");
        }
    }

    #[test]
    fn a_tool_of_an_mcp_server_names_the_server() {
        let asked = told(&json!({"name": "call_mcp_tool", "title": "MCP Tool look_up", "rawInput": {"ServerName": "notes", "ToolName": "look_up", "Arguments": {"topic": "tea"}}})).unwrap();
        assert_eq!((asked.mcp, asked.input), (Some(Mcp::new("notes", "look_up")), json!({"topic": "tea"})));
        // Neither name says where the server's ends.
        let eager = told(&json!({"name": "mcp_my_notes_look_up", "title": "MCP Tool look_up", "rawInput": {}})).unwrap();
        assert_eq!(eager.mcp, Some(Mcp::new("my_notes", "look_up")));
    }

    #[test]
    fn a_permission_request_without_a_name_is_known_by_its_arguments() {
        let asked = |input: Value| told(&json!({"title": "x", "rawInput": input})).map(|call| call.name);
        assert_eq!(asked(json!({"CommandLine": "ls"})).as_deref(), Some("Bash"));
        assert_eq!(asked(json!({"Path": "/a", "Content": ""})).as_deref(), Some("Write"));
        assert_eq!(asked(json!({"Path": "/a", "Target": "x"})).as_deref(), Some("Edit"));
        assert_eq!(asked(json!({"steps": []})), None);
    }
}

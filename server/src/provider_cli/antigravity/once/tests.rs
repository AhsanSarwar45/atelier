use std::time::Duration;

use super::*;
use crate::ai_run::Image;
use crate::launch::Purpose;

/// A run's arguments, its input and the file that describes its agent.
fn prepared(request: &Request) -> (Vec<String>, Input, String) {
    let (folder, account) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(account.path().join("GEMINI.md"), "Answer in Welsh.").unwrap();
    let mut run = Run::of(&Antigravity, "agy");
    let input = Antigravity.prepare(&mut run, &Asked { request, folder: folder.path(), account: account.path() }).unwrap();
    let command = run.unconfirmed_in_place(&Account::System).unwrap().blocking(Purpose::Probe);
    let args = command.get_args().map(|arg| arg.to_string_lossy().into_owned()).collect();
    (args, input, std::fs::read_to_string(folder.path().join(format!(".agents/agents/{AGENT}.md"))).unwrap())
}

fn asking(change: impl FnOnce(&mut Request)) -> Request {
    let mut request = Request { model: Some("gemini-4-neon".into()), effort: Some("low".into()), ..Request::new("test", "Hi") };
    request.time_limit = Duration::from_secs(1);
    change(&mut request);
    request
}

fn has(args: &[String], pair: [&str; 2]) -> bool {
    args.windows(2).any(|two| two == pair)
}

fn heard(events: &[Value]) -> Heard {
    let mut heard = Heard::default();
    for event in events {
        Antigravity.read(&event.to_string(), &mut heard);
    }
    heard
}

fn said(text: &str) -> Value {
    json!({"event": "step_update", "step_update": {"state": "DONE", "step_type": "agent_response", "text_delta": text}})
}

fn step(kind: &str) -> Value {
    json!({"event": "step_update", "step_update": {"state": "DONE", "step_type": kind}})
}

fn result(more: Value) -> Value {
    let mut result = json!({"status": "SUCCESS", "response": "", "usage": {"input_tokens": 1000, "output_tokens": 41, "thinking_tokens": 11, "cache_read_tokens": 200}});
    result.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    json!({"event": "result", "result": result})
}

#[test]
fn a_prompt_that_is_text_is_answered_by_the_program_alone() {
    let (args, input, agent) = prepared(&asking(|_| {}));
    assert!(has(&args, ["--agent", AGENT]) && has(&args, ["--model", "gemini-4-neon"]) && has(&args, ["--effort", "low"]), "{args:?}");
    let Input::Whole(input) = input else { panic!("it is an exchange") };
    assert_eq!(serde_json::from_slice::<Value>(&input).unwrap()["message"]["content"], "Hi");
    assert!(agent.contains("tools: []\n") && agent.contains("inheritCustomizations: false\n"), "{agent}");
    assert!(agent.contains("Answer in Welsh."), "the account's instructions apply: {agent}");
}

#[test]
fn instructions_of_the_run_replace_those_of_the_account() {
    let (.., agent) = prepared(&asking(|request| request.system = Some("Name the thing.".into())));
    assert!(agent.contains("Name the thing.") && !agent.contains("Welsh"), "{agent}");
}

#[test]
fn a_run_has_only_the_tools_it_asked_for() {
    let (args, _, agent) = prepared(&asking(|request| {
        request.tools = Tools::Web;
        request.schema = Some(json!({"type": "object"}));
    }));
    assert!(agent.contains("tools: [search_web, read_url_content, finish]\n"), "{agent}");
    assert!(has(&args, ["--json-schema", r#"{"type":"object"}"#]), "{args:?}");
}

#[test]
fn a_model_without_levels_of_effort_is_started_without_one() {
    let (args, ..) = prepared(&asking(|request| request.model = Some("gemini-pro-orchestrator".into())));
    assert!(has(&args, ["--model", "gemini-pro-orchestrator"]) && !args.contains(&"--effort".to_string()), "{args:?}");
}

#[test]
fn the_answer_is_what_was_said_after_the_last_tool_call() {
    let start = json!({"event": "init", "conversation_id": "c-1", "init": {"model": "gemini-4-neon"}});
    let heard = heard(&[start, step("user_input"), said("Let me look."), step("tool"), said("It is "), said("blue."), result(json!({"response": "Let me look. It is blue."}))]);
    assert_eq!((heard.text.as_str(), heard.model.as_deref(), heard.conversation.as_deref()), ("It is blue.", Some("gemini-4-neon"), Some("c-1")));
    assert_eq!(heard.tokens.map(|tokens| (tokens.input, tokens.output)), Some((1200, 41)));
    assert!(heard.failed.is_none());
}

#[test]
fn an_answer_in_a_format_is_read_from_the_result_or_from_the_text() {
    let schema = json!({"type": "object"});
    let apart = heard(&[said("done"), result(json!({"json_schema": schema, "structured_output": {"title": "T"}}))]);
    assert_eq!(apart.answer, Some(json!({"title": "T"})));
    let in_text = heard(&[said("```json\n{\"title\": \"T\"}\n```"), result(json!({"json_schema": schema}))]);
    assert_eq!(in_text.answer, Some(json!({"title": "T"})));
    assert_eq!(heard(&[said("{\"title\": \"T\"}"), result(json!({}))]).answer, None, "no format was asked for");
}

#[test]
fn a_result_that_is_an_error_failed() {
    let failed = heard(&[result(json!({"status": "ERROR", "error": "interrupted", "usage": null}))]);
    assert_eq!(failed.failed.unwrap().message, "interrupted");
}

/// What a run over ACP sends and hears, one answer of the agent at a time.
struct Talk {
    read: Box<dyn FnMut(&str, &mut Heard) -> Next + Send>,
    last: Value,
    heard: Heard,
}

impl Talk {
    fn start(request: &Request) -> Self {
        let (args, input, _) = prepared(request);
        assert_eq!(args, ["acp", "--agent", AGENT]);
        let Input::Exchange { first, read } = input else { panic!("it is no exchange") };
        Self { read, last: serde_json::from_slice(&first).unwrap(), heard: Heard::default() }
    }

    fn hear(&mut self, message: Value) -> Option<Value> {
        match (self.read)(&message.to_string(), &mut self.heard) {
            Next::Say(line) => Some(serde_json::from_slice(&line).unwrap()),
            Next::Listen | Next::Over => None,
        }
    }

    /// Answer its last request, and return the method of the next one.
    fn answer(&mut self, name: &str, answer: Value) -> Option<String> {
        let id = self.last["id"].clone();
        self.last = self.hear(json!({"jsonrpc": "2.0", "id": id, name: answer}))?;
        self.last["method"].as_str().map(str::to_string)
    }

    fn opened(request: &Request, options: Value) -> Self {
        let mut talk = Self::start(request);
        assert_eq!(talk.answer("result", json!({"protocolVersion": 1})).as_deref(), Some("session/new"));
        talk.answer("result", json!({"sessionId": "s-1", "configOptions": options}));
        talk
    }

    fn update(&mut self, update: Value) {
        self.hear(json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s-1", "update": update}}));
    }

    fn says(&mut self, text: &str) {
        self.update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}));
    }

    /// Which option it chooses when asked for permission.
    fn permission(&mut self, input: Value) -> Value {
        let options = json!([{"optionId": "allow", "kind": "allow_once"}, {"optionId": "deny", "kind": "reject_once"}]);
        let call = json!({"toolCallId": "t-1", "title": "MCP Tool search", "rawInput": input});
        let asked = json!({"jsonrpc": "2.0", "id": "1", "method": "session/request_permission", "params": {"toolCall": call, "options": options}});
        self.hear(asked).unwrap()["result"]["outcome"]["optionId"].clone()
    }
}

fn options(model: &str) -> Value {
    json!([{"id": "model", "currentValue": model, "options": [{"value": "claude-opus-5-5", "name": "Claude Opus 5.5"}, {"value": "gemini-4-neon", "name": "Gemini 4 Neon"}]}])
}

fn with_server() -> Request {
    asking(|request| request.tools = Tools::Server { name: "chats".into(), url: "http://127.0.0.1:1/mcp".into(), token: "t0k".into() })
}

#[test]
fn a_run_with_a_server_opens_a_conversation_that_has_it_and_chooses_the_model() {
    let mut talk = Talk::start(&with_server());
    assert_eq!(talk.last["method"], "initialize");
    assert_eq!(talk.answer("result", json!({"protocolVersion": 1})).as_deref(), Some("session/new"));
    let server = &talk.last["params"]["mcpServers"][0];
    assert_eq!((&server["name"], &server["headers"][0]["value"]), (&json!("chats"), &json!("Bearer t0k")));
    assert_eq!(talk.answer("result", json!({"sessionId": "s-1", "configOptions": options("claude-opus-5-5")})).as_deref(), Some("session/set_config_option"));
    assert_eq!((&talk.last["params"]["configId"], &talk.last["params"]["value"]), (&json!("model"), &json!("gemini-4-neon")));
    assert_eq!(talk.answer("result", json!({})).as_deref(), Some("session/set_config_option"));
    assert_eq!((&talk.last["params"]["configId"], &talk.last["params"]["value"]), (&json!("thought_level"), &json!("low")));
    assert_eq!(talk.answer("result", json!({})).as_deref(), Some("session/prompt"));
    assert_eq!(talk.last["params"]["prompt"], json!([{"type": "text", "text": "Hi"}]));
    talk.says("Looking.");
    talk.update(json!({"sessionUpdate": "tool_call", "toolCallId": "t-1", "title": "MCP Tool search"}));
    talk.says("Found it.");
    assert_eq!(talk.answer("result", json!({"stopReason": "end_turn", "usage": {"inputTokens": 10, "cachedReadTokens": 5, "outputTokens": 3}})), None);
    let heard = talk.heard;
    assert_eq!((heard.text.as_str(), heard.model.as_deref(), heard.conversation.as_deref()), ("Found it.", Some("gemini-4-neon"), Some("s-1")));
    assert_eq!(heard.tokens.map(|tokens| (tokens.input, tokens.output)), Some((15, 3)));
    assert!(heard.failed.is_none());
}

#[test]
fn only_the_server_of_the_run_may_be_called() {
    let mut talk = Talk::opened(&with_server(), options("gemini-4-neon"));
    assert_eq!(talk.permission(json!({"ServerName": "chats", "ToolName": "search", "Arguments": {}})), "allow");
    assert_eq!(talk.permission(json!({"ServerName": "mine", "ToolName": "search", "Arguments": {}})), "deny");
    assert_eq!(talk.permission(json!({"CommandLine": "rm -rf ."})), "deny");
    assert_eq!(talk.permission(json!({"Something": "new"})), "deny");
}

#[test]
fn an_image_is_sent_with_the_prompt() {
    let request = asking(|request| {
        request.effort = None;
        request.images = vec![Image { media_type: "image/png".into(), bytes: b"png".to_vec() }];
        request.schema = Some(json!({"type": "object"}));
    });
    let mut talk = Talk::opened(&request, options("gemini-4-neon"));
    assert_eq!(talk.last["method"], "session/prompt", "the model is chosen already");
    let prompt = talk.last["params"]["prompt"].clone();
    assert_eq!(prompt[0], json!({"type": "image", "mimeType": "image/png", "data": "cG5n"}));
    assert!(prompt[1]["text"].as_str().unwrap().ends_with(r#"{"type":"object"}"#), "{prompt}");
    talk.says("{\"title\": \"T\"}");
    talk.answer("result", json!({"stopReason": "end_turn", "usage": {}}));
    assert_eq!(talk.heard.answer, Some(json!({"title": "T"})));
}

#[test]
fn a_run_without_a_model_never_uses_one_that_is_not_offered() {
    let request = asking(|request| {
        request.model = None;
        request.effort = None;
        request.images = vec![Image { media_type: "image/png".into(), bytes: Vec::new() }];
    });
    let talk = Talk::opened(&request, options("claude-opus-5-5"));
    assert_eq!((&talk.last["method"], &talk.last["params"]["value"]), (&json!("session/set_config_option"), &json!("gemini-4-neon")));
}

#[test]
fn an_exchange_tells_why_there_is_no_answer() {
    let mut refused = Talk::opened(&with_server(), options("gemini-4-neon"));
    for _ in 0..2 {
        refused.answer("result", json!({"stopReason": "refusal", "usage": {}}));
    }
    assert!(matches!(refused.heard.failed.unwrap().kind, Some(FailureKind::Refused)));
    let mut limit = Talk::opened(&asking(|request| {
        request.effort = None;
        request.tools = with_server().tools;
    }), options("gemini-4-neon"));
    limit.says("⚠ You have exhausted your quota on this model.");
    limit.answer("result", json!({"stopReason": "end_turn"}));
    assert_eq!(limit.heard.failed.unwrap().message, "You have exhausted your quota on this model.");
    let mut signed_out = Talk::start(&with_server());
    assert_eq!(signed_out.answer("error", json!({"code": -32000, "message": "Authentication required"})), None);
    assert_eq!(signed_out.heard.failed.unwrap().message, "Authentication required");
}

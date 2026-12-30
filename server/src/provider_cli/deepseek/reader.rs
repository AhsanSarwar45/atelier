//! What Atelier's plugin says beyond ACP, all of it under `_meta.atelier`.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{json, Value};

use super::{calls, failure};
use crate::provider_cli::failure::{Failure, Kind};
use crate::provider_cli::lines::Message;
use crate::provider_cli::reader::{self, fields, Form, LeftRunning, Reader, Report, Run, Said, TokenTally, Working};

pub struct DeepSeekReader;

impl Reader for DeepSeekReader {
    fn read(&mut self, update: &Value) -> Said {
        let said = &update["_meta"]["atelier"];
        let words = |what: &str| said[what].as_str().map(str::to_string);
        Said {
            call: calls::told(update),
            plan: words("plan"),
            // Said once is enough: the list is long and sent often.
            kept: said["workflow"].is_object().then(|| without_meta(update)),
            workflow: Some(&said["workflow"]).filter(|workflow| workflow.is_object()).cloned(),
            workflow_agent: words("workflowAgent"),
            taken_back: said["takenBack"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
            notice: words("note"),
            retrying: said["retrying"] == true,
            left_running: said["leftRunning"]["id"].as_str().map(|id| LeftRunning {
                id: id.to_string(),
                kind: "command",
                what: said["leftRunning"]["what"].as_str().map(str::to_string),
                task_type: "shell".into(),
            }),
            // A turn the agent began itself has no request to answer with it.
            failure: words("failure").map(|text| self.failure(&text).unwrap_or_else(|| Failure::new(Kind::Other, text))),
            ..reader::shared(update)
        }
    }

    fn message<'a>(&self, _: &str, text: &'a str, _: bool) -> Message<'a> {
        Message::plain(text)
    }

    fn spent(&self, _: &Value) -> Option<(TokenTally, &'static str)> {
        None
    }

    fn failure(&self, error: &str) -> Option<Failure> {
        failure::read(error)
    }

    fn turn_ended(&mut self, _: &Value, _: &str) -> Option<Failure> {
        None
    }

    fn form(&self, schema: &Value) -> Form {
        let own_words = fields(schema).filter_map(|(id, field)| Some((field["_meta"]["atelier"]["ownWordsFor"].as_str()?.to_string(), id.clone())));
        Form { own_words: own_words.collect(), ..Form::default() }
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

    fn followed(&mut self) -> Vec<Run> {
        Vec::new()
    }
}

fn without_meta(update: &Value) -> Value {
    let mut kept = update.clone();
    if let Some(update) = kept.as_object_mut() {
        update.remove("_meta");
    }
    kept
}

/// What fills the context window, from what the harness counts itself. None
/// before the first answer.
pub fn context(raw: &Value) -> Option<Value> {
    let number = |value: &Value| value.as_f64().filter(|number| *number > 0.0);
    let parts = &raw["parts"];
    let (used, window) = (number(&raw["used"])?, number(&raw["size"])?);
    let mut pieces: Vec<(&str, f64)> = [("Messages", "messageTokens"), ("Tools", "toolsTokens"), ("System prompt", "systemTokens")]
        .into_iter()
        .filter_map(|(name, key)| Some((name, number(&parts[key])?)))
        .collect();
    pieces.sort_by(|one, other| other.1.total_cmp(&one.1));
    Some(json!({
        "model": Value::Null, "used": used, "window": window, "free": (window - used).max(0.0), "percent": used * 100.0 / window, "forgetsAt": raw["compactsAt"],
        "pieces": pieces.iter().map(|(name, tokens)| json!({"name": name, "tokens": tokens, "share": tokens / window})).collect::<Vec<_>>(),
        "spare": [], "waiting": [], "inside": Value::Null, "memory": [], "servers": [],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::acp::normalize::AcpNormalizer;

    fn said(atelier: Value) -> Said {
        DeepSeekReader.read(&json!({"sessionUpdate": "session_info_update", "_meta": {"atelier": atelier}}))
    }

    #[test]
    fn a_failure_between_two_turns_has_its_kind() {
        assert_eq!(said(json!({"failure": "QUOTA: Insufficient Balance"})).failure.unwrap().kind, Kind::Balance);
        let other = said(json!({"failure": "The turn failed."})).failure.unwrap();
        assert_eq!((other.kind, other.text.as_str()), (Kind::Other, "The turn failed."));
        assert_eq!(said(json!({"note": "Install it."})).notice.as_deref(), Some("Install it."));
    }

    #[test]
    fn an_answer_that_broke_off_is_named_and_so_is_the_agent_that_gave_it() {
        let told = said(json!({"takenBack": ["a:0", "a:1"], "workflowAgent": "run:2"}));
        assert_eq!((told.taken_back, told.workflow_agent.as_deref()), (vec!["a:0".to_string(), "a:1".to_string()], Some("run:2")));
        assert_eq!(said(json!({"note": "Install it."})).taken_back, Vec::<String>::new());
    }

    /// What the chat draws for these updates.
    fn drawn(chat: &mut AcpNormalizer, session: &str, updates: &[Value]) -> Vec<Value> {
        let events = updates.iter().flat_map(|update| chat.update("chat", "deepseek", &json!({"sessionId": session, "update": update})));
        events.map(|event| serde_json::to_value(event).unwrap()).collect()
    }

    fn chunk(kind: &str, id: &str, text: &str, atelier: Value) -> Value {
        json!({"sessionUpdate": kind, "messageId": id, "content": {"type": "text", "text": text}, "_meta": {"atelier": atelier}})
    }

    #[test]
    fn an_answer_that_broke_off_leaves_nothing_behind() {
        let mut chat = AcpNormalizer::default();
        chat.begin_prompt();
        drawn(&mut chat, "main", &[json!({"sessionUpdate": "subagent_spawned", "subagentSessionId": "helper", "name": "Reader", "task": "Read", "capabilities": {}})]);
        for session in ["main", "helper"] {
            let (thought, words) = (format!("{session}-a:0"), format!("{session}-a:1"));
            let told = drawn(&mut chat, session, &[
                chunk("agent_thought_chunk", &thought, "Hm.", json!({})),
                chunk("agent_message_chunk", &words, "Half an answ", json!({})),
                json!({"sessionUpdate": "session_info_update", "_meta": {"atelier": {"takenBack": [thought, words]}}}),
                chunk("agent_message_chunk", &format!("{session}-b:1"), "The whole answer.", json!({})),
            ]);
            let gone: Vec<_> = told.iter().filter(|event| event["type"] == "message.retracted").map(|event| event["messageId"].clone()).collect();
            assert_eq!(gone, [format!("acp-{thought}"), format!("acp-{words}")], "{told:?}");
        }
        let ended = drawn(&mut chat, "main", &[json!({"sessionUpdate": "subagent_state_update", "subagentSessionId": "helper", "state": "completed"})]);
        let ended = ended.iter().find(|event| event["type"] == "agent.finished").unwrap();
        assert_eq!(ended["result"], "The whole answer.", "{ended}");
        let events = chat.finish_turn("chat", "deepseek", &json!({"stopReason": "end_turn"}));
        assert!(!serde_json::to_string(&events).unwrap().contains("Half an answ"), "{events:?}");
    }

    #[test]
    fn a_command_left_running_keeps_its_terminal_until_it_ends() {
        let mut chat = AcpNormalizer::default();
        chat.begin_prompt();
        let update = |more: Value| {
            let mut update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "call-1"});
            update.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            update
        };
        let printed = |text: &str| json!({"terminal_id": "call-1", "data": text});
        let told = drawn(&mut chat, "main", &[
            json!({"sessionUpdate": "tool_call", "toolCallId": "call-1", "title": "bash: make", "kind": "execute", "status": "in_progress",
                "rawInput": {"command": "make", "cwd": "/work"}, "_meta": {"atelier": {"tool": "bash"}, "terminal_info": {"terminal_id": "call-1"}}}),
            update(json!({"status": "completed", "_meta": {"terminal_output": printed("one"), "atelier": {"leftRunning": {"id": "job-1", "what": "Build it"}}}})),
        ]);
        let row = told.iter().find(|event| event["type"] == "agent.started").unwrap();
        assert_eq!((&row["agentId"], &row["toolCallId"], &row["kind"], &row["what"]), (&json!("job-1"), &json!("call-1"), &json!("command"), &json!("Build it")));
        assert_eq!(told.iter().find(|event| event["type"] == "tool.completed").unwrap()["terminal"]["running"], true);
        chat.finish_turn("chat", "deepseek", &json!({"stopReason": "end_turn"}));
        let told = drawn(&mut chat, "main", &[
            update(json!({"_meta": {"terminal_output": printed("one\ntwo")}})),
            update(json!({"_meta": {"terminal_exit": {"terminal_id": "call-1", "exit_code": 2}}})),
        ]);
        let shown = |event: &Value| ["command", "cwd", "output", "running", "exitCode"].map(|field| event["terminal"][field].clone());
        assert_eq!(told.iter().map(shown).collect::<Vec<_>>(), [
            [json!("make"), json!("/work"), json!("one\ntwo"), json!(true), Value::Null],
            [json!("make"), json!("/work"), json!("one\ntwo"), json!(false), json!(2)],
        ]);
    }

    #[test]
    fn the_chat_is_retrying_until_it_does_something_else() {
        let mut chat = AcpNormalizer::default();
        let retrying = json!({"sessionUpdate": "session_info_update", "_meta": {"atelier": {"retrying": true}}});
        chat.begin_prompt();
        let told = drawn(&mut chat, "main", &[chunk("agent_thought_chunk", "a:0", "Hm.", json!({})), retrying.clone(), chunk("agent_thought_chunk", "b:0", "Hm.", json!({}))]);
        let labels: Vec<_> = told.iter().filter(|event| event["type"] == "session.state").map(|event| (event["state"].as_str().unwrap(), event["label"].as_str())).collect();
        assert_eq!(labels, [("thinking", None), ("thinking", Some("Retrying")), ("thinking", None)], "{told:?}");
        chat.finish_turn("chat", "deepseek", &json!({"stopReason": "end_turn"}));
        assert!(drawn(&mut chat, "main", &[retrying]).iter().all(|event| event["type"] != "session.state"), "a turn that is over does not retry");
    }

    #[test]
    fn what_a_workflows_agent_does_is_drawn_under_that_agent() {
        let mut chat = AcpNormalizer::default();
        chat.begin_prompt();
        let agent = json!({"workflowAgent": "run:2"});
        let told = drawn(&mut chat, "main", &[
            chunk("agent_message_chunk", "a:0", "Reading.", agent.clone()),
            json!({"sessionUpdate": "tool_call", "toolCallId": "call-1", "title": "Read notes.txt", "kind": "read", "status": "in_progress", "_meta": {"atelier": agent}}),
        ]);
        let rows: Vec<_> = told.iter().filter(|event| event["type"] == "message.started" || event["type"] == "tool.started").collect();
        assert_eq!(rows.iter().map(|row| row["parentToolCallId"].as_str()).collect::<Vec<_>>(), [Some("run:2"); 2], "{told:?}");
        let events = chat.finish_turn("chat", "deepseek", &json!({"stopReason": "end_turn"}));
        let events = serde_json::to_value(events).unwrap();
        assert!(events.as_array().unwrap().iter().all(|event| event["agentId"] != "run:2"), "it is no subagent of the chat: {events}");
    }

    #[test]
    fn the_answer_in_the_users_own_words_belongs_to_its_question() {
        let schema = json!({"properties": {
            "question_0": {"type": "string"},
            "question_0_own_words": {"type": "string", "_meta": {"atelier": {"ownWordsFor": "question_0"}}},
        }});
        assert_eq!(DeepSeekReader.form(&schema).own_words, HashMap::from([("question_0".into(), "question_0_own_words".into())]));
    }

    #[test]
    fn the_context_window_is_split_into_what_fills_it() {
        let shown = context(&json!({
            "used": 100, "size": 1000, "compactsAt": 800,
            "parts": {"systemTokens": 20, "toolsTokens": 30, "messageTokens": 50},
        })).unwrap();
        assert_eq!((&shown["used"], &shown["free"], &shown["percent"]), (&json!(100.0), &json!(900.0), &json!(10.0)));
        assert_eq!(shown["forgetsAt"], 800);
        assert_eq!(shown["pieces"][0], json!({"name": "Messages", "tokens": 50.0, "share": 0.05}));
        assert_eq!(context(&json!({"used": 0, "size": 1000})), None, "nothing was sent yet");
    }
}

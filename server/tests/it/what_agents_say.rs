//! What each agent says over ACP, and the events Atelier makes of it.
//!
//! `fixtures/agent-messages` holds one file per provider: chats as lists of
//! messages, each with the events it gave when the file was written. A change
//! to a reader that changes a row, a word or an order fails here. Those events
//! stay as they were: a message that is read differently on purpose has its new
//! events in `changed.json`, with the reason.
//!
//! To add a message, write it without `gives` and run
//!
//!   cargo test --test it what_agents_say::record -- --ignored
//!
//! which fills in what is missing. Every new entry in `changed.json` needs its
//! reason written in `because`.

use atelier::workbench::acp::normalize::AcpNormalizer;
use atelier::workbench::protocol::Event;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const PROVIDERS: [&str; 4] = ["claude", "codex", "local", "unknown"];

fn file(provider: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/agent-messages/{provider}.json"))
}

fn chats(provider: &str) -> Vec<Value> {
    serde_json::from_str(&std::fs::read_to_string(file(provider)).unwrap()).unwrap()
}

/// An event as the file keeps it: without what differs on every run, and with
/// the message it repeats left out.
fn kept(event: &Event, message: &Value) -> Value {
    let mut event = serde_json::to_value(event).unwrap();
    let fields = event.as_object_mut().unwrap();
    for changing in ["sessionId", "seq", "at", "providerEvent"] {
        fields.remove(changing);
    }
    // A reset in the agent's words is an instant counted from now. The words are kept.
    if let Some(signal) = fields.get_mut("signal").filter(|signal| signal["resets"].is_string()) {
        signal["retryAt"] = Value::Null;
    }
    if fields.get("acp").is_some_and(|acp| *acp == message["update"]) {
        fields.insert("acp".into(), json!("the update"));
    }
    event
}

fn heard(agent: &mut AcpNormalizer, provider: &str, step: &Value) -> Vec<Value> {
    let message = &step["message"];
    let events = match step["do"].as_str().unwrap() {
        "begin_local_prompt" => {
            agent.begin_local_prompt();
            Vec::new()
        }
        "update" => agent.update("chat", provider, message),
        "finish_turn" => agent.finish_turn("chat", provider, message),
        "fail_turn" => agent.fail_turn("chat", provider, message),
        "prompt_usage" => agent.prompt_usage("chat", provider, message),
        other => panic!("no such step: {other}"),
    };
    let mut events: Vec<Value> = events.iter().map(|event| kept(event, message)).collect();
    // What ends together ends in no order.
    let ends = |event: &Value| matches!(event["type"].as_str(), Some("message.completed" | "agent.finished"));
    for run in events.chunk_by_mut(|one, next| one["type"] == next["type"] && ends(one)) {
        run.sort_by_key(Value::to_string);
    }
    events
}

/// The messages that are read differently from when they were recorded.
fn changes() -> Vec<Value> {
    serde_json::from_str(&std::fs::read_to_string(file("changed")).unwrap()).unwrap()
}

fn change<'a>(changes: &'a [Value], provider: &str, chat: &Value, at: usize) -> Option<&'a Value> {
    changes.iter().find(|one| one["provider"] == provider && one["chat"] == chat["chat"] && one["message"] == at)
}

fn holds(provider: &str) {
    let changes = changes();
    for chat in chats(provider) {
        let mut agent = AcpNormalizer::default();
        for (at, step) in chat["said"].as_array().unwrap().iter().enumerate() {
            let gave = Value::from(heard(&mut agent, provider, step));
            let gives = change(&changes, provider, &chat, at).map_or(&step["gives"], |changed| &changed["gives"]);
            assert_eq!(
                serde_json::to_string_pretty(&gave).unwrap(),
                serde_json::to_string_pretty(gives).unwrap(),
                "{provider}, \"{}\", message {at}: {}",
                chat["chat"].as_str().unwrap(),
                step["message"],
            );
        }
    }
}

/// Every difference is one that was meant, and still is one.
#[test]
fn every_change_has_its_reason() {
    for changed in changes() {
        let provider = changed["provider"].as_str().unwrap();
        let chats = chats(provider);
        let chat = chats.iter().find(|chat| chat["chat"] == changed["chat"]).expect("the chat it is about");
        let step = &chat["said"][changed["message"].as_u64().unwrap() as usize];
        assert!(changed["because"].as_str().is_some_and(|why| !why.is_empty()), "no reason: {changed}");
        assert_ne!(step["gives"], changed["gives"], "no change: {changed}");
    }
}

#[test]
fn claude_reads_as_it_did() {
    holds("claude");
}

#[test]
fn codex_reads_as_it_did() {
    holds("codex");
}

#[test]
fn local_models_read_as_they_did() {
    holds("local");
}

/// Standard ACP from an agent no adapter was written for.
#[test]
fn an_unknown_agent_reads_as_it_did() {
    holds("unknown");
}

#[test]
#[ignore = "writes the events of new messages and of changed ones"]
fn record() {
    let old = changes();
    let mut changed = Vec::new();
    for provider in PROVIDERS {
        let mut chats = chats(provider);
        for chat in &mut chats {
            let mut agent = AcpNormalizer::default();
            let named = json!({"chat":chat["chat"]});
            for (at, step) in chat["said"].as_array_mut().unwrap().iter_mut().enumerate() {
                let gave = Value::from(heard(&mut agent, provider, step));
                if step["gives"].is_null() {
                    step["gives"] = gave;
                } else if step["gives"] != gave {
                    let because = change(&old, provider, &named, at).map_or(json!(""), |one| one["because"].clone());
                    changed.push(json!({"provider":provider, "chat":named["chat"], "message":at, "because":because, "gives":gave}));
                }
            }
        }
        std::fs::write(file(provider), written(&chats)).unwrap();
    }
    std::fs::write(file("changed"), listed(&changed)).unwrap();
}

/// The changes, one line per event.
fn listed(changes: &[Value]) -> String {
    let rows = changes.iter().map(|one| {
        let gives = one["gives"].as_array().unwrap().iter().map(|event| format!("\n    {event}")).collect::<Vec<_>>().join(",");
        format!(
            "{{\"provider\":{},\"chat\":{},\"message\":{},\n  \"because\":{},\n  \"gives\":[{gives}]}}",
            one["provider"], one["chat"], one["message"], one["because"]
        )
    });
    format!("[{}]\n", rows.collect::<Vec<_>>().join(",\n"))
}

/// One line per message and per event, so a difference names the event.
fn written(chats: &[Value]) -> String {
    let mut text = String::from("[\n");
    for (nth, chat) in chats.iter().enumerate() {
        text += &format!("{{\"chat\":{},\"said\":[\n", chat["chat"]);
        let said = chat["said"].as_array().unwrap();
        for (at, step) in said.iter().enumerate() {
            text += &format!(" {{\"do\":{}", step["do"]);
            if !step["message"].is_null() {
                text += &format!(",\"message\":{}", step["message"]);
            }
            let gives = step["gives"].as_array().unwrap();
            let lines = gives.iter().map(|event| format!("\n    {event}")).collect::<Vec<_>>().join(",");
            text += &format!(",\n  \"gives\":[{lines}]}}{}\n", if at + 1 < said.len() { "," } else { "" });
        }
        text += if nth + 1 < chats.len() { "]},\n" } else { "]}\n" };
    }
    text + "]\n"
}

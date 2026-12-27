//! What each agent says over ACP, and the events Atelier makes of it.
//!
//! `fixtures/agent-messages` holds one file per provider: chats as lists of
//! messages, each with the events it gave when the file was written. A change
//! to a reader that changes a row, a word or an order fails here.
//!
//! To add a message, write it without `gives` and run
//!
//!   cargo test --test it what_agents_say::record -- --ignored
//!
//! which fills in the events of every message. Read the difference in git:
//! only the new message may have changed.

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

fn holds(provider: &str) {
    for chat in chats(provider) {
        let mut agent = AcpNormalizer::default();
        for (at, step) in chat["said"].as_array().unwrap().iter().enumerate() {
            let gave = Value::from(heard(&mut agent, provider, step));
            assert_eq!(
                serde_json::to_string_pretty(&gave).unwrap(),
                serde_json::to_string_pretty(&step["gives"]).unwrap(),
                "{provider}, \"{}\", message {at}: {}",
                chat["chat"].as_str().unwrap(),
                step["message"],
            );
        }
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
#[ignore = "writes the events of every message into the fixture"]
fn record() {
    for provider in PROVIDERS {
        let mut chats = chats(provider);
        for chat in &mut chats {
            let mut agent = AcpNormalizer::default();
            for step in chat["said"].as_array_mut().unwrap() {
                step["gives"] = heard(&mut agent, provider, step).into();
            }
        }
        std::fs::write(file(provider), written(&chats)).unwrap();
    }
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

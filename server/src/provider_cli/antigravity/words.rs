//! The words said in a conversation, read from its transcript for the search.

use std::path::Path;

use serde_json::{json, Value};

use super::transcript::{self, Kind, Step};
use super::calls;
use crate::provider_cli::records::{each_line, Place};

/// The words written after `from`, as the events a stored chat holds.
pub fn said(record: &Path, from: Place) -> (Vec<Value>, Place) {
    let (mut events, shortened) = (Vec::new(), transcript::is_shortened(record));
    let place = each_line(record, from, |_, line| {
        let Some(step) = Step::read(line) else { return };
        let (role, words) = match step.kind() {
            Kind::Message => ("user", step.own_words()),
            Kind::Answer => ("assistant", step.field("content")),
            _ => return,
        };
        let at = step.at();
        if !words.trim().is_empty() {
            let id = format!("acp-step-{}", step.index());
            events.push(json!({"type": "message.started", "messageId": id, "role": role, "at": at}));
            events.push(json!({"type": "text.delta", "messageId": id, "text": words, "at": at}));
        }
        for (id, name, input) in step.calls(shortened) {
            let call = calls::call(&name, input);
            events.push(json!({"type": "tool.started", "toolCallId": id, "name": call.name, "input": call.input, "at": at}));
        }
    });
    (events, place)
}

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

#[cfg(test)]
mod tests {
    use super::super::recorded::{answers, asks, keep, lines};
    use super::*;

    #[test]
    fn the_words_go_on_where_the_last_reading_stopped() {
        let account = tempfile::tempdir().unwrap();
        let all = lines(&[asks("Look"), answers("I look.", &[("run_command", json!({"CommandLine": "ls"}))]), answers("Nothing.", &[])]);
        let half = all.find("Nothing.").unwrap();
        let record = keep(account.path(), "f0000000-0000-4000-8000-000000000001", &all[..half]);
        let words = |events: &[Value]| events.iter().filter(|event| event["type"] != "message.started").map(|event| {
            event["text"].as_str().or(event["input"]["command"].as_str()).unwrap().to_string()
        }).collect::<Vec<_>>();
        let (first, place) = said(&record, Place::default());
        assert_eq!(words(&first), ["Look", "I look.", "ls"]);
        std::fs::write(&record, &all).unwrap();
        let (rest, _) = said(&record, place);
        assert_eq!(words(&rest), ["Nothing."]);
        assert_eq!(rest[0]["messageId"], "acp-step-2");
    }
}

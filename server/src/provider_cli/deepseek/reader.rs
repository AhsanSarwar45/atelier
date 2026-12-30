//! What Atelier's plugin says beyond ACP, all of it under `_meta.atelier`.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{json, Value};

use super::{calls, failure};
use crate::provider_cli::failure::{Failure, Kind};
use crate::provider_cli::lines::Message;
use crate::provider_cli::reader::{self, fields, Form, Reader, Report, Run, Said, TokenTally, Working};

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
            notice: words("note"),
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

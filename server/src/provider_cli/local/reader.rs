//! What Goose's agent says beyond ACP: its additions are under `goose`.
//!
//! Goose sends a subagent with the `delegate` tool. One it runs in the
//! background is a task, and its answer comes with a later call of `load`.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

use crate::provider_cli::failure::{self, Failure};
use crate::provider_cli::lines::Message;
use crate::provider_cli::reader::{self, Ended, Form, Reader, Report, Said, Subagent, TokenTally, Working};
use crate::provider_cli::tools::Call;
use crate::workbench::acp::normalize::content_words;

#[derive(Default)]
pub struct GooseReader {
    /// The arguments of each `delegate` and `load` still running, by call.
    inputs: HashMap<String, Value>,
    /// The call that started each task still running, by the task's id.
    tasks: HashMap<String, String>,
}

impl Reader for GooseReader {
    fn read(&mut self, update: &Value) -> Said {
        let mut said = reader::shared(update);
        said.other_models = update["sessionUpdate"] == "config_option_update";
        said.call = update["_meta"]["goose"]["toolCall"]["toolName"].as_str().map(|name| Call::new(name, update["rawInput"].clone()));
        let id = update["toolCallId"].as_str().unwrap_or_default();
        let input = &update["rawInput"];
        match update["sessionUpdate"].as_str() {
            Some("tool_call") => {
                let name = said.call.as_ref().map(|call| call.name.as_str()).or_else(|| update["title"].as_str());
                if !matches!(name, Some("delegate" | "load")) {
                    return said;
                }
                self.inputs.insert(id.to_string(), input.clone());
                if name == Some("delegate") {
                    said.subagent = Some(Subagent {
                        task: input["instructions"].as_str().map(str::to_string),
                        agent_type: input["source"].clone(),
                        model: input["model"].clone(),
                        effort: input["effort"].clone(),
                    });
                }
            }
            Some("tool_call_update") => {
                let Some(known) = self.inputs.get_mut(id) else {
                    return said;
                };
                if let (Some(known), Some(more)) = (known.as_object_mut(), input.as_object()) {
                    known.extend(more.clone());
                }
                let status = update["status"].as_str();
                if matches!(status, Some("completed" | "failed")) {
                    let input = self.inputs.remove(id).unwrap_or_default();
                    said.in_background = input["async"] == true;
                    self.answered(id, &input, status == Some("completed"), &answer(update), &mut said);
                }
            }
            _ => {}
        }
        said
    }

    fn message<'a>(&self, _: &str, text: &'a str, _: bool) -> Message<'a> {
        Message::plain(text)
    }

    fn spent(&self, answer: &Value) -> Option<(TokenTally, &'static str)> {
        reader::quota(answer)
    }

    fn failure(&self, error: &str) -> Option<Failure> {
        failure::in_words(error, failure::RESETS)
    }

    fn turn_ended(&mut self, _: &Value, _: &str) -> Option<Failure> {
        None
    }

    fn form(&self, _: &Value) -> Form {
        Form::default()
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

    fn followed(&mut self) -> Vec<reader::Run> {
        Vec::new()
    }
}

impl GooseReader {
    fn answered(&mut self, call: &str, input: &Value, ok: bool, answer: &str, said: &mut Said) {
        if let Some(task) = started_task(answer).filter(|_| said.in_background) {
            self.tasks.insert(task.to_string(), call.to_string());
        }
        if input["peek"] == true {
            return;
        }
        let Some(call) = input["source"].as_str().and_then(|task| self.tasks.remove(task)) else {
            return;
        };
        let state = if input["cancel"] == true {
            "stopped"
        } else if ok && !answer.contains("**Status:** ✗") {
            "done"
        } else {
            "failed"
        };
        said.ended = Some(Ended { call, state });
    }
}

fn answer(update: &Value) -> String {
    let rows = update["content"].as_array().into_iter().flatten();
    rows.filter_map(|row| content_words(&row["content"])).collect::<Vec<_>>().join("\n")
}

/// The id in `Task 20260904_1 started in background: …`.
fn started_task(answer: &str) -> Option<&str> {
    let id = answer.strip_prefix("Task ")?.split_once(" started in background:")?.0;
    let (day, ordinal) = id.split_once('_')?;
    let digits = |text: &str| !text.is_empty() && text.chars().all(|ch| ch.is_ascii_digit());
    (day.len() == 8 && digits(day) && digits(ordinal)).then_some(id)
}

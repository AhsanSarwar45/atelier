//! A conversation whose transcript is read as it grows, with what its agent did
//! so far.

use std::path::{Path, PathBuf};

use chrono::DateTime;
use serde_json::json;

use super::transcript::{self, Kind, Step};
use super::{calls, conversations};
use crate::provider_cli::reader::{AgentUsage, TokenTally};
use crate::provider_cli::records::{each_line, Place};

#[derive(Default)]
pub struct Reading {
    pub conversation: String,
    brain: PathBuf,
    /// None until the conversation has its first step.
    record: Option<PathBuf>,
    place: Place,
    spent: TokenTally,
    calls: i64,
    model: Option<String>,
    /// When its first step began, and when its last one ended.
    times: Option<(String, String)>,
    /// What its last call is for.
    doing: Option<String>,
}

impl Reading {
    pub fn new(account: &Path, conversation: &str) -> Self {
        Self { conversation: conversation.to_string(), brain: conversations::brain(account, conversation), ..Self::default() }
    }

    /// Leave out what is written already.
    pub fn after_now(mut self) -> Self {
        self.place.byte = self.size();
        self
    }

    pub fn record(&mut self) -> Option<&Path> {
        if self.record.is_none() {
            self.record = transcript::of(&self.brain);
        }
        self.record.as_deref()
    }

    pub fn size(&mut self) -> u64 {
        self.record().and_then(|record| record.metadata().ok()).map_or(0, |about| about.len())
    }

    pub fn is_shortened(&self) -> bool {
        self.record.as_deref().is_some_and(transcript::is_shortened)
    }

    /// The steps that it gained since the last time.
    pub fn new_steps(&mut self) -> Vec<Step> {
        let (from, mut steps) = (self.place, Vec::new());
        let Some(record) = self.record() else { return steps };
        self.place = each_line(record, from, |_, line| steps.extend(Step::read(line)));
        for step in &steps {
            self.count(step);
        }
        steps
    }

    fn count(&mut self, step: &Step) {
        let ended = step.result().1.unwrap_or_else(|| step.at());
        self.times.get_or_insert_with(|| (step.at(), String::new())).1 = ended;
        if step.kind() != Kind::Answer {
            return;
        }
        self.spent.add(&step.tokens());
        self.model = Some(step.model().0.to_string()).filter(|model| !model.is_empty()).or(self.model.take());
        // With this one an agent of a workflow only gives its answer.
        let calls = step.calls(self.is_shortened()).into_iter().filter(|(_, name, _)| name != calls::FINISH);
        for (_, name, input) in calls {
            self.calls += 1;
            let says = input["toolSummary"].as_str().map(str::to_string);
            self.doing = Some(says.unwrap_or_else(|| transcript::shown(&name, &input).1));
        }
    }

    pub fn usage(&self) -> AgentUsage {
        let seconds = self.times().map_or(0, |(began, ended)| (ended - began) / 1000);
        AgentUsage { seconds, tokens: self.spent.total, kinds: self.spent.clone(), calls: self.calls, model: json!(self.model), in_prompt_usage: false }
    }

    /// When it began and when its last step ended, in milliseconds.
    pub fn times(&self) -> Option<(i64, i64)> {
        let (began, ended) = self.times.as_ref()?;
        let time = |time: &str| Some(DateTime::parse_from_rfc3339(time).ok()?.timestamp_millis());
        Some((time(began)?, time(ended)?))
    }

    /// When its last step ended.
    pub fn ended(&self) -> Option<&str> {
        self.times.as_ref().map(|(_, ended)| ended.as_str())
    }

    pub fn doing(&self) -> Option<&str> {
        self.doing.as_deref()
    }
}

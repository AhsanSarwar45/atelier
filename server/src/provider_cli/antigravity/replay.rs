//! A conversation's transcript as the events of its chat. Each step is told as
//! the update that the agent sends of it over ACP, so that a saved chat reads
//! like one that ran here. The steps of its subagents are in transcripts of
//! their own, which are read along with it.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use base64::Engine;
use serde_json::{json, Value};

use super::reader::{conversation_of, BEGUN};
use super::transcript::{self, About, Kind, Step};
use super::{calls, conversations, failure, terminal, ABOUT, PLAN};
use crate::provider_cli::failure::{Failure, Kind as FailureKind};
use crate::provider_cli::reader::{Report, TokenTally};
use crate::workbench::acp::normalize::AcpNormalizer;
use crate::workbench::acp::plans::PlanAnswer;
use crate::workbench::external::LineTail;
use crate::workbench::protocol::Event;

/// The size of the context window, which the agent says of every model.
const CONTEXT_WINDOW: i64 = 1_048_576;

pub struct Replay {
    record: PathBuf,
    account: PathBuf,
    conversation: String,
    normalizer: AcpNormalizer,
    /// The conversation itself, and then its subagents.
    lanes: Vec<Lane>,
    turn: Option<Turn>,
    /// The plan that the user has not answered yet.
    plan: Option<String>,
    /// The last step of the conversation itself, and when it began.
    last: Option<(i64, String)>,
    /// When a call began that no result tells the time of yet: now, when the
    /// steps are read as they are written.
    now: Option<String>,
    events: Vec<Value>,
}

/// One conversation of the chat.
#[derive(Default)]
struct Lane {
    /// Its id, and the call that began it, when it is a subagent's.
    begun: Option<(String, String)>,
    shortened: bool,
    /// The calls of the last answer that have no result yet, in order.
    waiting: VecDeque<Asked>,
    /// The commands that run in the background, by their task.
    tasks: HashMap<String, Asked>,
    /// The transcript of a subagent, and the rest of it. None until there is
    /// one.
    transcript: Option<PathBuf>,
    rest: Option<LineTail>,
    answered: bool,
    spent: TokenTally,
    calls: i64,
    model: Option<String>,
    times: Option<(String, String)>,
}

struct Asked {
    id: String,
    name: String,
    input: Value,
}

#[derive(Default)]
struct Turn {
    spent: TokenTally,
    failed: Option<String>,
    canceled: bool,
}

impl Replay {
    /// `cwd` is the folder the chat works in.
    pub fn new(record: &Path, cwd: PathBuf) -> Self {
        let (account, conversation) = transcript::whose(record).unwrap_or((Path::new(""), String::new()));
        let mut normalizer = AcpNormalizer::new(cwd);
        normalizer.on_account(account.to_path_buf());
        Self {
            record: record.to_path_buf(),
            account: account.to_path_buf(),
            conversation,
            normalizer,
            lanes: vec![Lane { shortened: transcript::is_shortened(record), ..Lane::default() }],
            turn: None,
            plan: None,
            last: None,
            now: None,
            events: Vec::new(),
        }
    }

    /// The events of these steps, and of what the subagents did meanwhile.
    pub fn read(&mut self, steps: &[Step]) -> Vec<Value> {
        self.steps(0, steps);
        for lane in 1..self.lanes.len() {
            if !self.lanes[lane].answered {
                self.catch_up(lane);
            }
        }
        std::mem::take(&mut self.events)
    }

    /// The same for steps that were written just now.
    pub fn read_new(&mut self, steps: &[Step]) -> Vec<Value> {
        self.now = Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        self.read(steps)
    }

    /// End a turn that nothing goes on with: its last request failed for good,
    /// or no program has the conversation open any more.
    pub fn close_if_over(&mut self) -> Vec<Value> {
        let (Some(turn), Some((_, at))) = (&self.turn, self.last.clone()) else { return Vec::new() };
        let transcripts = self.lanes.iter().filter_map(|lane| lane.transcript.as_deref()).chain([&*self.record]);
        let quiet = transcripts.filter_map(|transcript| transcript.metadata().ok()?.modified().ok()?.elapsed().ok()).min();
        if quiet.is_none_or(|quiet| quiet < terminal::GIVES_UP_AFTER) || (turn.failed.is_none() && terminal::is_open(&self.account, &self.conversation)) {
            return Vec::new();
        }
        self.end_turn(&at);
        std::mem::take(&mut self.events)
    }

    pub fn last_step(&self) -> Option<i64> {
        self.last.as_ref().map(|(step, _)| *step)
    }

    fn steps(&mut self, lane: usize, steps: &[Step]) {
        for (place, step) in steps.iter().enumerate() {
            let at = step.at();
            match step.kind() {
                Kind::Message if lane == 0 => self.message(step, &at),
                Kind::Answer => {
                    let next = steps[place + 1..].iter().take_while(|step| !matches!(step.kind(), Kind::Message | Kind::Answer));
                    let results = next.filter(|step| step.kind() == Kind::Result);
                    self.answer(lane, step, &at, results.map(|step| step.result().0).collect());
                }
                Kind::Result => self.result(lane, step, &at),
                Kind::Notice => self.notices(lane, step, &at),
                Kind::Summary if lane == 0 => {
                    for status in ["in_progress", "completed"] {
                        self.tell(json!({"sessionUpdate": "compaction_update", "compactionId": format!("step-{}", step.index()), "status": status}), &at);
                    }
                }
                Kind::Failure if lane == 0 => self.turn.get_or_insert_default().failed = Some(step.failure().to_string()),
                _ => {}
            }
            if lane == 0 {
                self.last = Some((step.index(), at));
            } else {
                let times = self.lanes[lane].times.get_or_insert_with(|| (at.clone(), String::new()));
                times.1 = step.result().1.unwrap_or(at);
            }
        }
    }

    fn message(&mut self, step: &Step, at: &str) {
        self.end_turn(at);
        let words = step.own_words();
        let id = format!("step-{}", step.index());
        let mut say = |content: Value| self.tell(json!({"sessionUpdate": "user_message_chunk", "messageId": id, "content": content}), at);
        if !words.is_empty() {
            say(json!({"type": "text", "text": words}));
        }
        for (mime, file) in step.images() {
            if let Ok(image) = std::fs::read(&file) {
                say(json!({"type": "image", "mimeType": mime, "data": base64::engine::general_purpose::STANDARD.encode(image)}));
            }
        }
        if let Some(plan) = self.plan.take() {
            let answer = if words.trim().eq_ignore_ascii_case(PLAN.approved) { PlanAnswer::Approved } else { PlanAnswer::Changes(words.to_string()) };
            self.events.push(json!({
                "type": "plan.resolved", "proposalId": plan, "status": answer.status(),
                "actionId": answer.action(), "feedback": answer.feedback(), "at": at,
            }));
        }
        self.turn = Some(Turn::default());
    }

    /// `began` is when the calls of this answer began, as far as their results
    /// say it.
    fn answer(&mut self, lane: usize, step: &Step, at: &str, began: Vec<Option<String>>) {
        let id = |rest: String| match &self.lanes[lane].begun {
            Some((conversation, _)) => format!("{conversation}:{rest}"),
            None => rest,
        };
        let message = id(format!("step-{}", step.index()));
        let asked = step.calls(self.lanes[lane].shortened).into_iter();
        let asked: Vec<Asked> = asked.map(|(call, name, input)| Asked { id: id(call), name, input }).collect();
        for (kind, field) in [("agent_thought_chunk", "thinking"), ("agent_message_chunk", "content")] {
            if !step.field(field).is_empty() {
                self.tell(json!({"sessionUpdate": kind, "messageId": message, "content": {"type": "text", "text": step.field(field)}}), at);
            }
        }
        for (place, asked) in asked.iter().enumerate() {
            let (kind, title, path) = transcript::shown(&asked.name, &asked.input);
            let began = began.get(place).cloned().flatten().or_else(|| self.now.clone());
            self.tell(json!({
                "sessionUpdate": "tool_call", "toolCallId": asked.id, "name": asked.name, "status": "in_progress",
                "kind": kind, "title": title, "rawInput": asked.input,
                "locations": path.map(|path| json!([{"path": path}])),
            }), began.as_deref().unwrap_or(at));
            self.works_again(asked);
        }
        let (spent, last) = (step.tokens(), asked.is_empty());
        let of = &mut self.lanes[lane];
        of.spent.add(&spent);
        of.calls += asked.len() as i64;
        of.model = Some(step.model().0.to_string()).filter(|model| !model.is_empty()).or(of.model.take());
        of.waiting = asked.into();
        if lane > 0 {
            return;
        }
        let turn = self.turn.get_or_insert_default();
        turn.spent.add(&spent);
        turn.failed = None;
        turn.canceled = step.is("CANCELED");
        let canceled = turn.canceled;
        self.tell(json!({"sessionUpdate": "usage_update", "used": spent.total, "size": CONTEXT_WINDOW}), at);
        if canceled || (last && !self.works_in_the_background()) {
            self.end_turn(at);
        }
    }

    /// Whether the agent is told of something that it waits for.
    fn works_in_the_background(&self) -> bool {
        self.lanes[1..].iter().any(|subagent| !subagent.answered)
            || self.lanes[0].tasks.values().any(|command| command.input["IsDaemon"] != true)
    }

    /// A subagent that has answered goes on once it is written to, and one that
    /// is stopped does not answer.
    fn works_again(&mut self, asked: &Asked) {
        let (named, answered) = match asked.name.as_str() {
            "send_message" => (&asked.input["Recipient"], false),
            "manage_subagents" if asked.input["Action"] != "list" => (&asked.input["ConversationIds"], true),
            _ => return,
        };
        let is_named = |id: &str| named == id || named.as_array().is_some_and(|all| all.iter().any(|named| named == id));
        for lane in &mut self.lanes[1..] {
            if lane.begun.as_ref().is_some_and(|(id, _)| is_named(id)) {
                lane.answered = answered;
            }
        }
    }

    fn result(&mut self, lane: usize, step: &Step, at: &str) {
        let Some(asked) = self.lanes[lane].waiting.pop_front() else { return };
        let (_, ended, text) = step.result();
        if step.is("RUNNING") {
            if let Some(task) = transcript::task(text) {
                self.lanes[lane].tasks.insert(task.to_string(), asked);
            }
            return;
        }
        let at = ended.as_deref().unwrap_or(at);
        let done = step.is("DONE");
        if lane == 0 && step.is("CANCELED") {
            self.turn.get_or_insert_default().canceled = true;
        }
        if asked.name != calls::SUBAGENT || !done {
            let text = if text.trim().is_empty() { step.field("error") } else { text };
            return self.over(&asked, done, text, at);
        }
        let begun = transcript::begun(text);
        self.tell_result(&asked, json!({"status": "completed", "rawOutput": {BEGUN: begun}}), at);
        for conversation in begun {
            self.lanes.push(Lane { begun: Some((conversation.to_string(), asked.id.clone())), ..Lane::default() });
            self.catch_up(self.lanes.len() - 1);
        }
    }

    fn notices(&mut self, lane: usize, step: &Step, at: &str) {
        for notice in step.notices() {
            match notice.about {
                About::Subagent(id) => {
                    let named = |lane: &Lane| lane.begun.as_ref().is_some_and(|(conversation, _)| conversation == id);
                    if let Some(subagent) = self.lanes.iter().position(named) {
                        self.catch_up(subagent);
                        self.lanes[subagent].answered = true;
                    }
                }
                About::Task { id, finished, output } => {
                    if let Some(asked) = self.lanes[lane].tasks.remove(id) {
                        self.over(&asked, finished, output, notice.at.as_deref().unwrap_or(at));
                    }
                }
            }
        }
    }

    /// Read what a subagent wrote since the last time.
    fn catch_up(&mut self, lane: usize) {
        let Some((conversation, _)) = &self.lanes[lane].begun else { return };
        if self.lanes[lane].rest.is_none() {
            let Some(found) = transcript::of(&conversations::brain(&self.account, conversation)) else { return };
            self.lanes[lane].shortened = transcript::is_shortened(&found);
            self.lanes[lane].rest = Some(LineTail::new(&found));
            self.lanes[lane].transcript = Some(found);
        }
        let lines = self.lanes[lane].rest.as_mut().and_then(|rest| rest.grown().ok()).unwrap_or_default().lines;
        let steps: Vec<Step> = lines.iter().filter_map(|line| Step::read(line)).collect();
        self.steps(lane, &steps);
    }

    /// Say that a call is over, and what it gave.
    fn over(&mut self, asked: &Asked, done: bool, text: &str, at: &str) {
        let status = if done { "completed" } else { "failed" };
        let content = json!([{"type": "content", "content": {"type": "text", "text": text}}]);
        let output = match transcript::exit_code(text).filter(|_| asked.name == calls::COMMAND) {
            Some(code) => json!({"output": text, "exit_code": code}),
            None if done => json!({}),
            None => json!(text),
        };
        let answer = json!({"status": status, "rawOutput": output, "content": content});
        self.tell_result(asked, answer, at);
    }

    fn tell_result(&mut self, asked: &Asked, mut update: Value, at: &str) {
        for (field, value) in [("sessionUpdate", json!("tool_call_update")), ("toolCallId", json!(asked.id)), ("name", json!(asked.name)), ("rawInput", asked.input.clone())] {
            update[field] = value;
        }
        let before = self.events.len();
        self.tell(update, at);
        // The arguments are told once, when the call begins.
        let mut place = 0;
        self.events.retain(|event| {
            place += 1;
            place <= before || event["type"] != "tool.started"
        });
    }

    fn end_turn(&mut self, at: &str) {
        let Some(turn) = self.turn.take() else { return };
        let spent = &turn.spent;
        let usage = (spent.total > 0).then(|| json!({
            "inputTokens": spent.input, "outputTokens": spent.output, "cachedReadTokens": spent.cache_read, "totalTokens": spent.total,
        }));
        let ended = json!({"stopReason": if turn.canceled { "cancelled" } else { "end_turn" }, "usage": usage});
        // This also ends the turn for the adapter's reader.
        let told = self.normalizer.turn_failure(ABOUT.id, &ended);
        let failed = turn.failed.map(|error| failure::read(&error).unwrap_or_else(|| Failure::new(FailureKind::Other, error)));
        self.normalizer.on_record(self.reports());
        let events = self.normalizer.finish_turn_with("", ABOUT.id, &ended, failed.or(told));
        self.keep(events, at);
        let proposed = self.events.iter().rev().find(|event| event["type"] == "plan.proposed");
        self.plan = proposed.and_then(|event| event["proposalId"].as_str()).map(str::to_string).or(self.plan.take());
    }

    fn tell(&mut self, update: Value, at: &str) {
        let events = self.normalizer.update("", ABOUT.id, &json!({"update": update}));
        self.keep(events, at);
    }

    /// Keep these as the events of a record: with the time of the step, and
    /// without what is only true of an agent at work.
    fn keep(&mut self, events: Vec<Event>, at: &str) {
        for event in events {
            let Ok(Value::Object(mut event)) = serde_json::to_value(event) else { continue };
            if event["type"] == "session.state" {
                continue;
            }
            for field in ["providerEvent", "sessionId", "seq", "acp"] {
                event.shift_remove(field);
            }
            event.insert("at".into(), json!(at));
            self.events.push(Value::Object(event));
        }
    }

    /// What the subagents of each call used, which their transcripts say. Their
    /// answers are among the events.
    fn reports(&self) -> HashMap<String, Report> {
        let mut reports: HashMap<String, Report> = HashMap::new();
        for lane in &self.lanes {
            let Some((_, call)) = &lane.begun else { continue };
            let usage = &mut reports.entry(call.clone()).or_default().usage;
            let times = lane.times.as_ref().map(|(began, ended)| [began, ended].map(|time| chrono::DateTime::parse_from_rfc3339(time).ok()));
            if let Some([Some(began), Some(ended)]) = times {
                usage.seconds = usage.seconds.max((ended - began).num_seconds());
            }
            usage.tokens += lane.spent.total;
            usage.calls += lane.calls;
            if usage.model.is_null() {
                usage.model = json!(lane.model);
            }
        }
        reports
    }
}

/// What the subagents did that `calls` started. The agent gives a call another
/// id in its transcript than it does over ACP, but the order is the same there:
/// `begun` are all the calls that started one since the program runs, and the
/// last ones of the transcript.
pub fn subagents(record: &Path, begun: &[String], calls: &[String]) -> HashMap<String, Report> {
    let is_own = |call: &&String| conversation_of(call).is_none();
    let Some(first) = begun.iter().position(|call| calls.contains(call)) else { return HashMap::new() };
    // A subagent may have started one itself.
    let first = begun[..=first].iter().rposition(|call| is_own(&call)).unwrap_or(first);
    let mut wanted = begun[first..].iter().filter(is_own).count();
    let (steps, shortened) = (transcript::steps(record), transcript::is_shortened(record));
    let mut from = steps.len();
    while wanted > 0 && from > 0 {
        from -= 1;
        let starts = steps[from].calls(shortened).iter().filter(|(_, name, _)| name == calls::SUBAGENT).count();
        wanted = wanted.saturating_sub(starts);
    }
    let mut replay = Replay::new(record, PathBuf::new());
    replay.steps(0, &steps[from..]);
    let reports = replay.reports();
    replay.end_turn("");
    let of_type = |kind: &'static str| replay.events.iter().filter(move |event| event["type"] == kind);
    let told: Vec<&str> = of_type("agent.started").filter_map(|event| event["agentId"].as_str()).collect();
    let find = |call: &String| {
        let beside = |other: &str| conversation_of(other) == conversation_of(call);
        let after = begun.iter().rev().filter(|other| beside(other)).position(|other| other == call)?;
        let id = *told.iter().rev().filter(|other| beside(other)).nth(after)?;
        let answer = of_type("agent.finished").rfind(|event| event["agentId"] == id)?["result"].as_str()?.to_string();
        Some((call.clone(), Report { answer, ..reports.get(id)?.clone() }))
    };
    calls.iter().filter_map(find).collect()
}

#[cfg(test)]
mod tests;

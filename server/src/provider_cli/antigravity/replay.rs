//! A conversation's transcript as the events of its chat. Each step is told as
//! the update that the agent sends of it over ACP, so that a saved chat reads
//! like one that ran here. The steps of its subagents are in transcripts of
//! their own, which are read along with it.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use base64::Engine;
use serde_json::{json, Value};

use super::reader::{conversation_of, BEGUN};
use super::reading::Reading;
use super::transcript::{self, About, Kind, Step};
use super::workflows::{self, State};
use super::{calls, failure, terminal, ABOUT, CONTEXT_WINDOW, PLAN};
use crate::provider_cli::failure::{Failure, Kind as FailureKind};
use crate::provider_cli::reader::{self, Report, TokenTally};
use crate::provider_cli::records::{each_line, Place};
use crate::workbench::acp::normalize::AcpNormalizer;
use crate::workbench::acp::plans::PlanAnswer;
use crate::workbench::protocol::Event;

pub struct Replay {
    record: PathBuf,
    account: PathBuf,
    conversation: String,
    normalizer: AcpNormalizer,
    /// The conversation itself, and then its subagents.
    lanes: Vec<Lane>,
    /// The runs of workflows that go on, by their task.
    runs: HashMap<String, workflows::Run>,
    turn: Option<Turn>,
    /// The last answer of the conversation itself called nothing.
    rests: bool,
    /// The plan that the user has not answered yet.
    plan: Option<String>,
    /// The last step of the conversation itself, and when it began.
    last: Option<(i64, String)>,
    /// When a call began that no result tells the time of yet: now, when the
    /// steps are read as they are written.
    now: Option<String>,
    /// Which of the lanes is read.
    speaking: usize,
    /// What is not handed out yet, with the lane it is from.
    events: Vec<(usize, Value)>,
}

/// One conversation of the chat.
#[derive(Default)]
struct Lane {
    /// A subagent, and the call that began it.
    begun: Option<(Reading, String)>,
    /// It belongs to a swarm. Nobody is told when such an agent has answered,
    /// and others may write to it later.
    in_swarm: bool,
    shortened: bool,
    /// The calls of the last answer that have no result yet, in order.
    waiting: VecDeque<Asked>,
    /// The commands that run in the background, by their task.
    tasks: HashMap<String, Asked>,
    answered: bool,
}

struct Asked {
    id: String,
    name: String,
    input: Value,
    /// What was said when it began, as long as nothing tells the time of it.
    told: Vec<Value>,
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
            runs: HashMap::new(),
            turn: None,
            rests: false,
            plan: None,
            last: None,
            now: None,
            speaking: 0,
            events: Vec::new(),
        }
    }

    /// The events of these steps, and of what the subagents did meanwhile.
    pub fn read(&mut self, steps: &[Step]) -> Vec<Value> {
        self.go_on(steps);
        self.look_around()
    }

    /// Read steps that are in the chat already. What the subagents that are
    /// still at work did is told again: how much of it the chat has, nobody
    /// knows. An event that it has is the same one, and is left out there.
    pub fn read_again(&mut self, steps: &[Step]) -> Vec<Value> {
        self.go_on(steps);
        let lanes = &self.lanes;
        self.events.retain(|(lane, _)| *lane > 0 && (lanes[*lane].in_swarm || !lanes[*lane].answered));
        self.look_around()
    }

    fn go_on(&mut self, steps: &[Step]) {
        self.steps(0, steps);
        for lane in 1..self.lanes.len() {
            if !self.lanes[lane].answered || self.lanes[lane].in_swarm {
                self.catch_up(lane);
            }
        }
    }

    /// Say what no step of the conversation itself tells: how far the workflows
    /// are, and that the last thing it waited for is over.
    fn look_around(&mut self) -> Vec<Value> {
        let at = self.now.clone().or_else(|| self.last.clone().map(|(_, at)| at)).unwrap_or_default();
        let far: Vec<_> = self.runs.values_mut().filter_map(|run| run.told(State::Running)).collect();
        for run in far {
            self.run(&run, &at);
        }
        if self.rests && !self.works_in_the_background() {
            let ended = self.lanes.iter().filter_map(|lane| lane.begun.as_ref()?.0.ended());
            let at = ended.chain(self.last.as_ref().map(|(_, at)| at.as_str())).max().unwrap_or_default().to_string();
            self.end_turn(&at);
        }
        self.hand_out()
    }

    fn hand_out(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.events).into_iter().map(|(_, event)| event).collect()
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
        let subagents = self.lanes.iter_mut().filter_map(|lane| lane.begun.as_mut()?.0.record().map(Path::to_path_buf));
        let written = subagents.chain(self.runs.values().filter_map(|run| run.log.clone())).chain([self.record.clone()]);
        let quiet = written.filter_map(|file| file.metadata().ok()?.modified().ok()?.elapsed().ok()).min();
        if quiet.is_none_or(|quiet| quiet < terminal::GIVES_UP_AFTER) || (turn.failed.is_none() && terminal::is_open(&self.account, &self.conversation)) {
            return Vec::new();
        }
        self.end_turn(&at);
        self.hand_out()
    }

    pub fn last_step(&self) -> Option<i64> {
        self.last.as_ref().map(|(step, _)| *step)
    }

    fn steps(&mut self, lane: usize, steps: &[Step]) {
        let spoke = std::mem::replace(&mut self.speaking, lane);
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
            let answered = step.kind() == Kind::Answer && self.lanes[lane].waiting.is_empty();
            if lane == 0 {
                self.rests = answered;
                self.last = Some((step.index(), at));
            } else if self.lanes[lane].in_swarm {
                self.lanes[lane].answered = answered;
            }
        }
        self.speaking = spoke;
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
            self.events.push((self.speaking, json!({
                "type": "plan.resolved", "proposalId": plan, "status": answer.status(),
                "actionId": answer.action(), "feedback": answer.feedback(), "at": at,
            })));
        }
        self.turn = Some(Turn::default());
    }

    /// `began` is when the calls of this answer began, as far as their results
    /// say it.
    fn answer(&mut self, lane: usize, step: &Step, at: &str, began: Vec<Option<String>>) {
        let id = |rest: String| match &self.lanes[lane].begun {
            Some((subagent, _)) => format!("{}:{rest}", subagent.conversation),
            None => rest,
        };
        let message = id(format!("step-{}", step.index()));
        let asked = step.calls(self.lanes[lane].shortened).into_iter();
        let mut asked: Vec<Asked> = asked.map(|(call, name, input)| Asked { id: id(call), name, input, told: Vec::new() }).collect();
        for (kind, field) in [("agent_thought_chunk", "thinking"), ("agent_message_chunk", "content")] {
            if !step.field(field).is_empty() {
                self.tell(json!({"sessionUpdate": kind, "messageId": message, "content": {"type": "text", "text": step.field(field)}}), at);
            }
        }
        for (place, asked) in asked.iter_mut().enumerate() {
            let (kind, title, path) = transcript::shown(&asked.name, &asked.input);
            let known = began.get(place).cloned().flatten();
            let is_known = known.is_some();
            let began = known.or_else(|| self.now.clone());
            let before = self.events.len();
            self.tell(json!({
                "sessionUpdate": "tool_call", "toolCallId": asked.id, "name": asked.name, "status": "in_progress",
                "kind": kind, "title": title, "rawInput": asked.input,
                "locations": path.map(|path| json!([{"path": path}])),
            }), began.as_deref().unwrap_or(at));
            if lane > 0 && !is_known {
                asked.told = self.events[before..].iter().map(|(_, event)| event.clone()).collect();
            }
            self.works_again(asked);
        }
        let (spent, last) = (step.tokens(), asked.is_empty());
        self.lanes[lane].waiting = asked.into();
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
            || self.lanes[0].tasks.values().any(|task| task.input["IsDaemon"] != true)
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
            if lane.begun.as_ref().is_some_and(|(subagent, _)| is_named(&subagent.conversation)) {
                lane.answered = answered;
            }
        }
    }

    fn result(&mut self, lane: usize, step: &Step, at: &str) {
        let Some(mut asked) = self.lanes[lane].waiting.pop_front() else { return };
        let (began, ended, text) = step.result();
        // Whoever reads these steps again later knows the time from the start,
        // and must say the same then.
        if let Some(began) = began {
            for mut event in std::mem::take(&mut asked.told) {
                event["at"] = json!(began);
                self.events.push((lane, event));
            }
        }
        if step.is("RUNNING") {
            if let Some(task) = transcript::task(text) {
                if asked.name == calls::WORKFLOW {
                    let mut run = workflows::Run::new(&self.account, &asked.id, &asked.input);
                    run.log = workflows::log_of(&self.account, task);
                    self.runs.insert(task.to_string(), run);
                }
                self.lanes[lane].tasks.insert(task.to_string(), asked);
            }
            return;
        }
        let at = ended.as_deref().unwrap_or(at);
        let done = step.is("DONE");
        if lane == 0 && step.is("CANCELED") {
            self.turn.get_or_insert_default().canceled = true;
        }
        let text = if text.trim().is_empty() { step.field("error") } else { text };
        if asked.name == calls::WORKFLOW {
            let run = workflows::Run::new(&self.account, &asked.id, &asked.input);
            let state = match done {
                true => State::Done(text),
                false if step.is("CANCELED") => State::Stopped,
                false => State::Failed(text),
            };
            return self.run_over(&asked, run, state, at);
        }
        if !done || calls::started(&asked.name, &asked.input).is_empty() {
            return self.over(&asked, done, text, at);
        }
        let begun = transcript::begun(text);
        self.tell_result(&asked, json!({"status": "completed", "rawOutput": {BEGUN: begun}}), at);
        for conversation in begun {
            let subagent = Reading::new(&self.account, conversation);
            self.lanes.push(Lane { begun: Some((subagent, asked.id.clone())), in_swarm: asked.name == calls::SWARM, ..Lane::default() });
            self.catch_up(self.lanes.len() - 1);
        }
    }

    /// Say that a workflow's call is over, and with it the run.
    fn run_over(&mut self, asked: &Asked, mut run: workflows::Run, state: State, at: &str) {
        let told = run.told(state);
        let result = told.as_ref().and_then(|run| run.result.as_deref());
        match state {
            State::Failed(why) => self.over(asked, false, why, at),
            State::Stopped => self.over(asked, false, "", at),
            _ => self.over(asked, true, result.unwrap_or_default(), at),
        }
        if let Some(run) = told {
            self.run(&run, at);
        }
    }

    fn run(&mut self, run: &reader::Run, at: &str) {
        let events = self.normalizer.run("", ABOUT.id, &Value::Null, run);
        self.keep(events, at);
    }

    fn notices(&mut self, lane: usize, step: &Step, at: &str) {
        for notice in step.notices() {
            match notice.about {
                About::Subagent(id) => {
                    let named = |lane: &Lane| lane.begun.as_ref().is_some_and(|(subagent, _)| subagent.conversation == id);
                    if let Some(subagent) = self.lanes.iter().position(named) {
                        self.catch_up(subagent);
                        self.lanes[subagent].answered |= !self.lanes[subagent].in_swarm;
                    }
                }
                About::Task { id, finished, output } => {
                    let Some(asked) = self.lanes[lane].tasks.remove(id) else { continue };
                    let at = notice.at.as_deref().unwrap_or(at);
                    match self.runs.remove(id) {
                        Some(run) => self.run_over(&asked, run, if finished { State::Done(output) } else { State::Failed(transcript::why(output)) }, at),
                        None => self.over(&asked, finished, output, at),
                    }
                }
            }
        }
    }

    /// Read what a subagent wrote since the last time.
    fn catch_up(&mut self, lane: usize) {
        let Some((subagent, _)) = &mut self.lanes[lane].begun else { return };
        let steps = subagent.new_steps();
        self.lanes[lane].shortened = subagent.is_shortened();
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
        let told = self.events.split_off(before);
        self.events.extend(told.into_iter().filter(|(_, event)| event["type"] != "tool.started"));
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
        let events = self.normalizer.finish_turn_with("", ABOUT.id, &ended, failed.or(told).map(|failure| match at.parse() {
            Ok(at) => failure.said_at(at),
            Err(_) => failure,
        }));
        let before = self.events.len();
        self.keep(events, at);
        let proposed = self.events[before..].iter().rev().find(|(_, event)| event["type"] == "plan.proposed");
        self.plan = proposed.and_then(|(_, event)| event["proposalId"].as_str()).map(str::to_string).or(self.plan.take());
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
            self.events.push((self.speaking, Value::Object(event)));
        }
    }

    /// What the subagents of each call used, which their transcripts say. Their
    /// answers are among the events.
    fn reports(&self) -> HashMap<String, Report> {
        let mut reports: HashMap<String, Report> = HashMap::new();
        for lane in &self.lanes {
            let Some((subagent, call)) = &lane.begun else { continue };
            let (usage, used) = (&mut reports.entry(call.clone()).or_default().usage, subagent.usage());
            usage.seconds = usage.seconds.max(used.seconds);
            usage.tokens += used.tokens;
            usage.calls += used.calls;
            if usage.model.is_null() {
                usage.model = used.model;
            }
        }
        reports
    }
}

/// What the subagents did that `calls` started. The agent gives a call another
/// id in its transcript than it does over ACP, but the order is the same there:
/// `begun` are all the calls that started one since the program runs, and the
/// last ones of the transcript. `from` is where the turn begins there.
pub fn subagents(record: &Path, from: u64, begun: &[String], calls: &[String]) -> HashMap<String, Report> {
    let mut steps = Vec::new();
    each_line(record, Place { byte: from, line: 0 }, |_, line| steps.extend(Step::read(line)));
    let mut replay = Replay::new(record, PathBuf::new());
    replay.steps(0, &steps);
    let reports = replay.reports();
    replay.end_turn("");
    let of_type = |kind: &'static str| replay.events.iter().map(|(_, event)| event).filter(move |event| event["type"] == kind);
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

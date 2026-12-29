//! What Antigravity's agent says beyond ACP. Every call has the tool's own name
//! and arguments, so what a call does is read from those.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::reading::Reading;
use super::workflows::{State, Watch};
use super::{calls, conversations, failure, replay, workflows};
use crate::provider_cli::failure::Failure;
use crate::provider_cli::lines::Message;
use crate::provider_cli::reader::{self, Exit, Form, LeftRunning, Reader, Report, Said, Subagent, Terminal, TokenTally, Turn, Working};
use crate::workbench::acp::normalize::content_words;

/// What a question's field for the user's own words is called after it.
const OWN_WORDS: &str = "_other";
/// What the output of a command follows.
const PRINTED: &str = "Command output:\n";

/// Where a replayed call that started subagents names their conversations.
pub const BEGUN: &str = "conversationIds";

/// How often the files of a run are read.
const LOOK_EVERY: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct AntigravityReader {
    /// None for a chat that is read from its record.
    chat: Option<Chat>,
    /// The calls that started a subagent of which nothing has come yet, oldest
    /// first.
    starting: Vec<Starting>,
    /// The call that started each subagent, by the subagent's conversation.
    subagents: HashMap<String, String>,
    /// All calls that started one, or should have.
    begun: Vec<String>,
    /// The runs of workflows that are not over.
    runs: Vec<Running>,
    /// How much of the context was used the last time.
    used: i64,
}

/// The chat in the program's files.
struct Chat {
    account: PathBuf,
    id: String,
    /// The transcripts of the chat, and of its subagents that run a workflow.
    watched: HashMap<String, Watch>,
    /// How long the chat's transcript was when the last two turns ended.
    turns: [u64; 2],
}

struct Starting {
    call: String,
    /// The conversation that has the call. None for the chat's own.
    of: Option<String>,
    /// The type and the role of each subagent that nothing has come of yet.
    agents: Vec<(String, String)>,
}

struct Running {
    run: workflows::Run,
    input: Value,
    /// What its call gave, as far as the transcript has it.
    gave: Option<workflows::Begun>,
    looked: Option<Instant>,
    /// The call completed before the transcript had what it gave.
    unread: bool,
}

/// The subagent's conversation that a call or a message belongs to, by its id.
/// None for the chat's own.
pub fn conversation_of(id: &str) -> Option<&str> {
    id.split_once(':').map(|(conversation, _)| conversation).filter(|conversation| conversations::is_id(conversation))
}

impl Reader for AntigravityReader {
    fn read(&mut self, update: &Value) -> Said {
        let kind = update["sessionUpdate"].as_str().unwrap_or_default();
        let id = update["toolCallId"].as_str().unwrap_or_default();
        let parent_call = self.started_by(update["messageId"].as_str().unwrap_or(id));
        let mut said = Said { call: calls::told(update), ..reader::shared(update) };
        // It says when a prompt is answered, and nothing when it goes on by
        // itself after that, for example when a server it left running stops.
        let works = matches!(kind, "agent_message_chunk" | "agent_thought_chunk" | "tool_call");
        said.turn = (works && parent_call.is_none()).then_some(Turn::AtWork);
        said.parent_call = parent_call;
        let status = update["status"].as_str();
        let input = &update["rawInput"];
        let name = calls::name_of(update).filter(|_| kind.starts_with("tool_call"));
        match name {
            Some(calls::CHECKLIST) => said.checklist = Some(steps(&input["steps"])),
            Some(name) if self.begun.iter().any(|call| call == id) || !calls::started(name, input).is_empty() => self.subagent(id, name, update, &mut said),
            Some(calls::COMMAND) if input["IsDaemon"] == true => {
                said.outlives_turn = Some(LeftRunning {
                    id: id.to_string(),
                    kind: "command",
                    what: input["toolSummary"].as_str().map(str::to_string),
                    task_type: "local_bash".into(),
                });
            }
            _ => {}
        }
        if matches!(status, Some("completed" | "failed")) && name.is_some() {
            answered(update, &mut said);
        }
        if status == Some("completed") && name.is_some() && input["ArtifactMetadata"]["RequestFeedback"] == true {
            said.turn_plan = document(input);
        }
        if name == Some(calls::WORKFLOW) {
            self.workflow(id, update, &mut said);
        }
        if said.run.is_none() {
            said.run = self.progress();
        }
        if kind == "usage_update" {
            let used = update["used"].as_i64().unwrap_or_default();
            // It does not say that it compacted the chat by itself.
            said.compacted |= std::mem::replace(&mut self.used, used) > used && self.chat.as_mut().is_some_and(Chat::was_compacted);
        }
        said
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

    fn turn_ended(&mut self, answer: &Value, said: &str) -> Option<Failure> {
        // A subagent of an earlier turn has no calls to come.
        self.starting.clear();
        self.runs.clear();
        if let Some(chat) = &mut self.chat {
            chat.turns = [chat.turns[1], chat.size()];
        }
        failure::ended(answer, said)
    }

    /// A question may be followed by a field for an answer in the user's words.
    fn form(&self, schema: &Value) -> Form {
        let fields = &schema["properties"];
        let own_words = reader::fields(schema)
            .filter_map(|(field, _)| Some((field.strip_suffix(OWN_WORDS)?, field)))
            .filter(|(question, _)| fields[*question].is_object())
            .map(|(question, field)| (question.to_string(), field.clone()))
            .collect();
        Form { own_words, asks_in_titles: true, ..Form::default() }
    }

    fn kept_in(&mut self, account: &Path, chat: &str) {
        let own = Reading::new(account, chat).after_now();
        let mut chat = Chat { account: account.to_path_buf(), id: chat.to_string(), watched: HashMap::from([(chat.to_string(), Watch::new(own))]), turns: [0; 2] };
        chat.turns = [chat.size(); 2];
        self.chat = Some(chat);
    }

    fn subagents(&mut self, calls: &[String]) -> HashMap<String, Report> {
        let Some(chat) = &mut self.chat else { return HashMap::new() };
        let from = chat.turns[0];
        chat.own().reading.record().map(|record| replay::subagents(record, from, &self.begun, calls)).unwrap_or_default()
    }

    fn working(&mut self, call: &str) -> Working {
        let mut working = Working { conversations: self.conversations(call), below: Vec::new() };
        let mut next = working.conversations.clone();
        while let Some(parent) = next.pop() {
            let calls = self.begun.iter().chain(self.runs.iter().map(|running| &running.run.call));
            let started: Vec<String> = calls.filter(|call| conversation_of(call) == Some(&parent) && !working.below.contains(call)).cloned().collect();
            for call in started {
                next.extend(self.conversations(&call));
                working.below.push(call);
            }
        }
        working
    }

    fn follows(&self) -> bool {
        !self.runs.is_empty()
    }

    fn followed(&mut self) -> Vec<reader::Run> {
        std::iter::from_fn(|| self.progress()).collect()
    }
}

impl Chat {
    fn own(&mut self) -> &mut Watch {
        self.watched.get_mut(&self.id).expect("watched from the start")
    }

    fn size(&mut self) -> u64 {
        self.own().reading.size()
    }

    fn was_compacted(&mut self) -> bool {
        let account = self.account.clone();
        self.own().compacted(&account)
    }

    /// The transcript of the conversation that has a call.
    fn watch_of(&mut self, call: &str) -> &mut Watch {
        let of = conversation_of(call).unwrap_or(&self.id);
        self.watched.entry(of.to_string()).or_insert_with(|| Watch::new(Reading::new(&self.account, of)))
    }

    /// Look for what the call of a workflow gave.
    fn look_at(&mut self, running: &mut Running) {
        if running.gave.is_some() {
            return;
        }
        let account = self.account.clone();
        running.gave = self.watch_of(&running.run.call).begun(&account, &running.input);
        running.run.log = running.gave.as_ref().and_then(|gave| gave.log.clone());
    }

    /// The subagents that a call began, as its transcript has them. `begun` are
    /// all calls that began one, or should have.
    fn begun_by(&mut self, begun: &[String], call: &str) -> &[String] {
        let beside: Vec<&String> = begun.iter().filter(|other| conversation_of(other) == conversation_of(call)).collect();
        let Some(place) = beside.iter().position(|other| *other == call) else { return &[] };
        let account = self.account.clone();
        self.watch_of(call).subagents(&account, place, beside.len())
    }
}

impl AntigravityReader {
    /// The call that started the subagent which `id`, of a call or a message,
    /// belongs to. It then begins with the subagent's conversation. A replayed
    /// chat says in the answer to a call which ones that started.
    fn started_by(&mut self, id: &str) -> Option<String> {
        let conversation = conversation_of(id)?;
        if let Some(call) = self.subagents.get(conversation) {
            return Some(call.clone());
        }
        let call = self.starter(conversation)?;
        self.subagents.insert(conversation.to_string(), call.clone());
        Some(call)
    }

    /// The conversations that work for the row of a call now.
    fn conversations(&mut self, call: &str) -> Vec<String> {
        if let Some((running, chat)) = self.runs.iter_mut().find(|running| running.run.call == call).zip(self.chat.as_mut()) {
            chat.look_at(running);
            return running.run.at_work();
        }
        let told = self.chat.as_mut().map(|chat| chat.begun_by(&self.begun, call).to_vec()).unwrap_or_default();
        if !told.is_empty() {
            return told;
        }
        self.subagents.iter().filter(|(_, starter)| *starter == call).map(|(conversation, _)| conversation.clone()).collect()
    }

    /// The call that started a subagent which nothing has come of yet. The agent
    /// does not say it. The transcript says it once the call is over there. The
    /// program writes for each subagent who has started it and as what, and the
    /// log of a workflow names its agents. Others begin in the order they were
    /// started in.
    fn starter(&mut self, conversation: &str) -> Option<String> {
        let (mut of, mut role) = (None, None);
        if let Some(chat) = &self.chat {
            let all = std::iter::once(None).chain(self.subagents.keys().map(Some));
            for parent in all {
                if let Some(about) = conversations::subagent(&chat.account, parent.unwrap_or(&chat.id), conversation) {
                    (of, role) = (Some(parent.cloned()), Some(about));
                    break;
                }
            }
        }
        if of.is_none() {
            if let Some(running) = self.runs.iter().find(|running| running.run.has(conversation)).or(self.runs.iter().rfind(|running| !running.unread)) {
                return Some(running.run.call.clone());
            }
        }
        let is_of = |starting: &Starting| of.as_ref().is_none_or(|of| *of == starting.of);
        let place_in = |starting: &Starting| starting.agents.iter().position(|agent| role.as_ref() == Some(agent));
        let told = self.chat.as_mut().and_then(|chat| {
            self.starting.iter().position(|starting| chat.begun_by(&self.begun, &starting.call).iter().any(|begun| begun == conversation))
        });
        let exact = || self.starting.iter().position(|starting| is_of(starting) && place_in(starting).is_some());
        let place = told.or_else(exact).or_else(|| self.starting.iter().position(is_of))?;
        let starting = &mut self.starting[place];
        let agent = place_in(starting).unwrap_or(0);
        starting.agents.remove(agent);
        let call = starting.call.clone();
        if starting.agents.is_empty() {
            self.starting.remove(place);
        }
        Some(call)
    }

    /// A workflow's call, which is over when its run is.
    fn workflow(&mut self, id: &str, update: &Value, said: &mut Said) {
        let Some(chat) = &mut self.chat else { return };
        let place = self.runs.iter().position(|running| running.run.call == id);
        let ended = update["status"].as_str().filter(|status| ["completed", "failed"].contains(status));
        match (place, ended) {
            (None, None) if update["sessionUpdate"] == "tool_call" => {
                let input = update["rawInput"].clone();
                self.runs.push(Running { run: workflows::Run::new(&chat.account, id, &input), input, gave: None, looked: None, unread: false });
            }
            (Some(place), Some(ended)) => {
                let mut running = self.runs.remove(place);
                chat.look_at(&mut running);
                let words = running.gave.as_ref().map(|gave| gave.said.clone());
                // One that was stopped fails without a reason.
                let state = match update["rawOutput"].as_str() {
                    _ if ended == "completed" => State::Done(words.as_deref().unwrap_or_default()),
                    Some(why) => State::Failed(why),
                    None => State::Stopped,
                };
                if ended == "completed" && running.gave.is_none() {
                    self.runs.push(Running { unread: true, ..running });
                    return;
                }
                said.run = running.run.told(state);
                if ended == "completed" {
                    said.answer = said.run.as_ref().and_then(|run| run.result.clone());
                }
            }
            _ => {}
        }
    }

    /// How far a run is that was not looked at for a while.
    fn progress(&mut self) -> Option<reader::Run> {
        let chat = self.chat.as_mut()?;
        let due = |running: &Running| running.looked.is_none_or(|looked| looked.elapsed() >= LOOK_EVERY);
        for place in 0..self.runs.len() {
            let running = &mut self.runs[place];
            if !due(running) {
                continue;
            }
            chat.look_at(running);
            running.looked = running.run.log.is_some().then(Instant::now);
            let told = match &running.gave {
                Some(gave) if running.unread => running.run.told(State::Done(&gave.said)),
                _ => running.run.told(State::Running),
            };
            if told.is_some() {
                if running.unread && running.gave.is_some() {
                    self.runs.remove(place);
                }
                return told;
            }
        }
        None
    }

    fn subagent(&mut self, id: &str, name: &str, update: &Value, said: &mut Said) {
        let status = update["status"].as_str();
        if update["sessionUpdate"] == "tool_call" {
            // A question about the call comes with the call again.
            if !self.begun.iter().any(|call| call == id) {
                let agents = calls::started(name, &update["rawInput"]);
                self.starting.push(Starting { call: id.to_string(), of: conversation_of(id).map(str::to_string), agents });
                self.begun.push(id.to_string());
            }
            let input = said.call.as_ref().map(|call| &call.input).unwrap_or(&Value::Null);
            said.subagent = Some(Subagent {
                task: [&input["description"], &input["prompt"]].into_iter().find_map(Value::as_str).map(str::to_string),
                agent_type: input["subagent_type"].clone(),
                ..Subagent::default()
            });
        }
        if status == Some("failed") {
            self.starting.retain(|starting| starting.call != id);
        }
        // The call is over once the subagent has begun, and the turn once the
        // subagent has answered.
        said.ends_with_turn = status == Some("completed");
        if let Some(begun) = update["rawOutput"][BEGUN].as_array() {
            self.starting.retain(|starting| starting.call != id);
            let begun = begun.iter().filter_map(Value::as_str);
            self.subagents.extend(begun.map(|conversation| (conversation.to_string(), id.to_string())));
            said.answer = Some(String::new());
        }
    }
}

/// The agent's steps as the entries of an ACP `plan`.
fn steps(steps: &Value) -> Value {
    let steps = steps.as_array().into_iter().flatten().enumerate();
    steps.map(|(index, step)| {
        let title = step["title"].as_str().unwrap_or_default();
        let (status, mark) = match step["status"].as_str().unwrap_or_default() {
            "done" => ("completed", ""),
            "skipped" => ("completed", " (skipped)"),
            "failed" => ("completed", " (failed)"),
            "in_progress" => ("in_progress", ""),
            _ => ("pending", ""),
        };
        json!({"id": format!("step-{index}"), "content": format!("{title}{mark}"), "status": status})
    }).collect()
}

/// What a finished call answered.
fn answered(update: &Value, said: &mut Said) {
    let output = &update["rawOutput"];
    if let Some(code) = output["exit_code"].as_i64() {
        let text = output["output"].as_str().unwrap_or_default().replace("\r\n", "\n");
        let printed = text.split_once(PRINTED).map_or(text.as_str(), |(_, printed)| printed).trim_end_matches('\n').to_string();
        said.failed = code != 0;
        said.terminal = Some(Terminal { printed: Some(printed.clone()), exit: Some(Exit { code: code.into(), signal: Value::Null }) });
        said.answer = Some(printed);
    } else if output.as_object().is_some_and(serde_json::Map::is_empty) {
        let rows = update["content"].as_array().into_iter().flatten();
        said.answer = Some(rows.filter_map(|row| content_words(&row["content"])).collect::<Vec<_>>().join("\n"));
    }
}

/// The document a call wrote, or changed in a few places.
fn document(input: &Value) -> Option<String> {
    let text = match input["Content"].as_str() {
        Some(text) => text.to_string(),
        None => std::fs::read_to_string(input["Path"].as_str()?).ok()?,
    };
    Some(text).filter(|text| !text.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(kind: &str, id: &str, name: &str, status: &str, input: Value, output: Value) -> Value {
        json!({"sessionUpdate": kind, "toolCallId": id, "name": name, "status": status, "rawInput": input, "rawOutput": output})
    }

    #[test]
    fn a_command_answers_with_what_it_printed_and_fails_by_its_exit_code() {
        let said = AntigravityReader::default().read(&update("tool_call_update", "1", "run_command", "completed", json!({"CommandLine": "x"}),
            json!({"output": "Command exited with code 2.\n\nCommand output:\nit\r\nbroke\r\n", "exit_code": 2})));
        assert_eq!((said.answer.as_deref(), said.failed), (Some("it\nbroke"), true));
        assert_eq!(said.terminal.unwrap().exit.unwrap().code, 2);
    }

    #[test]
    fn a_subagents_calls_belong_to_the_call_that_started_it() {
        let mut reader = AntigravityReader::default();
        for id in ["first", "second"] {
            let begun = reader.read(&update("tool_call", id, "invoke_subagent", "in_progress", json!({"Prompt": "Look", "TypeName": "research"}), Value::Null));
            assert_eq!(begun.subagent.unwrap().agent_type, "research");
            assert!(reader.read(&update("tool_call_update", id, "invoke_subagent", "completed", json!({}), Value::Null)).ends_with_turn);
        }
        let mut of = |child: &str| reader.read(&update("tool_call", &format!("{child}:1"), "read_file", "in_progress", json!({"Path": "a"}), Value::Null)).parent_call;
        let (one, two) = ("5972f633-5bbb-4f47-a683-b09cdcc92e27", "021d4552-5f27-47d7-b449-6291bb6853f4");
        assert_eq!([of(one), of(two), of(one)], [Some("first".into()), Some("second".into()), Some("first".into())]);
        assert_eq!(of("notes"), None);
    }

    #[test]
    fn the_checklist_is_the_plan_of_acp() {
        let steps = json!({"steps": [{"title": "Look", "status": "done"}, {"title": "Ask", "status": "skipped"}, {"title": "Write", "status": "in_progress"}]});
        let said = AntigravityReader::default().read(&update("tool_call", "1", "update_steps", "in_progress", steps, Value::Null));
        assert_eq!(said.checklist.unwrap(), json!([
            {"id": "step-0", "content": "Look", "status": "completed"},
            {"id": "step-1", "content": "Ask (skipped)", "status": "completed"},
            {"id": "step-2", "content": "Write", "status": "in_progress"},
        ]));
    }

    #[test]
    fn a_document_the_user_is_asked_about_is_a_plan() {
        let read = |metadata: Value| {
            let input = json!({"Path": "/plan.md", "Content": "## Goal", "ArtifactMetadata": metadata});
            AntigravityReader::default().read(&update("tool_call_update", "1", "write_file", "completed", input, json!({}))).turn_plan
        };
        assert_eq!(read(json!({"RequestFeedback": true})).as_deref(), Some("## Goal"));
        assert_eq!(read(json!({"UserFacing": true})), None);
    }

    #[test]
    fn the_field_for_own_words_is_not_a_question() {
        let form = AntigravityReader::default().form(&json!({"properties": {"q1": {"type": "string"}, "q1_other": {"type": "string"}, "the_other": {"type": "string"}}}));
        assert_eq!(form.own_words, HashMap::from([("q1".to_string(), "q1_other".to_string())]));
    }
}

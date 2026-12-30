//! What an agent says beyond ACP.
//!
//! Every agent speaks ACP and adds to it: its own names for its tools, which
//! call started a subagent, what a command printed. An adapter reads its
//! agent's additions here and answers with facts that mean the same for every
//! provider. `workbench/acp/normalize.rs` reads ACP itself and decides what to
//! do with a fact.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{json, Value};

use super::failure::{self, Failure};
use super::lines::Message;
use super::tools::Call;

/// Reads one chat's agent. It is asked once for every update, in order, so it
/// may remember what an earlier one said.
pub trait Reader: Send {
    fn read(&mut self, update: &Value) -> Said;
    /// What a message comes to, by its whole text so far or when it is `over`.
    /// What it shows while it is written it still shows at the end.
    fn message<'a>(&self, role: &str, text: &'a str, over: bool) -> Message<'a>;
    /// The tokens an agent reports with the answer to a prompt, and the name
    /// of the count, where it does not use ACP's own `usage` for them.
    fn spent(&self, answer: &Value) -> Option<(TokenTally, &'static str)>;
    /// What an error the provider sent says went wrong, or none when its words
    /// name nothing Atelier knows.
    fn failure(&self, error: &str) -> Option<Failure>;
    /// Why the turn that ended with this answer did not do its work, or none
    /// when it did. `said` is the last message of the turn, where an agent that
    /// ends a failed turn like any other tells of the failure.
    fn turn_ended(&mut self, answer: &Value, said: &str) -> Option<Failure>;
    /// What a form the agent has the user fill in says beyond ACP.
    fn form(&self, schema: &Value) -> Form;
    /// The agent's own id of the chat, once it is known, and the folder of the
    /// account it runs on. An agent may write in its records there what it does
    /// not say. A chat that is read from its record has no such id here.
    fn kept_in(&mut self, account: &Path, chat: &str);
    /// What the subagents did that these calls started, where the agent tells
    /// it only in its records. It is asked when their turn is over.
    fn subagents(&mut self, calls: &[String]) -> HashMap<String, Report>;
    /// Who works for the row of this call now: its subagents, or the agents of
    /// its workflow. Nobody where the agent does not tell it.
    fn working(&mut self, call: &str) -> Working;
    /// Whether a workflow runs whose progress is told only in the records, so
    /// that it has to be looked up while the agent says nothing.
    fn follows(&self) -> bool;
    /// What is new of those workflows.
    fn followed(&mut self) -> Vec<Run>;
}

/// What one update says beyond ACP. Empty for an update that says no more.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    /// A compaction the agent reports as words of its own, as the
    /// `compaction_update` ACP has for it.
    pub compaction: Option<Value>,
    /// A compaction is done, which this call was or which this size of the
    /// context shows.
    pub compacted: bool,
    /// The call that started the subagent this came from.
    pub parent_call: Option<String>,
    /// The agent of a workflow this came from, by its id in
    /// [`Said::workflow`]. It has no row of its own; what it says and does is
    /// what the user sees when they open it there.
    pub workflow_agent: Option<String>,
    /// Messages the agent began and gave up, by the ids they came with, such
    /// as an answer that broke off and is asked for again. The update says
    /// nothing else.
    pub taken_back: Vec<String>,
    /// The call it is about, where the agent names its tool. ACP itself has
    /// only a title in prose.
    pub call: Option<Call>,
    /// The call starts a subagent, or says more about the one it started.
    pub subagent: Option<Subagent>,
    /// The plan the call asks the user to approve. The user answers it as a
    /// plan, and Atelier never approves one by itself.
    pub plan: Option<String>,
    /// The plan the agent ends its turn with, where it does not wait for the
    /// answer: that is the next message
    /// ([`super::capabilities::PlanByMessage`]).
    pub turn_plan: Option<String>,
    /// The steps of the agent's checklist, as the `entries` of an ACP `plan`.
    /// The call does nothing else, so it has no row of its own.
    pub checklist: Option<Value>,
    /// The call did not do its work, though its status is `completed`.
    pub failed: bool,
    /// What the call answered, where the update has it among other words.
    pub answer: Option<String>,
    /// The subagent goes on after the call that started it is over.
    pub in_background: bool,
    /// The same, and nothing says when it is over. It is over with the turn.
    pub ends_with_turn: bool,
    /// The agent id of the subagent this call started.
    pub started_agent: Option<String>,
    pub ended: Option<Ended>,
    /// Work the call started that goes on after it.
    pub left_running: Option<LeftRunning>,
    /// The turn does not wait for this call. One that still runs when the turn
    /// ends goes on as this work.
    pub outlives_turn: Option<LeftRunning>,
    pub terminal: Option<Terminal>,
    pub usage: Option<AgentUsage>,
    /// Something about this chat the user should know, such as what the agent
    /// cannot do on this computer.
    pub notice: Option<String>,
    /// A finished subagent runs again.
    pub resumed: bool,
    /// The kind of background task, where the agent has its own word for a
    /// kind Atelier names in [`super::tasks`].
    pub task_type: Option<&'static str>,
    /// How far a workflow's run is: its phases and its agents.
    pub workflow: Option<Value>,
    /// How far the run of a workflow is that a call waits for. Any update may
    /// say it, and not only one about the call.
    pub run: Option<Run>,
    /// The update as the chat's record keeps it, where it is too long to keep.
    pub kept: Option<Value>,
    pub turn: Option<Turn>,
    pub standing: Option<Standing>,
    pub note: Option<Note>,
    /// The model's server did not answer and is asked again.
    pub retrying: bool,
    /// Something went wrong while the turn goes on, or between two turns.
    pub failure: Option<Failure>,
    /// The models among these options are not the ones the chat offers.
    pub other_models: bool,
}

impl Said {
    /// Whether the agent says that it is at work, where this update says so.
    /// It holds until the agent says the other, whatever becomes of a prompt.
    pub fn at_work(&self) -> Option<bool> {
        match self.turn {
            Some(Turn::Began | Turn::GoesOn) => Some(true),
            Some(Turn::Over) => Some(false),
            _ => self.standing.and_then(Standing::at_work),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Subagent {
    /// What it was asked to do.
    pub task: Option<String>,
    pub agent_type: Value,
    pub model: Value,
    pub effort: Value,
}

/// A form of the agent's: every question is a field of one JSON schema.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Form {
    /// The field that takes an answer in the user's own words, by the question
    /// it belongs to. It is not a question itself.
    pub own_words: HashMap<String, String>,
    /// The questions whose answer is a secret, where the agent does not say so
    /// with `format: password`.
    pub secrets: HashSet<String>,
    /// Where a choice has its preview, as a JSON pointer.
    pub preview: Option<&'static str>,
    /// The agent reads the notes the user adds to the answers.
    pub notes: bool,
    /// A question is the title of its field, and the message of the form says
    /// only that there is one.
    pub asks_in_titles: bool,
}

/// The fields of a form, by id.
pub fn fields(schema: &Value) -> impl Iterator<Item = (&String, &Value)> {
    schema["properties"].as_object().into_iter().flatten()
}

/// A subagent that is over, said by a call other than the one that started it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ended {
    pub call: String,
    pub state: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LeftRunning {
    pub id: String,
    /// `run`, `watch` or `command`.
    pub kind: &'static str,
    /// What it does, or none when only the call's title says so.
    pub what: Option<String>,
    pub task_type: String,
}

impl LeftRunning {
    /// The row that shows it beside the chat.
    pub fn row(&self, call: &str, title: &str) -> Value {
        let what = self.what.as_deref().unwrap_or(title).lines().next().unwrap_or_default().trim();
        json!({
            "type":"agent.started", "agentId":self.id, "toolCallId":call, "kind":self.kind,
            "what":if what.is_empty() { "Background task" } else { what },
            "model":Value::Null, "agentType":self.task_type
        })
    }
}

/// The run of a workflow whose call is over when the run is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    /// The call that started it.
    pub call: String,
    pub what: Option<String>,
    /// `running`, `done`, `failed` or `stopped`.
    pub state: &'static str,
    pub result: Option<String>,
    /// Its phases and its agents, as far as they are known.
    pub workflow: Value,
    pub usage: AgentUsage,
}

/// What a command the agent runs in a terminal of its own has done. Each
/// update carries only the part that is new.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Terminal {
    pub printed: Option<String>,
    pub exit: Option<Exit>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Exit {
    pub code: Value,
    pub signal: Value,
}

/// What a subagent has used so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentUsage {
    pub seconds: i64,
    pub tokens: i64,
    /// The same tokens by kind, where the agent tells them apart.
    pub kinds: TokenTally,
    pub calls: i64,
    pub model: Value,
    /// The tokens are also counted with the chat's own prompt.
    pub in_prompt_usage: bool,
}

impl AgentUsage {
    pub fn read(usage: &Value) -> Self {
        Self {
            seconds: count(usage, "seconds"),
            tokens: count(usage, "tokens"),
            kinds: TokenTally::prompt(usage),
            calls: count(usage, "calls"),
            model: usage["model"].clone(),
            in_prompt_usage: usage["includedInPromptUsage"].as_bool().unwrap_or(false),
        }
    }
}

/// What a subagent answered, and what it used for that.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub answer: String,
    pub usage: AgentUsage,
}

/// Who works for a row in the list of subagents.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Working {
    /// The agent's own ids of the conversations that do the work of the row.
    pub conversations: Vec<String>,
    /// The calls of the rows below it: what those conversations started, which
    /// ends with them.
    pub below: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Turn {
    /// The answer is over, and the turn waits for its subagents.
    WaitsForAgents,
    /// The agent began working, for a prompt or by itself. One that goes
    /// straight on from one turn to the next does not say it again.
    Began,
    /// The agent rests. Nothing of a turn is left, and nothing waits for it.
    Over,
    /// Something else about a turn that goes on.
    GoesOn,
    /// The agent is at work, and does not say when it begins or ends a turn of
    /// its own. Such a turn is over when the agent has been quiet for a while.
    AtWork,
}

/// What the agent's program says the whole chat is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Standing {
    pub state: &'static str,
    pub label: &'static str,
    /// A turn that is open has ended with this.
    pub ends_turn: bool,
}

impl Standing {
    /// A chat that thinks or waits for the user is in a turn, whoever began it.
    /// None for one that says nothing of a turn, as when a chat is filed.
    pub fn at_work(self) -> Option<bool> {
        (self.ends_turn || self.works()).then_some(!self.ends_turn)
    }

    pub fn works(self) -> bool {
        matches!(self.state, "thinking" | "waiting_permission")
    }
}

/// A line about the chat that is not a message.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub kind: String,
    pub text: String,
    pub body: Value,
}

/// Reads an agent that adds nothing of its own.
pub struct Plain;

impl Reader for Plain {
    fn read(&mut self, update: &Value) -> Said {
        Said { failure: failure::reported(update, |title| self.failure(title)), ..shared(update) }
    }

    fn message<'a>(&self, _: &str, text: &'a str, _: bool) -> Message<'a> {
        Message::plain(text)
    }

    fn spent(&self, answer: &Value) -> Option<(TokenTally, &'static str)> {
        quota(answer)
    }

    fn failure(&self, error: &str) -> Option<Failure> {
        failure::in_words(error, failure::RESETS)
    }

    fn turn_ended(&mut self, answer: &Value, _: &str) -> Option<Failure> {
        failure::reported(answer, |title| self.failure(title))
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

    fn followed(&mut self) -> Vec<Run> {
        Vec::new()
    }
}

/// The additions to ACP that more than one agent sends, in the same shape: a
/// command's terminal, the files a turn changed, and what Atelier's own
/// changes to the agents' programs add under `atelier`.
pub fn shared(update: &Value) -> Said {
    let meta = &update["_meta"];
    let id = update["toolCallId"].as_str().unwrap_or_default();
    let named = |field: &str| Some(&meta[field]).filter(|row| !id.is_empty() && row["terminal_id"].as_str() == Some(id));
    let (info, output, exit) = (named("terminal_info"), named("terminal_output"), named("terminal_exit"));
    let terminal = (info.is_some() || output.is_some() || exit.is_some()).then(|| Terminal {
        printed: output.and_then(|row| row["data"].as_str()).map(str::to_string),
        exit: exit.map(|row| Exit { code: row["exit_code"].clone(), signal: row["signal"].clone() }),
    });
    let usage = Some(&meta["atelier.dev/usage"]).filter(|usage| usage.is_object()).map(AgentUsage::read);
    let turn = match (meta["atelier"]["turnPhase"].as_str(), meta["atelier"]["cycle"].as_str()) {
        (Some("waiting_for_agents"), _) => Some(Turn::WaitsForAgents),
        (_, Some("running")) => Some(Turn::Began),
        (_, Some("idle")) => Some(Turn::Over),
        (_, Some(_)) => Some(Turn::GoesOn),
        _ => None,
    };
    let note = Some(&meta["jetbrains"]["air"]["agentFileChangeReport"]).filter(|report| !report.is_null()).map(changed_files);
    Said { terminal, usage, turn, note, resumed: meta["atelier.dev/resumed"] == true, ..Said::default() }
}

fn changed_files(report: &Value) -> Note {
    let status = report["status"].as_str().unwrap_or("unavailable");
    let paths = report["paths"].as_array().map_or(0, Vec::len);
    let text = if status == "reported" {
        format!("Provider reported {paths} changed file{}", if paths == 1 { "" } else { "s" })
    } else {
        format!("Provider file-change report was {status}")
    };
    Note { kind: "acp/agent-file-change-report".into(), text, body: report.clone() }
}

fn count(row: &Value, field: &str) -> i64 {
    row[field].as_i64().unwrap_or_default().max(0)
}

/// The tokens of a turn from the accounts of each model it used, or from the
/// one count for all of them.
pub fn quota(answer: &Value) -> Option<(TokenTally, &'static str)> {
    let quota = &answer["_meta"]["quota"];
    if let Some(models) = quota["model_usage"].as_array().filter(|models| !models.is_empty()) {
        let mut total = TokenTally::default();
        for model in models {
            total.add(&TokenTally::quota(&model["token_count"]));
        }
        return Some((total, "acp-accounting-quota"));
    }
    quota["token_count"].is_object().then(|| (TokenTally::quota(&quota["token_count"]), "acp-quota"))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TokenTally {
    pub input: i64,
    pub output: i64,
    pub total: i64,
    pub thinking: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub delegated: i64,
}

impl TokenTally {
    fn quota(value: &Value) -> Self {
        let input = count(value, "inputTokens");
        let output = count(value, "outputTokens");
        let cache_read = count(value, "cachedInputTokens");
        let cache_write = count(value, "cachedWriteTokens");
        Self {
            input,
            output,
            total: value["totalTokens"].as_i64().unwrap_or(input + output + cache_read + cache_write).max(0),
            thinking: count(value, "reasoningOutputTokens"),
            cache_read,
            cache_write,
            delegated: 0,
        }
    }

    /// ACP's own `usage` of a prompt.
    pub fn prompt(value: &Value) -> Self {
        Self {
            input: count(value, "inputTokens"),
            output: count(value, "outputTokens"),
            total: count(value, "totalTokens"),
            thinking: count(value, "thoughtTokens"),
            cache_read: count(value, "cachedReadTokens"),
            cache_write: count(value, "cachedWriteTokens"),
            delegated: 0,
        }
    }

    /// A `cost` event's tokens, read back.
    pub fn cost(value: &Value) -> Self {
        Self {
            input: count(value, "input"),
            output: count(value, "output"),
            total: count(value, "total"),
            thinking: count(value, "thinking"),
            cache_read: count(value, "cacheRead"),
            cache_write: count(value, "cacheWrite"),
            delegated: count(value, "delegated"),
        }
    }

    pub fn add(&mut self, next: &Self) {
        self.input = self.input.saturating_add(next.input);
        self.output = self.output.saturating_add(next.output);
        self.total = self.total.saturating_add(next.total);
        self.thinking = self.thinking.saturating_add(next.thinking);
        self.cache_read = self.cache_read.saturating_add(next.cache_read);
        self.cache_write = self.cache_write.saturating_add(next.cache_write);
        self.delegated = self.delegated.saturating_add(next.delegated);
    }

    /// What came after `before`, an earlier count of the same thing.
    pub fn since(&self, before: &Self) -> Self {
        let more = |now: i64, before: i64| now.saturating_sub(before).max(0);
        Self {
            input: more(self.input, before.input),
            output: more(self.output, before.output),
            total: more(self.total, before.total),
            thinking: more(self.thinking, before.thinking),
            cache_read: more(self.cache_read, before.cache_read),
            cache_write: more(self.cache_write, before.cache_write),
            delegated: more(self.delegated, before.delegated),
        }
    }

    pub fn value(&self) -> Value {
        json!({
            "kind":"tokens", "input":self.input, "output":self.output,
            "total":self.total, "thinking":self.thinking,
            "cacheRead":self.cache_read, "cacheWrite":self.cache_write,
            "delegated":self.delegated
        })
    }
}

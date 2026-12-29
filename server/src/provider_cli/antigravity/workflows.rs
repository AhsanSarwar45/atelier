//! The runs of workflows: scripts that start agents of their own. Over ACP the
//! program says of a run only what its agents call and ask, and when the run is
//! over. How far it is stands in the log of its task, which the program writes
//! again from the start each time, and its agents have transcripts of their own.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::reading::Reading;
use super::transcript::{self, Kind};
use super::{calls, conversations};
use crate::provider_cli::reader::{self, AgentUsage};

/// How much of an agent's name and result is shown in the list of a run.
const SHOWN: usize = 300;
/// What the output of the script follows.
const OUTPUT: &str = "Output:\n";
/// What the program calls the states of an agent, and what the screens do.
const STATES: [(&str, &str); 4] = [("running", "running"), ("done", "done"), ("error", "failed"), ("canceled", "failed")];

/// What the program says of a run, in its log or in the result of its call.
#[derive(Debug, Default, PartialEq)]
struct Log {
    phases: Vec<String>,
    agents: Vec<Agent>,
    output: Option<String>,
}

#[derive(Debug, PartialEq)]
struct Agent {
    conversation: String,
    label: String,
    /// The number of its phase. The first one is 1.
    phase: Option<usize>,
    state: &'static str,
    result: Option<String>,
}

impl Log {
    fn read(text: &str) -> Self {
        let (told, output) = match text.strip_prefix(OUTPUT) {
            Some(output) => ("", Some(output)),
            None => text.split_once(&format!("\n{OUTPUT}")).map_or((text, None), |(told, output)| (told, Some(output))),
        };
        // A result says at its end where the log is.
        let output = output.map(|text| text.rsplit_once("\nLog: file://").filter(|(_, rest)| !rest.contains('\n')).map_or(text, |(text, _)| text));
        let mut log = Self { output: output.map(|text| text.trim_end().to_string()), ..Self::default() };
        let mut phase = None;
        for line in told.lines() {
            if let Some(title) = line.strip_prefix("- [phase] ") {
                let place = log.phases.iter().position(|known| known == title).unwrap_or(log.phases.len());
                if place == log.phases.len() {
                    log.phases.push(title.to_string());
                }
                phase = Some(place + 1);
            }
            log.agents.extend(agent(line, phase));
        }
        log
    }
}

/// An agent's line: `- [agent:TYPE] LABEL: STATE (CONVERSATION): RESULT`. The
/// label may be any words, and also have a colon and brackets.
fn agent(line: &str, phase: Option<usize>) -> Option<Agent> {
    let (_, told) = line.strip_prefix("- [agent:")?.split_once("] ")?;
    told.match_indices(": ").find_map(|(at, colon)| {
        let rest = &told[at + colon.len()..];
        let (state, rest) = STATES.iter().find_map(|(word, state)| Some((*state, rest.strip_prefix(word)?.strip_prefix(" (")?)))?;
        let (conversation, rest) = rest.split_once(')').filter(|(id, _)| conversations::is_id(id))?;
        let result = rest.strip_prefix(": ").map(|result| match serde_json::from_str(result) {
            Ok(Value::String(words)) => words,
            _ => result.to_string(),
        });
        Some(Agent { conversation: conversation.to_lowercase(), label: told[..at].to_string(), phase, state, result })
    })
}

/// The log of a background task, by the id of the task.
pub fn log_of(account: &Path, task: &str) -> Option<PathBuf> {
    let (conversation, name) = task.split_once('/').filter(|(conversation, _)| conversations::is_id(conversation))?;
    name.strip_prefix("task-").filter(|step| step.bytes().all(|byte| byte.is_ascii_digit()))?;
    Some(tasks(account, conversation).join(format!("{name}.log")))
}

fn tasks(account: &Path, conversation: &str) -> PathBuf {
    conversations::brain(account, conversation).join(".system_generated/tasks")
}

/// The conversations of the agents in all runs that a conversation started and
/// that have a log.
pub fn agents(account: &Path, conversation: &str) -> Vec<String> {
    let logs = std::fs::read_dir(tasks(account, conversation)).into_iter().flatten().flatten();
    let texts = logs.filter_map(|log| std::fs::read_to_string(log.path()).ok());
    texts.flat_map(|text| Log::read(&text).agents).map(|agent| agent.conversation).collect()
}

/// How far a run is.
#[derive(Clone, Copy)]
pub enum State<'a> {
    Running,
    /// Over, with this result of its call.
    Done(&'a str),
    Failed(&'a str),
    Stopped,
}

pub struct Run {
    pub call: String,
    account: PathBuf,
    what: Option<String>,
    /// None as long as it is not known, and for a run that was over at once.
    pub log: Option<PathBuf>,
    agents: HashMap<String, Reading>,
}

impl Run {
    pub fn new(account: &Path, call: &str, input: &Value) -> Self {
        let what = input["Description"].as_str().map(str::to_string);
        Self { call: call.to_string(), account: account.to_path_buf(), what, log: None, agents: HashMap::new() }
    }

    fn logged(&self) -> Option<String> {
        std::fs::read_to_string(self.log.as_ref()?).ok()
    }

    /// Whether this is the conversation of one of its agents.
    pub fn has(&self, conversation: &str) -> bool {
        self.logged().is_some_and(|text| Log::read(&text).agents.iter().any(|agent| agent.conversation == conversation))
    }

    /// The conversations of its agents that work now.
    pub fn at_work(&self) -> Vec<String> {
        let agents = self.logged().map(|text| Log::read(&text).agents).unwrap_or_default();
        agents.into_iter().filter(|agent| agent.state == "running").map(|agent| agent.conversation).collect()
    }

    /// What is known of it now. None when it did not run: the user refused it,
    /// or its script is wrong.
    pub fn told(&mut self, state: State) -> Option<reader::Run> {
        let mut log = self.logged().map(|text| Log::read(&text)).unwrap_or_default();
        let (name, result) = match state {
            State::Running => ("running", None),
            State::Done(said) => {
                if log.output.is_none() {
                    log = Some(Log::read(said)).filter(|said| self.log.is_none() || said.output.is_some()).unwrap_or(log);
                }
                ("done", Some(log.output.take().unwrap_or_default()))
            }
            State::Failed(why) => ("failed", Some(why.to_string())),
            State::Stopped => ("stopped", None),
        };
        if self.log.is_none() && !matches!(state, State::Done(_)) {
            return None;
        }
        let (mut usage, mut times) = (AgentUsage::default(), None);
        let cut = |text: &str| text.chars().take(SHOWN).collect::<String>();
        let agents: Vec<Value> = log.agents.iter().map(|agent| {
            let reading = self.agents.entry(agent.conversation.clone()).or_insert_with(|| Reading::new(&self.account, &agent.conversation));
            reading.new_steps();
            let used = reading.usage();
            usage.tokens += used.tokens;
            usage.calls += used.calls;
            if let Some((began, ended)) = reading.times() {
                let (first, last) = times.unwrap_or((began, ended));
                times = Some((began.min(first), ended.max(last)));
            }
            json!({
                "id": agent.conversation, "label": cut(&agent.label), "phase": agent.phase, "state": agent.state,
                "model": used.model, "startedAt": reading.times().map(|(began, _)| began),
                "seconds": used.seconds, "tokens": used.tokens, "calls": used.calls,
                "doing": reading.doing().filter(|_| agent.state == "running"),
                "result": agent.result.as_deref().map(cut),
            })
        }).collect();
        usage.seconds = times.map_or(0, |(began, ended)| (ended - began) / 1000);
        let phases: Vec<Value> = log.phases.iter().enumerate().map(|(place, title)| json!({"index": place + 1, "title": title})).collect();
        Some(reader::Run {
            call: self.call.clone(),
            what: self.what.clone(),
            state: name,
            result,
            workflow: json!({"phases": phases, "agents": agents}),
            usage,
        })
    }
}

/// The transcript of a conversation that is at work, read for what the program
/// does not say over ACP: where the log of a workflow is, which subagents a call
/// began, and that the conversation was compacted.
pub struct Watch {
    pub reading: Reading,
    /// The calls of the last answer that have no result yet, in order.
    waiting: VecDeque<(String, Value)>,
    /// The runs that no call was found for yet.
    begun: Vec<Begun>,
    /// The conversations of the subagents that each call began, in the order of
    /// the calls. None of a call that failed.
    subagents: Vec<Vec<String>>,
    compacted: bool,
}

/// What a call of `run_workflow` gave: the log of the task it became, or
/// everything when it was over soon.
pub struct Begun {
    input: Value,
    pub log: Option<PathBuf>,
    pub said: String,
}

impl Watch {
    pub fn new(reading: Reading) -> Self {
        Self { reading, waiting: VecDeque::new(), begun: Vec::new(), subagents: Vec::new(), compacted: false }
    }

    fn look(&mut self, account: &Path) {
        for step in self.reading.new_steps() {
            match step.kind() {
                Kind::Answer => {
                    let calls = step.calls(self.reading.is_shortened()).into_iter();
                    self.waiting = calls.map(|(_, name, input)| (name, input)).collect();
                }
                Kind::Result => {
                    let Some((name, input)) = self.waiting.pop_front() else { continue };
                    let said = step.result().2;
                    if name == calls::WORKFLOW {
                        let log = transcript::task(said).filter(|_| step.is("RUNNING")).and_then(|task| log_of(account, task));
                        self.begun.push(Begun { input, log, said: said.to_string() });
                    } else if !calls::started(&name, &input).is_empty() {
                        self.subagents.push(transcript::begun(said).into_iter().map(str::to_string).collect());
                    }
                }
                Kind::Summary => self.compacted = true,
                _ => {}
            }
        }
    }

    /// What the call with these arguments gave, once there is something. It is
    /// told once.
    pub fn begun(&mut self, account: &Path, input: &Value) -> Option<Begun> {
        self.look(account);
        let place = self.begun.iter().position(|begun| begun.input == *input)?;
        Some(self.begun.remove(place))
    }

    /// The conversations that the call at `place` began, of the `calls` that
    /// were to begin some. Nothing is written yet of the last ones, and calls
    /// from before the program ran may be written before the first.
    pub fn subagents(&mut self, account: &Path, place: usize, calls: usize) -> &[String] {
        self.look(account);
        let earlier = self.subagents.len().saturating_sub(calls);
        self.subagents.get(earlier + place).map_or(&[], Vec::as_slice)
    }

    /// Whether the conversation was compacted since the last time.
    pub fn compacted(&mut self, account: &Path) -> bool {
        self.look(account);
        std::mem::take(&mut self.compacted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "- [phase] Look\n- starting\n\
        - [agent:self] lions reader: done (094d504c-1d96-46fe-9ba8-fd0a5b3af24e): {\"animal\":\"cat\"}\n\
        - [agent:self] tigers reader: running (3f8441aa-113f-4f93-933b-d67a7b6e8a8b)\n\
        - [phase] Write\n\
        - [agent:self] KIWI write a summary: done (3260923b-08ef-4c46-a195-1fc9bb86dbd3): \"It is: done (x)\"\n\
        - [agent:self] Bad: one (x): error (ec152f53-6526-4747-ae8b-b0c9d03a53e7): agent \"ec152f53-6526-4747-ae8b-b0c9d03a53e7\": the agent ended without calling finish\n";

    fn brief(log: &Log) -> Vec<(&str, Option<usize>, &str, Option<&str>)> {
        log.agents.iter().map(|agent| (agent.label.as_str(), agent.phase, agent.state, agent.result.as_deref())).collect()
    }

    #[test]
    fn the_log_says_how_far_the_phases_and_the_agents_are() {
        let log = Log::read(LOG);
        assert_eq!(log.phases, ["Look", "Write"]);
        assert_eq!(brief(&log), [
            ("lions reader", Some(1), "done", Some("{\"animal\":\"cat\"}")),
            ("tigers reader", Some(1), "running", None),
            ("KIWI write a summary", Some(2), "done", Some("It is: done (x)")),
            ("Bad: one (x)", Some(2), "failed", Some("agent \"ec152f53-6526-4747-ae8b-b0c9d03a53e7\": the agent ended without calling finish")),
        ]);
        assert_eq!((log.agents[1].conversation.as_str(), &log.output), ("3f8441aa-113f-4f93-933b-d67a7b6e8a8b", &None));
    }

    #[test]
    fn the_output_of_the_script_is_told_in_the_log_and_in_the_result() {
        let output = |text: &str| Log::read(text).output;
        assert_eq!(output(&format!("{LOG}Output:\none\n\ntwo\n")).as_deref(), Some("one\n\ntwo"));
        assert_eq!(output("Output:\nonly this").as_deref(), Some("only this"));
        let result = "Duration: 3s\nWorkflow \"Quick one\" completed.\nLogs:\n- [phase] A\nOutput:\ndone\nLog: file:///tmp/task-2.log";
        assert_eq!((output(result).as_deref(), Log::read(result).phases), (Some("done"), vec!["A".to_string()]));
    }

    #[test]
    fn a_phase_that_comes_again_is_the_same_one() {
        let id = "094d504c-1d96-46fe-9ba8-fd0a5b3af24e";
        let log = Log::read(&format!("- [agent:self] first: running ({id})\n- [phase] A\n- [phase] B\n- [phase] A\n- [agent:self] last: running ({id})"));
        assert_eq!((log.phases.len(), log.agents[0].phase, log.agents[1].phase), (2, None, Some(1)));
    }

    #[test]
    fn a_task_of_another_form_has_no_log() {
        let id = "094d504c-1d96-46fe-9ba8-fd0a5b3af24e";
        assert!(log_of(Path::new("/a"), &format!("{id}/task-12")).unwrap().ends_with(format!("{id}/.system_generated/tasks/task-12.log")));
        for task in [format!("{id}/../x"), format!("{id}/task-1/../../x"), "../task-1".to_string(), id.to_string()] {
            assert_eq!(log_of(Path::new("/a"), &task), None, "{task}");
        }
    }
}

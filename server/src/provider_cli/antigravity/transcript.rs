//! The lines of a conversation's transcript. Each is one step: a message, an
//! answer of the model with its calls, or the result of one call.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;

use super::{calls, conversations::is_id};
use crate::provider_cli::reader::TokenTally;
use crate::provider_cli::records::{each_line, Place};

/// The transcript with the texts as they are, and the one that shortens the
/// long ones and has every argument of a call as JSON in a string.
const WHOLE: &str = "transcript_full.jsonl";
const SHORTENED: &str = "transcript.jsonl";

/// The transcript in the folder of a conversation.
pub fn of(brain: &Path) -> Option<PathBuf> {
    let logs = brain.join(".system_generated/logs");
    [WHOLE, SHORTENED].map(|name| logs.join(name)).into_iter().find(|transcript| transcript.is_file())
}

/// The folder of the conversation with this transcript.
pub fn brain_of(transcript: &Path) -> Option<&Path> {
    transcript.ancestors().nth(3)
}

/// The account and the id of the conversation with this transcript.
pub fn whose(transcript: &Path) -> Option<(&Path, String)> {
    let brain = brain_of(transcript)?;
    Some((brain.ancestors().nth(3)?, brain.file_name()?.to_str()?.to_lowercase()))
}

/// Every step of a transcript.
pub fn steps(transcript: &Path) -> Vec<Step> {
    steps_through(transcript).0
}

/// Every step of a transcript, and where the last one ends in the file.
pub fn steps_through(transcript: &Path) -> (Vec<Step>, u64) {
    let mut steps = Vec::new();
    let place = each_line(transcript, Place::default(), |_, line| steps.extend(Step::read(line)));
    (steps, place.byte)
}

/// Whether a step in it is known here. The transcript is the program's own
/// file, and a later release can write it in another form.
pub fn is_known(transcript: &Path) -> bool {
    let Ok(file) = File::open(transcript) else { return false };
    let mut lines = BufReader::new(file).lines().map_while(Result::ok);
    lines.any(|line| Step::read(&line).is_some_and(|step| step.kind() != Kind::Other))
}

/// What the program adds to the message for an agent of a workflow, which it
/// writes like a message of the user.
const OF_A_WORKFLOW: &str = "When you are done, call the finish tool with your result.";

/// Who began the conversation with this transcript: its first step is a message
/// of the user, or what another conversation gave its subagent to do.
pub fn begun_by(transcript: &Path) -> &'static str {
    let mut first = String::new();
    let read = File::open(transcript).and_then(|file| BufReader::new(file).read_line(&mut first));
    let Some(step) = read.ok().and_then(|_| Step::read(&first)) else { return "unknown" };
    match step.kind() {
        Kind::Message if step.own_words().trim_end().ends_with(OF_A_WORKFLOW) => "agent",
        Kind::Message => "person",
        Kind::Notice => "agent",
        _ => "unknown",
    }
}

/// Whether the arguments of the calls in it are JSON in strings.
pub fn is_shortened(transcript: &Path) -> bool {
    transcript.file_name().is_some_and(|name| name == SHORTENED)
}

pub struct Step(Value);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The user's message.
    Message,
    /// What the model thought, said and called.
    Answer,
    /// What one call of the answer before gave.
    Result,
    /// A message of the program to the model.
    Notice,
    /// The summary that took the place of the steps before.
    Summary,
    /// A request to the model failed. It may be tried again.
    Failure,
    Other,
}

/// What the program tells the model about its subagents and background tasks.
pub struct Notice<'a> {
    pub at: Option<String>,
    pub about: About<'a>,
}

pub enum About<'a> {
    /// This subagent has answered.
    Subagent(&'a str),
    /// This task is over, with this output.
    Task { id: &'a str, finished: bool, output: &'a str },
}

impl Step {
    pub fn read(line: &str) -> Option<Self> {
        serde_json::from_str::<Value>(line).ok().filter(|row| row["step_index"].is_i64()).map(Self)
    }

    /// Its number. Some numbers are missing, and none comes twice.
    pub fn index(&self) -> i64 {
        self.0["step_index"].as_i64().unwrap_or_default()
    }

    pub fn kind(&self) -> Kind {
        match (self.0["type"].as_str().unwrap_or_default(), self.0["source"].as_str().unwrap_or_default()) {
            ("USER_INPUT", _) => Kind::Message,
            ("PLANNER_RESPONSE", _) => Kind::Answer,
            ("SYSTEM_MESSAGE", _) => Kind::Notice,
            ("CHECKPOINT", _) => Kind::Summary,
            ("ERROR_MESSAGE", _) => Kind::Failure,
            // Older releases name the tool here.
            (_, "MODEL") => Kind::Result,
            _ => Kind::Other,
        }
    }

    /// When it began.
    pub fn at(&self) -> String {
        self.0["created_at"].as_str().and_then(stamp).unwrap_or_default()
    }

    pub fn field(&self, name: &str) -> &str {
        self.0[name].as_str().unwrap_or_default()
    }

    pub fn is(&self, status: &str) -> bool {
        self.0["status"] == status
    }

    /// The user's own words, without what the program adds to them.
    pub fn own_words(&self) -> &str {
        let content = self.field("content");
        let Some((_, words)) = content.split_once("<USER_REQUEST>") else { return content.trim() };
        words.rsplit_once("</USER_REQUEST>").map_or(words, |(words, _)| words).trim_matches('\n')
    }

    /// The type and the file of each image sent with a message.
    pub fn images(&self) -> Vec<(&str, PathBuf)> {
        let media = self.0["media"].as_array().into_iter().flatten();
        media
            .filter_map(|media| {
                let mime = media["mime_type"].as_str().filter(|mime| mime.starts_with("image/"))?;
                Some((mime, file_at(media["uri"].as_str()?)?))
            })
            .collect()
    }

    /// The calls of an answer: the id, the name and the arguments of each.
    pub fn calls(&self, shortened: bool) -> Vec<(String, String, Value)> {
        let calls = self.0["tool_calls"].as_array().into_iter().flatten().enumerate();
        calls
            .filter_map(|(place, call)| {
                let mut input = call["args"].clone();
                for value in input.as_object_mut().into_iter().flat_map(|input| input.values_mut()).filter(|_| shortened) {
                    if let Some(read) = value.as_str().and_then(|text| serde_json::from_str(text).ok()) {
                        *value = read;
                    }
                }
                Some((format!("step-{}-call-{place}", self.index()), call["name"].as_str()?.to_string(), input))
            })
            .collect()
    }

    pub fn tokens(&self) -> TokenTally {
        let count = |name: &str| self.0[name].as_i64().unwrap_or_default().max(0);
        let (input, cache_read, output) = (count("input_tokens"), count("cache_read_tokens"), count("output_tokens"));
        TokenTally { input, cache_read, output, total: input + cache_read + output, ..TokenTally::default() }
    }

    /// The model and the effort of an answer, which have one name together.
    pub fn model(&self) -> (&str, Option<&str>) {
        let model = self.field("model");
        match model.rsplit_once('-') {
            Some((model, effort @ ("minimal" | "low" | "medium" | "high" | "xhigh" | "max"))) => (model, Some(effort)),
            _ => (model, None),
        }
    }

    /// When the call of a result began, when it ended, and what it gave. What
    /// failed is told here in a sentence that the agent does not say.
    pub fn result(&self) -> (Option<String>, Option<String>, &str) {
        let mut text = self.field("content");
        let [began, ended] = ["Created At: ", "Completed At: "].map(|name| {
            let (time, rest) = text.strip_prefix(name)?.split_once('\n')?;
            text = rest;
            stamp(time)
        });
        (began, ended, ["Encountered error in step execution: ", "Error invalid tool call: "].iter().find_map(|told| text.strip_prefix(told)).unwrap_or(text))
    }

    /// Why a request to the model failed, in the words of the service.
    pub fn failure(&self) -> &str {
        let error = self.field("error");
        let said = error.split_once("Message: ").map(|(_, said)| said.split_once(", Status:").map_or(said, |(said, _)| said));
        said.or_else(|| error.strip_prefix("API error")?.split_once(": ").map(|(_, said)| said)).unwrap_or(error)
    }

    pub fn notices(&self) -> Vec<Notice<'_>> {
        self.field("content").split("[Message] timestamp=").skip(1).filter_map(notice).collect()
    }
}

fn notice(message: &str) -> Option<Notice<'_>> {
    let (at, rest) = message.split_once(" sender=")?;
    let (sender, rest) = rest.split_once(' ')?;
    let (_, text) = rest.split_once("content=")?;
    let text = text.rsplit_once("\n</SYSTEM_MESSAGE>").map_or(text, |(text, _)| text).trim_end();
    let about = match text.strip_prefix("Task id \"").and_then(|text| text.split_once('"')) {
        Some((id, rest)) => {
            let (how, output) = rest.split_once('\n').unwrap_or((rest, ""));
            let finished = how.contains("finished");
            // Anything else is said of a task that goes on.
            if !finished && !["cancel", "kill", "stopped", "failed", "terminated"].iter().any(|word| how.contains(word)) {
                return None;
            }
            About::Task { id, finished, output }
        }
        None if sender == "system" => About::Subagent(text.strip_prefix("Subagent ")?.split_whitespace().next()?),
        None => About::Subagent(sender),
    };
    if matches!(about, About::Subagent(id) if !is_id(id)) {
        return None;
    }
    Some(Notice { at: stamp(at), about })
}

/// The conversations a call began, from its result. The two tools that begin
/// some name them differently.
pub fn begun(result: &str) -> Vec<&str> {
    let named = result.match_indices("\"conversation").map(|(at, name)| &result[at + name.len()..]);
    let ids = named.filter_map(|rest| rest.strip_prefix("Id\":").or_else(|| rest.strip_prefix("_id\":"))?.split('"').nth(1));
    ids.filter(|id| is_id(id)).collect()
}

/// Why a background task failed, in the words of its tool.
pub fn why(output: &str) -> &str {
    let why = output.split_once("Encountered error in tool execution: ").map_or(output, |(_, why)| why);
    why.rsplit_once("\nLog: file://").map_or(why, |(why, _)| why).trim_end()
}

/// The background task a call became, from its result.
pub fn task(result: &str) -> Option<&str> {
    result.split_once("task id: ")?.1.split_whitespace().next()
}

/// The exit code in the output of a command.
pub fn exit_code(output: &str) -> Option<i64> {
    let (_, rest) = output.split_once("exited with code ")?;
    rest[..rest.find(|letter: char| !letter.is_ascii_digit() && letter != '-').unwrap_or(rest.len())].parse().ok()
}

/// What the agent calls a call over ACP: its kind, its title and the files it
/// works on.
pub fn shown(name: &str, input: &Value) -> (&'static str, String, Option<String>) {
    let call = calls::call(name, input.clone());
    let path = call.input["file_path"].as_str().filter(|_| call.name != crate::provider_cli::tools::READ);
    if let Some(path) = path {
        let file = Path::new(path).file_name().unwrap_or_default().to_string_lossy();
        return ("edit", format!("File {file}"), Some(path.to_string()));
    }
    match (name, input["CommandLine"].as_str(), input["ToolName"].as_str()) {
        (calls::COMMAND, Some(command), _) => ("execute", command.to_string(), None),
        (calls::TO_MCP, _, Some(tool)) => ("execute", format!("{}{tool}", calls::MCP_TITLE), None),
        _ => ("other", format!("Run {name}"), None),
    }
}

/// A `file://` address as a path.
pub fn file_at(uri: &str) -> Option<PathBuf> {
    reqwest::Url::parse(uri).ok()?.to_file_path().ok()
}

/// A time as the events of a chat have it.
pub fn stamp(time: &str) -> Option<String> {
    let time = DateTime::parse_from_rfc3339(time.trim()).ok()?;
    Some(time.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis, true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn step(kind: &str, source: &str, content: &str) -> Step {
        Step(json!({"step_index": 1, "type": kind, "source": source, "content": content}))
    }

    #[test]
    fn a_message_is_only_what_the_user_wrote() {
        let content = "<USER_REQUEST>\nKeep </USER_REQUEST> in\nthe file\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: now.\n</ADDITIONAL_METADATA>";
        assert_eq!(step("USER_INPUT", "USER_EXPLICIT", content).own_words(), "Keep </USER_REQUEST> in\nthe file");
        assert_eq!(step("USER_INPUT", "USER_EXPLICIT", " Hello\n").own_words(), "Hello");
    }

    #[test]
    fn a_result_says_when_its_call_ran() {
        let result = step("GENERIC", "MODEL", "Created At: 2026-12-27T19:52:04+05:00\nCompleted At: 2026-12-27T19:52:09+05:00\nCommand exited with code 2.\n\nCommand output:\none");
        assert_eq!(result.kind(), Kind::Result);
        let (began, ended, text) = result.result();
        assert_eq!((began.as_deref(), ended.as_deref()), (Some("2026-12-27T14:52:04.000Z"), Some("2026-12-27T14:52:09.000Z")));
        assert_eq!(exit_code(text), Some(2));
        let running = step("GENERIC", "MODEL", "Created At: 2026-12-27T19:52:04+05:00\nTool is running as a background task with task id: 021d4552-5f27-47d7-b449-6291bb6853f4/task-10\nTask Description: sleep 6");
        let failed = step("GENERIC", "MODEL", "Created At: 2026-12-27T19:52:04+05:00\nCompleted At: 2026-12-27T19:52:04+05:00\nEncountered error in step execution: no such file");
        assert_eq!(failed.result().2, "no such file");
        assert_eq!((running.result().1, task(running.result().2)), (None, Some("021d4552-5f27-47d7-b449-6291bb6853f4/task-10")));
    }

    #[test]
    fn the_arguments_of_a_call_are_the_same_in_both_transcripts() {
        let call = |args: Value| Step(json!({"step_index": 4, "tool_calls": [{"name": "run_command", "args": args}]}));
        let input = json!({"CommandLine": "true", "IsDaemon": true, "WaitMsBeforeAsync": 500});
        let same = [("step-4-call-0".to_string(), "run_command".to_string(), input.clone())];
        assert_eq!(call(input).calls(false), same);
        assert_eq!(call(json!({"CommandLine": "\"true\"", "IsDaemon": "true", "WaitMsBeforeAsync": "500"})).calls(true), same);
        // A text that was cut off is no JSON any more.
        assert_eq!(call(json!({"CommandLine": "\"ec"})).calls(true)[0].2["CommandLine"], "\"ec");
    }

    #[test]
    fn a_notice_is_about_a_subagent_or_a_task() {
        let child = "5972f633-5bbb-4f47-a683-b09cdcc92e27";
        let told = |sender: &str, text: &str| step("SYSTEM_MESSAGE", "SYSTEM", &format!("Not the user.\n\n<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-27T14:52:06Z sender={sender} priority=MESSAGE_PRIORITY_HIGH content={text}\n</SYSTEM_MESSAGE>"));
        let about = |step: &Step| step.notices().into_iter().map(|notice| match notice.about {
            About::Subagent(id) => format!("subagent {id}"),
            About::Task { id, finished, output } => format!("task {id} {finished} {output}"),
        }).collect::<Vec<_>>();
        assert_eq!(about(&told(child, "kiwi")), [format!("subagent {child}")]);
        assert_eq!(about(&told("system", &format!("Subagent {child} has gone idle. This was its answer: kiwi"))), [format!("subagent {child}")]);
        assert_eq!(about(&told("x/task-10", "Task id \"x/task-10\" finished with result:\nDuration: 6s\nCommand exited with code 0.")), ["task x/task-10 true Duration: 6s\nCommand exited with code 0."]);
        assert!(about(&told("x/task-10", "Task id \"x/task-10\" printed something:\nready")).is_empty());
        assert!(about(&told("system", "The clock is late.")).is_empty());
    }

    #[test]
    fn a_result_names_the_conversations_that_a_call_began() {
        let (one, two) = ("5972f633-5bbb-4f47-a683-b09cdcc92e27", "021d4552-5f27-47d7-b449-6291bb6853f4");
        assert_eq!(begun(&format!("Created the following subagents:\n[{{\"conversationId\": \"{one}\"}}, {{\"conversationId\":\"{two}\"}}]")), [one, two]);
        assert_eq!(begun(&format!("{{\"status\":\"added\",\"name\":\"kiwi\",\"conversation_id\":\"{one}\"}}")), [one]);
        assert!(begun("{\"conversationId\": \"../..\", \"conversations\": \"none\"}").is_empty());
    }

    #[test]
    fn the_effort_is_the_end_of_the_models_name() {
        let model = |name: &str| Step(json!({"model": name})).model().1.map(str::to_string);
        assert_eq!(Step(json!({"model": "gemini-4-neon-high"})).model(), ("gemini-4-neon", Some("high")));
        assert_eq!([model("gemini-4-neon"), model("gemini-helium"), model("")], [None, None, None]);
    }

    #[test]
    fn a_failure_is_told_in_the_words_of_the_service() {
        let failure = |error: &str| Step(json!({"error": error})).failure().to_string();
        assert_eq!(failure("API error (attempt 3): Error 429, Message: You have exhausted your quota on this model., Status: RESOURCE_EXHAUSTED, Details: []"), "You have exhausted your quota on this model.");
        assert_eq!(failure("API error (attempt 1): connection reset"), "connection reset");
        assert_eq!(failure("Something else"), "Something else");
    }
}

//! Transcripts for the tests: some that the real agent wrote, and a way to
//! write others with its kinds of steps.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::conversations;

/// Writes a file, runs a command and keeps a checklist.
pub const WORK: &str = "e90c4ce1-3eda-4a13-960a-bfe1cb156b4c";
/// Starts the subagent [`CHILD`] and waits for its answer.
pub const PARENT: &str = "021d4552-5f27-47d7-b449-6291bb6853f4";
pub const CHILD: &str = "5972f633-5bbb-4f47-a683-b09cdcc92e27";

macro_rules! recorded {
    ($id:literal) => {
        include_str!(concat!("../../../tests/fixtures/agy-records/", $id, ".jsonl"))
    };
}

/// An account with the recorded conversations.
pub fn account() -> tempfile::TempDir {
    let account = tempfile::tempdir().unwrap();
    for (id, lines) in [
        (WORK, recorded!("e90c4ce1-3eda-4a13-960a-bfe1cb156b4c")),
        (PARENT, recorded!("021d4552-5f27-47d7-b449-6291bb6853f4")),
        (CHILD, recorded!("5972f633-5bbb-4f47-a683-b09cdcc92e27")),
    ] {
        keep(account.path(), id, lines);
    }
    let subagents = conversations::brain(account.path(), PARENT).join(".system_generated/subagents");
    std::fs::create_dir_all(&subagents).unwrap();
    std::fs::write(subagents.join(format!("{CHILD}.json")), json!({"conversationId": CHILD}).to_string()).unwrap();
    account
}

/// Write the transcript of a conversation.
pub fn keep(account: &Path, id: &str, lines: &str) -> PathBuf {
    let logs = conversations::brain(account, id).join(".system_generated/logs");
    std::fs::create_dir_all(&logs).unwrap();
    let transcript = logs.join("transcript_full.jsonl");
    std::fs::write(&transcript, lines).unwrap();
    transcript
}

/// Write these lines after those that a transcript has.
pub fn add(transcript: &Path, lines: &str) {
    let written = std::fs::read_to_string(transcript).unwrap();
    std::fs::write(transcript, written + lines).unwrap();
}

/// The log of a workflow with one agent, [`CHILD`]: before the agent begins,
/// while it is at work, and at the end.
pub const LOG: [&str; 3] = [
    "- [phase] Look\n",
    "- [phase] Look\n- [agent:self] lions: running (5972f633-5bbb-4f47-a683-b09cdcc92e27)\n",
    "- [phase] Look\n- [agent:self] lions: done (5972f633-5bbb-4f47-a683-b09cdcc92e27): \"cat\"\nOutput:\nall cats\n",
];

/// Write the log of the task that a call of the conversation became.
pub fn keep_log(account: &Path, id: &str, step: usize, text: &str) {
    let tasks = conversations::brain(account, id).join(".system_generated/tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    std::fs::write(tasks.join(format!("task-{step}.log")), text).unwrap();
}

/// The transcript of an agent of a workflow, which has done its work.
pub fn keep_agent(account: &Path, id: &str) -> PathBuf {
    keep(account, id, &lines(&[
        asks("Which animal? When you are done, call the finish tool with your result."),
        answers("", &[("run_command", json!({"CommandLine": "ls", "toolSummary": "Reading about lions"}))]),
        result("DONE", "Completed At: 2026-12-27T19:00:31+05:00\nCommand exited with code 0.\n\nCommand output:\na"),
        answers("", &[("finish", json!({"result": "cat"}))]),
    ]))
}

/// An answer that runs a workflow.
pub fn workflow(what: &str) -> Value {
    answers("", &[("run_workflow", json!({"Description": what, "Script": "agent('x')", "WaitMsBeforeAsync": 500}))])
}

/// These steps as the lines of a transcript, one second apart.
pub fn lines(steps: &[Value]) -> String {
    let line = |(index, step): (usize, &Value)| {
        let mut line = json!({"step_index": index, "status": "DONE", "created_at": format!("2026-12-27T14:00:{index:02}Z")});
        line.as_object_mut().unwrap().extend(step.as_object().unwrap().clone());
        format!("{line}\n")
    };
    steps.iter().enumerate().map(line).collect()
}

pub fn asks(words: &str) -> Value {
    json!({"source": "USER_EXPLICIT", "type": "USER_INPUT", "content": format!("<USER_REQUEST>\n{words}\n</USER_REQUEST>")})
}

/// An answer in words, or one that calls these tools.
pub fn answers(words: &str, calls: &[(&str, Value)]) -> Value {
    let calls: Vec<Value> = calls.iter().map(|(name, input)| json!({"name": name, "args": input})).collect();
    json!({
        "source": "MODEL", "type": "PLANNER_RESPONSE", "model": "gemini-4-neon-high", "content": words, "tool_calls": calls,
        "input_tokens": 90, "cache_read_tokens": 0, "output_tokens": 10,
    })
}

pub fn result(status: &str, text: &str) -> Value {
    json!({"source": "MODEL", "type": "GENERIC", "status": status, "content": format!("Created At: 2026-12-27T19:00:30+05:00\n{text}")})
}

/// What the agent is told by a task or by a subagent.
pub fn tells(sender: &str, text: &str) -> Value {
    json!({"source": "SYSTEM", "type": "SYSTEM_MESSAGE", "content": format!(
        "<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-27T14:00:40Z sender={sender} priority=MESSAGE_PRIORITY_HIGH content={text}\n</SYSTEM_MESSAGE>"
    )})
}

pub fn fails(error: &str) -> Value {
    json!({"source": "SYSTEM", "type": "ERROR_MESSAGE", "error": error})
}

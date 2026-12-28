use std::collections::HashMap;

use super::super::recorded::{account, answers, asks, fails, keep, lines, result, tells, CHILD, PARENT, WORK};
use super::*;

const CHAT: &str = "00000000-0000-4000-8000-000000000001";

fn told(record: &Path) -> Vec<Value> {
    Replay::new(record, "/work".into()).read(&transcript::steps(record))
}

fn told_of(steps: &[Value]) -> Vec<String> {
    let account = tempfile::tempdir().unwrap();
    brief(&told(&keep(account.path(), CHAT, &lines(steps))))
}

/// The events in a few words each. The size of the context is left out.
fn brief(events: &[Value]) -> Vec<String> {
    let (mut roles, mut names) = (HashMap::new(), HashMap::new());
    events.iter().filter_map(|event| {
        let text = |field: &str| event[field].as_str().unwrap_or_default().to_string();
        let under = if event["parentToolCallId"].is_string() { "subagent " } else { "" };
        Some(match event["type"].as_str().unwrap() {
            "message.started" => {
                roles.insert(text("messageId"), format!("{under}{}", text("role")));
                return None;
            }
            "text.delta" => format!("{}: {}", roles[&text("messageId")], text("text")),
            "message.completed" if event["stopReason"].is_string() => format!("stops: {}", text("stopReason")),
            "message.completed" | "context" => return None,
            "thinking.delta" => format!("thinks: {}", text("text")),
            "tool.started" => {
                names.insert(text("toolCallId"), text("name"));
                format!("{under}{} begins", text("name"))
            }
            "tool.completed" => format!("{} {}: {}", names[&text("toolCallId")], if event["ok"] == true { "is done" } else { "failed" }, text("output")),
            "todo" => format!("todo: {}", event["items"].as_array().unwrap().iter().map(|item| item["status"].as_str().unwrap()).collect::<Vec<_>>().join(", ")),
            "agent.started" => format!("{} starts: {}", text("kind"), text("what")),
            "agent.finished" => format!("{}: {}, {} s, {} tokens, {} calls", text("state"), text("result"), event["seconds"], event["tokens"], event["calls"]),
            "cost" => format!("{} tokens", event["cost"]["total"]),
            "provider.message" => format!("{}: {}", text("severity"), event["signal"]["detail"].as_str().unwrap()),
            "note" => format!("note: {}", text("kind")),
            "plan.proposed" => format!("plan: {}", text("markdown")),
            "plan.resolved" => format!("plan {}: {}", text("status"), text("feedback")),
            other => other.to_string(),
        })
    }).collect()
}

#[test]
fn a_recorded_chat_has_its_words_calls_checklist_and_tokens() {
    let account = account();
    let events = told(&transcript::of(&conversations::brain(account.path(), WORK)).unwrap());
    assert_eq!(brief(&events), [
        "user: Keep a two-item todo list while you work: 1) write the word hi to hello.txt 2) run the shell command: cat hello.txt . Then reply with exactly: done",
        "todo: in_progress, pending",
        "Write begins",
        "Write is done: Created file.",
        "todo: completed, in_progress",
        "Bash begins",
        "Bash is done: hi",
        "todo: completed, completed",
        "assistant: done",
        "stops: end_turn",
        "48015 tokens",
    ]);
    let ran = events.iter().find(|event| event["name"] == "Bash").unwrap();
    assert_eq!((ran["input"]["command"].as_str(), ran["at"].as_str()), (Some("cat hello.txt"), Some("2026-12-27T14:51:20.000Z")), "a call began when it ran, not when it was asked for");
    let own = ["providerEvent", "sessionId", "seq", "acp"];
    assert!(events.iter().all(|event| event["at"].is_string() && own.iter().all(|field| event.get(field).is_none())));
}

#[test]
fn a_subagent_shows_its_work_and_what_it_used() {
    let account = account();
    let events = told(&transcript::of(&conversations::brain(account.path(), PARENT)).unwrap());
    assert_eq!(brief(&events), [
        "user: Start exactly one subagent whose task is to reply with the word kiwi, wait for it, then tell me its answer.",
        "Agent begins",
        "subagent starts: Kiwi Responder",
        "Agent is done: ",
        "subagent SendMessage begins",
        &format!("SendMessage is done: Message sent to \"{PARENT}\"."),
        "subagent assistant: kiwi",
        "assistant: Started the subagent and waiting for its reply.",
        "assistant: The subagent replied: `kiwi`",
        "done: kiwi, 2 s, 22949 tokens, 1 calls",
        "22949 tokens",
        "stops: end_turn",
        "stops: end_turn",
        "60826 tokens",
    ]);
    assert!(events.iter().any(|event| event["toolCallId"].as_str().is_some_and(|id| id.starts_with(CHILD))));
}

/// Over ACP the agent says that a subagent began, and nothing of what it did.
#[test]
fn the_record_says_what_a_subagent_did() {
    let account = account();
    let record = transcript::of(&conversations::brain(account.path(), PARENT)).unwrap();
    let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    let did = |begun: &[&str], calls: &[&str]| {
        let did = subagents(&record, &ids(begun), &ids(calls));
        did.into_iter().map(|(call, report)| (call, report.answer, report.usage.seconds, report.usage.tokens, report.usage.calls)).collect::<Vec<_>>()
    };
    let kiwi = [("call_2".to_string(), "kiwi".to_string(), 2, 22949, 1)];
    assert_eq!(did(&["call_2"], &["call_2"]), kiwi);
    assert_eq!(did(&["call_1", "call_2"], &["call_2"]), kiwi, "the last one is the last one of the transcript");
    assert_eq!(did(&["call_1", "call_2"], &["call_1"]), [], "a call that the transcript does not have");
    assert_eq!(did(&["call_2"], &["call_3"]), []);
}

#[test]
fn a_running_chat_says_what_its_subagent_did_when_the_turn_ends() {
    let account = account();
    let mut chat = AcpNormalizer::new("/work".into());
    chat.on_account(account.path().to_path_buf());
    let mut told = Vec::new();
    for (kind, status) in [("tool_call", "in_progress"), ("tool_call_update", "completed")] {
        let input = json!({"Role": "Kiwi Responder", "TypeName": "self", "Prompt": "Reply with the word kiwi"});
        let update = json!({"sessionUpdate": kind, "toolCallId": "call_1", "name": "invoke_subagent", "status": status, "rawInput": input});
        told.extend(chat.update("", ABOUT.id, &json!({"sessionId": PARENT, "update": update})));
    }
    told.extend(chat.finish_turn_with("", ABOUT.id, &json!({"stopReason": "end_turn"}), None));
    let told: Vec<Value> = told.into_iter().map(|event| serde_json::to_value(event).unwrap()).collect();
    let last = |kind: &str| told.iter().rev().find(|event| event["type"] == kind).unwrap();
    let finished = last("agent.finished");
    assert_eq!((&finished["result"], &finished["tokens"], &finished["calls"], &finished["seconds"]), (&json!("kiwi"), &json!(22949), &json!(1), &json!(2)));
    assert!(finished["model"].as_str().is_some_and(|model| model.starts_with("gemini-")), "{finished}");
    assert_eq!(last("cost")["cost"]["delegated"], 22949);
}

#[test]
fn a_command_in_the_background_is_over_when_the_agent_is_told_so() {
    let task = format!("{CHAT}/task-2");
    let told = told_of(&[
        asks("Build it"),
        answers("", &[("run_command", json!({"CommandLine": "make"}))]),
        result("RUNNING", &format!("Tool is running as a background task with task id: {task}\nTask Description: make")),
        answers("It is building.", &[]),
        tells(&task, &format!("Task id \"{task}\" finished with result:\nDuration: 6s\nCommand exited with code 2.\n\nCommand output:\nbroke")),
        answers("It broke.", &[]),
    ]);
    assert_eq!(told, [
        "user: Build it", "Bash begins", "assistant: It is building.", "Bash failed: broke",
        "assistant: It broke.", "stops: end_turn", "300 tokens",
    ], "one turn, which goes on until the command has ended");
}

#[test]
fn a_canceled_turn_ends_and_the_next_one_is_its_own() {
    let told = told_of(&[
        asks("Wait"),
        answers("", &[("run_command", json!({"CommandLine": "sleep 60"}))]),
        result("CANCELED", ""),
        asks("Hello"),
        answers("Hi.", &[]),
    ]);
    assert_eq!(told, [
        "user: Wait", "Bash begins", "Bash failed: ", "stops: cancelled", "100 tokens",
        "user: Hello", "assistant: Hi.", "stops: end_turn", "200 tokens",
    ], "the tokens are those of the chat so far");
}

#[test]
fn only_a_request_that_failed_for_good_is_an_error() {
    let overloaded = "API error (attempt 1): Error 503, Message: The model is overloaded., Status: UNAVAILABLE, Details: []";
    assert_eq!(told_of(&[asks("One"), fails(overloaded), answers("Yes.", &[])]), ["user: One", "assistant: Yes.", "stops: end_turn", "100 tokens"]);
    let gave_up = told_of(&[asks("One"), fails(overloaded), fails(overloaded), asks("Two")]);
    assert_eq!(gave_up.iter().filter(|told| told.contains("The model is overloaded.")).count(), 1, "{gave_up:?}");
    assert_eq!(gave_up.last().unwrap(), "user: Two");
}

#[test]
fn a_summary_says_that_the_chat_was_compacted() {
    let summary = json!({"source": "SYSTEM", "type": "CHECKPOINT", "content": "What was said so far."});
    assert_eq!(told_of(&[asks("On"), summary, answers("Yes.", &[])]), ["user: On", "note: compacted", "assistant: Yes.", "stops: end_turn", "100 tokens"]);
}

#[test]
fn a_plan_is_answered_by_the_next_message() {
    let proposed = |answer: &str| {
        let plan = json!({"Path": format!("/home/user/.gemini/antigravity-cli/brain/{CHAT}/implementation_plan.md"), "Content": "Paint the shed.", "Overwrite": true, "ArtifactMetadata": {"RequestFeedback": true}});
        let told = told_of(&[
            asks("Plan it"), answers("", &[("write_file", plan)]), result("DONE", "Completed At: 2026-12-27T19:00:31+05:00\nCreated file."),
            answers("Is that right?", &[]), asks(answer),
        ]);
        told.into_iter().filter(|told| told.starts_with("plan")).collect::<Vec<_>>()
    };
    assert_eq!(proposed("Proceed"), ["plan: Paint the shed.", "plan approved: "]);
    assert_eq!(proposed("In blue"), ["plan: Paint the shed.", "plan changes_requested: In blue"]);
}

#[test]
fn steps_read_as_they_are_written_say_the_same() {
    let account = account();
    let timeless = |events: Vec<Value>| events.into_iter().map(|mut event| {
        event["at"].take();
        event
    }).collect::<Vec<_>>();
    // The subagent's own steps are read when they are there: its parent's chat
    // has them at another place then.
    let record = transcript::of(&conversations::brain(account.path(), WORK)).unwrap();
    let steps = transcript::steps(&record);
    let whole = timeless(told(&record));
    for split in 1..steps.len() {
        let mut replay = Replay::new(&record, "/work".into());
        let mut events = replay.read(&steps[..split]);
        events.extend(replay.read_new(&steps[split..]));
        assert_eq!(timeless(events), whole, "split before step {split}");
    }
}

#[test]
fn a_turn_that_nothing_goes_on_with_is_over() {
    let account = tempfile::tempdir().unwrap();
    let record = keep(account.path(), CHAT, &lines(&[asks("Wait"), answers("", &[("run_command", json!({"CommandLine": "sleep 60"}))])]));
    let mut replay = Replay::new(&record, "/work".into());
    replay.read(&transcript::steps(&record));
    assert!(replay.close_if_over().is_empty(), "it was written just now");
    std::fs::File::options().write(true).open(&record).unwrap().set_modified(std::time::SystemTime::now() - 2 * terminal::GIVES_UP_AFTER).unwrap();
    assert!(!replay.close_if_over().is_empty());
    assert!(replay.close_if_over().is_empty(), "once");
}

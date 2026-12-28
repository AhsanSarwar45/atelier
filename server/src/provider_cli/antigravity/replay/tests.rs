use std::collections::HashMap;

use super::super::conversations;
use super::super::recorded::{account, add, answers, asks, fails, keep, keep_agent, keep_log, lines, result, tells, workflow, CHILD, LOG, PARENT, WORK};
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
            "tool.completed" => format!("{} {}: {}", names.get(&text("toolCallId")).map_or("the call", String::as_str), if event["ok"] == true { "is done" } else { "failed" }, text("output")),
            "todo" => format!("todo: {}", event["items"].as_array().unwrap().iter().map(|item| item["status"].as_str().unwrap()).collect::<Vec<_>>().join(", ")),
            "agent.started" => format!("{} starts: {}", text("kind"), text("what")),
            "agent.progress" => format!("agents: {}", event["workflow"]["agents"].as_array().unwrap().iter().map(|agent| agent["state"].as_str().unwrap()).collect::<Vec<_>>().join(", ")),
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
        let did = subagents(&record, 0, &ids(begun), &ids(calls));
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
    let record = transcript::of(&conversations::brain(account.path(), PARENT)).unwrap();
    let written = std::fs::read(&record).unwrap();
    std::fs::write(&record, "").unwrap();
    let mut chat = AcpNormalizer::new("/work".into());
    chat.on_account(account.path().to_path_buf());
    chat.in_chat(ABOUT.id, PARENT);
    std::fs::write(&record, written).unwrap();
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
fn only_the_next_message_answers_a_plan() {
    let plan = json!({"Path": format!("/home/user/.gemini/antigravity-cli/brain/{CHAT}/implementation_plan.md"), "Content": "Paint the shed.", "Overwrite": true, "ArtifactMetadata": {"RequestFeedback": true}});
    let told = told_of(&[
        asks("Plan it"), answers("", &[("write_file", plan)]), result("DONE", "Created file."), answers("Is that right?", &[]),
        asks("Proceed"), answers("Painted.", &[]), asks("And the door"), answers("Painted too.", &[]),
    ]);
    assert_eq!(told.iter().filter(|told| told.starts_with("plan")).collect::<Vec<_>>(), ["plan: Paint the shed.", "plan approved: "]);
}

/// The last run that the events tell of.
fn run_in(events: &[Value]) -> &Value {
    &events.iter().rfind(|event| !event["workflow"].is_null()).unwrap()["workflow"]
}

#[test]
fn a_workflow_goes_on_in_the_background_with_its_agents() {
    let account = tempfile::tempdir().unwrap();
    let task = format!("{CHAT}/task-2");
    let mut steps = vec![
        asks("Look at the animals"), workflow("Look at animals"),
        result("RUNNING", &format!("Tool is running as a background task with task id: {task}")), answers("It runs.", &[]),
    ];
    let record = keep(account.path(), CHAT, &lines(&steps));
    keep_agent(account.path(), CHILD);
    let [_, running, done] = LOG;
    keep_log(account.path(), CHAT, 2, running);
    let mut replay = Replay::new(&record, "/work".into());
    let first = replay.read(&transcript::steps(&record));
    assert_eq!(brief(&first), ["user: Look at the animals", "Workflow begins", "assistant: It runs.", "run starts: Look at animals", "agents: running"]);
    assert_eq!(run_in(&first), &json!({"phases": [{"index": 1, "title": "Look"}], "agents": [{
        "id": CHILD, "label": "lions", "phase": 1, "state": "running", "model": "gemini-4-neon", "startedAt": 1798380000000_i64,
        "seconds": 3, "tokens": 200, "calls": 1, "doing": "Reading about lions", "result": null,
    }]}));
    assert!(replay.read_new(&[]).is_empty(), "nothing is new");

    keep_log(account.path(), CHAT, 2, done);
    steps.extend([tells(&task, &format!("Task id \"{task}\" finished with result:\nDuration: 6s\n{done}\nLog: file:///log")), answers("Cats.", &[])]);
    let last = replay.read_new(&transcript::steps(&keep(account.path(), CHAT, &lines(&steps)))[4..]);
    assert_eq!(brief(&last), [
        "the call is done: all cats", "done: all cats, 3 s, 200 tokens, 1 calls", "200 tokens",
        "assistant: Cats.", "stops: end_turn", "500 tokens",
    ]);
    let agent = &run_in(&last)["agents"][0];
    assert_eq!((&agent["state"], &agent["result"], &agent["doing"]), (&json!("done"), &json!("cat"), &Value::Null));
}

#[test]
fn a_workflow_that_is_over_soon_or_does_not_start() {
    let ran = told_of(&[asks("Quick"), workflow("Quick one"), result("DONE", "Workflow \"Quick one\" completed.\nOutput:\ndone"), answers("Yes.", &[])]);
    assert_eq!(ran, ["user: Quick", "Workflow begins", "Workflow is done: done", "run starts: Quick one", "done: done, 0 s, 0 tokens, 0 calls", "assistant: Yes.", "stops: end_turn", "200 tokens"]);
    let wrong = told_of(&[asks("Bad"), workflow("Bad one"), result("ERROR", "Encountered error in step execution: line 3: no"), answers("No.", &[])]);
    assert_eq!(wrong, ["user: Bad", "Workflow begins", "Workflow failed: line 3: no", "assistant: No.", "stops: end_turn", "200 tokens"], "there was no run");
}

#[test]
fn a_workflow_in_the_background_fails_with_the_reason() {
    let account = tempfile::tempdir().unwrap();
    let task = format!("{CHAT}/task-2");
    keep_agent(account.path(), CHILD);
    keep_log(account.path(), CHAT, 2, LOG[1]);
    let record = keep(account.path(), CHAT, &lines(&[
        asks("Go"), workflow("Late"), result("RUNNING", &format!("Tool is running as a background task with task id: {task}")), answers("It runs.", &[]),
        tells(&task, &format!("Task id \"{task}\" failed with result:\nEncountered error in tool execution: line 4: late\nLog: file:///log")), answers("No.", &[]),
    ]));
    let told = brief(&told(&record));
    assert_eq!(told[3..], ["Workflow failed: line 4: late", "run starts: Late", "failed: line 4: late, 3 s, 200 tokens, 1 calls", "200 tokens", "assistant: No.", "stops: end_turn", "500 tokens"]);
}

/// Nobody is told that a worker of a swarm has answered.
#[test]
fn a_worker_of_a_swarm_ends_the_turn_with_its_answer() {
    let account = tempfile::tempdir().unwrap();
    let record = keep(account.path(), CHAT, &lines(&[
        asks("Swarm it"), answers("", &[("swarm", json!({"action": "add", "name": "kiwi", "brief": "Reply with kiwi"}))]),
        result("DONE", &json!({"status": "added", "workers": [{"name": "kiwi", "conversation_id": CHILD}]}).to_string()), answers("It works.", &[]),
    ]));
    let work = [tells("chat", "Reply with kiwi"), answers("", &[("run_command", json!({"CommandLine": "ls"}))]), result("DONE", "Command exited with code 0.\n\nCommand output:\na"), answers("kiwi", &[])];
    keep(account.path(), CHILD, &lines(&work[..2]));
    let mut replay = Replay::new(&record, "/work".into());
    let first = replay.read(&transcript::steps(&record));
    assert_eq!(brief(&first), ["user: Swarm it", "Agent begins", "subagent starts: kiwi", "Agent is done: ", "subagent Bash begins", "assistant: It works."]);
    keep(account.path(), CHILD, &lines(&work));
    let last = replay.read_new(&[]);
    let ends: Vec<_> = last.iter().filter(|event| ["agent.finished", "message.completed"].contains(&event["type"].as_str().unwrap())).collect();
    assert_eq!((&ends[0]["result"], &ends[0]["at"]), (&json!("kiwi"), &json!("2026-12-27T14:00:03.000Z")), "{last:?}");
}

/// The chat of an agent at work, and what the reader of it is told.
struct Live {
    account: tempfile::TempDir,
    chat: AcpNormalizer,
}

impl Live {
    fn new() -> Self {
        let account = tempfile::tempdir().unwrap();
        let mut chat = AcpNormalizer::new("/work".into());
        chat.on_account(account.path().to_path_buf());
        chat.in_chat(ABOUT.id, CHAT);
        Self { account, chat }
    }

    fn hears(&mut self, update: Value) -> Vec<Value> {
        let told = self.chat.update("", ABOUT.id, &json!({"sessionId": CHAT, "update": update}));
        told.into_iter().map(|event| serde_json::to_value(event).unwrap()).filter(|event| event["type"] != "session.state").collect()
    }

    fn call(&mut self, kind: &str, id: &str, name: &str, status: &str, input: Value) -> Vec<Value> {
        self.hears(json!({"sessionUpdate": kind, "toolCallId": id, "name": name, "status": status, "rawInput": input}))
    }

    fn ends(&mut self) -> Vec<Value> {
        let answer = json!({"stopReason": "end_turn"});
        let failure = self.chat.turn_failure(ABOUT.id, &answer);
        let ended = self.chat.finish_turn_with("", ABOUT.id, &answer, failure);
        ended.into_iter().map(|event| serde_json::to_value(event).unwrap()).collect()
    }
}

fn parent_of(events: &[Value], call: &str) -> Value {
    events.iter().find(|event| event["type"] == "tool.started" && event["toolCallId"] == call).unwrap()["parentToolCallId"].clone()
}

#[test]
fn a_running_workflow_says_how_far_it_is() {
    let mut live = Live::new();
    let input = workflow("Look at animals")["tool_calls"][0]["args"].clone();
    assert_eq!(runs(&live.call("tool_call", "call_1", "run_workflow", "in_progress", input.clone())), [""; 0], "not before it runs");
    let steps = [
        asks("Look"), workflow("Look at animals"), result("RUNNING", &format!("Tool is running as a background task with task id: {CHAT}/task-2")),
    ];
    keep(live.account.path(), CHAT, &lines(&steps));
    keep_agent(live.account.path(), CHILD);
    keep_log(live.account.path(), CHAT, 2, LOG[1]);
    let call = format!("{CHILD}:1");
    let first = live.call("tool_call", &call, "run_command", "in_progress", json!({"CommandLine": "ls"}));
    assert_eq!(runs(&first), ["run starts: Look at animals", "agents: running"]);
    assert_eq!(parent_of(&first, &call), "call_1", "what the agent does belongs to the workflow");
    keep_log(live.account.path(), CHAT, 2, LOG[2]);
    let last = live.call("tool_call_update", "call_1", "run_workflow", "completed", input);
    assert_eq!(runs(&last), ["done: all cats, 3 s, 200 tokens, 1 calls"]);
    assert!(last.iter().any(|event| event["type"] == "tool.completed" && event["output"] == "all cats"), "{last:?}");
    assert_eq!(runs(&live.ends()), [""; 0], "it is over once");
}

/// The runs that these events tell of.
fn runs(events: &[Value]) -> Vec<String> {
    brief(&events.iter().filter(|event| event["type"].as_str().unwrap().starts_with("agent.")).cloned().collect::<Vec<_>>())
}

/// The program writes its transcript apart from what it says.
#[test]
fn a_workflow_that_ends_before_its_result_is_written_shows_the_result_later() {
    let mut live = Live::new();
    let input = workflow("Look at animals")["tool_calls"][0]["args"].clone();
    keep(live.account.path(), CHAT, &lines(&[asks("Look")]));
    live.call("tool_call", "call_1", "run_workflow", "in_progress", input.clone());
    assert_eq!(runs(&live.call("tool_call_update", "call_1", "run_workflow", "completed", input)), [""; 0]);
    keep(live.account.path(), CHAT, &lines(&[asks("Look"), workflow("Look at animals"), result("DONE", "Output:\nall cats")]));
    let later = live.hears(json!({"sessionUpdate": "agent_message_chunk", "messageId": "1", "content": {"type": "text", "text": "Done."}}));
    assert_eq!(runs(&later), ["run starts: Look at animals", "done: all cats, 0 s, 0 tokens, 0 calls"]);
    assert_eq!(runs(&live.ends()), [""; 0], "it is over once");
}

#[test]
fn a_workflow_without_news_does_not_hide_another() {
    let mut live = Live::new();
    for (call, what) in [("call_1", "Look at plants"), ("call_2", "Look at animals")] {
        live.call("tool_call", call, "run_workflow", "in_progress", workflow(what)["tool_calls"][0]["args"].clone());
    }
    keep(live.account.path(), CHAT, &lines(&[asks("Look"), workflow("Look at animals"), result("RUNNING", &format!("Tool is running as a background task with task id: {CHAT}/task-2"))]));
    keep_agent(live.account.path(), CHILD);
    keep_log(live.account.path(), CHAT, 2, LOG[1]);
    let told = live.call("tool_call", "call_3", "run_command", "in_progress", json!({"CommandLine": "ls"}));
    assert_eq!(runs(&told), ["run starts: Look at animals", "agents: running"]);
}

#[test]
fn a_workflow_is_over_with_a_turn_that_fails() {
    let mut live = Live::new();
    let input = workflow("Look at animals")["tool_calls"][0]["args"].clone();
    keep(live.account.path(), CHAT, &lines(&[asks("Look"), workflow("Look at animals"), result("RUNNING", &format!("Tool is running as a background task with task id: {CHAT}/task-2"))]));
    keep_agent(live.account.path(), CHILD);
    keep_log(live.account.path(), CHAT, 2, LOG[1]);
    live.call("tool_call", "call_1", "run_workflow", "in_progress", input);
    let failed = live.chat.fail_turn("", ABOUT.id, &json!({"code": -32603, "message": "The connection was lost."}));
    let failed: Vec<Value> = failed.into_iter().map(|event| serde_json::to_value(event).unwrap()).collect();
    assert!(failed.iter().any(|event| event["type"] == "agent.finished" && event["state"] == "stopped"), "{failed:?}");
    live.chat.begin_prompt();
    let next = live.hears(json!({"sessionUpdate": "agent_message_chunk", "messageId": "2", "content": {"type": "text", "text": "Hello."}}));
    assert_eq!(runs(&next), [""; 0], "{next:?}");
}

#[test]
fn a_workflow_that_the_user_stops_is_over_with_the_turn() {
    let mut live = Live::new();
    let input = workflow("Look at animals")["tool_calls"][0]["args"].clone();
    keep(live.account.path(), CHAT, &lines(&[asks("Look"), workflow("Look at animals"), result("RUNNING", &format!("Tool is running as a background task with task id: {CHAT}/task-2"))]));
    keep_agent(live.account.path(), CHILD);
    keep_log(live.account.path(), CHAT, 2, LOG[1]);
    live.call("tool_call", "call_1", "run_workflow", "in_progress", input.clone());
    let ended = live.ends();
    let run = ended.iter().find(|event| event["type"] == "agent.finished").unwrap();
    assert_eq!((&run["state"], &run["tokens"]), (&json!("stopped"), &json!(200)));
    assert!(live.call("tool_call_update", "call_1", "run_workflow", "failed", input).iter().all(|event| event["type"] != "agent.finished"), "the agent says it again after the turn");
}

/// Of two that begin at the same time, any one may be the first to call.
#[test]
fn a_subagent_belongs_to_the_call_that_the_program_wrote_down() {
    let mut live = Live::new();
    let of = |role: &str| json!({"Role": role, "TypeName": "research", "Prompt": "Look"});
    for (id, role) in [("call_1", "Lions"), ("call_2", "Tigers")] {
        live.call("tool_call", id, "invoke_subagent", "in_progress", of(role));
        live.call("tool_call_update", id, "invoke_subagent", "completed", of(role));
    }
    live.call("tool_call", "call_3", "swarm", "in_progress", json!({"action": "add", "name": "kiwi", "brief": "Look"}));
    let mut all = Vec::new();
    for (child, kind, role) in [(CHILD, "research", "Tigers"), (WORK, "worker", "Swarm Worker (kiwi)"), (PARENT, "research", "Lions")] {
        let kept = conversations::brain(live.account.path(), CHAT).join(".system_generated/subagents");
        std::fs::create_dir_all(&kept).unwrap();
        let about = json!({"conversationId": child, "subagentDescriptor": {"typeName": kind, "role": role}});
        std::fs::write(kept.join(format!("{child}.json")), about.to_string()).unwrap();
        let call = format!("{child}:1");
        all.push(parent_of(&live.call("tool_call", &call, "read_file", "in_progress", json!({"Path": "/a"})), &call));
    }
    assert_eq!(all, ["call_2", "call_3", "call_1"]);
}

#[test]
fn a_chat_that_the_agent_compacted_by_itself_says_so() {
    let mut live = Live::new();
    let record = keep(live.account.path(), CHAT, &lines(&[asks("On")]));
    let mut uses = |used: i64| brief(&live.hears(json!({"sessionUpdate": "usage_update", "used": used, "size": CONTEXT_WINDOW})));
    assert_eq!(uses(900_000), [""; 0]);
    assert_eq!(uses(800_000), [""; 0], "the context may also be smaller for another reason");
    add(&record, &lines(&[json!({"source": "SYSTEM", "type": "CHECKPOINT", "content": "What was said so far."})]));
    assert_eq!(uses(20_000), ["note: compacted"]);
    assert_eq!(uses(10_000), [""; 0]);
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

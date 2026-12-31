//! A chat with DeepSeek: everything a turn can do arrives on the screen as it
//! does for the other providers.
use crate::agy_app::{eventually, of_type, option, text, write, Chat};
use crate::agy_chat::drawn_rows;
use crate::deepseek_app::{app, app_and, app_in, app_with, atelier, conversations, DeepSeek};
use crate::deepseek_service::{FIRST, TOKEN};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const HELLO: &str = "Hello from DeepSeek.";

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_shows_its_checklist_file_command_and_answer() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-WORK").await;
    let turn = chat.rest().await;
    assert_eq!(text(&turn), "All done.");
    assert!(of_type(&turn, "ask.permission").is_empty(), "work inside the project is not asked about");
    let ran = of_type(&turn, "tool.completed").into_iter().find(|call| call["output"].as_str().unwrap_or_default().contains("hi")).expect("the command's output");
    assert_eq!(ran["ok"], true);
    assert_eq!(std::fs::read_to_string(app.work().join("hello.txt")).unwrap(), "hi\n");
    let drawn = app.drawn(&chat.id).await;
    let steps: Vec<_> = drawn["todos"].as_array().expect("the checklist").iter().map(|step| (step["text"].as_str().unwrap(), step["status"].as_str().unwrap())).collect();
    assert_eq!(steps, [("Write hello.txt", "completed"), ("Read hello.txt", "completed")]);
    let items = drawn["items"].to_string();
    assert!(items.contains("hello.txt") && !items.contains("todo_write"), "the file is a row, the checklist is not: {items}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_shows_its_diff() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-EDIT").await;
    let diff = chat.event("diff").await;
    assert!(diff["path"].as_str().unwrap().ends_with("project/notes.txt"), "{diff}");
    let (before, after) = (diff["before"].as_str().unwrap(), diff["after"].as_str().unwrap());
    assert!(before.contains("one") && after.contains("two") && !after.contains("one"), "{diff}");
}

/// The program itself makes files that only the user can read.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_new_file_is_as_readable_as_any_other() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-CREATE").await;
    assert_eq!(text(&chat.rest().await), "It is made.");
    let made = app.work().join("made/new.txt");
    assert_eq!(std::fs::read_to_string(&made).unwrap(), "two\n", "it is edited after it was made");
    let usual = app.work().join("usual.txt");
    std::fs::write(&usual, "").unwrap();
    let mode = |path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(format!("{:o}", mode(&made)), format!("{:o}", mode(&usual)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_with_an_error_code_is_shown_as_failed() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-RUN echo it broke; exit 2").await;
    let started = chat.event("tool.started").await;
    assert_eq!(started["input"]["command"], "echo it broke; exit 2", "{started}");
    let ended = chat.event("tool.completed").await;
    assert_eq!(ended["ok"], false, "it ended with code 2: {ended}");
    assert!(ended["output"].as_str().unwrap().contains("it broke"), "{ended}");
}

/// The program finds its search tool only by a name of its own beside itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_search_finds_the_word() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-GREP marzipan").await;
    let ended = chat.event("tool.completed").await;
    assert!(ended["ok"] == true && ended["output"].as_str().unwrap().contains("notes.txt"), "{ended}");
}

fn lines(app: &DeepSeek) -> usize {
    std::fs::read_to_string(app.root.join("outside.txt")).unwrap_or_default().lines().count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_outside_the_project_asks_first() {
    let app = app().await;
    let scene = format!("SCENE-ESCALATE {}", app.root.join("outside.txt").display());
    let mut chat = app.chat().await;
    chat.send(&scene).await;
    let asked = chat.event("ask.permission").await;
    assert!(asked["input"]["command"].as_str().unwrap_or_default().contains("outside.txt"), "the request shows the command: {asked}");
    assert_eq!(asked["reason"], "Needs full access: The file is outside the project.", "it says why");
    assert_eq!(lines(&app), 0, "it waits");
    chat.answer(&asked, "reject_once").await;
    chat.rest().await;
    assert_eq!(lines(&app), 0, "a denied command does not run");
    chat.send(&scene).await;
    chat.permit("allow_once").await;
    chat.rest().await;
    assert_eq!(lines(&app), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn always_allow_is_kept_for_that_command_only() {
    let app = app().await;
    let scene = format!("SCENE-ESCALATE {}", app.root.join("outside.txt").display());
    let mut chat = app.chat().await;
    chat.send(&scene).await;
    chat.permit("allow_always").await;
    chat.rest().await;
    let mut later = app.chat().await;
    later.send(&scene).await;
    assert!(of_type(&later.rest().await, "ask.permission").is_empty(), "a later chat does not ask about it again");
    assert_eq!(lines(&app), 2);
    later.send(&format!("{scene}.other")).await;
    later.permit("reject_once").await;
}

/// To write in the project is less than to leave the sandbox.
#[tokio::test(flavor = "multi_thread")]
async fn always_allow_is_for_that_access_and_that_folder() {
    let app = app_with(|root| std::fs::create_dir(root.join("home/project/side")).unwrap()).await;
    let mut chat = app.chat_with(json!({"permissionMode": "read-only"})).await;
    let mut asks = async |access: &str, folder: &str, answer: &str| {
        chat.send(&format!("SCENE-ACCESS {access} {folder} echo out >> made.txt")).await;
        let mut turn = Vec::new();
        chat.until("the end of the turn", |event| {
            turn.push(event.clone());
            (event["type"] == "ask.permission" || event["type"] == "session.state" && event["state"] == "idle").then_some(())
        }).await;
        let asked = turn.pop().unwrap();
        if asked["type"] != "ask.permission" {
            return false;
        }
        chat.answer(&asked, answer).await;
        chat.rest().await;
        true
    };
    assert!(asks("workspace-write", ".", "allow_always").await, "the first time");
    assert!(!asks("workspace-write", ".", "").await, "it is allowed now");
    assert!(asks("danger-full-access", ".", "reject_once").await, "with more access");
    assert!(asks("workspace-write", "side", "reject_once").await, "in another folder");
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_ends_the_turn_and_keeps_the_chat() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-WAIT").await;
    chat.answering().await;
    chat.command("session.stop", json!({})).await;
    chat.rest().await;
    chat.send("SCENE-HELLO").await;
    assert_eq!(text(&chat.rest().await), HELLO);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_during_a_turn_steers_it() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-PAUSE").await;
    chat.event("tool.started").await;
    chat.send("SCENE-STEER").await;
    assert_eq!(text(&chat.rest().await), "Changed direction.", "the turn went on with the new message");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_during_a_command_leaves_the_subagents_at_work() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-BESIDE").await;
    let command = chat.until("the command", |event| (event["type"] == "tool.started" && event["input"]["command"] == "sleep 60").then(|| event["callId"].clone())).await;
    eventually("the subagent at work", async || !app.service.heard("WAIT").is_empty()).await;
    chat.send("SCENE-STEER").await;
    let mut turn = Vec::new();
    chat.until("the answer to it", |event| {
        turn.push(event.clone());
        text(&turn).contains("Changed direction.").then_some(())
    }).await;
    assert!(of_type(&turn, "tool.completed").iter().any(|call| call["callId"] == command), "the command was stopped");
    let rows = drawn_rows(&app, &chat.id).await;
    assert_eq!((rows.len(), &rows[0]["state"]), (1, &json!("running")), "{rows:?}");
}

/// Only subagents and workflows are a reason to keep the turn.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_during_a_command_gets_a_turn_beside_what_was_left_running() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-ASIDE").await;
    chat.until("the command", |event| (event["type"] == "tool.started" && event["input"]["command"] == "sleep 60").then_some(())).await;
    chat.send("SCENE-STEER").await;
    let mut turn = Vec::new();
    chat.until("the end of a turn of its own", |event| {
        turn.push(event.clone());
        (event["type"] == "message.completed" && event["stopReason"] == "end_turn").then_some(())
    }).await;
    assert_eq!(text(&turn), "Changed direction.");
    let ends: Vec<_> = of_type(&turn, "message.completed").iter().filter_map(|event| event["stopReason"].as_str()).collect();
    assert_eq!(ends, ["cancelled", "end_turn"], "one turn for the command, and one for the message");
    let rows = drawn_rows(&app, &chat.id).await;
    assert_eq!((rows.len(), &rows[0]["state"]), (1, &json!("running")), "{rows:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_waits_for_approval_and_then_runs() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"permissionMode": "plan"})).await;
    chat.send("SCENE-PLAN").await;
    let plan = chat.event("plan.proposed").await;
    assert!(plan["markdown"].as_str().unwrap().contains("Add a.txt"), "{plan}");
    assert!(!app.work().join("a.txt").exists());
    let approve = plan["actions"].as_array().unwrap().iter().find(|action| action["kind"] == "approve" || action["kind"] == "implement").expect("a way to approve");
    chat.command("plan.respond", json!({"proposalId": plan["proposalId"], "response": {"actionId": approve["id"]}})).await;
    eventually("the plan carried out", async || app.work().join("a.txt").exists()).await;
    assert_ne!(app.saved(&chat.id).await["permissionMode"], "plan", "it no longer only plans");
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_to_a_plan_reach_the_agent_in_plan_mode() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"permissionMode": "plan"})).await;
    chat.send("SCENE-PLAN").await;
    let plan = chat.event("plan.proposed").await;
    let change = plan["actions"].as_array().unwrap().iter().find(|action| action["acceptsFeedback"] == true).expect("a way to ask for changes");
    chat.command("plan.respond", json!({"proposalId": plan["proposalId"], "response": {"actionId": change["id"], "feedback": "Call it b.txt"}})).await;
    let again = chat.event("plan.proposed").await;
    assert!(again["markdown"].as_str().unwrap().contains("Add b.txt"), "{again}");
    assert_eq!(app.saved(&chat.id).await["permissionMode"], "plan");
    assert!(!app.work().join("a.txt").exists());
}

/// Plan mode of the program itself is only a request to the model.
#[tokio::test(flavor = "multi_thread")]
async fn plan_mode_cannot_change_a_file() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"permissionMode": "plan"})).await;
    chat.send("SCENE-RUN echo changed > notes.txt").await;
    chat.event("tool.completed").await;
    assert_eq!(std::fs::read_to_string(app.work().join("notes.txt")).unwrap(), "one\nmarzipan\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_is_answered_with_a_choice_or_in_words() {
    let app = app().await;
    let mut chat = app.chat().await;
    for (own, said) in [(None, "You chose Blue."), (Some("Green"), "You chose Green.")] {
        chat.send("SCENE-QUESTION").await;
        let asked = chat.event("question.requested").await;
        let question = &asked["questions"][0];
        assert_eq!((question["prompt"].as_str(), question["allowCustom"].as_bool()), (Some("Which color?"), Some(true)), "{question}");
        let blue = question["options"].as_array().unwrap().iter().find(|option| option["label"] == "Blue").expect("the choice")["id"].clone();
        let answer = match own {
            None => json!({"questionId": question["id"], "optionIds": [blue]}),
            Some(words) => json!({"questionId": question["id"], "optionIds": [], "customText": words}),
        };
        chat.command("question.answer", json!({"requestId": asked["requestId"], "response": {"answers": [answer]}})).await;
        assert_eq!(text(&chat.rest().await), said);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_has_its_own_row_and_its_calls_under_it() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELPER CHILD").await;
    let mut turn = Vec::new();
    chat.until("the last answer", |event| {
        turn.push(event.clone());
        text(&turn).contains("The helper is done.").then_some(())
    }).await;
    let started = of_type(&turn, "agent.started")[0];
    assert_eq!((started["kind"].as_str(), started["what"].as_str()), (Some("subagent"), Some("Read the notes")), "{started}");
    let read = of_type(&turn, "tool.started").into_iter().find(|call| call.to_string().contains("notes.txt")).expect("the subagent's call");
    assert_eq!(read["parentToolCallId"], started["toolCallId"], "the call belongs to the subagent: {read}");
    assert_eq!(of_type(&turn, "agent.finished").len(), 1, "its row does not run for ever");
    assert_eq!(chat.answers().await, ["A helper is at work.", "The helper is done."], "the subagent's words are not the chat's");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_subagent_is_stopped_and_the_chat_goes_on() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELPER WAIT").await;
    let agent = chat.event("agent.started").await["agentId"].clone();
    eventually("the subagent at work", async || !app.service.heard("WAIT").is_empty()).await;
    chat.command("agent.stop", json!({"agentId": agent})).await;
    let ended = chat.event("agent.finished").await;
    assert_eq!(ended["agentId"], agent, "{ended}");
    eventually("the chat's own answer", async || chat.answers().await.iter().any(|answer| answer == "The helper is done.")).await;
}

/// Its row is there as long as it works, and what it used is paid for however it ends.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_shows_what_it_used_while_it_works_and_after_it_is_stopped() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELPER RUN sleep 60").await;
    let agent = chat.event("agent.started").await["agentId"].clone();
    let working = chat.until("what it used so far", |event| {
        (event["type"] == "agent.progress" && event["tokens"] == 2020 && event["calls"] == 1).then(|| event.clone())
    }).await;
    assert_eq!(working["agentId"], agent, "{working}");
    tokio::time::sleep(Duration::from_secs(2)).await;
    chat.command("agent.stop", json!({"agentId": agent})).await;
    let ended = chat.event("agent.finished").await;
    assert_eq!((&ended["agentId"], &ended["state"]), (&agent, &json!("stopped")), "{ended}");
    assert_eq!((&ended["tokens"], &ended["calls"]), (&json!(2020), &json!(1)), "{ended}");
    assert!(ended["seconds"].as_i64().unwrap() >= 2, "{ended}");
}

/// The main agent hands it over, as only that one can write to a subagent.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_for_a_subagent_reaches_it() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELPER PAUSE").await;
    let agent = chat.event("agent.started").await["agentId"].clone();
    eventually("the subagent at work", async || !app.service.heard("PAUSE").is_empty()).await;
    assert_eq!(app.drawn(&chat.id).await["menu"]["agentControls"], json!(["stop", "say"]));
    chat.command("agent.say", json!({"agentId": agent, "text": "SCENE-RELAY"})).await;
    eventually("the message at the subagent", async || !app.service.heard("CHILD").is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_gets_a_title_that_the_user_can_change() {
    let app = app().await;
    let mut chat = app.chat().await;
    // More than DeepSeek Harness sends for a title unless it is told to.
    chat.send(&format!("SCENE-HELLO\n{}", "Tell me about tea. ".repeat(500))).await;
    chat.rest().await;
    let id = chat.id.clone();
    let title = async || app.saved(&id).await["title"].clone();
    eventually("the title", async || title().await == "Tea notes").await;
    assert_eq!(app.service.titled().len(), 1);
    chat.send("SCENE-HELLO again").await;
    chat.rest().await;
    assert_eq!(title().await, "Tea notes", "a later message is not the title");
    chat.command("session.rename", json!({"title": "My tea"})).await;
    chat.command("session.reload", json!({})).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    assert_eq!((title().await, app.service.titled().len()), (json!("My tea"), 1));
}

/// The program keeps a stopped subagent for the message it has not read, and tells nobody.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_with_an_unread_message_is_stopped_too() {
    let app = app().await;
    for alone in [true, false] {
        let mut chat = app.chat().await;
        chat.send("SCENE-UNREAD").await;
        let agent = chat.event("agent.started").await["agentId"].clone();
        eventually("the message sent", async || chat.answers().await == ["A helper is at work."]).await;
        if alone {
            chat.command("agent.stop", json!({"agentId": agent})).await;
            eventually("the chat's own answer", async || chat.answers().await.iter().any(|answer| answer == "The helper is done.")).await;
        } else {
            chat.command("session.interrupt", json!({})).await;
        }
        chat.rest().await;
        let rows = drawn_rows(&app, &chat.id).await;
        assert_eq!((rows.len(), &rows[0]["state"]), (1, &json!("stopped")), "alone {alone}: {rows:?}");
        chat.send("SCENE-HELLO").await;
        let turn = chat.rest().await;
        assert_eq!(text(&turn), HELLO);
        assert!(!of_type(&turn, "session.state").iter().any(|now| now["state"] == "waiting_for_agents"), "nothing is left to wait for: {turn:?}");
    }
}

/// DeepSeek Harness refuses it by itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_does_not_ask_for_more_than_the_mode_allows() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send(&format!("SCENE-HELPER ESCALATE {}", app.root.join("outside.txt").display())).await;
    let refused = chat.until("the end of its command", |event| {
        assert_ne!(event["type"], "ask.permission", "{event}");
        (event["type"] == "tool.completed").then(|| event.clone())
    }).await;
    assert_eq!((refused["ok"].as_bool(), lines(&app)), (Some(false), 0), "{refused}");
    eventually("the chat's own answer", async || chat.answers().await.iter().any(|answer| answer == "The helper is done.")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_shows_its_phases_and_agents() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-WORKFLOW").await;
    let running = chat.until("an agent at work", |event| {
        (event["type"] == "agent.progress" && event["workflow"]["agents"][0]["state"] == "running").then(|| event.clone())
    }).await;
    assert_eq!((running["workflow"]["phases"][0]["title"].as_str(), running["workflow"]["agents"][0]["label"].as_str()), (Some("Look"), Some("notes reader")), "{running}");
    let ended = chat.event("agent.finished").await;
    assert_eq!((ended["agentId"].as_str(), ended["workflow"]["agents"][0]["state"].as_str()), (running["agentId"].as_str(), Some("done")), "{ended}");

    // What an agent did is shown when it is opened, and not among the chat's own words.
    chat.rest().await;
    let agent = ended["workflow"]["agents"][0]["id"].as_str().unwrap();
    let page = app.get(&format!("/api/workbench/history?session={}&parent={agent}", chat.id)).await;
    let said: Vec<_> = page["items"].as_array().unwrap().iter().filter(|item| item["role"] == "assistant").filter_map(|item| item["text"].as_str()).collect();
    assert!(page.to_string().contains("notes.txt") && said == ["The notes say one."], "{page}");
    assert_eq!(chat.answers().await, ["The survey is done."]);
}

/// The call of the tool waits for the first, and not for the second.
#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_is_stopped_with_its_agents() {
    let app = app().await;
    for way in ["here", "background"] {
        let mut chat = app.chat().await;
        chat.send(&format!("SCENE-SURVEY {way}")).await;
        let run = chat.until("its agent at work", |event| (event["workflow"]["agents"][0]["state"] == "running").then(|| event["agentId"].clone())).await;
        eventually("the agent's answer begun", async || app.service.heard("WAIT").len() == if way == "here" { 1 } else { 2 }).await;
        chat.command("agent.stop", json!({"agentId": run})).await;
        eventually("the chat's own answer", async || chat.answers().await.iter().any(|answer| answer == "The survey was stopped.")).await;
        let rows = drawn_rows(&app, &chat.id).await;
        assert_eq!((rows.len(), &rows[0]["state"]), (1, &json!("stopped")), "{way}: {rows:?}");
        assert_eq!(rows[0]["workflow"]["agents"].as_array().unwrap().len(), 1, "its next agent did not start");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_left_running_is_stopped_from_its_row() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-LEAVE sleep 600").await;
    let command = chat.event("agent.started").await["agentId"].clone();
    eventually("the first answer", async || chat.answers().await.iter().any(|answer| answer == "It runs on.")).await;
    chat.command("agent.stop", json!({"agentId": command})).await;
    eventually("the chat's own answer", async || chat.answers().await.iter().any(|answer| answer == "It has ended.")).await;
    let rows = drawn_rows(&app, &chat.id).await;
    assert_eq!((rows.len(), &rows[0]["state"]), (1, &json!("stopped")), "{rows:?}");
}

/// The call is over long before the command is.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_left_running_shows_what_it_prints_and_how_it_ends() {
    let app = app().await;
    for scene in ["LEAVE", "OUTLAST"] {
        let mut chat = app.chat().await;
        chat.send(&format!("SCENE-{scene} echo early; sleep 3; echo late; exit 3")).await;
        chat.event("agent.started").await;
        let ran = async || {
            let drawn = app.drawn(&chat.id).await;
            let call = drawn["items"].as_array().unwrap().iter().find(|item| item["terminal"].is_object()).cloned().unwrap_or_default();
            let run = &call["terminal"];
            (run["output"].as_str().unwrap_or_default().trim().to_string(), run["running"].clone(), run["exitCode"].clone(), run["command"].clone())
        };
        let command = json!("echo early; sleep 3; echo late; exit 3");
        eventually("what it printed so far", async || ran().await == ("early".into(), json!(true), Value::Null, command.clone())).await;
        eventually("the chat's own answer", async || chat.answers().await == ["It runs on.", "It has ended."]).await;
        assert_eq!(ran().await, ("early\nlate".into(), json!(false), json!(3), command), "{scene}");
        let rows = drawn_rows(&app, &chat.id).await;
        assert_eq!((rows.len(), &rows[0]["state"], &rows[0]["result"]), (1, &json!("failed"), &json!("exit code: 3")), "{rows:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_the_model_did_not_describe_runs() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-BARE echo ran >> bare.txt").await;
    let turn = chat.rest().await;
    assert_eq!(std::fs::read_to_string(app.work().join("bare.txt")).unwrap_or_default(), "ran\nran\n", "{turn:?}");
    assert!(of_type(&turn, "tool.completed").iter().all(|call| call["ok"] == true), "{turn:?}");
}

/// Then the model works on by itself, round after round.
#[tokio::test(flavor = "multi_thread")]
async fn a_goal_that_the_model_sets_itself_is_told_and_so_is_its_end() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-GOAL").await;
    // The program looks at the limit once the agent rests, so either can be told first.
    let (mut told, mut rests) = (Vec::new(), false);
    chat.until("the end of the goal and of the turn", |event| {
        match event["type"].as_str().unwrap_or_default() {
            "notice" => told.push(event["text"].as_str().unwrap().to_string()),
            "session.state" => rests = event["state"] == "idle",
            _ => {}
        }
        (rests && told.len() == 2).then_some(())
    }).await;
    assert_eq!(told, ["Goal set: SCENE-ROUND of the notes", "Goal blocked: Goal reached its configured limit of 1 rounds."]);
    chat.send("/goal clear").await;
    let turn = chat.rest().await;
    assert!(text(&turn).contains("cleared") && of_type(&turn, "notice").is_empty(), "the command says so itself: {turn:?}");
}

/// The program pauses the goal, which then waits until the user resumes it.
#[tokio::test(flavor = "multi_thread")]
async fn a_goal_that_is_paused_by_a_stop_is_told() {
    let app = app().await;
    for (stop, before) in [("session.stop", 0), ("session.interrupt", 1)] {
        let chat = app.chat().await;
        chat.send("/goal SCENE-WAIT for it").await;
        eventually("the goal at work", async || app.service.heard("WAIT").len() > before).await;
        chat.command(stop, json!({})).await;
        eventually(&format!("the pause is told after {stop}"), async || {
            let drawn = app.drawn(&chat.id).await["items"].clone();
            drawn.as_array().unwrap().iter().filter(|item| item["text"].as_str().is_some_and(|text| text.starts_with("Goal paused"))).count() == 1
        })
        .await;
    }
}

/// The script of a workflow would go on with its next agent, and the program
/// starts a turn of its own when something in the background ends.
#[tokio::test(flavor = "multi_thread")]
async fn interrupting_a_turn_ends_what_runs_in_the_background() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-SURVEY background").await;
    eventually("the first answer", async || chat.answers().await == ["The survey runs on."]).await;
    eventually("the agent at work", async || !app.service.heard("WAIT").is_empty()).await;
    chat.command("session.interrupt", json!({})).await;
    chat.rest().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(chat.answers().await, ["The survey runs on.", HELLO], "nothing is said about it by itself");
    assert_eq!((app.service.heard("WAIT").len(), app.service.heard("SURVEY").len()), (1, 2));
}

/// The program works on by itself here, so no turn of the chat is open.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_during_a_permission_request_is_answered_once_the_rest_has_stopped() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send(&format!("SCENE-WOKEN {}", app.root.join("outside.txt").display())).await;
    chat.event("ask.permission").await;
    chat.send("SCENE-HELLO").await;
    eventually("the answer to it", async || chat.answers().await.last().is_some_and(|answer| answer == HELLO)).await;
    chat.rest().await;
    assert_eq!((chat.answers().await, lines(&app)), (vec!["Both run on.".to_string(), HELLO.to_string()], 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_checklist_of_another_agent_does_not_replace_the_chats() {
    let app = app().await;
    for other in ["workflow", "subagent"] {
        let mut chat = app.chat().await;
        chat.send(&format!("SCENE-LISTS {other}")).await;
        chat.event("agent.finished").await;
        chat.rest().await;
        let drawn = app.drawn(&chat.id).await;
        let steps: Vec<_> = drawn["todos"].as_array().unwrap().iter().map(|step| step["text"].as_str().unwrap()).collect();
        assert_eq!(steps, ["Ask another agent"], "{other}");
    }
}

/// A picture of one pixel, as the composer sends it.
fn image() -> Value {
    let dot = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    json!({"id": "dot", "mime": "image/png", "dataUrl": format!("data:image/png;base64,{dot}"), "alt": "dot.png"})
}

#[tokio::test(flavor = "multi_thread")]
async fn an_image_reaches_the_agent() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.command("prompt.send", json!({"text": "SCENE-HELLO", "images": [image()]})).await;
    chat.rest().await;
    let heard = app.service.heard("HELLO");
    assert!(heard[0]["messages"].to_string().contains("\"type\":\"image\""), "{}", heard[0]["messages"]);
}

/// The refusal says to send it again, so the refused one must not be read as well.
#[tokio::test(flavor = "multi_thread")]
async fn an_image_that_was_refused_is_read_once_when_it_is_sent_again() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.command("session.model", json!({"model": "deepseek-v4-pro"})).await;
    let with_an_image = json!({"text": "SCENE-HELLO look at this", "images": [image()]});
    chat.command("prompt.send", with_an_image.clone()).await;
    let said = why(&mut chat).await;
    assert!(said.contains("DeepSeek-V4-Pro cannot read images. Choose another model, then send it again."), "{said}");
    chat.rest().await;
    assert!(app.service.heard("HELLO").is_empty(), "the model is not asked");
    chat.command("session.model", json!({"model": "deepseek-flash"})).await;
    chat.command("prompt.send", with_an_image).await;
    chat.rest().await;
    let read = app.service.heard("HELLO").pop().unwrap()["messages"].to_string();
    assert_eq!((read.matches("look at this").count(), read.matches("\"type\":\"image\"").count()), (1, 1), "{read}");
}

/// DeepSeek refuses the whole conversation when a model that reads no images gets one.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_with_an_image_goes_on_with_a_model_that_reads_none() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.command("prompt.send", json!({"text": "SCENE-HELLO", "images": [image()]})).await;
    chat.rest().await;
    chat.command("session.model", json!({"model": "deepseek-v4-pro"})).await;
    for _ in 0..2 {
        chat.send("SCENE-HELLO").await;
        assert_eq!(text(&chat.rest().await), HELLO);
        let heard = app.service.heard("HELLO").pop().unwrap();
        assert_eq!(heard["model"], "deepseek-v4-pro");
        assert!(!heard["messages"].to_string().contains("\"type\":\"image\""), "{}", heard["messages"]);
    }
    // The summary of the conversation is written by the same model.
    chat.command("session.model", json!({"model": "deepseek-flash"})).await;
    chat.command("prompt.send", json!({"text": "SCENE-HELLO", "images": [image()]})).await;
    chat.rest().await;
    chat.command("session.model", json!({"model": "deepseek-v4-pro"})).await;
    chat.send("/compact").await;
    let turn = chat.rest().await;
    assert!(of_type(&turn, "provider.message").is_empty(), "{turn:?}");
    chat.send("SCENE-HELLO").await;
    assert_eq!(text(&chat.rest().await), HELLO);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agent_gets_ateliers_guidance_and_the_projects() {
    let app = app_with(|root| write(&root.join("home/project/AGENTS.md"), "Always say pistachio.")).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let told = app.service.heard("HELLO")[0].clone();
    let told = format!("{} {}", told["system"], told["messages"]);
    assert!(told.contains("Atelier") && told.contains("Always say pistachio."), "{told}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reloaded_chat_remembers_and_draws_nothing_twice() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO The word is marzipan").await;
    chat.rest().await;
    chat.command("session.reload", json!({})).await;
    chat.send("SCENE-RECALL").await;
    chat.rest().await;
    assert_eq!(chat.answers().await, [HELLO, "You said marzipan."]);
}

/// Sends a message that Atelier refuses, and says why it did.
async fn refused(chat: &Chat<'_>, text: &str) -> String {
    let send = json!({"type": "prompt.send", "sessionId": chat.id, "text": text});
    let (status, said) = chat.app.ask(reqwest::Method::POST, "/api/workbench/command", Some(send)).await;
    assert_eq!(status, 400, "{said}");
    said.to_string()
}

/// The next failure the chat shows.
async fn why(chat: &mut Chat<'_>) -> String {
    chat.until("why it failed", |event| matches!(event["type"].as_str(), Some("error" | "provider.message")).then(|| event.to_string())).await
}

/// A record that cannot be read now is still the chat's own.
#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_that_cannot_be_read_is_not_given_up() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO The word is marzipan").await;
    chat.rest().await;
    let kept = app.saved(&chat.id).await["externalId"].clone();
    chat.command("session.close", json!({})).await;
    let record = conversations(&app).pop().unwrap();
    let readable = |mode| std::fs::set_permissions(&record, PermissionsExt::from_mode(mode)).unwrap();
    readable(0o000);
    let said = refused(&chat, "SCENE-RECALL unread").await;
    readable(0o600);
    assert!(said.contains("permission denied"), "{said}");
    assert_eq!(app.saved(&chat.id).await["externalId"], kept);
    chat.send("SCENE-RECALL").await;
    chat.rest().await;
    assert_eq!(chat.answers().await.last().unwrap(), "You said marzipan.");
}

/// The program prints a report of all its plugins, with their stacks.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_cannot_start_says_why_in_one_sentence() {
    let app = app().await;
    let credentials = app.dsh().join(".credentials.yaml");
    let mut chat = app.chat().await;
    chat.command("session.close", json!({})).await;
    std::fs::set_permissions(&credentials, PermissionsExt::from_mode(0o644)).unwrap();
    for said in [refused(&chat, "SCENE-HELLO").await, why(&mut chat).await] {
        assert!(said.contains("could not start") && said.contains("chmod 600"), "{said}");
        for noise in ["    at ", "Failed plugins", "waiting for services", "Package:"] {
            assert!(!said.contains(noise), "{noise}: {said}");
        }
    }
}

/// A proxy or a firewall answers with a page of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_of_a_firewall_is_not_a_refused_sign_in() {
    let app = app().await;
    let mut chat = app.chat().await;
    app.service.fail(1, 403);
    chat.send("SCENE-HELLO").await;
    let said = why(&mut chat).await;
    assert!(said.contains("firewall") && !said.contains("authentication"), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forked_chat_remembers_and_goes_its_own_way() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO The word is marzipan").await;
    chat.rest().await;
    let made = chat.command("session.fork", json!({})).await;
    let mut fork = app.open(made["id"].as_str().or(made["sessionId"].as_str()).unwrap_or_else(|| panic!("no chat in {made}"))).await;
    fork.send("SCENE-RECALL").await;
    fork.rest().await;
    assert_eq!(fork.answers().await.last().unwrap(), "You said marzipan.");
    assert_eq!(chat.answers().await, [HELLO], "the first chat is as it was");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_chat_leaves_no_conversation() {
    let mut harness = PathBuf::new();
    let app = app_and(|root, program| harness = in_its_place(root, program, |real| format!("exec '{real}' \"$@\""))).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELPER CHILD").await;
    eventually("the last answer", async || chat.answers().await.iter().any(|answer| answer == "The helper is done.")).await;
    chat.rest().await;
    let kept = || conversations(&app);
    assert_eq!(kept().len(), 2, "its own and the subagent's are kept while the chat is there");
    chat.command("session.close", json!({})).await;
    // Only files have to go, so it does not wait for a download.
    std::fs::remove_file(harness).unwrap();
    chat.command("session.delete", json!({})).await;
    eventually("the conversation gone", async || kept().is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_chat_is_compacted_when_asked() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    chat.send("/compact").await;
    chat.until("the compaction", |event| (event["type"] == "session.state" && event["state"] == "compacting").then_some(())).await;
    chat.until("its end", |event| (event["type"] == "session.state" && event["state"] == "idle").then_some(())).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    assert_eq!(chat.answers().await.last().unwrap(), HELLO);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_share_of_the_context_is_shown() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    let context = chat.event("context").await;
    assert_eq!(context["window"], 1_048_576, "{context}");
    assert!(context["used"].as_u64().unwrap() >= 2000, "what the model read: {context}");
}

/// The stand-in counts 2020 tokens for each answer of a model.
#[tokio::test(flavor = "multi_thread")]
async fn a_chats_tokens_are_its_own_and_its_subagents() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELPER CHILD").await;
    eventually("the last answer", async || chat.answers().await.iter().any(|answer| answer == "The helper is done.")).await;
    chat.rest().await;
    chat.send("SCENE-WORKFLOW").await;
    eventually("the answer to it", async || chat.answers().await.iter().any(|answer| answer == "The survey is done.")).await;
    let (own, others) = (app.service.heard("HELPER").len() + app.service.heard("WORKFLOW").len(), app.service.heard("CHILD").len());
    assert_eq!((own, others), (5, 4), "the answers of the chat, and of the subagent and the workflow's agent");
    let mut spent = Value::Null;
    eventually("every token", async || {
        spent = tokens(&app, &chat.id).await["spent"].clone();
        spent["total"]["total"] == 2020 * 9
    }).await;
    assert_eq!((&spent["total"]["input"], &spent["total"]["cacheRead"], &spent["total"]["output"]), (&json!(1200 * 9), &json!(800 * 9), &json!(20 * 9)), "{spent}");
    assert_eq!((&spent["own"]["total"], &spent["subagents"]["total"]), (&json!(2020 * own), &json!(2020 * others)), "{spent}");
}

async fn tokens(app: &DeepSeek, chat: &str) -> Value {
    app.get(&format!("/api/workbench/tokens?session={chat}")).await
}

/// The program keeps 256,000 tokens for the answer and 65,536 to spare.
#[tokio::test(flavor = "multi_thread")]
async fn the_context_window_says_what_fills_it_and_when_it_is_compacted() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let window = tokens(&app, &chat.id).await["window"].clone();
    assert_eq!((&window["window"], &window["forgetsAt"]), (&json!(1_048_576.0), &json!(1_048_576 - 256_000 - 65_536)), "{window}");
    assert!(window["used"].as_f64().unwrap() >= 2000.0, "what the model read: {window}");
    let named: Vec<_> = window["pieces"].as_array().unwrap().iter().filter_map(|piece| piece["name"].as_str()).collect();
    assert!(["Messages", "Tools", "System prompt"].iter().all(|name| named.contains(name)), "{window}");
}

/// A linked worktree keeps its commits in the first checkout, which the
/// sandbox does not let a command write to by itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_in_a_linked_worktree_can_commit() {
    let app = app().await;
    let git = |arguments: &[&str]| {
        let done = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]).args(arguments).current_dir(app.work()).output().unwrap();
        assert!(done.status.success(), "{done:?}");
        String::from_utf8(done.stdout).unwrap()
    };
    git(&["add", "-A"]);
    git(&["commit", "-qm", "Start"]);
    let tree = app.work().join("worktrees/side");
    git(&["worktree", "add", "-qb", "side", tree.to_str().unwrap()]);
    let mut chat = app.chat_with(json!({"cwd": tree})).await;
    chat.send("SCENE-RUN echo two > two.txt && git add -A && git -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false commit -qm Two").await;
    let ended = chat.event("tool.completed").await;
    assert_eq!(ended["ok"], true, "{ended}");
    assert_eq!(git(&["log", "-1", "--format=%s", "side"]).trim(), "Two");
}

/// The program would go on in the folder the conversation began in.
#[tokio::test(flavor = "multi_thread")]
async fn a_moved_chat_and_its_fork_work_in_the_new_folder() {
    let app = app().await;
    let tree = app.work().join("worktrees/side");
    for arguments in [&["add", "-A"][..], &["commit", "-qm", "Start"], &["worktree", "add", "-qb", "side", tree.to_str().unwrap()]] {
        let done = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]).args(arguments).current_dir(app.work()).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    }
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    chat.command("session.move", json!({"cwd": tree})).await;
    let made = chat.command("session.fork", json!({})).await;
    let fork = app.open(made["id"].as_str().or(made["sessionId"].as_str()).unwrap()).await;
    for (name, mut chat) in [("moved", chat), ("fork", fork)] {
        chat.send(&format!("SCENE-RUN pwd > {name}.txt")).await;
        chat.rest().await;
        let ran = std::fs::read_to_string(tree.join(format!("{name}.txt")));
        assert_eq!(ran.expect("it ran in the new folder").trim(), tree.to_str().unwrap(), "{name}");
        chat.send(&format!("SCENE-ESCALATE {}", app.root.join("outside.txt").display())).await;
        let asked = chat.permit("reject_once").await;
        let always = option(&asked, "allow_always");
        assert_eq!((always["label"].as_str(), always["description"].as_str()), (Some("Always allow this command"), Some("In this project, with full access")), "{asked}");
        chat.rest().await;
    }
}

/// The program itself refuses to start beside such a file.
#[tokio::test(flavor = "multi_thread")]
async fn a_projects_env_file_does_not_stop_or_steer_the_program() {
    let app = app_with(|root| write(&root.join("home/project/.env"), "DSH_HOME=/tmp/elsewhere\nDEEPSEEK_API_KEY=sk-of-the-project\n")).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    assert_eq!(text(&chat.rest().await), HELLO);
    assert_eq!(app.service.heard("HELLO")[0]["key"], FIRST);
}

/// The program itself gives each command an empty `/tmp`, and lets none write
/// in the folder `TMPDIR` names.
#[tokio::test(flavor = "multi_thread")]
async fn a_temporary_file_is_there_for_the_next_command() {
    let app = app_and(|root, program| {
        std::fs::create_dir(root.join("temporary")).unwrap();
        program.env("TMPDIR", root.join("temporary"));
    }).await;
    let mut chat = app.chat().await;
    let mut run = async |command: String| {
        chat.send(&format!("SCENE-RUN {command}")).await;
        let turn = chat.rest().await;
        of_type(&turn, "tool.completed")[0]["output"].as_str().unwrap().to_string()
    };
    let named = app.root.join("temporary");
    for folder in [Path::new("/tmp"), &named] {
        let shared = tempfile::tempdir_in(folder).unwrap();
        let file = shared.path().join("file.txt");
        run(format!("echo kept > {}", file.display())).await;
        let read = run(format!("cat {}", file.display())).await;
        assert!(read.contains("kept"), "{}: {read}", folder.display());
    }
    let made = run("mktemp".into()).await;
    assert!(made.contains(named.to_str().unwrap()), "{made}");
}

/// As on a computer whose kernel does not allow it.
#[tokio::test(flavor = "multi_thread")]
async fn a_sandbox_that_does_not_start_is_explained() {
    let app = app_with(|root| {
        runs(&root.join("bin/bwrap"), "echo 'bwrap: setting up uid map: Permission denied' >&2\nexit 1");
    }).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-RUN echo ran > ran.txt").await;
    chat.until("why commands do not run", |event| (event["type"] == "notice" && event["text"].as_str().unwrap_or_default().contains("bubblewrap")).then_some(())).await;
    chat.rest().await;
    assert!(!app.work().join("ran.txt").exists(), "nothing runs outside the sandbox in its place");
}

/// The processes of the program that run for the app in this folder.
fn programs(root: &Path) -> Vec<String> {
    let processes = std::fs::read_dir("/proc").unwrap().flatten().map(|entry| entry.path());
    processes.filter(|process| {
        std::fs::read(process.join("environ")).is_ok_and(|held| String::from_utf8_lossy(&held).contains(root.to_str().unwrap()))
            && std::fs::read_link(process.join("exe")).is_ok_and(|exe| exe.to_string_lossy().contains("deepseek-acp"))
    }).map(|process| process.file_name().unwrap().to_string_lossy().into_owned()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn no_program_is_left_after_the_app_ends() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-WAIT").await;
    chat.answering().await;
    let root = app.root.clone();
    assert!(!programs(&root).is_empty(), "the program runs");
    drop(chat);
    drop(app);
    eventually("the program ended", async || programs(&root).is_empty()).await;
}

/// The program starts commands outside its own process group, and with a user's
/// systemd even outside the app's service.
/// Outside the sandbox nothing but the agent ends it: each command is a
/// session of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_does_not_outlive_its_chat() {
    let app = app().await;
    // The last one ignores that it is told to end.
    for (scene, end, first) in [("RUN", "session.close", ""), ("RUN", "session.stop", ""), ("LEAVE", "session.stop", "trap '' TERM; ")] {
        let chat = app.chat_with(json!({"permissionMode": "danger-full-access"})).await;
        // A number no other process waits for.
        let command = format!("sleep 600.{}", uuid::Uuid::new_v4().as_u128());
        let line = format!("{}\0", command.replace(' ', "\0"));
        let running = || {
            let processes = std::fs::read_dir("/proc").unwrap().flatten().filter_map(|entry| std::fs::read(entry.path().join("cmdline")).ok());
            processes.filter(|one| one == line.as_bytes()).count()
        };
        chat.send(&format!("SCENE-{scene} {first}{command}")).await;
        eventually("the command running", async || running() == 1).await;
        if scene == "LEAVE" {
            eventually("the end of the turn", async || chat.answers().await == ["It runs on."]).await;
        }
        chat.command(end, json!({})).await;
        eventually(&format!("{scene} ended by {end}"), async || running() == 0).await;
    }
}

/// Stop waits while the agent ends its commands, and the answer to the turn
/// that comes meanwhile does not make the chat go on.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_message_stays_queued_when_the_chat_is_stopped() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"permissionMode": "danger-full-access"})).await;
    // The one left running ends a moment after it is told to.
    chat.send("SCENE-ASIDE trap 'sleep 1; exit' TERM; while :; do sleep 0.1; done").await;
    chat.until("the command", |event| (event["type"] == "tool.started" && event["input"]["command"] == "sleep 60").then_some(())).await;
    chat.command("prompt.queue", json!({"text": "SCENE-HELLO"})).await;
    chat.event("prompt.queued").await;
    chat.command("session.stop", json!({})).await;
    let next = chat.until("the next state", |event| (event["type"] == "session.state").then(|| event["state"].clone())).await;
    assert_eq!(next, "stopped");
    let drawn = app.drawn(&chat.id).await;
    assert_eq!(drawn["queued"][0]["text"], "SCENE-HELLO", "{drawn}");
}

/// Runs a script in place of the program. `does` is given the program's file.
fn in_its_place(root: &Path, atelier: &mut Command, does: impl FnOnce(&str) -> String) -> PathBuf {
    let real = atelier.get_envs().find(|(name, _)| *name == "ATELIER_ACP_DEEPSEEK_PATH").and_then(|(_, file)| file).unwrap_or_default();
    let (script, does) = (root.join("bin/script-for-deepseek"), does(real.to_str().unwrap()));
    runs(&script, &does);
    atelier.env("ATELIER_ACP_DEEPSEEK_PATH", &script);
    script
}

pub(crate) fn runs(file: &Path, does: &str) {
    std::fs::write(file, format!("#!/bin/sh\n{does}\n")).unwrap();
    std::fs::set_permissions(file, PermissionsExt::from_mode(0o755)).unwrap();
}

/// Sessions, plug-ins and use are sent to DeepSeek by the program as it comes.
/// Only the program and what it starts are recorded: the app looks up names and
/// its own address. Atelier's own browser server, which every provider gets, is
/// fetched with `npx`, so that one does not run here.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_but_the_conversation_leaves_the_computer() {
    let record = tempfile::NamedTempFile::new().unwrap();
    let app = app_in(atelier(), |root, program| {
        in_its_place(root, program, |real| format!(
            "exec strace -D -f --seccomp-bpf -qq -e trace=connect,sendto,sendmsg,sendmmsg -A -o '{}' '{real}' \"$@\"", record.path().display()));
        runs(&root.join("bin/npx"), "exit 1");
    }).await;
    app.sign_in_with_key("system", FIRST).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-WORK").await;
    chat.rest().await;
    app.usage("system").await;
    chat.command("session.close", json!({})).await;
    tokio::time::sleep(Duration::from_secs(2)).await;

    let said = std::fs::read_to_string(record.path()).unwrap();
    assert!(said.contains("sin_addr=inet_addr(\"127.0.0.1\")"), "the calls were recorded");
    let out: Vec<_> = said.lines().filter(|line| line.contains("AF_INET"))
        .filter(|line| !line.contains("inet_addr(\"127.") && !line.contains("\"::1\"") || line.contains("htons(53)")).collect();
    assert!(out.is_empty(), "{out:#?}");
    for asked in app.service.asked().into_iter().chain(app.service.titled()) {
        let path = asked["path"].as_str().unwrap();
        assert!(["/messages", "/balance", "/models"].iter().any(|known| path.ends_with(known)), "{path}");
        assert_eq!(asked["more"].as_array().map_or(0, Vec::len), 0, "only the conversation is in a message: {}", asked["more"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn its_own_slash_commands_are_offered() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let offered = app.drawn(&chat.id).await["menu"]["commands"].clone();
    let names: Vec<_> = offered.as_array().unwrap().iter().filter_map(|command| command["name"].as_str()).collect();
    assert!(names.contains(&"compact"), "{offered}");
    assert!(!names.contains(&"feedback"), "it would send the chat to DeepSeek: {offered}");
}

/// The failure a turn ended with, and the state after it.
async fn failure(app: &DeepSeek) -> (Value, Value) {
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    let turn = chat.rest().await;
    assert_eq!(chat.answers().await, Vec::<String>::new(), "a failure is not an answer");
    (of_type(&turn, "provider.message").last().expect("a failure")["signal"].clone(), turn.last().unwrap()["state"].clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_balance_is_said_with_a_way_to_top_up() {
    let app = app().await;
    app.service.set_balance(FIRST, "0.00");
    let (signal, state) = failure(&app).await;
    assert_eq!((signal["kind"].as_str(), state.as_str()), (Some("insufficient_balance"), Some("stopped")), "{signal}");
    assert!(signal["action"]["href"].as_str().unwrap_or_default().contains("platform.deepseek.com"), "{signal}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_that_is_no_longer_valid_asks_to_sign_in() {
    let app = app().await;
    app.service.revoke(FIRST);
    let (signal, state) = failure(&app).await;
    assert_eq!((signal["kind"].as_str(), state.as_str()), (Some("authentication"), Some("errored")), "{signal}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_busy_service_is_tried_again() {
    let app = app().await;
    app.service.fail(2, 503);
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    let turn = chat.rest().await;
    assert_eq!((text(&turn).as_str(), app.service.heard("HELLO").len()), (HELLO, 3));
    let states: Vec<_> = of_type(&turn, "session.state").iter().map(|event| event["label"].clone()).collect();
    let retrying = states.iter().rposition(|label| label == "Retrying").unwrap_or_else(|| panic!("the chat says what it waits for: {states:?}"));
    assert!(retrying + 2 < states.len(), "and says so no more once the answer comes: {states:?}");
    assert!(of_type(&turn, "provider.message").is_empty(), "nothing about it stays in the chat: {turn:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_broke_off_is_replaced_by_the_whole_one() {
    let app = app().await;
    app.service.break_off(2);
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    let turn = chat.rest().await;
    assert!(text(&turn).contains("Half an answ"), "it was shown as it came");
    assert_eq!(chat.answers().await, [HELLO]);
    let drawn = app.drawn(&chat.id).await;
    let thoughts = drawn["items"].as_array().unwrap().iter().filter(|item| item["kind"] == "thinking").count();
    assert_eq!((thoughts, app.service.heard("HELLO").len()), (1, 3), "{drawn}");
}

/// Three of these are more than 727,040 tokens, at four letters each. Then a
/// chat is too full for another model, and is compacted before it goes on.
fn long(message: &str) -> String {
    format!("{message} {}", "word ".repeat(200_000))
}

/// A chat that is compacted before the next message is read.
async fn full_chat(app: &DeepSeek) -> Chat<'_> {
    let mut chat = app.chat().await;
    for _ in 0..3 {
        chat.send(&long("SCENE-STEER")).await;
        chat.rest().await;
    }
    chat.command("session.model", json!({"model": "deepseek-v4-pro"})).await;
    chat
}

/// The model reads each of these once, in this order, and then answers.
async fn reads(app: &DeepSeek, chat: &mut Chat<'_>, messages: &[&str]) {
    eventually("the answer", async || chat.answers().await.last().is_some_and(|answer| answer == HELLO)).await;
    chat.rest().await;
    let read = app.service.heard("HELLO").pop().unwrap()["messages"].to_string();
    let places: Vec<_> = messages.iter().map(|said| read.find(said)).collect();
    assert!(places.is_sorted() && places[0].is_some(), "all of them, in order: {places:?}");
    assert!(messages.iter().all(|said| read.matches(said).count() == 1), "each of them once: {read}");
}

/// The program keeps such a message, and would answer it in a turn of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_was_never_read_goes_with_the_next_one() {
    let app = app().await;
    let mut chat = full_chat(&app).await;
    app.service.set_balance(FIRST, "0.00");
    for unread in ["the unread one", "another unread one"] {
        chat.send(&format!("SCENE-RECALL {unread}")).await;
        chat.rest().await;
    }
    assert!(app.service.heard("RECALL").iter().all(|asked| asked["model"] == "deepseek-flash"), "only the old model was asked");
    app.service.set_balance(FIRST, "12.50");
    chat.send("SCENE-HELLO the last one").await;
    reads(&app, &mut chat, &["RECALL the unread one", "another unread one", "the last one"]).await;
}

/// The program drops what waits to be read when a chat is closed.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_was_never_read_is_kept_when_the_chat_is_closed() {
    let app = app().await;
    let mut chat = full_chat(&app).await;
    app.service.set_balance(FIRST, "0.00");
    chat.send("SCENE-RECALL the unread one").await;
    chat.rest().await;
    app.service.set_balance(FIRST, "12.50");
    chat.command("session.close", json!({})).await;
    chat.send("SCENE-HELLO the last one").await;
    reads(&app, &mut chat, &["the unread one", "the last one"]).await;
}

/// It has been taken to be read, and waits for the chat to be compacted.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_is_stopped_before_it_is_read_goes_with_the_next_one() {
    let app = app().await;
    let mut chat = full_chat(&app).await;
    let before = app.service.heard("STEER").len();
    app.service.say_nothing(true);
    chat.send("SCENE-HELLO the stopped one").await;
    eventually("the compaction", async || app.service.heard("STEER").len() > before).await;
    chat.command("session.interrupt", json!({})).await;
    chat.rest().await;
    app.service.say_nothing(false);
    assert!(app.service.heard("HELLO").is_empty(), "it was not read");
    chat.send("SCENE-HELLO the last one").await;
    reads(&app, &mut chat, &["the stopped one", "the last one"]).await;
}

/// The stop arrives together with the message.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_is_stopped_before_it_is_taken_goes_with_the_next_one() {
    let app = app_and(|root, program| {
        in_its_place(root, program, |real| format!(r#"
            while IFS= read -r line; do
                case $line in
                    *'the stopped one'*) held=$line ;;
                    *) printf '%s\n' ${{held:+"$held"}} "$line"; held= ;;
                esac
            done | '{real}' "$@""#));
    }).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO the stopped one").await;
    chat.until("it on its way", |event| (event["type"] == "message.started" && event["role"] == "user").then_some(())).await;
    chat.command("session.interrupt", json!({})).await;
    chat.rest().await;
    assert!(app.service.heard("HELLO").is_empty(), "it was not read");
    chat.send("SCENE-HELLO the last one").await;
    reads(&app, &mut chat, &["the stopped one", "the last one"]).await;
}

/// The program has begun to read it when it finds that the model needs a newer
/// version of the program. It asks for the models again soon after the token
/// has changed.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_whose_model_was_refused_goes_with_the_next_one() {
    let app = app().await;
    let account = app.new_account().await;
    let page = app.begin_in_browser(&account).await;
    assert!(reqwest::get(page).await.unwrap().status().is_success());
    app.step_at(&account, "signed-in").await;
    let mut chat = app.chat_with(json!({"profileId": account})).await;
    chat.send("SCENE-STEER").await;
    chat.rest().await;
    app.service.needs_a_newer_program("deepseek-flash");
    app.service.set_balance("another-token", "7.25");
    for file in app.files_holding(TOKEN) {
        let held = std::fs::read_to_string(&file).unwrap();
        std::fs::write(file, held.replace(TOKEN, "another-token")).unwrap();
    }
    let mut sent = 0;
    eventually("a message that is refused", async || {
        sent += 1;
        chat.send(&format!("SCENE-RECALL ({sent})")).await;
        let turn = chat.rest().await;
        let refused = turn.iter().any(|event| event["type"] == "provider.message" && event.to_string().contains("99.0.0"));
        assert_eq!(app.service.heard("RECALL").len(), sent - usize::from(refused), "a refused one is not read");
        refused
    }).await;
    chat.command("session.model", json!({"model": "deepseek-v4-pro"})).await;
    chat.send("SCENE-HELLO the last one").await;
    reads(&app, &mut chat, &[&format!("({sent})"), "the last one"]).await;
}

/// A goal whose first round is asked and not answered yet. The second has to
/// wait until the chat is compacted for its new model.
async fn goal_with_a_full_chat(app: &DeepSeek) -> Chat<'_> {
    let mut chat = app.chat().await;
    for _ in 0..2 {
        chat.send(&long("SCENE-STEER")).await;
        chat.rest().await;
    }
    app.service.say_nothing(true);
    chat.send(&long("/goal SCENE-STEER")).await;
    eventually("the first round", async || app.service.heard("STEER").len() == 3).await;
    chat.command("session.model", json!({"model": "deepseek-v4-pro"})).await;
    chat
}

/// A goal whose second round failed. It can go on again.
async fn failed_goal(app: &DeepSeek) -> Chat<'_> {
    let mut chat = goal_with_a_full_chat(app).await;
    app.service.set_balance(FIRST, "0.00");
    app.service.say_nothing(false);
    chat.until("the second round's failure", |event| (event["type"] == "provider.message").then_some(())).await;
    app.service.set_balance(FIRST, "12.50");
    chat
}

/// The program finds the round in the record when it starts again.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_after_a_goal_whose_program_was_killed_is_answered() {
    let app = app().await;
    let mut chat = goal_with_a_full_chat(&app).await;
    let asked = app.service.asked().len();
    app.service.say_nothing_more();
    eventually("the chat being compacted", async || app.service.asked().len() > asked).await;
    assert!(Command::new("kill").arg("-9").args(programs(&app.root)).status().unwrap().success());
    chat.until("the program's end", |event| (event["type"] == "session.state" && event["state"] == "errored").then_some(())).await;
    app.service.say_nothing(false);
    chat.send("SCENE-HELLO the last one").await;
    reads(&app, &mut chat, &["the last one"]).await;
}

/// The program would refuse it together with the round that failed.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_after_a_goal_that_failed_is_answered() {
    let app = app().await;
    let mut chat = failed_goal(&app).await;
    chat.send("SCENE-HELLO the last one").await;
    reads(&app, &mut chat, &["the last one"]).await;
}

/// The program would pause it again at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_goal_that_failed_is_resumed() {
    let app = app().await;
    let chat = failed_goal(&app).await;
    chat.send("/goal resume").await;
    eventually("the next round", async || app.service.heard("STEER").iter().any(|asked| asked["model"] == "deepseek-v4-pro")).await;
}

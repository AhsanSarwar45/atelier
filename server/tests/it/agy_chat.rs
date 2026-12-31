//! A chat with Antigravity: everything a turn can do arrives on the screen as
//! it does for the other providers.
use crate::agy_app::{app, conversation_in_a_terminal, eventually, of_type, text, App, PROVIDER};
use serde_json::{json, Value};

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_shows_its_checklist_edit_command_and_answer() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-WORK").await;
    chat.permit("allow_once").await;
    let asked = chat.permit("allow_once").await;
    assert_eq!(asked["input"]["command"], "cat hello.txt", "the request shows the command: {asked}");
    let turn = chat.rest().await;
    assert_eq!(text(&turn), "All done.");
    let ran = of_type(&turn, "tool.completed").into_iter().find(|call| call["output"].as_str().unwrap_or_default().contains("hi")).expect("the command's output");
    assert_eq!(ran["ok"], true);
    assert_eq!(std::fs::read_to_string(app.work().join("hello.txt")).unwrap(), "hi\n");

    let drawn = app.drawn(&chat.id).await;
    let steps: Vec<_> = drawn["todos"].as_array().expect("the checklist").iter().map(|step| (step["text"].as_str().unwrap(), step["status"].as_str().unwrap())).collect();
    assert_eq!(steps, [("Write hello.txt", "completed"), ("Read hello.txt", "completed")]);
    let items = drawn["items"].to_string();
    assert!(items.contains("hello.txt") && !items.contains("update_steps"), "the edit is a row, the checklist is not: {items}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_shows_its_diff() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-WORK").await;
    chat.permit("allow_once").await;
    let diff = chat.event("diff").await;
    assert!(diff["path"].as_str().unwrap().ends_with("project/hello.txt"), "{diff}");
    assert_eq!((diff["before"].as_str(), diff["after"].as_str()), (Some(""), Some("hi\n")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denied_edit_is_not_made() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-WORK").await;
    chat.permit("reject_once").await;
    chat.permit("reject_once").await;
    chat.rest().await;
    assert!(!app.work().join("hello.txt").exists());
    assert_eq!(app.events("answered").iter().filter(|answer| answer["chosen"] == "deny").count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_with_an_error_code_is_shown_as_failed() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-BADCOMMAND").await;
    chat.permit("allow_once").await;
    let ended = chat.event("tool.completed").await;
    assert_eq!(ended["ok"], false, "it ended with code 2: {ended}");
    assert!(ended["output"].as_str().unwrap().contains("it broke"), "{ended}");
}

#[tokio::test(flavor = "multi_thread")]
async fn always_allow_is_offered_and_kept() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-TWOCOMMANDS").await;
    chat.permit("allow_always").await;
    chat.permit("allow_always").await;
    chat.rest().await;
    chat.send("SCENE-TWOCOMMANDS").await;
    let again = chat.rest().await;
    assert!(of_type(&again, "ask.permission").is_empty(), "the same commands are not asked about again");
    assert_eq!(text(&again), "Two commands ran.");
    let kept = std::fs::read_to_string(app.gemini().join("antigravity-cli/settings.json")).unwrap_or_default();
    assert!(kept.contains("git status") && kept.contains("git log"), "later chats have the rule: {kept}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_call_names_its_server_and_tool() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-MCP").await;
    let started = chat.event("tool.started").await;
    assert_eq!((started["mcp"]["server"].as_str(), started["mcp"]["method"].as_str()), (Some("notes"), Some("look_up")), "{started}");
    chat.permit("allow_once").await;
    assert_eq!(chat.event("tool.completed").await["output"], "MARZIPAN");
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
    assert_eq!(text(&chat.rest().await), "Hello from Gemini.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_during_a_turn_steers_it() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-WAIT").await;
    chat.answering().await;
    chat.send("SCENE-STEER").await;
    let turn = chat.rest().await;
    assert_eq!(text(&turn), "Changed direction.", "the turn went on until the new answer");
    assert_eq!(app.events("prompt").last().unwrap()["steers"], true, "it reached the turn that was running");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_waits_for_approval_and_then_runs() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"permissionMode": "plan"})).await;
    chat.send("SCENE-PLAN").await;
    let plan = chat.event("plan.proposed").await;
    assert!(plan["markdown"].as_str().unwrap().contains("Add a.txt"), "{plan}");
    let approve = plan["actions"].as_array().unwrap().iter().find(|action| action["kind"] == "approve" || action["kind"] == "implement").expect("a way to approve");
    chat.command("plan.respond", json!({"proposalId": plan["proposalId"], "response": {"actionId": approve["id"]}})).await;
    eventually("the plan carried out", async || app.events("prompt").len() == 2).await;
    assert_ne!(app.events("prompt")[1]["mode"], "plan", "it no longer only plans");
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_to_a_plan_reach_the_agent_in_plan_mode() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"permissionMode": "plan"})).await;
    chat.send("SCENE-PLAN").await;
    let plan = chat.event("plan.proposed").await;
    let change = plan["actions"].as_array().unwrap().iter().find(|action| action["acceptsFeedback"] == true).expect("a way to ask for changes");
    chat.command("plan.respond", json!({"proposalId": plan["proposalId"], "response": {"actionId": change["id"], "feedback": "Call it b.txt"}})).await;
    eventually("the changes sent", async || app.events("prompt").len() == 2).await;
    let sent = &app.events("prompt")[1];
    assert!(sent["text"].as_str().unwrap().contains("Call it b.txt") && sent["mode"] == "plan", "{sent}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_has_its_own_row_and_its_calls_under_it() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-SUBAGENT").await;
    let turn = chat.rest().await;
    let started = of_type(&turn, "agent.started")[0];
    assert_eq!((started["kind"].as_str(), started["agentType"].as_str()), (Some("subagent"), Some("research")), "{started}");
    let read = of_type(&turn, "tool.started").into_iter().find(|call| call.to_string().contains("README.md")).expect("the subagent's call");
    assert_eq!(read["parentToolCallId"], started["toolCallId"], "the call belongs to the subagent: {read}");
    assert_eq!(of_type(&turn, "agent.finished").len(), 1, "its row does not run for ever");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_is_answered_with_a_choice_or_in_words() {
    let app = app().await;
    let mut chat = app.chat().await;
    for (answer, said) in [(json!({"optionIds": ["2"]}), "You chose 2."), (json!({"optionIds": [], "customText": "Green"}), "You chose Green.")] {
        chat.send("SCENE-QUESTION").await;
        let asked = chat.event("question.requested").await;
        let question = &asked["questions"][0];
        assert_eq!((question["prompt"].as_str(), question["allowCustom"].as_bool()), (Some("Which color?"), Some(true)), "{question}");
        assert_eq!(asked["questions"].as_array().unwrap().len(), 1, "its box for other words is no question of its own");
        let mut given = answer;
        given["questionId"] = question["id"].clone();
        chat.command("question.answer", json!({"requestId": asked["requestId"], "response": {"answers": [given]}})).await;
        assert_eq!(text(&chat.rest().await), said);
    }
}

/// The screens keep a title that is not the tool's name in place of their own
/// sentence, such as "Asked you a question".
#[tokio::test(flavor = "multi_thread")]
async fn a_row_does_not_show_the_programs_name_for_a_tool() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-SUBAGENT").await;
    let mut events = chat.rest().await;
    chat.send("SCENE-QUESTION").await;
    let asked = chat.until("the question", |event| {
        events.push(event.clone());
        (event["type"] == "question.requested").then(|| event.clone())
    }).await;
    let answer = json!({"questionId": asked["questions"][0]["id"], "optionIds": ["2"]});
    chat.command("question.answer", json!({"requestId": asked["requestId"], "response": {"answers": [answer]}})).await;
    events.extend(chat.rest().await);

    for tool in ["Agent", "AskUserQuestion"] {
        let started = of_type(&events, "tool.started").into_iter().find(|call| call["name"] == tool).unwrap_or_else(|| panic!("no row of {tool}"));
        assert_eq!(started["title"], tool, "{started}");
    }
    let raw: Vec<_> = events.iter().filter_map(|event| event["title"].as_str()).filter(|title| title.starts_with("Run ") && title.contains('_')).collect();
    assert!(raw.is_empty(), "{raw:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_after_the_turn_ended_is_a_turn_of_its_own() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-LATER").await;
    assert_eq!(text(&chat.rest().await), "The server is running.");
    assert_eq!(text(&chat.rest().await), "The server stopped on its own.");
    assert_eq!(chat.answers().await, ["The server is running.", "The server stopped on its own."]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_image_reaches_the_agent() {
    let app = app().await;
    let mut chat = app.chat().await;
    let dot = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    chat.command("prompt.send", json!({"text": "SCENE-HELLO", "images": [{"id": "dot", "mime": "image/png", "dataUrl": format!("data:image/png;base64,{dot}"), "alt": "dot.png"}]})).await;
    chat.rest().await;
    assert_eq!(app.events("prompt")[0]["images"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agent_gets_ateliers_guidance() {
    let app = app().await;
    app.chat().await;
    let guidance = app.events("new")[0]["guidance"].as_str().unwrap_or_default().to_string();
    assert!(guidance.contains("Atelier"), "it was told: {guidance:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reloaded_chat_goes_on_with_its_conversation_and_guidance() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let conversation = app.events("new")[0]["sessionId"].clone();
    chat.command("session.reload", json!({})).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let log = app.log();
    let again = log.iter().find(|entry| entry["event"] == "load" || entry["event"] == "resume").expect("the conversation opened again");
    assert_eq!(again["sessionId"], conversation);
    assert!(again["guidance"].as_str().unwrap_or_default().contains("Atelier"), "{again}");
    assert_eq!(chat.answers().await.len(), 2, "nothing is drawn twice");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_whose_conversation_is_gone_says_so_and_goes_on() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let conversation = app.events("new")[0]["sessionId"].as_str().unwrap().to_string();
    chat.command("session.close", json!({})).await;
    std::fs::remove_file(app.gemini().join(format!("antigravity-cli/conversations/{conversation}.db"))).unwrap();
    chat.send("SCENE-HELLO").await;
    chat.until("word of the lost conversation", |event| {
        (event["type"] == "notice" && event["text"].as_str().unwrap_or_default().contains("no longer")).then_some(())
    }).await;
    chat.rest().await;
    assert_eq!(chat.answers().await.len(), 2, "what was said before is kept, and the new answer is there");
}

/// The failure a turn ended with, and what the window draws of the chat after.
async fn failed(scene: &str) -> (Value, Vec<String>, Value) {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send(scene).await;
    let turn = chat.rest().await;
    let signal = of_type(&turn, "provider.message").first().map(|event| event["signal"].clone()).unwrap_or(Value::Null);
    (signal, chat.answers().await, turn.last().unwrap()["state"].clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reached_limit_is_a_failed_turn_with_its_reset_time() {
    let app = app().await;
    let bucket = |id: &str, window: &str, left: f64, reset: &str| json!({"id": id, "window": window, "remaining_fraction": left, "reset_time": reset});
    let usage = json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": [{"name": "Gemini Models", "buckets": [
        bucket("gemini-weekly", "weekly", 0.5, "2099-01-07T00:00:00Z"), bucket("gemini-5h", "5h", 0.0, "2099-01-01T05:00:00Z")]}]}}});
    std::fs::write(app.root.join("agy/usage.json"), usage.to_string()).unwrap();
    let mut chat = app.chat().await;
    chat.send("SCENE-LIMIT").await;
    let turn = chat.rest().await;
    let signal = &of_type(&turn, "provider.message").first().expect("a failure, not an answer")["signal"];
    assert_eq!(signal["kind"], "usage_limit", "{signal}");
    assert!(signal["retryAt"].as_str().unwrap_or_default().starts_with("2099-01-01T05:00:00"), "the empty window's reset: {signal}");
    assert_eq!(chat.answers().await, Vec::<String>::new(), "the failure is not also an answer");
}

/// The work before the limit has usage, so the answer looks like a finished one.
#[tokio::test(flavor = "multi_thread")]
async fn a_quota_used_up_after_some_work_is_a_limit_that_resets_when_it_says() {
    let (signal, answers, _) = failed("SCENE-QUOTA").await;
    assert_eq!((signal["kind"].as_str(), signal["severity"].as_str()), (Some("usage_limit"), Some("blocking")), "{signal}");
    let resets: chrono::DateTime<chrono::Utc> = signal["retryAt"].as_str().expect("an instant").parse().unwrap();
    let wait = (resets - chrono::Utc::now()).num_minutes();
    assert!((92..=94).contains(&wait), "{signal}");
    assert_eq!(answers, ["The server is running."], "the refusal is not also an answer");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_sign_in_asks_to_sign_in() {
    let (signal, answers, state) = failed("SCENE-SIGNEDOUT").await;
    assert_eq!(signal["kind"], "authentication", "{signal}");
    assert_eq!((answers.len(), state.as_str()), (0, Some("errored")));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_opens_with_a_warning_sign_is_an_answer() {
    let (signal, answers, state) = failed("SCENE-CAREFUL").await;
    assert_eq!(signal, Value::Null);
    assert_eq!((answers, state.as_str()), (vec!["⚠ Careful: this deletes the folder.".to_string()], Some("idle")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_of_a_subagent_is_asked_in_the_chat() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-SUBAGENTASKS").await;
    let started = chat.event("agent.started").await;
    let ran = chat.until("the subagent's command", |event| (event["type"] == "tool.started" && event.to_string().contains("npm test")).then(|| event.clone())).await;
    assert_eq!(ran["parentToolCallId"], started["toolCallId"], "{ran}");
    let asked = chat.permit("allow_once").await;
    assert!(asked.to_string().contains("npm test"), "{asked}");
    let turn = chat.rest().await;
    assert!(of_type(&turn, "tool.completed").iter().any(|call| call["toolCallId"] == ran["toolCallId"] && call["output"] == "4 passed"), "it ran");
    assert_eq!(text(&turn), "The tests pass.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_shows_its_phases_and_agents_while_it_runs_and_at_the_end() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-WORKFLOW").await;
    let (mut asked, mut running, mut command) = (None, None, Value::Null);
    chat.until("an agent at work that asks something", |event| {
        match event["type"].as_str() {
            Some("ask.permission") => asked = Some(event.clone()),
            Some("tool.started") => command = event.clone(),
            Some("agent.progress") if event["workflow"]["agents"][0]["state"] == "running" => running = Some(event.clone()),
            _ => {}
        }
        (asked.is_some() && running.is_some()).then_some(())
    }).await;
    let running = running.unwrap();
    assert_eq!((running["workflow"]["phases"][0]["title"].as_str(), running["workflow"]["agents"][0]["label"].as_str()), (Some("Look"), Some("lions reader")), "{running}");
    assert_eq!(command["parentToolCallId"], running["agentId"], "its agent's calls are under the run: {command}");
    chat.answer(&asked.unwrap(), "allow_once").await;
    let turn = chat.rest().await;
    let ended = of_type(&turn, "agent.finished")[0];
    assert_eq!((ended["agentId"].as_str(), ended["state"].as_str(), ended["result"].as_str()), (running["agentId"].as_str(), Some("done"), Some("all cats")), "{ended}");
    let agent = &ended["workflow"]["agents"][0];
    assert_eq!((agent["state"].as_str(), agent["result"].as_str(), agent["calls"].as_u64()), (Some("done"), Some("cat"), Some(1)), "{agent}");
    assert_eq!(text(&turn), "The survey is done.");
}

/// The rows of the subagents and workflows on the screen: those that run, then
/// those that are over, which the screen asks for apart.
pub(crate) async fn drawn_rows(app: &App, chat: &str) -> Vec<Value> {
    let (drawn, over) = (app.drawn(chat).await, app.get(&format!("/api/workbench/agents?session={chat}")).await);
    [&drawn, &over].into_iter().flat_map(|part| part["agents"].as_array().expect("the rows").clone()).collect()
}

/// How each of them stands.
async fn rows(app: &App, chat: &str) -> Vec<(String, String)> {
    let word = |row: &Value, name: &str| row[name].as_str().unwrap_or_default().to_string();
    drawn_rows(app, chat).await.iter().map(|row| (word(row, "id"), word(row, "state"))).collect()
}

/// The two have the same type and role, so only the conversation tells which
/// of them a row is.
#[tokio::test(flavor = "multi_thread")]
async fn one_subagent_is_stopped_and_the_other_works_on() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-SUBAGENTS").await;
    eventually("both at work", async || app.events("subagent").len() == 2 && rows(&app, &chat.id).await.len() == 2).await;
    let controls = app.drawn(&chat.id).await["menu"]["agentControls"].clone();
    assert_eq!(controls, json!(["stop", "say"]), "a running subagent has its controls");

    let row = rows(&app, &chat.id).await[1].0.clone();
    let of = |call: &str| app.events("subagent").into_iter().find(|subagent| subagent["call"] == call).expect("the row's subagent")["conversation"].clone();
    let started = chat.until("the row", |event| (event["type"] == "agent.started" && event["agentId"] == row).then(|| event["toolCallId"].as_str().unwrap().to_string())).await;
    chat.command("agent.stop", json!({"agentId": row})).await;
    let cancelled = app.events("cancel");
    assert_eq!(cancelled.iter().map(|one| &one["sessionId"]).collect::<Vec<_>>(), [&of(&started)], "only that subagent is told to end");
    let states: Vec<_> = rows(&app, &chat.id).await.into_iter().map(|(_, state)| state).collect();
    assert_eq!(states, ["running", "stopped"]);

    std::fs::write(app.root.join("agy/subagents.done"), "").unwrap();
    assert!(text(&chat.rest().await).ends_with("A subagent found them."), "the answer goes on");
    let states: Vec<_> = rows(&app, &chat.id).await.into_iter().map(|(_, state)| state).collect();
    assert_eq!(states, ["done", "stopped"]);
}

/// The agent knows its subagent by the subagent's conversation.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_for_a_subagent_reaches_the_agent_with_the_conversation_it_is_for() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-SUBAGENTS").await;
    let mut row = Value::Null;
    eventually("both at work", async || app.events("subagent").len() == 2 && rows(&app, &chat.id).await.len() == 2).await;
    let second = app.events("subagent")[1].clone();
    chat.until("the second row", |event| (event["type"] == "agent.started" && event["toolCallId"] == second["call"]).then(|| row = event["agentId"].clone())).await;
    chat.command("agent.say", json!({"agentId": row, "text": "Skip the slow ones"})).await;
    let said = app.events("prompt").pop().unwrap();
    let text = said["text"].as_str().unwrap();
    assert!(text.contains(second["conversation"].as_str().unwrap()) && text.ends_with("Skip the slow ones"), "{text}");
    std::fs::write(app.root.join("agy/subagents.done"), "").unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_stopped_subagent_asked_needs_no_answer() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-SUBAGENTASKS").await;
    let row = chat.event("agent.started").await["agentId"].clone();
    let asked = chat.event("ask.permission").await;
    chat.command("agent.stop", json!({"agentId": row})).await;
    let turn = chat.rest().await;
    assert!(of_type(&turn, "ask.resolved").iter().any(|closed| closed["askId"] == asked["askId"]), "the question is closed");
    assert_eq!(text(&turn), "The tests did not run.");
    assert_eq!(rows(&app, &chat.id).await[0].1, "stopped");
}

/// The script starts its agents, so ending those at work ends it.
#[tokio::test(flavor = "multi_thread")]
async fn a_workflow_is_stopped_with_its_agents() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-LONGWORKFLOW").await;
    let run = chat.until("its agent at work", |event| (event["workflow"]["agents"][0]["state"] == "running").then(|| event.clone())).await;
    chat.command("agent.stop", json!({"agentId": run["agentId"]})).await;
    assert_eq!(text(&chat.rest().await), "The survey was stopped.");
    let cancelled = app.events("cancel");
    assert_eq!(cancelled.iter().map(|one| &one["sessionId"]).collect::<Vec<_>>(), [&run["workflow"]["agents"][0]["id"]]);
    let drawn = drawn_rows(&app, &chat.id).await;
    let row = &drawn[0];
    assert_eq!((row["state"].as_str(), row["workflow"]["agents"][0]["state"].as_str()), (Some("stopped"), Some("failed")), "{row}");
}

#[tokio::test(flavor = "multi_thread")]
async fn its_own_slash_commands_are_offered_and_reach_it() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let offered = app.drawn(&chat.id).await["menu"]["commands"].clone();
    let names: Vec<_> = offered.as_array().unwrap().iter().filter_map(|command| command["name"].as_str()).collect();
    assert!(names.contains(&"compact") && names.contains(&"plan"), "{offered}");
    chat.send("/plan the shed").await;
    chat.rest().await;
    assert_eq!(app.events("prompt").pop().unwrap()["text"], "/plan the shed");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_kind_of_file_reaches_the_agent() {
    let app = app().await;
    let mut chat = app.chat().await;
    let files = [("hum.wav", "audio/wav", "UklGRg=="), ("clip.mp4", "video/mp4", "AAAAGA=="), ("plan.pdf", "application/pdf", "JVBERi0="), ("list.txt", "text/plain", "bWFyemlwYW4=")];
    let mut attached = Vec::new();
    for (name, mime, data) in files {
        let kept = app.post("/api/workbench/attachment", json!({"name": name, "data": data})).await;
        attached.push(json!({"id": name, "mime": mime, "alt": name, "asset": kept["asset"], "size": kept["size"]}));
    }
    chat.command("prompt.send", json!({"text": "SCENE-HELLO", "images": attached})).await;
    chat.rest().await;
    let got = app.events("prompt")[0]["attached"].clone();
    let got: Vec<_> = got.as_array().unwrap().iter().map(|file| (file["mimeType"].as_str().unwrap(), file["data"].as_str().or(file["text"].as_str()).unwrap_or_default())).collect();
    for (_, mime, data) in &files[..3] {
        assert!(got.contains(&(mime, data)), "the agent has no {mime}: {got:?}");
    }
    assert!(got.iter().any(|(mime, held)| *mime == "text/plain" && ["marzipan", "bWFyemlwYW4="].contains(held)), "{got:?}");
}

/// What fills the context window, and why that is not known.
async fn window(app: &App, chat: &str) -> (Value, Value) {
    let tokens = app.get(&format!("/api/workbench/tokens?session={chat}")).await;
    (tokens["window"].clone(), tokens["windowNote"].clone())
}

fn weights(rows: &Value) -> Vec<(&str, i64)> {
    rows.as_array().unwrap().iter().map(|row| (row["name"].as_str().unwrap(), row["tokens"].as_f64().unwrap() as i64)).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_context_window_is_split_into_what_fills_it() {
    let app = app().await;
    let mut chat = app.chat().await;
    let (nothing, why) = window(&app, &chat.id).await;
    assert_eq!((nothing, why.as_str()), (Value::Null, Some("This chat has no context record on disk yet.")));
    for _ in 0..2 {
        chat.send("SCENE-HELLO").await;
        chat.rest().await;
    }
    let (window, why) = window(&app, &chat.id).await;
    assert!(why.is_null(), "{why}");
    assert_eq!(["used", "window", "forgetsAt"].map(|name| window[name].as_f64().unwrap_or_default() as i64), [9010, 1_048_576, 512_000], "{window}");
    assert_eq!(weights(&window["pieces"]), [
        ("System tools", 4582), ("System prompt", 3025), ("Appended system prompt", 700), ("Skills", 450), ("Messages", 140), ("MCP tools", 113),
    ], "{window}");
    let share = window["pieces"][0]["share"].as_f64().unwrap();
    assert!((share - 4582.0 / 1_048_576.0).abs() < 1e-9, "of the whole window: {share}");
    assert_eq!(["typed", "written", "total"].map(|name| window["inside"][name].as_f64().unwrap_or_default() as i64), [100, 40, 140], "{window}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_context_window_of_a_chat_that_does_not_run_is_shown() {
    let app = app().await;
    let conversation = conversation_in_a_terminal(&app.root);
    let opened = app.command(json!({"type": "session.open", "provider": PROVIDER, "externalId": conversation, "projectId": app.project["id"], "projectPath": app.project["path"]})).await;
    let id = opened["id"].as_str().or(opened["sessionId"].as_str()).unwrap();
    let _chat = app.open(id).await;
    let files = || {
        let mut names: Vec<_> = std::fs::read_dir(app.gemini().join("antigravity-cli/conversations")).unwrap().map(|file| file.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = files();
    let (window, why) = window(&app, id).await;
    assert_eq!((window["used"].as_f64(), why.is_null()), (Some(8920.0), true), "{window} {why}");
    assert_eq!(files(), before, "reading left files beside the conversation");
}

//! Conversations Antigravity keeps on disk: chats begun in a terminal, and
//! what becomes of a conversation when its chat is forked, moved or deleted.
use crate::agy_app::{app, app_with, eventually, App, PROVIDER};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

fn stored(app: &App, conversation: &str) -> [PathBuf; 2] {
    let data = app.gemini().join("antigravity-cli");
    [data.join(format!("conversations/{conversation}.db")), data.join(format!("brain/{conversation}"))]
}

/// Asks once in a terminal, in the project's folder, and returns the conversation.
fn in_a_terminal(root: &Path) -> String {
    in_a_terminal_on(root, "gemini-4-neon-high")
}

fn in_a_terminal_on(root: &Path, model: &str) -> String {
    let run = Command::new(root.join("tools/agy")).args(["-p", "Tidy the garden shed", "--output-format", "json", "--model", model])
        .env("AGY_FAKE_DIR", root.join("agy")).env("HOME", root.join("home")).current_dir(root.join("home/project")).output().unwrap();
    serde_json::from_slice::<Value>(&run.stdout).unwrap()["conversation_id"].as_str().unwrap().to_string()
}

async fn listed(app: &App) -> Vec<Value> {
    let path = app.project["path"].as_str().unwrap();
    app.get(&format!("/api/workbench/restore?path={path}")).await.as_array().unwrap().clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_begun_in_a_terminal_is_listed_and_opens_with_its_past() {
    let app = app().await;
    let conversation = in_a_terminal(&app.root);
    let row = listed(&app).await.into_iter().find(|row| row["externalId"] == conversation).expect("the terminal's chat in the list");
    assert_eq!((row["provider"].as_str(), row["runningElsewhere"].as_bool()), (Some(PROVIDER), Some(false)), "{row}");
    let opened = app.command(json!({"type": "session.open", "provider": PROVIDER, "externalId": conversation, "projectId": app.project["id"], "projectPath": app.project["path"]})).await;
    let id = opened["id"].as_str().or(opened["sessionId"].as_str()).unwrap();
    let mut chat = app.open(id).await;
    // A window opens at once, and the past follows as soon as it is read.
    let mut drawn = String::new();
    eventually("the chat's past", async || {
        drawn = app.drawn(id).await["items"].to_string();
        drawn != "[]"
    }).await;
    assert!(drawn.contains("Tidy the garden shed") && drawn.contains("Say hello from Gemini"), "{drawn}");
    assert!(!drawn.contains("USER_REQUEST") && !drawn.contains("ADDITIONAL_METADATA"), "only the user's own words: {drawn}");
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    assert_eq!(app.events("prompt")[0]["sessionId"], conversation, "it goes on with the same conversation");
}

/// The transcript is Antigravity's own file, and its form can change with any
/// release. The agent can still tell what was said.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_whose_transcript_cannot_be_read_is_told_by_the_agent() {
    let app = app().await;
    let conversation = in_a_terminal(&app.root);
    let [_, brain] = stored(&app, &conversation);
    std::fs::write(brain.join(".system_generated/logs/transcript.jsonl"), "{\"form\": \"a later one\", \"entry\": {}}\n".repeat(2)).unwrap();
    let opened = app.command(json!({"type": "session.open", "provider": PROVIDER, "externalId": conversation, "projectId": app.project["id"], "projectPath": app.project["path"]})).await;
    let id = opened["id"].as_str().or(opened["sessionId"].as_str()).unwrap();
    let _chat = app.open(id).await;
    let mut drawn = String::new();
    eventually("the messages the agent tells", async || {
        drawn = app.drawn(id).await["items"].to_string();
        drawn.contains("Tidy the garden shed") && drawn.contains("Say hello from Gemini")
    }).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_chat_on_another_makers_model_goes_on_with_gemini() {
    let app = app().await;
    let conversation = in_a_terminal_on(&app.root, "claude-opus-5-5-high");
    let opened = app.command(json!({"type": "session.open", "provider": PROVIDER, "externalId": conversation, "projectId": app.project["id"], "projectPath": app.project["path"]})).await;
    let mut chat = app.open(opened["id"].as_str().or(opened["sessionId"].as_str()).unwrap()).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let prompt = &app.events("prompt")[0];
    assert_eq!(prompt["sessionId"], conversation);
    assert!(prompt["model"].as_str().unwrap().starts_with("gemini"), "{prompt}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_open_in_a_terminal_says_so() {
    let app = app().await;
    let conversation = in_a_terminal(&app.root);
    let lock = app.gemini().join(format!("antigravity-cli/presence/{conversation}.lock"));
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    let locked = std::fs::File::create(&lock).unwrap();
    locked.lock().unwrap();
    let row = listed(&app).await.into_iter().find(|row| row["externalId"] == conversation).expect("the terminal's chat in the list");
    assert_eq!(row["runningElsewhere"], true, "{row}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_chat_takes_its_conversation_with_it_and_no_other() {
    let app = app().await;
    let kept = in_a_terminal(&app.root);
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let conversation = app.events("new")[0]["sessionId"].as_str().unwrap().to_string();
    assert!(stored(&app, &conversation).iter().all(|place| place.exists()));
    chat.command("session.close", json!({})).await;
    chat.command("session.delete", json!({})).await;
    assert!(stored(&app, &conversation).iter().all(|place| !place.exists()), "neither the conversation nor its folder is left");
    assert!(stored(&app, &kept).iter().all(|place| place.exists()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fork_goes_on_apart_from_its_parent() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let made = chat.command("session.fork", json!({})).await;
    let mut fork = app.open(made["id"].as_str().or(made["sessionId"].as_str()).unwrap()).await;
    fork.send("SCENE-HELLO").await;
    fork.rest().await;
    let prompts = app.events("prompt");
    assert_ne!(prompts[0]["sessionId"], prompts[1]["sessionId"]);
    assert_eq!((chat.answers().await.len(), fork.answers().await.len()), (1, 2));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_moved_to_a_worktree_keeps_its_conversation() {
    let app = app_with(|root| {
        let git = |args: &[&str]| assert!(Command::new("git").args(["-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false"]).args(args).current_dir(root.join("home/project")).output().unwrap().status.success(), "git {args:?}");
        git(&["commit", "-q", "--allow-empty", "-m", "First"]);
        git(&["worktree", "add", "-q", "worktrees/other", "-b", "other"]);
    }).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let there = app.work().join("worktrees/other");
    chat.command("prompt.send", json!({"text": "SCENE-HELLO", "workIn": {"path": there}})).await;
    chat.rest().await;
    let log = app.log();
    let moved = log.iter().rev().find(|entry| entry["event"] == "load" || entry["event"] == "resume").expect("the conversation opened again");
    assert_eq!((moved["cwd"].as_str(), &moved["sessionId"]), (there.to_str(), &app.events("new")[0]["sessionId"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_chat_takes_the_agents_of_its_workflows_with_it() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-WORKFLOW").await;
    chat.permit("allow_once").await;
    let turn = chat.rest().await;
    let agent = turn.iter().find_map(|event| event["workflow"]["agents"][0]["id"].as_str()).expect("the agent of the run").to_string();
    let conversation = app.events("new")[0]["sessionId"].as_str().unwrap().to_string();
    assert!(stored(&app, &agent).iter().all(|place| place.exists()));
    chat.command("session.close", json!({})).await;
    chat.command("session.delete", json!({})).await;
    let mut deleted: Vec<_> = app.events("cleaned").iter().map(|entry| entry["conversation"].as_str().unwrap().to_string()).collect();
    deleted.sort();
    let mut both = vec![conversation, agent];
    both.sort();
    assert_eq!(deleted, both);
    assert!(both.iter().all(|id| stored(&app, id).iter().all(|place| !place.exists())));
}

/// Of several conversations the program deletes none when one is gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_is_deleted_also_when_an_agent_of_its_workflow_is_gone() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-WORKFLOW").await;
    chat.permit("allow_once").await;
    let turn = chat.rest().await;
    let agent = turn.iter().find_map(|event| event["workflow"]["agents"][0]["id"].as_str()).expect("the agent of the run").to_string();
    let conversation = app.events("new")[0]["sessionId"].as_str().unwrap().to_string();
    chat.command("session.close", json!({})).await;
    std::fs::remove_file(&stored(&app, &agent)[0]).unwrap();
    chat.command("session.delete", json!({})).await;
    assert!([conversation, agent].iter().all(|id| stored(&app, id).iter().all(|place| !place.exists())));
}

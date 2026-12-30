//! A provider that runs a repository's own code unasked is started there only
//! once the user has said so. The made-up provider runs each line of a file
//! named `madeup.run`.
use crate::agy_app::{eventually, text, App, Chat};
use crate::made_up_provider::{app, log};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

fn runs(app: &App, lines: &str) {
    std::fs::write(app.work().join("madeup.run"), lines).unwrap();
}

fn ran(app: &App) -> Vec<String> {
    log(app, "ran").iter().map(|entry| entry["command"].as_str().unwrap().to_string()).collect()
}

/// The folders its agents opened a chat in.
fn opened(app: &App) -> Vec<PathBuf> {
    log(app, "session/new").iter().map(|entry| entry["cwd"].as_str().unwrap().into()).collect()
}

async fn start(app: &App, more: Value) -> Chat<'_> {
    let mut chosen = json!({"provider": "made-up", "permissionMode": "ask"});
    chosen.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    app.chat_with(chosen).await
}

/// The question the chat waits with now.
async fn question(app: &App, chat: &str) -> Option<Value> {
    let drawn = app.drawn(chat).await;
    let mut ask = drawn["items"].as_array().unwrap().iter().find(|item| item["kind"] == "ask" && item["chosen"].is_null()).cloned()?;
    ask["askId"] = ask["id"].clone();
    Some(ask)
}

async fn asked(app: &App, chat: &str) -> Value {
    question(app, chat).await.expect("the chat asks about its repository")
}

async fn state(app: &App, chat: &str) -> String {
    app.saved(chat).await["state"].as_str().unwrap_or_default().to_string()
}

async fn settled(app: &App, chat: &str) {
    eventually("the chat at rest", async || state(app, chat).await == "idle").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_is_asked_about_once_and_again_only_for_a_new_command() {
    let app = app().await;
    runs(&app, "make\nlint\n");
    let chat = start(&app, json!({})).await;
    let ask = asked(&app, &chat.id).await;
    let title = ask["title"].as_str().unwrap();
    assert!(title.contains("Made Up") && title.contains("madeup.run\n- make\n- lint"), "{title}");
    let offered: Vec<_> = ask["options"].as_array().unwrap().iter().map(|option| option["label"].as_str().unwrap()).collect();
    assert_eq!(offered, ["Trust and start", "Start without them", "Don't start"]);
    assert_eq!(state(&app, &chat.id).await, "waiting_permission");
    assert!(!opened(&app).contains(&app.work()), "nothing has started");

    chat.answer(&ask, "allow_always").await;
    settled(&app, &chat.id).await;
    let mut chat = app.open(&chat.id).await;
    chat.send("Hello").await;
    assert_eq!(text(&chat.rest().await), "Hello from Made Up.");
    assert_eq!(ran(&app), ["make", "lint"]);

    // A folder inside it, a worktree, and a file with less in it.
    std::fs::create_dir(app.work().join("deep")).unwrap();
    for args in [&["add", "madeup.run"][..], &["commit", "-q", "-m", "First"], &["worktree", "add", "-q", "../other", "-b", "other"]] {
        let git = Command::new("git").args(["-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false"]).args(args).current_dir(app.work()).output().unwrap();
        assert!(git.status.success(), "git {args:?}");
    }
    runs(&app, "lint\n");
    for folder in [app.work().join("deep"), app.root.join("home/other")] {
        let chat = start(&app, json!({"cwd": folder})).await;
        assert_eq!(question(&app, &chat.id).await, None, "in {}", folder.display());
        settled(&app, &chat.id).await;
    }

    runs(&app, "lint\nclean\n");
    let next = start(&app, json!({})).await;
    let ask = asked(&app, &next.id).await;
    let title = ask["title"].as_str().unwrap();
    assert!(title.contains("new since") && title.contains("- clean") && !title.contains("- lint"), "{title}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_can_start_without_the_code_and_the_next_one_asks_again() {
    let app = app().await;
    runs(&app, "make\n");
    let chat = start(&app, json!({})).await;
    chat.answer(&asked(&app, &chat.id).await, "allow_once").await;
    settled(&app, &chat.id).await;
    let mut chat = app.open(&chat.id).await;
    chat.send("Hello").await;
    assert_eq!(text(&chat.rest().await), "Hello from Made Up.");
    assert!(ran(&app).is_empty());
    let next = start(&app, json!({})).await;
    asked(&app, &next.id).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_wait_for_the_answer_and_go_in_the_order_they_were_written() {
    let app = app().await;
    runs(&app, "make\n");
    let chat = start(&app, json!({"brief": {"text": "First"}})).await;
    chat.send("Second").await;
    chat.send("Third").await;
    chat.command("session.mode", json!({"mode": "reckless"})).await;
    assert_eq!(state(&app, &chat.id).await, "waiting_permission");
    assert!(log(&app, "prompt").is_empty());
    chat.answer(&asked(&app, &chat.id).await, "allow_always").await;
    eventually("every message sent", async || log(&app, "prompt").len() == 3).await;
    let sent = log(&app, "prompt");
    for (sent, wrote) in sent.iter().zip(["First", "Second", "Third"]) {
        assert!(sent["text"].as_str().unwrap().contains(wrote), "{sent}");
    }
    assert_eq!(sent[0]["reckless"], true, "it starts in the mode chosen meanwhile");
    settled(&app, &chat.id).await;
    assert_eq!(app.drawn(&chat.id).await["queued"].as_array().map_or(0, Vec::len), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_answer_starts_every_chat_of_the_repository_that_waits() {
    let app = app().await;
    runs(&app, "make\n");
    let (one, other) = (start(&app, json!({})).await, start(&app, json!({"brief": {"text": "Hello"}})).await);
    asked(&app, &other.id).await;
    one.answer(&asked(&app, &one.id).await, "allow_always").await;
    eventually("the other chat answered", async || log(&app, "prompt").len() == 1).await;
    settled(&app, &other.id).await;
    assert_eq!(question(&app, &other.id).await, None);
}

/// Nobody looks at a worker, so its chat is told that it waits.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_keeps_its_brief_until_the_question_is_answered() {
    let app = app().await;
    let main = start(&app, json!({"workers": {"provider": "made-up"}})).await;
    runs(&app, "make\n");
    let made = app.post("/api/workbench/workers", json!({"action": "start", "session": main.id, "title": "coffee", "text": "Buy the beans"})).await;
    let worker = made["workerId"].as_str().unwrap();
    let ask = asked(&app, worker).await;
    assert_eq!(state(&app, worker).await, "waiting_permission");
    let told = |what: &str| log(&app, "prompt").iter().any(|prompt| prompt["text"].as_str().unwrap().contains(what));
    eventually("word that it waits", async || told("Worker \"coffee\" is waiting for an answer")).await;
    assert!(!told("Buy the beans"));
    app.open(worker).await.answer(&ask, "allow_always").await;
    eventually("the brief", async || told("Buy the beans")).await;
    eventually("the worker's report", async || told("Worker \"coffee\" finished")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_is_not_started_keeps_its_messages_and_asks_again() {
    let app = app().await;
    runs(&app, "make\n");
    let chat = start(&app, json!({})).await;
    chat.send("Hello").await;
    chat.answer(&asked(&app, &chat.id).await, "reject_once").await;
    eventually("the chat closed, its agent never started", async || state(&app, &chat.id).await == "dormant").await;
    assert_eq!(question(&app, &chat.id).await, None);

    chat.send("Hello again").await;
    let ask = asked(&app, &chat.id).await;
    chat.command("session.stop", json!({})).await;
    eventually("the chat closed, its agent never started", async || state(&app, &chat.id).await == "dormant").await;
    assert_eq!(question(&app, &chat.id).await, None, "{ask}");
    assert!(!opened(&app).contains(&app.work()) && ran(&app).is_empty());

    chat.send("At last").await;
    chat.answer(&asked(&app, &chat.id).await, "allow_always").await;
    eventually("every message sent", async || log(&app, "prompt").len() == 3).await;
}

/// The command that is new since is asked about before the agent starts again.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_asks_about_a_new_command_first() {
    let app = app().await;
    runs(&app, "make\n");
    let chat = start(&app, json!({})).await;
    chat.answer(&asked(&app, &chat.id).await, "allow_always").await;
    settled(&app, &chat.id).await;
    let mut chat = app.open(&chat.id).await;
    chat.send("Hello").await;
    chat.rest().await;

    runs(&app, "make\nclean\n");
    chat.command("session.reload", json!({})).await;
    let ask = asked(&app, &chat.id).await;
    assert_eq!(ran(&app), ["make"]);
    chat.answer(&ask, "allow_always").await;
    settled(&app, &chat.id).await;
    assert_eq!(ran(&app), ["make", "make", "clean"]);
    let mut chat = app.open(&chat.id).await;
    chat.send("Hello").await;
    assert_eq!(text(&chat.rest().await), "Hello from Made Up.");

    // A mode it is started in starts it again as well.
    runs(&app, "make\nclean\ntidy\n");
    chat.command("session.mode", json!({"mode": "reckless"})).await;
    chat.send("Hello").await;
    let ask = asked(&app, &chat.id).await;
    assert!(ask["title"].as_str().unwrap().contains("- tidy"), "{ask}");
    chat.answer(&ask, "allow_always").await;
    eventually("the message sent", async || log(&app, "prompt").len() == 3).await;
    assert_eq!(log(&app, "prompt")[2]["reckless"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn its_models_are_read_outside_the_repository() {
    let app = app().await;
    runs(&app, "make\n");
    let lists = app.command(json!({"type": "provider.models", "provider": "made-up", "projectPath": app.work()})).await;
    assert!(lists.to_string().contains("small-one"), "{lists}");
    assert!(!opened(&app).contains(&app.work()) && ran(&app).is_empty());
}

/// Its adapter says that it runs nothing of a repository.
#[tokio::test(flavor = "multi_thread")]
async fn another_provider_is_not_asked_about() {
    let app = app().await;
    runs(&app, "make\n");
    let mut chat = start(&app, json!({"provider": "bare"})).await;
    chat.send("Hello").await;
    assert_eq!(text(&chat.rest().await), "Hello from Made Up.");
}

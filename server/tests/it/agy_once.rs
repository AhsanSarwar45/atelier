//! Antigravity in the places that ask an AI once, in the version list, and as
//! the worker of another chat.
use crate::agy_app::{app, eventually, App, FIRST, PROVIDER};
use serde_json::{json, Value};
use std::process::Command;

async fn choose(app: &App) {
    let choice = json!({"provider": PROVIDER, "profile": null, "model": "gemini-4-neon", "effort": "low"});
    let (status, saved) = app.ask(reqwest::Method::PUT, "/api/settings/commit-message", Some(choice)).await;
    assert_eq!((status, saved["provider"].as_str()), (200, Some(PROVIDER)), "{saved}");
}

fn stage(app: &App, name: &str) {
    let project = app.work();
    std::fs::write(project.join(name), "hello\n").unwrap();
    assert!(Command::new("git").args(["add", "-A"]).current_dir(project).status().unwrap().success());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_message_is_written_and_leaves_no_conversation() {
    let app = app().await;
    choose(&app).await;
    stage(&app, "hello.txt");
    let written = app.post("/api/git/commit-message", json!({"path": app.work()})).await;
    assert_eq!(written["message"], "Say hello from Gemini", "{written}");
    let run = app.events("once").pop().expect("one short run");
    assert_eq!((run["email"].as_str(), run["model"].as_str()), (Some(FIRST), Some("gemini-4-neon-low")));
    assert!(run["text"].as_str().unwrap().contains("hello.txt"), "it saw what is staged");
    let conversation = run["conversation"].as_str().unwrap().to_string();
    let data = app.gemini().join("antigravity-cli");
    eventually("the conversation deleted", async || {
        !data.join(format!("conversations/{conversation}.db")).exists() && !data.join(format!("brain/{conversation}")).exists()
    }).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_short_run_at_the_limit_says_so() {
    let app = app().await;
    choose(&app).await;
    stage(&app, "SCENE-LIMIT.txt");
    let (status, answer) = app.ask(reqwest::Method::POST, "/api/git/commit-message", Some(json!({"path": app.work()}))).await;
    assert!(status >= 400, "{answer}");
    assert!(answer.to_string().to_lowercase().contains("quota") || answer.to_string().to_lowercase().contains("limit"), "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_short_run_on_a_signed_out_account_asks_to_sign_in() {
    let app = app().await;
    choose(&app).await;
    stage(&app, "hello.txt");
    std::fs::remove_file(app.root.join("agy/keyring.json")).unwrap();
    let (status, answer) = app.ask(reqwest::Method::POST, "/api/git/commit-message", Some(json!({"path": app.work()}))).await;
    assert!(status >= 400, "{answer}");
    assert!(answer.to_string().to_lowercase().contains("sign"), "it says what to do: {answer}");
    assert!(app.events("browser").is_empty(), "a page to sign in was opened");
}

#[tokio::test(flavor = "multi_thread")]
async fn ai_search_finds_a_chat_and_leaves_no_conversation() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO about marzipan").await;
    chat.rest().await;
    app.index_chats();
    let chosen = json!({"provider": PROVIDER, "profile": null, "model": "gemini-4-neon", "effort": "low", "timeLimitSeconds": 60});
    let (status, saved) = app.ask(reqwest::Method::PUT, "/api/settings/search", Some(chosen)).await;
    assert_eq!((status, saved["provider"].as_str()), (200, Some(PROVIDER)), "{saved}");
    eventually("the chat found", async || {
        let (status, said) = app.ask(reqwest::Method::POST, "/api/workbench/search/ask", Some(json!({"question": "SCENE-FIND marzipan"}))).await;
        assert_eq!(status, 200, "{said}");
        let lines: Vec<Value> = said.as_str().unwrap_or_default().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert!(lines.iter().all(|line| line["type"] != "failed"), "{lines:?}");
        lines.iter().any(|line| line["type"] == "found" && line["item"]["sessionId"] == chat.id)
    }).await;
    eventually("only the chat's own conversation left", async || {
        std::fs::read_dir(app.gemini().join("antigravity-cli/conversations")).unwrap().count() == 1
    }).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_version_is_offered_and_installed() {
    let app = app().await;
    let row = async |refresh: bool| {
        let rows = app.get(&format!("/api/providers/updates?refresh={refresh}")).await;
        rows.as_array().unwrap().iter().find(|row| row["provider"] == PROVIDER).cloned().unwrap_or(Value::Null)
    };
    let now = row(true).await;
    assert_eq!((now["installed"].as_str(), now["updateAvailable"].as_bool()), (Some("1.6.4"), Some(false)), "{now}");
    for name in ["latest", "version.next"] {
        std::fs::write(app.root.join("agy").join(name), "1.7.0").unwrap();
    }
    assert_eq!(row(true).await["latest"], "1.7.0");
    app.post(&format!("/api/providers/{PROVIDER}/update"), json!({})).await;
    eventually("the update installed", async || row(false).await["installed"] == "1.7.0").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn it_does_not_update_itself_under_a_chat() {
    let app = app().await;
    app.chat().await;
    assert!(app.events("started").iter().all(|start| start["selfUpdate"] == false), "{:?}", app.events("started"));
}

#[tokio::test(flavor = "multi_thread")]
async fn dependencies_list_it_with_its_version() {
    let app = app().await;
    let rows = app.get("/api/environment").await;
    let row = rows.as_array().unwrap().iter().find(|row| row["tool"] == "agy").cloned().unwrap_or(Value::Null);
    assert_eq!((row["found"].as_bool(), row["version"].as_str()), (Some(true), Some("1.6.4")), "{rows}");
}

#[tokio::test(flavor = "multi_thread")]
async fn it_works_as_the_worker_of_another_providers_chat() {
    let app = app().await;
    let parent = app.chat_with(json!({"provider": "codex", "workers": {"provider": PROVIDER, "model": "gemini-4-carbon", "effort": "low"}})).await;
    let mut worker = app.chat_with(json!({"parentSessionId": parent.id, "model": "gemini-4-carbon", "effort": "low"})).await;
    worker.send("SCENE-HELLO").await;
    worker.rest().await;
    assert_eq!(app.saved(&worker.id).await["provider"], PROVIDER);
    assert_eq!(app.events("prompt")[0]["model"], "gemini-4-carbon");
}

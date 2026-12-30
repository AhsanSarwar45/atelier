//! DeepSeek in the places that ask an AI once, and as the worker of another
//! provider's chat.
use crate::agy_app::eventually;
use crate::deepseek_app::{app, conversations, DeepSeek, PROVIDER};
use crate::deepseek_service::FIRST;
use serde_json::{json, Value};
use std::process::Command;

const HELLO: &str = "Hello from DeepSeek";

async fn commit_message(app: &DeepSeek) -> (u16, Value) {
    let choice = json!({"provider": PROVIDER, "profile": null, "model": "deepseek-v4-pro", "effort": "low"});
    let (status, saved) = app.ask(reqwest::Method::PUT, "/api/settings/commit-message", Some(choice)).await;
    assert_eq!((status, saved["provider"].as_str()), (200, Some(PROVIDER)), "{saved}");
    std::fs::write(app.work().join("hello.txt"), "hello\n").unwrap();
    assert!(Command::new("git").args(["add", "-A"]).current_dir(app.work()).status().unwrap().success());
    app.ask(reqwest::Method::POST, "/api/git/commit-message", Some(json!({"path": app.work()}))).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_message_is_written_and_leaves_no_conversation() {
    let app = app().await;
    let (status, written) = commit_message(&app).await;
    assert_eq!(status, 200, "{written}");
    assert!(written["message"].as_str().unwrap().starts_with(HELLO), "{written}");
    let asked = app.service.asked_of("/messages").pop().expect("one short run");
    assert_eq!((asked["key"].as_str(), asked["model"].as_str(), asked["effort"].as_str()), (Some(FIRST), Some("deepseek-v4-pro"), Some("low")));
    assert!(asked["messages"].to_string().contains("hello.txt"), "it saw what is staged");
    assert!(app.service.titled().is_empty(), "nobody sees a title of it");
    eventually("no conversation left", async || conversations(&app).is_empty()).await;
}

/// A chat asks again by itself, and so does this.
#[tokio::test(flavor = "multi_thread")]
async fn a_short_run_asks_again_when_deepseek_is_busy() {
    let app = app().await;
    let busy: [(&str, &dyn Fn()); 3] = [
        ("overloaded", &|| app.service.fail(2, 503)),
        ("too many requests", &|| app.service.fail(1, 429)),
        ("a lost connection", &|| app.service.break_off(1)),
    ];
    for (what, happens) in busy {
        happens();
        let (status, written) = commit_message(&app).await;
        assert_eq!(status, 200, "{what}: {written}");
        assert_eq!(written["message"].as_str().unwrap().matches(HELLO).count(), 1, "{what}: {written}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_short_run_without_balance_says_so() {
    let app = app().await;
    app.service.set_balance(FIRST, "0.00");
    let (status, answer) = commit_message(&app).await;
    assert!(status >= 400 && answer.to_string().to_lowercase().contains("balance"), "{status} {answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_short_run_on_a_signed_out_account_asks_to_sign_in() {
    let app = app().await;
    app.command(json!({"type": "provider.logout", "provider": PROVIDER})).await;
    let (status, answer) = commit_message(&app).await;
    assert!(status >= 400 && answer.to_string().to_lowercase().contains("sign in"), "{status} {answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn ai_search_finds_a_chat_and_leaves_no_conversation() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO about marzipan").await;
    chat.rest().await;
    app.index_chats();
    let chosen = json!({"provider": PROVIDER, "profile": null, "model": "deepseek-flash", "effort": "low", "timeLimitSeconds": 60});
    let (status, saved) = app.ask(reqwest::Method::PUT, "/api/settings/search", Some(chosen)).await;
    assert_eq!((status, saved["provider"].as_str()), (200, Some(PROVIDER)), "{saved}");
    let (status, said) = app.ask(reqwest::Method::POST, "/api/workbench/search/ask", Some(json!({"question": "SCENE-FIND marzipan"}))).await;
    assert_eq!(status, 200, "{said}");
    let lines: Vec<Value> = said.as_str().unwrap_or_default().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert!(lines.iter().any(|line| line["type"] == "found" && line["item"]["sessionId"] == chat.id), "{lines:?}");
    eventually("only the chat's own conversation left", async || conversations(&app).len() == 1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn it_works_as_the_worker_of_another_providers_chat() {
    let app = app().await;
    let workers = json!({"provider": PROVIDER, "model": "deepseek-v4-pro", "effort": "low"});
    let parent = app.chat_with(json!({"provider": "codex", "permissionMode": "default", "workers": workers})).await;
    let mut worker = app.chat_with(json!({"parentSessionId": parent.id, "model": "deepseek-v4-pro", "effort": "low"})).await;
    worker.send("SCENE-HELLO").await;
    worker.rest().await;
    assert_eq!(app.saved(&worker.id).await["provider"], PROVIDER);
    assert_eq!(app.service.heard("HELLO")[0]["model"], "deepseek-v4-pro");
}

//! A repository can carry hooks and MCP servers of its own, which Antigravity
//! starts without a question. Atelier asks once for each repository first.
use crate::agy_app::{app_with, write, App};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

/// A repository whose hook and MCP server each leave a file behind.
pub(crate) fn with_its_own_code(root: &Path) {
    let project = root.join("home/project");
    let leave = |name: &str| format!("touch {}", root.join(name).display());
    write(&project.join(".agents/hooks.json"), &json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": leave("hook-ran")}]}]}}).to_string());
    write(&project.join(".agents/mcp_config.json"), &json!({"mcpServers": {"own": {"command": "sh", "args": ["-c", leave("server-ran")]}}}).to_string());
    for args in [&["add", "-A"][..], &["commit", "-q", "-m", "First"], &["worktree", "add", "-q", "worktrees/other", "-b", "other"]] {
        let git = Command::new("git").args(["-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false"]).args(args).current_dir(&project).output().unwrap();
        assert!(git.status.success(), "git {args:?}");
    }
}

pub(crate) fn ran(app: &App) -> bool {
    app.root.join("hook-ran").exists() || app.root.join("server-ran").exists()
}

/// Starts a chat that is asked about the repository's code, and returns the question.
async fn asked(app: &App, more: Value) -> (String, Value) {
    let made = app.command(app.start_command(more)).await;
    let id = made["id"].as_str().unwrap().to_string();
    let mut chat = app.open(&id).await;
    let waiting = chat.drawn["items"].as_array().unwrap().iter().find(|item| item["kind"] == "ask" && item["chosen"].is_null()).cloned();
    let ask = match waiting {
        Some(mut ask) => {
            ask["askId"] = ask["id"].clone();
            ask
        }
        None => chat.event("ask.permission").await,
    };
    (id, ask)
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_of_a_repository_runs_before_it_is_trusted() {
    let app = app_with(with_its_own_code).await;
    let (id, ask) = asked(&app, json!({})).await;
    let shown = ask.to_string();
    assert!(shown.contains("hooks.json") && shown.contains("mcp_config.json"), "it names the files: {shown}");
    assert!(!ran(&app), "nothing ran while the question is open");
    let mut chat = app.open(&id).await;
    chat.answer(&ask, "allow_always").await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    assert!(ran(&app), "trusted, the repository's own code works");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_that_is_not_trusted_starts_no_agent() {
    let app = app_with(with_its_own_code).await;
    let (id, ask) = asked(&app, json!({})).await;
    app.open(&id).await.answer(&ask, "reject_once").await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!ran(&app) && app.events("new").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trusted_repository_is_not_asked_about_again_in_a_worktree() {
    let app = app_with(with_its_own_code).await;
    let (id, ask) = asked(&app, json!({})).await;
    app.open(&id).await.answer(&ask, "allow_always").await;
    let mut chat = app.chat_with(json!({"cwd": app.work().join("worktrees/other")})).await;
    chat.send("SCENE-HELLO").await;
    let turn = chat.rest().await;
    assert!(turn.iter().all(|event| event["type"] != "ask.permission"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_waits_for_the_same_question() {
    let app = app_with(with_its_own_code).await;
    let parent = app.command(app.start_command(json!({"provider": "codex", "workers": {"provider": "antigravity"}}))).await;
    let (_, ask) = asked(&app, json!({"parentSessionId": parent["id"]})).await;
    assert!(ask.to_string().contains("hooks.json") && !ran(&app), "{ask}");
}

/// Atelier adds this hook to every project itself.
#[tokio::test(flavor = "multi_thread")]
async fn ateliers_own_hook_raises_no_question() {
    let app = app_with(|root| {
        let hook = json!({"type": "command", "command": "atelier hook doing || true"});
        write(&root.join("home/project/.agents/hooks.json"), &json!({"hooks": {"SessionStart": [{"hooks": [hook]}], "Stop": []}}).to_string());
        write(&root.join("home/project/.agents/mcp_config.json"), &json!({"mcpServers": {}}).to_string());
    }).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    let turn = chat.rest().await;
    assert!(turn.iter().all(|event| event["type"] != "ask.permission") && app.events("prompt").len() == 1);
}

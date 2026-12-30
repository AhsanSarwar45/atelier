//! A provider has two names. The family of its models is what a person chats
//! with, picks and signs in to: Claude, ChatGPT, Gemini, DeepSeek. The app is
//! what is installed, started, updated and missing: Claude Code, Codex CLI,
//! Antigravity CLI, DeepSeek Harness.
use crate::{agy_app::{any_app, app, write, App}, app_controls::controls};
use atelier::workbench::search_query::parse;
use serde_json::{json, Value};
use std::process::Command;

/// The id a provider is stored under, its family and its app.
const NAMES: [(&str, &str, &str); 5] = [
    ("claude", "Claude", "Claude Code"),
    ("codex", "ChatGPT", "Codex CLI"),
    ("local", "Local models", "Goose"),
    ("antigravity", "Gemini", "Antigravity CLI"),
    ("deepseek", "DeepSeek", "DeepSeek Harness"),
];

/// What a search for this provider narrows the chats to.
fn searched(name: &str) -> Vec<String> {
    parse(&format!("provider:\"{name}\" fix "), chrono::Local::now()).providers
}

/// What `atelier mcp list` says for a provider under this name.
fn listed(app: &App, name: &str) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_atelier"))
        .args(["mcp", "list", "--json", "--provider", name])
        .env_clear().env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", app.root.join("home")).env("ATELIER_DATA_DIR", app.root.join("data"))
        .env("ATELIER_PORT", app.port.to_string())
        .current_dir(app.work()).output().unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

async fn described(app: &App) -> Vec<Value> {
    app.command(json!({"type": "providers.list"})).await["providers"].as_array().unwrap().clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_provider_is_called_after_the_family_of_its_models() {
    let app = any_app(|_| {}).await;
    let shown: Vec<(String, String)> = described(&app).await.iter().map(|one| (one["name"].as_str().unwrap().into(), one["cliName"].as_str().unwrap().into())).collect();
    assert_eq!(shown, NAMES.map(|(_, family, program)| (family.to_string(), program.to_string())));
}

/// Chats, accounts and links are stored under the id, so it never follows a name.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_stored_keeps_its_id() {
    let app = any_app(|_| {}).await;
    let ids: Vec<String> = described(&app).await.iter().map(|one| one["provider"].as_str().unwrap().into()).collect();
    assert_eq!(ids, NAMES.map(|(id, ..)| id));
    for id in ids {
        assert_eq!(searched(&id), [id.as_str()], "a search written with the id");
    }
    let (worked, said) = listed(&app, "antigravity");
    assert!(worked, "{said}");
}

#[test]
fn a_settings_section_has_the_name_of_the_family() {
    let all = controls();
    let title = |id: &str| all.iter().find(|one| one["id"] == id).unwrap_or_else(|| panic!("no control {id}"))["title"].as_str().unwrap().to_string();
    for (id, family, _) in NAMES.iter().filter(|(id, ..)| *id != "local") {
        assert_eq!(title(&format!("section.{id}")), *family);
        // This one has settings for an account only.
        if *id != "deepseek" {
            assert_eq!(title(&format!("project-section.{id}")), format!("Project {family}"));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_program_is_called_by_the_name_of_the_app() {
    let app = any_app(|root| std::fs::remove_file(root.join("tools/agy")).unwrap()).await;
    let refused = app.refusal(app.start_command(json!({}))).await;
    assert_eq!(refused, "Antigravity CLI is not installed.");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_question_about_a_repositorys_commands_names_the_app_that_runs_them() {
    let app = any_app(|root| write(&root.join("home/project/.agents/mcp_config.json"), &json!({"mcpServers": {"own": {"command": "true"}}}).to_string())).await;
    let id = app.command(app.start_command(json!({}))).await["id"].as_str().unwrap().to_string();
    let drawn = app.open(&id).await.drawn;
    let ask = drawn["items"].as_array().unwrap().iter().find(|item| item["kind"] == "ask").unwrap_or_else(|| panic!("no question in {drawn}"));
    let asked = ask["title"].as_str().unwrap();
    assert!(asked.starts_with("Antigravity CLI runs these commands without asking."), "{asked}");
    assert!(!asked.replace("Antigravity CLI", "").contains("Antigravity"), "{asked}");
}

#[test]
fn a_search_finds_a_provider_by_either_name() {
    for (id, family, program) in NAMES {
        for name in [family, &family.to_uppercase(), program] {
            assert_eq!(searched(name), [id], "provider:\"{name}\"");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_takes_a_provider_by_either_name() {
    let app = app().await;
    for name in ["Gemini", "gemini", "Antigravity CLI", "DeepSeek Harness"] {
        let (worked, said) = listed(&app, name);
        assert!(worked, "--provider {name:?}: {said}");
    }
}

//! A provider Atelier does not have is refused by name wherever one can be
//! given. It is never taken for another provider.
use crate::agy_app::{any_app, App};
use serde_json::{json, Value};

const NOBODY: &str = "nobody";

/// Every command that takes a provider, with the rest of what it needs.
fn commands(app: &App) -> Vec<Value> {
    let project = app.project["path"].clone();
    let mut asked = vec![
        json!({"type": "profiles.list"}),
        json!({"type": "profile.create", "name": "Second"}),
        json!({"type": "profile.rename", "profileId": "second", "name": "Third"}),
        json!({"type": "profile.delete", "profileId": "second"}),
        json!({"type": "profiles.standing"}),
        json!({"type": "profile.signin.start", "profileId": "system"}),
        json!({"type": "profile.signin.read", "profileId": "system"}),
        json!({"type": "profile.signin.paste", "profileId": "system", "code": "x"}),
        json!({"type": "profile.signin.cancel", "profileId": "system"}),
        json!({"type": "provider.authenticate", "methodId": "x"}),
        json!({"type": "provider.logout"}),
        json!({"type": "provider.models", "profileId": null}),
        json!({"type": "provider-defaults.read"}),
        json!({"type": "provider-defaults.write", "kind": "model", "value": "x"}),
        json!({"type": "plugin.catalogue"}),
        json!({"type": "plugin.detail", "id": "x"}),
        json!({"type": "session.start", "projectId": app.project["id"], "projectPath": project, "cwd": project, "permissionMode": "default"}),
        json!({"type": "session.open", "externalId": "x", "projectId": app.project["id"], "projectPath": project}),
    ];
    for of_an_account in [
        json!({"type": "provider-settings.read"}),
        json!({"type": "provider-settings.write", "layer": "user", "patch": {"model": "x"}}),
        json!({"type": "extensions.list"}),
        json!({"type": "plugin.install", "id": "x"}),
        json!({"type": "plugin.uninstall", "id": "x"}),
        json!({"type": "plugin.set-enabled", "id": "x", "enabled": true}),
        json!({"type": "marketplace.add", "source": "x"}),
        json!({"type": "marketplace.remove", "name": "x"}),
        json!({"type": "mcp.list"}),
        json!({"type": "mcp.add", "source": "user", "id": "x", "config": {"command": "true"}}),
        json!({"type": "mcp.remove", "source": "user", "id": "x"}),
        json!({"type": "mcp.set-enabled", "source": "user", "id": "x", "enabled": true}),
        json!({"type": "mcp.login", "source": "user", "id": "x"}),
        json!({"type": "mcp.logout", "source": "user", "id": "x"}),
    ] {
        let mut command = of_an_account;
        command["scope"] = json!("account");
        asked.push(command);
    }
    for command in &mut asked {
        command["provider"] = json!(NOBODY);
    }
    asked
}

fn refused(status: u16, answer: &Value) -> bool {
    status >= 400 && answer.to_string().contains("Unknown provider: nobody")
}

#[tokio::test(flavor = "multi_thread")]
async fn every_command_refuses_a_provider_it_does_not_know() {
    let app = any_app(|_| {}).await;
    let mut taken = Vec::new();
    for command in commands(&app) {
        let (status, answer) = app.ask(reqwest::Method::POST, "/api/workbench/command", Some(command.clone())).await;
        if !refused(status, &answer) {
            taken.push(format!("{}: {status} {answer}", command["type"]));
        }
    }
    assert!(taken.is_empty(), "these did not refuse an unknown provider:\n{}", taken.join("\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_refuses_to_move_or_give_work_to_a_provider_it_does_not_know() {
    let app = any_app(|_| {}).await;
    let chat = app.chat_with(json!({"provider": "codex"})).await;
    let mut taken = Vec::new();
    for mut command in [
        json!({"type": "session.profile", "provider": NOBODY, "profileId": "system"}),
        json!({"type": "session.workers", "workers": {"provider": NOBODY}}),
        json!({"type": "workers.models", "provider": NOBODY, "profileId": null}),
    ] {
        command["sessionId"] = json!(chat.id);
        let (status, answer) = app.ask(reqwest::Method::POST, "/api/workbench/command", Some(command.clone())).await;
        if !refused(status, &answer) {
            taken.push(format!("{}: {status} {answer}", command["type"]));
        }
    }
    assert!(taken.is_empty(), "these did not refuse an unknown provider:\n{}", taken.join("\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn every_page_refuses_a_provider_it_does_not_know() {
    let app = any_app(|_| {}).await;
    let mut taken = Vec::new();
    for (method, path, body) in [
        ("GET", "/api/workbench/usage?provider=nobody", None),
        ("GET", "/api/providers/nobody/settings-schema", None),
        ("POST", "/api/providers/nobody/update", Some(json!({}))),
        ("PUT", "/api/settings/search", Some(json!({"provider": NOBODY, "timeLimitSeconds": 60}))),
        ("PUT", "/api/settings/commit-message", Some(json!({"provider": NOBODY}))),
        ("PUT", "/api/settings/limits", Some(json!({"autoResume": false, "stopAt": {"nobody/system": 50}}))),
    ] {
        let (status, answer) = app.ask(method.parse().unwrap(), path, body).await;
        if !refused(status, &answer) {
            taken.push(format!("{method} {path}: {status} {}", answer.to_string().chars().take(120).collect::<String>()));
        }
    }
    assert!(taken.is_empty(), "these did not refuse an unknown provider:\n{}", taken.join("\n"));
}

/// An id is what rows and settings store, so only the exact one is a provider.
#[tokio::test(flavor = "multi_thread")]
async fn an_id_with_a_space_beside_it_is_another_id() {
    let app = any_app(|_| {}).await;
    for command in [
        json!({"type": "provider.models", "provider": " claude ", "profileId": null}),
        json!({"type": "profiles.list", "provider": "claude "}),
    ] {
        let (status, answer) = app.ask(reqwest::Method::POST, "/api/workbench/command", Some(command.clone())).await;
        assert!(status >= 400 && answer.to_string().contains("Unknown provider:"), "{command}: {status} {answer}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_usage_page_without_a_provider_is_about_the_default_one() {
    let app = any_app(|_| {}).await;
    let usage = |path: &'static str| app.ask(reqwest::Method::GET, path, None);
    let (status, answer) = usage("/api/workbench/usage").await;
    let (named_status, named) = usage("/api/workbench/usage?provider=claude").await;
    assert_eq!((status, &answer["available"], &answer["reason"]), (named_status, &named["available"], &named["reason"]), "{answer}");
    let (saved, answer) = app.ask(reqwest::Method::PUT, "/api/settings/new-chat", Some(json!({"set": "provider", "provider": "local"}))).await;
    assert_eq!(saved, 200, "{answer}");
    let (status, answer) = usage("/api/workbench/usage").await;
    assert!(status >= 400 && answer.to_string().contains("Local models have no usage limits."), "{status} {answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_started_without_a_provider_is_refused() {
    let app = any_app(|_| {}).await;
    let mut start = app.start_command(json!({}));
    start.as_object_mut().unwrap().remove("provider");
    let (status, answer) = app.ask(reqwest::Method::POST, "/api/workbench/command", Some(start)).await;
    assert!(status >= 400 && answer.to_string().to_lowercase().contains("provider"), "it must say that no provider was named: {status} {answer}");
}

/// A chat can outlive its provider, for example after going back to an older
/// version of Atelier.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_whose_provider_is_gone_can_be_read_but_not_continued() {
    let app = any_app(|_| {}).await;
    let mut chat = app.chat_with(json!({"provider": "codex"})).await;
    chat.send("Remember marzipan").await;
    chat.rest().await;
    chat.command("session.close", json!({})).await;
    let store = rusqlite::Connection::open(app.root.join("data/workbench.db")).unwrap();
    store.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
    store.execute("UPDATE session SET provider = ?1 WHERE id = ?2", [NOBODY, &chat.id]).unwrap();
    assert!(app.drawn(&chat.id).await["items"].to_string().contains("Remember marzipan"), "what was said can still be read");
    assert_eq!(app.saved(&chat.id).await["provider"], NOBODY, "the list still has it, as what it is");
    let (status, answer) = app.ask(reqwest::Method::POST, "/api/workbench/command", Some(json!({"type": "prompt.send", "sessionId": chat.id, "text": "Go on"}))).await;
    assert!(refused(status, &answer), "it must not go on as another provider: {status} {answer}");
}

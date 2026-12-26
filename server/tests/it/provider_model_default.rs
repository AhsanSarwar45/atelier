//! The starred default model keeps meaning the model it was starred on when a
//! provider CLI changes, for every provider. The star, the model a new chat
//! runs and the name shown for it are one answer, so they cannot disagree.
//!
//! `provider-defaults.read` answers with `defaultModel`: the row of the model
//! menu the default is on (`value`), the exact model that row runs
//! (`resolvedModel`) and its name (`displayName`). A new chat runs the same.
use super::provider_model_lists::{app, eventually, App};
use serde_json::{json, Value};

/// `smart` is an alias: the provider points it at its newest model.
fn before() -> Value {
    json!([{"value": "default", "resolvedModel": "smart-1"}, {"value": "smart", "resolvedModel": "smart-1"}, "small-1"])
}

fn after() -> Value {
    json!([{"value": "default", "resolvedModel": "smart-1"}, {"value": "smart", "resolvedModel": "smart-2"}, "smart-1", "small-1"])
}

impl App {
    async fn star(&self, provider: &str, model: &str) {
        self.command(json!({"type": "provider-defaults.write", "provider": provider, "kind": "model", "value": model})).await;
    }

    async fn default_model(&self, provider: &str) -> Value {
        self.command(json!({"type": "provider-defaults.read", "provider": provider})).await["defaultModel"].clone()
    }

    /// The exact model the chat's next message runs on.
    async fn runs(&self, chat: &str) -> String {
        let prompts = || self.agents().into_iter().filter(|entry| entry["event"] == "prompt").collect::<Vec<_>>();
        let sent = prompts().len();
        self.command(json!({"type": "prompt.send", "sessionId": chat, "text": "hello"})).await;
        eventually("the message run", async || prompts().len() > sent).await;
        prompts()[sent]["model"].as_str().unwrap().to_string()
    }

    /// Installs the CLI and waits until the app's lists come from it.
    async fn update_to(&self, chat: &str, provider: &str, models: Value) {
        let values: Vec<String> = models.as_array().unwrap().iter()
            .map(|model| model["value"].as_str().or(model.as_str()).unwrap().to_string()).collect();
        self.install_rows(provider, &models);
        eventually("the new models", async || self.worker_models(chat, provider).await == values).await;
    }
}

fn row(value: &str, resolved: &str, name: &str) -> Value {
    json!({"value": value, "resolvedModel": resolved, "displayName": name})
}

async fn a_starred_alias_stays_on_its_model(provider: &str) {
    let app = app().await;
    app.install_rows(provider, &before());
    let started_before = app.chat(provider).await;
    app.star(provider, "smart").await;
    assert_eq!(app.default_model(provider).await, row("smart", "smart-1", "smart-1"), "the star is on the row it was put on");
    let starred_before = app.chat(provider).await;
    assert_eq!(app.runs(&starred_before).await, "smart-1");

    app.update_to(&started_before, provider, after()).await;

    assert_eq!(app.default_model(provider).await, row("smart-1", "smart-1", "smart-1"), "the star follows its model to that model's row");
    let new_chat = app.chat(provider).await;
    assert_eq!(app.runs(&new_chat).await, "smart-1", "a new chat runs the starred model");
    assert_eq!(app.runs(&starred_before).await, "smart-1", "a chat started on the starred model stays on it");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_starred_claude_model_stays_the_default() {
    a_starred_alias_stays_on_its_model("claude").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_starred_codex_model_stays_the_default() {
    a_starred_alias_stays_on_its_model("codex").await;
}

/// A window reads the default again the moment it is told of the update. The
/// answer has to come from the new CLI even when the old one had just turned
/// down another request: this agent has no list of saved chats to give.
#[tokio::test(flavor = "multi_thread")]
async fn the_default_read_as_soon_as_a_window_is_told_comes_from_the_new_cli() {
    let app = app().await;
    app.install_rows("claude", &before());
    app.chat("claude").await;
    app.star("claude", "smart").await;
    let mut window = app.window().await;
    app.list_saved_chats().await;

    app.install_rows("claude", &after());
    assert_eq!(window.models_change().await["key"], "claude");
    assert_eq!(app.default_model("claude").await, row("smart-1", "smart-1", "smart-1"));
}

/// A default the user wrote in the provider's own settings may be an alias on
/// purpose. It keeps following the provider, and the star shows where to.
#[tokio::test(flavor = "multi_thread")]
async fn an_alias_from_the_providers_own_settings_is_starred_on_the_model_it_runs() {
    let app = app().await;
    app.install_rows("claude", &before());
    let settings = app.home().join(".claude/settings.json");
    let written = "{\"model\":\"smart[1m]\"}\n";
    std::fs::write(&settings, written).unwrap();
    let chat = app.chat("claude").await;
    assert_eq!(app.default_model("claude").await, row("smart", "smart-1", "smart-1"));

    app.update_to(&chat, "claude", after()).await;

    assert_eq!(app.default_model("claude").await, row("smart", "smart-2", "smart-2"));
    let new_chat = app.chat("claude").await;
    assert_eq!(app.runs(&new_chat).await, "smart-2", "the star and the new chat agree");
    assert_eq!(std::fs::read_to_string(settings).unwrap(), written, "the user's own settings are left alone");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_default_the_update_removed_is_starred_on_the_model_new_chats_use() {
    let app = app().await;
    app.install_rows("codex", &json!(["big-1", "small-1"]));
    let chat = app.chat("codex").await;
    app.star("codex", "big-1").await;
    app.update_to(&chat, "codex", json!(["big-2", "small-1"])).await;

    let starred = app.default_model("codex").await;
    let new_chat = app.chat("codex").await;
    assert_eq!(starred["resolvedModel"], app.runs(&new_chat).await, "the star is on what a new chat runs");
    assert_eq!(starred, row("big-2", "big-2", "big-2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn with_nothing_starred_the_default_is_the_recommended_model() {
    let app = app().await;
    app.install_rows("claude", &after());
    let chat = app.chat("claude").await;
    let starred = app.default_model("claude").await;
    assert_eq!(starred["value"], "default", "the recommended row has the star: {starred}");
    assert_eq!(starred["resolvedModel"], app.runs(&chat).await);
}

/// Every reader of a list can tell which exact model a row runs.
#[tokio::test(flavor = "multi_thread")]
async fn every_row_names_the_exact_model_it_runs() {
    let app = app().await;
    app.install_rows("claude", &after());
    app.chat("claude").await;
    let list = app.command(json!({"type": "provider.models", "provider": "claude", "profileId": null})).await;
    let exact: Vec<&str> = list["models"].as_array().unwrap().iter().filter_map(|model| model["resolvedModel"].as_str()).collect();
    assert_eq!(exact, ["smart-1", "smart-2", "smart-1", "small-1"]);
}

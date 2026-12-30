//! The marketplaces a user adds to Antigravity, where Google lets the account
//! add any: adding one, installing from it and removing it.
use crate::agy_app::{app_with, eventually, read_json, write, App, PROVIDER};
use serde_json::{json, Value};
use std::path::Path;

const NAME: &str = "custom-me-market";

/// `me/market` can be added and offers one plugin.
fn with_a_repository(root: &Path) {
    write(&root.join("agy/marketplaces.json"), &json!({"me/market": {"displayName": "my-market", "plugins": [{"name": "hello", "description": "Says hello"}]}}).to_string());
}

/// Its MCP server would start with any server that reads the account's file.
fn with_an_mcp_server(root: &Path) {
    with_a_repository(root);
    write(&root.join("home/.gemini/config/mcp_config.json"), r#"{"mcpServers":{"notes":{"serverUrl":"https://notes.example/mcp"}}}"#);
    write(&root.join("home/.gemini/config/config.json"), r#"{"plugins":{},"someday":{"new":true}}"#);
}

fn marketplaces(listed: &Value) -> Value {
    listed["kinds"].as_array().unwrap().iter().find(|kind| kind["kind"] == "marketplaces").unwrap_or_else(|| panic!("no marketplaces: {listed}")).clone()
}

fn names(marketplaces: &Value) -> Vec<String> {
    marketplaces["items"].as_array().unwrap().iter().map(|item| item["name"].as_str().unwrap().to_string()).collect()
}

async fn offered(app: &App) -> Vec<(String, bool)> {
    let catalogue = app.account("plugin.catalogue", json!({})).await;
    catalogue["entries"].as_array().unwrap().iter().map(|entry| (entry["id"].as_str().unwrap().to_string(), entry["installed"] == true)).collect()
}

/// Every local server Atelier started has ended, and its folder is gone.
async fn no_server_is_left(app: &App) {
    eventually("the end of the servers Atelier started", async || app.events("server-stopped").len() == app.events("server-started").len()).await;
    for server in app.events("server-started") {
        assert!(!Path::new(server["root"].as_str().unwrap()).exists(), "its folder is left: {server}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_marketplace_is_added_and_removed() {
    let app = app_with(with_an_mcp_server).await;
    let before = marketplaces(&app.account("extensions.list", json!({})).await);
    assert!(before["add"]["title"].is_string() && !names(&before).contains(&"my-market".to_string()), "{before}");
    assert!(app.events("server-started").iter().all(|server| server["servers"] == json!({})), "looking starts no MCP server");
    let now = marketplaces(&app.account("marketplace.add", json!({"source": "me/market"})).await);
    let added = now["items"].as_array().unwrap().iter().find(|item| item["name"] == "my-market").unwrap_or_else(|| panic!("it is not listed: {now}"));
    assert_eq!((added["id"].as_str(), added["origin"].as_str(), added.get("removable")), (Some(NAME), Some("https://github.com/me/market.git"), None), "{added}");
    let file = app.gemini().join("config/config.json");
    let held = read_json(&file);
    assert_eq!((held["marketplaces"][NAME]["displayName"].as_str(), &held["someday"]), (Some("my-market"), &json!({"new": true})), "in the account's own file, beside what was there: {held}");
    let now = marketplaces(&app.account("marketplace.remove", json!({"name": NAME})).await);
    assert!(!names(&now).contains(&"my-market".to_string()), "{now}");
    assert_eq!(read_json(&file)["marketplaces"], json!({}));
    no_server_is_left(&app).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_of_an_added_marketplace_is_installed() {
    let app = app_with(with_a_repository).await;
    app.account("marketplace.add", json!({"source": "me/market"})).await;
    let hello = format!("hello@{NAME}");
    assert_eq!(offered(&app).await, [(hello.clone(), false)]);
    app.account("plugin.install-from-catalogue", json!({"id": hello, "known": true})).await;
    assert_eq!(app.events("plugin-installed").len(), 1);
    assert_eq!(offered(&app).await, [(hello.clone(), true)]);
    let listed = app.account("extensions.list", json!({})).await;
    let plugins = listed["kinds"].as_array().unwrap().iter().find(|kind| kind["kind"] == "plugins").unwrap()["items"].clone();
    assert_eq!((plugins[0]["name"].as_str(), plugins[0]["marketplace"].as_str()), (Some("hello"), Some("my-market")), "{plugins}");
    no_server_is_left(&app).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_marketplace_that_cannot_be_added_says_why() {
    let app = app_with(with_a_repository).await;
    let add = |source: &str| json!({"type": "marketplace.add", "provider": PROVIDER, "scope": "account", "source": source});
    let refused = app.refusal(add("me/none")).await;
    assert!(refused.contains("Repository not found at https://github.com/me/none.git") && !refused.contains("error ID") && !refused.contains("invalid_argument"), "{refused}");
    app.command(add("me/market")).await;
    let refused = app.refusal(add("me/market")).await;
    assert!(refused.contains("already added") && !refused.contains("already_exists"), "{refused}");
    no_server_is_left(&app).await;
}

/// Google decides which accounts may.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_that_may_not_add_marketplaces_says_so() {
    let app = app_with(|root| {
        with_a_repository(root);
        write(&root.join("agy/marketplaces.off"), "");
    }).await;
    let listed = marketplaces(&app.account("extensions.list", json!({})).await);
    assert_eq!((listed.get("add"), listed["cannotAdd"].as_str()), (None, Some("Google does not let this account add marketplaces.")), "{listed}");
    no_server_is_left(&app).await;
}

/// Without an answer from Google the program refuses everyone.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_whose_rights_are_not_known_can_try() {
    let app = app_with(|root| {
        with_a_repository(root);
        write(&root.join("agy/flags.unread"), "");
    }).await;
    let listed = marketplaces(&app.account("extensions.list", json!({})).await);
    assert!(listed["add"]["title"].is_string() && listed.get("cannotAdd").is_none(), "{listed}");
    no_server_is_left(&app).await;
}

//! Signing in to an MCP server for Antigravity. `agy` has no command for it:
//! a local server of its own does it, which Atelier starts for one sign-in in a
//! folder apart, so nothing the user runs or configured is touched.
use crate::agy_app::{app_with, eventually, read_json, write, App};
use serde_json::{json, Value};
use std::path::Path;

const NOTES: &str = "https://notes.example.com/mcp";
const TOKENS: &str = "antigravity-cli/mcp_oauth_tokens.json";
/// Another server's sign-in, which must stay.
const OTHER: &str = r#"{"https://other.example.com/mcp": {"token": {"access_token": "kept"}}}"#;

fn servers(root: &Path) {
    let gemini = root.join("home/.gemini");
    write(&gemini.join("config/mcp_config.json"), &json!({"mcpServers": {
        "notes": {"serverUrl": NOTES}, "public": {"serverUrl": "https://example.com/open"}, "local": {"command": "true"},
    }}).to_string());
    write(&gemini.join(TOKENS), OTHER);
}

fn row<'a>(listed: &'a Value, id: &str) -> &'a Value {
    listed["servers"].as_array().unwrap().iter().find(|server| server["id"] == id).unwrap_or_else(|| panic!("no {id} in {listed}"))
}

fn offers(server: &Value, action: &str) -> bool {
    server["actions"].as_array().unwrap().iter().any(|offered| offered == action)
}

fn body(kind: &str, more: Value) -> Value {
    let mut body = json!({"type": kind, "provider": "antigravity", "scope": "account"});
    body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    body
}

/// Starts to sign in and returns the page.
async fn begun(app: &App, id: &str) -> String {
    let started = app.account("mcp.login", json!({"id": id})).await;
    assert_eq!(started["asksForCode"], true, "{started}");
    started["url"].as_str().filter(|url| url.starts_with("https://sign-in.example/authorize?")).unwrap_or_else(|| panic!("no page in {started}")).to_string()
}

async fn no_server_is_left(app: &App) {
    eventually("the end of the servers Atelier started", async || {
        !app.events("server-started").is_empty() && app.events("server-stopped").len() == app.events("server-started").len()
    }).await;
    for server in app.events("server-started") {
        assert!(!Path::new(server["root"].as_str().unwrap()).exists(), "its folder is left: {server}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_server_is_signed_in_to_and_out_of() {
    let app = app_with(servers).await;
    let config = std::fs::read(app.gemini().join("config/mcp_config.json")).unwrap();
    let listed = app.account("mcp.list", json!({})).await;
    assert!(offers(row(&listed, "notes"), "signIn") && !offers(row(&listed, "local"), "signIn"), "{listed}");
    assert!(row(&listed, "notes")["auth"].is_null(), "whether it needs a sign-in is not known: {listed}");

    begun(&app, "notes").await;
    let listed = app.account("mcp.login.code", json!({"id": "notes", "code": "code-for-mcp"})).await;
    let notes = row(&listed, "notes");
    assert_eq!((notes["auth"].as_str(), offers(notes, "signOut")), (Some("signedIn"), true), "{notes}");
    let kept = read_json(&app.gemini().join(TOKENS));
    assert!(kept[NOTES].is_object() && kept["https://other.example.com/mcp"]["token"]["access_token"] == "kept", "the sign-ins of the account");
    assert_eq!(app.events("server-started")[0]["servers"], json!({"notes": NOTES}), "it knows only the server to sign in to");
    no_server_is_left(&app).await;

    app.account("mcp.logout", json!({"id": "notes"})).await;
    let listed = app.account("mcp.list", json!({})).await;
    assert!(offers(row(&listed, "notes"), "signIn"), "{listed}");
    let kept = read_json(&app.gemini().join(TOKENS));
    assert!(kept[NOTES].is_null() && kept["https://other.example.com/mcp"].is_object(), "only its own sign-in is removed");
    no_server_is_left(&app).await;
    assert_eq!(std::fs::read(app.gemini().join("config/mcp_config.json")).unwrap(), config, "the user's file is left alone");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_code_for_an_mcp_server_can_be_corrected() {
    let app = app_with(servers).await;
    let page = begun(&app, "notes").await;
    let why = app.refusal(body("mcp.login.code", json!({"id": "notes", "code": "wrong"}))).await;
    assert!(why.contains("invalid_grant"), "the reason it was refused: {why}");
    assert_eq!(begun(&app, "notes").await, page, "the page the user has open still counts");
    // The browser may show the whole address it was sent back to.
    let address = "http://127.0.0.1:41999/callback?state=abc&code=code-for-mcp&scope=read";
    let listed = app.account("mcp.login.code", json!({"id": "notes", "code": address})).await;
    assert_eq!(row(&listed, "notes")["auth"], "signedIn", "{listed}");
    assert_eq!(app.events("server-started").len(), 1);
    no_server_is_left(&app).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_projects_mcp_server_can_be_signed_in_to() {
    let app = app_with(|root| {
        write(&root.join("home/project/.agents/mcp_config.json"), &json!({"mcpServers": {"board": {"serverUrl": "https://board.example.com/mcp"}}}).to_string());
    }).await;
    let started = app.in_project("mcp.login", json!({"id": "board"})).await;
    assert!(started["url"].as_str().is_some_and(|url| url.starts_with("https://sign-in.example/")), "{started}");
    let listed = app.in_project("mcp.login.code", json!({"id": "board", "code": "code-for-mcp"})).await;
    assert_eq!(row(&listed, "board")["auth"], "signedIn", "{listed}");
    no_server_is_left(&app).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_mcp_sign_in_leaves_nothing_running() {
    let app = app_with(servers).await;
    begun(&app, "notes").await;
    app.account("mcp.login.cancel", json!({"id": "notes"})).await;
    no_server_is_left(&app).await;
    let why = app.refusal(body("mcp.login.code", json!({"id": "notes", "code": "code-for-mcp"}))).await;
    assert!(why.contains("Start the sign-in again"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_server_without_a_sign_in_says_so() {
    let app = app_with(servers).await;
    let why = app.refusal(body("mcp.login", json!({"id": "public"}))).await;
    assert_eq!(why, "public does not support OAuth sign-in.");
    no_server_is_left(&app).await;
}

/// The local server needs the account's own login.
#[tokio::test(flavor = "multi_thread")]
async fn a_signed_out_account_is_told_to_sign_in_first() {
    let app = app_with(|root| {
        servers(root);
        std::fs::remove_file(root.join("agy/keyring.json")).unwrap();
    }).await;
    let why = app.refusal(body("mcp.login", json!({"id": "notes"}))).await;
    assert!(why.contains("is signed out") && !why.contains("agy login"), "{why}");
}

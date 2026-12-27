//! Antigravity's own files as Atelier shows and changes them: settings, MCP
//! servers, plugins and instruction files.
use crate::agy_app::{app, app_with, read_json, write, PROVIDER};
use serde_json::{json, Value};

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_setting_leaves_the_rest_of_the_file_alone() {
    let app = app_with(|root| write(&root.join("home/.gemini/antigravity-cli/settings.json"), r#"{"model":"gemini-4-neon","someday":{"new":true}}"#)).await;
    let read = app.account("provider-settings.read", json!({})).await;
    let layer = read["files"][0]["layer"].clone();
    assert_eq!((read["files"].as_array().unwrap().len(), read["files"][0]["value"]["model"].as_str()), (1, Some("gemini-4-neon")), "{read}");
    app.account("provider-settings.write", json!({"layer": layer, "patch": {"model": "gemini-4-carbon"}})).await;
    assert_eq!(read_json(&app.gemini().join("antigravity-cli/settings.json")), json!({"model": "gemini-4-carbon", "someday": {"new": true}}));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_broken_settings_file_is_reported_and_not_replaced() {
    let app = app_with(|root| write(&root.join("home/.gemini/antigravity-cli/settings.json"), "{ not json")).await;
    app.refusal(json!({"type": "provider-settings.write", "provider": PROVIDER, "scope": "account", "layer": "user", "patch": {"model": "gemini-4-carbon"}})).await;
    assert_eq!(std::fs::read_to_string(app.gemini().join("antigravity-cli/settings.json")).unwrap(), "{ not json");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_settings_pages_come_from_the_adapter() {
    let app = app().await;
    let schema = app.get(&format!("/api/providers/{PROVIDER}/settings-schema")).await;
    assert!(schema.to_string().contains("\"permissions"), "{schema}");
}

#[tokio::test(flavor = "multi_thread")]
async fn mcp_servers_are_added_disabled_and_removed_in_antigravitys_format() {
    let app = app_with(|root| write(&root.join("home/.gemini/config/mcp_config.json"), r#"{"mcpServers":{"kept":{"command":"true"}}}"#)).await;
    let file = app.gemini().join("config/mcp_config.json");
    app.account("mcp.add", json!({"source": "user", "id": "notes", "config": {"command": "echo", "args": ["hi"]}})).await;
    app.account("mcp.add", json!({"source": "user", "id": "remote", "config": {"type": "http", "url": "https://example.com/mcp"}})).await;
    let held = read_json(&file);
    assert_eq!(held["mcpServers"]["notes"], json!({"command": "echo", "args": ["hi"]}));
    assert_eq!(held["mcpServers"]["remote"], json!({"serverUrl": "https://example.com/mcp"}));

    let listed = app.account("mcp.set-enabled", json!({"source": "user", "id": "notes", "enabled": false})).await;
    let of = |id: &str| listed["servers"].as_array().unwrap().iter().find(|server| server["id"] == id).cloned().unwrap_or(Value::Null);
    assert_eq!((of("notes")["enabled"].as_bool(), of("kept")["enabled"].as_bool()), (Some(false), Some(true)), "{listed}");
    assert_eq!(of("remote")["url"], "https://example.com/mcp", "{listed}");
    assert_eq!(read_json(&file)["mcpServers"]["notes"]["disabled"], true);

    app.account("mcp.remove", json!({"source": "user", "id": "notes"})).await;
    app.account("mcp.remove", json!({"source": "user", "id": "remote"})).await;
    assert_eq!(read_json(&file), json!({"mcpServers": {"kept": {"command": "true"}}}));
}

#[tokio::test(flavor = "multi_thread")]
async fn plugins_are_installed_disabled_and_uninstalled() {
    let app = app().await;
    let plugins = async || {
        let kinds = app.account("extensions.list", json!({})).await["kinds"].clone();
        kinds.as_array().unwrap().iter().find(|kind| kind["kind"] == "plugins").expect("its plugins")["items"].clone()
    };
    assert_eq!(plugins().await, json!([]));
    app.account("plugin.install", json!({"id": "https://example.com/greeter"})).await;
    let held = plugins().await;
    assert_eq!((held[0]["name"].as_str(), held[0]["version"].as_str(), held[0]["enabled"].as_bool()), (Some("greeter"), Some("1.2.0"), Some(true)), "{held}");
    app.account("plugin.set-enabled", json!({"id": held[0]["id"], "enabled": false})).await;
    assert_eq!(plugins().await[0]["enabled"], false);
    app.account("plugin.uninstall", json!({"id": held[0]["id"]})).await;
    assert_eq!(plugins().await, json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn its_instruction_files_can_be_written_and_reach_the_right_folder() {
    let app = app().await;
    let project = app.project["path"].as_str().unwrap().to_string();
    let files = app.command(json!({"type": "agent-files.list", "projectPath": project})).await;
    let ours: Vec<String> = files["creatable"].as_array().unwrap().iter().chain(files["files"].as_array().unwrap())
        .filter(|file| file["provider"] == PROVIDER).map(|file| file["path"].as_str().unwrap().to_string()).collect();
    let personal = app.gemini().join("GEMINI.md").to_str().unwrap().to_string();
    assert!(ours.contains(&personal) && ours.contains(&format!("{project}/GEMINI.md")), "{ours:?}");
    app.command(json!({"type": "agent-files.write", "path": personal, "content": "Be brief.", "projectPath": project})).await;
    assert_eq!(std::fs::read_to_string(personal).unwrap(), "Be brief.");
}

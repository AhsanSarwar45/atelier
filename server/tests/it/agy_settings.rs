//! Antigravity's own files as Atelier shows and changes them: settings, MCP
//! servers, plugins and instruction files.
use crate::agy_app::{app, app_with, of_type, read_json, text, write, App, Chat, PROVIDER};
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

/// The settings file holds both in one value.
#[tokio::test(flavor = "multi_thread")]
async fn a_default_model_and_its_effort_are_two_settings() {
    let app = app().await;
    let file = app.gemini().join("antigravity-cli/settings.json");
    let set = async |kind: &str, value: Value| {
        app.command(json!({"type": "provider-defaults.write", "provider": PROVIDER, "kind": kind, "value": value})).await
    };
    set("model", json!("gemini-4-neon")).await;
    let now = set("effort", json!("low")).await;
    assert_eq!((&now["model"], &now["effort"]), (&json!("Gemini Neon"), &json!("low")), "{now}");
    assert_eq!(read_json(&file)["model"], "Gemini Neon (Low)");
    let now = set("model", Value::Null).await;
    assert_eq!((&now["model"], &now["effort"], &now["defaultModel"]["value"]), (&Value::Null, &Value::Null, &json!("gemini-4-neon")), "{now}");
    assert_eq!(read_json(&file)["model"], Value::Null);
    assert!(app.refusal(json!({"type": "provider-defaults.write", "provider": PROVIDER, "kind": "model"})).await.contains("value"));
}

/// Not every model has every effort, and the last chat may have run another.
#[tokio::test(flavor = "multi_thread")]
async fn the_default_effort_is_one_of_the_default_models() {
    let app = app().await;
    let efforts = async |model: Value| {
        let lists = app.command(json!({"type": "provider.models", "provider": PROVIDER, "profileId": null, "model": model})).await;
        assert!(!lists["models"].as_array().unwrap().is_empty(), "{lists}");
        lists["efforts"].as_array().unwrap().iter().map(|effort| effort["value"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(efforts(Value::Null).await, ["low", "medium", "high", "xhigh"], "of the model the account starts on");
    assert_eq!(efforts(json!("gemini-4-carbon")).await, ["low", "medium", "high"]);
    assert_eq!(efforts(json!("gemini-pro-orchestrator")).await, [""; 0]);
    let default = |kind: &str, value: &str| json!({"type": "provider-defaults.write", "provider": PROVIDER, "kind": kind, "value": value});
    app.command(default("model", "gemini-4-carbon")).await;
    let refused = app.refusal(default("effort", "xhigh")).await;
    assert!(refused.contains("Gemini Carbon"), "{refused}");
    let file = app.gemini().join("antigravity-cli/settings.json");
    assert_eq!(read_json(&file)["model"], "Gemini Carbon (High)");
    app.command(default("model", "gemini-4-neon")).await;
    app.command(default("effort", "xhigh")).await;
    assert_eq!(read_json(&file)["model"], "Gemini Neon (Extra)");
}

/// The mode of the provider that turns off permission requests.
const NEVER_ASKS: &str = "skip-permissions";

async fn set_default_mode(app: &App, account: &Value, mode: Value) -> Value {
    app.command(json!({"type": "provider-defaults.write", "provider": PROVIDER, "profileId": account, "kind": "permission", "value": mode})).await["permissionMode"].clone()
}

async fn default_mode(app: &App, account: &Value) -> Value {
    app.command(json!({"type": "provider-defaults.read", "provider": PROVIDER, "profileId": account})).await["permissionMode"].clone()
}

/// A new chat for which nobody chose a mode.
async fn new_chat(app: &App) -> Chat<'_> {
    let mut start = app.start_command(json!({}));
    start.as_object_mut().unwrap().remove("permissionMode");
    let made = app.command(start).await;
    app.open(made["id"].as_str().unwrap()).await
}

/// Its settings file can turn the requests off only for every chat at once,
/// so the default is kept by the app and the file stays as it is.
#[tokio::test(flavor = "multi_thread")]
async fn new_chats_can_start_in_the_mode_that_never_asks() {
    let app = app().await;
    let mut before = app.chat().await;
    assert_eq!(set_default_mode(&app, &Value::Null, json!(NEVER_ASKS)).await, NEVER_ASKS);
    assert_eq!(default_mode(&app, &Value::Null).await, NEVER_ASKS);

    let mut chat = new_chat(&app).await;
    assert_eq!(chat.drawn["permissionMode"], NEVER_ASKS, "{}", chat.drawn);
    chat.send("SCENE-TWOCOMMANDS").await;
    let turn = chat.rest().await;
    assert!(of_type(&turn, "ask.permission").is_empty() && text(&turn) == "Two commands ran.");

    assert!(!app.gemini().join("antigravity-cli/settings.json").exists());
    before.send("SCENE-TWOCOMMANDS").await;
    before.event("ask.permission").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_default_mode_is_the_last_one_chosen_for_the_account() {
    let app = app().await;
    let computer = Value::Null;
    for (chosen, starts_in) in [(json!("plan"), "plan"), (Value::Null, "default")] {
        set_default_mode(&app, &computer, json!(NEVER_ASKS)).await;
        assert_eq!(set_default_mode(&app, &computer, chosen.clone()).await, chosen);
        assert_eq!(default_mode(&app, &computer).await, chosen);
        assert_eq!(new_chat(&app).await.drawn["permissionMode"], starts_in);
    }

    let add = async || app.command(json!({"type": "profile.create", "provider": PROVIDER, "name": "Second"})).await["profile"]["id"].clone();
    let second = add().await;
    set_default_mode(&app, &second, json!(NEVER_ASKS)).await;
    assert_eq!((default_mode(&app, &computer).await, default_mode(&app, &second).await), (Value::Null, json!(NEVER_ASKS)));
    app.command(json!({"type": "profile.delete", "provider": PROVIDER, "profileId": second})).await;
    assert_eq!(add().await, second, "the new account gets the id of the removed one");
    assert_eq!(default_mode(&app, &second).await, Value::Null, "but not its default");
}

/// The settings page and the menu of a chat offer the same modes by the same names.
#[tokio::test(flavor = "multi_thread")]
async fn the_starting_mode_can_be_every_mode_of_the_menu() {
    let app = app().await;
    let offered = app.command(json!({"type": "providers.list"})).await;
    let about = offered["providers"].as_array().unwrap().iter().find(|provider| provider["provider"] == PROVIDER).unwrap();
    let named = |rows: &Value, id: &str| rows.as_array().unwrap().iter().map(|row| (row[id].clone(), row["label"].clone())).collect::<Vec<_>>();
    let schema = app.get(&format!("/api/providers/{PROVIDER}/settings-schema")).await;
    let settings: Vec<&Value> = schema["pages"].as_array().unwrap().iter()
        .flat_map(|page| page["groups"].as_array().unwrap()).flat_map(|group| group["settings"].as_array().unwrap()).collect();
    let mode = settings.iter().find(|setting| setting["label"] == "Starting mode").expect("the setting");
    assert_eq!(named(&mode["control"]["choices"], "value"), named(&about["modes"], "id"));
    assert_eq!(mode["default"], "permission", "read and saved as the default of the account");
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

#[tokio::test(flavor = "multi_thread")]
async fn a_projects_mcp_servers_are_kept_in_the_project() {
    let app = app().await;
    let (file, of_account) = (app.work().join(".agents/mcp_config.json"), app.gemini().join("config/mcp_config.json"));
    app.in_project("mcp.add", json!({"source": "project", "id": "notes", "config": {"command": "true"}})).await;
    assert_eq!(read_json(&file), json!({"mcpServers": {"notes": {"command": "true"}}}));
    assert!(!of_account.exists(), "other projects do not get it");
    app.in_project("mcp.set-enabled", json!({"source": "project", "id": "notes", "enabled": false})).await;
    assert_eq!(read_json(&file)["mcpServers"]["notes"]["disabled"], true);
    app.in_project("mcp.set-enabled", json!({"source": "project", "id": "notes", "enabled": true})).await;
    let listed = app.in_project("mcp.list", json!({})).await;
    assert_eq!((listed["servers"][0]["id"].as_str(), listed["servers"][0]["source"].as_str(), listed["servers"][0]["enabled"].as_bool()), (Some("notes"), Some("project"), Some(true)), "{listed}");
    app.in_project("mcp.remove", json!({"source": "project", "id": "notes"})).await;
    assert_eq!(read_json(&file), json!({"mcpServers": {}}));
}

const MARKETPLACE: &str = r#"# Marketplace

### Greeter

Google

Developer Tools

Says hello.

[Open in Antigravity](antigravity://customizations/marketplaces/antigravity-plugins-official/plugins/greeter "Open Greeter")

### Sentry

Partner

Monitoring

Find and fix errors.

[Open in Antigravity](antigravity://customizations/marketplaces/antigravity-plugins-partners/plugins/sentry "Open Sentry")
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_of_the_marketplace_is_shown_and_installed() {
    let app = app_with(|root| write(&root.join("agy/marketplace.md"), MARKETPLACE)).await;
    let offered = async || {
        let catalogue = app.account("plugin.catalogue", json!({})).await;
        catalogue["entries"].as_array().unwrap().iter().map(|entry| (entry["id"].as_str().unwrap().to_string(), entry["installed"] == true)).collect::<Vec<_>>()
    };
    let (greeter, sentry) = ("greeter@antigravity-plugins-official".to_string(), "sentry@antigravity-plugins-partners".to_string());
    assert_eq!(offered().await, [(greeter.clone(), false), (sentry.clone(), false)]);
    app.account("plugin.install-from-catalogue", json!({"id": greeter, "known": true})).await;
    assert_eq!(app.events("plugin")[0]["target"], greeter);
    assert_eq!(offered().await, [(greeter.clone(), true), (sentry, false)]);
    let detail = app.account("plugin.detail", json!({"id": greeter})).await;
    let detail = detail.get("plugin").unwrap_or(&detail);
    assert_eq!((detail["title"].as_str(), detail["description"].as_str(), detail["installed"].as_bool()), (Some("Greeter"), Some("Says hello."), Some(true)), "{detail}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_marketplace_out_of_reach_is_said() {
    let app = app().await;
    let catalogue = app.account("plugin.catalogue", json!({})).await;
    assert_eq!(catalogue["entries"], json!([]));
    assert!(catalogue["unreachable"][0].as_str().unwrap().contains("marketplace"), "{catalogue}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_projects_own_plugins_are_listed_there_only() {
    let app = app_with(|root| write(&root.join("home/project/.agents/plugins/local/plugin.json"), r#"{"name":"local","version":"0.1.0"}"#)).await;
    let named = |listed: Value| {
        let kinds = listed["kinds"].as_array().unwrap().clone();
        let plugins = kinds.into_iter().find(|kind| kind["kind"] == "plugins").expect("its plugins");
        plugins["items"].as_array().unwrap().iter().map(|item| item["name"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(named(app.in_project("extensions.list", json!({})).await), ["local"]);
    assert!(named(app.account("extensions.list", json!({})).await).is_empty());
}

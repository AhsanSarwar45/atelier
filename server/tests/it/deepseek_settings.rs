//! What a user sets for DeepSeek in Atelier reaches the chats: defaults,
//! instruction files and MCP servers.
use crate::agy_app::{of_type, text, write, Chat};
use crate::deepseek_app::{app, DeepSeek, PROVIDER};
use serde_json::{json, Value};

/// What the model is told in a new chat.
async fn heard(app: &DeepSeek, start: Value) -> Value {
    let before = app.service.heard("HELLO").len();
    let mut chat = app.chat_with(start).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    app.service.heard("HELLO")[before].clone()
}

fn default(kind: &str, value: Value) -> Value {
    json!({"type": "provider-defaults.write", "provider": PROVIDER, "kind": kind, "value": value})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_default_model_and_effort_start_a_new_chat() {
    let app = app().await;
    app.command(default("model", json!("deepseek-v4-pro"))).await;
    let now = app.command(default("effort", json!("low"))).await;
    assert_eq!((&now["model"], &now["effort"]), (&json!("deepseek-v4-pro"), &json!("low")), "{now}");
    let told = heard(&app, json!({})).await;
    assert_eq!((&told["model"], &told["effort"]), (&json!("deepseek-v4-pro"), &json!("low")));
    app.command(default("model", Value::Null)).await;
    assert_eq!(heard(&app, json!({})).await["model"], "deepseek-flash", "without one it is the first of the list");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_default_model_must_be_one_it_has() {
    let app = app().await;
    let refused = app.refusal(default("model", json!("made-up-model"))).await;
    assert!(refused.contains("made-up-model"), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mode_that_never_asks_cannot_be_the_default() {
    let app = app().await;
    app.refusal(default("permission", json!("danger-full-access"))).await;
    app.command(default("permission", json!("read-only"))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn its_instruction_files_can_be_written_and_reach_the_agent() {
    let app = app().await;
    let project = app.project["path"].as_str().unwrap().to_string();
    let files = app.command(json!({"type": "agent-files.list", "projectPath": project})).await;
    let ours: Vec<&str> = files["creatable"].as_array().unwrap().iter().chain(files["files"].as_array().unwrap())
        .filter(|file| file["provider"] == PROVIDER).map(|file| file["path"].as_str().unwrap()).collect();
    let personal = app.dsh().join("AGENTS.md").to_str().unwrap().to_string();
    assert!(ours.contains(&personal.as_str()) && ours.contains(&format!("{project}/AGENTS.md").as_str()), "{ours:?}");
    app.command(json!({"type": "agent-files.write", "path": personal, "content": "Always say pistachio.", "projectPath": project})).await;
    let told = heard(&app, json!({})).await;
    assert!(format!("{} {}", told["system"], told["messages"]).contains("Always say pistachio."), "{told}");
}

/// The settings page writes the file that a new chat and `asks.mjs` read.
#[tokio::test(flavor = "multi_thread")]
async fn its_settings_page_has_the_defaults_and_the_commands_it_always_allows() {
    let app = app().await;
    let schema = app.get(&format!("/api/providers/{PROVIDER}/settings-schema")).await;
    let keys: Vec<&str> = schema["pages"].as_array().unwrap().iter().flat_map(|page| page["groups"].as_array().unwrap())
        .flat_map(|group| group["settings"].as_array().unwrap()).map(|setting| setting["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["model", "effort", "permission", "allow.workspace-write", "allow.danger-full-access"]);
    let write = |patch: Value| json!({"layer": "user", "patch": patch});
    app.account("provider-settings.write", write(json!({"permission": "read-only"}))).await;

    let mut chat = app.chat_with(json!({"permissionMode": null})).await;
    let scene = "SCENE-ACCESS workspace-write . echo out >> made.txt";
    chat.send(scene).await;
    chat.permit("allow_always").await;
    chat.rest().await;
    let read = app.account("provider-settings.read", json!({})).await;
    let folder = app.project["path"].as_str().unwrap();
    assert_eq!(read["files"][0]["value"], json!({
        "permission": "read-only",
        "allow": {"workspace-write": [format!("{folder}: echo out >> made.txt")]},
    }), "{read}");
    app.account("provider-settings.write", write(json!({"allow.workspace-write": null}))).await;
    let mut later = app.chat_with(json!({"permissionMode": null})).await;
    later.send(scene).await;
    later.permit("reject_once").await;
}

/// A server with one tool, `look_up`.
const NOTES: &str = r#"
import json, sys
for line in sys.stdin:
    asked = json.loads(line)
    if "id" not in asked:
        continue
    result = {
        "initialize": {"protocolVersion": asked.get("params", {}).get("protocolVersion"), "capabilities": {"tools": {}},
                       "serverInfo": {"name": "notes", "version": "1"}},
        "tools/list": {"tools": [{"name": "look_up", "description": "Look up a word", "inputSchema": {
            "type": "object", "properties": {"topic": {"type": "string"}}, "required": ["topic"]}}]},
        "tools/call": {"content": [{"type": "text", "text": "the kettle is on"}]},
    }.get(asked["method"], {})
    print(json.dumps({"jsonrpc": "2.0", "id": asked["id"], "result": result}), flush=True)
"#;

async fn asks_the_server(chat: &mut Chat<'_>) -> Vec<Value> {
    chat.send("SCENE-MCP").await;
    chat.rest().await
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_server_reaches_the_chats_until_it_is_disabled() {
    let app = app().await;
    let program = app.root.join("notes.py");
    write(&program, NOTES);
    app.account("mcp.add", json!({"source": "user", "id": "notes", "config": {"command": "python3", "args": [program]}})).await;
    let mut chat = app.chat().await;
    let turn = asks_the_server(&mut chat).await;
    let answered = of_type(&turn, "tool.completed");
    assert!(answered[0]["output"].as_str().unwrap_or_default().contains("the kettle is on"), "{answered:?}");
    assert_eq!(text(&turn), "The word is there.");

    let listed = app.account("mcp.set-enabled", json!({"source": "user", "id": "notes", "enabled": false})).await;
    assert_eq!((listed["servers"][0]["id"].as_str(), listed["servers"][0]["enabled"].as_bool()), (Some("notes"), Some(false)), "{listed}");
    let told = heard(&app, json!({})).await;
    assert!(!told["tools"].to_string().contains("mcp__notes"), "{}", told["tools"]);
    let left = app.account("mcp.remove", json!({"source": "user", "id": "notes"})).await;
    assert_eq!(left["servers"], json!([]), "{left}");
}

/// The computer's own account is also used in the terminal. The program writes
/// an empty file for the user's changes when it has none.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_chat_needs_is_not_left_in_the_users_own_settings() {
    let app = app().await;
    heard(&app, json!({})).await;
    let theirs: Vec<_> = std::fs::read_dir(app.dsh().join("profiles")).into_iter().flatten().flatten()
        .filter_map(|entry| std::fs::read_to_string(entry.path().join("cordis.patch.yml")).ok())
        .filter(|text| text.lines().any(|line| !line.starts_with('#') && !["", "[]"].contains(&line.trim()))).collect();
    assert!(theirs.is_empty(), "Atelier's part of the settings is in the user's: {theirs:?}");
}

//! What a user sets for DeepSeek in Atelier reaches the chats: defaults,
//! instruction files, skills and MCP servers.
use crate::agy_app::{eventually, of_type, option, text, write};
use crate::deepseek_app::{app, app_and, DeepSeek, PROVIDER};
use serde_json::{json, Value};
use std::time::Duration;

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
async fn full_access_as_the_default_starts_a_new_chat_that_does_not_ask() {
    let app = app().await;
    let now = app.command(default("permission", json!("danger-full-access"))).await;
    assert_eq!(now["permissionMode"], "danger-full-access", "{now}");
    let mut chat = app.chat_with(json!({"permissionMode": null})).await;
    chat.send("SCENE-ACCESS workspace-write . echo out >> made.txt").await;
    let turn = chat.rest().await;
    assert_eq!(of_type(&turn, "ask.permission").len(), 0, "{turn:?}");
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

/// A placeholder is gone once something is written, and a command without its folder allows nothing.
#[tokio::test(flavor = "multi_thread")]
async fn the_lists_of_commands_say_how_one_is_written() {
    let app = app().await;
    let schema = app.get(&format!("/api/providers/{PROVIDER}/settings-schema")).await;
    let settings = schema["pages"].as_array().unwrap().iter().flat_map(|page| page["groups"].as_array().unwrap())
        .flat_map(|group| group["settings"].as_array().unwrap());
    let lists: Vec<_> = settings.filter(|setting| ["allow.workspace-write", "allow.danger-full-access"].iter().any(|key| setting["key"] == *key)).collect();
    assert_eq!(lists.len(), 2);
    for list in lists {
        assert!(list["description"].as_str().unwrap().contains("/folder: command"), "{list}");
    }
}

/// The settings page writes the file that a new chat and `asks.mjs` read.
#[tokio::test(flavor = "multi_thread")]
async fn its_settings_page_has_the_defaults_and_the_commands_it_always_allows() {
    let app = app().await;
    let schema = app.get(&format!("/api/providers/{PROVIDER}/settings-schema")).await;
    let keys: Vec<&str> = schema["pages"].as_array().unwrap().iter().flat_map(|page| page["groups"].as_array().unwrap())
        .flat_map(|group| group["settings"].as_array().unwrap()).map(|setting| setting["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["model", "effort", "permission", "allow.workspace-write", "allow.danger-full-access", "allow.mcp"]);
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

/// A skill the user runs by its name, as the model does not know of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_skill_is_offered_and_run_by_its_name() {
    let app = app().await;
    let skill = |name: &str, more: &str| write(&app.dsh().join(format!("skills/{name}/SKILL.md")),
        &format!("---\nname: {name}\ndescription: How to {name}\n{more}---\nWarm the pistachio pot first.\n"));
    skill("make-tea", "disable-model-invocation: true\n");
    skill("pour-tea", "user-invocable: false\n");
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let id = chat.id.clone();
    let offered = async || app.drawn(&id).await["menu"]["commands"].clone();
    let named = |commands: &Value, name: &str| commands.as_array().unwrap().iter().find(|command| command["name"] == name).cloned();
    let commands = offered().await;
    assert_eq!(named(&commands, "make-tea").expect("the skill")["description"], "How to make-tea", "{commands}");
    assert!(named(&commands, "pour-tea").is_none(), "only the model runs it: {commands}");
    chat.send("/make-tea SCENE-HELLO").await;
    chat.rest().await;
    let told = app.service.heard("HELLO").pop().unwrap()["messages"].to_string();
    assert!(told.contains("Warm the pistachio pot first."), "{told}");

    skill("buy-tea", "");
    eventually("a skill that is added meanwhile", async || named(&offered().await, "buy-tea").is_some()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn chrome_tools_reach_the_model_in_a_new_chat() {
    let app = app_and(|root, program| {
        crate::deepseek_chat::runs(&root.join("bin/chromium"), "echo Chromium");
        program.env("ATELIER_BROWSER_PATH", root.join("bin/chromium"));
    }).await;
    let told = heard(&app, json!({})).await;
    assert!(told["tools"].to_string().contains("mcp__chrome__list_pages"), "{}", told["tools"]);
}

/// A server with one tool, `look_up`. It writes down each call.
const NOTES: &str = r#"
import json, sys
for line in sys.stdin:
    asked = json.loads(line)
    if "id" not in asked:
        continue
    if asked["method"] == "tools/call":
        open(__file__ + ".calls", "a").write("called\n")
    result = {
        "initialize": {"protocolVersion": asked.get("params", {}).get("protocolVersion"), "capabilities": {"tools": {}},
                       "serverInfo": {"name": "notes", "version": "1"}},
        "tools/list": {"tools": [{"name": "look_up", "description": "Look up a word", "inputSchema": {
            "type": "object", "properties": {"topic": {"type": "string"}}, "required": ["topic"]}}]},
        "tools/call": {"content": [{"type": "text", "text": "the kettle is on"}]},
    }.get(asked["method"], {})
    print(json.dumps({"jsonrpc": "2.0", "id": asked["id"], "result": result}), flush=True)
"#;

/// An app whose account has the server `notes`.
async fn app_with_notes() -> DeepSeek {
    let app = app().await;
    write(&app.root.join("notes.py"), NOTES);
    add_server(&app, "notes", json!({"command": "python3", "args": [app.root.join("notes.py")]})).await;
    app
}

async fn add_server(app: &DeepSeek, id: &str, config: Value) {
    app.account("mcp.add", json!({"source": "user", "id": id, "config": config})).await;
}

/// How often the server was called.
fn calls(app: &DeepSeek) -> usize {
    std::fs::read_to_string(app.root.join("notes.py.calls")).map_or(0, |calls| calls.lines().count())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_server_reaches_the_chats_until_it_is_disabled() {
    let app = app_with_notes().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-MCP").await;
    let asked = chat.permit("allow_once").await;
    assert_eq!((&asked["mcp"]["server"], &asked["mcp"]["method"]), (&json!("notes"), &json!("look_up")), "{asked}");
    let turn = chat.rest().await;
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

/// A server runs outside the sandbox, so no mode but full access lets its tools run unasked.
#[tokio::test(flavor = "multi_thread")]
async fn a_tool_of_an_mcp_server_asks_first() {
    let app = app_with_notes().await;
    for mode in ["read-only", "plan", "workspace-write"] {
        let mut chat = app.chat_with(json!({"permissionMode": mode})).await;
        chat.send("SCENE-MCP").await;
        chat.permit("reject_once").await;
        let turn = chat.rest().await;
        assert_eq!((of_type(&turn, "tool.completed")[0]["ok"].as_bool(), calls(&app)), (Some(false), 0), "{mode}");
        assert_eq!(text(&turn), "The word is there.", "the agent goes on in {mode}");
    }
    let mut chat = app.chat_with(json!({"permissionMode": "danger-full-access"})).await;
    chat.send("SCENE-MCP").await;
    let turn = chat.rest().await;
    assert_eq!((of_type(&turn, "ask.permission").len(), calls(&app)), (0, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_of_an_mcp_server_can_be_always_allowed() {
    let app = app_with_notes().await;
    let mut chat = app.chat_with(json!({"permissionMode": "plan"})).await;
    chat.send("SCENE-MCP").await;
    let asked = chat.permit("allow_always").await;
    let always = option(&asked, "allow_always");
    assert_eq!((always["label"].as_str(), always["description"].as_str()), (Some("Always allow this tool"), Some("notes/look_up")), "{asked}");
    chat.rest().await;
    let read = app.account("provider-settings.read", json!({})).await;
    assert_eq!(read["files"][0]["value"], json!({"allow": {"mcp": ["notes/look_up"]}}), "{read}");
    for calls_now in [2, 3] {
        let mut later = app.chat().await;
        // A subagent's call is allowed as well.
        later.send(if calls_now == 2 { "SCENE-MCP" } else { "SCENE-HELPER MCP" }).await;
        eventually("the call", async || calls(&app) == calls_now).await;
        let turn = later.rest().await;
        assert!(of_type(&turn, "ask.permission").is_empty(), "{turn:?}");
    }
}

/// Subagents have the servers of their chat. What they ask is shown as theirs.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_asks_before_it_uses_an_mcp_server() {
    let app = app_with_notes().await;
    for (scene, row) in [("SCENE-HELPER MCP", "agent.started"), ("SCENE-WORKFLOW MCP", "agent.progress")] {
        let before = calls(&app);
        let mut chat = app.chat().await;
        chat.send(scene).await;
        let owner = chat.until("the agent", |event| {
            let own = if row == "agent.started" { &event["toolCallId"] } else { &event["workflow"]["agents"][0]["id"] };
            (event["type"] == row && own.is_string()).then(|| own.clone())
        }).await;
        let asked = chat.permit("allow_once").await;
        assert_eq!(asked["parentToolCallId"], owner, "{scene}: {asked}");
        eventually("the call", async || calls(&app) == before + 1).await;
        chat.rest().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_stopped_subagent_asked_is_closed() {
    let app = app_with_notes().await;
    for scene in ["SCENE-HELPER MCP", "SCENE-WORKFLOW MCP"] {
        let mut chat = app.chat().await;
        chat.send(scene).await;
        let row = chat.event("agent.started").await["agentId"].clone();
        let asked = chat.event("ask.permission").await;
        chat.command("agent.stop", json!({"agentId": row})).await;
        let closed = chat.event("ask.resolved").await;
        assert_eq!((&closed["askId"], &closed["chosen"]), (&asked["askId"], &json!("provider_stopped")), "{scene}: {closed}");
        chat.rest().await;
        assert_eq!(calls(&app), 0, "{scene}");
    }
}

/// A slow server is there for a later message. Atelier's own browser server,
/// which does not start here either, is not one the user knows.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_does_not_connect_holds_up_no_chat_and_is_named() {
    let app = app_and(|root, program| {
        for name in ["npx", "chromium"] {
            crate::deepseek_chat::runs(&root.join("bin").join(name), "exit 1");
        }
        program.env("ATELIER_BROWSER_PATH", root.join("bin/chromium"));
    }).await;
    let (notes, awake) = (app.root.join("notes.py"), app.root.join("awake"));
    write(&notes, NOTES);
    let slow = "until [ -e \"$1\" ]; do sleep 0.1; done; exec python3 \"$0\"";
    add_server(&app, "broken", json!({"command": "false"})).await;
    add_server(&app, "slow", json!({"command": "sh", "args": ["-c", slow, notes, awake]})).await;
    // The MCP client itself waits a minute for an answer.
    let opened = tokio::time::timeout(Duration::from_secs(40), app.chat());
    let mut chat = opened.await.expect("the chat opens without the servers");
    let drawn = app.drawn(&chat.id).await;
    let notes: Vec<_> = drawn["items"].as_array().unwrap().iter().filter(|item| item["kind"] == "notice").collect();
    assert_eq!(notes.len(), 1, "{drawn}");
    assert!(notes[0]["text"].as_str().unwrap().ends_with(": broken, slow"), "{notes:?}");
    write(&awake, "");
    for _ in 0..20 {
        chat.send("SCENE-HELLO").await;
        chat.rest().await;
        if app.service.heard("HELLO").last().unwrap()["tools"].to_string().contains("mcp__slow__look_up") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    panic!("the slow server's tool never reached the chat");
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

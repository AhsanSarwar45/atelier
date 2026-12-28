//! The models, efforts and permission modes Antigravity offers in Atelier:
//! Gemini models only, as the user decided on 2026-12-27.
use crate::agy_app::{app, app_with, of_type, text, write, PROVIDER};
use serde_json::{json, Value};

fn values(models: &Value) -> Vec<String> {
    models.as_array().map(|list| list.iter().map(|model| model["value"].as_str().unwrap().to_string()).collect()).unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_list_offers_the_gemini_models_and_no_others() {
    let app = app().await;
    let mut chat = app.chat().await;
    let menu = chat.drawn["menu"]["models"].clone();
    let menu = if values(&menu).is_empty() { chat.event("session.menu").await["models"].clone() } else { menu };
    let settings = app.command(json!({"type": "provider.models", "provider": PROVIDER, "profileId": null})).await["models"].clone();
    let workers = app.command(json!({"type": "workers.models", "sessionId": chat.id, "provider": PROVIDER, "profileId": null})).await["models"].clone();
    for (place, offered) in [("the chat", menu), ("settings", settings), ("workers", workers)] {
        assert_eq!(values(&offered), ["gemini-4-neon", "gemini-4-carbon", "gemini-pro-orchestrator"], "{place}");
        assert!(!offered.to_string().to_lowercase().contains("claude"), "{place}: {offered}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn another_makers_model_is_refused() {
    let app = app().await;
    let chat = app.chat().await;
    let refused = app.refusal(json!({"type": "session.model", "sessionId": chat.id, "model": "claude-opus-5-5"})).await;
    assert!(refused.contains("claude-opus-5-5"), "{refused}");
    app.refusal(app.start_command(json!({"model": "claude-sonnet-5-5-high"}))).await;
    assert!(app.events("option").iter().all(|option| !option["model"].as_str().unwrap().starts_with("claude")), "it never reached the agent");
}

/// The program itself goes on with the model last chosen in the terminal.
#[tokio::test(flavor = "multi_thread")]
async fn another_makers_model_left_in_the_settings_is_not_run() {
    let settings = json!({"model": "Claude Opus 5.5 (High)"});
    let app = app_with(|root| write(&root.join("home/.gemini/antigravity-cli/settings.json"), &settings.to_string())).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let ran = app.events("prompt")[0]["model"].as_str().unwrap().to_string();
    assert!(ran.starts_with("gemini"), "{ran}");
    let kept = crate::agy_app::read_json(&app.gemini().join("antigravity-cli/settings.json"));
    assert_eq!(kept["model"], settings["model"], "the terminal's own choice stays");
}

/// The Orchestrator plans and executes with two models set apart from the chat's.
#[tokio::test(flavor = "multi_thread")]
async fn an_orchestrator_set_to_another_makers_model_is_not_offered() {
    let settings = json!({"orchestrator": {"planner": "Claude Opus 5.5 (High)"}});
    let app = app_with(|root| write(&root.join("home/.gemini/antigravity-cli/settings.json"), &settings.to_string())).await;
    let offered = app.command(json!({"type": "provider.models", "provider": PROVIDER, "profileId": null})).await["models"].clone();
    assert_eq!(values(&offered), ["gemini-4-neon", "gemini-4-carbon"]);
    app.refusal(app.start_command(json!({"model": "gemini-pro-orchestrator"}))).await;
}

/// Stored as the chat's mode, it would show a mode the agent is not in.
#[tokio::test(flavor = "multi_thread")]
async fn a_mode_the_agent_does_not_have_is_refused() {
    let app = app().await;
    let mut chat = app.chat().await;
    let refused = app.refusal(json!({"type": "session.mode", "sessionId": chat.id, "mode": "bypassPermissions"})).await;
    assert!(refused.contains("bypassPermissions"), "{refused}");
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    assert_eq!(app.events("prompt")[0]["mode"], "default");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chosen_model_and_effort_run() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"model": "gemini-4-carbon", "effort": "low"})).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    chat.command("session.model", json!({"model": "gemini-4-neon"})).await;
    chat.command("session.effort", json!({"effort": "xhigh"})).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let ran: Vec<_> = app.events("prompt").iter().map(|prompt| (prompt["model"].as_str().unwrap().to_string(), prompt["effort"].as_str().unwrap().to_string())).collect();
    assert_eq!(ran, [("gemini-4-carbon".into(), "low".into()), ("gemini-4-neon".into(), "xhigh".into())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn each_permission_mode_reaches_the_agent() {
    let app = app().await;
    let mut chat = app.chat().await;
    for mode in ["accept-edits", "auto", "plan", "default"] {
        chat.command("session.mode", json!({"mode": mode})).await;
        chat.send("SCENE-HELLO").await;
        chat.rest().await;
        assert_eq!(app.events("prompt").last().unwrap()["mode"], mode);
    }
}

/// The terminal can turn off the questions of a whole account, in every mode.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_says_that_the_accounts_settings_turn_off_its_questions() {
    let app = app_with(|root| write(&root.join("home/.gemini/antigravity-cli/settings.json"), r#"{"toolPermission":"always-proceed"}"#)).await;
    let mut chat = app.chat_with(json!({"permissionMode": "default"})).await;
    chat.send("SCENE-TWOCOMMANDS").await;
    let turn = chat.rest().await;
    assert!(of_type(&turn, "ask.permission").is_empty() && text(&turn) == "Two commands ran.");
    chat.command("session.reload", json!({})).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    assert_eq!(app.events("started").iter().filter(|start| start["neverAsk"] == false).count(), 2, "the agent started again");
    let drawn = app.drawn(&chat.id).await.to_string();
    assert_eq!(drawn.matches("turn off permission requests").count(), 1, "{drawn}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mode_that_never_asks_never_asks() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let offered = app.command(json!({"type": "providers.list"})).await;
    let about = offered["providers"].as_array().unwrap().iter().find(|provider| provider["name"] == "Antigravity").unwrap().clone();
    let never = about["modes"].as_array().expect("its modes").iter().find(|mode| mode["asks"] == "never").expect("a mode that never asks").clone();
    chat.command("session.mode", json!({"mode": never["id"]})).await;
    chat.send("SCENE-TWOCOMMANDS").await;
    let turn = chat.rest().await;
    assert!(of_type(&turn, "ask.permission").is_empty() && text(&turn) == "Two commands ran.");
    assert!(app.events("asked").is_empty(), "the agent itself does not ask, so nothing answers for the user");
    let sessions: Vec<_> = app.log().iter().filter(|entry| entry["event"] == "prompt").map(|entry| entry["sessionId"].clone()).collect();
    assert_eq!(sessions[0], sessions[1], "the conversation goes on");
}

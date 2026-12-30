//! The models, efforts and permission modes DeepSeek offers in Atelier.
use crate::agy_app::{of_type, text};
use crate::deepseek_app::{app, PROVIDER};
use serde_json::{json, Value};

const MODELS: [&str; 2] = ["deepseek-flash", "deepseek-v4-pro"];

fn values(offered: &Value) -> Vec<&str> {
    offered.as_array().into_iter().flatten().map(|one| one["value"].as_str().unwrap()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_list_offers_the_models_the_program_has() {
    let app = app().await;
    let mut chat = app.chat().await;
    let menu = chat.drawn["menu"]["models"].clone();
    let menu = if values(&menu).is_empty() { chat.event("session.menu").await["models"].clone() } else { menu };
    let settings = app.command(json!({"type": "provider.models", "provider": PROVIDER, "profileId": null})).await;
    let workers = app.command(json!({"type": "workers.models", "sessionId": chat.id, "provider": PROVIDER, "profileId": null})).await["models"].clone();
    for (place, offered) in [("the chat", &menu), ("settings", &settings["models"]), ("workers", &workers)] {
        assert_eq!(values(offered), MODELS, "{place}");
    }
    assert_eq!(values(&settings["efforts"]), ["off", "low", "high", "max"], "{settings}");
}

/// The program's own first choice is a model it does not list.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_chat_runs_a_model_of_the_list() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    assert_eq!(app.service.heard("HELLO")[0]["model"], MODELS[0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_deepseek_does_not_have_is_refused() {
    let app = app().await;
    let chat = app.chat().await;
    let refused = app.refusal(json!({"type": "session.model", "sessionId": chat.id, "model": "made-up-model"})).await;
    assert!(refused.contains("made-up-model"), "{refused}");
    // A default can outlive its model, so a new chat starts and says what it uses.
    let moved = app.chat_with(json!({"model": "made-up-model"})).await;
    crate::agy_app::eventually("what the chat uses instead", async || {
        app.drawn(&moved.id).await["items"].to_string().contains("doesn't offer made-up-model, so this chat uses DeepSeek-V4.1-Flash.")
    }).await;
    assert_eq!(app.saved(&moved.id).await["model"], MODELS[0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chosen_model_and_effort_run() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"model": "deepseek-v4-pro", "effort": "low"})).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    chat.command("session.model", json!({"model": "deepseek-flash"})).await;
    for effort in ["max", "off"] {
        chat.command("session.effort", json!({"effort": effort})).await;
        chat.send("SCENE-HELLO").await;
        chat.rest().await;
    }
    let heard = app.service.heard("HELLO");
    let models: Vec<_> = heard.iter().map(|heard| heard["model"].as_str().unwrap()).collect();
    assert_eq!(models, ["deepseek-v4-pro", "deepseek-flash", "deepseek-flash"]);
    assert_eq!((&heard[0]["effort"], &heard[1]["effort"]), (&json!("low"), &json!("max")));
    let thinking: Vec<_> = heard.iter().map(|heard| heard["thinking"].as_str().unwrap()).collect();
    assert_eq!(thinking, ["enabled", "enabled", "disabled"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn each_mode_lets_a_command_do_what_it_says() {
    let app = app().await;
    let mut chat = app.chat().await;
    let (inside, outside) = (app.work().join("inside.txt"), app.root.join("outside.txt"));
    for (mode, in_project, elsewhere) in [("read-only", false, false), ("workspace-write", true, false), ("danger-full-access", true, true)] {
        chat.command("session.mode", json!({"mode": mode})).await;
        for (file, allowed) in [(&inside, in_project), (&outside, elsewhere)] {
            chat.send(&format!("SCENE-RUN echo written > {}", file.display())).await;
            let turn = chat.rest().await;
            assert_eq!((file.exists(), of_type(&turn, "tool.completed")[0]["ok"].as_bool()), (allowed, Some(allowed)), "{mode}: {}", file.display());
        }
        let _ = std::fs::remove_file(&inside);
    }
}

/// Stored as the chat's mode, it would show a mode the agent is not in.
#[tokio::test(flavor = "multi_thread")]
async fn a_mode_deepseek_does_not_have_is_refused() {
    let app = app().await;
    let chat = app.chat().await;
    let refused = app.refusal(json!({"type": "session.mode", "sessionId": chat.id, "mode": "bypassPermissions"})).await;
    assert!(refused.contains("bypassPermissions"), "{refused}");
    assert_eq!(app.saved(&chat.id).await["permissionMode"], "workspace-write");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mode_that_never_asks_never_asks() {
    let app = app().await;
    let about = app.about().await;
    let never = about["modes"].as_array().expect("its modes").iter().find(|mode| mode["asks"] == "never").expect("a mode that never asks");
    let mut chat = app.chat_with(json!({"permissionMode": never["id"]})).await;
    let outside = app.root.join("outside.txt");
    chat.send(&format!("SCENE-ESCALATE {}", outside.display())).await;
    let turn = chat.rest().await;
    assert!(of_type(&turn, "ask.permission").is_empty() && text(&turn) == "I tried.", "{}", text(&turn));
    assert!(outside.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_may_do_no_more_than_its_chat() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"permissionMode": "read-only"})).await;
    chat.send("SCENE-HELPER RUN echo changed > notes.txt").await;
    let ran = chat.until("the subagent's command", |event| {
        (event["type"] == "tool.started" && !event["parentToolCallId"].is_null()).then(|| event["toolCallId"].clone())
    }).await;
    let ended = chat.until("the end of it", |event| (event["type"] == "tool.completed" && event["toolCallId"] == ran).then(|| event.clone())).await;
    assert_eq!(ended["ok"], false, "{ended}");
    assert_eq!(std::fs::read_to_string(app.work().join("notes.txt")).unwrap(), "one\nmarzipan\n");
}

/// The setting of the terminal that started Atelier is not a chat's mode.
#[tokio::test(flavor = "multi_thread")]
async fn a_mode_in_the_environment_does_not_change_a_chats() {
    let app = crate::deepseek_app::app_and(|_, program| {
        program.env("DSH_PERMISSION_MODE", "danger-full-access");
    }).await;
    let mut chat = app.chat_with(json!({"permissionMode": "read-only"})).await;
    chat.send("SCENE-RUN echo changed > notes.txt").await;
    chat.rest().await;
    assert_eq!(std::fs::read_to_string(app.work().join("notes.txt")).unwrap(), "one\nmarzipan\n");
}

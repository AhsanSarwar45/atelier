//! Antigravity's usage limits: the windows it has, under its own names, and
//! the stop level set for an account.
use crate::agy_app::{app, app_with, eventually, PROVIDER};
use serde_json::{json, Value};

fn reading(weekly_left: f64, five_hours_left: f64) -> String {
    json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": [
        {"name": "Gemini Models", "buckets": [
            {"id": "gemini-weekly", "window": "weekly", "remaining_fraction": weekly_left, "reset_time": "2099-01-07T00:00:00Z"},
            {"id": "gemini-5h", "window": "5h", "remaining_fraction": five_hours_left, "reset_time": "2099-01-01T05:00:00Z"}]},
        {"name": "Claude and GPT models", "buckets": [{"id": "3p-weekly", "window": "weekly", "remaining_fraction": 0.0}]}]}}}).to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_gemini_windows_are_shown_and_no_others() {
    let app = app().await;
    std::fs::write(app.root.join("agy/usage.json"), reading(0.75, 0.4)).unwrap();
    let usage = app.get(&format!("/api/workbench/usage?provider={PROVIDER}")).await;
    assert_eq!(usage["available"], true, "{usage}");
    let mut windows: Vec<_> = usage["windows"].as_array().expect("windows").iter()
        .map(|window| (window["percent"].as_f64().unwrap().round() as i64, window["resetsAt"].as_str().unwrap()[..10].to_string())).collect();
    windows.sort();
    assert_eq!(windows, [(25, "2099-01-07".into()), (60, "2099-01-01".into())], "{usage}");
    assert!(usage["windows"].as_array().unwrap().iter().all(|window| window["label"].as_str().is_some_and(|label| !label.is_empty())));
    assert!(!usage.to_string().contains("Claude"), "{usage}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reading_that_fails_is_not_zero() {
    let app = app().await;
    std::fs::write(app.root.join("agy/usage.json"), json!({"status": "SUCCESS", "command": {"name": "usage", "data": {}}}).to_string()).unwrap();
    let usage = app.get(&format!("/api/workbench/usage?provider={PROVIDER}")).await;
    assert_eq!((usage["available"].as_bool(), usage["windows"].as_array().map(Vec::len)), (Some(false), Some(0)), "{usage}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_level_stops_the_accounts_chats() {
    let app = app().await;
    std::fs::write(app.root.join("agy/usage.json"), reading(0.75, 0.4)).unwrap();
    let mut chat = app.chat().await;
    chat.send("SCENE-WAIT").await;
    chat.answering().await;
    let key = format!("{PROVIDER}/system");
    let (status, saved) = app.ask(reqwest::Method::PUT, "/api/settings/limits", Some(json!({"autoResume": false, "stopAt": {&key: 50}}))).await;
    assert_eq!((status, saved["stopAt"][&key].as_i64()), (200, Some(50)), "{saved}");
    app.get(&format!("/api/workbench/usage?provider={PROVIDER}&breakdown=true")).await;
    eventually("the account stopped", async || app.get("/api/settings/limits").await["stopped"] == json!([key])).await;
    eventually("the chat stopped", async || app.saved(&chat.id).await["state"] != "working").await;
    let (status, answer) = app.ask(reqwest::Method::POST, "/api/workbench/command", Some(json!({"type": "prompt.send", "sessionId": chat.id, "text": "SCENE-HELLO"}))).await;
    assert!(status >= 400 && answer != Value::Null, "nothing starts again on it: {answer}");
}

fn signed_out(root: &std::path::Path) {
    std::fs::remove_file(root.join("agy/keyring.json")).unwrap();
}

/// Signed out, `agy -p` opens the page to sign in by itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_signed_out_account_has_no_usage_and_opens_no_page() {
    let app = app_with(signed_out).await;
    let (status, usage) = app.ask(reqwest::Method::GET, &format!("/api/workbench/usage?provider={PROVIDER}"), None).await;
    assert!(app.events("browser").is_empty(), "a page to sign in was opened");
    assert_eq!((status, usage["available"].as_bool()), (200, Some(false)), "{usage}");
}

/// The page asks for the usage again and again for as long as it is open.
#[tokio::test(flavor = "multi_thread")]
async fn a_signed_out_account_is_left_alone_until_someone_looks_or_signs_in() {
    let app = app_with(signed_out).await;
    let address = format!("/api/workbench/usage?provider={PROVIDER}");
    // The app's own beat may have asked already.
    for _ in 0..3 {
        app.ask(reqwest::Method::GET, &address, None).await;
    }
    let asked = app.events("usage").len();
    assert!(asked <= 1, "a signed-out account was asked {asked} times");
    app.ask(reqwest::Method::GET, &format!("{address}&breakdown=true"), None).await;
    assert_eq!(app.events("usage").len(), asked + 1, "opening the view asks at once");
    app.sign_in("system", "first").await;
    eventually("the usage", async || app.ask(reqwest::Method::GET, &address, None).await.1["available"] == true).await;
}

//! A code pasted while signing in, whichever provider asks for it: the program
//! is checking it, or refused it and says why.
use crate::agy_app::{app_with, eventually, App};
use serde_json::{json, Value};
use std::path::Path;

async fn step(app: &App, kind: &str, more: Value) -> Value {
    let mut body = json!({"type": format!("profile.signin.{kind}"), "provider": "claude", "profileId": "system"});
    body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    app.command(body).await
}

async fn at(app: &App, what: &str, found: impl Fn(&Value) -> bool) -> Value {
    let mut now = Value::Null;
    eventually(what, async || {
        now = step(app, "read", json!({})).await;
        found(&now)
    }).await;
    now
}

/// The sign-in of a program that asks again for a code that is not whole.
async fn signing_in() -> App {
    let app = app_with(|root| {
        let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sign-in/claude");
        std::fs::copy(program, root.join("tools/claude")).unwrap();
    }).await;
    step(&app, "start", json!({})).await;
    at(&app, "the question for the code", |now| now["state"] == "paste-the-code").await;
    app
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_that_is_not_whole_is_refused_with_the_reason() {
    let app = signing_in().await;
    step(&app, "paste", json!({"code": "half-of-it"})).await;
    let refused = at(&app, "the reason the code was refused", |now| now["refused"].is_string()).await;
    assert_eq!(refused["state"], "paste-the-code", "another can be entered: {refused}");
    assert_eq!(refused["refused"], "That doesn't look like the full code. Copy all of it, including the # in the middle.");
    assert!(refused["url"].as_str().is_some_and(|url| url.starts_with("https://sign-in.example/")), "the page is still offered: {refused}");
    let answered = step(&app, "paste", json!({"code": "the-code#abc"})).await;
    assert!(answered["refused"].is_null(), "the reason was about the code before: {answered}");
    at(&app, "the account signed in", |now| now["state"] == "signed-in").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_is_verified_until_the_program_answers() {
    let app = signing_in().await;
    let wait = app.root.join("home/.claude/login.wait");
    std::fs::write(&wait, "").unwrap();
    let answered = step(&app, "paste", json!({"code": "the-code#other"})).await;
    assert_eq!(answered["state"], "verifying", "{answered}");
    for _ in 0..10 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let now = step(&app, "read", json!({})).await;
        assert_eq!(now["state"], "verifying", "it has said \"Finishing sign-in…\" and no more: {now}");
    }
    std::fs::remove_file(wait).unwrap();
    let failed = at(&app, "the failure", |now| now["state"] == "failed").await;
    assert!(failed["said"].as_str().unwrap().contains("Request failed with status code 400"), "{failed}");
}

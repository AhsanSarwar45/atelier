//! Signing in to Antigravity's own account from Atelier.
//!
//! Atelier runs `agy login` and believes what `agy` says. The login is kept in
//! the account's folder, so it needs no system keyring and no desktop.
use crate::agy_app::{app, app_with, text, App, FIRST, PROVIDER, SECOND};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const MARK: &str = "antigravity-cli/cache/antigravity-keyring-unavailable";
const TOKEN: &str = "antigravity-cli/antigravity-oauth-token-unified";
const SYSTEM: &str = "system";

/// Programs that only some desktops have. Each writes down that it was asked,
/// and answers as if the computer had no such thing.
fn no_desktop(root: &Path) {
    for tool in ["busctl", "loginctl", "secret-tool", "dbus-send", "gdbus"] {
        let program = root.join("bin").join(tool);
        std::fs::write(&program, "#!/bin/sh\necho \"{\\\"event\\\": \\\"desktop\\\", \\\"argv\\\": [\\\"${0##*/}\\\"]}\" >> \"$AGY_FAKE_DIR/log.jsonl\"\nexit 1\n").unwrap();
        std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
    }
}

fn signed_out(root: &Path) {
    no_desktop(root);
    std::fs::remove_file(root.join("agy/keyring.json")).unwrap();
}

async fn answers_as(app: &App, person: &str) {
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    assert_eq!(text(&chat.rest().await), "Hello from Gemini.");
    assert_eq!(app.events("prompt").pop().unwrap()["email"], person);
}

fn asked_the_desktop(app: &App) -> Vec<serde_json::Value> {
    app.events("desktop")
}

#[tokio::test(flavor = "multi_thread")]
async fn the_login_is_kept_in_the_folder_and_everything_uses_it() {
    let app = app_with(signed_out).await;
    assert_eq!(app.standing(SYSTEM).await["signedIn"], false);
    app.sign_in(SYSTEM, "first").await;
    assert!(app.gemini().join(TOKEN).exists(), "the login is not in the account's folder");
    assert!(!app.root.join("agy/keyring.json").exists(), "the login went into the system keyring");
    assert_eq!(app.standing(SYSTEM).await["account"], FIRST);
    let usage = app.get(&format!("/api/workbench/usage?provider={PROVIDER}")).await;
    assert_eq!(usage["available"], true, "{usage}");
    answers_as(&app, FIRST).await;
    assert!(asked_the_desktop(&app).is_empty(), "it asked {:?}", asked_the_desktop(&app));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_login_made_in_the_terminal_is_used_as_it_is() {
    let app = app_with(no_desktop).await;
    assert_eq!(app.standing(SYSTEM).await["account"], FIRST);
    answers_as(&app, FIRST).await;
    assert!(!app.gemini().join(MARK).exists(), "the terminal's login was put out of use");
    assert!(asked_the_desktop(&app).is_empty(), "it asked {:?}", asked_the_desktop(&app));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_keyring_does_not_stop_a_sign_in() {
    let app = app_with(|root| {
        no_desktop(root);
        std::fs::write(root.join("agy/keyring.locked"), "").unwrap();
    }).await;
    assert_eq!(app.standing(SYSTEM).await["signedIn"], false, "agy says it is signed out");
    app.sign_in(SYSTEM, "second").await;
    answers_as(&app, SECOND).await;
    std::fs::remove_file(app.root.join("agy/keyring.locked")).unwrap();
    answers_as(&app, SECOND).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_does_not_bring_an_older_login_back() {
    let app = app().await;
    app.sign_in(SYSTEM, "second").await;
    app.command(json!({"type": "provider.logout", "provider": PROVIDER})).await;
    assert_eq!(app.standing(SYSTEM).await["signedIn"], false);
    assert!(!app.gemini().join(TOKEN).exists());
    app.sign_in(SYSTEM, "first").await;
    answers_as(&app, FIRST).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_that_does_not_finish_leaves_the_login_that_was_there() {
    let app = app().await;
    app.sign_in_step("start", SYSTEM, json!({})).await;
    app.sign_in_at(SYSTEM, "paste-the-code").await;
    app.sign_in_step("cancel", SYSTEM, json!({})).await;
    assert_eq!(app.standing(SYSTEM).await["account"], FIRST, "after it was cancelled");
    app.sign_in_step("start", SYSTEM, json!({})).await;
    app.sign_in_at(SYSTEM, "paste-the-code").await;
    app.sign_in_step("paste", SYSTEM, json!({"code": "wrong"})).await;
    app.sign_in_at(SYSTEM, "failed").await;
    assert_eq!(app.standing(SYSTEM).await["account"], FIRST, "after it failed");
    answers_as(&app, FIRST).await;
}

/// A page that is loaded again starts the sign-in again. The code belongs to
/// the link that was opened before.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_that_is_started_again_keeps_its_link() {
    let app = app_with(signed_out).await;
    app.sign_in_step("start", SYSTEM, json!({})).await;
    let link = app.sign_in_at(SYSTEM, "paste-the-code").await["url"].clone();
    app.sign_in_step("start", SYSTEM, json!({})).await;
    assert_eq!(app.sign_in_at(SYSTEM, "paste-the-code").await["url"], link, "the link changed");
    app.sign_in_step("paste", SYSTEM, json!({"code": "code-for-first"})).await;
    app.sign_in_at(SYSTEM, "choose").await;
    assert_eq!(app.events("login").len(), 1);
}

/// `agy` asks its service about a code, and prints nothing until it knows.
#[tokio::test(flavor = "multi_thread")]
async fn a_code_that_agy_is_checking_is_shown_as_such() {
    let app = app_with(|root| {
        signed_out(root);
        std::fs::write(root.join("agy/login.wait"), "").unwrap();
    }).await;
    app.sign_in_step("start", SYSTEM, json!({})).await;
    app.sign_in_at(SYSTEM, "paste-the-code").await;
    let answered = app.sign_in_step("paste", SYSTEM, json!({"code": "code-for-first"})).await;
    assert_eq!(answered["state"], "verifying", "at once: {answered}");
    for _ in 0..10 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let now = app.sign_in_step("read", SYSTEM, json!({})).await;
        assert_eq!(now["state"], "verifying", "for as long as it takes: {now}");
    }
    std::fs::remove_file(app.root.join("agy/login.wait")).unwrap();
    let asked = app.sign_in_at(SYSTEM, "choose").await;
    let chosen = app.sign_in_step("paste", SYSTEM, json!({"code": asked["choice"]["options"][0]["answer"]})).await;
    assert!(chosen["state"] == "verifying" || chosen["state"] == "signed-in", "not the question for a code again: {chosen}");
    app.sign_in_at(SYSTEM, "signed-in").await;
}

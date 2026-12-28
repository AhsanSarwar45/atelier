//! Several Antigravity accounts, one folder each, as for the other providers.
//!
//! Antigravity keeps one sign-in for the whole computer and returns to it
//! whenever the mark that says otherwise is missing or old. So the danger is
//! an added account that quietly runs as the computer's own. Each test reads
//! in the stand-in's log who a process really ran as.
use crate::agy_app::{app, app_with, date, eventually, text, FIRST, PROVIDER, SECOND};
use serde_json::{json, Value};
use std::time::{Duration, SystemTime};

const MARK: &str = "antigravity-cli/cache/antigravity-keyring-unavailable";
const TOKEN: &str = "antigravity-cli/antigravity-oauth-token-unified";

/// Everyone who ran in the folder of an added account.
fn ran_as(log: &[Value], account: &str) -> Vec<Option<String>> {
    let mut people: Vec<_> = log.iter()
        .filter(|entry| ["new", "load", "resume", "prompt", "once", "usage"].iter().any(|event| entry["event"] == *event))
        .filter(|entry| entry["argv"].to_string().contains(account))
        .map(|entry| entry["email"].as_str().map(str::to_string)).collect();
    people.dedup();
    people
}

#[tokio::test(flavor = "multi_thread")]
async fn the_computers_account_shows_who_is_signed_in() {
    let app = app().await;
    let standing = app.standing("system").await;
    assert_eq!((standing["signedIn"].as_bool(), standing["account"].as_str()), (Some(true), Some(FIRST)), "{standing}");
    app.chat().await;
    assert_eq!(app.standing("system").await["plan"], "Google AI Pro", "the first chat says the plan");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_login_in_a_keyring_that_is_gone_is_not_shown_as_signed_out() {
    let app = app_with(|root| {
        std::fs::remove_file(root.join("agy/keyring.json")).unwrap();
        let folder = root.join("home/.gemini");
        let _ = std::fs::remove_file(folder.join(MARK));
        std::fs::write(folder.join("antigravity-unified-session"), "").unwrap();
    }).await;
    let standing = app.standing("system").await;
    let unknown = standing["unknown"].as_str().unwrap_or_default();
    assert!(unknown.starts_with("The system keyring with this login isn't available."), "it says what is wrong: {standing}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_account_signs_in_and_runs_beside_the_first() {
    let app = app().await;
    let second = app.second_account().await;
    let standing = app.standing(&second).await;
    assert_eq!((standing["signedIn"].as_bool(), standing["account"].as_str()), (Some(true), Some(SECOND)), "{standing}");
    assert_eq!(app.standing("system").await["account"], FIRST, "the computer's own account is untouched");

    let mut ours = app.chat().await;
    let mut theirs = app.chat_with(json!({"profileId": second})).await;
    ours.send("SCENE-HELLO").await;
    theirs.send("SCENE-HELLO").await;
    assert_eq!((text(&ours.rest().await), text(&theirs.rest().await)), ("Hello from Gemini.".into(), "Hello from Gemini.".into()));
    let mut people: Vec<_> = app.events("prompt").iter().map(|prompt| prompt["email"].as_str().unwrap().to_string()).collect();
    people.sort();
    assert_eq!(people, [FIRST, SECOND]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_mark_does_not_send_a_second_account_to_the_first() {
    let app = app().await;
    let second = app.second_account().await;
    let mark = app.folder_of(&second).join(MARK);
    date(&mark, SystemTime::now() - Duration::from_secs(3 * 3600));
    let mut chat = app.chat_with(json!({"profileId": second})).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    assert_eq!(ran_as(&app.log(), &second), [Some(SECOND.to_string())]);
    let dated = std::fs::metadata(&mark).unwrap().modified().unwrap();
    assert!(dated > SystemTime::now() + Duration::from_secs(24 * 3600), "a chat open for days does not reach an old mark");
}

/// Starting a chat on the second account after `harm` was done to its folder.
async fn refused_after(harm: impl FnOnce(&std::path::Path)) {
    let app = app().await;
    let second = app.second_account().await;
    harm(&app.folder_of(&second));
    let before = app.log().len();
    let refused = app.refusal(app.start_command(json!({"profileId": second}))).await;
    assert!(refused.to_lowercase().contains("sign"), "it says what to do: {refused}");
    app.get(&format!("/api/workbench/usage?provider={PROVIDER}&profile={second}")).await;
    let ran = ran_as(&app.log()[before..], &second);
    assert!(ran.is_empty(), "nothing ran on that account, but these did: {ran:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signed_out_second_account_does_not_run_as_the_first() {
    refused_after(|folder| std::fs::remove_file(folder.join(TOKEN)).unwrap()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_account_that_became_someone_else_does_not_run() {
    refused_after(|folder| std::fs::write(folder.join(TOKEN), json!({"email": "third@example.com", "plan": "Free"}).to_string()).unwrap()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_code_fails_and_can_be_tried_again() {
    let app = app().await;
    let made = app.command(json!({"type": "profile.create", "provider": PROVIDER, "name": "Second"})).await;
    let id = made["profile"]["id"].as_str().unwrap().to_string();
    let step = |kind: &str| json!({"type": kind, "provider": PROVIDER, "profileId": id});
    app.command(step("profile.signin.start")).await;
    eventually("the box for the code", async || app.command(step("profile.signin.read")).await["state"] == "paste-the-code").await;
    let mut paste = step("profile.signin.paste");
    paste["code"] = json!("wrong");
    app.command(paste).await;
    eventually("the failure", async || app.command(step("profile.signin.read")).await["state"] == "failed").await;
    app.sign_in(&id, "second").await;
    assert_eq!(app.standing(&id).await["account"], SECOND);
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_the_computers_account_leaves_the_second_signed_in() {
    let app = app().await;
    let second = app.second_account().await;
    app.command(json!({"type": "provider.logout", "provider": PROVIDER})).await;
    assert_eq!(app.standing("system").await["signedIn"], false);
    assert_eq!(app.standing(&second).await["account"], SECOND);
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_an_account_removes_only_its_folder() {
    let app = app().await;
    let second = app.second_account().await;
    let folder = app.folder_of(&second);
    app.command(json!({"type": "profile.delete", "provider": PROVIDER, "profileId": second})).await;
    assert!(!folder.join(TOKEN).exists(), "its sign-in is gone");
    assert_eq!(app.standing("system").await["account"], FIRST);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_chat_moves_to_the_second_account_and_goes_on() {
    let app = app().await;
    let second = app.second_account().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO Remember marzipan").await;
    chat.rest().await;
    chat.command("session.profile", json!({"profileId": second})).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let prompt = app.events("prompt").pop().unwrap();
    assert_eq!(prompt["email"], SECOND);
    assert!(prompt["text"].as_str().unwrap().contains("Remember marzipan"), "the new account is told what was said: {prompt}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_moves_here_from_another_provider_and_goes_on() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"provider": "codex"})).await;
    chat.send("Remember marzipan").await;
    chat.rest().await;
    chat.command("session.profile", json!({"provider": PROVIDER, "profileId": "system"})).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    let prompt = app.events("prompt").pop().expect("a message for the new provider");
    assert!(prompt["text"].as_str().unwrap().contains("Remember marzipan"), "{prompt}");
    assert_eq!(app.saved(&chat.id).await["provider"], PROVIDER);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_plans_it_lists_during_the_sign_in_can_be_chosen() {
    let app = app().await;
    let made = app.command(json!({"type": "profile.create", "provider": PROVIDER, "name": "Second"})).await;
    let step = |kind: &str| json!({"type": kind, "provider": PROVIDER, "profileId": made["profile"]["id"]});
    let read = async || app.command(step("profile.signin.read")).await;
    app.command(step("profile.signin.start")).await;
    eventually("the box for the code", async || read().await["state"] == "paste-the-code").await;
    let enter = async |line: &str| {
        let mut paste = step("profile.signin.paste");
        paste["code"] = json!(line);
        app.command(paste).await;
    };
    enter("code-for-second").await;
    eventually("the question", async || read().await["state"] == "choose").await;
    let choice = read().await["choice"].clone();
    assert_eq!(choice, json!({"question": "Select a plan for second@example.com", "options": [
        {"answer": "1", "label": "g1-pro-tier"}, {"answer": "2", "label": "standard-tier"}]}));
    enter("7").await;
    eventually("the question again", async || {
        let now = read().await;
        now["state"] == "choose" && now["said"].as_str().unwrap().contains("Invalid selection") && now["choice"] == choice
    }).await;
    enter("2").await;
    eventually("the account signed in", async || read().await["state"] == "signed-in").await;
    assert_eq!(app.events("plan")[0]["chosen"], "standard-tier");
}

//! A login in a system keyring that is locked. On a computer that logs its
//! user in without a password, that is so after every start, until a program
//! asks for the keyring.
//!
//! Antigravity waits five seconds for the password. Then it leaves a mark that
//! makes it ignore the keyring for an hour, and says that it is signed out. So
//! it must not be started before the keyring is unlocked.
use crate::agy_app::{app_with, eventually, text, write, App, Chat, FIRST, PROVIDER, SECOND};
use crate::agy_trust::{ran, with_its_own_code};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

const MARK: &str = "antigravity-cli/cache/antigravity-keyring-unavailable";
const TOKEN: &str = "antigravity-cli/antigravity-oauth-token-unified";
const LOCKED: &str = "The system keyring with this login is locked.";
const GONE: &str = "The system keyring with this login isn't available.";
/// What a chat says while it waits for the password.
const UNLOCK: &str = "Unlock the system keyring";
const HELLO: &str = "Hello from Gemini.";

/// An app whose login is in the system keyring, after `prepare` changed the
/// folder everything lives in.
async fn app_with_a_keyring(prepare: impl FnOnce(&Path)) -> App {
    app_with(|root| {
        std::fs::write(root.join("home/.gemini/antigravity-unified-session"), "").unwrap();
        prepare(root);
    }).await
}

/// The keyring is locked, and the user unlocks it after these seconds when
/// asked, or dismisses the prompt.
fn lock(root: &Path, unlocked_after: Option<u32>) {
    std::fs::write(root.join("agy/keyring.locked"), unlocked_after.map(|seconds| seconds.to_string()).unwrap_or_default()).unwrap();
}

/// The mark Antigravity leaves when it gave up on the keyring just now.
fn leave_the_mark(root: &Path) {
    let mark = root.join("home/.gemini").join(MARK);
    std::fs::create_dir_all(mark.parent().unwrap()).unwrap();
    std::fs::write(mark, "2026-12-28T10:35:05Z").unwrap();
}

fn not_started_while_locked(app: &App) {
    assert!(app.events("keyring-locked").is_empty(), "Antigravity was started while the keyring was locked: {:?}", app.log());
    assert!(!app.gemini().join(MARK).exists(), "Antigravity now ignores the keyring for an hour");
}

fn unlock(app: &App) {
    std::fs::remove_file(app.root.join("agy/keyring.locked")).unwrap();
}

/// The user logs out of the desktop, and the keyring ends with that.
fn leave_the_desktop(app: &App) {
    std::fs::write(app.root.join("agy/keyring.gone"), "").unwrap();
}

fn return_to_the_desktop(app: &App) {
    std::fs::remove_file(app.root.join("agy/keyring.gone")).unwrap();
    assert!(app.events("empty-keyring").is_empty(), "another keyring was started in place of the one with the login");
}

/// Change the guidance of every agent.
async fn change_the_guidance(app: &App) {
    let old = app.get("/api/settings/library").await;
    let mut library = old["library"].clone();
    library["general_instructions"] = json!("Report temperatures in Celsius.");
    let changed = json!({"library": &library, "revision": old["revision"], "source_revision": old["source_revision"]});
    let (_, saved) = app.ask(reqwest::Method::PUT, "/api/settings/library", Some(changed)).await;
    assert_eq!(saved["library"]["general_instructions"], library["general_instructions"], "{saved}");
}

/// How another agent opened a chat that was there, of the user's own account.
fn reopened(app: &App) -> Option<Value> {
    reopened_as(app, FIRST)
}

fn reopened_as(app: &App, person: &str) -> Option<Value> {
    app.log().into_iter().find(|entry| (entry["event"] == "load" || entry["event"] == "resume") && entry["email"] == person)
}

/// The chat's state and what it says about it.
async fn status(app: &App, chat: &Chat<'_>) -> (String, String) {
    let word = |value: &Value| value.as_str().unwrap_or_default().to_string();
    (word(&app.saved(&chat.id).await["state"]), word(&app.drawn(&chat.id).await["stateLabel"]))
}

async fn waits(app: &App, chat: &Chat<'_>) {
    assert_eq!(status(app, chat).await, ("waiting_permission".into(), UNLOCK.into()));
}

/// The messages the agent was given, in order.
fn read(app: &App) -> Vec<String> {
    app.events("prompt").iter().map(|prompt| prompt["text"].as_str().unwrap().to_string()).collect()
}

async fn answered(chat: &Chat<'_>, times: usize) {
    eventually("the answers", async || chat.answers().await == vec![HELLO; times]).await;
}

/// The texts of the messages in the chat's queue.
async fn queue(app: &App, chat: &Chat<'_>) -> Vec<String> {
    app.drawn(&chat.id).await["queued"].as_array().into_iter().flatten().map(|queued| queued["text"].as_str().unwrap().to_string()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_screen_that_shows_the_account_does_not_ask_for_a_locked_keyring() {
    let app = app_with_a_keyring(|root| lock(root, Some(0))).await;
    let standing = app.standing("system").await;
    let models = json!({"type": "provider.models", "provider": PROVIDER, "profileId": null});
    app.ask(reqwest::Method::POST, "/api/workbench/command", Some(models)).await;
    app.ask(reqwest::Method::GET, &format!("/api/workbench/usage?provider={PROVIDER}"), None).await;
    not_started_while_locked(&app);
    assert!(app.events("unlock").is_empty(), "the user was asked for a password without starting anything");
    assert!(standing["unknown"].as_str().unwrap_or_default().starts_with(LOCKED), "it says what is wrong: {standing}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_starts_once_the_user_has_unlocked_the_keyring() {
    let app = app_with_a_keyring(|root| lock(root, Some(60))).await;
    let chat = app.chat().await;
    waits(&app, &chat).await;
    let notices = app.get("/api/workbench/notifications?include_test=true").await;
    assert_eq!(notices[0]["says"], UNLOCK, "{notices}");
    chat.send("SCENE-HELLO").await;
    chat.send("SCENE-HELLO again").await;
    // Another window opens it, which must not ask a second time.
    chat.command("session.resume", json!({})).await;
    waits(&app, &chat).await;
    unlock(&app);
    answered(&chat, 2).await;
    assert!(read(&app)[1].contains("again"), "in the order they were written: {:?}", read(&app));
    not_started_while_locked(&app);
    assert_eq!(app.events("unlock").len(), 1, "the user is asked once");
    assert_eq!(app.events("new").len(), 1, "one agent was started");
    assert_eq!(app.standing("system").await["account"], FIRST);
}

/// The agent takes some seconds to start.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_while_the_agent_starts_goes_after_those_that_waited() {
    let app = app_with_a_keyring(|root| lock(root, Some(60))).await;
    let paused = app.root.join("agy/new.paused");
    std::fs::write(&paused, "").unwrap();
    let chat = app.chat().await;
    chat.send("SCENE-HELLO one").await;
    unlock(&app);
    eventually("the agent to start", async || status(&app, &chat).await.0 == "starting").await;
    let later = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        std::fs::remove_file(&paused).unwrap();
    };
    tokio::join!(chat.send("SCENE-HELLO two"), later);
    answered(&chat, 2).await;
    let read = read(&app);
    assert!(read[0].contains("one") && read[1].contains("two"), "in the order they were written: {read:?}");
}

/// A chat nobody is looking at, which another chat then writes to.
async fn told_while_locked(app: &App) -> Chat<'_> {
    let other = app.chat_with(json!({"provider": "codex"})).await;
    let chat = app.chat().await;
    chat.command("session.close", json!({})).await;
    lock(&app.root, Some(60));
    let told = app.post("/api/workbench/team", json!({"action": "send", "session": other.id, "to": chat.id, "text": "SCENE-HELLO one"})).await;
    assert_eq!(told["delivery"], "queued", "{told}");
    waits(app, &chat).await;
    assert!(app.drawn(&chat.id).await.to_string().contains("To unlock the system keyring, send a message."));
    chat
}

fn asked(app: &App) -> usize {
    app.events("unlock").len()
}

/// Nobody may be at the computer then.
#[tokio::test(flavor = "multi_thread")]
async fn what_another_chat_sends_waits_for_the_keyring_without_asking() {
    let app = app_with_a_keyring(|_| {}).await;
    let chat = told_while_locked(&app).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(asked(&app), 0, "the user was asked for a password without starting anything");
    unlock(&app);
    answered(&chat, 1).await;
    assert_eq!(asked(&app), 0, "the user was asked for a password without starting anything");
    not_started_while_locked(&app);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_users_own_message_asks_for_the_keyring_a_chat_waits_for() {
    let app = app_with_a_keyring(|_| {}).await;
    let chat = told_while_locked(&app).await;
    chat.send("SCENE-HELLO two").await;
    eventually("the prompt", async || asked(&app) == 1).await;
    waits(&app, &chat).await;
    unlock(&app);
    answered(&chat, 2).await;
    let read = read(&app);
    assert!(read[0].contains("one") && read[1].contains("two"), "in the order they were written: {read:?}");
    assert_eq!(asked(&app), 1, "the user is asked once");
    not_started_while_locked(&app);
}

/// Atelier sends a queue on once its account is under its usage level again.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_message_that_atelier_sends_on_does_not_ask_for_the_keyring() {
    let app = app_with_a_keyring(|_| {}).await;
    let chat = told_while_locked(&app).await;
    let send_on = async || {
        let sent = chat.command("prompt.push", json!({"from": {"kind": "limit", "label": "Usage is under its stop level again"}})).await;
        assert_eq!(sent["queued"]["pushed"], false, "it is not sent yet: {sent}");
        waits(&app, &chat).await;
    };
    send_on().await;
    chat.command("session.close", json!({})).await;
    send_on().await;
    assert_eq!(queue(&app, &chat).await.len(), 1);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(asked(&app), 0, "the user was asked for a password without starting anything");
    unlock(&app);
    answered(&chat, 1).await;
    assert_eq!(asked(&app), 0, "the user was asked for a password without starting anything");
    not_started_while_locked(&app);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_keyring_that_is_locked_again_at_once_is_not_asked_for_either() {
    let app = app_with_a_keyring(|_| {}).await;
    let chat = told_while_locked(&app).await;
    std::fs::rename(app.root.join("agy/keyring.locked"), app.root.join("agy/keyring.locks")).unwrap();
    eventually("the keyring to be locked again", async || app.root.join("agy/keyring.locked").exists()).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    waits(&app, &chat).await;
    assert_eq!(asked(&app), 0, "the user was asked for a password without starting anything");
    unlock(&app);
    answered(&chat, 1).await;
    not_started_while_locked(&app);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_waits_for_the_keyring_goes_on_waiting_while_it_is_gone() {
    let app = app_with_a_keyring(|_| {}).await;
    let chat = told_while_locked(&app).await;
    leave_the_desktop(&app);
    unlock(&app);
    // It looks at the keyring every five seconds.
    tokio::time::sleep(Duration::from_secs(6)).await;
    waits(&app, &chat).await;
    return_to_the_desktop(&app);
    answered(&chat, 1).await;
    assert_eq!(asked(&app), 0, "the user was asked for a password without starting anything");
}

/// Without a desktop nobody can be asked, and the message is not lost.
#[tokio::test(flavor = "multi_thread")]
async fn what_another_chat_sends_waits_while_the_keyring_is_gone() {
    let app = app_with_a_keyring(|_| {}).await;
    let other = app.chat_with(json!({"provider": "codex"})).await;
    let chat = app.chat().await;
    chat.command("session.close", json!({})).await;
    leave_the_desktop(&app);
    let told = app.post("/api/workbench/team", json!({"action": "send", "session": other.id, "to": chat.id, "text": "SCENE-HELLO one"})).await;
    assert_eq!(told["delivery"], "queued", "{told}");
    waits(&app, &chat).await;
    return_to_the_desktop(&app);
    answered(&chat, 1).await;
    assert_eq!(asked(&app), 0, "the user was asked for a password without starting anything");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_user_is_told_at_once_that_the_keyring_is_gone() {
    let app = app_with_a_keyring(|_| {}).await;
    let chat = told_while_locked(&app).await;
    leave_the_desktop(&app);
    chat.send("SCENE-HELLO two").await;
    eventually("the failure", async || status(&app, &chat).await.0 == "errored").await;
    assert!(app.drawn(&chat.id).await.to_string().contains(GONE));
    assert_eq!(queue(&app, &chat).await.len(), 2, "both messages are kept");
    return_to_the_desktop(&app);
    unlock(&app);
    chat.send("SCENE-HELLO three").await;
    answered(&chat, 3).await;
}

/// There is no turn to interrupt.
#[tokio::test(flavor = "multi_thread")]
async fn an_urgent_message_to_a_chat_that_waits_is_reported_as_queued() {
    let app = app_with_a_keyring(|_| {}).await;
    let chat = told_while_locked(&app).await;
    let other = app.chat_with(json!({"provider": "codex"})).await;
    let told = app.post("/api/workbench/team", json!({"action": "send", "session": other.id, "to": chat.id, "text": "SCENE-HELLO two", "urgent": true})).await;
    assert_eq!(told["delivery"], "queued", "{told}");
    assert!(told["queuedId"].is_string(), "it can be taken back: {told}");
    waits(&app, &chat).await;
    assert_eq!(queue(&app, &chat).await.len(), 2);
    unlock(&app);
    answered(&chat, 1).await;
    let given = read(&app).concat();
    assert!(given.contains("one") && given.contains("two"), "{given}");
}

/// The second time, the message is in the queue already, and Atelier sends that
/// one on.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_repeated_to_a_worker_that_waits_is_reported_as_queued() {
    let app = app_with_a_keyring(|_| {}).await;
    let main = app.chat_with(json!({"workers": {"provider": PROVIDER}})).await;
    lock(&app.root, Some(60));
    let made = app.post("/api/workbench/workers", json!({"action": "start", "session": main.id, "title": "coffee", "text": "SCENE-HELLO beans"})).await;
    let worker = app.open(made["workerId"].as_str().unwrap_or_else(|| panic!("{made}"))).await;
    for _ in 0..2 {
        worker.command("session.close", json!({})).await;
        let sent = app.post("/api/workbench/workers", json!({"action": "send", "session": main.id, "worker": worker.id, "text": "SCENE-HELLO milk"})).await;
        assert_eq!(sent["delivery"], "queued", "{sent}");
        waits(&app, &worker).await;
        assert_eq!(queue(&app, &worker).await.len(), 2, "the brief and the message, once each");
    }
    assert_eq!(asked(&app), 0, "the user was asked for a password without starting anything");
    unlock(&app);
    answered(&worker, 1).await;
    let given: Vec<String> = read(&app).into_iter().filter(|text| text.starts_with("SCENE-HELLO")).collect();
    assert_eq!(given.len(), 1, "the brief and the message go together: {given:?}");
    assert_eq!(given[0].matches("milk").count(), 1, "it is read once: {given:?}");
    not_started_while_locked(&app);
}

/// The wait can take hours, and the repository was looked at before it.
#[tokio::test(flavor = "multi_thread")]
async fn commands_added_to_the_repository_during_the_wait_are_asked_about() {
    let app = app_with_a_keyring(|root| lock(root, Some(60))).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    waits(&app, &chat).await;
    with_its_own_code(&app.root);
    unlock(&app);
    let ask = chat.event("ask.permission").await;
    assert!(ask.to_string().contains("hooks.json"), "it names the files: {ask}");
    assert!(!ran(&app) && app.events("new").is_empty(), "nothing ran while the question is open");
    chat.answer(&ask, "allow_always").await;
    answered(&chat, 1).await;
    assert!(ran(&app), "trusted, the repository's own code works");
    not_started_while_locked(&app);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_waits_for_the_keyring_and_its_main_chat_is_told() {
    let app = app_with_a_keyring(|_| {}).await;
    let main = app.chat_with(json!({"workers": {"provider": PROVIDER}})).await;
    lock(&app.root, Some(60));
    let made = app.post("/api/workbench/workers", json!({"action": "start", "session": main.id, "title": "coffee", "text": "SCENE-HELLO beans"})).await;
    let worker = app.open(made["workerId"].as_str().unwrap_or_else(|| panic!("{made}"))).await;
    waits(&app, &worker).await;
    let told = |what: &str| read(&app).into_iter().find(|text| text.contains(what));
    let report = "Worker \"coffee\" is waiting for the user: Unlock the system keyring";
    eventually("word that it waits", async || told(report).is_some()).await;
    let report = told(report).unwrap();
    assert!(!report.contains("interrupts"), "there is no agent to interrupt: {report}");
    assert_eq!(asked(&app), 0, "the user was asked for a password without starting anything");
    unlock(&app);
    answered(&worker, 1).await;
    not_started_while_locked(&app);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_waits_for_the_keyring_can_be_stopped_and_closed() {
    let app = app_with_a_keyring(|root| lock(root, Some(60))).await;
    let chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    for (end, state) in [("session.stop", "stopped"), ("session.close", "dormant")] {
        waits(&app, &chat).await;
        chat.command(end, json!({})).await;
        assert_eq!(app.saved(&chat.id).await["state"], state);
        assert_eq!(queue(&app, &chat).await, ["SCENE-HELLO"], "nobody has read the message");
        if state == "stopped" {
            chat.command("session.resume", json!({})).await;
        }
    }
    unlock(&app);
    assert!(app.events("new").is_empty(), "no agent was started");
    chat.send("SCENE-HELLO again").await;
    answered(&chat, 2).await;
    let read = read(&app);
    assert_eq!(read.iter().filter(|text| text.contains("again")).count(), 1, "each is read once: {read:?}");
    not_started_while_locked(&app);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_whose_keyring_stays_locked_fails_and_can_be_tried_again() {
    let app = app_with_a_keyring(|root| lock(root, None)).await;
    let chat = app.chat().await;
    eventually("the failure", async || app.saved(&chat.id).await["state"] == "errored").await;
    let drawn = app.drawn(&chat.id).await.to_string();
    assert!(drawn.contains(LOCKED), "it says what is wrong: {drawn}");
    not_started_while_locked(&app);
    lock(&app.root, Some(0));
    chat.send("SCENE-HELLO").await;
    answered(&chat, 1).await;
}

/// The user dismisses each prompt as soon as it is there.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_is_kept_when_the_wait_for_the_keyring_ends_at_once() {
    let app = app_with_a_keyring(|root| lock(root, None)).await;
    let chat = app.chat().await;
    let refused = async || while app.saved(&chat.id).await["state"] != "errored" {};
    let mut sent = Vec::new();
    for n in 1..=8 {
        // The next message comes while the wait ends.
        refused().await;
        assert_eq!(asked(&app), n, "each message asks for the password once");
        sent.push(format!("SCENE-HELLO {n}"));
        chat.send(&sent[n - 1]).await;
    }
    refused().await;
    assert_eq!(queue(&app, &chat).await, sent, "every message is kept, once and in order");
    lock(&app.root, Some(0));
    sent.push("SCENE-HELLO again".into());
    chat.send("SCENE-HELLO again").await;
    answered(&chat, sent.len()).await;
    let read = read(&app);
    assert!(read.iter().zip(&sent).all(|(read, sent)| read.starts_with(sent.as_str())), "{read:?}");
    not_started_while_locked(&app);
}

/// Nobody may be at the computer when guidance changes, and the agent that
/// runs already has its login.
#[tokio::test(flavor = "multi_thread")]
async fn changed_guidance_does_not_ask_for_a_locked_keyring() {
    let app = app_with_a_keyring(|_| {}).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    assert_eq!(text(&chat.rest().await), HELLO);
    lock(&app.root, Some(60));

    change_the_guidance(&app).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    answered(&chat, 2).await;
    assert_eq!(reopened(&app), None, "the agent that runs goes on");
    assert!(app.events("unlock").is_empty(), "the user was asked for a password without starting anything");

    unlock(&app);
    eventually("the new guidance", async || reopened(&app).is_some_and(|entry| entry["guidance"].as_str().unwrap_or_default().contains("Celsius"))).await;

    // Answered, the agent is there and the reload is over.
    chat.send("SCENE-HELLO").await;
    answered(&chat, 3).await;

    // The user can ask for the reload, and is then asked for the password.
    lock(&app.root, Some(60));
    chat.command("session.reload", json!({})).await;
    waits(&app, &chat).await;
    unlock(&app);
    chat.send("SCENE-HELLO").await;
    answered(&chat, 4).await;
    not_started_while_locked(&app);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_of_the_program_waits_for_a_locked_keyring() {
    let app = app_with_a_keyring(|_| {}).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    assert_eq!(text(&chat.rest().await), HELLO);
    // The login of this one is not in the keyring.
    let second = app.second_account().await;
    let mut other = app.chat_with(json!({"profileId": second})).await;
    other.send("SCENE-HELLO").await;
    other.rest().await;
    lock(&app.root, Some(60));
    let program = app.root.join("tools/agy");
    std::fs::write(&program, std::fs::read_to_string(&program).unwrap() + "# Another build.\n").unwrap();
    eventually("the updated program in the other chat", async || reopened_as(&app, SECOND).is_some()).await;
    // Every chat is looked at every five seconds.
    tokio::time::sleep(Duration::from_secs(6)).await;
    chat.send("SCENE-HELLO").await;
    answered(&chat, 2).await;
    assert_eq!(reopened(&app), None, "the agent that runs goes on");
    assert_eq!(asked(&app), 0, "the user was asked for a password without starting anything");
    not_started_while_locked(&app);
    unlock(&app);
    eventually("the updated program", async || reopened(&app).is_some()).await;
    chat.send("SCENE-HELLO").await;
    answered(&chat, 3).await;
}

/// Another agent could not read the login then.
#[tokio::test(flavor = "multi_thread")]
async fn the_agent_that_runs_goes_on_while_the_keyring_is_gone() {
    let app = app_with_a_keyring(|_| {}).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    assert_eq!(text(&chat.rest().await), HELLO);
    leave_the_desktop(&app);
    change_the_guidance(&app).await;
    chat.send("SCENE-HELLO").await;
    answered(&chat, 2).await;
    assert_eq!(reopened(&app), None, "the agent that runs goes on");
    return_to_the_desktop(&app);
    eventually("the new guidance", async || reopened(&app).is_some()).await;
    chat.send("SCENE-HELLO").await;
    answered(&chat, 3).await;
    assert_eq!(asked(&app), 0, "the user was asked for a password without starting anything");
}

/// A login made while the keyring was locked is in the folder. An older one in
/// the keyring would be back once that is unlocked, and Antigravity removes it
/// only then.
fn also_signed_in_in_the_folder(root: &Path) {
    write(&root.join("home/.gemini").join(TOKEN), &json!({"email": SECOND, "plan": "Google AI Pro"}).to_string());
}

/// The program would remove the login in the folder, leave the other and fail.
#[tokio::test(flavor = "multi_thread")]
async fn signing_out_is_refused_while_the_keyring_with_the_other_login_is_gone() {
    let app = app_with_a_keyring(also_signed_in_in_the_folder).await;
    leave_the_desktop(&app);
    // A chat is what tells the plan.
    app.chat().await;
    let before = app.standing("system").await;
    assert!(before["account"] == SECOND && before["plan"].is_string(), "{before}");
    let (status, answer) = app.ask(reqwest::Method::POST, "/api/workbench/command", Some(json!({"type": "provider.logout", "provider": PROVIDER}))).await;
    assert!(status >= 400 && answer.to_string().contains(GONE), "{status} {answer}");
    assert_eq!(app.standing("system").await, before, "nothing was removed");
    return_to_the_desktop(&app);
    app.command(json!({"type": "provider.logout", "provider": PROVIDER})).await;
    assert_eq!(app.standing("system").await["signedIn"], false);
    assert!(!app.root.join("agy/keyring.json").exists(), "the older login is still in the keyring");
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_unlocks_the_keyring_when_there_is_a_login_in_the_folder_too() {
    let app = app_with_a_keyring(|root| {
        also_signed_in_in_the_folder(root);
        lock(root, Some(0));
    }).await;
    assert_eq!(app.standing("system").await["account"], SECOND);
    assert_eq!(asked(&app), 0, "the login in the folder works without the keyring");
    app.command(json!({"type": "provider.logout", "provider": PROVIDER})).await;
    assert_eq!(asked(&app), 1);
    let standing = app.standing("system").await;
    assert_eq!(standing["signedIn"], false, "{standing}");
    assert!(!app.root.join("agy/keyring.json").exists(), "the older login is still in the keyring");
    not_started_while_locked(&app);
}

/// Antigravity asks for the password even then, and gets nothing for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_sign_in_does_not_need_the_keyring() {
    let app = app_with_a_keyring(|root| {
        std::fs::remove_file(root.join("home/.gemini/antigravity-unified-session")).unwrap();
        std::fs::remove_file(root.join("agy/keyring.json")).unwrap();
        lock(root, None);
    }).await;
    let standing = app.standing("system").await;
    assert_eq!(standing["signedIn"], false, "{standing}");
    app.sign_in("system", "first").await;
    assert_eq!(app.standing("system").await["account"], FIRST);
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    assert_eq!(text(&chat.rest().await), HELLO);
    assert!(app.events("unlock").is_empty() && app.events("keyring-locked").is_empty(), "the user was asked for a password that is not needed");
    unlock(&app);
    assert_eq!(app.standing("system").await["account"], FIRST, "it is still signed in once the keyring is unlocked");
    // Antigravity removes this login, and then fails at the keyring.
    lock(&app.root, None);
    app.command(json!({"type": "provider.logout", "provider": PROVIDER})).await;
    assert_eq!(app.standing("system").await["signedIn"], false);
    assert_eq!(asked(&app), 0, "the user was asked for a password that is not needed");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mark_left_in_the_terminal_does_not_sign_the_user_out() {
    let app = app_with_a_keyring(|root| {
        lock(root, Some(0));
        leave_the_mark(root);
    }).await;
    let standing = app.standing("system").await;
    assert!(standing["unknown"].as_str().unwrap_or_default().starts_with(LOCKED), "it says what is wrong: {standing}");
    unlock(&app);
    eventually("the login in the unlocked keyring", async || app.standing("system").await["account"] == FIRST).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_added_account_does_not_need_the_keyring() {
    let app = app_with_a_keyring(|root| lock(root, None)).await;
    let second = app.second_account().await;
    let mut chat = app.chat_with(json!({"profileId": second})).await;
    chat.send("SCENE-HELLO").await;
    assert_eq!(text(&chat.rest().await), HELLO);
    assert!(app.events("unlock").is_empty(), "the user was asked for a password that is not needed");
}

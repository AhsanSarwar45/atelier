//! The Android app is notified by the server itself, over the local network:
//! it keeps `GET /api/push/listen` open and draws every note that arrives. No
//! push service, account or browser is involved.
//!
//! These run the real server with a real chat; only the provider's program is
//! a stand-in (`agy_app.rs`).

use crate::agy_app::{app, App};
use futures::StreamExt;
use serde_json::{json, Value};
use std::time::Duration;

/// Long enough for a note that was sent to have arrived.
const QUIET: Duration = Duration::from_secs(2);
const SOON: Duration = Duration::from_secs(15);

/// The app with a normal project: a test project is never announced.
async fn with_a_project() -> App {
    let mut app = app().await;
    let folder = app.root.join("home/keystone");
    std::fs::create_dir_all(&folder).unwrap();
    app.project = app.post("/api/projects", json!({"name": "Keystone", "path": folder, "isTest": false})).await;
    app
}

/// One phone's open connection.
struct Phone {
    bytes: futures::stream::BoxStream<'static, reqwest::Result<axum::body::Bytes>>,
    unread: String,
}

impl Phone {
    async fn listens(app: &App, query: &str) -> Phone {
        let answer = reqwest::get(format!("http://127.0.0.1:{}/api/push/listen{query}", app.port)).await.unwrap();
        let kind = answer.headers().get("content-type").and_then(|kind| kind.to_str().ok()).unwrap_or_default().to_string();
        assert!(answer.status().is_success() && kind.starts_with("text/event-stream"), "the phone cannot listen: {} {kind}", answer.status());
        let mut phone = Phone { bytes: answer.bytes_stream().boxed(), unread: String::new() };
        // The server says it is connected before anything else, so a phone
        // knows its connection works without waiting for a note.
        let (event, _) = phone.frame(SOON).await.expect("the server never said that the phone is connected");
        assert_eq!(event, "ready");
        phone
    }

    /// The next event and its data, or nothing within `wait`.
    async fn frame(&mut self, wait: Duration) -> Option<(String, Value)> {
        let read = async {
            loop {
                if let Some((frame, rest)) = self.unread.split_once("\n\n") {
                    let (frame, rest) = (frame.to_string(), rest.to_string());
                    self.unread = rest;
                    let field = |name: &str| frame.lines().find_map(|line| line.strip_prefix(name)).map(|value| value.trim().to_string());
                    if let Some(event) = field("event:") {
                        let data = field("data:").unwrap_or_default();
                        return (event, serde_json::from_str(&data).unwrap_or(Value::Null));
                    }
                    continue;
                }
                let more = self.bytes.next().await.expect("the server closed the phone's connection").unwrap();
                self.unread.push_str(&String::from_utf8_lossy(&more));
            }
        };
        tokio::time::timeout(wait, read).await.ok()
    }

    async fn note(&mut self) -> Value {
        let (event, note) = self.frame(SOON).await.expect("no note reached the phone");
        assert_eq!(event, "note", "{note}");
        note
    }

    async fn hears_nothing(&mut self, why: &str) {
        assert_eq!(self.frame(QUIET).await, None, "{why}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_hears_every_reply_and_no_new_chat() {
    let app = with_a_project().await;
    let mut phone = Phone::listens(&app, "").await;

    let mut chat = app.chat().await;
    phone.hears_nothing("a new chat was announced before it was asked anything").await;

    for reply in 1..=2 {
        chat.send("hello").await;
        chat.rest().await;
        let note = phone.note().await;
        assert_eq!(note["body"], "Response ready", "reply {reply}: {note}");
        assert!(note["title"].as_str().is_some_and(|title| !title.is_empty()), "{note}");
        assert!(note["href"].as_str().is_some_and(|href| href.starts_with("/project?id=") && href.contains(&chat.id)), "the note does not open its chat: {note}");
        assert_eq!(note["needsAction"], false, "{note}");
        phone.hears_nothing("one reply was announced twice").await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_that_was_away_hears_once_what_it_missed() {
    let app = with_a_project().await;
    let mut chat = app.chat().await;
    let left = chrono::Utc::now().to_rfc3339().replace('+', "%2B");
    chat.send("hello").await;
    chat.rest().await;

    let mut phone = Phone::listens(&app, &format!("?after={left}")).await;
    let missed = phone.note().await;
    assert_eq!(missed["body"], "Response ready", "{missed}");
    let heard = missed["at"].as_str().expect("a note says when it happened").replace('+', "%2B");
    drop(phone);

    let mut phone = Phone::listens(&app, &format!("?after={heard}")).await;
    phone.hears_nothing("a note the phone already had was sent again").await;

    // A phone connecting for the first time is not sent the whole tray.
    let mut new = Phone::listens(&app, "").await;
    new.hears_nothing("a new phone was sent old notes").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_hears_only_the_kinds_it_asked_for() {
    let app = with_a_project().await;
    let mut phone = Phone::listens(&app, "?updates=false").await;
    let mut chat = app.chat().await;
    chat.send("hello").await;
    chat.rest().await;
    phone.hears_nothing("a finished chat was announced to a phone that disabled other updates").await;
}

/// `off` lists the kinds that are off, as the settings page saves them.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_is_not_sent_a_kind_that_is_off() {
    let app = with_a_project().await;
    let mut without = Phone::listens(&app, "?off=finished,review").await;
    let mut with = Phone::listens(&app, "?off=review").await;
    let mut chat = app.chat().await;
    chat.send("hello").await;
    chat.rest().await;
    assert_eq!(with.note().await["body"], "Response ready");
    without.hears_nothing("a finished response was announced to a phone with that kind off").await;
}

/// A worker's end is its orchestrator's to hear: only the orchestrator's own
/// reply reaches the user.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_hears_the_orchestrator_and_not_its_worker() {
    let app = with_a_project().await;
    let mut phone = Phone::listens(&app, "").await;
    let mut orchestrator = app.chat_with(json!({"workers": {"provider": crate::agy_app::PROVIDER}})).await;
    let started = app
        .post("/api/workbench/workers", json!({"action": "start", "session": orchestrator.id, "title": "Login form", "text": "hello"}))
        .await;
    let worker = started["workerId"].as_str().unwrap_or_else(|| panic!("no worker: {started}")).to_string();
    // The report of the worker's end starts the orchestrator's turn.
    orchestrator.rest().await;
    let note = phone.note().await;
    let href = note["href"].as_str().unwrap_or_default();
    assert!(!href.contains(&worker), "the worker's end was announced to the user: {note}");
    assert!(href.contains(&orchestrator.id), "{note}");
    phone.hears_nothing("the worker's end was announced to the user").await;
}

/// The orchestrator hears that its worker waits, so the user does only after
/// enabling worker requests.
#[tokio::test(flavor = "multi_thread")]
async fn a_workers_request_reaches_only_a_phone_that_enabled_them() {
    let app = with_a_project().await;
    // No `off` is the default, and a list without `worker` enables them.
    let mut default = Phone::listens(&app, "?updates=false").await;
    let mut enabled = Phone::listens(&app, "?off=finished").await;
    let orchestrator = app.chat_with(json!({"workers": {"provider": crate::agy_app::PROVIDER}})).await;
    let started = app
        .post("/api/workbench/workers", json!({"action": "start", "session": orchestrator.id, "title": "Login form", "text": "SCENE-WORK"}))
        .await;
    let worker = started["workerId"].as_str().unwrap_or_else(|| panic!("no worker: {started}")).to_string();
    let note = enabled.note().await;
    assert!(note["href"].as_str().unwrap_or_default().contains(&worker) && note["needsAction"] == true, "{note}");
    // The worker's report quotes its scene, so the orchestrator asks for a
    // permission of its own, which is the user's to hear.
    while let Some((_, note)) = default.frame(QUIET).await {
        let href = note["href"].as_str().unwrap_or_default();
        assert!(!href.contains(&worker), "a worker's request was announced by default: {note}");
        assert!(href.contains(&orchestrator.id), "{note}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_test_notification_reaches_every_phone() {
    let app = with_a_project().await;
    // Whatever it asked to hear about: the test shows that notifications work.
    let mut phones = [Phone::listens(&app, "").await, Phone::listens(&app, "?updates=false&needsAction=false").await];

    let sent = app.post("/api/push/test", json!({})).await;
    assert_eq!(sent["sent"], 2, "{sent}");
    for phone in &mut phones {
        assert_eq!(phone.note().await["title"], "Test notification");
    }

    drop(phones);
    tokio::time::sleep(QUIET).await;
    let sent = app.post("/api/push/test", json!({})).await;
    assert_eq!(sent["sent"], 0, "a phone that disconnected is still counted: {sent}");
}

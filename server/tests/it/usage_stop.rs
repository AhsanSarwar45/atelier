//! Stopping every chat on an account whose usage reached the stop level set
//! for it (docs/designs/stop-at-usage-limit.md).
//!
//! Some accounts carry extra usage past their plan, billed on top; others the
//! user wants to keep a share of. A user who sets a stop level for an account
//! wants nothing to spend past it: every chat on the account stops, and
//! nothing on it starts again until the reading falls back under the level,
//! or the level is raised or turned off.
//!
//! The provider is the only thing faked: a factory that writes the chat's row
//! from its start command and hands back a driver that records its commands.
//! The registry, the settings route and the database are the real ones.

use atelier::routes::limit_settings::limit_settings_routes;
use atelier::workbench::{
    actor::ChatDb,
    protocol::{Command, CommandKind},
    registry::{DriverFuture, LaunchFuture, LaunchedSession, ProviderDriver, RegistryPaths, SessionFactory, WorkbenchRegistry},
    store::Session,
    usage_stop,
};
use axum::body::Body;
use http_body_util::BodyExt;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tower::ServiceExt;

/// A driver that answers every command and remembers whether it was closed.
struct Driver {
    closed: Arc<AtomicBool>,
}

impl ProviderDriver for Driver {
    fn provider(&self) -> &'static str {
        "claude"
    }
    fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
        if matches!(command.kind, CommandKind::SessionClose | CommandKind::SessionStop) {
            self.closed.store(true, Ordering::SeqCst);
        }
        Box::pin(async { Ok(json!({"ok": true, "messageId": "message-1"})) })
    }
    fn close<'a>(&'a mut self) -> DriverFuture<'a> {
        self.closed.store(true, Ordering::SeqCst);
        Box::pin(async { Ok(json!({"ok": true})) })
    }
}

/// Writes the chat's row from the start command, as a real start does, and
/// keeps each chat's "closed" flag where the test can read it.
struct Provider {
    closed: Arc<std::sync::Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

/// The chat's row, read or written from the start command as a real start does.
async fn row(database: &ChatDb, command: &Command) -> Result<Session, String> {
    let field = |key: &str| command.fields.get(key).cloned().unwrap_or(Value::Null);
    let id = field("sessionId").as_str().unwrap_or("unnamed").to_string();
    if let Some(session) = database.get_session(id.clone()).await? {
        return Ok(session);
    }
    let session: Session = serde_json::from_value(json!({
        "id": id, "provider": field("provider"), "externalId": null,
        "projectId": "project-1", "projectPath": "/project", "cwd": "/project",
        "model": null, "permissionMode": "default", "effort": null,
        "collaborationMode": null, "profile": field("profileId"), "title": id,
        "state": "idle", "origin": "app",
        "createdAt": "2026-12-05T00:00:00.000Z", "lastActiveAt": "2026-12-05T00:00:00.000Z",
        "lastSpokeAt": null, "begunBy": "person",
    }))
    .map_err(|error| error.to_string())?;
    database.create_session(session.clone()).await?;
    Ok(session)
}

impl SessionFactory for Provider {
    fn launch<'a>(&'a self, database: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
        let closed = self.closed.clone();
        Box::pin(async move {
            let session = row(&database, command).await?;
            let flag = Arc::new(AtomicBool::new(false));
            closed.lock().unwrap().insert(session.id.clone(), flag.clone());
            Ok(LaunchedSession {
                session_id: session.id.clone(),
                reply: serde_json::to_value(&session).unwrap(),
                driver: Some(Box::new(Driver { closed: flag })),
            })
        })
    }

    fn create_held<'a>(&'a self, database: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
        Box::pin(async move {
            let session = row(&database, command).await?;
            Ok(LaunchedSession {
                session_id: session.id.clone(),
                reply: serde_json::to_value(&session).unwrap(),
                driver: None,
            })
        })
    }
}

struct Fixture {
    _directory: tempfile::TempDir,
    registry: Arc<WorkbenchRegistry>,
    closed: Arc<std::sync::Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

impl Fixture {
    fn closed(&self, id: &str) -> bool {
        self.closed.lock().unwrap().get(id).is_some_and(|flag| flag.load(Ordering::SeqCst))
    }
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    crate::database_fixture::seed_workbench(directory.path());
    let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
    let paths = RegistryPaths {
        home: directory.path().to_path_buf(),
        system: std::collections::BTreeMap::from([("claude", directory.path().join("claude")), ("codex", directory.path().join("codex"))]),
        profiles: directory.path().join("profiles"),
        media: directory.path().join("media"),
    };
    let closed = Arc::default();
    let registry = Arc::new(WorkbenchRegistry::new(database, paths, Arc::new(Provider { closed: Arc::clone(&closed) })));
    Fixture { _directory: directory, registry, closed }
}

fn command(kind: CommandKind, fields: Value) -> Command {
    Command { kind, fields: fields.as_object().cloned().unwrap_or_else(Map::new) }
}

/// Start chat `id` on `provider`'s account `profile` (`None` is the computer's own).
async fn started(fixture: &Fixture, id: &str, provider: &str, profile: Option<&str>) {
    let start = command(
        CommandKind::SessionStart,
        json!({"sessionId": id, "provider": provider, "profileId": profile, "projectPath": "/project", "projectId": "project-1"}),
    );
    fixture.registry.execute(&start).await.unwrap_or_else(|error| panic!("{id} did not start: {error}"));
    assert!(fixture.registry.has_driver(id).await, "{id} has no driver after starting");
}

async fn send(fixture: &Fixture, id: &str, text: &str) -> Result<Value, String> {
    let tell = command(CommandKind::PromptSend, json!({"sessionId": id, "text": text, "images": []}));
    fixture.registry.execute(&tell).await
}

/// Each test names its own accounts: which accounts are stopped is held for
/// the whole server, and the tests run side by side in one program.
fn unique(name: &str) -> String {
    format!("{name}-{}", uuid::Uuid::new_v4().simple())
}

fn reading(session: Value, week: Value, models: Value) -> Value {
    let mut windows = vec![
        json!({"key": "session", "label": "5h", "percent": session, "severity": "normal"}),
        json!({"key": "week", "label": "Week", "percent": week, "severity": "normal"}),
    ];
    windows.extend(models.as_array().unwrap().iter().cloned());
    json!({"available": true, "windows": windows})
}

#[test]
fn an_account_is_at_its_level_when_any_window_reaches_it() {
    let model = |percent: f64| json!([{"key": "week-opus", "label": "Opus", "percent": percent, "severity": "ok"}]);
    assert!(usage_stop::at_level(&reading(json!(100.0), json!(40.0), json!([])), 100), "a full session window");
    assert!(usage_stop::at_level(&reading(json!(12.0), json!(100.0), json!([])), 100), "a full week");
    assert!(usage_stop::at_level(&reading(json!(12.0), json!(40.0), model(100.0)), 100), "a full per-model week");
    assert!(usage_stop::at_level(&reading(json!(101.5), json!(40.0), json!([])), 100), "past the limit, on extra usage");
    assert!(!usage_stop::at_level(&reading(json!(99.9), json!(99.0), model(99.5)), 100), "nearly full is not full");
    assert!(usage_stop::at_level(&reading(json!(12.0), json!(80.0), json!([])), 80), "a week at a level of 80%");
    assert!(usage_stop::at_level(&reading(json!(12.0), json!(40.0), model(85.0)), 80), "a model past a level of 80%");
    assert!(!usage_stop::at_level(&reading(json!(79.9), json!(40.0), json!([])), 80), "under a level of 80%");
    assert!(!usage_stop::at_level(&reading(Value::Null, Value::Null, json!([])), 10), "no figures says nothing");
    assert!(!usage_stop::at_level(&json!({"available": false}), 10), "an unreadable account says nothing");
}

#[test]
fn a_round_stops_each_account_at_its_own_level() {
    let at = |percent: f64| reading(json!(percent), json!(10.0), json!([]));
    let levels = usage_stop::Levels::from([
        ("claude/work".to_string(), 100),
        ("claude/keep".to_string(), 80),
        ("codex/system".to_string(), 90),
        ("claude/back".to_string(), 90),
        ("claude/raised".to_string(), 95),
    ]);
    let readings = HashMap::from([
        ("claude/work".to_string(), at(100.0)),
        ("claude/keep".to_string(), at(82.0)),
        ("claude/system".to_string(), at(100.0)),
        ("codex/system".to_string(), at(85.0)),
        ("claude/back".to_string(), at(50.0)),
        ("claude/raised".to_string(), at(91.0)),
        ("claude/gone".to_string(), at(100.0)),
    ]);
    // `claude/back` was stopped and has reset; `claude/raised` was stopped at
    // 90% and its level is now 95%; `claude/gone` no longer has a level.
    let stopped = HashSet::from(["claude/back".to_string(), "claude/raised".to_string(), "claude/gone".to_string()]);
    let decision = usage_stop::decide(&levels, &readings, &stopped);
    assert_eq!(
        decision.stop,
        vec!["claude/keep".to_string(), "claude/work".to_string()],
        "each account stops at its own level, and only one with a level stops"
    );
    assert_eq!(
        decision.release,
        vec!["claude/back".to_string(), "claude/gone".to_string(), "claude/raised".to_string()]
    );

    // An account already stopped and still at its level is neither stopped again nor released.
    let both = HashSet::from(["claude/keep".to_string(), "claude/work".to_string()]);
    let again = usage_stop::decide(&levels, &readings, &both);
    assert!(again.stop.is_empty() && again.release.is_empty(), "{again:?}");
    // A reading that could not be taken leaves a stopped account stopped.
    let unread = usage_stop::decide(&levels, &HashMap::new(), &HashSet::from(["claude/work".to_string()]));
    assert!(unread.release.is_empty(), "a missing reading released the account: {unread:?}");
}

#[tokio::test]
async fn stopping_an_account_closes_every_chat_on_it_and_no_other() {
    let fixture = fixture();
    let work = unique("work");
    started(&fixture, "on-work", "claude", Some(&work)).await;
    started(&fixture, "worker-on-work", "claude", Some(&work)).await;
    started(&fixture, "on-own", "claude", None).await;
    started(&fixture, "codex-same-name", "codex", Some(&work)).await;

    let stopped = usage_stop::stop_account(&fixture.registry, "claude", &work, 90).await;

    let mut stopped = stopped;
    stopped.sort();
    assert_eq!(stopped, vec!["on-work".to_string(), "worker-on-work".to_string()]);
    for id in ["on-work", "worker-on-work"] {
        assert!(!fixture.registry.has_driver(id).await, "{id} still has a driver");
        assert!(fixture.closed(id), "{id}'s provider was never closed");
    }
    for id in ["on-own", "codex-same-name"] {
        assert!(fixture.registry.has_driver(id).await, "{id} on another account was stopped");
        assert!(!fixture.closed(id), "{id} on another account was closed");
    }
    let said = format!("{:?}", fixture.registry.database().transcript_items("on-work".into(), None, 50).await.unwrap());
    assert!(said.contains("Stopped: usage at 90%"), "the chat does not say why it stopped: {said}");
    usage_stop::release("claude", &work);
}

#[tokio::test]
async fn a_stopped_account_refuses_every_new_turn_until_it_is_released() {
    let fixture = fixture();
    let work = unique("work");
    started(&fixture, "chat", "claude", Some(&work)).await;
    started(&fixture, "elsewhere", "claude", None).await;
    usage_stop::stop_account(&fixture.registry, "claude", &work, 80).await;

    let refused = send(&fixture, "chat", "continue").await.expect_err("a message started a stopped account's chat");
    assert!(refused.contains("80%"), "the refusal does not say why: {refused}");
    assert!(!fixture.registry.has_driver("chat").await, "the refused message launched the chat");

    let start = command(
        CommandKind::SessionStart,
        json!({"sessionId": "chat", "provider": "claude", "profileId": work, "projectPath": "/project", "projectId": "project-1"}),
    );
    let refused = fixture.registry.execute(&start).await.expect_err("a stopped account's chat started again");
    assert!(refused.contains("80%"), "the refusal does not say why: {refused}");
    assert_eq!(
        usage_stop::refusal("claude", Some(&work)).map(|said| said.contains("80%")),
        Some(true),
        "side calls (watchers, the ledger scribe, commit messages) are not refused"
    );

    send(&fixture, "elsewhere", "go on").await.expect("a chat on another account was refused");

    usage_stop::release("claude", &work);
    assert_eq!(usage_stop::refusal("claude", Some(&work)), None);
    send(&fixture, "chat", "continue").await.expect("the released account still refuses");
    assert!(fixture.registry.has_driver("chat").await);
}

#[tokio::test]
async fn a_new_chat_on_a_stopped_account_is_made_without_its_agent() {
    let fixture = fixture();
    let work = unique("work");
    usage_stop::stop_account(&fixture.registry, "claude", &work, 80).await;

    let start = command(
        CommandKind::SessionStart,
        json!({"sessionId": "held", "provider": "claude", "profileId": work, "projectPath": "/project",
               "projectId": "project-1", "brief": {"text": "Write the plan"}}),
    );
    let made = fixture.registry.execute(&start).await.expect("a new chat on a stopped account was not made");
    assert_eq!(made["id"], "held");
    assert!(!fixture.registry.has_driver("held").await, "the stopped account's agent was started");
    let said = format!("{:?}", fixture.registry.database().transcript_items("held".into(), None, 50).await.unwrap());
    assert!(said.contains("Stopped: usage at 80%"), "the new chat does not say why it cannot run: {said}");
    let waiting = fixture.registry.database().queued_messages("held".into()).await.unwrap();
    assert!(
        waiting.iter().any(|queued| queued["text"] == "Write the plan"),
        "the brief it was started with was lost: {waiting:?}"
    );

    // Starting a chat goes straight to it: reading it starts nothing.
    let open = command(CommandKind::SessionOpen, json!({"sessionId": "held"}));
    let opened = fixture.registry.execute(&open).await.unwrap();
    assert_eq!(opened["state"], "dormant", "a chat without an agent is closed: {opened}");
    assert!(!fixture.registry.has_driver("held").await, "opening the chat started the stopped account's agent");

    let refused = send(&fixture, "held", "go").await.expect_err("a message started a stopped account's agent");
    assert!(refused.contains("80%"), "the refusal does not say why: {refused}");
    assert!(!fixture.registry.has_driver("held").await);

    usage_stop::release("claude", &work);
    send(&fixture, "held", "go").await.expect("the chat did not start once the stop lifted");
    assert!(fixture.registry.has_driver("held").await, "the first message after the stop did not start the agent");
}

#[tokio::test]
async fn a_page_is_told_which_accounts_are_stopped() {
    let fixture = fixture();
    let work = unique("work");
    usage_stop::stop_account(&fixture.registry, "claude", &work, 70).await;
    let frame = usage_stop::stopped_frame();
    assert_eq!(frame["kind"], "usage-stop");
    assert_eq!(frame["stopped"][format!("claude/{work}")], 70, "{frame}");
    usage_stop::release("claude", &work);
    assert!(usage_stop::stopped_frame()["stopped"].get(format!("claude/{work}")).is_none());
}

/// Send `body` to the settings route; the status and the JSON answer.
async fn settings(db: &Arc<atelier::db::Database>, method: &str, body: Option<Value>) -> (u16, Value) {
    let app = axum::Router::new().nest("/api", limit_settings_routes().with_state(Arc::clone(db)));
    let building = axum::http::Request::builder()
        .method(method)
        .uri("/api/settings/limits")
        .header("host", "localhost:3008");
    let request = match body {
        Some(json) => building.header("content-type", "application/json").body(Body::from(json.to_string())),
        None => building.body(Body::empty()),
    }
    .unwrap();
    let answer = app.oneshot(request).await.unwrap();
    let status = answer.status().as_u16();
    let bytes = answer.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn the_settings_keep_each_accounts_stop_level() {
    let db = Arc::new(atelier::db::Database::new_in_memory().unwrap());
    let (_, first) = settings(&db, "GET", None).await;
    assert_eq!(first["stopAt"], json!({}), "an account has a stop level before anyone set one: {first}");

    let levels = json!({"claude/work": 100, "codex/system": 85});
    let (status, saved) = settings(&db, "PUT", Some(json!({"autoResume": false, "stopAt": levels}))).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["stopAt"], levels);
    assert_eq!(settings(&db, "GET", None).await.1["stopAt"], levels);
    assert_eq!(
        usage_stop::stop_levels(&db).unwrap(),
        usage_stop::Levels::from([("claude/work".to_string(), 100), ("codex/system".to_string(), 85)]),
        "the watcher does not read what the screen saved"
    );

    // A screen that sends only `autoResume` keeps the levels.
    settings(&db, "PUT", Some(json!({"autoResume": true}))).await;
    assert_eq!(settings(&db, "GET", None).await.1["stopAt"], levels);

    let (status, refused) = settings(&db, "PUT", Some(json!({"autoResume": false, "stopAt": {"not an account": 90}}))).await;
    assert_eq!(status, 400, "a malformed account was saved: {refused}");
    for level in [0, 9, 101] {
        let (status, refused) = settings(&db, "PUT", Some(json!({"autoResume": false, "stopAt": {"claude/work": level}}))).await;
        assert_eq!(status, 400, "a stop level of {level}% was saved: {refused}");
    }
    assert_eq!(settings(&db, "GET", None).await.1["stopAt"], levels, "a refused save changed the levels");

    settings(&db, "PUT", Some(json!({"autoResume": false, "stopAt": {}}))).await;
    assert_eq!(settings(&db, "GET", None).await.1["stopAt"], json!({}));
}

#[tokio::test]
async fn the_settings_say_which_accounts_are_stopped() {
    let fixture = fixture();
    let db = Arc::new(atelier::db::Database::new_in_memory().unwrap());
    let work = unique("work");
    let key = format!("claude/{work}");
    usage_stop::stop_account(&fixture.registry, "claude", &work, 95).await;
    let (_, answer) = settings(&db, "GET", None).await;
    let stopped = answer["stopped"].as_array().cloned().unwrap_or_default();
    assert!(stopped.contains(&json!(key)), "a stopped account is not reported: {answer}");
    usage_stop::release("claude", &work);
    let (_, answer) = settings(&db, "GET", None).await;
    assert!(!answer["stopped"].as_array().unwrap().contains(&json!(key)), "a released account is still reported");
}

#[tokio::test]
async fn when_the_stop_lifts_the_chats_it_held_are_sent_on() {
    let fixture = fixture();
    let work = unique("work");
    started(&fixture, "cut-off", "claude", Some(&work)).await;
    started(&fixture, "between-turns", "claude", Some(&work)).await;
    let thinking = json!({"type": "session.state", "sessionId": "cut-off", "seq": 0, "at": "2026-12-01T00:00:01.000Z", "state": "thinking", "label": ""});
    fixture.registry.database().append(serde_json::from_value(thinking).unwrap()).await.unwrap();
    usage_stop::stop_account(&fixture.registry, "claude", &work, 80).await;
    let start = command(
        CommandKind::SessionStart,
        json!({"sessionId": "held-new", "provider": "claude", "profileId": work, "projectPath": "/project",
               "projectId": "project-1", "brief": {"text": "Write the plan"}}),
    );
    fixture.registry.execute(&start).await.expect("a new chat on a stopped account was not made");

    let held = usage_stop::release("claude", &work);
    let mut names: Vec<&str> = held.iter().map(String::as_str).collect();
    names.sort();
    assert_eq!(names, vec!["cut-off", "held-new"], "the stop held the wrong chats");
    usage_stop::send_on(&fixture.registry, held).await;

    assert!(fixture.registry.has_driver("held-new").await, "the new chat's first message did not start it");
    assert!(
        fixture.registry.database().queued_messages("held-new".into()).await.unwrap().is_empty(),
        "the new chat's first message is still waiting"
    );
    assert!(fixture.registry.has_driver("cut-off").await, "the chat cut off mid-turn was not continued");
    assert!(!fixture.registry.has_driver("between-turns").await, "a chat that was between turns was started");
}

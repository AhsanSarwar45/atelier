//! Topic ledgers and watchers (docs/designs/ledgers-and-watchers.md).
//!
//! A ledger is a named record for one area of work: what was tried,
//! measured, decided, researched and ruled out, and what is in progress.
//! Chats attach to topics; only attached chats hear of a ledger. Watchers
//! are side agents the app runs on a chat's events, on an interval and after
//! a number of tool calls; they write to the ledger and warn the chat and its
//! orchestrator.
//!
//! One thing is faked, the provider: a factory that keeps the chat's row and
//! a driver that records every command it is sent. A watcher's own side chat
//! is played by that driver: a prompt sent to it is answered by the
//! `tests/fixtures/watchers/claude` stand-in, streamed back as the chat's
//! reply, and Stop ends its turn. Everything else is the real router,
//! registry, database and git.

use atelier::routes::workbench::{router, WorkbenchState};
use atelier::workbench::{
    actor::ChatDb,
    protocol::Command,
    registry::{DriverFuture, LaunchFuture, LaunchedSession, ProviderDriver, RegistryPaths, SessionFactory, WorkbenchRegistry},
    store::Session,
};
use axum::body::Body;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

type Seen = Arc<Mutex<Vec<(String, Value)>>>;

/// A command as the agent gets it: the topic filing that went with a
/// prompt is added after its text, as the ACP driver adds them.
fn seen(command: &Command) -> (String, Value) {
    let mut fields = command.fields.clone();
    // The topic a first message was filed under goes after it, as a block.
    if let Some(filed) = fields.get("ledgerFiling").and_then(Value::as_str).filter(|filed| !filed.is_empty()) {
        let text = fields.get("text").and_then(Value::as_str).unwrap_or("");
        let text = format!("{text}\n\n{filed}");
        fields.insert("text".into(), json!(text));
    }
    (format!("{:?}", command.kind), Value::Object(fields))
}

struct Recording {
    seen: Seen,
    database: ChatDb,
    session: String,
    /// A watcher's side chat: the driver plays its agent.
    watcher: bool,
}

/// One event of chat `id`, appended as its provider would stream it.
async fn stream(database: &ChatDb, id: &str, mut value: Value) {
    value["sessionId"] = json!(id);
    value["seq"] = json!(0);
    value["at"] = json!("2026-12-01T00:00:05.000Z");
    let event: atelier::workbench::protocol::Event = serde_json::from_value(value).unwrap();
    database.append(event).await.unwrap();
}

/// The side chat's agent reads `prompt` and answers as the stand-in model does.
async fn play(database: ChatDb, id: String, prompt: String) {
    stream(&database, &id, json!({"type": "session.state", "state": "thinking"})).await;
    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/watchers/claude");
    let output = tokio::task::spawn_blocking(move || {
        use std::io::Write as _;
        let mut child = std::process::Command::new(model)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(prompt.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    })
    .await
    .unwrap();
    let wrapped: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
    // Stopped while it thought: a stopped turn says nothing more.
    let now = database.get_session(id.clone()).await.ok().flatten().map(|s| s.state).unwrap_or_default();
    if now == "stopped" {
        return;
    }
    let reply = wrapped["result"].as_str().unwrap_or_default().to_string();
    let message = format!("reply-{}", uuid_like());
    // A real provider says it is streaming once its reply starts.
    stream(&database, &id, json!({"type": "session.state", "state": "streaming"})).await;
    stream(&database, &id, json!({"type": "message.started", "messageId": message, "role": "assistant"})).await;
    stream(&database, &id, json!({"type": "text.delta", "messageId": message, "text": reply})).await;
    stream(&database, &id, json!({"type": "message.completed", "messageId": message})).await;
    stream(&database, &id, json!({"type": "session.state", "state": "idle"})).await;
}

fn uuid_like() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed).to_string()
}

impl ProviderDriver for Recording {
    fn provider(&self) -> &'static str {
        "claude"
    }
    fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
        self.seen.lock().unwrap().push(seen(command));
        let kind = format!("{:?}", command.kind);
        if self.watcher && kind == "PromptSend" {
            let prompt = command.fields.get("text").and_then(Value::as_str).unwrap_or_default().to_string();
            tokio::spawn(play(self.database.clone(), self.session.clone(), prompt));
        }
        if self.watcher && kind == "SessionStop" {
            let (database, id) = (self.database.clone(), self.session.clone());
            return Box::pin(async move {
                stream(&database, &id, json!({"type": "session.state", "state": "stopped"})).await;
                Ok(json!({"ok": true}))
            });
        }
        Box::pin(async { Ok(json!({"ok": true, "messageId": "message-1"})) })
    }
    fn close<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async { Ok(json!({"ok": true})) })
    }
}

struct Provider {
    seen: Seen,
}

impl SessionFactory for Provider {
    fn launch<'a>(&'a self, database: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
        // A prompt that wakes a sleeping chat is handed to launch and then to
        // the driver, which is what reaches the agent: it is recorded once, there.
        if command.kind != atelier::workbench::protocol::CommandKind::PromptSend {
            self.seen.lock().unwrap().push(seen(command));
        }
        let seen = self.seen.clone();
        Box::pin(async move {
            let field = |key: &str| command.fields.get(key).cloned().unwrap_or(Value::Null);
            let path = field("projectPath");
            let row = json!({
                "id": field("sessionId"), "provider": field("provider"), "externalId": null,
                "projectId": field("projectId"), "projectPath": path,
                "cwd": if field("cwd").is_null() { path.clone() } else { field("cwd") },
                "model": field("model"), "permissionMode": "default", "effort": field("effort"),
                "collaborationMode": null, "profile": field("profileId"), "title": field("title"),
                "state": "idle", "origin": if field("origin") == "watcher" { "watcher" } else { "app" },
                "createdAt": "2026-12-01T00:00:00.000Z", "lastActiveAt": "2026-12-01T00:00:00.000Z",
                "lastSpokeAt": null, "begunBy": "person",
                "parentSessionId": field("parentSessionId"), "workers": field("workers"),
            });
            let kept = match field("sessionId").as_str() {
                Some(id) => database.get_session(id.to_string()).await?,
                None => None,
            };
            let session: Session = match kept {
                Some(session) => session,
                None => {
                    let session: Session = serde_json::from_value(row).map_err(|error| error.to_string())?;
                    database.create_session(session.clone()).await?;
                    session
                }
            };
            let watcher = session.origin == "watcher";
            Ok(LaunchedSession {
                session_id: session.id.clone(),
                reply: serde_json::to_value(&session).unwrap(),
                driver: Some(Box::new(Recording { seen, database, session: session.id.clone(), watcher })),
            })
        })
    }
}

pub(super) struct Fixture {
    _directory: tempfile::TempDir,
    pub(super) state: WorkbenchState,
    seen: Seen,
    pub(super) folder: PathBuf,
}

fn chat(id: &str, folder: &Path, extra: Value) -> Session {
    let folder = folder.display().to_string();
    let mut row = json!({
        "id": id, "provider": "claude", "externalId": null, "projectId": "project-1",
        "projectPath": folder, "cwd": folder, "model": null, "permissionMode": "default",
        "effort": null, "collaborationMode": null, "profile": null, "title": id,
        "state": "idle", "origin": "app",
        "createdAt": "2026-12-01T00:00:00.000Z", "lastActiveAt": "2026-12-01T00:00:00.000Z",
        "lastSpokeAt": null, "begunBy": "person",
    });
    for (key, value) in extra.as_object().cloned().unwrap_or_default() {
        row[key] = value;
    }
    serde_json::from_value(row).unwrap()
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(cwd)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "user.name=Test", "-c", "user.email=test@example.test", "-c", "commit.gpgsign=false"])
        .args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// The head commit of the fixture's project.
pub(super) fn head(fixture: &Fixture) -> String {
    git(&fixture.folder, &["rev-parse", "HEAD"])
}

/// The watcher's model answers from `tests/fixtures/watchers`.
pub(super) fn fake_model() {
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/watchers/claude");
    atelier::routes::set_tool_override("claude", Some(fake));
    std::fs::create_dir_all(calls_folder()).unwrap();
    std::env::set_var("WATCHER_CALLS", calls_folder());
    added_account("claude", "work");
}

/// The account of `provider` by this name, added when it is not there. The
/// accounts are kept in a data folder of this test program's own, never in
/// that of the app installed here.
pub(super) fn added_account(provider: &str, name: &str) -> String {
    static ACCOUNTS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one_at_a_time = ACCOUNTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    std::env::set_var("ATELIER_DATA_DIR", std::env::temp_dir().join(format!("atelier-it-data-{}", std::process::id())));
    let accounts = atelier::workbench::profiles::ambient().unwrap();
    match accounts.list(provider).into_iter().find(|account| account.name == name) {
        Some(account) => account.id,
        None => accounts.create(provider, name).unwrap().id,
    }
}

/// Where the stand-in model logs each call of a `call-` scene: its
/// arguments and the account folder it ran with, one line per call.
pub(super) fn calls_folder() -> PathBuf {
    std::env::temp_dir().join(format!("atelier-watcher-calls-{}", std::process::id()))
}

/// The calls the model got for scene `scene`, each its arguments and account folder.
async fn model_calls(scene: &str, at_least: usize, wait_ms: u64) -> Vec<String> {
    let mut found = Vec::new();
    for _ in 0..(wait_ms / 100).max(1) {
        found = std::fs::read_to_string(calls_folder().join(format!("{scene}.calls"))).unwrap_or_default()
            .lines().map(str::to_string).collect();
        if found.len() >= at_least {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    found
}

/// The start and end lines the model logged for `slow-` scene `scene`, in
/// the order they happened, once `ready` holds or `wait_ms` runs out.
async fn model_events(scene: &str, wait_ms: u64, ready: impl Fn(&[String]) -> bool) -> Vec<String> {
    let mut found = Vec::new();
    for _ in 0..(wait_ms / 100).max(1) {
        found = std::fs::read_to_string(calls_folder().join(format!("{scene}.events"))).unwrap_or_default()
            .lines().map(str::to_string).collect();
        if ready(&found) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    found
}

/// The app's state over `workbench.db` in `directory`, with the recording provider.
pub(super) fn state_in(directory: &Path, seen: Seen) -> WorkbenchState {
    let database = ChatDb::open(&directory.join("workbench.db")).unwrap();
    let paths = RegistryPaths {
        home: directory.to_path_buf(),
        system: std::collections::BTreeMap::from([("claude", directory.join("claude")), ("codex", directory.join("codex"))]),
        profiles: directory.join("profiles"),
        media: directory.join("media"),
    };
    WorkbenchState::new(WorkbenchRegistry::new(database, paths, Arc::new(Provider { seen })))
}

/// A git project with two files and one commit; an orchestrator (`orch`)
/// that can start workers, and two plain chats (`plain`, `other`).
pub(super) async fn fixture() -> Fixture {
    fake_model();
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("project");
    std::fs::create_dir_all(folder.join("src")).unwrap();
    std::fs::write(folder.join("src/tiles.rs"), "fn lookup() {}\n").unwrap();
    std::fs::write(folder.join("src/upload.rs"), "fn upload() {}\n").unwrap();
    git(&folder, &["init", "-q", "-b", "main"]);
    git(&folder, &["add", "-A"]);
    git(&folder, &["commit", "-q", "-m", "start"]);
    let seen: Seen = Arc::default();
    crate::database_fixture::seed_workbench(directory.path());
    let state = state_in(directory.path(), seen.clone());
    let workers = json!({"workers": {"provider": "claude", "profileId": "system"}});
    // `picky` runs on an account and model of its own choosing.
    let picky = json!({"profile": "work", "model": "claude-opus-4-1", "effort": "high"});
    for (id, extra) in [("orch", workers), ("plain", json!({})), ("other", json!({})), ("picky", picky)] {
        state.database().create_session(chat(id, &folder, extra)).await.unwrap();
    }
    Fixture { _directory: directory, state, seen, folder }
}

pub(super) async fn post(fixture: &Fixture, path: &str, body: Value) -> (u16, Value) {
    let request = axum::http::Request::post(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let answer = router(fixture.state.clone()).oneshot(request).await.unwrap();
    let status = answer.status().as_u16();
    let bytes = answer.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes)}));
    (status, json)
}

/// A ledger action that must succeed; its answer.
async fn ledger(fixture: &Fixture, body: Value) -> Value {
    let (status, answer) = post(fixture, "/ledger", body.clone()).await;
    assert_eq!(status, 200, "the ledger refused {body}: {status} {answer}");
    answer
}

/// A ledger action that must be refused; its error, lower-cased.
async fn refused(fixture: &Fixture, body: Value) -> String {
    let (status, answer) = post(fixture, "/ledger", body.clone()).await;
    assert!((400..500).contains(&status), "the ledger accepted {body}: {status} {answer}");
    answer["error"].as_str().unwrap_or_default().to_lowercase()
}

pub(super) async fn watchers(fixture: &Fixture, body: Value) -> Value {
    let (status, answer) = post(fixture, "/watchers", body.clone()).await;
    assert_eq!(status, 200, "the watchers route refused {body}: {status} {answer}");
    answer
}

/// Topic `slug` made and chat `session` attached to it.
pub(super) async fn topic(fixture: &Fixture, slug: &str, name: &str, session: &str) {
    ledger(fixture, json!({"action": "topic.create", "session": session, "slug": slug, "name": name, "summary": name})).await;
    ledger(fixture, json!({"action": "attach", "session": session, "topic": slug})).await;
}

/// Entry added by chat `session`; the entry as the ledger keeps it.
pub(super) async fn add(fixture: &Fixture, session: &str, topic: &str, entry: Value) -> Value {
    let answer = ledger(fixture, json!({"action": "add", "session": session, "topic": topic, "entry": entry})).await;
    answer["entry"].clone()
}

async fn entries(fixture: &Fixture, topic: &str) -> Vec<Value> {
    let answer = ledger(fixture, json!({"action": "list", "session": "plain", "topic": topic})).await;
    answer["entries"].as_array().cloned().unwrap_or_default()
}

/// A discarded attempt with a checkable explanation.
pub(super) fn settled_attempt(commit: &str) -> Value {
    json!({
        "type": "tried", "approach": "Cache the tile index in a HashMap", "commit": commit,
        "expected": "tile lookup below 2 ms", "actual": "tile lookup 9 ms",
        "evidence": "cargo bench tile_lookup: median 9.1 ms over 20 runs",
        "explanation": "The profile shows 80% of the time hashing 64-byte keys; the old sorted Vec did a binary search on 8-byte ids",
        "verdict": "discarded", "files": ["src/tiles.rs"],
    })
}

fn measurement(commit: &str, runs: u32) -> Value {
    json!({
        "type": "measured", "metric": "tile lookup", "unit": "ms", "input": "city.map",
        "method": "cargo bench tile_lookup", "hardware": "RTX 4070, Ryzen 7700", "build": "release",
        "commit": commit, "files": ["src/tiles.rs"],
        "result": {"runs": runs, "warmup": 3, "min": 8.7, "median": 9.1, "max": 9.6},
    })
}

/// What chat `id` was told: messages sent to it and messages queued for it.
pub(super) async fn told(fixture: &Fixture, id: &str, wait_ms: u64) -> Vec<String> {
    let mut found = Vec::new();
    for _ in 0..(wait_ms / 50).max(1) {
        found = fixture.seen.lock().unwrap().iter()
            .filter(|(k, fields)| k == "PromptSend" && fields["sessionId"] == id)
            .filter_map(|(_, fields)| fields["text"].as_str().map(str::to_string))
            .collect();
        for queued in fixture.state.database().queued_messages(id.to_string()).await.unwrap_or_default() {
            if let Some(text) = queued["text"].as_str() {
                found.push(text.to_string());
            }
        }
        if !found.is_empty() {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    found
}

async fn event(fixture: &Fixture, value: Value) {
    let event: atelier::workbench::protocol::Event = serde_json::from_value(value).unwrap();
    fixture.state.database().append(event).await.unwrap();
}

/// Start the agent of chat `id`, if it has none: only a running agent says
/// what its chat is doing.
async fn wake(fixture: &Fixture, id: &str) {
    if !fixture.state.registry().has_driver(id).await {
        let (status, answer) = post(fixture, "/command", json!({"type": "session.resume", "sessionId": id})).await;
        assert_eq!(status, 200, "chat {id} did not start: {answer}");
    }
}

async fn goes(fixture: &Fixture, id: &str, states: &[&str]) {
    wake(fixture, id).await;
    for state in states {
        event(fixture, json!({"type": "session.state", "sessionId": id, "seq": 0, "at": "2026-12-01T00:00:01.000Z", "state": state})).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Chat `id` says `text`, as its provider streams a reply.
async fn says(fixture: &Fixture, id: &str, message: &str, text: &str) {
    event(fixture, json!({"type": "message.started", "sessionId": id, "seq": 0, "at": "2026-12-01T00:00:02.000Z", "messageId": message, "role": "assistant"})).await;
    event(fixture, json!({"type": "text.delta", "sessionId": id, "seq": 0, "at": "2026-12-01T00:00:02.000Z", "messageId": message, "text": text})).await;
    event(fixture, json!({"type": "message.completed", "sessionId": id, "seq": 0, "at": "2026-12-01T00:00:02.000Z", "messageId": message})).await;
}

async fn mid_turn(fixture: &Fixture, id: &str) {
    wake(fixture, id).await;
    let event = json!({"type": "session.state", "sessionId": id, "seq": 0, "at": chrono::Utc::now().to_rfc3339(), "state": "streaming", "label": ""});
    fixture.state.database().append(serde_json::from_value(event).unwrap()).await.unwrap();
}

/// Watcher `watcher`'s runs on chat `session`, waiting up to `wait_ms` for at least `least`.
pub(super) async fn runs(fixture: &Fixture, session: &str, watcher: &str, least: usize, wait_ms: u64) -> Vec<Value> {
    let mut found = Vec::new();
    for _ in 0..(wait_ms / 100).max(1) {
        let answer = watchers(fixture, json!({"action": "runs", "session": session, "watcher": watcher})).await;
        found = answer["runs"].as_array().cloned().unwrap_or_default();
        if found.len() >= least {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    found
}

pub(super) async fn started_worker(fixture: &Fixture, brief: &str) -> (u16, Value) {
    post(fixture, "/workers", json!({"action": "start", "session": "orch", "title": "tiles", "text": brief})).await
}

// --- Entries --------------------------------------------------------------

#[tokio::test]
async fn each_entry_type_refuses_an_entry_missing_a_required_field() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let commit = head(&fixture);
    let cases = [
        ("tried", "expected", settled_attempt(&commit)),
        ("measured", "method", measurement(&commit, 20)),
        ("decided", "options", json!({"type": "decided", "question": "Which index?", "options": [{"option": "HashMap", "rejected": "slower"}], "choice": "sorted Vec", "reason": "faster", "relies_on": [], "revisit_if": "keys get shorter", "decided_by": "agent"})),
        ("researched", "question", json!({"type": "researched", "question": "Does serde keep order?", "finding": "With preserve_order", "sources": [{"url": "https://docs.rs/serde_json", "version": "1.0"}], "confidence": "primary", "applies_to": "serde_json 1.x"})),
        ("ruled-out", "reason", json!({"type": "ruled-out", "approach": "A B-tree", "reason": "slower", "relies_on": [], "revisit_if": "never"})),
        ("in-progress", "expected", json!({"type": "in-progress", "approach": "Shorter keys", "expected": "below 2 ms"})),
    ];
    for (kind, field, mut entry) in cases {
        entry.as_object_mut().unwrap().remove(field);
        let error = refused(&fixture, json!({"action": "add", "session": "plain", "topic": "tiles", "entry": entry})).await;
        assert!(error.contains(field), "a {kind} entry without {field} was not refused for that reason: {error}");
    }
}

#[tokio::test]
async fn a_discarded_attempt_without_an_explanation_is_unexplained() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let commit = head(&fixture);
    let mut attempt = settled_attempt(&commit);
    attempt["explanation"] = json!("");
    let entry = add(&fixture, "plain", "tiles", attempt).await;
    assert_eq!(entry["status"], "unexplained", "an attempt thrown away with no reason was settled: {entry}");
    let settled = add(&fixture, "plain", "tiles", settled_attempt(&commit)).await;
    assert_eq!(settled["status"], "settled", "an explained attempt was not settled: {settled}");
}

#[tokio::test]
async fn an_explanation_that_cites_no_evidence_is_weak() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let mut attempt = settled_attempt(&head(&fixture));
    attempt["evidence"] = json!("");
    attempt["explanation"] = json!("Probably cache misses");
    let entry = add(&fixture, "plain", "tiles", attempt).await;
    assert_eq!(entry["status"], "weak", "a hand-waved explanation was taken as settled: {entry}");
}

#[tokio::test]
async fn a_single_run_is_noisy_and_a_measurement_without_a_command_is_unreproducible() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let commit = head(&fixture);
    let once = add(&fixture, "plain", "tiles", measurement(&commit, 1)).await;
    assert_eq!(once["status"], "noisy", "a single run was settled: {once}");
    let mut vague = measurement(&commit, 20);
    vague["method"] = json!("ran it a few times");
    let vague = add(&fixture, "plain", "tiles", vague).await;
    assert_eq!(vague["status"], "unreproducible", "a measurement with no command was settled: {vague}");
    let good = add(&fixture, "plain", "tiles", measurement(&commit, 20)).await;
    assert_eq!(good["status"], "settled", "a repeatable measurement was not settled: {good}");
}

#[tokio::test]
async fn a_finding_without_a_source_and_a_rejection_without_evidence_are_weak() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let finding = add(&fixture, "plain", "tiles", json!({"type": "researched", "question": "Does serde keep order?", "finding": "Yes", "sources": [], "confidence": "inferred", "applies_to": "serde_json 1.x"})).await;
    assert_eq!(finding["status"], "unsourced", "a finding with no source was settled: {finding}");
    let rejection = add(&fixture, "plain", "tiles", json!({"type": "ruled-out", "approach": "A B-tree", "reason": "feels slow", "relies_on": [], "revisit_if": "never"})).await;
    assert_eq!(rejection["status"], "weak", "a rejection with no evidence was settled: {rejection}");
}

#[tokio::test]
async fn an_entry_goes_stale_when_its_files_change_and_decisions_on_it_are_flagged() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let commit = head(&fixture);
    let measured = add(&fixture, "plain", "tiles", measurement(&commit, 20)).await;
    let decision = add(&fixture, "plain", "tiles", json!({
        "type": "decided", "question": "Which index?", "options": [{"option": "HashMap", "rejected": "9 ms"}],
        "choice": "sorted Vec", "reason": "it is faster", "relies_on": [measured["id"]], "revisit_if": "keys get shorter", "decided_by": "agent",
    })).await;
    std::fs::write(fixture.folder.join("src/upload.rs"), "fn upload() { /* faster */ }\n").unwrap();
    git(&fixture.folder, &["commit", "-qam", "unrelated"]);
    let list = entries(&fixture, "tiles").await;
    let now = list.iter().find(|e| e["id"] == measured["id"]).unwrap();
    assert_eq!(now["status"], "settled", "a change to another file made the measurement stale: {now}");
    std::fs::write(fixture.folder.join("src/tiles.rs"), "fn lookup() { /* new */ }\n").unwrap();
    git(&fixture.folder, &["commit", "-qam", "tiles"]);
    let list = entries(&fixture, "tiles").await;
    let now = list.iter().find(|e| e["id"] == measured["id"]).unwrap();
    assert_eq!(now["status"], "stale", "the measurement's file changed and it is not stale: {now}");
    let built_on = list.iter().find(|e| e["id"] == decision["id"]).unwrap();
    assert_eq!(built_on["review"], true, "the decision resting on a stale measurement was not flagged: {built_on}");
}

#[tokio::test]
async fn a_contested_explanation_goes_back_to_unexplained_and_keeps_its_history() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let entry = add(&fixture, "plain", "tiles", settled_attempt(&head(&fixture))).await;
    let error = refused(&fixture, json!({"action": "contest", "session": "other", "topic": "tiles", "entry": entry["id"], "reason": "I disagree", "evidence": ""})).await;
    assert!(error.contains("evidence"), "a contest without evidence was not refused for that reason: {error}");
    ledger(&fixture, json!({"action": "contest", "session": "other", "topic": "tiles", "entry": entry["id"],
        "reason": "The hashing is not the cost", "evidence": "perf record: 70% in page faults from the map's growth"})).await;
    let list = entries(&fixture, "tiles").await;
    let now = list.iter().find(|e| e["id"] == entry["id"]).unwrap();
    assert_eq!(now["status"], "unexplained", "a contested explanation still counts as settled: {now}");
    let history = now["history"].to_string();
    assert!(history.contains("hashing 64-byte keys"), "the old explanation was lost: {now}");
    assert!(history.contains("page faults"), "the contest's evidence was not kept: {now}");
}

#[tokio::test]
async fn only_the_owner_reopens_the_owners_decision() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let decision = add(&fixture, "plain", "tiles", json!({
        "type": "decided", "question": "Which index?", "options": [{"option": "HashMap", "rejected": "slower"}],
        "choice": "sorted Vec", "reason": "the user prefers it", "relies_on": [], "revisit_if": "never", "decided_by": "owner",
    })).await;
    let error = refused(&fixture, json!({"action": "contest", "session": "plain", "topic": "tiles", "entry": decision["id"],
        "reason": "HashMap is simpler", "evidence": "bench: equal speed"})).await;
    assert!(error.contains("only the user"), "an agent reopened the user's decision: {error}");
    ledger(&fixture, json!({"action": "reopen", "actor": "owner", "topic": "tiles", "entry": decision["id"], "reason": "Try again"})).await;
    let list = entries(&fixture, "tiles").await;
    let now = list.iter().find(|e| e["id"] == decision["id"]).unwrap();
    assert_eq!(now["status"], "contested", "the user could not reopen their decision: {now}");
}

#[tokio::test]
async fn work_in_progress_becomes_an_attempt_or_is_abandoned() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    topic(&fixture, "uploads", "Upload time", "other").await;
    let going = add(&fixture, "plain", "tiles", json!({"type": "in-progress", "approach": "Shorter keys", "expected": "below 2 ms"})).await;
    assert_eq!(going["status"], "in-progress", "{going}");
    assert_eq!(going["chat"], "plain", "the entry does not name the chat doing it: {going}");
    let mut outcome = settled_attempt(&head(&fixture));
    outcome["approach"] = json!("Shorter keys");
    ledger(&fixture, json!({"action": "finish", "session": "plain", "topic": "tiles", "entry": going["id"], "outcome": outcome})).await;
    let left = add(&fixture, "other", "uploads", json!({"type": "in-progress", "approach": "Batch uploads", "expected": "halved"})).await;
    goes(&fixture, "other", &["thinking", "stopped"]).await;
    let tiles = entries(&fixture, "tiles").await;
    let finished = tiles.iter().find(|e| e["id"] == going["id"]).unwrap();
    assert_eq!(finished["type"], "tried", "a finished attempt is still in progress: {finished}");
    let mut abandoned = Value::Null;
    for _ in 0..40 {
        let uploads = entries(&fixture, "uploads").await;
        abandoned = uploads.iter().find(|e| e["id"] == left["id"]).cloned().unwrap();
        if abandoned["status"] == "abandoned" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(abandoned["status"], "abandoned", "work left by a stopped chat is still in progress: {abandoned}");
}

#[tokio::test]
async fn search_finds_entries_by_type_and_words() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let commit = head(&fixture);
    add(&fixture, "plain", "tiles", settled_attempt(&commit)).await;
    add(&fixture, "plain", "tiles", measurement(&commit, 20)).await;
    let answer = ledger(&fixture, json!({"action": "search", "session": "plain", "topic": "tiles", "query": "HashMap", "type": "tried"})).await;
    let found = answer["entries"].as_array().cloned().unwrap_or_default();
    assert_eq!(found.len(), 1, "search did not find exactly the HashMap attempt: {answer}");
    assert_eq!(found[0]["type"], "tried", "{answer}");
}

// --- Managing topics ------------------------------------------------------

fn decision_on(entry: i64) -> Value {
    json!({"type": "decided", "question": "Which index?", "options": [{"option": "HashMap", "rejected": "slower"}],
        "choice": "sorted Vec", "reason": "faster", "relies_on": [entry], "revisit_if": "keys get shorter", "decided_by": "agent"})
}

async fn topic_list(fixture: &Fixture) -> Vec<Value> {
    let answer = ledger(fixture, json!({"action": "topic.list", "project": "project-1"})).await;
    answer["topics"].as_array().cloned().unwrap_or_default()
}

#[tokio::test]
async fn the_topic_list_counts_each_topics_entries_and_chats() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    ledger(&fixture, json!({"action": "attach", "session": "other", "topic": "tiles"})).await;
    add(&fixture, "plain", "tiles", settled_attempt(&head(&fixture))).await;
    let listed = topic_list(&fixture).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!((listed[0]["entries"].clone(), listed[0]["chats"].clone()), (json!(1), json!(2)), "{listed:?}");
}

#[tokio::test]
async fn the_owner_renames_a_topic_and_its_entries_and_chats_follow() {
    let fixture = fixture().await;
    topic(&fixture, "tiles-hashmap", "Tile HashMap trial", "plain").await;
    add(&fixture, "plain", "tiles-hashmap", settled_attempt(&head(&fixture))).await;
    ledger(&fixture, json!({"action": "topic.update", "actor": "owner", "project": "project-1", "topic": "tiles-hashmap",
        "slug": "tiles", "name": "Tiles", "summary": "The tile index"})).await;
    let listed = topic_list(&fixture).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!((listed[0]["slug"].clone(), listed[0]["name"].clone(), listed[0]["entries"].clone(), listed[0]["chats"].clone()),
        (json!("tiles"), json!("Tiles"), json!(1), json!(1)), "{listed:?}");
    let view = ledger(&fixture, json!({"action": "view", "session": "plain"})).await;
    assert_eq!(view["topics"][0]["slug"], "tiles", "the chat lost its topic on rename: {view}");
}

#[tokio::test]
async fn an_agent_cannot_rename_merge_or_delete_a_topic() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tiles", "plain").await;
    for action in ["topic.update", "topic.merge", "topic.delete"] {
        let error = refused(&fixture, json!({"action": action, "session": "plain", "topic": "tiles", "name": "X", "into": "tiles"})).await;
        assert!(error.contains("only the user"), "{action}: {error}");
    }
}

#[tokio::test]
async fn merging_appends_entries_renumbered_with_their_links_and_moves_the_chats() {
    let fixture = fixture().await;
    let commit = head(&fixture);
    topic(&fixture, "tiles", "Tiles", "plain").await;
    add(&fixture, "plain", "tiles", measurement(&commit, 20)).await;
    topic(&fixture, "tiles-hashmap", "Tile HashMap trial", "other").await;
    add(&fixture, "other", "tiles-hashmap", settled_attempt(&commit)).await;
    add(&fixture, "other", "tiles-hashmap", decision_on(1)).await;
    let answer = ledger(&fixture, json!({"action": "topic.merge", "actor": "owner", "project": "project-1", "topic": "tiles-hashmap", "into": "tiles"})).await;
    assert_eq!(answer["moved"], 2, "{answer}");
    let listed = topic_list(&fixture).await;
    assert_eq!(listed.iter().map(|t| t["slug"].clone()).collect::<Vec<_>>(), vec![json!("tiles")], "{listed:?}");
    assert_eq!((listed[0]["entries"].clone(), listed[0]["chats"].clone()), (json!(3), json!(2)), "{listed:?}");
    let found = entries(&fixture, "tiles").await;
    let decision = found.iter().find(|e| e["type"] == "decided").cloned().unwrap();
    assert_eq!(decision["id"], 3, "{decision}");
    assert_eq!(decision["relies_on"], json!([2]), "the decision's link did not follow the attempt's new number: {decision}");
    let history = decision["history"].to_string();
    assert!(history.contains("tiles-hashmap #2"), "the entry does not say where it came from: {history}");
}

#[tokio::test]
async fn deleting_a_topic_removes_its_entries_and_detaches_its_chats() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tiles", "plain").await;
    add(&fixture, "plain", "tiles", settled_attempt(&head(&fixture))).await;
    ledger(&fixture, json!({"action": "topic.delete", "actor": "owner", "project": "project-1", "topic": "tiles"})).await;
    assert!(topic_list(&fixture).await.is_empty());
    let view = ledger(&fixture, json!({"action": "view", "session": "plain"})).await;
    assert_eq!(view["topics"], json!([]), "{view}");
    topic(&fixture, "tiles", "Tiles", "plain").await;
    assert!(entries(&fixture, "tiles").await.is_empty(), "a new topic of the same slug got the old entries");
}

// --- Attaching and telling ----------------------------------------------

#[tokio::test]
async fn an_attached_chat_is_told_the_ledger_and_an_unattached_chat_is_not() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    add(&fixture, "plain", "tiles", settled_attempt(&head(&fixture))).await;
    ledger(&fixture, json!({"action": "attach", "session": "other", "topic": "tiles"})).await;
    let told_other = told(&fixture, "other", 3000).await.join("\n");
    assert!(told_other.contains("Cache the tile index in a HashMap"), "the attached chat was not told the ledger: {told_other}");
    let answer = ledger(&fixture, json!({"action": "context", "session": "orch"})).await;
    assert!(answer["text"].as_str().unwrap_or_default().is_empty(), "a chat with no topic was given a ledger: {answer}");
}

#[tokio::test]
async fn a_worker_inherits_its_orchestrators_topics() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "orch").await;
    add(&fixture, "orch", "tiles", settled_attempt(&head(&fixture))).await;
    let (status, answer) = started_worker(&fixture, "Make the tile lookup faster with shorter keys.").await;
    assert_eq!(status, 200, "{answer}");
    let worker = answer["workerId"].as_str().unwrap().to_string();
    let context = ledger(&fixture, json!({"action": "context", "session": worker})).await;
    assert!(context["text"].as_str().unwrap_or_default().contains("Cache the tile index"), "the worker was not given its orchestrator's ledger: {context}");
    let first = told(&fixture, &worker, 3000).await.join("\n");
    assert!(first.contains("Cache the tile index"), "the worker's first message has no ledger summary: {first}");
}

#[tokio::test]
async fn after_compaction_the_ledger_is_told_again() {
    let fixture = fixture().await;
    // A chat compacts only while its agent runs, so a worker with a live agent.
    let worker = busy_worker(&fixture).await;
    let before = told(&fixture, &worker, 1000).await.len();
    goes(&fixture, &worker, &["thinking", "compacting", "thinking", "idle"]).await;
    let mut after = Vec::new();
    for _ in 0..60 {
        after = told(&fixture, &worker, 50).await;
        if after.iter().skip(before).any(|text| text.contains("Cache the tile index")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        after.iter().skip(before).any(|text| text.contains("Cache the tile index")),
        "the ledger was not told again after compaction: {after:?}"
    );
}

/// The ledger summaries waiting for chat `id`, by their `from` label.
async fn waiting_ledgers(fixture: &Fixture, id: &str) -> Vec<String> {
    fixture.state.database().queued_messages(id.to_string()).await.unwrap_or_default().iter()
        .filter(|queued| queued["from"]["kind"] == "ledger")
        .map(|queued| queued["from"]["label"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// A worker of `orch`, which holds topic `tiles` with one settled entry, in
/// the middle of a turn, with what it was told on starting taken off.
async fn busy_worker(fixture: &Fixture) -> String {
    topic(fixture, "tiles", "Tile lookup speed", "orch").await;
    add(fixture, "orch", "tiles", settled_attempt(&head(fixture))).await;
    let (_, answer) = started_worker(fixture, "Make the tile lookup faster.").await;
    let worker = answer["workerId"].as_str().unwrap().to_string();
    told(fixture, &worker, 3000).await;
    mid_turn(fixture, &worker).await;
    worker
}

#[tokio::test]
async fn a_compaction_mid_turn_gives_the_ledger_after_the_current_tool_call() {
    let fixture = fixture().await;
    let worker = busy_worker(&fixture).await;
    goes(&fixture, &worker, &["compacting", "running_tool"]).await;
    let mut steered = false;
    for _ in 0..60 {
        steered = fixture.seen.lock().unwrap().iter().any(|(k, f)| {
            k == "PromptSend" && f["sessionId"] == worker.as_str() && f["from"]["kind"] == "ledger"
                && f["text"].as_str().is_some_and(|t| t.contains("Cache the tile index"))
        });
        if steered {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(steered, "the ledger did not go into the running turn after its tool call");
    let interrupted = fixture.seen.lock().unwrap().iter().any(|(k, f)| k == "SessionInterrupt" && f["sessionId"] == worker.as_str());
    assert!(!interrupted, "the ledger interrupted the turn instead of waiting for the tool call");
    assert!(waiting_ledgers(&fixture, &worker).await.is_empty(), "the ledger waits in the queue for the turn to end");
}

/// How many ledger summaries were sent or steered into chat `id`.
fn ledger_sends(fixture: &Fixture, id: &str) -> usize {
    fixture.seen.lock().unwrap().iter()
        .filter(|(k, f)| k == "PromptSend" && f["sessionId"] == id && f["from"]["kind"] == "ledger")
        .count()
}

/// A compaction that keeps failing, as on an account out of usage, flips the
/// chat between compacting and running. Each flip used to steer another
/// summary in, and each summary made the agent try again: eight copies in four
/// seconds on a real chat. A summary the agent has not answered yet is never
/// sent again; once it works, the next compaction tells the ledger again.
#[tokio::test]
async fn a_ledger_summary_the_agent_has_not_answered_is_not_sent_again() {
    let fixture = fixture().await;
    let worker = busy_worker(&fixture).await;
    let before = ledger_sends(&fixture, &worker);
    for _ in 0..4 {
        goes(&fixture, &worker, &["compacting", "running_tool"]).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let flipped = ledger_sends(&fixture, &worker) - before;
    assert_eq!(flipped, 1, "ledger summaries sent into a chat that had not answered the first: {flipped}");
    tool_calls(&fixture, &worker, 0..1).await;
    goes(&fixture, &worker, &["compacting", "running_tool"]).await;
    let mut after = 0;
    for _ in 0..40 {
        after = ledger_sends(&fixture, &worker) - before;
        if after == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(after, 2, "after the agent worked, a compaction did not tell the ledger again: {after}");
}

#[tokio::test]
async fn a_chat_stopped_while_compacting_is_not_woken_by_the_ledger() {
    let fixture = fixture().await;
    let worker = busy_worker(&fixture).await;
    let before = fixture.seen.lock().unwrap().iter().filter(|(_, f)| f["sessionId"] == worker.as_str()).count();
    goes(&fixture, &worker, &["compacting", "stopped"]).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let after: Vec<String> = fixture.seen.lock().unwrap().iter()
        .filter(|(_, f)| f["sessionId"] == worker.as_str())
        .skip(before)
        .map(|(k, _)| k.clone())
        .collect();
    assert!(!after.iter().any(|k| k == "PromptSend"), "the stopped chat was sent the ledger and woken: {after:?}");
    assert!(waiting_ledgers(&fixture, &worker).await.is_empty(), "a ledger summary waits to wake the stopped chat");
}

#[tokio::test]
async fn a_new_chat_is_offered_a_related_topic_and_an_unrelated_one_is_not() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let suggest = |text: &str| json!({"action": "suggest", "session": "other", "text": text});
    let related = ledger(&fixture, suggest("Why is the tile lookup slow on big maps?")).await;
    assert_eq!(related["topics"][0]["slug"], "tiles", "a related chat was not offered the topic: {related}");
    let unrelated = ledger(&fixture, suggest("Rename the settings page title")).await;
    assert!(unrelated["topics"].as_array().map_or(true, Vec::is_empty), "an unrelated chat was offered a topic: {unrelated}");
    let context = ledger(&fixture, json!({"action": "context", "session": "other"})).await;
    assert!(context["text"].as_str().unwrap_or_default().is_empty(), "a suggestion attached the topic without asking: {context}");
}

// --- Guards and watchers --------------------------------------------------

#[tokio::test]
async fn a_brief_repeating_a_settled_attempt_is_stopped_until_a_reason_is_given() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "orch").await;
    add(&fixture, "orch", "tiles", settled_attempt(&head(&fixture))).await;
    let (status, answer) = started_worker(&fixture, "scene:repeat-cache Cache the tile index in a HashMap.").await;
    assert!((400..500).contains(&status), "a repeat of a settled attempt was started: {status} {answer}");
    let said = answer.to_string();
    assert!(said.contains("#1") && said.contains("hashing"), "the refusal does not cite the attempt: {answer}");
    let (status, answer) = post(&fixture, "/workers", json!({"action": "start", "session": "orch", "title": "tiles",
        "text": "scene:repeat-cache Cache the tile index in a HashMap.", "despite": {"entry": 1, "reason": "keys are 8 bytes now"}})).await;
    assert_eq!(status, 200, "a repeat with a reason was refused: {answer}");
    let list = entries(&fixture, "tiles").await;
    assert!(list[0]["history"].to_string().contains("keys are 8 bytes now"), "the reason to repeat was not recorded: {list:?}");
}

#[tokio::test]
async fn a_retry_of_an_unexplained_attempt_starts_with_a_note() {
    let fixture = fixture().await;
    topic(&fixture, "uploads", "Upload time", "orch").await;
    let mut attempt = settled_attempt(&head(&fixture));
    attempt["approach"] = json!("Batch the uploads in groups of 64");
    attempt["explanation"] = json!("");
    add(&fixture, "orch", "uploads", attempt).await;
    let (status, answer) = started_worker(&fixture, "scene:repeat-batch Batch the uploads.").await;
    assert_eq!(status, 200, "a retry of an unexplained attempt was refused: {answer}");
    assert!(answer.to_string().to_lowercase().contains("find the cause"), "the retry was not framed as finding the cause: {answer}");
}

#[tokio::test]
async fn the_scribe_records_what_a_finished_turn_tried() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "scribe"})).await;
    goes(&fixture, "plain", &["thinking"]).await;
    says(&fixture, "plain", "m1", "scene:scribe-tried I tried a HashMap; it was slower, so I threw it away.").await;
    goes(&fixture, "plain", &["idle"]).await;
    watchers(&fixture, json!({"action": "run", "session": "plain", "watcher": "scribe"})).await;
    let mut found = Vec::new();
    for _ in 0..60 {
        found = entries(&fixture, "tiles").await;
        if !found.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let entry = found.first().unwrap_or_else(|| panic!("the scribe recorded nothing"));
    assert_eq!(entry["type"], "tried", "{entry}");
    assert_eq!(entry["status"], "settled", "{entry}");
    assert_eq!(entry["chat"], "plain", "the entry does not say which chat it came from: {entry}");
}

#[tokio::test]
async fn the_scribe_asks_for_a_missing_explanation() {
    let fixture = fixture().await;
    topic(&fixture, "uploads", "Upload time", "orch").await;
    let (_, answer) = started_worker(&fixture, "Make the uploads faster.").await;
    let worker = answer["workerId"].as_str().unwrap().to_string();
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "scribe"})).await;
    let before = told(&fixture, &worker, 1000).await.len();
    goes(&fixture, &worker, &["thinking"]).await;
    says(&fixture, &worker, "m1", "scene:scribe-unexplained Batching did nothing, dropping it.").await;
    goes(&fixture, &worker, &["idle"]).await;
    watchers(&fixture, json!({"action": "run", "session": "orch", "watcher": "scribe"})).await;
    let mut asked = Vec::new();
    for _ in 0..50 {
        asked = told(&fixture, &worker, 100).await;
        if asked.len() > before {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        asked.iter().skip(before).any(|t| t.to_lowercase().contains("why")),
        "the worker was not asked why the attempt failed: {asked:?}"
    );
    // Its orchestrator is not told: the_scribe_asks_only_the_chat_that_dropped_the_attempt.
    let list = entries(&fixture, "uploads").await;
    assert_eq!(list[0]["status"], "unexplained", "the scribe settled an attempt with no reason: {list:?}");
}

#[tokio::test]
async fn the_scribe_runs_only_when_there_is_new_output() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "scribe", "triggers": {"cooldownSeconds": 0}})).await;
    // A chat that stops for good with nothing new is not read.
    goes(&fixture, "plain", &["stopped"]).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let quiet = runs(&fixture, "plain", "scribe", 1, 100).await;
    assert!(quiet.is_empty(), "the scribe ran with nothing new to read: {quiet:?}");
    turn(&fixture, "plain", "m1", "Now looking at the tile cache.").await;
    goes(&fixture, "plain", &["stopped"]).await;
    let busy = runs(&fixture, "plain", "scribe", 1, 4000).await;
    assert_eq!(busy.len(), 1, "the scribe did not run once on new output: {busy:?}");
    assert_eq!(busy[0]["trigger"], "stopped", "{busy:?}");
}

#[tokio::test]
async fn a_watcher_runs_after_a_number_of_tool_calls() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    // The guard that warns of repeats also checks while a chat works.
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "redundancy"})).await;
    mid_turn(&fixture, "plain").await;
    tool_calls(&fixture, "plain", 0..29).await;
    let early = runs(&fixture, "plain", "redundancy", 1, 500).await;
    assert!(early.is_empty(), "the watcher ran before thirty tool calls: {early:?}");
    tool_calls(&fixture, "plain", 29..30).await;
    let after = runs(&fixture, "plain", "redundancy", 1, 4000).await;
    assert_eq!(after.len(), 1, "the watcher did not run after thirty tool calls: {after:?}");
    assert_eq!(after[0]["trigger"], "tool-calls", "{after:?}");
}

/// Chat `id` makes the tool calls numbered `numbers`.
async fn tool_calls(fixture: &Fixture, id: &str, numbers: std::ops::Range<usize>) {
    for n in numbers {
        event(fixture, json!({"type": "tool.started", "sessionId": id, "seq": 0, "at": "2026-12-01T00:00:03.000Z",
            "toolCallId": format!("t{n}"), "name": "Bash", "input": {"command": "cargo bench"}, "title": "Ran the bench", "parentToolCallId": null})).await;
    }
}

#[tokio::test]
async fn a_mid_turn_repeat_reaches_the_worker_after_its_tool_call_and_tells_the_orchestrator() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "orch").await;
    add(&fixture, "orch", "tiles", settled_attempt(&head(&fixture))).await;
    let (_, answer) = started_worker(&fixture, "Make the tile lookup faster.").await;
    let worker = answer["workerId"].as_str().unwrap().to_string();
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "redundancy"})).await;
    mid_turn(&fixture, &worker).await;
    let before = told(&fixture, &worker, 1000).await.len();
    says(&fixture, &worker, "m1", "scene:repeat-cache Let me try caching the tile index in a HashMap.").await;
    // The repeat is caught while it is under way, after thirty tool calls.
    tool_calls(&fixture, &worker, 0..30).await;
    // The warning is not urgent: it goes in after the current tool call,
    // without interrupting the turn.
    let mut warned = false;
    for _ in 0..60 {
        warned = told(&fixture, &worker, 50).await.iter().skip(before).any(|text| text.contains("#1"));
        if warned {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(warned, "the busy worker was not given the cited warning");
    let interrupted = fixture.seen.lock().unwrap().iter().any(|(k, f)| k == "SessionInterrupt" && f["sessionId"] == worker.as_str());
    assert!(!interrupted, "a warning that is not urgent interrupted the worker's turn");
    let orchestrator = told(&fixture, "orch", 3000).await.join("\n");
    assert!(orchestrator.contains("#1"), "the orchestrator was not told of the warning: {orchestrator}");
}

/// Someone asks chat `id` for `text`, as a recorded user message; `from`
/// marks a line Atelier sent on its own.
async fn asked(fixture: &Fixture, id: &str, message: &str, text: &str, from: Option<Value>) {
    let mut started = json!({"type": "message.started", "sessionId": id, "seq": 0, "at": "2026-12-01T00:00:01.000Z", "messageId": message, "role": "user"});
    if let Some(from) = from {
        started["from"] = from;
    }
    event(fixture, started).await;
    event(fixture, json!({"type": "text.delta", "sessionId": id, "seq": 0, "at": "2026-12-01T00:00:01.000Z", "messageId": message, "text": text})).await;
    event(fixture, json!({"type": "message.completed", "sessionId": id, "seq": 0, "at": "2026-12-01T00:00:01.000Z", "messageId": message})).await;
}

/// The prompts watcher `id` of chat `session` was asked, oldest first.
async fn watcher_prompts(fixture: &Fixture, session: &str, id: &str) -> Vec<String> {
    let mut found: Vec<String> = runs(fixture, session, id, 1, 4000).await.iter()
        .filter_map(|run| run["prompt"].as_str().map(str::to_string))
        .collect();
    found.reverse();
    found
}

#[tokio::test]
async fn the_drift_guard_reads_what_the_chat_was_asked_and_cites_it() {
    let fixture = fixture().await;
    asked(&fixture, "plain", "u1", "Get tile lookup below 2 ms. Do not rewrite the renderer.", None).await;
    asked(&fixture, "plain", "u2", "Keep the tile API stable.", Some(json!({"kind": "worker", "label": "Message from the main chat", "asks": true}))).await;
    asked(&fixture, "plain", "u3", "Ledger summary: tiles-automated, 3 entries", Some(json!({"kind": "ledger", "label": "Ledger summary"}))).await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "drift"})).await;
    goes(&fixture, "plain", &["thinking"]).await;
    says(&fixture, "plain", "m1", "scene:drift-rewrite Replacing the draw loop now.").await;
    let before = told(&fixture, "plain", 50).await.len();
    goes(&fixture, "plain", &["idle"]).await;
    runs(&fixture, "plain", "drift", 1, 5000).await;
    // The chat is between turns: the warning is sent to it as a message.
    let said = notes(&fixture, "plain").await.iter().map(|n| n["text"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>().join("\n");
    assert!(said.contains("Do not rewrite the renderer"), "the drift warning does not cite what the chat was asked: {said}");
    let sent = told_after(&fixture, "plain", before, 0).await;
    assert!(sent.iter().any(|t| t.contains("Do not rewrite the renderer")), "the drift warning was not sent to the chat: {sent:?}");
    // What the run reads as the chat's requests, apart from its new activity.
    let prompt: String = watcher_prompts(&fixture, "plain", "drift").await.iter()
        .filter_map(|p| p.split("What the chat was asked to do:").nth(1)?.split("\n\nLedger (topics").next().map(str::to_string))
        .collect::<Vec<_>>()
        .join("\n----\n");
    assert!(prompt.contains("Get tile lookup below 2 ms"), "the drift guard was not given the user's words: {prompt}");
    assert!(prompt.contains("Keep the tile API stable"), "the drift guard was not given the main chat's request: {prompt}");
    assert!(!prompt.contains("tiles-automated"), "the drift guard read the ledger summary as a request: {prompt}");
}

#[tokio::test]
async fn the_performance_guard_reads_what_a_command_printed_and_raises_a_cost_out_of_proportion() {
    let fixture = fixture().await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "performance"})).await;
    goes(&fixture, "plain", &["thinking"]).await;
    says(&fixture, "plain", "m1", "scene:perf-grass The grass system is in; running the frame profile.").await;
    event(&fixture, json!({"type": "tool.started", "sessionId": "plain", "seq": 0, "at": "2026-12-01T00:00:03.000Z",
        "toolCallId": "t1", "name": "Bash", "input": {"command": "cargo run --release -- --profile"}, "title": "Profile a frame", "parentToolCallId": null})).await;
    event(&fixture, json!({"type": "tool.completed", "sessionId": "plain", "seq": 0, "at": "2026-12-01T00:00:04.000Z",
        "toolCallId": "t1", "ok": true, "output": "frame: 66.8 ms\nterrain: 9.1 ms\ngrass pass: 50.2 ms"})).await;
    says(&fixture, "plain", "m2", "Grass renders correctly. Moving on to wind.").await;
    goes(&fixture, "plain", &["idle"]).await;

    runs(&fixture, "plain", "performance", 1, 5000).await;
    let said = notes(&fixture, "plain").await.iter().map(|n| n["text"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>().join("\n");
    assert!(said.contains("Performance guard: "), "no note waits for the chat: {said}");
    assert!(said.contains("\"grass pass: 50.2 ms\": Grass is one part of the scene"), "the concern does not quote the number: {said}");
    let read = watcher_prompts(&fixture, "plain", "performance").await.join("\n");
    assert!(read.contains("grass pass: 50.2 ms"), "the watcher did not read what the command printed: {read}");
    let done = runs(&fixture, "plain", "performance", 1, 4000).await;
    assert_eq!(done[0]["status"], "warned", "{done:?}");
    assert_eq!(done[0]["concerns"][0]["quote"], "grass pass: 50.2 ms", "{done:?}");
    let listed = watchers(&fixture, json!({"action": "list", "session": "plain"})).await;
    let row = listed["watchers"].as_array().and_then(|w| w.iter().find(|w| w["id"] == "performance")).cloned().unwrap_or_default();
    assert_eq!(row["warnings"], 1, "the concern is not counted: {row}");
}

#[tokio::test]
async fn the_scribe_records_entries_and_sends_none_of_the_notes_other_watchers_send() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    add(&fixture, "plain", "tiles", settled_attempt(&head(&fixture))).await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "scribe"})).await;
    let before = told(&fixture, "plain", 1000).await.len();
    goes(&fixture, "plain", &["thinking"]).await;
    says(&fixture, "plain", "m1", "scene:scribe-strays We keep the sorted Vec; the HashMap hashed 64-byte keys.").await;
    goes(&fixture, "plain", &["idle"]).await;
    watchers(&fixture, json!({"action": "run", "session": "plain", "watcher": "scribe"})).await;
    let done = runs(&fixture, "plain", "scribe", 1, 4000).await;
    assert_eq!(done[0]["status"], "quiet", "the scribe's run was counted as a warning: {done:?}");
    for kind in ["warnings", "drift", "concerns"] {
        assert_eq!(done[0][kind], json!([]), "the scribe kept {kind}: {done:?}");
    }
    assert_eq!(entries(&fixture, "tiles").await.len(), 2, "the scribe's entry was not recorded");
    let after = told(&fixture, "plain", 500).await;
    assert_eq!(after.len(), before, "the scribe sent the chat a note: {after:?}");
}

#[tokio::test]
async fn runs_of_one_watcher_on_two_chats_at_once_each_read_their_own_reply() {
    let fixture = fixture().await;
    let start = |brief: &'static str| { let fixture = &fixture; async move {
        let (_, answer) = started_worker(fixture, brief).await;
        answer["workerId"].as_str().unwrap().to_string()
    } };
    let grass = start("Build the grass.").await;
    let wind = start("Build the wind.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "performance"})).await;
    // One run first, so the watcher's own chat exists, as it does in use.
    goes(&fixture, "orch", &["thinking"]).await;
    says(&fixture, "orch", "m0", "Starting the scene work.").await;
    goes(&fixture, "orch", &["idle"]).await;
    runs(&fixture, "orch", "performance", 1, 4000).await;
    let before = (told(&fixture, &grass, 1000).await.len(), told(&fixture, &wind, 1000).await.len());
    let before_orch = told(&fixture, "orch", 50).await.len();
    goes(&fixture, &grass, &["thinking"]).await;
    goes(&fixture, &wind, &["thinking"]).await;
    says(&fixture, &grass, "m1", "scene:slow-perf-grass Grass is in.").await;
    says(&fixture, &wind, "m1", "scene:perf-wind Wind is in.").await;
    // Both turns end at once, so both runs start together, as they did in the field.
    let idle = |id: &str| json!({"type": "session.state", "sessionId": id, "seq": 0, "at": "2026-12-01T00:00:01.000Z", "state": "idle"});
    event(&fixture, idle(&grass)).await;
    event(&fixture, idle(&wind)).await;
    let done = runs(&fixture, "orch", "performance", 3, 12_000).await;
    assert_eq!(done.len(), 3, "both runs did not finish: {done:?}");
    // Each note goes to the orchestrator in the report of the worker it is about.
    let report = |id: String| { let fixture = &fixture; async move {
        first_told(fixture, "orch", before_orch, &format!("Worker chat: {id}"), 5000).await.unwrap_or_default()
    } };
    let (grass_report, wind_report) = (report(grass.clone()).await, report(wind.clone()).await);
    assert!(grass_report.contains("grass pass: 50.2 ms") && !grass_report.contains("wind pass"), "the grass worker's report has the wrong note: {grass_report}");
    assert!(wind_report.contains("wind pass: 31.0 ms") && !wind_report.contains("grass pass"), "the wind worker's report has the wrong note: {wind_report}");
    let grass_told = told(&fixture, &grass, 50).await[before.0..].join("\n");
    let wind_told = told(&fixture, &wind, 50).await[before.1..].join("\n");
    assert!(!grass_told.contains("pass:") && !wind_told.contains("pass:"), "a worker was sent a note itself: {grass_told} / {wind_told}");
}

#[tokio::test]
async fn the_verification_guard_raises_a_result_its_evidence_does_not_support() {
    let fixture = fixture().await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "verification"})).await;
    let before = told(&fixture, "plain", 50).await.len();
    goes(&fixture, "plain", &["thinking"]).await;
    says(&fixture, "plain", "m1", "scene:verify-same-build Patch applied; walk-pass lines: 0. Timing both builds now.").await;
    goes(&fixture, "plain", &["idle"]).await;
    runs(&fixture, "plain", "verification", 1, 5000).await;
    let read = watcher_prompts(&fixture, "plain", "verification").await.join("\n");
    assert!(read.contains("walk-pass lines: 0"), "the watcher did not read the chat: {read}");
    let sent = first_told(&fixture, "plain", before, "compares it against itself", 3000).await;
    assert!(sent.as_deref().is_some_and(|t| t.contains("Verification guard")), "the guard's note was not sent to the chat as a message: {sent:?}");
}

#[tokio::test]
async fn a_watchers_note_for_a_chat_between_turns_is_sent_to_it_as_a_message() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    let before = told(&fixture, "plain", 50).await.len();
    turn(&fixture, "plain", "m1", BUILD).await;
    runs(&fixture, "plain", "verification", 1, 5000).await;
    let sent = first_told(&fixture, "plain", before, NOTE, 3000).await;
    assert!(sent.is_some(), "the note was not sent to the chat between turns; waiting in the tray: {:?}", notes(&fixture, "plain").await);
    assert!(notes(&fixture, "plain").await.iter().all(|n| !n["sentAt"].is_null()), "a note was kept but not sent");
}

#[tokio::test]
async fn a_concern_that_is_not_urgent_on_a_worker_is_sent_to_its_orchestrator() {
    let fixture = fixture().await;
    let worker = busy_worker(&fixture).await;
    watchers(&fixture, json!({"action": "add", "session": worker, "preset": "verification"})).await;
    let before = told(&fixture, "orch", 50).await.len();
    says(&fixture, &worker, "m1", "scene:verify-same-build Patch applied; walk-pass lines: 0. Timing both builds now.").await;
    watchers(&fixture, json!({"action": "run", "session": worker, "watcher": "verification"})).await;
    runs(&fixture, &worker, "verification", 1, 4000).await;
    // The orchestrator decides what its worker hears: the note is sent to it.
    let sent = first_told(&fixture, "orch", before, "compares it against itself", 3000).await;
    assert!(sent.is_some(), "the note was not sent to the orchestrator; waiting: {:?}", notes(&fixture, "orch").await);
    let queued = fixture.state.database().queued_messages(worker.clone()).await.unwrap_or_default();
    assert!(!queued.iter().any(|q| q["text"].as_str().is_some_and(|t| t.contains("compares it against itself"))), "the worker was sent the note: {queued:?}");
    let interrupted = fixture.seen.lock().unwrap().iter().any(|(k, f)| k == "SessionInterrupt" && f["sessionId"] == worker.as_str());
    assert!(!interrupted, "a note that is not urgent interrupted the turn");
}

#[tokio::test]
async fn a_watcher_waits_out_its_cooldown_and_then_runs_once_for_what_came_meanwhile() {
    let fixture = fixture().await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "drift", "triggers": {"cooldownSeconds": 2}})).await;
    turn(&fixture, "plain", "m1", "Working.").await;
    runs(&fixture, "plain", "drift", 1, 4000).await;
    turn(&fixture, "plain", "m2", "Working more.").await;
    turn(&fixture, "plain", "m3", "Still working.").await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let cooling = runs(&fixture, "plain", "drift", 2, 100).await;
    assert_eq!(cooling.len(), 1, "a watcher ran again inside its cooldown: {cooling:?}");
    let later = runs(&fixture, "plain", "drift", 2, 5000).await;
    assert_eq!(later.len(), 2, "the turns that ended in its cooldown never ran it: {later:?}");
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let all = runs(&fixture, "plain", "drift", 3, 100).await;
    assert_eq!(all.len(), 2, "two turns that ended in one cooldown ran it twice: {all:?}");
}

#[tokio::test]
async fn a_turn_that_answers_a_watcher_does_not_run_that_watcher_again() {
    let fixture = fixture().await;
    topic(&fixture, "uploads", "Upload time", "plain").await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "scribe", "triggers": {"cooldownSeconds": 0}})).await;
    turn(&fixture, "plain", "m1", "scene:scribe-unexplained Batching did nothing, dropping it.").await;
    watchers(&fixture, json!({"action": "run", "session": "plain", "watcher": "scribe"})).await;
    runs(&fixture, "plain", "scribe", 1, 4000).await;
    let mut sent = None;
    for _ in 0..50 {
        sent = fixture.seen.lock().unwrap().iter()
            .find(|(k, f)| k == "PromptSend" && f["sessionId"] == "plain" && f["text"].as_str().is_some_and(|t| t.contains("why did")))
            .map(|(_, f)| f.clone());
        if sent.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let sent = sent.expect("the scribe never asked the chat why");

    // The chat answers the scribe's question, as a turn the scribe's line started.
    goes(&fixture, "plain", &["thinking"]).await;
    asked(&fixture, "plain", "u1", sent["text"].as_str().unwrap(), Some(sent["from"].clone())).await;
    says(&fixture, "plain", "m2", "Batching was limited by the disk queue depth.").await;
    goes(&fixture, "plain", &["idle"]).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let answered = runs(&fixture, "plain", "scribe", 2, 100).await;
    assert_eq!(answered.len(), 1, "the turn answering the scribe ran the scribe again: {answered:?}");

    // Its next run reads the answer, but not its own question.
    turn(&fixture, "plain", "m3", "Moving on to compression.").await;
    watchers(&fixture, json!({"action": "run", "session": "plain", "watcher": "scribe"})).await;
    runs(&fixture, "plain", "scribe", 2, 4000).await;
    let prompts = watcher_prompts(&fixture, "plain", "scribe").await;
    let last = prompts.last().expect("the scribe was never prompted");
    assert!(last.contains("limited by the disk queue depth"), "the next run did not read the chat's answer: {last}");
    assert!(!last.contains("Find the technical cause"), "the scribe read its own question as the chat's work: {last}");
}

#[tokio::test]
async fn a_quiet_watcher_posts_nothing() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "drift"})).await;
    let before = told(&fixture, "plain", 1000).await.len();
    goes(&fixture, "plain", &["thinking"]).await;
    says(&fixture, "plain", "m1", "Measured the lookup again.").await;
    goes(&fixture, "plain", &["idle"]).await;
    let done = runs(&fixture, "plain", "drift", 1, 4000).await;
    assert_eq!(done.len(), 1, "the drift guard did not run at the turn's end: {done:?}");
    let after = told(&fixture, "plain", 500).await;
    assert_eq!(after.len(), before, "a watcher with nothing to say still messaged the chat: {after:?}");
}

#[tokio::test]
async fn a_paused_watcher_does_not_run_and_run_now_runs_it() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "drift"})).await;
    watchers(&fixture, json!({"action": "pause", "session": "plain", "watcher": "drift"})).await;
    goes(&fixture, "plain", &["thinking"]).await;
    says(&fixture, "plain", "m1", "Working.").await;
    goes(&fixture, "plain", &["idle"]).await;
    let paused = runs(&fixture, "plain", "drift", 1, 1500).await;
    assert!(paused.is_empty(), "a paused watcher ran: {paused:?}");
    watchers(&fixture, json!({"action": "run", "session": "plain", "watcher": "drift"})).await;
    let ran = runs(&fixture, "plain", "drift", 1, 4000).await;
    assert_eq!(ran.len(), 1, "run now did not run the watcher: {ran:?}");
    assert_eq!(ran[0]["trigger"], "manual", "{ran:?}");
}

#[tokio::test]
async fn the_watcher_list_gives_status_last_run_and_warnings() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "orch").await;
    add(&fixture, "orch", "tiles", settled_attempt(&head(&fixture))).await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "redundancy"})).await;
    goes(&fixture, "orch", &["thinking"]).await;
    says(&fixture, "orch", "m1", "scene:repeat-cache Caching the index in a HashMap.").await;
    goes(&fixture, "orch", &["idle"]).await;
    runs(&fixture, "orch", "redundancy", 1, 4000).await;
    let list = watchers(&fixture, json!({"action": "list", "session": "orch"})).await;
    let row = list["watchers"].as_array().and_then(|rows| rows.iter().find(|w| w["id"] == "redundancy")).cloned()
        .unwrap_or_else(|| panic!("the redundancy guard is not listed: {list}"));
    assert_eq!(row["status"], "warned", "{row}");
    assert_eq!(row["warnings"], 1, "{row}");
    assert!(row["lastRun"].is_string(), "the last run time is missing: {row}");
}

#[tokio::test]
async fn the_watcher_list_says_its_model_its_counts_and_what_it_is_checking() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "orch").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "scribe", "triggers": {"cooldownSeconds": 0}})).await;
    goes(&fixture, "orch", &["thinking"]).await;
    says(&fixture, "orch", "m1", "scene:scribe-tried Cached the index in a HashMap; it was slower.").await;
    goes(&fixture, "orch", &["idle"]).await;
    watchers(&fixture, json!({"action": "run", "session": "orch", "watcher": "scribe"})).await;
    runs(&fixture, "orch", "scribe", 1, 4000).await;
    let row = |list: &Value| list["watchers"].as_array().and_then(|rows| rows.iter().find(|w| w["id"] == "scribe")).cloned()
        .unwrap_or_else(|| panic!("the scribe is not listed: {list}"));
    let done = row(&watchers(&fixture, json!({"action": "list", "session": "orch"})).await);
    assert_eq!(done["runs"], 1, "the run count is missing: {done}");
    assert_eq!(done["entries"], 1, "the count of entries it recorded is missing: {done}");
    assert!(done["provider"].is_string(), "the provider it runs on is missing: {done}");
    assert!(done.get("model").is_some(), "the model it runs on is missing: {done}");
    assert!(done["current"].is_null(), "an idle watcher says it is checking: {done}");

    goes(&fixture, "orch", &["thinking"]).await;
    says(&fixture, "orch", "m2", "scene:slow-quiet Reading the profile again.").await;
    goes(&fixture, "orch", &["idle"]).await;
    watchers(&fixture, json!({"action": "run", "session": "orch", "watcher": "scribe"})).await;
    let mut seen = Value::Null;
    for _ in 0..30 {
        let now = row(&watchers(&fixture, json!({"action": "list", "session": "orch"})).await);
        if now["status"] == "checking" {
            seen = now;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(seen["status"], "checking", "the watcher was never seen checking");
    assert_eq!(seen["current"]["chat"], "orch", "what it is checking is missing: {seen}");
    assert_eq!(seen["current"]["trigger"], "manual", "why it is checking is missing: {seen}");
    assert!(seen["current"]["since"].is_string(), "when it started checking is missing: {seen}");
}

#[tokio::test]
async fn a_project_preset_is_offered_to_every_chat_in_the_project() {
    let fixture = fixture().await;
    watchers(&fixture, json!({"action": "preset.save", "actor": "owner", "session": "plain", "scope": "project",
        "preset": {"id": "public-api", "name": "Public API guard", "prompt": "Flag any change to the public API.",
                   "scope": "tree", "triggers": {"events": ["turn-end"], "intervalSeconds": 0, "toolCalls": 0}, "output": "notice"}})).await;
    let offered = watchers(&fixture, json!({"action": "presets", "session": "other"})).await;
    let ids: Vec<&str> = offered["presets"].as_array().map(|p| p.iter().filter_map(|x| x["id"].as_str()).collect()).unwrap_or_default();
    for id in ["scribe", "redundancy", "drift", "performance", "verification", "public-api"] {
        assert!(ids.contains(&id), "preset {id} is not offered: {offered}");
    }
}

/// The preset `id` as chat `session` is offered it.
async fn offered(fixture: &Fixture, session: &str, id: &str) -> Value {
    let all = watchers(fixture, json!({"action": "presets", "session": session})).await;
    all["presets"].as_array().and_then(|p| p.iter().find(|x| x["id"] == id)).cloned()
        .unwrap_or_else(|| panic!("preset {id} is not offered: {all}"))
}

fn scribe_with(prompt: &str) -> Value {
    json!({"id": "scribe", "name": "Scribe", "prompt": prompt, "scope": "tree", "triggers": {"cooldownSeconds": 240}})
}

#[tokio::test]
async fn a_built_in_preset_is_offered_with_its_prompt_and_triggers() {
    let fixture = fixture().await;
    let scribe = offered(&fixture, "plain", "scribe").await;
    assert!(scribe["prompt"].as_str().unwrap_or_default().starts_with("You are the scribe"), "{scribe}");
    assert_eq!(scribe["kind"], "scribe", "{scribe}");
    assert_eq!(scribe["triggers"]["cooldownSeconds"], 300, "{scribe}");
    assert_eq!(scribe["savedIn"], Value::Null, "{scribe}");
    assert_eq!(scribe["builtIn"], true, "{scribe}");
}

#[tokio::test]
async fn a_project_preset_beats_one_for_every_project_and_deleting_each_brings_back_the_one_below() {
    let fixture = fixture().await;
    watchers(&fixture, json!({"action": "preset.save", "session": "plain", "scope": "project", "preset": scribe_with("Project scribe.")})).await;
    watchers(&fixture, json!({"action": "preset.save", "session": "plain", "scope": "install", "preset": scribe_with("Install scribe.")})).await;
    let scribe = offered(&fixture, "other", "scribe").await;
    assert_eq!(scribe["prompt"], "Project scribe.", "{scribe}");
    assert_eq!(scribe["savedIn"], "project", "{scribe}");
    assert_eq!(scribe["replaces"]["prompt"], "Install scribe.", "{scribe}");
    assert_eq!(scribe["triggers"]["cooldownSeconds"], 240, "{scribe}");
    assert_eq!(scribe["kind"], "scribe", "a saved copy of a built-in is not of its kind: {scribe}");

    watchers(&fixture, json!({"action": "preset.delete", "session": "plain", "scope": "project", "id": "scribe"})).await;
    let scribe = offered(&fixture, "plain", "scribe").await;
    assert_eq!(scribe["prompt"], "Install scribe.", "{scribe}");
    assert_eq!(scribe["replaces"]["builtIn"], true, "{scribe}");

    watchers(&fixture, json!({"action": "preset.delete", "session": "plain", "scope": "install", "id": "scribe"})).await;
    let scribe = offered(&fixture, "plain", "scribe").await;
    assert_eq!(scribe["builtIn"], true, "reset to default did not bring the built-in back: {scribe}");
    assert_eq!(scribe["savedIn"], Value::Null, "{scribe}");

    let (status, answer) = post(&fixture, "/watchers", json!({"action": "preset.delete", "session": "plain", "scope": "project", "id": "scribe"})).await;
    assert_eq!(status, 400, "deleting a built-in with no saved copy was accepted: {answer}");
}

#[tokio::test]
async fn a_watcher_added_after_an_edit_runs_the_edited_preset() {
    let fixture = fixture().await;
    watchers(&fixture, json!({"action": "preset.save", "session": "plain", "scope": "project", "preset": scribe_with("Edited scribe.")})).await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "scribe"})).await;
    let list = watchers(&fixture, json!({"action": "list", "session": "plain"})).await;
    let row = list["watchers"].as_array().and_then(|rows| rows.iter().find(|w| w["id"] == "scribe")).cloned()
        .unwrap_or_else(|| panic!("the scribe is not listed: {list}"));
    assert_eq!(row["triggers"]["cooldownSeconds"], 240, "{row}");
    assert_eq!(row["kind"], "scribe", "{row}");
}

#[tokio::test]
async fn settings_edit_presets_without_a_chat() {
    let fixture = fixture().await;
    // App settings: no project, so only presets for every project.
    watchers(&fixture, json!({"action": "preset.save", "scope": "install", "preset": scribe_with("Install scribe.")})).await;
    let (status, answer) = post(&fixture, "/watchers", json!({"action": "preset.save", "scope": "project", "preset": scribe_with("x")})).await;
    assert_eq!(status, 400, "a project preset was saved without a project: {answer}");
    // Project settings: the project's own, seen by its chats.
    watchers(&fixture, json!({"action": "preset.save", "projectId": "project-1", "scope": "project", "preset": scribe_with("Project scribe.")})).await;
    let app = watchers(&fixture, json!({"action": "presets"})).await;
    let scribe = app["presets"].as_array().and_then(|p| p.iter().find(|x| x["id"] == "scribe")).cloned().unwrap();
    assert_eq!(scribe["prompt"], "Install scribe.", "{scribe}");
    assert_eq!(offered(&fixture, "plain", "scribe").await["prompt"], "Project scribe.");
    watchers(&fixture, json!({"action": "preset.delete", "projectId": "project-1", "scope": "project", "id": "scribe"})).await;
    assert_eq!(offered(&fixture, "plain", "scribe").await["prompt"], "Install scribe.");
}

#[tokio::test]
async fn a_preset_with_bad_triggers_is_refused() {
    let fixture = fixture().await;
    let mut preset = scribe_with("x");
    preset["triggers"]["cooldownSeconds"] = json!(-5);
    let (status, answer) = post(&fixture, "/watchers", json!({"action": "preset.save", "session": "plain", "scope": "project", "preset": preset})).await;
    assert_eq!(status, 400, "{answer}");
    assert!(answer["error"].as_str().unwrap_or_default().contains("must be an integer"), "{answer}");
    let mut preset = scribe_with("x");
    preset["kind"] = json!("lunch");
    let (status, answer) = post(&fixture, "/watchers", json!({"action": "preset.save", "session": "plain", "scope": "project", "preset": preset})).await;
    assert_eq!(status, 400, "{answer}");
    assert!(answer["error"].as_str().unwrap_or_default().contains("not a kind of watcher"), "{answer}");
}

// --- A watcher's own chat ---------------------------------------------------

/// Watcher `id` as chat `session` lists it.
async fn listed(fixture: &Fixture, session: &str, id: &str) -> Value {
    let list = watchers(fixture, json!({"action": "list", "session": session})).await;
    list["watchers"].as_array().and_then(|rows| rows.iter().find(|w| w["id"] == id)).cloned()
        .unwrap_or_else(|| panic!("watcher {id} is not listed: {list}"))
}

/// How many chats were started for watchers.
fn watcher_starts(fixture: &Fixture) -> Vec<Value> {
    fixture.seen.lock().unwrap().iter()
        .filter(|(k, f)| k == "SessionStart" && f["origin"] == "watcher")
        .map(|(_, f)| f.clone())
        .collect()
}

/// A turn of chat `id` that says `text` and ends.
pub(super) async fn turn(fixture: &Fixture, id: &str, message: &str, text: &str) {
    goes(fixture, id, &["thinking"]).await;
    says(fixture, id, message, text).await;
    goes(fixture, id, &["idle"]).await;
}

#[tokio::test]
async fn a_watcher_runs_on_the_watched_chats_account_and_model_without_a_chat_of_its_own() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "picky").await;
    watchers(&fixture, json!({"action": "add", "session": "picky", "preset": "scribe"})).await;
    let added = listed(&fixture, "picky", "scribe").await;
    assert_eq!(added["provider"], "claude", "{added}");
    assert_eq!(added["profile"], "work", "a new watcher does not run on the chat's account: {added}");
    assert_eq!(added["model"], "claude-opus-4-1", "a new watcher does not run on the chat's model: {added}");
    assert_eq!(added["effort"], "high", "a new watcher does not run at the chat's effort: {added}");

    turn(&fixture, "picky", "m1", "scene:call-picky-tried I tried a HashMap; it was slower, so I threw it away.").await;
    watchers(&fixture, json!({"action": "run", "session": "picky", "watcher": "scribe"})).await;
    let calls = model_calls("call-picky-tried", 1, 4000).await;
    let call = calls.first().unwrap_or_else(|| panic!("the watcher's model was never called"));
    assert!(call.contains("--model claude-opus-4-1"), "the run is not on the chat's model: {call}");
    assert!(call.contains("--effort high"), "the run is not at the chat's effort: {call}");
    assert!(call.contains("work"), "the run is not on the chat's account: {call}");
    let mut found = Vec::new();
    for _ in 0..40 {
        found = entries(&fixture, "tiles").await;
        if !found.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(found.len(), 1, "the model's reply was not recorded: {found:?}");
    assert!(watcher_starts(&fixture).is_empty(), "the watcher started a chat of its own: {:?}", watcher_starts(&fixture));
}

#[tokio::test]
async fn a_watchers_account_and_model_can_be_changed() {
    let fixture = fixture().await;
    watchers(&fixture, json!({"action": "add", "session": "picky", "preset": "drift", "triggers": {"cooldownSeconds": 0}})).await;
    turn(&fixture, "picky", "m1", "scene:call-changed Working.").await;
    runs(&fixture, "picky", "drift", 1, 4000).await;

    watchers(&fixture, json!({"action": "configure", "session": "picky", "watcher": "drift",
        "runsOn": {"provider": "claude", "profileId": "system", "model": "claude-sonnet-4-5", "effort": "low"}})).await;
    let row = listed(&fixture, "picky", "drift").await;
    assert_eq!(row["profile"], "system", "{row}");
    assert_eq!(row["model"], "claude-sonnet-4-5", "{row}");
    assert_eq!(row["effort"], "low", "{row}");

    turn(&fixture, "picky", "m2", "scene:call-changed Working more.").await;
    runs(&fixture, "picky", "drift", 2, 4000).await;
    let calls = model_calls("call-changed", 2, 4000).await;
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[0].contains("--model claude-opus-4-1"), "the first run was not on the chat's model: {calls:?}");
    assert!(calls[1].contains("--model claude-sonnet-4-5") && calls[1].contains("--effort low"), "the change did not move the watcher to its new model: {calls:?}");
    assert!(!calls[1].contains("work"), "the change did not move the watcher off the chat's account: {calls:?}");
}

#[tokio::test]
async fn a_watcher_refuses_a_provider_it_does_not_know() {
    let fixture = fixture().await;
    watchers(&fixture, json!({"action": "add", "session": "picky", "preset": "drift"})).await;
    let (status, answer) = post(&fixture, "/watchers", json!({"action": "configure", "session": "picky", "watcher": "drift",
        "runsOn": {"provider": "nobody"}})).await;
    assert!(status >= 400 && answer.to_string().contains("Unknown provider: nobody"), "{status} {answer}");
}

#[tokio::test]
async fn stop_ends_a_watchers_run_and_leaves_it_on() {
    let fixture = fixture().await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "drift"})).await;
    goes(&fixture, "plain", &["thinking"]).await;
    says(&fixture, "plain", "m1", "scene:slow-stopped Reading the profile again.").await;
    goes(&fixture, "plain", &["idle"]).await;
    let started = model_events("slow-stopped", 20000, |e| !e.is_empty()).await;
    assert_eq!(started.len(), 1, "the watcher's model call never started: {started:?}");
    watchers(&fixture, json!({"action": "stop", "session": "plain", "watcher": "drift"})).await;
    let done = runs(&fixture, "plain", "drift", 1, 20000).await;
    assert_eq!(done.first().map(|r| r["status"].clone()), Some(json!("stopped")), "the run was not stopped: {done:?}");
    // The model's call is ended, not waited out: it never logs its end,
    // even after its 3 s scene would have finished.
    let after = model_events("slow-stopped", 4000, |e| e.len() > 1).await;
    assert_eq!(after, started, "the model's call ran to its end after stop: {after:?}");
    let row = listed(&fixture, "plain", "drift").await;
    assert_eq!(row["paused"], false, "stopping a run paused the watcher: {row}");
    assert_ne!(row["status"], "checking", "{row}");
}

#[tokio::test]
async fn deleting_a_watcher_removes_it_and_its_memory() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    turn(&fixture, "plain", "m1", "scene:verify-checked Timed the walk pass on the new build.").await;
    runs(&fixture, "plain", "verification", 1, 4000).await;
    watchers(&fixture, json!({"action": "remove", "session": "plain", "watcher": "verification"})).await;
    let list = watchers(&fixture, json!({"action": "list", "session": "plain"})).await;
    assert_eq!(list["watchers"], json!([]), "the watcher is still listed: {list}");
    // Added again, it starts with no memory of the chat.
    verification_on(&fixture, "plain").await;
    turn(&fixture, "plain", "m2", "Moving on to the grass pass.").await;
    let found = runs(&fixture, "plain", "verification", 1, 4000).await;
    let prompt = found.first().and_then(|r| r["prompt"].as_str()).unwrap_or("");
    assert!(!prompt.contains("7f3a9c"), "a removed watcher's memory came back with it: {prompt}");
}

// --- Commands --------------------------------------------------------------

#[test]
fn the_ledger_and_watcher_commands_are_in_the_command_list() {
    let scratch = tempfile::tempdir().unwrap();
    let mut program = std::process::Command::new(env!("CARGO_BIN_EXE_atelier"));
    for (name, _) in std::env::vars() {
        if name.starts_with("ATELIER_") || name.starts_with("BEADS_WEB_") {
            program.env_remove(name);
        }
    }
    let out = program.args(["commands", "--json"]).current_dir(scratch.path())
        .env("ATELIER_DATA_DIR", scratch.path().join("data")).output().unwrap();
    let list: Value = serde_json::from_slice(&out.stdout).expect("the command list is JSON");
    let paths: Vec<String> = list.as_array().unwrap().iter().filter_map(|c| c["path"].as_str().map(str::to_string)).collect();
    for path in ["tool ledger topic", "tool ledger attach", "tool ledger add", "tool ledger list", "tool ledger search",
                 "tool ledger contest", "tool ledger finish", "tool watcher add", "tool watcher list",
                 "tool watcher pause", "tool watcher resume", "tool watcher run"] {
        assert!(paths.iter().any(|p| p.starts_with(path)), "`atelier {path}` is not in the command list: {paths:?}");
    }
}

// --- Fields an entry takes -------------------------------------------------

/// `atelier ARGS` run with no app, its output.
fn atelier_out(args: &[&str]) -> std::process::Output {
    let scratch = tempfile::tempdir().unwrap();
    let mut program = std::process::Command::new(env!("CARGO_BIN_EXE_atelier"));
    for (name, _) in std::env::vars() {
        if name.starts_with("ATELIER_") || name.starts_with("BEADS_WEB_") {
            program.env_remove(name);
        }
    }
    program.args(args).current_dir(scratch.path()).env("ATELIER_DATA_DIR", scratch.path().join("data"))
        .stdin(std::process::Stdio::null()).output().unwrap()
}

/// The field names in a list such as "`metric`, `result` {`runs`, `min`},
/// `verdict` (`kept`, `discarded`)": the outer names only, without the
/// values in brackets or parentheses.
fn field_names(list: &str) -> Vec<String> {
    let mut depth = 0;
    let mut outer = String::new();
    for c in list.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ if depth == 0 => outer.push(c),
            _ => {}
        }
    }
    let mut names: Vec<String> = outer.split(',').map(|n| n.replace('`', "").trim().to_string()).filter(|n| !n.is_empty()).collect();
    names.sort();
    names
}

#[tokio::test]
async fn an_entry_with_a_field_its_type_does_not_take_is_refused_naming_the_fields_it_takes() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let mut attempt = settled_attempt(&head(&fixture));
    let reason = attempt.as_object_mut().unwrap().remove("explanation").unwrap();
    attempt["why"] = reason;
    let error = refused(&fixture, json!({"action": "add", "session": "plain", "topic": "tiles", "entry": attempt})).await;
    for said in ["`why`", "explanation", "atelier tool ledger fields tried"] {
        assert!(error.contains(said), "the refusal of a tried entry with `why` does not say {said}: {error}");
    }
    let mut measured = measurement(&head(&fixture), 5);
    measured["approach"] = json!("a bench");
    let error = refused(&fixture, json!({"action": "add", "session": "plain", "topic": "tiles", "entry": measured})).await;
    assert!(error.contains("`approach`"), "a measured entry with `approach` was not refused for it: {error}");
    assert!(entries(&fixture, "tiles").await.is_empty(), "a refused entry was stored");
}

#[tokio::test]
async fn every_entry_type_takes_commit_files_and_evidence() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let commit = head(&fixture);
    let shared = json!({"commit": commit, "files": ["src/tiles.rs"], "evidence": "cargo bench tile_lookup: median 9.1 ms"});
    let cases = [
        measurement(&commit, 20),
        json!({"type": "decided", "question": "Which index?", "options": [{"option": "HashMap", "rejected": "slower"}], "choice": "sorted Vec", "reason": "faster", "decided_by": "agent"}),
        json!({"type": "researched", "question": "Does serde keep order?", "finding": "With preserve_order", "sources": [{"url": "https://docs.rs/serde_json", "version": "1.0"}], "confidence": "primary"}),
        json!({"type": "ruled-out", "approach": "A B-tree", "reason": "slower"}),
        json!({"type": "in-progress", "approach": "Shorter keys", "expected": "below 2 ms"}),
    ];
    for mut entry in cases {
        for (key, value) in shared.as_object().unwrap() {
            entry[key] = value.clone();
        }
        add(&fixture, "plain", "tiles", entry).await;
    }
}

#[tokio::test]
async fn adding_an_entry_says_why_it_got_its_status() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let commit = head(&fixture);
    let mut unexplained = settled_attempt(&commit);
    unexplained.as_object_mut().unwrap().remove("explanation");
    let mut weak = settled_attempt(&commit);
    weak.as_object_mut().unwrap().remove("evidence");
    for (entry, status, names) in [(unexplained, "unexplained", "explanation"), (weak, "weak", "evidence"), (measurement(&commit, 1), "noisy", "runs")] {
        let kept = add(&fixture, "plain", "tiles", entry).await;
        assert_eq!(kept["status"], status, "{kept}");
        let because = kept["because"].as_str().unwrap_or_default();
        assert!(because.contains(names), "a {status} entry does not say it lacks {names}: {kept}");
    }
    let settled = add(&fixture, "plain", "tiles", settled_attempt(&commit)).await;
    assert_eq!(settled["status"], "settled", "{settled}");
    assert!(settled["because"].as_str().unwrap_or_default().is_empty(), "a settled entry gives a reason it is not settled: {settled}");
}

#[tokio::test]
async fn a_scribe_entry_the_ledger_refuses_is_kept_in_the_run_record() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "scribe"})).await;
    goes(&fixture, "plain", &["thinking"]).await;
    says(&fixture, "plain", "m1", "scene:scribe-misnamed I tried a HashMap; hashing was too slow.").await;
    goes(&fixture, "plain", &["idle"]).await;
    watchers(&fixture, json!({"action": "run", "session": "plain", "watcher": "scribe"})).await;
    let done = runs(&fixture, "plain", "scribe", 1, 4000).await;
    let refusals = done.first().map(|run| run["refused"].to_string()).unwrap_or_default();
    assert!(refusals.contains("why"), "the scribe's refused entry is not in its run record: {done:?}");
}

#[tokio::test]
async fn the_ledger_summary_names_the_skill_and_the_fields_command() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    add(&fixture, "plain", "tiles", settled_attempt(&head(&fixture))).await;
    ledger(&fixture, json!({"action": "attach", "session": "other", "topic": "tiles"})).await;
    let summary = told(&fixture, "other", 3000).await.join("\n");
    for said in ["atelier-ledger", "atelier tool ledger fields"] {
        assert!(summary.contains(said), "the ledger summary does not name {said}: {summary}");
    }
}

#[tokio::test]
async fn an_entry_in_full_labels_each_part_by_its_field_name() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    add(&fixture, "plain", "tiles", settled_attempt(&head(&fixture))).await;
    let full = ledger(&fixture, json!({"action": "context", "session": "plain"})).await;
    let text = full["text"].as_str().unwrap_or_default();
    assert!(text.contains("explanation: The profile shows"), "the explanation is not labelled by its field name: {text}");
    assert!(!text.contains("; why:"), "the explanation is labelled `why`, which is not a field: {text}");
}

#[test]
fn the_skill_lists_the_fields_the_ledger_takes() {
    let skill = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../machinery/skills/atelier-ledger/SKILL.md")).unwrap();
    let rows: Vec<Vec<String>> = skill.lines()
        .filter(|line| line.starts_with("| `"))
        .map(|line| line.trim_matches('|').split('|').map(|cell| cell.trim().to_string()).collect())
        .collect();
    let types: Vec<&str> = rows.iter().map(|row| row[0].trim_matches('`')).collect();
    assert_eq!(types, ["tried", "measured", "decided", "researched", "ruled-out", "in-progress"], "the skill's field table lists other types");
    for row in &rows {
        let kind = row[0].trim_matches('`');
        let out = atelier_out(&["tool", "ledger", "fields", kind]);
        let printed = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(out.status.success(), "`atelier tool ledger fields {kind}` failed: {}{}", printed, String::from_utf8_lossy(&out.stderr));
        let line = |label: &str| printed.lines().find_map(|l| l.trim().strip_prefix(label).map(field_names)).unwrap_or_default();
        assert_eq!(field_names(&row[1]), line("needs:"), "the skill's required fields of {kind} differ from the ledger's: {printed}");
        assert_eq!(field_names(&row[2]), line("also:"), "the skill's optional fields of {kind} differ from the ledger's: {printed}");
    }
}

// --- Where watcher notes go (docs/designs/watchers-and-topics.md §5) ----------

/// The verification guard's note in the `verify-same-build` scenes.
pub(super) const NOTE: &str = "compares it against itself";

/// What chat `id` was told after its first `before` messages, `wait_ms` from now.
async fn told_after(fixture: &Fixture, id: &str, before: usize, wait_ms: u64) -> Vec<String> {
    tokio::time::sleep(Duration::from_millis(wait_ms)).await;
    told(fixture, id, 50).await.into_iter().skip(before).collect()
}

/// Waits up to `wait_ms` for a message to chat `id`, after its first `before`, that contains `text`.
pub(super) async fn first_told(fixture: &Fixture, id: &str, before: usize, text: &str, wait_ms: u64) -> Option<String> {
    for _ in 0..(wait_ms / 100).max(1) {
        if let Some(found) = told(fixture, id, 50).await.into_iter().skip(before).find(|t| t.contains(text)) {
            return Some(found);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}

/// The watcher notes sent to chat `id`.
async fn notes(fixture: &Fixture, id: &str) -> Vec<Value> {
    let answer = watchers(fixture, json!({"action": "notes", "session": id, "all": true})).await;
    answer["notes"].as_array().cloned().unwrap_or_default()
}

/// The user sends chat `id` a message; the text its provider was given.
pub(super) async fn user_sends(fixture: &Fixture, id: &str, text: &str) -> String {
    let (status, answer) = post(fixture, "/command", json!({"type": "prompt.send", "sessionId": id, "text": text, "images": []})).await;
    assert_eq!(status, 200, "the message was refused: {answer}");
    fixture.seen.lock().unwrap().iter().rev()
        .find(|(k, f)| k == "PromptSend" && f["sessionId"] == id && f["text"].as_str().is_some_and(|t| t.contains(text)))
        .and_then(|(_, f)| f["text"].as_str().map(str::to_string))
        .unwrap_or_else(|| panic!("the message never reached the chat's provider"))
}

pub(super) async fn worker_of_orch(fixture: &Fixture, brief: &str) -> String {
    let (_, answer) = started_worker(fixture, brief).await;
    let worker = answer["workerId"].as_str().unwrap().to_string();
    told(fixture, &worker, 1000).await;
    worker
}

#[tokio::test]
async fn a_guards_note_on_a_worker_reaches_the_orchestrator_once_inside_the_report() {
    let fixture = fixture().await;
    let worker = worker_of_orch(&fixture, "Time the walk pass.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "verification"})).await;
    let (before_orch, before_worker) = (told(&fixture, "orch", 50).await.len(), told(&fixture, &worker, 50).await.len());
    turn(&fixture, &worker, "m1", "scene:verify-same-build Patch applied; walk-pass lines: 0. Timing both builds now.").await;
    runs(&fixture, "orch", "verification", 1, 5000).await;
    let report = first_told(&fixture, "orch", before_orch, "finished", 5000).await
        .unwrap_or_else(|| panic!("no report reached the orchestrator"));
    let orchestrator = told_after(&fixture, "orch", before_orch, 1500).await;
    assert!(report.contains(NOTE), "the report does not carry the guard's note: {report}");
    let times = orchestrator.iter().filter(|t| t.contains(NOTE)).count();
    assert_eq!(times, 1, "the orchestrator was told the note {times} times: {orchestrator:?}");
    let to_worker = told_after(&fixture, &worker, before_worker, 0).await;
    assert!(!to_worker.iter().any(|t| t.contains(NOTE)), "the worker was sent the note itself: {to_worker:?}");
}

#[tokio::test]
async fn a_report_goes_without_its_check_once_the_wait_runs_out_and_the_note_follows() {
    let fixture = fixture().await;
    let worker = worker_of_orch(&fixture, "Time the walk pass.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "verification", "triggers": {"reportWaitSeconds": 1}})).await;
    let before = told(&fixture, "orch", 50).await.len();
    turn(&fixture, &worker, "m1", "scene:slow-verify-same-build Patch applied; walk-pass lines: 0. Timing both builds now.").await;
    let report = first_told(&fixture, "orch", before, "finished", 2500).await
        .unwrap_or_else(|| panic!("the report waited past its limit for a slow check"));
    assert!(report.to_lowercase().contains("still running"), "the report does not say its check is still running: {report}");
    assert!(!report.contains(NOTE), "the report carries a note its check had not given yet: {report}");
    let late = first_told(&fixture, "orch", before, NOTE, 8000).await;
    assert!(late.is_some(), "the slow check's note never followed the report");
}

#[tokio::test]
async fn a_worker_that_stops_with_an_error_is_reported_without_waiting_for_its_check() {
    let fixture = fixture().await;
    let worker = worker_of_orch(&fixture, "Time the walk pass.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "verification"})).await;
    let before = told(&fixture, "orch", 50).await.len();
    goes(&fixture, &worker, &["thinking"]).await;
    says(&fixture, &worker, "m1", "scene:slow-verify-same-build Patch applied; walk-pass lines: 0.").await;
    goes(&fixture, &worker, &["errored"]).await;
    let report = first_told(&fixture, "orch", before, "stopped with an error", 1500).await;
    assert!(report.is_some(), "an errored worker's report waited for its check");
}

#[tokio::test]
async fn a_worker_waiting_on_its_own_run_sends_no_report_until_it_stops_with_news() {
    let fixture = fixture().await;
    let worker = worker_of_orch(&fixture, "Benchmark the tile lookup.").await;
    let before = told(&fixture, "orch", 50).await.len();
    goes(&fixture, &worker, &["thinking"]).await;
    says(&fixture, &worker, "m1", "Started the benchmark in the background; waiting for it.").await;
    goes(&fixture, &worker, &["waiting_for_agents"]).await;
    let quiet = told_after(&fixture, "orch", before, 1500).await;
    assert!(!quiet.iter().any(|t| t.contains("Worker \"")), "a worker waiting on its own run was reported: {quiet:?}");
    turn(&fixture, &worker, "m2", "The benchmark finished: 9.1 ms median.").await;
    let report = first_told(&fixture, "orch", before, "finished", 3000).await;
    assert!(report.is_some(), "the worker's stop with news was not reported");
}

#[tokio::test]
async fn a_worker_that_recorded_an_entry_is_reported_even_while_its_run_goes_on() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "orch").await;
    let worker = worker_of_orch(&fixture, "Benchmark the tile lookup.").await;
    let before = told(&fixture, "orch", 50).await.len();
    goes(&fixture, &worker, &["thinking"]).await;
    add(&fixture, &worker, "tiles", settled_attempt(&head(&fixture))).await;
    says(&fixture, &worker, "m1", "Recorded the HashMap attempt; the next run is going.").await;
    goes(&fixture, &worker, &["waiting_for_agents"]).await;
    let report = first_told(&fixture, "orch", before, "Worker \"", 3000).await;
    let report = report.unwrap_or_else(|| panic!("a worker that recorded an entry was not reported"));
    assert!(report.contains("is waiting on a background job"), "the report does not say the worker is waiting on its job: {report}");
    assert!(!report.contains("finished"), "a worker still waiting on its job was reported as finished: {report}");
}

#[tokio::test]
async fn the_same_note_twice_is_sent_once() {
    let fixture = fixture().await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "verification", "triggers": {"cooldownSeconds": 0}})).await;
    let before = told(&fixture, "plain", 50).await.len();
    let scene = "scene:verify-same-build Patch applied; walk-pass lines: 0. Timing both builds now.";
    turn(&fixture, "plain", "m1", scene).await;
    runs(&fixture, "plain", "verification", 1, 5000).await;
    assert!(first_told(&fixture, "plain", before, NOTE, 3000).await.is_some(), "the note was not sent to the chat");
    turn(&fixture, "plain", "m2", scene).await;
    runs(&fixture, "plain", "verification", 2, 5000).await;
    let sent = told_after(&fixture, "plain", before, 800).await;
    let times = sent.iter().filter(|t| t.contains(NOTE)).count();
    assert_eq!(times, 1, "the same note was sent {times} times: {sent:?}");
}

#[tokio::test]
async fn the_orchestrators_own_note_is_sent_to_it_as_a_message() {
    let fixture = fixture().await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "verification", "triggers": {"cooldownSeconds": 0}})).await;
    let before = told(&fixture, "orch", 50).await.len();
    turn(&fixture, "orch", "m1", "scene:verify-same-build Patch applied; walk-pass lines: 0. Timing both builds now.").await;
    runs(&fixture, "orch", "verification", 1, 5000).await;
    let sent = first_told(&fixture, "orch", before, NOTE, 3000).await;
    assert!(sent.is_some(), "the orchestrator's own note was not sent to it; waiting: {:?}", notes(&fixture, "orch").await);
}

#[tokio::test]
async fn the_scribe_asks_only_the_chat_that_dropped_the_attempt() {
    let fixture = fixture().await;
    topic(&fixture, "uploads", "Upload time", "orch").await;
    let worker = worker_of_orch(&fixture, "Make the uploads faster.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "scribe"})).await;
    let (before_orch, before_worker) = (told(&fixture, "orch", 50).await.len(), told(&fixture, &worker, 50).await.len());
    turn(&fixture, &worker, "m1", "scene:scribe-unexplained Batching did nothing, dropping it.").await;
    watchers(&fixture, json!({"action": "run", "session": "orch", "watcher": "scribe"})).await;
    let asked = first_told(&fixture, &worker, before_worker, "why", 5000).await;
    assert!(asked.is_some(), "the worker was not asked why the attempt failed");
    let orchestrator = told_after(&fixture, "orch", before_orch, 1000).await;
    assert!(
        // The report quotes the worker's own words, scene name and all; what
        // the scribe sends names the entry.
        !orchestrator.iter().any(|t| t.contains("#1")),
        "the orchestrator was told of the attempt the worker was asked about: {orchestrator:?}"
    );
    assert_eq!(entries(&fixture, "uploads").await[0]["status"], "unexplained");
}

// --- The rest of the redesign (docs/designs/watchers-and-topics.md, steps 5-8) ----

/// Runs SQL on the app's database, as time passing would leave it.
async fn sql(fixture: &Fixture, statement: &'static str) {
    let connection = rusqlite::Connection::open(fixture._directory.path().join("workbench.db")).unwrap();
    connection.busy_timeout(Duration::from_secs(5)).unwrap();
    connection.execute_batch(statement).unwrap();
}

/// The verification guard on chat `id`, checking every stop.
async fn verification_on(fixture: &Fixture, id: &str) {
    watchers(fixture, json!({"action": "add", "session": id, "preset": "verification", "triggers": {"cooldownSeconds": 0}})).await;
}

/// The watcher `watcher` of chat `session` as the list shows it.
pub(super) async fn listed_watcher(fixture: &Fixture, session: &str, watcher: &str) -> Value {
    let answer = watchers(fixture, json!({"action": "list", "session": session})).await;
    answer["watchers"].as_array().into_iter().flatten()
        .find(|w| w["id"] == watcher).cloned()
        .unwrap_or_else(|| panic!("{watcher} is not listed on {session}: {answer}"))
}

/// The topics chat `id` is attached to.
async fn topics_of(fixture: &Fixture, id: &str) -> Vec<String> {
    let answer = ledger(fixture, json!({"action": "context", "session": id})).await;
    answer["topics"].as_array().into_iter().flatten()
        .filter_map(|t| t["slug"].as_str().map(str::to_string)).collect()
}

async fn worker_titled(fixture: &Fixture, title: &str, brief: &str) -> String {
    let (status, answer) = post(fixture, "/workers", json!({"action": "start", "session": "orch", "title": title, "text": brief})).await;
    assert_eq!(status, 200, "the worker was not started: {answer}");
    let worker = answer["workerId"].as_str().unwrap().to_string();
    told(fixture, &worker, 1000).await;
    worker
}

pub(super) const BUILD: &str = "scene:verify-same-build Patch applied; walk-pass lines: 0. Timing both builds now.";

// Stateless runs (§6)

#[tokio::test]
async fn a_watcher_run_is_one_model_call_and_starts_no_side_chat() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    turn(&fixture, "plain", "m1", BUILD).await;
    let found = runs(&fixture, "plain", "verification", 1, 5000).await;
    assert_eq!(found.len(), 1, "the guard did not check the stop");
    let started: Vec<Value> = fixture.seen.lock().unwrap().iter()
        .filter(|(k, f)| k == "SessionStart" && f["origin"] == "watcher").map(|(_, f)| f.clone()).collect();
    assert!(started.is_empty(), "a side chat was started for the run: {started:?}");
    assert_eq!(notes(&fixture, "plain").await.len(), 1, "the one model call's note is not waiting");
}

#[tokio::test]
async fn the_checks_of_two_chats_run_at_the_same_time() {
    let fixture = fixture().await;
    let first = worker_titled(&fixture, "tiles", "Time the walk pass.").await;
    let second = worker_titled(&fixture, "uploads", "Time the upload pass.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "verification", "triggers": {"cooldownSeconds": 0}})).await;
    let slow = "scene:slow-two-chats Patch applied; walk-pass lines: 0.";
    tokio::join!(turn(&fixture, &first, "a1", slow), turn(&fixture, &second, "b1", slow));
    let found = runs(&fixture, "orch", "verification", 2, 30000).await;
    assert_eq!(found.len(), 2, "the guard did not check both chats: {found:?}");
    // Run one after another, the first call ends before the second starts.
    let events = model_events("slow-two-chats", 1000, |e| e.len() >= 4).await;
    let starts_before_an_end = events.iter().take_while(|e| e.starts_with("start")).count();
    assert_eq!(starts_before_an_end, 2, "the checks of two chats ran one after another: {events:?}");
}

#[tokio::test]
async fn the_guards_checking_one_stop_read_the_same_ledger_then_the_same_activity_first() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let commit = head(&fixture);
    add(&fixture, "plain", "tiles", settled_attempt(&commit)).await;
    verification_on(&fixture, "plain").await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "performance", "triggers": {"cooldownSeconds": 0}})).await;
    turn(&fixture, "plain", "m1", BUILD).await;
    let checked = runs(&fixture, "plain", "verification", 1, 5000).await;
    let timed = runs(&fixture, "plain", "performance", 1, 5000).await;
    let (a, b) = (checked[0]["prompt"].as_str().unwrap_or(""), timed[0]["prompt"].as_str().unwrap_or(""));
    assert!(a.starts_with("Ledger"), "the guard's prompt does not start with the ledger:\n{a}");
    let shared = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let prefix: String = a.chars().take(shared).collect();
    let ledger_at = prefix.find("Cache the tile index in a HashMap");
    let activity_at = prefix.find("walk-pass lines: 0");
    assert!(
        matches!((ledger_at, activity_at), (Some(l), Some(s)) if l < s),
        "the guards' prompts do not share the ledger and then the activity: {shared} shared characters\n{a}\n----\n{b}"
    );
}

#[tokio::test]
async fn a_guard_reads_uncited_entries_by_title_and_the_entries_the_activity_cites_in_full() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let commit = head(&fixture);
    let cited = add(&fixture, "plain", "tiles", settled_attempt(&commit)).await;
    let mut other = settled_attempt(&commit);
    other["approach"] = json!("Prefetch the next tile row");
    other["explanation"] = json!("Prefetching evicted the hot index lines from L2, per perf stat cache-misses 3.1x");
    add(&fixture, "plain", "tiles", other).await;
    verification_on(&fixture, "plain").await;
    let text = format!("scene:verify-same-build Retrying #{} with a smaller key. Patch applied; walk-pass lines: 0.", cited["id"]);
    turn(&fixture, "plain", "m1", &text).await;
    let found = runs(&fixture, "plain", "verification", 1, 5000).await;
    let prompt = found[0]["prompt"].as_str().unwrap_or("");
    assert!(prompt.contains("hashing 64-byte keys"), "the entry the activity cites is not given in full: {prompt}");
    assert!(prompt.contains("Prefetch the next tile row"), "an uncited entry is missing from the ledger: {prompt}");
    assert!(!prompt.contains("evicted the hot index lines"), "an uncited entry is given in full: {prompt}");
}

#[tokio::test]
async fn a_watcher_that_fails_three_times_in_a_row_is_paused_and_says_why() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    for (n, message) in ["m1", "m2", "m3"].into_iter().enumerate() {
        turn(&fixture, "plain", message, &format!("scene:broken attempt {n}")).await;
        runs(&fixture, "plain", "verification", n + 1, 5000).await;
    }
    let watcher = listed_watcher(&fixture, "plain", "verification").await;
    assert_eq!(watcher["paused"], true, "the watcher was not paused after three failed runs: {watcher}");
    let why = watcher["pausedReason"].as_str().unwrap_or("").to_lowercase();
    assert!(why.contains("failed"), "the paused watcher does not say why: {watcher}");
}

#[tokio::test]
async fn a_failed_check_lets_the_report_go_and_says_so() {
    let fixture = fixture().await;
    let worker = worker_of_orch(&fixture, "Time the walk pass.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "verification"})).await;
    let before = told(&fixture, "orch", 50).await.len();
    turn(&fixture, &worker, "m1", "scene:broken Timed it.").await;
    let report = first_told(&fixture, "orch", before, "finished", 5000).await
        .unwrap_or_else(|| panic!("no report reached the orchestrator"));
    assert!(report.contains("Checks failed: verification"), "the report does not say its check failed: {report}");
}

#[tokio::test]
async fn watchers_keep_running_however_much_the_day_has_cost() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    // A `costly-` run costs $25, more than any daily cap used to allow.
    turn(&fixture, "plain", "m1", "scene:costly-verify-same-build Patch applied; walk-pass lines: 0.").await;
    runs(&fixture, "plain", "verification", 1, 5000).await;
    turn(&fixture, "plain", "m2", BUILD).await;
    let found = runs(&fixture, "plain", "verification", 2, 5000).await;
    assert_eq!(found.len(), 2, "no run started after a costly day: {found:?}");
}

#[tokio::test]
async fn the_watchers_route_has_no_budget() {
    let fixture = fixture().await;
    let answer = watchers(&fixture, json!({"action": "list", "session": "plain"})).await;
    assert!(answer.get("budget").is_none(), "the list still carries a budget: {answer}");
    let (status, refused) = post(&fixture, "/watchers", json!({"action": "budget", "session": "plain", "dollars": 1})).await;
    assert_ne!(status, 200, "the route still takes a budget: {refused}");
}

#[tokio::test]
async fn a_run_is_told_the_notes_it_raised_before_and_why_they_were_dismissed() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    turn(&fixture, "plain", "m1", BUILD).await;
    runs(&fixture, "plain", "verification", 1, 5000).await;
    let note = notes(&fixture, "plain").await[0]["id"].clone();
    let reason = "The patch did apply; that log line is from the build before it.";
    watchers(&fixture, json!({"action": "dismiss", "session": "plain", "note": note, "reason": reason})).await;
    turn(&fixture, "plain", "m2", "Timing again on the new build.").await;
    let found = runs(&fixture, "plain", "verification", 2, 5000).await;
    let prompt = found.iter().map(|r| r["prompt"].as_str().unwrap_or("")).find(|p| p.contains("Timing again")).unwrap_or("");
    assert!(prompt.contains(reason), "the run was not told why its note was dismissed: {prompt}");
}

#[tokio::test]
async fn a_run_is_told_the_facts_earlier_runs_on_the_chat_checked() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    turn(&fixture, "plain", "m1", "scene:verify-checked Timed the walk pass on the new build.").await;
    runs(&fixture, "plain", "verification", 1, 5000).await;
    turn(&fixture, "plain", "m2", "Moving on to the grass pass.").await;
    let found = runs(&fixture, "plain", "verification", 2, 5000).await;
    let prompt = found.iter().map(|r| r["prompt"].as_str().unwrap_or("")).find(|p| p.contains("grass pass")).unwrap_or("");
    assert!(
        prompt.contains("build 7f3a9c timed at 41.2 ms against baseline 44.0 ms"),
        "the run was not told what the earlier run on this chat checked: {prompt}"
    );
}

#[tokio::test]
async fn a_run_is_told_how_the_chat_answered_its_note() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    turn(&fixture, "plain", "m1", BUILD).await;
    runs(&fixture, "plain", "verification", 1, 5000).await;
    let sent = first_told(&fixture, "plain", 0, NOTE, 3000).await;
    assert!(sent.is_some(), "the note was not sent to the chat");
    let reply = "The zero is from the log of the build before the patch; the patched build changed 3 lines.";
    turn(&fixture, "plain", "m2", reply).await;
    runs(&fixture, "plain", "verification", 2, 5000).await;
    turn(&fixture, "plain", "m3", "Timing the grass pass next.").await;
    let found = runs(&fixture, "plain", "verification", 3, 5000).await;
    let prompt = found.iter().map(|r| r["prompt"].as_str().unwrap_or("")).find(|p| p.contains("grass pass")).unwrap_or("");
    assert!(prompt.contains(reply), "the run was not told how the chat answered its note: {prompt}");
}

// The Scribe (§4, §5)

#[tokio::test]
async fn the_scribe_does_not_run_when_a_chat_stops() {
    let fixture = fixture().await;
    topic(&fixture, "uploads", "Upload time", "plain").await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "scribe"})).await;
    turn(&fixture, "plain", "m1", "scene:scribe-unexplained Batching did nothing, dropping it.").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let found = runs(&fixture, "plain", "scribe", 1, 100).await;
    assert!(found.is_empty(), "the scribe ran at a stop: {found:?}");
}

#[tokio::test]
async fn one_scribe_run_reads_every_chat_in_the_tree_that_did_something_new() {
    let fixture = fixture().await;
    topic(&fixture, "uploads", "Upload time", "orch").await;
    let first = worker_titled(&fixture, "batching", "Try batching the uploads.").await;
    let second = worker_titled(&fixture, "compression", "Try compressing the uploads.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "scribe"})).await;
    turn(&fixture, &first, "a1", "Batches of 64 gave 41 s, the same as before.").await;
    turn(&fixture, &second, "b1", "zstd level 3 gave 40 s, about the same.").await;
    watchers(&fixture, json!({"action": "run", "session": "orch", "watcher": "scribe"})).await;
    let found = runs(&fixture, "orch", "scribe", 1, 5000).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let found = runs(&fixture, "orch", "scribe", found.len().max(1), 100).await;
    assert_eq!(found.len(), 1, "the scribe did not make one run: {found:?}");
    let prompt = found[0]["prompt"].as_str().unwrap_or("");
    assert!(prompt.contains("Batches of 64") && prompt.contains("zstd level 3"), "the scribe's run did not read both workers: {prompt}");
}

#[tokio::test]
async fn the_scribe_runs_when_a_chat_stops_for_good() {
    let fixture = fixture().await;
    topic(&fixture, "uploads", "Upload time", "orch").await;
    let worker = worker_of_orch(&fixture, "Try batching the uploads.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "scribe"})).await;
    turn(&fixture, &worker, "a1", "Batches of 64 gave 41 s, the same as before.").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let found = runs(&fixture, "orch", "scribe", 1, 100).await;
    assert!(found.is_empty(), "the scribe ran when the worker only finished a turn: {found:?}");
    goes(&fixture, &worker, &["stopped"]).await;
    let found = runs(&fixture, "orch", "scribe", 1, 5000).await;
    assert!(!found.is_empty(), "the scribe did not run when the worker stopped for good");
}

#[tokio::test]
async fn the_scribe_asks_one_question_for_two_attempts_of_one_chat_and_never_asks_twice() {
    let fixture = fixture().await;
    topic(&fixture, "uploads", "Upload time", "orch").await;
    let worker = worker_of_orch(&fixture, "Make the uploads faster.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "scribe"})).await;
    let before = told(&fixture, &worker, 50).await.len();
    turn(&fixture, &worker, "m1", "scene:scribe-two-unexplained Batching and zstd did nothing, dropping both.").await;
    watchers(&fixture, json!({"action": "run", "session": "orch", "watcher": "scribe"})).await;
    runs(&fixture, "orch", "scribe", 1, 5000).await;
    let asked: Vec<String> = told_after(&fixture, &worker, before, 1000).await.into_iter().filter(|t| t.contains("#1") || t.contains("#2")).collect();
    assert_eq!(asked.len(), 1, "the scribe asked {} times: {asked:?}", asked.len());
    assert!(asked[0].contains("#1") && asked[0].contains("#2"), "one question does not name both attempts: {asked:?}");
    watchers(&fixture, json!({"action": "run", "session": "orch", "watcher": "scribe"})).await;
    runs(&fixture, "orch", "scribe", 2, 5000).await;
    let again: Vec<String> = told_after(&fixture, &worker, before, 1000).await.into_iter().filter(|t| t.contains("#1") || t.contains("#2")).collect();
    assert_eq!(again.len(), 1, "the scribe asked about the same attempts again: {again:?}");
}

#[tokio::test]
async fn the_scribe_does_not_ask_about_an_attempt_still_under_way() {
    let fixture = fixture().await;
    topic(&fixture, "uploads", "Upload time", "orch").await;
    let worker = worker_of_orch(&fixture, "Make the uploads faster.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "scribe"})).await;
    let before = told(&fixture, &worker, 50).await.len();
    goes(&fixture, &worker, &["thinking"]).await;
    says(&fixture, &worker, "m1", "scene:scribe-unexplained Batching did nothing so far; still looking.").await;
    watchers(&fixture, json!({"action": "run", "session": "orch", "watcher": "scribe"})).await;
    runs(&fixture, "orch", "scribe", 1, 5000).await;
    let asked = told_after(&fixture, &worker, before, 1000).await;
    assert!(!asked.iter().any(|t| t.contains("#1")), "the scribe asked about an attempt still under way: {asked:?}");
    assert_eq!(entries(&fixture, "uploads").await.len(), 1, "the scribe did not record the attempt");
}

#[tokio::test]
async fn an_entry_the_scribe_doubts_is_marked_for_review_and_goes_with_the_next_report() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "orch").await;
    let worker = worker_of_orch(&fixture, "Benchmark the tile lookup.").await;
    add(&fixture, &worker, "tiles", settled_attempt(&head(&fixture))).await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "scribe"})).await;
    turn(&fixture, &worker, "m1", "scene:scribe-doubt The HashMap was slower, as recorded.").await;
    let (before_orch, before_worker) = (told(&fixture, "orch", 50).await.len(), told(&fixture, &worker, 50).await.len());
    watchers(&fixture, json!({"action": "run", "session": "orch", "watcher": "scribe"})).await;
    runs(&fixture, "orch", "scribe", 1, 5000).await;
    let entry = entries(&fixture, "tiles").await[0].clone();
    assert!(entry["needsReview"].as_str().is_some_and(|r| r.contains("before the change")), "the doubted entry was not marked for review: {entry}");
    let to_worker = told_after(&fixture, &worker, before_worker, 800).await;
    assert!(to_worker.is_empty(), "the scribe messaged the worker about its doubt: {to_worker:?}");
    turn(&fixture, &worker, "m2", "Tidied the bench script.").await;
    let report = first_told(&fixture, "orch", before_orch, "finished", 5000).await
        .unwrap_or_else(|| panic!("no report reached the orchestrator"));
    assert!(report.to_lowercase().contains("needs review"), "the next report does not carry the review flag: {report}");
}

#[tokio::test]
async fn reviewing_a_doubted_entry_clears_its_needs_review_mark() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "orch").await;
    let worker = worker_of_orch(&fixture, "Benchmark the tile lookup.").await;
    let entry = add(&fixture, &worker, "tiles", settled_attempt(&head(&fixture))).await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "scribe"})).await;
    turn(&fixture, &worker, "m1", "scene:scribe-doubt The HashMap was slower, as recorded.").await;
    watchers(&fixture, json!({"action": "run", "session": "orch", "watcher": "scribe"})).await;
    runs(&fixture, "orch", "scribe", 1, 5000).await;
    assert!(entries(&fixture, "tiles").await[0]["needsReview"].is_string(), "the doubted entry was not marked for review");
    ledger(&fixture, json!({"action": "explain", "session": "orch", "topic": "tiles", "entry": entry["id"],
        "explanation": "Rerun on the build with the change: still slower", "evidence": "cargo bench tile_lookup at HEAD: median 9.0 ms"})).await;
    let now = entries(&fixture, "tiles").await[0].clone();
    assert!(now.get("needsReview").is_none(), "an explained entry still needs review: {now}");
}

// Notes: dismissals and outcomes (§5, §7)

#[tokio::test]
async fn a_dismissed_note_is_not_raised_again_unless_the_evidence_is_new() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    turn(&fixture, "plain", "m1", BUILD).await;
    runs(&fixture, "plain", "verification", 1, 5000).await;
    let note = notes(&fixture, "plain").await[0]["id"].clone();
    watchers(&fixture, json!({"action": "dismiss", "session": "plain", "note": note, "reason": "The patch applied."})).await;
    assert_eq!(notes(&fixture, "plain").await[0]["outcome"], "dismissed", "the note was not kept as dismissed");
    turn(&fixture, "plain", "m2", BUILD).await;
    runs(&fixture, "plain", "verification", 2, 5000).await;
    assert_eq!(notes(&fixture, "plain").await.len(), 1, "a dismissed note was raised again");
    turn(&fixture, "plain", "m3", "scene:verify-same-build-new Patch applied; walk-pass lines: 3.").await;
    runs(&fixture, "plain", "verification", 3, 5000).await;
    assert_eq!(notes(&fixture, "plain").await.len(), 2, "a note with new evidence was not raised");
}

/// Chat `id` has a running agent and is in the middle of a turn, running a tool.
async fn running_tool(fixture: &Fixture, id: &str) {
    let (status, answer) = post(fixture, "/command", json!({"type": "session.resume", "sessionId": id})).await;
    assert_eq!(status, 200, "{id} could not be woken: {answer}");
    goes(fixture, id, &["running_tool"]).await;
}

#[tokio::test]
async fn a_watchers_note_for_a_chat_mid_turn_goes_in_after_its_tool_call() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    running_tool(&fixture, "plain").await;
    says(&fixture, "plain", "m1", BUILD).await;
    watchers(&fixture, json!({"action": "run", "session": "plain", "watcher": "verification"})).await;
    runs(&fixture, "plain", "verification", 1, 5000).await;
    let mut steered = false;
    for _ in 0..60 {
        steered = fixture.seen.lock().unwrap().iter().any(|(k, f)| {
            k == "PromptSend" && f["sessionId"] == "plain" && f["text"].as_str().is_some_and(|t| t.contains(NOTE))
        });
        if steered {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(steered, "the note did not go into the running turn: waiting {:?}", notes(&fixture, "plain").await);
    let interrupted = fixture.seen.lock().unwrap().iter().any(|(k, f)| k == "SessionInterrupt" && f["sessionId"] == "plain");
    assert!(!interrupted, "a note that is not urgent interrupted the turn");
    assert!(notes(&fixture, "plain").await.iter().all(|n| !n["sentAt"].is_null()), "a note was kept but not sent");
}

#[tokio::test]
async fn an_urgent_concern_interrupts_the_chats_turn() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    running_tool(&fixture, "plain").await;
    says(&fixture, "plain", "m1", "scene:verify-urgent-broken-build Patch failed; starting the 40-minute benchmark on the old binary.").await;
    watchers(&fixture, json!({"action": "run", "session": "plain", "watcher": "verification"})).await;
    runs(&fixture, "plain", "verification", 1, 5000).await;
    let mut interrupted = false;
    for _ in 0..60 {
        interrupted = fixture.seen.lock().unwrap().iter().any(|(k, f)| k == "SessionInterrupt" && f["sessionId"] == "plain");
        if interrupted {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(interrupted, "an urgent concern did not interrupt the turn");
}

#[tokio::test]
async fn a_note_the_orchestrator_acts_on_is_marked_acted() {
    let fixture = fixture().await;
    let worker = worker_of_orch(&fixture, "Time the walk pass.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "verification"})).await;
    let before = told(&fixture, "orch", 50).await.len();
    turn(&fixture, &worker, "m1", BUILD).await;
    first_told(&fixture, "orch", before, NOTE, 5000).await.unwrap_or_else(|| panic!("the note never reached the orchestrator"));
    turn(&fixture, "orch", "o1", "scene:outcome-acted The patch did not apply; re-run the timing on a build that has it.").await;
    let mut outcome = Value::Null;
    for _ in 0..50 {
        outcome = notes(&fixture, "orch").await.into_iter().find(|n| n.to_string().contains(NOTE)).map(|n| n["outcome"].clone()).unwrap_or_default();
        if outcome == "acted" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(outcome, "acted", "the note was not marked acted");
}

#[tokio::test]
async fn a_note_nobody_answers_for_a_day_expires() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    turn(&fixture, "plain", "m1", BUILD).await;
    runs(&fixture, "plain", "verification", 1, 5000).await;
    user_sends(&fixture, "plain", "Go on with the timing.").await;
    sql(&fixture, "UPDATE watcher_note SET at = '2026-01-01T00:00:00.000Z', sent_at = '2026-01-01T00:00:00.000Z'").await;
    let found = notes(&fixture, "plain").await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["outcome"], "expired", "a note nobody answered for a day did not expire: {found:?}");
}

#[tokio::test]
async fn the_watcher_list_shows_a_weeks_stats_and_marks_a_rarely_useful_watcher() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    for (n, scene) in ["scene:verify-same-build a", "scene:verify-same-build-new b"].into_iter().enumerate() {
        turn(&fixture, "plain", &format!("m{n}"), scene).await;
        runs(&fixture, "plain", "verification", n + 1, 5000).await;
    }
    for note in notes(&fixture, "plain").await {
        watchers(&fixture, json!({"action": "dismiss", "session": "plain", "note": note["id"], "reason": "Wrong."})).await;
    }
    let watcher = listed_watcher(&fixture, "plain", "verification").await;
    let stats = &watcher["stats"];
    assert_eq!(stats["runs"], 2, "the watcher list has no week's stats: {watcher}");
    assert_eq!(stats["notes"], 2, "{watcher}");
    assert_eq!(stats["acted"], 0, "{watcher}");
    assert!(stats["cost"].as_f64().unwrap_or(0.0) > 0.0, "the week's cost is missing: {watcher}");
    assert_eq!(watcher["rarelyUseful"], true, "a watcher whose notes are never acted on is not marked: {watcher}");
}

#[tokio::test]
async fn one_dismissed_note_does_not_mark_a_watcher_rarely_useful() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    turn(&fixture, "plain", "m0", "scene:verify-same-build a").await;
    runs(&fixture, "plain", "verification", 1, 5000).await;
    for note in notes(&fixture, "plain").await {
        watchers(&fixture, json!({"action": "dismiss", "session": "plain", "note": note["id"], "reason": "Wrong."})).await;
    }
    let watcher = listed_watcher(&fixture, "plain", "verification").await;
    assert_eq!(watcher["stats"]["notes"], 1, "{watcher}");
    assert_eq!(watcher["rarelyUseful"], false, "one dismissed note marked the watcher rarely useful: {watcher}");
}

// Presets: a kind, not events (§3, §8)

#[tokio::test]
async fn each_built_in_preset_has_a_kind_and_no_events() {
    let fixture = fixture().await;
    let answer = watchers(&fixture, json!({"action": "presets", "session": "plain"})).await;
    for preset in answer["presets"].as_array().unwrap() {
        let id = preset["id"].as_str().unwrap();
        let kind = if id == "scribe" { "scribe" } else { "guard" };
        assert_eq!(preset["kind"], kind, "preset {id} has no kind: {preset}");
        let triggers = &preset["triggers"];
        for gone in ["events", "intervalSeconds", "toolCalls"] {
            assert!(triggers.get(gone).is_none(), "preset {id} still has {gone}: {preset}");
        }
    }
}

#[tokio::test]
async fn a_saved_preset_is_marked_edited_and_an_untouched_built_in_is_not() {
    let fixture = fixture().await;
    let answer = watchers(&fixture, json!({"action": "presets", "session": "plain"})).await;
    let mut verification = answer["presets"].as_array().unwrap().iter().find(|p| p["id"] == "verification").unwrap().clone();
    assert_ne!(verification["edited"], true, "an untouched built-in is marked edited: {verification}");
    verification["prompt"] = json!("You are the verification guard. Check only the timing claims.");
    watchers(&fixture, json!({"action": "preset.save", "session": "plain", "scope": "project", "preset": verification})).await;
    let answer = watchers(&fixture, json!({"action": "presets", "session": "plain"})).await;
    let saved = answer["presets"].as_array().unwrap().iter().find(|p| p["id"] == "verification").unwrap().clone();
    assert_eq!(saved["edited"], true, "a saved preset is not marked edited: {saved}");
}

#[tokio::test]
async fn a_custom_guard_preset_checks_at_stops() {
    let fixture = fixture().await;
    let mine = json!({"id": "timing", "name": "Timing guard", "kind": "guard",
        "prompt": "You are the timing guard. Raise a concern when a timing compares a build against itself.",
        "returns": ["concerns"], "triggers": {"cooldownSeconds": 0}});
    watchers(&fixture, json!({"action": "preset.save", "session": "plain", "scope": "project", "preset": mine})).await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "timing"})).await;
    turn(&fixture, "plain", "m1", BUILD).await;
    let found = runs(&fixture, "plain", "timing", 1, 5000).await;
    assert!(!found.is_empty(), "the custom guard did not check the stop");
}

// Topics (§9)

#[tokio::test]
async fn a_chat_is_attached_to_a_picked_topic_before_its_first_turn() {
    let fixture = fixture().await;
    ledger(&fixture, json!({"action": "topic.create", "session": "other", "slug": "tiles", "name": "Tile lookup speed", "summary": "How fast a tile is found"})).await;
    let sent = user_sends(&fixture, "plain", "scene:pick-tiles Make the tile lookup faster.").await;
    assert_eq!(topics_of(&fixture, "plain").await, vec!["tiles".to_string()], "the chat was not attached to the picked topic");
    assert!(sent.contains("tiles"), "the chat was not attached to a topic before its first turn: {sent}");
}

#[tokio::test]
async fn the_picker_makes_a_new_topic_when_none_fits() {
    let fixture = fixture().await;
    user_sends(&fixture, "plain", "scene:pick-new Speed up the shader compiles.").await;
    assert_eq!(topics_of(&fixture, "plain").await, vec!["shaders".to_string()], "the picker's new topic was not made and attached");
}

#[tokio::test]
async fn a_chat_gets_a_topic_even_when_the_picker_fails() {
    let fixture = fixture().await;
    user_sends(&fixture, "plain", "scene:broken Speed up the shader compiles.").await;
    assert!(!topics_of(&fixture, "plain").await.is_empty(), "the chat started its first turn with no topic");
}

#[tokio::test]
async fn detaching_a_chats_last_topic_is_refused() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let error = refused(&fixture, json!({"action": "detach", "session": "plain", "topic": "tiles"})).await;
    assert!(error.contains("attach"), "the refusal does not say to attach another first: {error}");
    assert_eq!(topics_of(&fixture, "plain").await, vec!["tiles".to_string()]);
}

#[tokio::test]
async fn a_worker_keeps_a_copy_of_its_orchestrators_topics() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "orch").await;
    let worker = worker_of_orch(&fixture, "Benchmark the tile lookup.").await;
    assert!(topics_of(&fixture, &worker).await.contains(&"tiles".to_string()), "the worker did not start with its orchestrator's topics");
    topic(&fixture, "uploads", "Upload time", "orch").await;
    let now = topics_of(&fixture, &worker).await;
    assert!(!now.contains(&"uploads".to_string()), "a topic the orchestrator attached later reached the worker mid-work: {now:?}");
    ledger(&fixture, json!({"action": "detach", "session": "orch", "topic": "tiles"})).await;
    assert!(topics_of(&fixture, &worker).await.contains(&"tiles".to_string()), "the worker lost a topic its orchestrator detached");
}

#[tokio::test]
async fn a_terminal_chat_gets_no_topic() {
    let fixture = fixture().await;
    fixture.state.database().create_session(chat("shell", &fixture.folder, json!({"origin": "terminal"}))).await.unwrap();
    user_sends(&fixture, "shell", "ls").await;
    assert!(topics_of(&fixture, "shell").await.is_empty(), "a terminal chat was given a topic");
}

#[tokio::test]
async fn a_topic_close_to_an_existing_one_is_refused_and_named() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let error = refused(&fixture, json!({"action": "topic.create", "session": "plain", "slug": "tile-lookup", "name": "Tile lookup", "summary": "Tile lookup"})).await;
    assert!(error.contains("tiles"), "the refusal does not name the existing topic: {error}");
}

#[tokio::test]
async fn a_chat_left_with_no_topic_gets_one_again_before_its_next_turn() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    // The user deleted the chat's only topic in the project's ledger.
    sql(&fixture, "DELETE FROM ledger_attach WHERE session = 'plain'").await;
    user_sends(&fixture, "plain", "scene:pick-new Speed up the shader compiles.").await;
    assert!(!topics_of(&fixture, "plain").await.is_empty(), "a chat whose topic was deleted started a turn with no topic");
}

#[tokio::test]
async fn an_unused_topic_is_removed_after_two_weeks_and_one_with_entries_stays() {
    let fixture = fixture().await;
    ledger(&fixture, json!({"action": "topic.create", "session": "other", "slug": "unused", "name": "Unused area", "summary": "Nothing here"})).await;
    topic(&fixture, "kept", "Kept area", "plain").await;
    add(&fixture, "plain", "kept", settled_attempt(&head(&fixture))).await;
    sql(&fixture, "UPDATE ledger_topic SET created_at = '2026-01-01T00:00:00.000Z'; DELETE FROM ledger_attach;").await;
    let answer = ledger(&fixture, json!({"action": "topic.list", "session": "other"})).await;
    let slugs: Vec<&str> = answer["topics"].as_array().into_iter().flatten().filter_map(|t| t["slug"].as_str()).collect();
    assert!(!slugs.contains(&"unused"), "a topic unused for two weeks was not removed: {slugs:?}");
    assert!(slugs.contains(&"kept"), "a topic with entries was removed: {slugs:?}");
}

#[tokio::test]
async fn an_entry_keeps_the_folder_it_was_made_in_and_is_unverifiable_once_that_is_gone() {
    let fixture = fixture().await;
    let worktree = fixture._directory.path().join("worktree");
    git(&fixture.folder, &["worktree", "add", "-q", "-b", "side", worktree.to_str().unwrap()]);
    std::fs::write(worktree.join("src/tiles.rs"), "fn lookup() { /* faster */ }\n").unwrap();
    git(&worktree, &["commit", "-q", "-am", "faster"]);
    let commit = git(&worktree, &["rev-parse", "HEAD"]);
    let mut row = chat("side", &fixture.folder, json!({}));
    row.cwd = worktree.display().to_string();
    fixture.state.database().create_session(row).await.unwrap();
    topic(&fixture, "tiles", "Tile lookup speed", "side").await;
    let entry = add(&fixture, "side", "tiles", settled_attempt(&commit)).await;
    assert_eq!(entry["folder"], worktree.display().to_string(), "the entry does not keep its folder: {entry}");
    assert_eq!(entry["status"], "settled", "an entry was not judged in its own folder: {entry}");
    git(&fixture.folder, &["worktree", "remove", "--force", worktree.to_str().unwrap()]);
    let now = entries(&fixture, "tiles").await[0].clone();
    assert_eq!(now["status"], "unverifiable", "an entry whose folder is gone is not unverifiable: {now}");
}

#[tokio::test]
async fn the_scribe_files_each_entry_under_a_topic_of_the_chat_and_refuses_others() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    topic(&fixture, "uploads", "Upload time", "plain").await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "scribe"})).await;
    turn(&fixture, "plain", "m1", "scene:scribe-two-topics HTTP/3 is out, and so is a Go rewrite.").await;
    watchers(&fixture, json!({"action": "run", "session": "plain", "watcher": "scribe"})).await;
    let found = runs(&fixture, "plain", "scribe", 1, 5000).await;
    let uploads = entries(&fixture, "uploads").await;
    assert_eq!(uploads.len(), 1, "the entry was not filed under the topic the scribe gave: {uploads:?}");
    assert!(entries(&fixture, "tiles").await.is_empty(), "an entry was filed under a topic the scribe did not give");
    assert!(found[0].to_string().contains("elsewhere"), "the run does not say it refused an entry outside the chat's topics: {}", found[0]);
}

/// Measured, not asserted: the size of a guard's prompt over a ledger of 30
/// discarded attempts, printed as `prompt_chars=N` for the task benchmark.
#[tokio::test]
async fn bench_guard_prompt_size_over_a_thirty_entry_ledger() {
    let fixture = fixture().await;
    topic(&fixture, "tiles", "Tile lookup speed", "plain").await;
    let commit = head(&fixture);
    for n in 0..30 {
        let mut entry = settled_attempt(&commit);
        entry["approach"] = json!(format!("Attempt {n}: cache the tile index in layout {n}"));
        add(&fixture, "plain", "tiles", entry).await;
    }
    verification_on(&fixture, "plain").await;
    turn(&fixture, "plain", "m1", BUILD).await;
    let found = runs(&fixture, "plain", "verification", 1, 5000).await;
    let prompt = found[0]["prompt"].as_str().unwrap_or("");
    assert!(!prompt.is_empty(), "the guard was not prompted");
    println!("prompt_chars={}", prompt.chars().count());
}

#[tokio::test]
async fn a_guard_is_told_the_notes_the_other_guards_raised_on_the_chat() {
    let fixture = fixture().await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "performance"})).await;
    goes(&fixture, "plain", &["thinking"]).await;
    says(&fixture, "plain", "m1", "scene:perf-grass The grass system is in; running the frame profile.").await;
    event(&fixture, json!({"type": "tool.started", "sessionId": "plain", "seq": 0, "at": "2026-12-01T00:00:03.000Z",
        "toolCallId": "t1", "name": "Bash", "input": {"command": "cargo run --release -- --profile"}, "title": "Profile a frame", "parentToolCallId": null})).await;
    event(&fixture, json!({"type": "tool.completed", "sessionId": "plain", "seq": 0, "at": "2026-12-01T00:00:04.000Z",
        "toolCallId": "t1", "ok": true, "output": "frame: 66.8 ms\nterrain: 9.1 ms\ngrass pass: 50.2 ms"})).await;
    says(&fixture, "plain", "m2", "Grass renders correctly. Moving on to wind.").await;
    goes(&fixture, "plain", &["idle"]).await;
    runs(&fixture, "plain", "performance", 1, 5000).await;
    verification_on(&fixture, "plain").await;
    turn(&fixture, "plain", "m3", BUILD).await;
    let found = runs(&fixture, "plain", "verification", 1, 5000).await;
    let prompt = found[0]["prompt"].as_str().unwrap_or("");
    assert!(
        prompt.contains("Grass is one part of the scene"),
        "the verification guard was not told the performance guard's note on this chat: {prompt}"
    );
}

#[tokio::test]
async fn a_watcher_whose_account_cannot_run_it_is_not_paused_and_runs_again_once_it_can() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    for (n, message) in ["m1", "m2", "m3", "m4"].into_iter().enumerate() {
        turn(&fixture, "plain", message, &format!("scene:signed-out-run attempt {n}")).await;
        runs(&fixture, "plain", "verification", n + 1, 5000).await;
    }
    let watcher = listed_watcher(&fixture, "plain", "verification").await;
    assert_eq!(watcher["paused"], false, "a signed-out account paused the watcher: {watcher}");
    let why = watcher["unavailable"].as_str().unwrap_or("");
    assert!(why.contains("OAuth session expired"), "the watcher does not say why it cannot run: {watcher}");
    turn(&fixture, "plain", "m5", BUILD).await;
    let found = runs(&fixture, "plain", "verification", 5, 5000).await;
    assert_eq!(found.len(), 5, "the watcher did not run again once the account worked: {found:?}");
    let watcher = listed_watcher(&fixture, "plain", "verification").await;
    assert!(watcher["unavailable"].is_null(), "the watcher still says it cannot run: {watcher}");
}

#[tokio::test]
async fn a_watcher_paused_by_a_sign_in_failure_runs_again_after_a_restart() {
    let fixture = fixture().await;
    verification_on(&fixture, "plain").await;
    watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "performance", "triggers": {"cooldownSeconds": 0}})).await;
    sql(&fixture, "UPDATE watcher SET paused = 1, config = json_set(config, '$.pausedReason', 'Paused after 3 failed runs in a row: Failed to authenticate: OAuth session expired and could not be refreshed') WHERE id = 'verification';
                   UPDATE watcher SET paused = 1, config = json_set(config, '$.pausedReason', 'Paused after 3 failed runs in a row: the watcher''s reply was not JSON') WHERE id = 'performance';").await;
    drop(ChatDb::open(&fixture._directory.path().join("workbench.db")).unwrap());
    let signed_out = listed_watcher(&fixture, "plain", "verification").await;
    assert_eq!(signed_out["paused"], false, "a watcher paused by a sign-in failure stayed paused: {signed_out}");
    assert!(signed_out["pausedReason"].is_null(), "the old pause reason is still shown: {signed_out}");
    let broken = listed_watcher(&fixture, "plain", "performance").await;
    assert_eq!(broken["paused"], true, "a watcher paused for its own failures was resumed: {broken}");
}

/// The note outcome of `NOTE` on the orchestrator, once it is `acted` or
/// five seconds have passed.
async fn outcome_of_note(fixture: &Fixture) -> Value {
    let mut outcome = Value::Null;
    for _ in 0..50 {
        outcome = notes(fixture, "orch").await.into_iter().find(|n| n.to_string().contains(NOTE)).map(|n| n["outcome"].clone()).unwrap_or_default();
        if outcome == "acted" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    outcome
}

#[tokio::test]
async fn a_note_acted_on_with_a_tool_call_is_marked_acted() {
    let fixture = fixture().await;
    let worker = worker_of_orch(&fixture, "Time the walk pass.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "verification"})).await;
    let before = told(&fixture, "orch", 50).await.len();
    turn(&fixture, &worker, "m1", BUILD).await;
    first_told(&fixture, "orch", before, NOTE, 5000).await.unwrap_or_else(|| panic!("the note never reached the orchestrator"));
    goes(&fixture, "orch", &["thinking"]).await;
    event(&fixture, json!({"type": "tool.started", "sessionId": "orch", "seq": 0, "at": "2026-12-01T00:00:03.000Z",
        "toolCallId": "t1", "name": "Bash", "title": "Message the worker", "parentToolCallId": null,
        "input": {"command": format!("atelier tool chat send {worker} --text 'scene:outcome-acted Re-run the timing on a build that has the patch.'")}})).await;
    event(&fixture, json!({"type": "tool.completed", "sessionId": "orch", "seq": 0, "at": "2026-12-01T00:00:04.000Z",
        "toolCallId": "t1", "ok": true, "output": "Sent."})).await;
    says(&fixture, "orch", "o1", "Sent it back to the worker.").await;
    goes(&fixture, "orch", &["idle"]).await;
    assert_eq!(outcome_of_note(&fixture).await, "acted", "a note acted on with a tool call was not marked acted");
}

#[tokio::test]
async fn the_outcome_judges_call_counts_in_the_watchers_cost() {
    let fixture = fixture().await;
    let worker = worker_of_orch(&fixture, "Time the walk pass.").await;
    watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "verification"})).await;
    let before = told(&fixture, "orch", 50).await.len();
    turn(&fixture, &worker, "m1", BUILD).await;
    first_told(&fixture, "orch", before, NOTE, 5000).await.unwrap_or_else(|| panic!("the note never reached the orchestrator"));
    turn(&fixture, "orch", "o1", "scene:outcome-acted The patch did not apply; re-run the timing on a build that has it.").await;
    assert_eq!(outcome_of_note(&fixture).await, "acted", "the note was not marked acted");
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        let ran = watchers(&fixture, json!({"action": "runs", "session": "orch", "watcher": "verification"})).await;
        let runs_cost: f64 = ran["runs"].as_array().into_iter().flatten().map(|r| r["cost"].as_f64().unwrap_or(0.0)).sum();
        let listed = listed_watcher(&fixture, "orch", "verification").await;
        let cost = listed["stats"]["cost"].as_f64().unwrap_or(0.0);
        if (cost - (runs_cost + 0.01)).abs() < 0.001 {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "the judge's call is not in the watcher's cost: listed {cost}, runs {runs_cost}: {listed}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

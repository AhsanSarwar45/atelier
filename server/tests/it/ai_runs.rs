//! Short AI runs (docs/designs/sift.md, "AI run service"): one service for
//! every prompt Atelier sends to Claude or Codex without a chat.
//!
//! Only the provider's program is faked, by `tests/fixtures/ai-run`: it logs
//! what each call was given and answers as the prompt's `scene:run-DO-NAME`
//! says. `today` pins what the callers did before the service; the other
//! modules are what the service adds.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use atelier::ai_run::{self, FailureKind, Failure, Image, Record, Reply, Request, Tokens, Tools};
use atelier::db::Database;
use atelier::workbench::usage_stop;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::task::JoinHandle;

use super::ledger::{self, calls_folder, fake_model, fixture, post, runs, turn, watchers, Fixture};

const PROVIDERS: [&str; 2] = ["claude", "codex"];

fn stand_ins() {
    fake_model();
    let codex = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ai-run/codex");
    atelier::routes::set_tool_override("codex", Some(codex));
}

/// `name`, never given twice, also not by an earlier run of the tests.
fn unique(name: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
    format!("{name}-{now:x}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// A scene that makes the provider do `what`.
fn scene(what: &str) -> String {
    unique(&format!("run-{what}"))
}

fn database() -> Arc<Database> {
    Arc::new(Database::new_in_memory().unwrap())
}

/// A new account of `provider`. One there is no adapter for has none to add.
fn account(provider: &str) -> String {
    let name = unique("account");
    if PROVIDERS.contains(&provider) { ledger::added_account(provider, &name) } else { name }
}

/// A request to `provider`, on an account no other test uses.
fn request(provider: &str, scene: &str) -> Request {
    stand_ins();
    Request {
        provider: Some(provider.into()),
        profile: Some(account(provider)),
        time_limit: Duration::from_secs(20),
        ..Request::new("test", format!("scene:{scene} Rate this video."))
    }
}

fn rating() -> Value {
    json!({
        "type": "object", "additionalProperties": false, "required": ["score", "why"],
        "properties": {"score": {"type": "integer", "minimum": 0, "maximum": 100}, "why": {"type": "string"}},
    })
}

async fn answered(db: &Arc<Database>, request: Request) -> Reply {
    ai_run::run(Some(db.clone()), request).await.unwrap_or_else(|failure| panic!("the run failed: {failure:?}"))
}

async fn failed(db: &Arc<Database>, request: Request) -> Failure {
    match ai_run::run(Some(db.clone()), request).await {
        Err(failure) => failure,
        Ok(reply) => panic!("the run answered: {reply:?}"),
    }
}

fn logged(scene: &str, kind: &str) -> Vec<Value> {
    std::fs::read_to_string(calls_folder().join(format!("{scene}.{kind}"))).unwrap_or_default()
        .lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

/// What the provider was given in each call of `scene`.
fn calls(scene: &str) -> Vec<Value> {
    logged(scene, "runs")
}

/// The one call of `scene`.
fn call(scene: &str) -> Value {
    let found = calls(scene);
    assert_eq!(found.len(), 1, "{scene} was not one call: {found:?}");
    found[0].clone()
}

/// `what` once it is there, or `None` after `most`.
async fn until<T>(most: Duration, what: impl Fn() -> Option<T>) -> Option<T> {
    let started = Instant::now();
    loop {
        if let Some(found) = what() {
            return Some(found);
        }
        if started.elapsed() > most {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

type Running = JoinHandle<Result<Reply, Failure>>;

fn start(db: &Arc<Database>, request: Request) -> Running {
    tokio::spawn(ai_run::run(Some(db.clone()), request))
}

/// The call of `scene` that `run` makes, once its provider started.
async fn started(run: &mut Running, scene: &str) -> Value {
    match until(Duration::from_secs(10), || calls(scene).pop()).await {
        Some(call) => call,
        None if run.is_finished() => panic!("the provider never started: {:?}", run.await),
        None => panic!("the provider never started"),
    }
}

/// The processes of `call` that still run.
fn alive(call: &Value) -> Vec<String> {
    let mut found = Vec::new();
    for name in ["pid", "child"] {
        let Some(pid) = call[name].as_i64() else { continue };
        let state = std::process::Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().unwrap();
        let state = String::from_utf8_lossy(&state.stdout).trim().to_string();
        // One that ended and that its parent has not read yet is a zombie.
        if !state.is_empty() && !state.starts_with('Z') {
            found.push(format!("{name} {pid}"));
        }
    }
    found
}

/// Every process of `call` ends within a second from now.
async fn ends_within_a_second(call: &Value) {
    let asked = Instant::now();
    until(Duration::from_secs(3), || alive(call).is_empty().then_some(())).await;
    let took = asked.elapsed();
    let left = alive(call);
    assert!(left.is_empty(), "still running after {took:?}: {left:?}");
    assert!(took < Duration::from_secs(1), "it took {took:?} to end");
}

/// The records of `db`, newest first, once there are `least` that ended.
async fn records(db: &Arc<Database>, least: usize) -> Vec<Record> {
    let ended = || {
        let found = ai_run::records(db, 100).unwrap();
        (found.iter().filter(|record| record.outcome != "running").count() >= least).then_some(found)
    };
    until(Duration::from_secs(3), ended).await.unwrap_or_else(|| ai_run::records(db, 100).unwrap())
}

/// The one record of `db`.
async fn record(db: &Arc<Database>) -> Record {
    let found = records(db, 1).await;
    assert_eq!(found.len(), 1, "not one run is recorded: {found:?}");
    found[0].clone()
}

// --- What the callers did before the service ----------------------------------

mod today {
    use super::*;

    use axum::{body::Body, routing::post as route, Extension, Router};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    /// A repository with `scene` in its staged change.
    fn staged(scene: &str) -> tempfile::TempDir {
        let root = super::super::gaps::repository();
        super::super::gaps::commit(root.path(), "notes.txt", "first\n");
        std::fs::write(root.path().join("notes.txt"), format!("first\nscene:{scene}\n")).unwrap();
        super::super::gaps::git(root.path(), &["add", "-A"]);
        root
    }

    pub(super) fn choose(db: &Database, provider: &str, profile: &str) {
        for (key, value) in [("provider", provider), ("profile", profile), ("model", "a-model"), ("effort", "low")] {
            db.set_setting(&format!("workbench.commit-message.{key}"), Some(value)).unwrap();
        }
    }

    async fn write_message(db: &Arc<Database>, folder: &Path) -> (u16, Value) {
        let app = Router::new()
            .route("/git/commit-message", route(atelier::routes::commit_message::generate))
            .layer(Extension(db.clone()));
        let request = axum::http::Request::post("/git/commit-message")
            .header("content-type", "application/json")
            .body(Body::from(json!({"path": folder}).to_string()))
            .unwrap();
        let answer = app.oneshot(request).await.unwrap();
        let status = answer.status().as_u16();
        let bytes = answer.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    /// Ask for the message of a staged change that makes the provider do `what`.
    pub(super) async fn message(db: &Arc<Database>, provider: &str, what: &str) -> (u16, Value, String, String) {
        stand_ins();
        let (scene, account) = (scene(what), account(provider));
        choose(db, provider, &account);
        let (status, answer) = write_message(db, staged(&scene).path()).await;
        (status, answer, scene, account)
    }

    #[tokio::test]
    async fn a_commit_message_is_written_on_the_chosen_account_and_model() {
        for provider in PROVIDERS {
            let (status, answer, scene, account) = message(&database(), provider, "fence").await;
            assert_eq!((status, &answer), (200, &json!({"message": "Fix the thing\n\nBody."})), "{provider}");
            let call = call(&scene);
            assert_eq!(call["kind"], provider);
            assert_eq!((&call["model"], &call["effort"]), (&json!("a-model"), &json!("low")), "{provider}");
            assert!(call["account"].as_str().unwrap().ends_with(&account), "{provider} ran on {}", call["account"]);
            assert!(call["text"].as_str().unwrap().contains("Write a Git commit message"), "{call}");
            assert!(!call["argv"].to_string().contains("Write a Git commit message"), "the prompt is an argument: {call}");
            assert_eq!((&call["tools"], &call["servers"], &call["saved"]), (&json!([]), &json!([]), &json!(false)), "{provider}");
            if provider == "codex" {
                assert_eq!(call["sandbox"], "read-only");
            }
        }
    }

    #[tokio::test]
    async fn a_commit_message_that_fails_says_why() {
        for (provider, what, status, said) in [
            ("claude", "limit", 502, "You've hit your session limit · resets 9pm (Asia/Karachi)"),
            ("codex", "limit", 502, "You’ve hit your usage limit."),
            ("claude", "signedout", 502, "Failed to authenticate: OAuth session expired"),
            ("claude", "empty", 502, "claude returned an empty message."),
            ("codex", "empty", 502, "codex returned an empty message."),
            ("gemini", "answer", 422, "Commit messages are generated with Claude, Codex, Antigravity or DeepSeek. Choose one in Settings."),
        ] {
            let (got, answer, ..) = message(&database(), provider, what).await;
            assert_eq!(got, status, "{provider} {what}: {answer}");
            assert!(answer["error"].as_str().unwrap_or_default().contains(said), "{provider} {what}: {answer}");
        }
        let nothing = super::super::gaps::repository();
        super::super::gaps::commit(nothing.path(), "notes.txt", "first\n");
        assert_eq!(write_message(&database(), nothing.path()).await, (409, json!({"error": "Stage changes first."})));
    }

    #[tokio::test]
    async fn a_commit_message_on_a_stopped_account_starts_nothing() {
        stand_ins();
        let (fixture, db) = (fixture().await, database());
        let (scene, account) = (scene("answer"), account("claude"));
        choose(&db, "claude", &account);
        usage_stop::stop_account(fixture.state.registry(), "claude", &account, 80).await;
        let (status, answer) = write_message(&db, staged(&scene).path()).await;
        assert_eq!(status, 429, "{answer}");
        assert!(answer["error"].as_str().unwrap().contains("reached its stop level of 80%"), "{answer}");
        assert!(calls(&scene).is_empty(), "a provider was started");
        usage_stop::release("claude", &account);
    }

    /// A grid whose cell camera.glare.gpu has one case and waits for its
    /// review; the provider does `what` for it.
    pub(super) async fn review(db: Option<Arc<Database>>, what: &str) -> (tempfile::TempDir, u16, Value, String) {
        use super::super::gaps;
        stand_ins();
        let scene = scene(what);
        let (directory, store) = gaps::store();
        gaps::grid_without_checks(&store, "camera");
        let mut cases = gaps::on(gaps::request("cases", "agent", Some("s1"), "camera"), "glare", "gpu");
        cases.payload = json!({"cases": [{"id": "dark-room", "given": format!("scene:{scene} a dark room"), "when": "the frame renders",
            "then": "it looks right", "command": "atelier case camera/glare/gpu/dark-room -- cargo test glare",
            "red": "CASE camera/glare/gpu/dark-room FAIL"}]});
        gaps::apply(&store, &cases).unwrap_or_else(|_| panic!("the case was refused"));
        let mut state = ledger::state_in(directory.path(), Arc::default());
        if let Some(db) = db {
            state = state.with_projects(db);
        }
        let asked = json!({"action": "review", "actor": "owner", "project": "p", "slug": "camera", "row": "glare", "col": "gpu"});
        let request = axum::http::Request::post("/grid").header("content-type", "application/json").body(Body::from(asked.to_string())).unwrap();
        let answer = atelier::routes::workbench::router(state).oneshot(request).await.unwrap();
        let status = answer.status().as_u16();
        let bytes = answer.into_body().collect().await.unwrap().to_bytes();
        (directory, status, serde_json::from_slice(&bytes).unwrap(), scene)
    }

    #[tokio::test]
    async fn a_grid_review_records_the_gaps_it_finds() {
        let (_directory, status, answer, scene) = review(None, "grid").await;
        assert_eq!(status, 200, "{answer}");
        assert!(answer.to_string().contains("the sun low on the horizon"), "the gap was not recorded: {answer}");
        let call = call(&scene);
        assert!(call["text"].as_str().unwrap().contains("You review the test cases of one cell"), "{call}");
        assert_eq!((&call["tools"], &call["saved"]), (&json!([]), &json!(false)));
    }

    #[tokio::test]
    async fn a_grid_review_that_fails_says_why() {
        let (_directory, status, answer, _) = review(None, "limit").await;
        assert_eq!(status, 400, "{answer}");
        assert!(answer["error"].as_str().unwrap().contains("the coverage review could not run: You've hit your session limit"), "{answer}");
        let (_directory, status, answer, _) = review(None, "prose").await;
        assert_eq!(status, 400, "{answer}");
        assert!(answer["error"].as_str().unwrap().contains("the coverage review could not be loaded"), "{answer}");
    }
}

// --- What a run takes -----------------------------------------------------------

mod requests {
    use super::*;

    #[tokio::test]
    async fn a_run_takes_several_images_a_schema_and_web_search() {
        let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[7; 5000]].concat();
        let jpeg = [b"\xff\xd8\xff".as_slice(), &[9; 5000]].concat();
        let sum = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
        for provider in PROVIDERS {
            let scene = scene("answer");
            let reply = answered(&database(), Request {
                images: vec![
                    Image { media_type: "image/png".into(), bytes: png.clone() },
                    Image { media_type: "image/jpeg".into(), bytes: jpeg.clone() },
                ],
                schema: Some(rating()),
                tools: Tools::Web,
                ..request(provider, &scene)
            }).await;
            assert_eq!(reply.provider, provider);
            assert_eq!(reply.answer, Some(json!({"score": 71, "why": "Clear steps."})), "{provider}");
            let page = |title: Option<&str>, name: &str, opened| ai_run::Source { title: title.map(String::from), url: format!("https://example.com/{name}"), opened };
            // Codex does not name the pages that it only found.
            let pages = if provider == "claude" { vec![page(Some("Stub page"), "stub", true), page(Some("Another page"), "other", false)] } else { vec![page(None, "stub", true)] };
            assert_eq!(reply.sources, pages, "{provider}");
            assert_eq!(reply.tokens, Some(Tokens { input: 400, output: 60 }), "{provider}");
            let call = call(&scene);
            let images = json!([{"type": "image/png", "sha256": sum(&png)}, {"type": "image/jpeg", "sha256": sum(&jpeg)}]);
            assert_eq!(call["images"], images, "{provider}");
            assert_eq!(call["schema"], rating(), "{provider}");
            assert_eq!(call["web"], true, "{provider}");
        }
    }

    #[tokio::test]
    async fn a_run_gets_no_tool_it_did_not_ask_for() {
        for provider in PROVIDERS {
            let scene = scene("answer");
            let reply = answered(&database(), request(provider, &scene)).await;
            assert_eq!((reply.text.as_str(), &reply.answer, reply.sources.len()), ("The answer.", &None, 0), "{provider}");
            let call = call(&scene);
            assert_eq!((&call["web"], &call["tools"], &call["servers"]), (&json!(false), &json!([]), &json!([])), "{provider}");
        }
    }

    #[tokio::test]
    async fn a_run_can_use_one_atelier_server() {
        for provider in PROVIDERS {
            let scene = scene("answer");
            let (name, url, token) = ("sift", "http://127.0.0.1:1/mcp", "a-token");
            answered(&database(), Request {
                tools: Tools::Server { name: name.into(), url: url.into(), token: token.into() },
                ..request(provider, &scene)
            }).await;
            let call = call(&scene);
            assert_eq!(call["servers"], json!([{"name": name, "url": url, "token": token}]), "{provider}");
            assert_eq!(call["web"], false, "{provider}");
        }
    }

    #[tokio::test]
    async fn a_run_leaves_no_files_behind() {
        for provider in PROVIDERS {
            let scene = scene("answer");
            answered(&database(), Request { schema: Some(rating()), ..request(provider, &scene) }).await;
            let folder = call(&scene)["cwd"].as_str().unwrap().to_string();
            assert!(!Path::new(&folder).exists(), "{provider} left {folder}");
        }
    }
}

// --- An answer that does not match ------------------------------------------------

#[tokio::test]
async fn an_answer_that_does_not_match_the_schema_is_an_error() {
    for (provider, what) in [
        ("claude", "mismatch"), ("claude", "partial"), ("claude", "prose"), ("claude", "retries"),
        ("codex", "mismatch"), ("codex", "partial"), ("codex", "prose"), ("codex", "empty"),
    ] {
        let db = database();
        let failure = failed(&db, Request { schema: Some(rating()), ..request(provider, &scene(what)) }).await;
        assert_eq!(failure.kind, FailureKind::WrongFormat, "{provider} {what}: {failure:?}");
        assert_eq!(record(&db).await.outcome, "wrong-format", "{provider} {what}");
    }
}

// --- Cancelling ----------------------------------------------------------------------

mod cancelling {
    use super::*;

    #[tokio::test]
    async fn a_cancelled_run_ends_its_processes_within_a_second() {
        for provider in PROVIDERS {
            let (db, scene) = (database(), scene("hang"));
            let mut run = start(&db, request(provider, &scene));
            let call = started(&mut run, &scene).await;
            assert_eq!(record_now(&db), ["running"], "{provider}");
            run.abort();
            ends_within_a_second(&call).await;
            assert_eq!(record(&db).await.outcome, "cancelled", "{provider}");
            let folder = call["cwd"].as_str().unwrap();
            assert!(!Path::new(folder).exists(), "{provider} left {folder}");
        }
    }

    fn record_now(db: &Database) -> Vec<String> {
        ai_run::records(db, 10).unwrap().into_iter().map(|record| record.outcome).collect()
    }

    #[tokio::test]
    async fn a_run_past_its_time_limit_ends_its_processes() {
        for provider in PROVIDERS {
            let (db, scene) = (database(), scene("hang"));
            let failure = failed(&db, Request { time_limit: Duration::from_secs(2), ..request(provider, &scene) }).await;
            assert_eq!(failure.kind, FailureKind::TimedOut, "{provider}: {failure:?}");
            ends_within_a_second(&call(&scene)).await;
            assert_eq!(record(&db).await.outcome, "timed-out", "{provider}");
        }
    }

    #[tokio::test]
    async fn stopping_a_watchers_run_ends_its_processes_within_a_second() {
        stand_ins();
        let fixture = fixture().await;
        let scene = scene("hang");
        watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "drift"})).await;
        turn(&fixture, "plain", "m1", &format!("scene:{scene} Reading the profile again.")).await;
        let call = until(Duration::from_secs(10), || calls(&scene).pop()).await.expect("the watcher's run never started");
        watchers(&fixture, json!({"action": "stop", "session": "plain", "watcher": "drift"})).await;
        ends_within_a_second(&call).await;
        let done = runs(&fixture, "plain", "drift", 1, 5000).await;
        assert_eq!(done.first().map(|run| &run["status"]), Some(&json!("stopped")), "{done:?}");
    }

    #[tokio::test]
    async fn a_run_cut_off_by_a_restart_is_recorded_as_cancelled() {
        let (db, scene) = (database(), scene("hang"));
        let mut run = start(&db, request("claude", &scene));
        started(&mut run, &scene).await;
        // The app's next start, over the records the last one left.
        assert_eq!(ai_run::mark_interrupted(&db).unwrap(), 1);
        assert_eq!(record_now(&db), ["cancelled"]);
        run.abort();
    }
}

// --- The stop level --------------------------------------------------------------------

mod stop_level {
    use super::*;

    #[tokio::test]
    async fn a_stopped_account_starts_no_run() {
        let fixture = fixture().await;
        for provider in PROVIDERS {
            let (db, scene) = (database(), scene("answer"));
            let request = request(provider, &scene);
            let account = request.profile.clone().unwrap();
            usage_stop::stop_account(fixture.state.registry(), provider, &account, 80).await;
            let failure = failed(&db, request).await;
            assert_eq!(failure.kind, FailureKind::StopLevel, "{provider}: {failure:?}");
            assert!(failure.message.contains("stop level of 80%"), "{provider}: {failure:?}");
            assert!(calls(&scene).is_empty(), "{provider} was started");
            usage_stop::release(provider, &account);
        }
    }

    #[tokio::test]
    async fn an_account_that_reaches_its_stop_level_ends_its_run() {
        let fixture = fixture().await;
        let (db, scene) = (database(), scene("hang"));
        let request = request("claude", &scene);
        let account = request.profile.clone().unwrap();
        let mut run = start(&db, request);
        let call = started(&mut run, &scene).await;
        usage_stop::stop_account(fixture.state.registry(), "claude", &account, 80).await;
        let failure = run.await.unwrap().expect_err("the run answered");
        assert_eq!(failure.kind, FailureKind::StopLevel, "{failure:?}");
        ends_within_a_second(&call).await;
        assert_eq!(record(&db).await.outcome, "stop-level");
        usage_stop::release("claude", &account);
    }
}

// --- What other users of the computer can see ---------------------------------------------

#[tokio::test]
async fn no_prompt_or_token_is_in_a_command_line_or_a_readable_file() {
    for provider in PROVIDERS {
        let scene = scene("answer");
        let mut request = Request {
            system: Some("private-system".into()),
            schema: Some(rating()),
            tools: Tools::Server { name: "sift".into(), url: "http://127.0.0.1:1/mcp".into(), token: "private-token".into() },
            ..request(provider, &scene)
        };
        request.prompt.push_str(" private-prompt");
        answered(&database(), request).await;
        let call = call(&scene);
        for private in ["private-system", "private-token", "private-prompt"] {
            assert!(!call["argv"].to_string().contains(private), "{provider}: {private} is in the command line: {}", call["argv"]);
        }
        assert_eq!(call["exposed"], json!([]), "{provider}: other users can read these files");
        // And the provider still gets each of them.
        let given = format!("{} {}", call["system"], call["text"]);
        assert!(given.contains("private-system") && given.contains("private-prompt"), "{provider}: {given}");
        assert_eq!(call["servers"][0]["token"], "private-token", "{provider}");
    }
}

// --- Cost ---------------------------------------------------------------------------------

mod cost {
    use super::*;

    #[tokio::test]
    async fn a_cost_the_provider_does_not_state_is_unknown() {
        for (provider, what, cost) in [("claude", "answer", Some(0.0125)), ("claude", "nocost", None), ("codex", "answer", None)] {
            let db = database();
            let reply = answered(&db, request(provider, &scene(what))).await;
            assert_eq!(reply.cost, cost, "{provider} {what}");
            assert_eq!(record(&db).await.cost, cost, "{provider} {what}");
        }
    }

    #[tokio::test]
    async fn a_watchers_run_on_codex_has_an_unknown_cost() {
        stand_ins();
        let fixture = fixture().await;
        watchers(&fixture, json!({"action": "add", "session": "plain", "preset": "drift"})).await;
        watchers(&fixture, json!({"action": "configure", "session": "plain", "watcher": "drift",
            "runsOn": {"provider": "codex", "profileId": account("codex"), "model": null, "effort": null}})).await;
        turn(&fixture, "plain", "m1", &format!("scene:{} Reading the profile again.", scene("watch"))).await;
        let done = runs(&fixture, "plain", "drift", 1, 10000).await;
        assert_eq!(done.first().map(|run| &run["status"]), Some(&json!("quiet")), "the watcher did not run: {done:?}");
        assert_eq!(done[0].get("cost"), Some(&Value::Null), "a cost nobody stated is shown: {done:?}");
        let stats = ledger::listed_watcher(&fixture, "plain", "drift").await["stats"].clone();
        assert_eq!((&stats["runs"], &stats["unknownCost"]), (&json!(1), &json!(1)), "{stats}");
    }
}

// --- Why a run failed ------------------------------------------------------------------------

mod failures {
    use super::*;

    async fn fails(provider: &str, what: &str, kind: FailureKind, outcome: &str, resets: Option<&str>) {
        let db = database();
        let asked = Request { model: Some("a-model".into()), time_limit: Duration::from_secs(8), ..request(provider, &scene(what)) };
        let failure = failed(&db, asked).await;
        assert_eq!(failure.kind, kind, "{provider} {what}: {failure:?}");
        assert_eq!(failure.resets.as_deref(), resets, "{provider} {what}: {failure:?}");
        assert!(!failure.message.trim().is_empty(), "{provider} {what} gives no reason");
        assert_eq!(record(&db).await.outcome, outcome, "{provider} {what}");
    }

    #[tokio::test]
    async fn a_usage_limit_says_when_it_resets() {
        fails("claude", "limit", FailureKind::UsageLimit, "usage-limit", Some("9pm (Asia/Karachi)")).await;
        fails("codex", "limit", FailureKind::UsageLimit, "usage-limit", Some("Dec 29th, 2026 9:00 PM")).await;
    }

    #[tokio::test]
    async fn a_signed_out_account_is_told_apart() {
        fails("claude", "signedout", FailureKind::SignedOut, "signed-out", None).await;
        fails("codex", "signedout", FailureKind::SignedOut, "signed-out", None).await;
    }

    #[tokio::test]
    async fn an_unavailable_model_is_told_apart() {
        fails("claude", "model", FailureKind::ModelUnavailable, "model-unavailable", None).await;
        fails("codex", "model", FailureKind::ModelUnavailable, "model-unavailable", None).await;
    }

    #[tokio::test]
    async fn no_network_is_told_apart() {
        fails("claude", "offline", FailureKind::Offline, "offline", None).await;
        // Codex waits for the network without end.
        fails("codex", "offline", FailureKind::Offline, "offline", None).await;
    }

    #[tokio::test]
    async fn a_refusal_is_told_apart() {
        fails("claude", "refusal", FailureKind::Refused, "refused", None).await;
    }

    #[tokio::test]
    async fn a_provider_without_short_runs_is_never_replaced() {
        let (db, scene) = (database(), scene("ok"));
        let failure = failed(&db, request("another-provider", &scene)).await;
        assert_eq!(failure.kind, FailureKind::Unavailable);
        assert!(failure.message.contains("another-provider"), "the message does not name the provider: {failure:?}");
        assert_eq!(calls(&scene), Vec::<Value>::new(), "another provider answered instead");
    }
}

// --- Many runs at once --------------------------------------------------------------------------

mod queue {
    use super::*;

    fn on(account: &str, scene: &str, waited_for: bool) -> Request {
        Request { profile: Some(account.into()), waited_for, ..request("claude", scene) }
    }

    /// `most` runs on `account` that end only when they are cancelled.
    async fn busy(db: &Arc<Database>, account: &str, most: usize) -> Vec<Running> {
        let mut runs = Vec::new();
        for _ in 0..most {
            let scene = scene("hang");
            runs.push((start(db, on(account, &scene, false)), scene));
        }
        for (run, scene) in &mut runs {
            started(run, scene).await;
        }
        runs.into_iter().map(|(run, _)| run).collect()
    }

    #[tokio::test]
    async fn an_account_has_eight_runs_at_once_and_the_user_goes_first() {
        let (db, account) = (database(), account("claude"));
        let hanging = busy(&db, &account, ai_run::MOST_AT_ONCE - 1).await;
        // One place is left. The run that takes it is the only one that ends.
        let (last, background, waited, elsewhere) = (scene("slow"), scene("answer"), scene("answer"), scene("answer"));
        let mut queued = vec![start(&db, on(&account, &last, false))];
        for (scene, waited_for) in [(&background, false), (&waited, true)] {
            tokio::time::sleep(Duration::from_millis(50)).await;
            queued.push(start(&db, on(&account, scene, waited_for)));
        }
        // Another account has places of its own.
        answered(&db, on(&super::account("claude"), &elsewhere, false)).await;
        for run in queued {
            run.await.unwrap().unwrap_or_else(|failure| panic!("the run failed: {failure:?}"));
        }
        let began = |scene: &str| call(scene)["at"].as_f64().unwrap();
        let freed = logged(&last, "ends")[0]["at"].as_f64().unwrap();
        assert!(began(&waited) > freed, "a ninth run started while eight ran");
        assert!(began(&waited) < began(&background), "a run the user waits for started after a background run");
        assert!(began(&elsewhere) < freed, "another account waited for this one");
        hanging.iter().for_each(JoinHandle::abort);
    }

    #[tokio::test]
    async fn a_run_cancelled_while_it_waits_never_starts() {
        let (db, account) = (database(), account("claude"));
        let hanging = busy(&db, &account, ai_run::MOST_AT_ONCE).await;
        let (cancelled, next) = (scene("answer"), scene("answer"));
        let run = start(&db, on(&account, &cancelled, true));
        tokio::time::sleep(Duration::from_millis(100)).await;
        run.abort();
        let after = start(&db, on(&account, &next, false));
        hanging.iter().for_each(JoinHandle::abort);
        // Its place in the queue does not hold up the next one.
        after.await.unwrap().unwrap_or_else(|failure| panic!("the next run failed: {failure:?}"));
        assert!(calls(&cancelled).is_empty(), "a cancelled run started");
    }
}

// --- Records --------------------------------------------------------------------------------------

mod recorded {
    use super::*;

    #[tokio::test]
    async fn a_run_is_recorded_with_its_account_model_tokens_and_cost() {
        // Claude names the model it used when none was chosen; Codex does not.
        for (provider, chosen, model) in [
            ("claude", None, Some("claude-stand-in-5")), ("claude", Some("a-model"), Some("a-model")),
            ("codex", None, None), ("codex", Some("a-model"), Some("a-model")),
        ] {
            let db = database();
            let request = Request { model: chosen.map(str::to_string), ..request(provider, &scene("answer")) };
            let account = request.profile.clone().unwrap();
            answered(&db, request).await;
            let kept = record(&db).await;
            assert_eq!((kept.feature.as_str(), kept.provider.as_str(), kept.account), ("test", provider, account));
            assert_eq!((kept.model.as_deref(), kept.outcome.as_str()), (model, "done"), "{provider}");
            assert_eq!(kept.tokens, Some(Tokens { input: 400, output: 60 }), "{provider}");
        }
    }

    /// The features that ran, from the records of `db`, once `feature` is one of them.
    async fn features(db: &Arc<Database>, feature: &str) -> BTreeSet<String> {
        let read = || -> BTreeSet<String> { ai_run::records(db, 100).unwrap().into_iter().map(|record| record.feature).collect() };
        until(Duration::from_secs(6), || read().contains(feature).then_some(())).await;
        read()
    }

    async fn with_records() -> (Fixture, Arc<Database>) {
        stand_ins();
        let (mut fixture, db) = (fixture().await, database());
        fixture.state = fixture.state.clone().with_projects(db.clone());
        (fixture, db)
    }

    #[tokio::test]
    async fn a_commit_message_is_recorded() {
        for provider in PROVIDERS {
            let db = database();
            let (status, answer, _, account) = today::message(&db, provider, "answer").await;
            assert_eq!(status, 200, "{answer}");
            let kept = record(&db).await;
            assert_eq!((kept.feature.as_str(), kept.provider.as_str(), kept.account), ("commit-message", provider, account));
        }
    }

    #[tokio::test]
    async fn a_grid_review_is_recorded() {
        let db = database();
        let (_directory, status, answer, _) = today::review(Some(db.clone()), "grid").await;
        assert_eq!(status, 200, "{answer}");
        assert_eq!(record(&db).await.feature, "grid-review");
    }

    #[tokio::test]
    async fn the_topic_picker_is_recorded() {
        let (fixture, db) = with_records().await;
        ledger::user_sends(&fixture, "plain", "scene:pick-new Speed up the shader compiles.").await;
        assert!(features(&db, "topic-picker").await.contains("topic-picker"), "no run of the topic picker is recorded");
    }

    #[tokio::test]
    async fn a_brief_check_is_recorded() {
        let (fixture, db) = with_records().await;
        ledger::topic(&fixture, "tiles", "Tile lookup speed", "orch").await;
        ledger::add(&fixture, "orch", "tiles", ledger::settled_attempt(&ledger::head(&fixture))).await;
        let (status, answer) = post(&fixture, "/workers", json!({"action": "start", "session": "orch", "title": "grass", "text": "Speed up the grass pass."})).await;
        assert_eq!(status, 200, "{answer}");
        assert!(features(&db, "brief-check").await.contains("brief-check"), "no brief check is recorded");
    }

    #[tokio::test]
    async fn a_watchers_runs_are_recorded_on_its_account() {
        let (fixture, db) = with_records().await;
        ledger::topic(&fixture, "tiles", "Tile lookup speed", "picky").await;
        for (preset, feature) in [("drift", "watcher"), ("scribe", "ledger-scribe")] {
            watchers(&fixture, json!({"action": "add", "session": "picky", "preset": preset})).await;
            turn(&fixture, "picky", preset, "scene:call-picky-tried I tried a HashMap; it was slower.").await;
            watchers(&fixture, json!({"action": "run", "session": "picky", "watcher": preset})).await;
            assert!(features(&db, feature).await.contains(feature), "no run of {preset} is recorded");
            let kept = records(&db, 1).await.into_iter().find(|record| record.feature == feature).unwrap();
            assert_eq!((kept.account.as_str(), kept.model.as_deref()), ("work", Some("claude-opus-4-1")), "{preset}");
        }
    }

    #[tokio::test]
    async fn the_note_judge_is_recorded_on_the_chosen_model() {
        let (fixture, db) = with_records().await;
        today::choose(&db, "claude", "system");
        let worker = ledger::worker_of_orch(&fixture, "Time the walk pass.").await;
        watchers(&fixture, json!({"action": "add", "session": "orch", "preset": "verification"})).await;
        let before = ledger::told(&fixture, "orch", 50).await.len();
        turn(&fixture, &worker, "m1", ledger::BUILD).await;
        ledger::first_told(&fixture, "orch", before, ledger::NOTE, 5000).await.expect("the note never reached the orchestrator");
        turn(&fixture, "orch", "o1", "scene:outcome-acted The patch did not apply; re-run the timing on a build that has it.").await;
        assert!(features(&db, "note-judge").await.contains("note-judge"), "no run of the note judge is recorded");
        let kept = records(&db, 1).await.into_iter().find(|record| record.feature == "note-judge").unwrap();
        assert_eq!(kept.model.as_deref(), Some("a-model"), "the judge did not run on the model chosen in Settings");
    }
}

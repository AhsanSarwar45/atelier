//! Antigravity's usage: the limits it has under its own names, the saved
//! resets, what the usage was spent on, and the stop level set for an account.
use crate::agy_app::{app, app_with, eventually, write, App, PROVIDER};
use serde_json::{json, Value};
use std::path::Path;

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

const RESETS: &str = r#"[
    {"resetId": "r-full", "displayLabel": "Full reset", "expireTime": "2099-02-01T00:00:00Z", "claimable": true, "remainingCount": 2, "bucketIds": ["gemini-weekly", "gemini-5h"]},
    {"resetId": "r-other", "displayLabel": "Other models", "claimable": true, "remainingCount": 1, "bucketIds": ["3p-weekly"]}]"#;

fn with_resets(root: &Path) {
    write(&root.join("agy/usage.json"), &reading(0.75, 0.4));
    write(&root.join("agy/resets.json"), RESETS);
}

async fn opened(app: &App) -> Value {
    app.get(&format!("/api/workbench/usage?provider={PROVIDER}&breakdown=true")).await
}

async fn use_reset(app: &App, id: &str, attempt: &str) -> Value {
    app.post("/api/workbench/usage/reset", json!({"provider": PROVIDER, "id": id, "attempt": attempt})).await
}

fn percents(usage: &Value) -> Vec<i64> {
    usage["windows"].as_array().unwrap().iter().map(|window| window["percent"].as_f64().unwrap().round() as i64).collect()
}

/// Every local server Atelier started has ended, and its folder is gone.
async fn no_server_is_left(app: &App) {
    eventually("the end of the servers Atelier started", async || app.events("server-stopped").len() == app.events("server-started").len()).await;
    for server in app.events("server-started") {
        assert!(!Path::new(server["root"].as_str().unwrap()).exists(), "its folder is left: {server}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_saved_resets_are_listed_with_the_limits_they_reset() {
    let app = app_with(with_resets).await;
    let usage = opened(&app).await;
    assert_eq!(percents(&usage), [60, 25], "{usage}");
    let resets = &usage["resets"];
    assert_eq!((resets["available"].as_i64(), resets["items"].as_array().map(Vec::len)), (Some(2), Some(1)), "the resets for the Gemini models: {resets}");
    let reset = &resets["items"][0];
    assert_eq!((reset["id"].as_str(), reset["title"].as_str(), reset["usable"].as_bool(), reset["left"].as_i64()), (Some("r-full"), Some("Full reset"), Some(true), Some(2)), "{reset}");
    assert_eq!(reset["expiresAt"].as_str().map(|at| &at[..10]), Some("2099-02-01"));
    let mut clears: Vec<_> = reset["clears"].as_array().unwrap().iter().map(|window| window.as_str().unwrap()).collect();
    clears.sort();
    assert_eq!(clears, ["session", "week"], "{reset}");
    no_server_is_left(&app).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reset_that_cannot_be_used_yet_says_why() {
    let app = app_with(|root| {
        with_resets(root);
        write(&root.join("agy/resets.json"), &json!([{
            "resetId": "r-full", "displayLabel": "Full reset", "remainingCount": 1, "bucketIds": ["gemini-weekly"],
            "ineligibleReason": "QUOTA_SUMMARY_BANKED_RESET_INELIGIBLE_REASON_USAGE_BELOW_THRESHOLD",
        }]).to_string());
    }).await;
    let resets = opened(&app).await["resets"].clone();
    assert_eq!(resets["items"][0]["usable"], false, "{resets}");
    let why = resets["blocked"].as_str().expect("why it cannot be used");
    assert!(why.contains("usage") && !why.contains("INELIGIBLE"), "a sentence for the user: {why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_reset_is_used_once() {
    let app = app_with(with_resets).await;
    opened(&app).await;
    for _ in 0..2 {
        let outcome = use_reset(&app, "r-full", "attempt-1").await;
        assert_eq!(outcome["outcome"], "reset", "{outcome}");
    }
    let claims = app.events("claim");
    assert!(claims.iter().all(|claim| claim["reset"] == "r-full" && claim["request"] == "attempt-1" && claim["email"] == "first@example.com"), "{claims:?}");
    assert_eq!(app.events("claimed").len(), 1, "a retry of the same attempt uses no second reset");
    let after = opened(&app).await;
    assert_eq!((percents(&after), after["resets"]["available"].as_i64()), (vec![0, 0], Some(1)), "{after}");
    no_server_is_left(&app).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_reset_was_not_used_and_a_lost_answer_is_not_confirmed() {
    let app = app_with(with_resets).await;
    let refused = use_reset(&app, "r-unknown", "attempt-1").await;
    assert_eq!((refused["outcome"].as_str(), app.events("claimed").len()), (Some("unavailable"), 0), "{refused}");
    write(&app.root.join("agy/claim.lost"), "");
    let lost = use_reset(&app, "r-full", "attempt-2").await;
    assert_eq!((lost["outcome"].as_str(), app.events("claimed").len()), (Some("unconfirmed"), 1), "{lost}");
}

/// The limits matter more than the resets.
#[tokio::test(flavor = "multi_thread")]
async fn the_limits_are_shown_when_the_resets_cannot_be_read() {
    let app = app_with(|root| {
        with_resets(root);
        write(&root.join("agy/resets.broken"), "");
    }).await;
    let usage = opened(&app).await;
    assert_eq!((usage["available"].as_bool(), percents(&usage)), (Some(true), vec![60, 25]), "{usage}");
    assert!(!app.events("server-started").is_empty(), "the resets were asked for");
    std::fs::remove_file(app.root.join("agy/resets.broken")).unwrap();
    let outcome = use_reset(&app, "r-full", "attempt-1").await;
    assert_eq!(outcome["outcome"], "reset", "{outcome}");
    assert_eq!(opened(&app).await["resets"]["available"], 1);
}

/// The user may run the same local server, and only one can run in a folder.
/// Ended with the test, also one that fails.
struct Ended(std::process::Child);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_local_server_the_user_runs_is_left_alone() {
    let app = app_with(with_resets).await;
    let mut own = Ended(std::process::Command::new(app.root.join("tools/agy")).args(["server", "run"])
        .env("AGY_FAKE_DIR", app.root.join("agy")).env("HOME", app.root.join("home")).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap());
    let about = app.gemini().join("antigravity-cli/daemon/cli-server.json");
    eventually("the user's server", async || about.exists() && !app.events("server-started").is_empty()).await;
    let before = std::fs::read(&about).unwrap();
    let usage = opened(&app).await;
    let outcome = use_reset(&app, "r-full", "attempt-1").await;
    let (ended, after) = (own.0.try_wait().unwrap(), std::fs::read(&about).ok());
    assert_eq!((usage["resets"]["available"].as_i64(), outcome["outcome"].as_str()), (Some(2), Some("reset")), "{usage} {outcome}");
    assert_eq!((ended, after), (None, Some(before)), "the user's server was changed");
}

/// The steps of a conversation, one second apart, `ago` seconds before now.
fn keep(root: &Path, id: &str, ago: i64, steps: &[Value]) {
    let begun = chrono::Utc::now() - chrono::Duration::seconds(ago);
    let lines: String = steps.iter().enumerate().map(|(index, step)| {
        let mut line = json!({"step_index": index, "status": "DONE", "created_at": (begun + chrono::Duration::seconds(index as i64)).to_rfc3339()});
        line.as_object_mut().unwrap().extend(step.as_object().unwrap().clone());
        format!("{line}\n")
    }).collect();
    write(&brain(root, id).join(".system_generated/logs/transcript_full.jsonl"), &lines);
}

fn brain(root: &Path, id: &str) -> std::path::PathBuf {
    root.join("home/.gemini/antigravity-cli/brain").join(id)
}

fn asks() -> Value {
    json!({"source": "USER_EXPLICIT", "type": "USER_INPUT", "content": "<USER_REQUEST>\nBrew the tea\n</USER_REQUEST>"})
}

/// One request to the model, with the tool it called.
fn request(input: i64, cached: i64, call: Option<(&str, Value)>) -> Value {
    let calls: Vec<Value> = call.into_iter().map(|(name, args)| json!({"name": name, "args": args})).collect();
    json!({"source": "MODEL", "type": "PLANNER_RESPONSE", "model": "gemini-4-neon-high", "content": "", "tool_calls": calls,
        "input_tokens": input, "cache_read_tokens": cached, "output_tokens": 10})
}

fn result() -> Value {
    json!({"source": "MODEL", "type": "GENERIC", "content": "done"})
}

fn subagent(root: &Path, parent: &str, id: &str, kind: &str) {
    let about = json!({"conversationId": id, "subagentDescriptor": {"typeName": kind, "role": "Finder"}});
    write(&brain(root, parent).join(format!(".system_generated/subagents/{id}.json")), &about.to_string());
}

const TODAY: &str = "11111111-1111-4111-8111-111111111111";
const SUBAGENT: &str = "22222222-2222-4222-8222-222222222222";
const SECOND_SUBAGENT: &str = "33333333-3333-4333-8333-333333333333";
const THIS_WEEK: &str = "44444444-4444-4444-8444-444444444444";
const LONG_AGO: &str = "55555555-5555-4555-8555-555555555555";
const HOUR: i64 = 3600;

fn shares(rows: &Value, name: &str) -> Vec<(String, i64)> {
    rows.as_array().unwrap().iter().map(|row| (row[name].as_str().unwrap().to_string(), row["pct"].as_f64().unwrap().round() as i64)).collect()
}

fn span<'a>(usage: &'a Value, span: &str) -> &'a Value {
    usage["driving"].as_array().unwrap().iter().find(|driving| driving["span"] == span).unwrap_or_else(|| panic!("nothing of the {span} in {usage}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_view_shows_what_the_usage_was_spent_on() {
    let app = app_with(|root| {
        let skill = root.join("home/.gemini/config/plugins/greeter/skills/brewing/SKILL.md");
        write(&skill, "---\nname: brewing\ndescription: Brew tea\n---\n");
        write(&root.join("home/.gemini/config/plugins/greeter/plugin.json"), r#"{"name": "greeter"}"#);
        keep(root, TODAY, HOUR, &[
            asks(),
            request(1000, 0, Some(("read_file", json!({"Path": skill})))),
            result(),
            request(100, 500, Some(("call_mcp_tool", json!({"ServerName": "notes", "ToolName": "look_up", "Arguments": {}})))),
            result(),
            request(100, 700, Some(("invoke_subagent", json!({"Prompt": "Find it", "Role": "Finder", "TypeName": "research"})))),
            result(),
            request(100, 900, None),
        ]);
        subagent(root, TODAY, SUBAGENT, "research");
        keep(root, SUBAGENT, HOUR - 5, &[asks(), request(800, 0, None), result(), request(100, 800, None)]);
        keep(root, THIS_WEEK, 72 * HOUR, &[asks(), request(1000, 200_000, None)]);
        keep(root, LONG_AGO, 9 * 24 * HOUR, &[asks(), request(1000, 0, None)]);
    }).await;
    let usage = opened(&app).await;
    let day = span(&usage, "day");
    assert_eq!((day["requests"].as_i64(), day["sessions"].as_i64()), (Some(6), Some(1)), "a subagent is part of its session: {day}");
    assert_eq!(shares(&day["traits"], "key"), [("subagent_heavy".into(), 100), ("cache_miss".into(), 33)], "{day}");
    assert!(day["traits"].as_array().unwrap().iter().all(|kind| kind["label"] != kind["key"] && kind["detail"].is_string()), "{day}");
    assert_eq!(shares(&day["agents"], "name"), [("research".into(), 33)], "{day}");
    assert_eq!(shares(&day["servers"], "name"), [("notes".into(), 17)], "{day}");
    assert_eq!(shares(&day["skills"], "name"), [("brewing".into(), 50)], "the requests after the skill was read: {day}");
    assert_eq!(shares(&day["plugins"], "name"), [("greeter".into(), 50)], "{day}");
    let week = span(&usage, "week");
    assert_eq!((week["requests"].as_i64(), week["sessions"].as_i64()), (Some(7), Some(2)), "nothing older than a week: {week}");
    assert!(shares(&week["traits"], "key").contains(&("long_context".into(), 14)), "{week}");
}

#[tokio::test(flavor = "multi_thread")]
async fn subagents_that_worked_at_the_same_time_are_shown() {
    let app = app_with(|root| {
        keep(root, TODAY, HOUR, &[asks(), request(100, 100, Some(("invoke_subagent", json!({"Prompt": "a", "Role": "a", "TypeName": "self"}))))]);
        for (id, begun) in [(SUBAGENT, HOUR - 2), (SECOND_SUBAGENT, HOUR - 3)] {
            subagent(root, TODAY, id, "self");
            keep(root, id, begun, &[asks(), request(100, 100, None), result(), request(100, 100, None)]);
        }
        keep(root, THIS_WEEK, 2 * HOUR, &[asks(), request(100, 100, None), result(), request(100, 100, None), result(), request(100, 100, None)]);
    }).await;
    let usage = opened(&app).await;
    let mut traits = shares(&span(&usage, "day")["traits"], "key");
    traits.sort();
    assert_eq!(traits, [("high_parallel".into(), 63), ("subagent_heavy".into(), 63)], "{usage}");
}

const CREDITS: &str = r#"[{"creditType":"GOOGLE_ONE_AI","creditAmount":"1234","minimumCreditAmountForUsage":"50"}]"#;

/// They are spent once a limit is reached, and only where the account's
/// setting "Use AI credits" is on. A change of it shows at once.
#[tokio::test(flavor = "multi_thread")]
async fn the_credits_left_are_shown() {
    let app = app_with(|root| {
        with_resets(root);
        write(&root.join("agy/credits.json"), CREDITS);
        write(&root.join("home/.gemini/antigravity-cli/settings.json"), r#"{"useG1Credits":true}"#);
    }).await;
    let credits = opened(&app).await["credits"].clone();
    assert_eq!((credits["enabled"].as_bool(), credits["remaining"].as_f64()), (Some(true), Some(1234.0)), "{credits}");
    app.account("provider-settings.write", json!({"layer": "user", "patch": {"useG1Credits": null}})).await;
    let credits = opened(&app).await["credits"].clone();
    assert_eq!((credits["enabled"].as_bool(), credits["remaining"].as_f64()), (Some(false), Some(1234.0)), "{credits}");
    no_server_is_left(&app).await;
}

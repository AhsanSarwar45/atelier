//! Two providers that exist only here, each one adapter and nothing else.
//!
//! "Made Up" can do most things and resembles no real provider: its id is not
//! its program's name, its account is a flag, and its usage windows, modes and
//! settings have names of their own. "Bare" can only chat. If either needs a
//! change in shared code, shared code knows its providers.
//!
//! The providers of a process are fixed when it starts, so the app runs as a
//! second copy of this test program, which registers the two adapters
//! (`made_up_adapter.rs`) and then starts the app as `main` does.
use crate::agy_app::{app_from, eventually, read_json, text, App};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

const FIRST: &str = "first@example.com";

pub(crate) async fn app() -> App {
    let mut program = Command::new(std::env::current_exe().unwrap());
    program.args(["--exact", "made_up_adapter::serve", "--ignored", "--nocapture"]);
    app_from(program, |root, program| {
        let mkup = root.join("tools/mkup");
        std::fs::copy(fixtures().join("mkup"), &mkup).unwrap();
        crate::agy_app::write(&root.join("home/.mkup/who"), FIRST);
        std::fs::write(root.join("mkup.released"), "3.1.0").unwrap();
        program.env("MKUP_PATH", &mkup).env("BARE_PATH", &mkup).env("MKUP_RELEASED", root.join("mkup.released"));
    }).await.expect("the app with the made-up providers did not start")
}

fn fixtures() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/made-up")
}

/// What the program wrote down, but for a line it is still writing.
pub(crate) fn log(app: &App, event: &str) -> Vec<Value> {
    std::fs::read_to_string(app.root.join("mkup.jsonl")).unwrap_or_default().split_inclusive('\n').filter(|line| line.ends_with('\n'))
        .map(|line| serde_json::from_str::<Value>(line).unwrap()).filter(|entry| entry["event"] == event).collect()
}

/// A command about one of the two providers.
async fn ask(app: &App, provider: &str, kind: &str, more: Value) -> Value {
    app.account(kind, { let mut more = more; more["provider"] = json!(provider); more }).await
}

/// The screens' tests draw the same file, so neither side can drift.
#[tokio::test(flavor = "multi_thread")]
async fn the_list_of_providers_describes_them_completely() {
    let app = app().await;
    let offered = app.command(json!({"type": "providers.list"})).await;
    let described = read_json(&fixtures().join("provider.json"));
    for id in ["made-up", "bare"] {
        let mut row = offered["providers"].as_array().unwrap().iter().find(|row| row["provider"] == id).cloned().unwrap_or_else(|| panic!("no {id} in {offered}"));
        for of_this_computer in ["path", "adapterPath"] {
            row.as_object_mut().unwrap().remove(of_this_computer);
        }
        assert_eq!(row, described[id]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_runs_on_it_and_goes_on_after_a_reload() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"provider": "made-up", "permissionMode": "ask", "model": "small-one"})).await;
    chat.send("GRIND").await;
    let asked = chat.permit("allow_once").await;
    assert!(asked.to_string().contains("Grind the coffee"), "a tool nobody knows keeps its own title: {asked}");
    assert_eq!(text(&chat.rest().await), "Ground.");
    chat.command("session.reload", json!({})).await;
    let mut chat = app.open(&chat.id).await;
    chat.send("Hello").await;
    assert_eq!(text(&chat.rest().await), "Hello from Made Up.");
    let prompts = log(&app, "prompt");
    assert_eq!((prompts.len(), prompts[1]["model"].as_str(), prompts[1]["who"].as_str()), (2, Some("small-one"), Some(FIRST)), "{prompts:?}");
    // This provider does not number its messages, and its process is another one.
    assert_eq!(chat.answers().await, ["Ground.", "Hello from Made Up."], "a reply took the place of an earlier one");
}

/// A program can go on running after it has lost the chat's session. It read
/// nothing of the message it refused, so a new agent gets that message.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_to_an_agent_that_lost_the_session_goes_to_a_new_one() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"provider": "made-up", "permissionMode": "ask"})).await;
    chat.send("FORGET").await;
    assert_eq!(text(&chat.rest().await), "Forgotten.");
    chat.send("Hello").await;
    let said = text(&chat.rest().await);
    assert_eq!(said, "Hello from Made Up.", "SESSION_LOST the message was not answered");
    let prompts = log(&app, "prompt");
    assert_eq!(prompts.len(), 2, "SESSION_LOST the message was not read exactly once: {prompts:?}");
}

/// A provider deletes old conversations, and Atelier still has the chat. The
/// agent of the new conversation is told what was said, once.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_whose_conversation_was_deleted_goes_on_with_what_was_said() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"provider": "made-up", "permissionMode": "ask"})).await;
    chat.send("Remember the blue door").await;
    chat.rest().await;
    chat.send("DELETE").await;
    assert_eq!(text(&chat.rest().await), "Deleted.");
    chat.command("session.reload", json!({})).await;
    let mut chat = app.open(&chat.id).await;
    chat.send("What did I say?").await;
    assert_eq!(text(&chat.rest().await), "Hello from Made Up.");
    chat.send("And now?").await;
    chat.rest().await;
    let told = log(&app, "prompt").iter().map(|prompt| prompt["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(told.len(), 4, "{told:?}");
    assert!(told[2].contains("User: Remember the blue door") && told[2].ends_with("What did I say?"), "PAST_LOST the agent was told only: {}", told[2]);
    assert!(!told[3].contains("blue door"), "it was told again: {}", told[3]);
}

/// Its agent never names the mode it was started in, so the chat keeps the one
/// the user chose.
#[tokio::test(flavor = "multi_thread")]
async fn a_mode_it_is_started_in_starts_it_again_and_one_it_lacks_is_refused() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"provider": "made-up", "permissionMode": "ask"})).await;
    chat.send("Hello").await;
    chat.rest().await;
    let refused = app.refusal(json!({"type": "session.mode", "sessionId": chat.id, "mode": "shy"})).await;
    assert!(refused.contains("Made Up") && refused.contains("shy"), "{refused}");
    for (mode, says) in [("reckless", "Hello from Made Up."), ("ask", "Ground.")] {
        chat.command("session.mode", json!({"mode": mode})).await;
        let mut chat = app.open(&chat.id).await;
        chat.send("GRIND").await;
        if mode == "ask" {
            chat.permit("allow_once").await;
        }
        assert_eq!(text(&chat.rest().await), says, "in {mode}");
        assert_eq!(app.saved(&chat.id).await["permissionMode"], mode);
    }
    let started: Vec<_> = log(&app, "prompt").iter().map(|prompt| prompt["reckless"] == true).collect();
    assert_eq!(started, [false, true, false]);
}

/// Atelier's guidance goes in front of the first message. A message sent during
/// its turn is a second prompt, and the answer to the first one ends nothing.
#[tokio::test(flavor = "multi_thread")]
async fn it_is_told_ateliers_guidance_once_and_can_be_steered() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"provider": "made-up", "permissionMode": "ask"})).await;
    chat.send("WAIT").await;
    chat.answering().await;
    chat.send("Hello").await;
    assert_eq!(text(&chat.rest().await), "Hello from Made Up.", "the turn went on until the new answer");
    let prompts = log(&app, "prompt");
    let told: Vec<_> = prompts.iter().map(|prompt| (prompt["text"].as_str().unwrap().contains("Atelier"), prompt["steers"] == true)).collect();
    assert_eq!(told, [(true, false), (false, true)], "{prompts:?}");
}

/// Its adapter reads "The jar is empty until noon." as a usage limit.
#[tokio::test(flavor = "multi_thread")]
async fn a_failure_only_its_adapter_can_read_is_a_failed_turn() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"provider": "made-up", "permissionMode": "ask"})).await;
    chat.send("EMPTY").await;
    chat.rest().await;
    assert_eq!(app.saved(&chat.id).await["state"], "errored");
}

/// Adds an account and signs it in as `second@example.com`.
async fn second_account(app: &App) -> String {
    let made = ask(app, "made-up", "profile.create", json!({"name": "Second"})).await;
    let second = made["profile"]["id"].as_str().unwrap().to_string();
    sign_in(app, &second).await;
    second
}

async fn sign_in(app: &App, second: &str) {
    let step = |kind: &str| json!({"type": kind, "provider": "made-up", "profileId": second});
    app.command(step("profile.signin.start")).await;
    eventually("the link to sign in", async || app.command(step("profile.signin.read")).await["url"] == "https://example.com/made-up/sign-in").await;
    let mut paste = step("profile.signin.paste");
    paste["code"] = json!("code-for-second");
    app.command(paste).await;
    eventually("the account signed in", async || app.command(step("profile.signin.read")).await["state"] == "signed-in").await;
}

/// What each request to sign in says that the chat shows.
async fn asked_to_sign_in(app: &App, chat: &str) -> Vec<String> {
    let drawn = app.drawn(chat).await;
    let signals = drawn["items"].as_array().unwrap().iter().map(|item| &item["signal"]);
    signals.filter(|signal| signal["kind"] == "authentication").map(|signal| signal["detail"].as_str().unwrap().to_string()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_account_signs_in_and_runs_as_itself() {
    let app = app().await;
    let second = second_account(&app).await;
    let standing = ask(&app, "made-up", "profiles.standing", json!({})).await["standing"].clone();
    assert_eq!((standing[&second]["account"].as_str(), standing["system"]["account"].as_str()), (Some("second@example.com"), Some(FIRST)), "{standing}");
    let mut chat = app.chat_with(json!({"provider": "made-up", "permissionMode": "ask", "profileId": second})).await;
    chat.send("Hello").await;
    chat.rest().await;
    assert_eq!(log(&app, "prompt")[0]["who"], "second@example.com");
}

/// Its adapter asks for the person before every start of an added account.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_that_is_not_the_one_signed_in_to_starts_nothing_and_asks_for_the_sign_in() {
    let app = app().await;
    let second = second_account(&app).await;
    let mut chat = app.chat_with(json!({"provider": "made-up", "permissionMode": "ask", "profileId": second})).await;
    chat.send("Hello").await;
    chat.rest().await;
    let folder = log(&app, "prompt")[0]["home"].as_str().unwrap().to_string();
    let who = Path::new(&folder).join("who");
    for (now, says) in [(Some("third@example.com"), "someone else"), (Some("?"), "not known"), (None, "signed out")] {
        match now {
            Some(person) => std::fs::write(&who, person).unwrap(),
            None => std::fs::remove_file(&who).unwrap(),
        }
        let start = app.start_command(json!({"provider": "made-up", "permissionMode": "ask", "profileId": second}));
        let made = app.command(start).await;
        let refused = made["signIn"].as_str().unwrap_or_else(|| panic!("it does not ask to sign in: {made}")).to_string();
        assert_eq!(asked_to_sign_in(&app, made["id"].as_str().unwrap()).await, [refused.clone()]);
        assert!(refused.contains("\"Second\"") && refused.contains(says), "{refused}");
        // The first reload ends the agent, so each later message starts one.
        let again = match says {
            "someone else" => json!({"type": "session.reload", "sessionId": chat.id}),
            _ => json!({"type": "prompt.send", "sessionId": chat.id, "text": "Hello again"}),
        };
        assert_eq!(app.refusal(again).await, refused);
        let drawn = app.drawn(&chat.id).await;
        let signal = &drawn["items"].as_array().unwrap().last().unwrap()["signal"];
        assert_eq!((signal["kind"].as_str(), signal["detail"].as_str()), (Some("authentication"), Some(refused.as_str())), "{drawn}");
    }
    assert_eq!(log(&app, "prompt").len(), 1, "nobody else answered");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_left_in_a_new_chat_goes_out_once_the_account_is_signed_in() {
    let app = app().await;
    let second = second_account(&app).await;
    let start = |brief: &str| json!({"provider": "made-up", "permissionMode": "ask", "profileId": second, "brief": {"text": brief}});
    let mut before = app.chat_with(start("")).await;
    before.send("Hello").await;
    before.rest().await;
    std::fs::remove_file(Path::new(log(&app, "prompt")[0]["home"].as_str().unwrap()).join("who")).unwrap();
    let mut chats = Vec::new();
    for brief in ["The brief", ""] {
        chats.push(app.command(app.start_command(start(brief))).await["id"].as_str().unwrap().to_string());
    }
    for chat in &chats {
        app.refusal(json!({"type": "prompt.send", "sessionId": chat, "text": "Hello"})).await;
        assert_eq!(asked_to_sign_in(&app, chat).await.len(), 1, "it asks once");
    }
    assert_eq!(log(&app, "prompt").len(), 1, "nothing runs on an account nobody is signed in to");

    sign_in(&app, &second).await;
    eventually("the message answered", async || app.drawn(&chats[0]).await["items"].as_array().unwrap().iter().any(|item| item["role"] == "assistant")).await;
    let said = log(&app, "prompt");
    assert_eq!((said.len(), said[1]["who"].as_str()), (2, Some("second@example.com")), "the brief and nothing else");
    for (chat, brief) in chats.iter().zip([true, false]) {
        let drawn = app.drawn(chat).await.to_string();
        assert_eq!(drawn.contains("The brief"), brief, "{drawn}");
        assert!(drawn.contains("Signed in to Second.") && !drawn.contains("Send your message again"), "{drawn}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn its_usage_windows_keep_their_names_and_one_can_stop_its_chats() {
    let app = app().await;
    let usage = app.get("/api/workbench/usage?provider=made-up").await;
    let windows: Vec<_> = usage["windows"].as_array().unwrap_or_else(|| panic!("{usage}")).iter()
        .map(|window| (window["label"].as_str().unwrap(), window["percent"].as_f64().unwrap() as i64)).collect();
    assert_eq!(windows, [("Today", 40), ("Fortnight", 70), ("Pictures", 5)]);
    let (status, saved) = app.ask(reqwest::Method::PUT, "/api/settings/limits", Some(json!({"autoResume": false, "stopAt": {"made-up/system": 60}}))).await;
    assert_eq!(status, 200, "{saved}");
    app.get("/api/workbench/usage?provider=made-up&breakdown=true").await;
    eventually("the account stopped", async || app.get("/api/settings/limits").await["stopped"] == json!(["made-up/system"])).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn it_can_be_chosen_wherever_an_ai_is_asked_once() {
    let app = app().await;
    let choice = json!({"provider": "made-up", "profile": null, "model": "small-one", "effort": null, "timeLimitSeconds": 60});
    for page in ["/api/settings/commit-message", "/api/settings/search"] {
        let (status, saved) = app.ask(reqwest::Method::PUT, page, Some(choice.clone())).await;
        assert_eq!((status, saved["provider"].as_str()), (200, Some("made-up")), "{page}: {saved}");
    }
    std::fs::write(app.work().join("coffee.txt"), "finer\n").unwrap();
    assert!(Command::new("git").args(["add", "-A"]).current_dir(app.work()).status().unwrap().success());
    assert_eq!(app.post("/api/git/commit-message", json!({"path": app.work()})).await["message"], "Grind the coffee finer");
    assert_eq!(log(&app, "once")[0]["model"], "small-one");
}

#[tokio::test(flavor = "multi_thread")]
async fn its_settings_defaults_and_instruction_files_are_its_own() {
    let app = app().await;
    let schema = app.get("/api/providers/made-up/settings-schema").await;
    assert!(schema.to_string().contains("Counter"), "its own page: {schema}");
    let read = ask(&app, "made-up", "provider-settings.read", json!({})).await;
    assert_eq!((read["files"].as_array().map(Vec::len), read["files"][0]["layer"].as_str()), (Some(1), Some("shop")), "{read}");
    ask(&app, "made-up", "provider-settings.write", json!({"layer": "shop", "patch": {"grind": "fine"}})).await;
    assert_eq!(read_json(&app.root.join("home/.mkup/shop.json")), json!({"grind": "fine"}));
    ask(&app, "made-up", "provider-defaults.write", json!({"kind": "model", "value": "small-one"})).await;
    assert_eq!(read_json(&app.root.join("home/.mkup/shop.json")), json!({"grind": "fine", "model": "small-one"}));
    let files = app.command(json!({"type": "agent-files.list", "projectPath": app.project["path"]})).await;
    assert!(files["creatable"].as_array().unwrap().iter().any(|file| file["provider"] == "made-up" && file["path"].as_str().unwrap().ends_with("/MADEUP.md")), "{files}");
}

#[tokio::test(flavor = "multi_thread")]
async fn its_program_is_a_dependency_and_can_be_updated() {
    let app = app().await;
    let tools = app.get("/api/environment").await;
    let tool = tools.as_array().unwrap().iter().find(|row| row["tool"] == "mkup").cloned().unwrap_or(Value::Null);
    assert_eq!((tool["found"].as_bool(), tool["version"].as_str()), (Some(true), Some("3.1.0")), "{tools}");
    let row = async || {
        let rows = app.get("/api/providers/updates?refresh=true").await;
        rows.as_array().unwrap().iter().find(|row| row["provider"] == "made-up").cloned().unwrap_or(Value::Null)
    };
    std::fs::write(app.root.join("mkup.released"), "3.2.0").unwrap();
    assert_eq!((row().await["latest"].as_str(), row().await["updateAvailable"].as_bool()), (Some("3.2.0"), Some(true)));
    app.post("/api/providers/made-up/update", json!({})).await;
    eventually("the update installed", async || row().await["installed"] == "3.2.0").await;
}

/// What a provider cannot do is refused in the words of its adapter, and not
/// done with another provider instead.
#[tokio::test(flavor = "multi_thread")]
async fn a_provider_that_can_only_chat_says_so_everywhere() {
    let app = app().await;
    let can = read_json(&fixtures().join("provider.json"))["bare"]["can"].clone();
    let mut wrong = Vec::new();
    for (ability, command) in [
        ("accounts", json!({"type": "profile.create", "name": "Second"})),
        ("accounts", json!({"type": "profile.signin.start", "profileId": "system"})),
        ("accounts", json!({"type": "provider.logout"})),
        ("defaults", json!({"type": "provider-defaults.write", "kind": "model", "value": "x"})),
        ("settings", json!({"type": "provider-settings.read", "scope": "account"})),
        ("mcp", json!({"type": "mcp.add", "scope": "account", "source": "user", "id": "x", "config": {"command": "true"}})),
        ("plugins", json!({"type": "plugin.install", "scope": "account", "id": "x"})),
        ("marketplaces", json!({"type": "marketplace.add", "scope": "account", "source": "x"})),
    ] {
        let mut command = command;
        command["provider"] = json!("bare");
        let (status, answer) = app.ask(reqwest::Method::POST, "/api/workbench/command", Some(command.clone())).await;
        if status < 400 || answer["error"] != can[ability] {
            wrong.push(format!("{}: {status} {answer}", command["type"]));
        }
    }
    for (ability, method, path, body) in [
        ("settings", "GET", "/api/providers/bare/settings-schema", None),
        ("updates", "POST", "/api/providers/bare/update", Some(json!({}))),
        ("shortRuns", "PUT", "/api/settings/commit-message", Some(json!({"provider": "bare"}))),
        ("shortRuns", "PUT", "/api/settings/search", Some(json!({"provider": "bare", "timeLimitSeconds": 60}))),
        ("usage", "PUT", "/api/settings/limits", Some(json!({"autoResume": false, "stopAt": {"bare/system": 50}}))),
    ] {
        let (status, answer) = app.ask(method.parse().unwrap(), path, body).await;
        if status < 400 || !answer.to_string().contains(can[ability].as_str().unwrap()) {
            wrong.push(format!("{method} {path}: {status} {answer}"));
        }
    }
    assert!(wrong.is_empty(), "these did not give the adapter's reason:\n{}", wrong.join("\n"));
    let mut chat = app.chat_with(json!({"provider": "bare", "permissionMode": "ask"})).await;
    chat.send("Hello").await;
    assert_eq!(text(&chat.rest().await), "Hello from Made Up.", "and it does chat");
}

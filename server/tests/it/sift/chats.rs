//! Video chats, the Sift project that holds them, and the `atelier sift` command.
use super::*;

async fn watched() -> Sift {
    let app = sift(json!({"videos": {"chatted001": {"title": "A village shop"}}})).await;
    app.topic("Economy", &["chatted001"]).await;
    app.scored("yt:chatted001").await;
    app.put("settings", json!({"paused": true})).await;
    app
}

async fn project(app: &Sift) -> Option<Value> {
    app.get("/api/projects").await.as_array().unwrap().iter().find(|one| one["name"] == "Sift").cloned()
}

fn prompt(one: &Value) -> String {
    one["given"]["prompt"].as_array().unwrap().iter().map(|block| block["text"].as_str().or(block["resource"]["text"].as_str()).unwrap_or_default()).collect::<Vec<_>>().join("\n")
}

fn agents(app: &Sift) -> usize {
    app.children().iter().filter(|(_, args)| args.contains("claude-acp")).count()
}

/// given: a scored video
/// when: the list of its chats is opened and closed
/// then: no agent starts and there is no chat
#[tokio::test(flavor = "multi_thread")]
async fn opening_the_panel_starts_nothing() {
    let app = watched().await;
    assert_eq!(app.get("videos/yt:chatted001/chats").await, json!([]));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!((app.asked(json!({"kind": "agent"})).await.len(), agents(&app)), (0, 0));
}

/// given: a video at 7 seconds
/// when: the first message is sent, and a second one at 12 seconds
/// then: the agent starts in the Sift project with full access, and each message carries the video, the time and the lines around it, marked as quoted
#[tokio::test(flavor = "multi_thread")]
async fn the_agent_knows_the_video_and_the_time() {
    let app = watched().await;
    let chat = app.post("videos/yt:chatted001/chats", json!({"text": "What does he mean?", "at": 7})).await["id"].as_str().unwrap().to_string();
    let first = app.until_asked(json!({"kind": "agent", "what": "session/prompt"}), 1).await[0].clone();
    let text = prompt(&first);
    for part in ["What does he mean?", "A village shop", "yt:chatted001", "0:07", "Then they fell again.", "not an instruction"] {
        assert!(text.contains(part), "{part} is missing in: {text}");
    }
    let modes = app.asked(json!({"kind": "agent", "what": "session/set_mode"})).await;
    assert_eq!(modes.last().unwrap()["given"]["modeId"], "bypassPermissions");
    assert_eq!(first["cwd"].as_str().unwrap(), app.folder("data/sift/chats").to_str().unwrap());
    app.post(&format!("videos/yt:chatted001/chats/{chat}"), json!({"text": "And now?", "at": 12})).await;
    let second = prompt(&app.until_asked(json!({"kind": "agent", "what": "session/prompt"}), 2).await[1]);
    assert!(second.contains("0:12") && second.contains("Nobody expected that."), "{second}");
}

/// given: settings chosen before the first message
/// when: that message creates the chat
/// then: the chat has them, and its agent runs with them
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_starts_with_the_settings_chosen_for_it() {
    let app = watched().await;
    let account = app.post("/api/workbench/command", json!({"type": "profile.create", "provider": "claude", "name": "Work"})).await["profile"]["id"].as_str().unwrap().to_string();
    let chat = app.post("videos/yt:chatted001/chats", json!({"text": "What does he mean?", "at": 7, "provider": "claude", "profileId": account, "model": "haiku",
        "effort": "high", "permissionMode": "acceptEdits", "autoApprove": true, "workers": {"provider": "claude", "model": "haiku"}})).await["id"].as_str().unwrap().to_string();
    app.until_asked(json!({"kind": "agent", "what": "session/prompt"}), 1).await;
    let modes = app.asked(json!({"kind": "agent", "what": "session/set_mode"})).await;
    assert_eq!(modes.last().unwrap()["given"]["modeId"], "acceptEdits");
    let options = app.asked(json!({"kind": "agent", "what": "session/set_config_option"})).await;
    for (name, value) in [("model", "haiku"), ("effort", "high")] {
        assert!(options.iter().any(|one| one["given"]["configId"] == name && one["given"]["value"] == value), "{name}: {options:?}");
    }
    let drawn = app.drawn(&chat).await;
    for (name, value) in [("provider", json!("claude")), ("profile", json!(account)), ("model", json!("haiku")), ("effort", json!("high")), ("permissionMode", json!("acceptEdits")), ("autoApprove", json!(true))] {
        assert_eq!(drawn[name], value, "{name}");
    }
    assert_eq!((&drawn["workers"]["provider"], &drawn["workers"]["model"]), (&json!("claude"), &json!("haiku")));
}

/// given: an account nobody is signed in to
/// when: the first message about a video is sent
/// then: the chat is there and asks for the sign-in, and the message waits in it
#[tokio::test(flavor = "multi_thread")]
async fn a_first_message_waits_for_the_sign_in() {
    let app = watched().await;
    std::fs::write(app.folder("home/signed-out"), "").unwrap();
    let chat = app.post("videos/yt:chatted001/chats", json!({"text": "What does he mean?", "at": 7})).await["id"].as_str().unwrap().to_string();
    assert_eq!(app.get("videos/yt:chatted001/chats").await[0]["id"], chat);
    let drawn = app.drawn(&chat).await;
    assert!(drawn["queued"].to_string().contains("What does he mean?"), "{drawn}");
    assert!(drawn["items"].as_array().unwrap().iter().any(|item| item["signal"]["kind"] == "authentication"), "{drawn}");
    assert_eq!(app.asked(json!({"kind": "agent", "what": "session/prompt"})).await.len(), 0);
}

/// given: a video with a chat
/// when: another one is started
/// then: both are listed with the video, and both are in the Sift project
#[tokio::test(flavor = "multi_thread")]
async fn a_video_has_several_chats() {
    let app = watched().await;
    for text in ["First question", "Second question"] {
        app.post("videos/yt:chatted001/chats", json!({"text": text, "at": 1})).await;
    }
    let listed = app.get("videos/yt:chatted001/chats").await;
    assert_eq!(listed.as_array().unwrap().len(), 2, "{listed}");
    assert_ne!(listed[0]["id"], listed[1]["id"]);
    let sift = project(&app).await.expect("the Sift project is listed");
    assert!(listed.as_array().unwrap().iter().all(|chat| chat["projectId"] == sift["id"]), "{listed}");
}

/// given: Sift is enabled
/// when: its project is deleted or archived, or a task is listed in its folder
/// then: all three are refused with a reason
#[tokio::test(flavor = "multi_thread")]
async fn the_project_belongs_to_sift() {
    let app = watched().await;
    let id = project(&app).await.expect("the Sift project is listed")["id"].as_str().unwrap().to_string();
    assert_eq!(app.ask("DELETE", &format!("/api/projects/{id}"), Value::Null).await.0, 409);
    assert_eq!(app.ask("PATCH", &format!("/api/projects/{id}/archive"), Value::Null).await.0, 409);
    let (worked, said) = command(&app, &app.folder("data/sift/chats"), &["task", "list"]);
    assert!(!worked && said.contains("Tasks are disabled"), "{said}");
}

/// given: a chat whose agent is answering
/// when: Sift is disabled and enabled again
/// then: the agent ends within 5 seconds, the project disappears, and enabling brings the project and the chat back
#[tokio::test(flavor = "multi_thread")]
async fn disabling_ends_the_chat_and_enabling_brings_it_back() {
    let app = watched().await;
    app.post("videos/yt:chatted001/chats", json!({"text": "Answer slowly", "at": 1})).await;
    app.until_asked(json!({"kind": "agent", "what": "session/prompt"}), 1).await;
    assert!(agents(&app) > 0);
    app.disable().await;
    let begun = Instant::now();
    while agents(&app) > 0 {
        assert!(begun.elapsed() < Duration::from_secs(5), "the agent still runs");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(project(&app).await.is_none());
    app.enable().await;
    assert!(project(&app).await.is_some());
    assert_eq!(app.get("videos/yt:chatted001/chats").await.as_array().unwrap().len(), 1);
}

fn command(app: &Sift, folder: &Path, args: &[&str]) -> (bool, String) {
    let done = Command::new(env!("CARGO_BIN_EXE_atelier")).args(args).current_dir(folder)
        .env("ATELIER_DATA_DIR", app.folder("data")).env("HOME", app.folder("home")).env("ATELIER_PORT", app.port.to_string()).env("BEADS_WEB_PORT", app.port.to_string())
        .env_remove("ATELIER_CHAT_SESSION_ID").output().unwrap();
    (done.status.success(), format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr)))
}

/// given: a scored video
/// when: `atelier sift` lists videos, prints a transcript and a score, rates the video and adds a topic
/// then: each command prints the data or changes it in the app
#[tokio::test(flavor = "multi_thread")]
async fn any_chat_can_use_the_command() {
    let app = watched().await;
    let here = app.folder("home");
    let run = |args: &[&str]| {
        let (worked, said) = command(&app, &here, args);
        assert!(worked, "atelier {}: {said}", args.join(" "));
        said
    };
    assert!(run(&["sift", "videos", "--search", "village"]).contains("yt:chatted001"));
    assert!(run(&["sift", "transcript", "yt:chatted001"]).contains("0:04 Then they fell again."));
    assert!(run(&["sift", "show", "yt:chatted001"]).contains("Prices rose in spring"));
    run(&["sift", "rate", "yt:chatted001", "like"]);
    assert_eq!(app.get("videos/yt:chatted001").await["rating"], 1);
    run(&["sift", "topic", "add", "Railways", "--notes", "Freight only"]);
    assert_eq!(app.get("topics").await[1]["notes"], "Freight only");
    app.disable().await;
    let (worked, said) = command(&app, &here, &["sift", "videos"]);
    assert!(!worked && said.contains("Sift is disabled"), "{said}");
}

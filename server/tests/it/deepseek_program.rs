//! Atelier downloads DeepSeek's official program the first time it is needed,
//! in the version it names, and runs no other file in its place.
use crate::agy_app::{eventually, text, write};
use crate::deepseek_app::{app_without_the_program, DeepSeek};
use crate::deepseek_service::{Download, FIRST};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The official file, cut off once on the way.
async fn official(cut_after: Option<usize>, signed_in: bool) -> DeepSeek {
    app_without_the_program(signed_in, |program| Download { row: program.row.clone(), file: program.package.clone(), cut_after }).await
}

/// How often the file was asked for, and from which place in it.
fn downloads(app: &DeepSeek) -> Vec<Value> {
    app.service.asked_of("/program.whl").iter().map(|asked| asked["range"].clone()).collect()
}

/// What Atelier has of the program on the disk.
fn kept(app: &DeepSeek) -> Vec<PathBuf> {
    let mut folders = vec![app.root.join("data")];
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for path in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()) {
            if path.is_dir() {
                folders.push(path);
            } else if path.metadata().is_ok_and(|about| about.len() > 1_000_000) && path.file_name().unwrap().to_string_lossy().contains("deepseek") {
                found.push(path);
            }
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn looking_at_the_accounts_downloads_nothing() {
    let app = official(None, false).await;
    app.about().await;
    assert_eq!(app.standing("system").await["signedIn"], false);
    app.usage("system").await;
    let offered = app.command(json!({"type": "provider.models", "provider": "deepseek", "profileId": null})).await;
    assert_eq!(offered["models"], json!([]));
    assert!(offered["reason"].as_str().unwrap_or_default().contains("is not downloaded yet"), "an empty list says why: {offered}");
    app.get("/api/providers/updates?refresh=true").await;
    assert!(downloads(&app).is_empty(), "a hundred megabytes for a list");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_first_sign_in_downloads_it_and_goes_on_after_a_cut() {
    let app = official(Some(20_000_000), false).await;
    app.step("start", "system", json!({})).await;
    let mut said = String::new();
    eventually("the question how to sign in", async || {
        let now = app.step("read", "system", json!({})).await;
        assert_ne!(now["state"], "failed", "{now}");
        said += now["said"].as_str().unwrap_or_default();
        now["state"] == "choose"
    }).await;
    assert!(said.contains("Downloading"), "it says what takes so long: {said}");
    let asked = downloads(&app);
    assert_eq!((asked.len(), &asked[0]), (2, &Value::Null), "{asked:?}");
    assert!(asked[1].as_str().is_some_and(|range| range.starts_with("bytes=") && range != "bytes=0-"), "it goes on where it was cut: {asked:?}");
    app.step("cancel", "system", json!({})).await;

    app.sign_in_with_key("system", FIRST).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-GREP marzipan").await;
    let found = chat.event("tool.completed").await;
    assert!(found["ok"] == true && found["output"].as_str().unwrap().contains("notes.txt"), "with its search tool: {found}");
    chat.rest().await;
    assert_eq!(downloads(&app).len(), 2, "it is downloaded once");
}

/// The user signed in with the same program in the terminal.
#[tokio::test(flavor = "multi_thread")]
async fn the_first_chats_download_it_once() {
    let app = official(None, true).await;
    let (mut one, mut other) = tokio::join!(app.chat(), app.chat());
    for chat in [&mut one, &mut other] {
        chat.send("SCENE-HELLO").await;
    }
    for chat in [&mut one, &mut other] {
        assert_eq!(text(&chat.rest().await), "Hello from DeepSeek.");
    }
    assert_eq!(downloads(&app).len(), 1);
}

/// The page gives up on an answer after ten seconds, so a chat opens before
/// its program is here.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_says_how_far_the_download_is_and_keeps_what_is_written_meanwhile() {
    let app = official(None, true).await;
    app.service.stop_halfway(true);
    let asked = Instant::now();
    let mut chat = app.chat_with(json!({"brief": {"text": "First"}})).await;
    chat.send("Second").await;
    assert!(asked.elapsed() < Duration::from_secs(5), "{:?}", asked.elapsed());
    loop {
        let now = chat.event("session.state").await;
        assert_eq!(now["state"], "starting", "{now}");
        assert_eq!(now["label"], "Downloading DeepSeek Harness", "{now}");
        let far = now["detail"].as_str().unwrap();
        assert!(far.ends_with(" MB"), "{now}");
        if !far.starts_with("0 of") {
            break;
        }
    }
    let waiting = app.drawn(&chat.id).await["queued"].clone();
    let texts: Vec<_> = waiting.as_array().unwrap().iter().map(|queued| queued["text"].clone()).collect();
    assert_eq!(texts, ["First", "Second"]);

    // Stopped, no agent runs. The chat keeps them, and the next message goes on with the download.
    chat.command("session.stop", json!({})).await;
    eventually("the chat closed", async || app.saved(&chat.id).await["state"] == "dormant").await;
    chat.send("SCENE-HELLO").await;
    app.service.stop_halfway(false);
    // The program is large, so a busy computer needs a while to unpack it.
    let started = async {
        while ["dormant", "starting"].contains(&app.saved(&chat.id).await["state"].as_str().unwrap()) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(60), started).await.expect("the program never started");
    let answers = async || app.drawn(&chat.id).await["items"].as_array().unwrap().iter()
        .filter(|item| item["role"] == "assistant").count();
    eventually("every message answered", async || answers().await == 3).await;
    assert_eq!(downloads(&app).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_is_not_the_official_one_is_refused() {
    let app = app_without_the_program(false, |program| {
        let file = std::env::temp_dir().join(format!("not-deepseek-{}", uuid::Uuid::new_v4()));
        write(&file, &"x".repeat(2_000_000));
        let mut row = program.row.clone();
        row["bytes"] = json!(2_000_000);
        Download { row, file, cut_after: None }
    }).await;
    app.step("start", "system", json!({})).await;
    let ended = app.step_at("system", "failed").await;
    assert!(ended["said"].as_str().unwrap().contains("checksum"), "{ended}");
    assert!(kept(&app).is_empty(), "{:?}", kept(&app));
    app.service.forget_the_download();
}

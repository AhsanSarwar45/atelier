//! The speech program: its own process, its own memory limit.
use super::*;

/// The speech program's process, if one runs.
fn program(app: &Sift) -> Option<u32> {
    let listed = Command::new("ps").args(["-eo", "pid=,args="]).output().unwrap();
    let data = app.folder("data").display().to_string();
    String::from_utf8_lossy(&listed.stdout).lines()
        .find(|line| line.contains(&data) && line.contains("atelier-speech") && !line.contains("systemd-run"))
        .and_then(|line| line.split_whitespace().next()?.parse().ok())
}

/// The file `name` of the control group of a process.
fn control(pid: u32, name: &str) -> String {
    let group = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap();
    std::fs::read_to_string(format!("/sys/fs/cgroup{}/{name}", group.trim().rsplit("::").next().unwrap())).unwrap().trim().to_string()
}

fn silent(ids: &[&str]) -> Value {
    json!({"videos": ids.iter().map(|id| (id.to_string(), json!({"captions": null, "language": "zh"}))).collect::<serde_json::Map<_, _>>()})
}

/// given: a video without captions
/// when: it is transcribed, and then 5 minutes pass without work
/// then: the program is started for the job and uses no memory afterwards
#[tokio::test(flavor = "multi_thread")]
async fn it_stops_after_five_minutes_without_work() {
    let app = sift(silent(&["silent0001"])).await;
    assert_eq!(program(&app), None, "started before there was work");
    app.put("settings", json!({"searchMinutes": 0})).await;
    app.topic("Economy", &["silent0001"]).await;
    app.scored("yt:silent0001").await;
    app.until("videos/yt:silent0001", "its last work, the sound report, is done", |now| now["soundReport"].is_object()).await;
    assert!(program(&app).is_some());
    app.later(240.0, 1.0);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(program(&app).is_some(), "stopped before the 5 minutes were over");
    app.later(70.0, 1.0);
    let begun = Instant::now();
    while program(&app).is_some() {
        assert!(begun.elapsed() < Duration::from_secs(10), "still running after 5 minutes without work");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// given: a speech program that ends on an error for every recording
/// when: a video without captions and one with captions are scored
/// then: Atelier continues, the first is Failed after two tries with the reason, and the second is scored
#[tokio::test(flavor = "multi_thread")]
async fn an_error_in_it_fails_only_its_job() {
    let app = sift_with(silent(&["silent0002"]), &[("ATELIER_SIFT_TEST_SPEECH_ENDS", "1")]).await;
    let before = app.pid();
    app.topic("Economy", &["silent0002", "captions02"]).await;
    app.scored("yt:captions02").await;
    let failed = app.until("videos/yt:silent0002", "it fails", |now| now["status"] == "failed").await;
    assert!(failed["error"].as_str().unwrap().contains("Speech recognition"), "{failed}");
    assert_eq!(app.pid(), before);
    assert_eq!(app.get("status").await["failed"], 1);
}

/// given: a running speech program
/// when: its control group is read, and Atelier is killed
/// then: it is outside Atelier's group with a limit of 3 GB and no swap, and it ends with Atelier
#[tokio::test(flavor = "multi_thread")]
async fn it_has_its_own_memory_limit_and_ends_with_atelier() {
    let mut app = sift(json!({"speechSeconds": 20, "videos": silent(&["silent0003"])["videos"]})).await;
    app.topic("Economy", &["silent0003"]).await;
    app.until_asked(json!({"kind": "speech"}), 1).await;
    let speech = program(&app).expect("the speech program runs");
    let group = |pid: u32| std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap();
    assert_ne!(group(speech), group(app.pid()));
    assert_eq!((control(speech, "memory.max"), control(speech, "memory.swap.max")), ("3221225472".into(), "0".into()));
    app.stop();
    let begun = Instant::now();
    while Path::new(&format!("/proc/{speech}")).exists() {
        assert!(begun.elapsed() < Duration::from_secs(10), "the speech program outlives Atelier");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// given: a running speech program, and an Atelier update that brings a new one
/// when: the next video without captions is transcribed
/// then: the new program is downloaded and used for it
#[tokio::test(flavor = "multi_thread")]
async fn an_update_replaces_it_before_the_next_job() {
    let mut app = sift(silent(&["silent0004", "silent0005"])).await;
    app.topic("Economy", &["silent0004"]).await;
    app.scored("yt:silent0004").await;
    let loads = app.asked(json!({"kind": "http", "host": "files", "path": "/atelier-speech"})).await.len();
    app.stop();
    app.world(json!({"speechVersion": "2", "search": {"*": ["silent0005"]}})).await;
    app.restart();
    app.post("search", json!({})).await;
    app.scored("yt:silent0005").await;
    assert_eq!(app.asked(json!({"kind": "http", "host": "files", "path": "/atelier-speech"})).await.len(), loads + 1);
    let used = app.asked(json!({"kind": "speech", "do": "recognise"})).await;
    assert_eq!((&used[0]["version"], &used.last().unwrap()["version"]), (&json!("1"), &json!("2")));
}

/// given: English audio for which the voice is being separated
/// when: the player drops that request, as it does when the user jumps to another place
/// then: the same process answers the next request, so no model is loaded again
#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_request_does_not_end_it() {
    let app = sift(json!({"videos": {"dropped001": {"language": "zh"}}})).await;
    app.topic("Economy", &["dropped001"]).await;
    app.until("videos/yt:dropped001", "it is translated", |now| now["subtitleStatus"] == "done").await;
    let piece = |number: u32| reqwest::Client::new().get(format!("http://127.0.0.1:{}/api/sift/videos/yt:dropped001/english/1/{number}", app.port));
    assert_eq!(piece(0).send().await.unwrap().status(), 200);
    let first = program(&app).expect("the speech program runs");
    app.world(json!({"speechSeconds": 1.5})).await;
    let answered = app.asked(json!({"kind": "speech"})).await.len();
    let dropped = tokio::spawn(piece(2).send());
    app.until_asked(json!({"kind": "speech"}), answered + 1).await;
    dropped.abort();
    app.world(json!({"speechSeconds": 0})).await;
    assert_eq!(piece(1).send().await.unwrap().status(), 200);
    assert_eq!(program(&app), Some(first), "another process was started");
}

/// given: a video whose speech must be recognised, while the user listens to English audio
/// when: the user has asked for a piece, and then for a minute for none
/// then: the recognition begins only after that minute
#[tokio::test(flavor = "multi_thread")]
async fn the_background_waits_while_the_user_needs_it() {
    let app = sift(json!({"videos": {"heard00001": {"language": "zh"}, "silent0007": {"captions": null, "language": "zh"}}})).await;
    app.topic("Economy", &["heard00001"]).await;
    app.until("videos/yt:heard00001", "its last work, the sound report, is done", |now| now["soundReport"].is_object()).await;
    app.later(0.0, 1.0);
    let piece = reqwest::get(format!("http://127.0.0.1:{}/api/sift/videos/yt:heard00001/english/1/0", app.port)).await.unwrap();
    assert_eq!(piece.status(), 200);
    app.world(json!({"search": {"*": ["silent0007"]}})).await;
    app.post("search", json!({})).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let recognised = json!({"kind": "speech", "do": "recognise"});
    assert!(app.asked(recognised.clone()).await.is_empty(), "it began while the user needed the program");
    app.later(60.0, 20.0);
    app.until_asked(recognised, 1).await;
}

//! The switch, the downloads and the data.
use super::*;

/// given: a new install
/// when: Atelier runs and nobody enables Sift
/// then: it sends no request, writes no Sift folder, starts no process and lists no Sift project
#[tokio::test(flavor = "multi_thread")]
async fn nothing_happens_in_a_new_install() {
    let app = atelier(json!({})).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(app.asked(json!({"kind": "http"})).await, Vec::<Value>::new());
    assert!(!app.folder("data/sift").exists());
    assert_eq!(app.own_processes(), Vec::<String>::new());
    let projects = app.get("/api/projects").await;
    assert_eq!(projects.as_array().unwrap().len(), 0, "{projects}");
}

/// given: Sift is disabled
/// when: one of its routes is requested
/// then: the answer is 404 with the code sift_disabled, and the database stays closed
#[tokio::test(flavor = "multi_thread")]
async fn a_disabled_sift_answers_404() {
    let app = atelier(json!({})).await;
    assert_eq!(app.switch().await["enabled"], false);
    for path in ["status", "videos", "topics", "settings"] {
        let (status, answer) = app.ask("GET", path, Value::Null).await;
        assert_eq!((status, &answer["code"]), (404, &json!("sift_disabled")), "{path}: {answer}");
    }
    assert!(!app.folder("data/sift/sift.db").exists());
}

/// given: Sift was used and is disabled again
/// when: its processes, routes, jobs, database and project are looked at
/// then: nothing of it is left running or listed
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_left_running_after_disabling() {
    let app = sift(json!({"speechSeconds": 20, "videos": {"silent0001": {"captions": null}}})).await;
    app.topic("Economy", &["silent0001"]).await;
    app.until_asked(json!({"kind": "speech"}), 1).await;
    app.disable().await;
    let begun = Instant::now();
    while !app.own_processes().is_empty() {
        assert!(begun.elapsed() < Duration::from_secs(5), "still running after 5 s: {:?}", app.own_processes());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(app.ask("GET", "status", Value::Null).await.0, 404);
    let open = std::fs::read_dir(format!("/proc/{}/fd", app.pid())).unwrap().flatten()
        .filter_map(|one| std::fs::read_link(one.path()).ok()).filter(|file| file.to_string_lossy().contains("sift.db")).count();
    assert_eq!(open, 0, "sift.db stays open");
    assert!(!app.get("/api/projects").await.to_string().contains("Sift"));
    let before = app.asked(json!({})).await.len();
    app.later(7200.0, 20.0);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(app.asked(json!({})).await.len(), before, "requests after disabling");
}

/// given: a new install
/// when: the settings are opened, and then Sift is enabled
/// then: the size of every download is stated before the first byte is requested
#[tokio::test(flavor = "multi_thread")]
async fn the_size_is_stated_before_the_first_byte() {
    let app = atelier(json!({})).await;
    let offered = app.switch().await;
    assert!(offered["download"]["bytes"].as_u64().is_some_and(|bytes| bytes > 3_000_000), "{offered}");
    assert!(offered["download"]["disk"].as_u64() >= offered["download"]["bytes"].as_u64(), "{offered}");
    assert_eq!(app.asked(json!({"kind": "http", "host": "files"})).await.len(), 0);
    app.enable().await;
    app.until("status", "Sift is ready", |now| now["install"]["state"] == "ready").await;
    assert!(!app.asked(json!({"kind": "http", "host": "files"})).await.is_empty());
}

/// given: a connection that ends after 1 MB of a file
/// when: Sift is enabled
/// then: the rest is requested from that byte on, and the file is used
#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_download_continues() {
    let app = sift(json!({"cut": {"recognition": 1_000_000}})).await;
    let asked = app.asked(json!({"kind": "http", "host": "files", "path": "/recognition"})).await;
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(asked[1]["range"], "bytes=1000000-", "{asked:?}");
}

/// given: a download server that sends a wrong yt-dlp
/// when: Sift is enabled
/// then: the state is Failed and names yt-dlp, and the file is never started
#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_checksum_is_never_used() {
    let app = atelier(json!({"corrupt": ["yt-dlp"]})).await;
    app.enable().await;
    let now = app.until("status", "the download fails", |now| now["install"]["state"] == "failed").await;
    assert_eq!(now["install"]["item"], "yt-dlp", "{now}");
    assert_eq!(app.asked(json!({"kind": "yt-dlp"})).await.len(), 0);
    app.world(json!({"corrupt": []})).await;
    app.post("/api/settings/sift/retry", json!({})).await;
    app.until("status", "Try again works", |now| now["install"]["state"] == "ready").await;
}

/// given: a topic and a rated video
/// when: Sift is disabled and enabled again
/// then: both are still there, and nothing is downloaded a second time
#[tokio::test(flavor = "multi_thread")]
async fn the_data_survives_disabling() {
    let app = sift(json!({})).await;
    app.topic("Economy", &["keep000001"]).await;
    app.scored("yt:keep000001").await;
    app.patch("videos/yt:keep000001", json!({"rating": 1})).await;
    let downloads = app.asked(json!({"kind": "http", "host": "files"})).await.len();
    app.disable().await;
    app.enable().await;
    app.until("status", "Sift is ready", |now| now["install"]["state"] == "ready").await;
    assert_eq!(app.get("topics").await[0]["name"], "Economy");
    assert_eq!(app.get("videos/yt:keep000001").await["rating"], 1);
    assert_eq!(app.asked(json!({"kind": "http", "host": "files"})).await.len(), downloads);
}

/// given: Sift with data, beside the old app's folder
/// when: its data is deleted
/// then: this is refused while Sift is enabled, the size is stated first, and only Sift's own folder and project are removed
#[tokio::test(flavor = "multi_thread")]
async fn deleting_the_data_removes_only_the_data() {
    let app = sift(json!({})).await;
    drop(app.old_app());
    app.topic("Economy", &["gone000001"]).await;
    app.scored("yt:gone000001").await;
    assert_eq!(app.ask("DELETE", "/api/settings/sift", Value::Null).await.0, 409);
    app.disable().await;
    let offered = app.switch().await;
    assert!(offered["data"]["bytes"].as_u64().unwrap() > 0 && offered["data"]["chats"] == 0, "{offered}");
    let kept: Vec<_> = std::fs::read_dir(app.folder("data")).unwrap().flatten().map(|one| one.file_name()).filter(|name| name != "sift").collect();
    app.ask("DELETE", "/api/settings/sift", Value::Null).await;
    assert!(!app.folder("data/sift").exists());
    for name in kept {
        assert!(app.folder("data").join(&name).exists(), "{name:?} was removed");
    }
    assert!(app.folder("xdg/sift/sift.db").exists() && app.folder("xdg/sift/cache/clip.bin").exists());
    assert!(!app.get("/api/projects?include_archived=true").await.to_string().contains("Sift"));
}

/// given: a computer without ffmpeg
/// when: Sift is enabled
/// then: the state is Needs something and names ffmpeg with what does not work, and scoring from captions works
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_ffmpeg_is_named() {
    let tools = tempfile::tempdir().unwrap();
    for tool in ["python3", "bash", "env", "git", "dirname", "ps", "systemd-run", "systemctl"] {
        let found = Command::new("which").arg(tool).output().unwrap();
        let found = String::from_utf8_lossy(&found.stdout).trim().to_string();
        if !found.is_empty() {
            std::os::unix::fs::symlink(found, tools.path().join(tool)).unwrap();
        }
    }
    let app = atelier_with(json!({}), &[("PATH", tools.path().to_str().unwrap())]).await;
    app.enable().await;
    let now = app.until("status", "ffmpeg is named", |now| now["install"]["state"] == "needs").await;
    let missing = &now["install"]["missing"][0];
    assert_eq!(missing["name"], "ffmpeg", "{now}");
    assert!(missing["without"].as_str().is_some_and(|text| !text.is_empty()), "{now}");
    app.topic("Economy", &["captions01"]).await;
    app.scored("yt:captions01").await;
}

/// given: another website that the user has open
/// when: it asks Sift's routes or its switch for something
/// then: the request is refused
#[tokio::test(flavor = "multi_thread")]
async fn another_website_is_refused() {
    let app = sift(json!({})).await;
    app.topic("Economy", &["private001"]).await;
    for path in ["status", "videos", "videos/yt:private001/manifest"] {
        let answer = reqwest::Client::new().get(format!("http://127.0.0.1:{}/api/sift/{path}", app.port)).header("Sec-Fetch-Site", "cross-site").send().await.unwrap();
        assert_eq!(answer.status(), 403, "{path}");
    }
    let answer = reqwest::Client::new().put(format!("http://127.0.0.1:{}/api/settings/sift", app.port))
        .header("Origin", "https://example.com").json(&json!({"enabled": false})).send().await.unwrap();
    assert_eq!(answer.status(), 403);
}

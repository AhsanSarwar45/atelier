//! RuTube over the addresses of its own pages, without an account or a browser.
use super::*;

const ONE: &str = "aa000000000000000000000000000001";
const TWO: &str = "aa000000000000000000000000000002";

/// One result of a list. `more` names what differs.
fn row(id: &str, more: Value) -> Value {
    let mut made = json!({"id": id});
    made.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    made
}

/// A world in which only RuTube finds something.
fn site(results: Value, more: Value) -> Value {
    let mut rutube = json!({"results": results});
    rutube.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    json!({"rutube": rutube, "search": {"*": []}})
}

async fn topic(app: &Sift) {
    app.post("topics", json!({"name": "Economy", "notes": ""})).await;
}

fn queries(asked: &[Value]) -> Vec<&str> {
    asked.iter().map(|one| one["query"].as_str().unwrap()).collect()
}

/// given: a search result with an ordinary video, a live stream, a sold video and a sound recording
/// when: a topic is searched
/// then: only the ordinary one is found, with its creator, date, length and views, and the search names a period
#[tokio::test(flavor = "multi_thread")]
async fn a_search_reads_the_list() {
    let results = json!([
        row(ONE, json!({"title": "Цены на рис", "duration": 3723, "publication_ts": "2026-12-11T23:30:00"})),
        row(TWO, json!({"is_livestream": true})), row("aa000000000000000000000000000003", json!({"is_paid": true})), row("aa000000000000000000000000000004", json!({"is_audio": true})),
    ]);
    let app = sift(site(results, json!({}))).await;
    app.put("settings", json!({"paused": true})).await;
    topic(&app).await;
    let video = app.until(&format!("videos/rt:{ONE}"), "it is found", |now| now["site"] == "rutube").await;
    assert_eq!(
        (&video["title"], &video["duration"], &video["views"], &video["published"], &video["creator"], &video["channel"]),
        (&json!("Цены на рис"), &json!(3723), &json!(14140), &json!("2026-12-11"), &json!("rt:77"), &json!("Maker")), "{video}");
    assert_eq!(app.get("videos?view=all").await["total"], 1);
    let asked = app.until_asked(json!({"kind": "http", "host": "rutube.ru", "path": "/api/search/video/"}), 1).await;
    assert!(queries(&asked).iter().any(|query| query.contains("created=")), "{asked:?}");
}

/// given: a creator with a good reputation
/// when: an hour later new uploads are looked for
/// then: the creator's own list is read, and the new video in it is added
#[tokio::test(flavor = "multi_thread")]
async fn new_uploads_of_a_creator_are_found() {
    let app = sift(site(json!([row(ONE, json!({}))]), json!({}))).await;
    topic(&app).await;
    app.scored(&format!("rt:{ONE}")).await;
    app.patch(&format!("videos/rt:{ONE}"), json!({"rating": 1})).await;
    let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S").to_string();
    app.world(json!({"rutube": {"uploads": {"77": [row(TWO, json!({"publication_ts": now}))]}}})).await;
    app.an_hour_later().await;
    let video = app.until(&format!("videos/rt:{TWO}"), "the upload is found", |now| now["site"] == "rutube").await;
    assert_eq!(video["foundBy"], "uploads", "{video}");
}

/// given: a scored video, which RuTube serves in pieces of its own
/// when: its manifest and what the manifest names are requested
/// then: every quality and the sound are there as MP4 from Atelier's own addresses, also where the numbers of the pieces have gaps
#[tokio::test(flavor = "multi_thread")]
async fn it_plays_from_pieces() {
    let app = sift(site(json!([row(ONE, json!({}))]), json!({}))).await;
    topic(&app).await;
    app.scored(&format!("rt:{ONE}")).await;
    let manifest = app.get(&format!("videos/rt:{ONE}/manifest")).await.as_str().unwrap().to_string();
    for height in ["144", "476", "720", "1080"] {
        assert!(manifest.contains(&format!("height=\"{height}\"")), "{manifest}");
    }
    assert!(!manifest.contains("rtbcdn") && !manifest.contains("rutube.ru"), "{manifest}");
    // A key frame every 5 seconds gives 6 pictures' pieces, and the sound is cut at 2, 4, 8, … seconds.
    assert!(manifest.contains("<S t=\"0\" d=\"5000\" r=\"5\"/>") && manifest.contains("<S t=\"0\" d=\"2000\" r=\"1\"/><S t=\"4000\" d=\"4000\" r=\"5\"/><S t=\"28000\" d=\"2000\" r=\"0\"/>"), "{manifest}");
    let get = |track: &str, piece: &str| reqwest::get(format!("http://127.0.0.1:{}/api/sift/videos/rt:{ONE}/media/1/{track}/{piece}", app.port));
    let (picture, sound) = (format!("{ONE}-720"), format!("{ONE}-1080-sound"));
    for (track, mime, pieces) in [(&picture, "video/mp4", 6), (&sound, "audio/mp4", 9)] {
        let head = get(track, "init").await.unwrap();
        assert_eq!((head.status().as_u16(), head.headers()["content-type"].to_str().unwrap()), (200, mime));
        let mut whole = head.bytes().await.unwrap().to_vec();
        for piece in 0..pieces {
            let answer = get(track, &piece.to_string()).await.unwrap();
            assert_eq!(answer.status(), 200, "{track} {piece}");
            whole.extend(answer.bytes().await.unwrap());
        }
        for piece in [pieces.to_string(), "x".into()] {
            assert_eq!(get(track, &piece).await.unwrap().status(), 404, "{track} {piece}");
        }
        let file = app.folder("whole.mp4");
        std::fs::write(&file, whole).unwrap();
        let read = Command::new("ffprobe").args(["-v", "error", "-show_entries", "packet=pts_time", "-of", "csv=p=0"]).arg(&file).output().unwrap();
        let mut times: Vec<f64> = String::from_utf8_lossy(&read.stdout).lines().filter_map(|line| line.trim_matches(',').parse().ok()).collect();
        times.sort_by(f64::total_cmp);
        let (first, last) = (times[0], times[times.len() - 1]);
        let widest = times.windows(2).map(|two| two[1] - two[0]).fold(0.0, f64::max);
        // RuTube's server counts the delay of the first picture twice; here it is only there once.
        assert!(first < 0.1 && last > 29.9 && widest < 0.05, "{track}: from {first} to {last}, widest gap {widest}; {}", String::from_utf8_lossy(&read.stderr));
    }
    // All of it as one file does not exist.
    assert_eq!(app.ask("GET", &format!("videos/rt:{ONE}/media/1/{picture}"), Value::Null).await.0, 404);
}

/// given: a video whose first server refuses, while the second one has only the playlists
/// when: the first server works again
/// then: a piece that could not be had before arrives
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_refuses_is_asked_again() {
    let app = sift(site(json!([row(ONE, json!({}))]), json!({}))).await;
    topic(&app).await;
    app.scored(&format!("rt:{ONE}")).await;
    app.world(json!({"rutube": {"deadServers": ["river-3-301"]}})).await;
    let path = format!("videos/rt:{ONE}/media/1/{ONE}-1080/2");
    let (status, answer) = app.ask("GET", &path, Value::Null).await;
    assert!(status >= 400 && answer["error"].is_string(), "{status} {answer}");
    app.world(json!({"rutube": {"deadServers": []}})).await;
    assert_eq!(app.ask("GET", &path, Value::Null).await.0, 200);
}

/// given: two videos with RuTube's automatic captions in Russian, one of them also with the uploader's in English
/// when: they are scored
/// then: their language is Russian, the readings get the Russian captions, and no speech is recognised
#[tokio::test(flavor = "multi_thread")]
async fn its_captions_are_used() {
    let captions = json!({ONE: {"en": [[0, 4, "Prices rose"]], "ru": [[0.5, 4, "Весной цены выросли."], [4, 9.25, "Зарплаты тоже."]]}, TWO: {"ru": [[1, 3, "Само распознано."]]}});
    let app = sift(site(json!([row(ONE, json!({})), row(TWO, json!({}))]), json!({"captions": captions, "own": ["en"]}))).await;
    topic(&app).await;
    let video = app.scored(&format!("rt:{ONE}")).await;
    assert_eq!(video["language"], "ru", "{video}");
    app.scored(&format!("rt:{TWO}")).await;
    let readings = app.asked(json!({"kind": "ai", "step": "reading"})).await;
    for words in ["Весной цены выросли.", "Само распознано."] {
        assert!(readings.iter().any(|one| one["text"].as_str().unwrap().contains(words)), "{words}");
    }
    assert!(!readings.iter().any(|one| one["text"].as_str().unwrap().contains("Prices rose")));
    assert_eq!(app.asked(json!({"kind": "speech", "do": "recognise"})).await.len(), 0);
}

/// given: a video without captions
/// when: it is scored
/// then: its sound is put together from the pieces and recognised, and frames of it are shown to the AI
#[tokio::test(flavor = "multi_thread")]
async fn a_video_without_captions_is_transcribed() {
    let app = sift(site(json!([row(ONE, json!({}))]), json!({}))).await;
    topic(&app).await;
    app.scored(&format!("rt:{ONE}")).await;
    assert_eq!(app.asked(json!({"kind": "speech", "do": "recognise"})).await.len(), 1);
    assert_eq!(app.asked(json!({"kind": "ai", "step": "score"})).await[0]["images"].as_array().unwrap().len(), 12);
    app.until(&format!("videos/rt:{ONE}"), "its sound is judged", |now| now["soundReport"].is_object()).await;
}

/// given: a video that its uploader removed after it was found
/// when: it is scored
/// then: it is Failed with RuTube's reason
#[tokio::test(flavor = "multi_thread")]
async fn a_removed_video_says_why() {
    let app = sift(site(json!([row(ONE, json!({}))]), json!({"closed": {ONE: "Video was deleted by its author"}}))).await;
    topic(&app).await;
    let video = app.until(&format!("videos/rt:{ONE}"), "it fails", |now| now["status"] == "failed").await;
    assert_eq!(video["error"], "RuTube: Video was deleted by its author");
}

/// given: RuTube refuses, or answers in an unknown form
/// when: the background searches
/// then: the status says which of the two it is, and the other sites go on
#[tokio::test(flavor = "multi_thread")]
async fn trouble_with_it_is_shown() {
    for (what, state) in [(json!({"refuse": 429}), "refusing"), (json!({"unreadable": ["search"]}), "unreadable")] {
        let app = sift(site(json!([row(ONE, json!({}))]), what)).await;
        topic(&app).await;
        let now = app.until("status", "the trouble is shown", |now| now["sources"]["rutube"]["state"] == state).await;
        assert_eq!((&now["sources"]["youtube"]["state"], &now["sources"]["bilibili"]["state"]), (&json!("ok"), &json!("ok")), "{now}");
    }
}

/// given: RuTube needs no account
/// when: the accounts are listed, and cookies for RuTube are sent
/// then: it is not among them, and the cookies are refused
#[tokio::test(flavor = "multi_thread")]
async fn it_takes_no_account() {
    let app = sift(json!({})).await;
    assert_eq!(app.get("accounts").await.as_object().unwrap().keys().collect::<Vec<_>>(), ["youtube", "bilibili"]);
    let cookies = json!({"cookies": "# Netscape HTTP Cookie File\n.rutube.ru\tTRUE\t/\tTRUE\t1999999999\tsession\tsecret\n"});
    assert_eq!(app.ask("PUT", "accounts/rutube", cookies).await.0, 404);
}

/// given: a database from before RuTube, with a topic whose search plan has no phrases for it
/// when: this version starts, and starts once more
/// then: the topic gets one new plan, and RuTube is searched
#[tokio::test(flavor = "multi_thread")]
async fn an_older_database_gets_a_new_plan() {
    let mut app = sift(site(json!([row(ONE, json!({}))]), json!({}))).await;
    app.put("settings", json!({"paused": true})).await;
    topic(&app).await;
    app.until(&format!("videos/rt:{ONE}"), "it is found", |now| now["site"] == "rutube").await;
    app.stop();
    {
        let db = rusqlite::Connection::open(app.folder("data/sift/sift.db")).unwrap();
        db.execute_batch("DELETE FROM phrase WHERE site = 'rutube'; UPDATE phrase SET runs = 1; DELETE FROM video; DELETE FROM searched WHERE site = 'rutube'; PRAGMA user_version = 1;").unwrap();
    }
    let plans = app.asked(json!({"kind": "ai", "step": "plan"})).await.len();
    app.restart();
    app.until(&format!("videos/rt:{ONE}"), "it is found again", |now| now["site"] == "rutube").await;
    app.restart();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(app.asked(json!({"kind": "ai", "step": "plan"})).await.len(), plans + 1);
}

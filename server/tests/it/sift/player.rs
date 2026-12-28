//! What the player asks the server for.
use super::*;

/// given: a scored video
/// when: its manifest and a byte range of a stream are requested by the video's ID
/// then: the manifest names every quality and only Atelier's own addresses, and the range arrives as asked
#[tokio::test(flavor = "multi_thread")]
async fn streams_are_requested_by_id() {
    let app = sift(json!({})).await;
    app.topic("Economy", &["stream0001"]).await;
    app.scored("yt:stream0001").await;
    let manifest = app.get("videos/yt:stream0001/manifest").await.as_str().unwrap().to_string();
    for height in ["144", "720", "1080"] {
        assert!(manifest.contains(&format!("height=\"{height}\"")), "{manifest}");
    }
    assert!(!manifest.contains("googlevideo"), "{manifest}");
    let answer = reqwest::Client::new().get(format!("http://127.0.0.1:{}/api/sift/videos/yt:stream0001/media/1/137", app.port)).header("Range", "bytes=1000-1999").send().await.unwrap();
    assert_eq!((answer.status().as_u16(), answer.headers()["content-range"].to_str().unwrap().split('/').next().unwrap()), (206, "bytes 1000-1999"));
    assert_eq!(answer.bytes().await.unwrap().len(), 1000);
}

/// given: Sift with one video
/// when: an unknown ID, an address and a video tag on another website ask for a stream
/// then: all are refused, and no request leaves for them
#[tokio::test(flavor = "multi_thread")]
async fn the_media_routes_refuse_everything_else() {
    let app = sift(json!({})).await;
    app.topic("Economy", &["refuse0001"]).await;
    app.scored("yt:refuse0001").await;
    // The sound is measured after the score, and its requests would be counted too.
    app.until("videos/yt:refuse0001", "the sound is measured", |now| !now["soundReport"].is_null()).await;
    app.get("videos/yt:refuse0001/manifest").await;
    let before = app.asked(json!({"kind": "http"})).await.len();
    for path in ["videos/yt:unknown0001/media/1/137", "videos/http%3A%2F%2F192.168.1.1%2F/media/1/137", "videos/yt:refuse0001/media/1/http%3A%2F%2F192.168.1.1%2F", "videos/yt:refuse0001/media/9/137"] {
        let (status, answer) = app.ask("GET", path, Value::Null).await;
        assert!(status == 404 || status == 400, "{path}: {status} {answer}");
    }
    for site in ["cross-site", "same-site"] {
        let answer = reqwest::Client::new().get(format!("http://127.0.0.1:{}/api/sift/videos/yt:refuse0001/media/1/137", app.port)).header("Sec-Fetch-Site", site).header("Sec-Fetch-Dest", "video").send().await.unwrap();
        assert_eq!(answer.status(), 403, "{site}");
    }
    let after = app.asked(json!({"kind": "http"})).await;
    assert_eq!(after.len(), before, "{:?}", &after[before..]);
}

/// given: a video whose links expire while it plays
/// when: the next range is requested
/// then: it arrives, from a new link
#[tokio::test(flavor = "multi_thread")]
async fn an_expired_link_is_replaced_during_playback() {
    let app = sift(json!({})).await;
    app.topic("Economy", &["expire0001"]).await;
    app.scored("yt:expire0001").await;
    let range = |first: u64| reqwest::Client::new().get(format!("http://127.0.0.1:{}/api/sift/videos/yt:expire0001/media/1/137", app.port)).header("Range", format!("bytes={first}-{}", first + 499_999)).send();
    let whole = range(0).await.unwrap().bytes().await.unwrap();
    app.world(json!({"expired": {"expire0001": app.asked(json!({"kind": "yt-dlp", "what": "lookup", "id": "expire0001"})).await.len()}})).await;
    let begun = Instant::now();
    let again = range(0).await.unwrap();
    assert_eq!(again.status(), 206);
    assert_eq!(again.bytes().await.unwrap(), whole);
    assert!(begun.elapsed() < Duration::from_secs(5), "{:?}", begun.elapsed());
}

/// given: a player that closes during a long download
/// when: the browser drops the request
/// then: the server stops the download too
#[tokio::test(flavor = "multi_thread")]
async fn closing_the_page_stops_the_download() {
    let app = sift(json!({"videos": {"closed0001": {"duration": 90}}})).await;
    app.topic("Economy", &["closed0001"]).await;
    app.scored("yt:closed0001").await;
    let mut answer = reqwest::get(format!("http://127.0.0.1:{}/api/sift/videos/yt:closed0001/media/1/137", app.port)).await.unwrap();
    answer.chunk().await.unwrap();
    drop(answer);
    let begun = Instant::now();
    while app.asked(json!({"kind": "gone"})).await.is_empty() {
        assert!(begun.elapsed() < Duration::from_secs(5), "the download continues");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// given: a video that the user watches
/// when: its position is saved, and later one at 90% of its length
/// then: it is under Continue watching with that position, and then under Watched
#[tokio::test(flavor = "multi_thread")]
async fn the_position_is_saved() {
    let mut app = sift(json!({"videos": {"place00001": {"duration": 100}}})).await;
    app.topic("Economy", &["place00001"]).await;
    app.scored("yt:place00001").await;
    app.post("videos/yt:place00001/position", json!({"seconds": 42.5})).await;
    app.restart();
    assert_eq!(app.get("videos/yt:place00001").await["position"], 42.5);
    assert_eq!(ids(&app.get("videos?view=library&filter=continue").await), ["yt:place00001"]);
    app.post("videos/yt:place00001/position", json!({"seconds": 90.5})).await;
    assert_eq!(ids(&app.get("videos?view=library&filter=watched").await), ["yt:place00001"]);
    assert_eq!(app.get("videos?view=library&filter=continue").await["total"], 0);
}

/// given: a video with segments at SponsorBlock
/// when: the player asks for them, with the default choices
/// then: they arrive with what to do for each category, and SponsorBlock got only the first characters of a hash
#[tokio::test(flavor = "multi_thread")]
async fn skip_segments_name_no_video_to_the_service() {
    let app = sift(json!({"segments": {"sponsor001": [["sponsor", 5.0, 9.0], ["filler", 12.0, 14.0]]}})).await;
    app.topic("Economy", &["sponsor001"]).await;
    app.scored("yt:sponsor001").await;
    let found = app.get("videos/yt:sponsor001/segments").await;
    let sponsor = found.as_array().unwrap().iter().find(|one| one["category"] == "sponsor").unwrap();
    assert_eq!((&sponsor["start"], &sponsor["end"], &sponsor["action"]), (&json!(5.0), &json!(9.0), &json!("skip")), "{found}");
    for asked in app.asked(json!({"kind": "http", "host": "sponsor.ajay.app"})).await {
        let prefix = asked["path"].as_str().unwrap().rsplit('/').next().unwrap();
        assert!(prefix.len() == 4 && !asked.to_string().contains("sponsor001"), "{asked}");
    }
}

//! Bilibili over ordinary HTTP, without a browser.
use super::*;

/// One result of the search page. `more` names what differs.
fn row(id: &str, more: Value) -> Value {
    let mut made = json!({"bvid": id, "title": format!("Video {id}"), "author": "Maker", "mid": 77, "length": "0:30", "views": 14140});
    made.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    made
}

fn site(results: Value) -> Value {
    json!({"bilibili": {"results": results}, "search": {"*": []}})
}

async fn topic(app: &Sift) {
    app.post("topics", json!({"name": "Economy", "notes": ""})).await;
}

/// given: a search page with three videos, one of them without a video ID
/// when: a topic is searched
/// then: the other two are found with the creator's ID, exact date, length and views, and no browser was started
#[tokio::test(flavor = "multi_thread")]
async fn a_search_reads_the_page() {
    let app = sift(site(json!([row("BV1search001", json!({"title": "<em class=\"keyword\">Rice</em> &amp; prices", "length": "1:02:03", "pubdate": 1_797_000_000})), row("BV1search002", json!({})), {"title": "An advert"}]))).await;
    app.put("settings", json!({"paused": true})).await;
    topic(&app).await;
    let video = app.until("videos/bl:BV1search001", "it is found", |now| now["id"] == "bl:BV1search001").await;
    assert_eq!((&video["title"], &video["duration"], &video["views"], &video["published"], &video["creator"]), (&json!("Rice & prices"), &json!(3723), &json!(14140), &json!("2026-12-11"), &json!("bl:77")), "{video}");
    assert_eq!(app.get("videos?view=all").await["total"], 2);
    let started = app.children().into_iter().map(|(_, args)| args).filter(|args| args.to_lowercase().contains("chrom")).count();
    assert_eq!(started, 0);
}

/// given: a search page whose data contains a call, and a page of an unknown form
/// when: a topic is searched
/// then: the call never runs, and the unknown page is shown as an error instead of an empty search
#[tokio::test(flavor = "multi_thread")]
async fn the_page_is_data_and_never_runs() {
    let app = sift(json!({"bilibili": {"results": [row("BV1danger01", json!({}))], "evil": true}, "search": {"*": []}})).await;
    app.put("settings", json!({"paused": true})).await;
    topic(&app).await;
    app.until_asked(json!({"kind": "http", "host": "search.bilibili.com"}), 1).await;
    app.world(json!({"bilibili": {"unreadable": ["search"], "evil": false}})).await;
    app.post("search", json!({})).await;
    let now = app.until("status", "the error is shown", |now| now["sources"]["bilibili"]["state"] == "unreadable").await;
    assert_eq!(app.asked(json!({"kind": "ran"})).await.len(), 0, "{now}");
}

/// given: a creator with a good reputation, and another creator with the same name
/// when: new uploads are looked for
/// then: only those of the first are added
#[tokio::test(flavor = "multi_thread")]
async fn another_creator_with_the_same_name_is_left_out() {
    let app = sift(site(json!([row("BV1liked0001", json!({"mid": 77}))]))).await;
    topic(&app).await;
    app.scored("bl:BV1liked0001").await;
    app.patch("videos/bl:BV1liked0001", json!({"rating": 1})).await;
    let now = chrono::Utc::now().timestamp();
    app.world(json!({"ai": {"firstLook": {}}, "bilibili": {"results": [row("BV1upload001", json!({"mid": 77, "pubdate": now})), row("BV1upload002", json!({"mid": 88, "pubdate": now}))]}})).await;
    let topics = app.get("topics").await;
    app.put(&format!("topics/{}", topics[0]["id"]), json!({"name": "Economy", "notes": "", "enabled": true})).await;
    app.an_hour_later().await;
    app.until("videos/bl:BV1upload001", "the upload is found", |now| now["id"] == "bl:BV1upload001").await;
    let uploads = app.asked(json!({"kind": "http", "host": "search.bilibili.com"})).await;
    assert!(uploads.iter().any(|one| one["query"].as_str().unwrap().contains("order=pubdate") && one["query"].as_str().unwrap().contains("Maker")), "{uploads:?}");
    // The other one may only come from an ordinary search, which marks it as such.
    let (_, other) = app.ask("GET", "videos/bl:BV1upload002", Value::Null).await;
    assert_ne!(other["foundBy"], "uploads", "{other}");
}

/// given: a video whose first server refuses
/// when: it plays
/// then: the bytes come from a spare server, which is tried first the next time
#[tokio::test(flavor = "multi_thread")]
async fn a_spare_server_takes_over() {
    let app = sift(json!({"bilibili": {"results": [row("BV1server001", json!({}))], "deadServers": ["upos-a"]}, "search": {"*": []}})).await;
    topic(&app).await;
    app.scored("bl:BV1server001").await;
    let range = |first: u64| reqwest::Client::new().get(format!("http://127.0.0.1:{}/api/sift/videos/bl:BV1server001/media/1/80", app.port)).header("Range", format!("bytes={first}-{}", first + 999)).send();
    let answer = range(0).await.unwrap();
    assert_eq!((answer.status().as_u16(), answer.bytes().await.unwrap().len()), (206, 1000));
    let before = app.asked(json!({"kind": "http", "host": "upos-a.bilivideo.com"})).await.len();
    assert_eq!(range(5000).await.unwrap().status(), 206);
    assert_eq!(app.asked(json!({"kind": "http", "host": "upos-a.bilivideo.com"})).await.len(), before, "the refusing server was asked again");
}

/// given: answers for details and streams that cannot be read
/// when: the video is opened
/// then: yt-dlp is asked, and the video plays
#[tokio::test(flavor = "multi_thread")]
async fn yt_dlp_is_the_fallback() {
    let app = sift(json!({"bilibili": {"results": [row("BV1fallback1", json!({}))], "unreadable": ["details", "streams"]}, "search": {"*": []}})).await;
    topic(&app).await;
    app.until("videos/bl:BV1fallback1", "it is found", |now| now["id"] == "bl:BV1fallback1").await;
    app.post("videos/bl:BV1fallback1/prepare", json!({"opened": true, "at": 0})).await;
    app.until_asked(json!({"kind": "yt-dlp", "what": "bilibili"}), 1).await;
    assert!(app.get("videos/bl:BV1fallback1/manifest").await.as_str().unwrap().contains("1080"));
}

/// given: Bilibili refuses with a success code and a voucher, or with status 412
/// when: the background searches
/// then: the status shows the refusal and the next attempt, and no request follows before it
#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_marked_as_a_success_is_shown() {
    for how in ["voucher", "412"] {
        let app = sift(json!({"bilibili": {"results": [row("BV1refused01", json!({}))], "refuse": how}, "search": {"*": []}})).await;
        topic(&app).await;
        let now = app.until("status", "the refusal is shown", |now| now["sources"]["bilibili"]["state"] == "refusing").await;
        assert!(now["sources"]["bilibili"]["retryAt"].is_string(), "{how}: {now}");
        assert_eq!(now["sources"]["youtube"]["state"], "ok", "{how}");
        let before = app.asked(json!({"kind": "http", "host": "search.bilibili.com"})).await.len();
        app.later(1500.0, 1.0);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(app.asked(json!({"kind": "http", "host": "search.bilibili.com"})).await.len(), before, "{how}");
    }
}

/// given: more topics and videos than one hour's requests can cover
/// when: the background works for two hours
/// then: no hour has more than 60 searches and lookups at Bilibili
#[tokio::test(flavor = "multi_thread")]
async fn the_background_keeps_to_its_requests() {
    let rows: Vec<Value> = (0..90).map(|at| row(&format!("BV1budget{at:03}"), json!({"mid": at}))).collect();
    let app = sift(site(json!(rows))).await;
    for at in 0..12 {
        app.post("topics", json!({"name": format!("Topic {at}"), "notes": ""})).await;
    }
    app.later(0.0, 300.0);
    tokio::time::sleep(Duration::from_secs(24)).await;
    // One lookup reads the details and the streams; the details are counted.
    let asked: Vec<f64> = app.asked(json!({"kind": "http"})).await.iter()
        .filter(|one| one["host"] == "search.bilibili.com" || one["path"].as_str().unwrap().ends_with("/view")).map(|one| one["at"].as_f64().unwrap()).collect();
    assert!(asked.len() > 60, "only {} requests in two hours", asked.len());
    for (first, begin) in asked.iter().enumerate() {
        let hour = asked[first..].iter().filter(|at| **at < begin + 3600.0).count();
        assert!(hour <= 60, "{hour} requests in one hour");
    }
}

/// given: an upload with three parts of 20, 10 and 15 seconds
/// when: it is opened
/// then: it is one video of 45 seconds whose manifest has the parts one after another, with a chapter for each
#[tokio::test(flavor = "multi_thread")]
async fn several_parts_are_one_timeline() {
    let app = sift(json!({"videos": {"BV1parts0001": {"parts": [20, 10, 15]}}, "bilibili": {"results": [row("BV1parts0001", json!({"length": "0:45"}))]}, "search": {"*": []}})).await;
    topic(&app).await;
    let video = app.scored("bl:BV1parts0001").await;
    assert_eq!((&video["duration"], video["parts"].as_array().unwrap().len()), (&json!(45), 3), "{video}");
    assert_eq!((&video["parts"][2]["start"], &video["parts"][2]["name"]), (&json!(30), &json!("Part 3")));
    let manifest = app.get("videos/bl:BV1parts0001/manifest").await.as_str().unwrap().to_string();
    assert_eq!(manifest.matches("<Period").count(), 3, "{manifest}");
    for part in 1..=3 {
        assert_eq!(app.ask("GET", &format!("videos/bl:BV1parts0001/media/{part}/80"), Value::Null).await.0, 200, "part {part}");
    }
}

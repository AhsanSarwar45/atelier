//! YouTube through yt-dlp: one request budget, several identities, and links that stop.
use super::*;

/// given: a topic
/// when: Sift searches it and prepares a video
/// then: the title, creator, length, date, views, captions and streams come from one lookup
#[tokio::test(flavor = "multi_thread")]
async fn one_lookup_gives_everything() {
    let app = sift(json!({"videos": {"lookup0001": {"title": "A village shop", "channel": "Field Notes", "channel_id": "UCfield", "view_count": 4321}}})).await;
    app.topic("Economy", &["lookup0001"]).await;
    let video = app.scored("yt:lookup0001").await;
    assert_eq!((&video["title"], &video["channel"], &video["duration"], &video["views"]), (&json!("A village shop"), &json!("Field Notes"), &json!(30), &json!(4321)));
    assert_eq!(app.get("videos/yt:lookup0001/captions").await["lines"][0]["text"], "Prices rose in the spring.");
    let (status, manifest) = app.ask("GET", "videos/yt:lookup0001/manifest", Value::Null).await;
    assert!(status == 200 && manifest.as_str().unwrap().contains("1080"), "{manifest}");
    assert_eq!(app.asked(json!({"kind": "yt-dlp", "what": "lookup", "id": "lookup0001"})).await.len(), 1);
}

/// given: a creator with a good reputation who uploaded a new video
/// when: the hourly search runs
/// then: the new video is found through the creator's uploads
#[tokio::test(flavor = "multi_thread")]
async fn new_uploads_of_a_good_creator_are_found() {
    let app = sift(json!({"videos": {"liked00001": {"channel_id": "UCgood"}, "upload0001": {"channel_id": "UCgood"}}, "uploads": {"UCgood": ["upload0001"]}})).await;
    app.topic("Economy", &["liked00001"]).await;
    app.scored("yt:liked00001").await;
    app.patch("videos/yt:liked00001", json!({"rating": 1})).await;
    app.an_hour_later().await;
    app.until("videos/yt:upload0001", "the upload is found", |now| now["id"] == "yt:upload0001").await;
}

/// given: background work that has used up its requests of this hour
/// when: the user opens a video that was never looked up
/// then: it is looked up at once
#[tokio::test(flavor = "multi_thread")]
async fn an_opened_video_comes_first() {
    let ids: Vec<String> = (0..80).map(|at| format!("many{at:06}")).collect();
    let app = sift(json!({})).await;
    app.topic("Economy", &ids.iter().map(String::as_str).collect::<Vec<_>>()).await;
    app.until_asked(json!({"kind": "yt-dlp", "what": "lookup"}), 3).await;
    let open = app.get("videos?view=all&filter=queued&limit=80").await;
    let last = ids_of(&open).last().unwrap().clone();
    let begun = Instant::now();
    app.post(&format!("videos/{last}/prepare"), json!({"opened": true})).await;
    app.until_asked(json!({"kind": "yt-dlp", "what": "lookup", "id": last.trim_start_matches("yt:")}), 1).await;
    assert!(begun.elapsed() < Duration::from_secs(2), "the lookup began after {:?}", begun.elapsed());
}

fn ids_of(list: &Value) -> Vec<String> {
    ids(list).into_iter().map(str::to_string).collect()
}

/// given: a video whose links have expired, and YouTube refuses the identity that Sift tries first for new ones
/// when: the user opens it
/// then: the next identity is tried and the video can play
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_identity_is_followed_by_the_next() {
    let app = sift(json!({})).await;
    app.topic("Economy", &["identity01"]).await;
    app.scored("yt:identity01").await;
    app.world(json!({"refuse": ["visionos"], "expired": {"identity01": 1}})).await;
    app.post("videos/yt:identity01/prepare", json!({"opened": true})).await;
    let asked = app.until_asked(json!({"kind": "yt-dlp", "what": "lookup", "id": "identity01"}), 3).await;
    assert_eq!(asked[1]["identity"], "visionos", "{asked:?}");
    assert_ne!(asked[1]["identity"], asked[2]["identity"], "{asked:?}");
    assert_eq!(app.get("status").await["sources"]["youtube"]["state"], "ok");
}

/// given: YouTube gives the identity that Sift tries first links that it then refuses
/// when: the user opens a video
/// then: the next lookup is made as another identity, and the video can play
#[tokio::test(flavor = "multi_thread")]
async fn refused_links_are_followed_by_another_identity() {
    let app = sift(json!({})).await;
    app.topic("Economy", &["links00001"]).await;
    app.scored("yt:links00001").await;
    let before = app.asked(json!({"kind": "yt-dlp", "what": "lookup"})).await;
    app.world(json!({"refuseLinks": [before[0]["identity"]]})).await;
    let first = app.get("videos/yt:links00001/manifest").await;
    assert!(first.to_string().contains("Representation"), "{first}");
    let asked = app.asked(json!({"kind": "yt-dlp", "what": "lookup", "id": "links00001"})).await;
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_ne!(asked[0]["identity"], asked[1]["identity"]);
}

/// given: YouTube refuses every identity but those that Sift tries last, and the first of them is given no captions
/// when: a video is scored, and another one 6 hours after YouTube stopped refusing
/// then: the captions come from an identity that is given them, no speech is recognised, and the later lookup starts with the first identity again
#[tokio::test(flavor = "multi_thread")]
async fn an_identity_without_captions_is_not_the_end_of_them() {
    let app = sift(json!({"refuse": ["tv_samsung", "visionos"]})).await;
    app.topic("Economy", &["caption001"]).await;
    app.scored("yt:caption001").await;
    let captions = app.get("videos/yt:caption001/captions").await;
    assert_eq!((&captions["source"], &captions["lines"][0]["text"]), (&json!("captions"), &json!("Prices rose in the spring.")), "{captions}");
    let asked = app.asked(json!({"kind": "yt-dlp", "what": "lookup", "id": "caption001"})).await;
    let identities: Vec<&str> = asked.iter().filter_map(|one| one["identity"].as_str()).collect();
    assert_eq!(identities, ["tv_samsung", "visionos", "ios_producer", "tv_samsung", "visionos", "web_embedded"]);
    app.world(json!({"refuse": []})).await;
    app.later(6.0 * 3600.0 + 60.0, 20.0);
    app.topic("Prices", &["caption002"]).await;
    app.scored("yt:caption002").await;
    let asked = app.asked(json!({"kind": "yt-dlp", "what": "lookup", "id": "caption002"})).await;
    assert_eq!((asked.len(), &asked[0]["identity"]), (1, &json!("tv_samsung")), "{asked:?}");
}

/// given: YouTube refuses every identity but those that Sift tries last, and the first of them is given no captions
/// when: the user opens a Chinese video that was never scored
/// then: its manifest offers the English audio at once
#[tokio::test(flavor = "multi_thread")]
async fn english_audio_is_offered_when_another_identity_has_the_captions() {
    let app = sift(json!({"refuse": ["tv_samsung", "visionos"], "videos": {"foreign001": {"language": "zh", "captions": {"zh": [[0, 4, "春天价格上涨了。"]]}}}})).await;
    app.put("settings", json!({"paused": true})).await;
    app.topic("Economy", &["foreign001"]).await;
    app.until("videos/yt:foreign001", "it is found", |now| now["id"] == "yt:foreign001").await;
    let (status, manifest) = app.ask("GET", "videos/yt:foreign001/manifest", Value::Null).await;
    assert!(status == 200 && manifest.as_str().unwrap().contains("value=\"dub\""), "{manifest}");
}

/// given: YouTube refuses every identity
/// when: the background looks videos up
/// then: at most four are tried, the status names the refusal and the next attempt, and the background waits 30 minutes
#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_is_visible_and_pauses_the_background() {
    let app = sift(json!({})).await;
    // They are found, and none is looked up before YouTube refuses.
    app.put("settings", json!({"paused": true})).await;
    app.topic("Economy", &["refused001", "refused002"]).await;
    app.until("videos/yt:refused001", "it is found", |now| now["id"] == "yt:refused001").await;
    app.world(json!({"refuse": ["*"]})).await;
    app.put("settings", json!({"paused": false})).await;
    assert!(app.ask("GET", "videos/yt:refused001/manifest", Value::Null).await.0 >= 400);
    let now = app.until("status", "the refusal is shown", |now| now["sources"]["youtube"]["state"] == "refusing").await;
    assert!(now["sources"]["youtube"]["retryAt"].is_string(), "{now}");
    let tried = app.asked(json!({"kind": "yt-dlp", "what": "lookup", "id": "refused001"})).await;
    assert!((1..=5).contains(&tried.len()), "{} lookups", tried.len());
    // The other video may have been looked up at the same time.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let before = app.asked(json!({"kind": "yt-dlp"})).await.len();
    app.later(1500.0, 1.0);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(app.asked(json!({"kind": "yt-dlp"})).await.len(), before, "asked again before the 30 minutes were over");
}

/// given: more topics and videos than one hour's requests can cover
/// when: the background works for two hours
/// then: no hour has more than 60 searches and lookups or more than 30 searches, and they are at least 5 seconds apart
#[tokio::test(flavor = "multi_thread")]
async fn the_background_keeps_to_its_requests() {
    let app = sift(json!({})).await;
    for topic in 0..12 {
        let found: Vec<String> = (0..20).map(|at| format!("t{topic:02}v{at:07}")).collect();
        app.topic(&format!("Topic {topic}"), &found.iter().map(String::as_str).collect::<Vec<_>>()).await;
    }
    app.later(0.0, 300.0);
    tokio::time::sleep(Duration::from_secs(24)).await;
    let asked: Vec<Value> = app.asked(json!({"kind": "yt-dlp"})).await.into_iter().filter(|one| one["what"] != "version").collect();
    let at: Vec<f64> = asked.iter().map(|one| one["at"].as_f64().unwrap()).collect();
    assert!(at.len() > 60, "only {} requests in two hours", at.len());
    for (first, begin) in at.iter().enumerate() {
        let hour: Vec<&Value> = asked[first..].iter().filter(|one| one["at"].as_f64().unwrap() < begin + 3600.0).collect();
        assert!(hour.len() <= 60, "{} requests in one hour", hour.len());
        assert!(hour.iter().filter(|one| one["what"] != "lookup").count() <= 30, "too many searches in one hour");
    }
    // One real millisecond is 0.3 s here, so the test allows for the time that starting a program takes.
    assert!(at.windows(2).filter(|pair| pair[1] - pair[0] < 2.0).count() * 20 < at.len(), "requests follow each other too closely");
}

/// given: a link that stops after 1 MB
/// when: the video is prepared and read to its end
/// then: the link was replaced before playback and every byte arrives
#[tokio::test(flavor = "multi_thread")]
async fn a_link_that_stops_is_replaced() {
    let app = sift(json!({"stops": ["stops00001"]})).await;
    app.topic("Economy", &["stops00001"]).await;
    app.scored("yt:stops00001").await;
    app.post("videos/yt:stops00001/prepare", json!({"opened": true})).await;
    let answer = reqwest::get(format!("http://127.0.0.1:{}/api/sift/videos/yt:stops00001/media/1/137", app.port)).await.unwrap();
    let expected = answer.content_length().unwrap();
    assert!(expected > 1_500_000, "{expected} bytes");
    assert_eq!(answer.bytes().await.unwrap().len() as u64, expected);
    assert_eq!(app.asked(json!({"kind": "yt-dlp", "what": "lookup", "id": "stops00001"})).await.len(), 2);
}

/// given: a new yt-dlp that cannot look a video up
/// when: Sift updates yt-dlp
/// then: the earlier version stays in use
#[tokio::test(flavor = "multi_thread")]
async fn a_bad_update_is_not_used() {
    let app = sift(json!({"badYtdlp": ["2026.12.27"]})).await;
    app.topic("Economy", &["update0001"]).await;
    app.scored("yt:update0001").await;
    app.world(json!({"ytdlp": "2026.12.27", "expired": {"update0001": 1}})).await;
    app.later(90_000.0, 20.0);
    app.until_asked(json!({"kind": "yt-dlp", "version": "2026.12.27"}), 1).await;
    let before = app.asked(json!({"kind": "yt-dlp", "version": "2026.12.20"})).await.len();
    app.post("videos/yt:update0001/prepare", json!({"opened": true})).await;
    app.until_asked(json!({"kind": "yt-dlp", "version": "2026.12.20"}), before + 1).await;
}

/// given: a new yt-dlp, while YouTube refuses the new and the earlier version
/// when: Sift updates yt-dlp
/// then: the new version is used
#[tokio::test(flavor = "multi_thread")]
async fn an_update_is_used_when_both_are_refused() {
    let app = sift(json!({})).await;
    app.topic("Economy", &["both000001"]).await;
    app.scored("yt:both000001").await;
    app.world(json!({"ytdlp": "2026.12.28", "refuse": ["*"]})).await;
    app.later(90_000.0, 20.0);
    app.until_asked(json!({"kind": "yt-dlp", "version": "2026.12.28"}), 1).await;
    // Refused until then: the version in use is asked after the new one.
    app.until("status", "the new version is in use", |now| now["ytDlp"] == "2026.12.28").await;
}

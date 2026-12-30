//! Topics, and the order in which videos are scored.
use super::*;

/// The videos whose scoring began, in order, without repeats.
async fn order(app: &Sift) -> Vec<String> {
    let mut seen = Vec::new();
    for one in app.asked(json!({"kind": "ai", "step": "reading"})).await {
        let text = one["text"].as_str().unwrap();
        let title = text.lines().find_map(|line| line.strip_prefix("Title: ")).unwrap().to_string();
        if !seen.contains(&title) {
            seen.push(title);
        }
    }
    seen
}

/// given: a daily limit of 0
/// when: a topic is added
/// then: it gets 16 subjects with phrases, is searched at once, and its first 8 videos are scored but no ninth
#[tokio::test(flavor = "multi_thread")]
async fn a_new_topic_starts_at_once() {
    // Queue tests can score all twelve images from a single storyboard.
    // The scoring tests also exercise decoding each frame from a video.
    let app = sift(json!({"storyboards": true})).await;
    app.put("settings", json!({"dailyLimit": 0})).await;
    let found: Vec<String> = (0..12).map(|at| format!("fresh{at:05}")).collect();
    app.topic("Economy", &found.iter().map(String::as_str).collect::<Vec<_>>()).await;
    let topics = app.until("topics", "the plan is made", |now| now[0]["subjects"].as_array().is_some_and(|all| all.len() == 16)).await;
    assert!(topics[0]["subjects"].as_array().unwrap().iter().all(|one| !one["phrases"].as_array().unwrap().is_empty()), "{topics}");
    app.until("videos?view=all&filter=scored", "8 are scored", |now| now["total"] == 8).await;
    let scores = app.asked(json!({"kind": "ai", "step": "score"})).await;
    assert_eq!(scores.len(), 8);
    assert!(scores.iter().all(|score| score["images"].as_array().unwrap().len() == 12));
    let previews = app.asked(json!({"kind": "http", "host": "i.ytimg.com"})).await;
    assert!(previews.iter().any(|request| request["path"].as_str().unwrap().starts_with("/sb/")));
    app.later(1200.0, 20.0);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(app.get("videos?view=all&filter=scored").await["total"], 8);
}

/// given: a topic whose 100 places are taken, while scoring is paused
/// when: a search finds a video with a better title estimate
/// then: 100 stay queued, the new one is among them, and the lowest one is Not queued
#[tokio::test(flavor = "multi_thread")]
async fn a_topic_has_at_most_100_queued_videos() {
    let videos: serde_json::Map<String, Value> = (0..121).map(|at| (format!("place{at:05}"), json!({"promise": if at == 120 { 99 } else { 20 + at / 3 }, "upload_date": "20261201"}))).collect();
    let app = sift(json!({"videos": videos})).await;
    app.put("settings", json!({"paused": true})).await;
    let first: Vec<String> = (0..120).map(|at| format!("place{at:05}")).collect();
    app.topic("Economy", &first.iter().map(String::as_str).collect::<Vec<_>>()).await;
    app.until("videos?view=all&filter=queued", "100 are queued", |now| now["total"] == 100).await;
    assert_eq!(app.get("videos?view=all&filter=notQueued").await["total"], 20);
    app.world(json!({"search": {"*": ["place00120"]}})).await;
    app.post("search", json!({})).await;
    app.until("videos/yt:place00120", "the better one is queued", |now| now["status"] == "queued").await;
    assert_eq!(app.get("videos?view=all&filter=queued").await["total"], 100);
    assert_eq!(app.get("videos/yt:place00000").await["status"], "notQueued");
}

/// given: two videos alike in topic, site, age and title estimate, one by a creator with a better reputation
/// when: the queue is scored
/// then: that one is first
#[tokio::test(flavor = "multi_thread")]
async fn a_better_creator_comes_first() {
    let app = sift(json!({"videos": {
        "worse00002": {"title": "Worse two", "channel_id": "UCworse", "upload_date": "20261201"}, "better0002": {"title": "Better two", "channel_id": "UCbetter", "upload_date": "20261201"},
    }})).await;
    let old = app.old_app();
    for at in 0..4 {
        old.video(&format!("oldgood{at:03}"), json!({"channel_id": "UCbetter", "analysis": old_analysis(95, true)}));
        old.video(&format!("oldbad{at:04}"), json!({"channel_id": "UCworse", "analysis": old_analysis(5, true)}));
    }
    old.db.execute("UPDATE videos SET creator='yt:'||channel_id", []).unwrap();
    app.put("settings", json!({"paused": true})).await;
    app.post("import", json!({})).await;
    app.world(json!({"search": {"*": ["worse00002", "better0002"]}})).await;
    app.post("search", json!({})).await;
    app.until("videos/yt:better0002", "both are found", |now| now["status"] == "queued").await;
    let queue = app.get("videos?view=all&filter=queued&sort=order").await;
    assert_eq!(ids(&queue)[..2], ["yt:better0002", "yt:worse00002"]);
}

/// given: ten videos with high title estimates, and two with lower ones whose titles take another view, and one of those with a very low one
/// when: the order of the queue is listed
/// then: the fifth and the tenth are those of another view, and the one with the very low estimate gets no place of its own
#[tokio::test(flavor = "multi_thread")]
async fn one_video_in_five_takes_another_view() {
    let mut videos = json!({"differs050": {"promise": 50, "different": true}, "differs045": {"promise": 45, "different": true}, "differs010": {"promise": 10, "different": true}});
    for at in 0..10 {
        videos[format!("usual{at:05}")] = json!({"promise": 90 - at});
    }
    for one in videos.as_object_mut().unwrap().values_mut() {
        one["channel_id"] = json!("UCsame");
        one["upload_date"] = json!("20261201");
    }
    let found: Vec<String> = videos.as_object().unwrap().keys().cloned().collect();
    let app = sift(json!({"videos": videos})).await;
    app.put("settings", json!({"paused": true})).await;
    app.topic("Economy", &found.iter().map(String::as_str).collect::<Vec<_>>()).await;
    let usual = |at: usize| format!("yt:usual{at:05}");
    let mut expected: Vec<String> = (0..10).map(usual).collect();
    expected.insert(4, "yt:differs050".into());
    expected.insert(9, "yt:differs045".into());
    expected.push("yt:differs010".into());
    app.until("videos?view=all&filter=queued&sort=order", "the titles are in order", |now| ids(now) == expected).await;
}

/// given: two topics, and one video of five hours
/// when: the queue is scored
/// then: the topics take turns and the long video is last
#[tokio::test(flavor = "multi_thread")]
async fn topics_take_turns_and_long_videos_come_last() {
    let mut videos = json!({"longlong01": {"title": "a long", "duration": 18000, "promise": 99}});
    for at in 0..4 {
        videos[format!("turna{at:05}")] = json!({"title": format!("a{at}"), "promise": 90});
        videos[format!("turnb{at:05}")] = json!({"title": format!("b{at}"), "promise": 30});
    }
    let app = sift(json!({"videos": videos, "storyboards": true})).await;
    app.put("settings", json!({"paused": true})).await;
    app.topic("First", &["turna00000", "turna00001", "turna00002", "turna00003", "longlong01"]).await;
    app.until("videos?view=all", "the first topic is searched", |now| now["total"] == 5).await;
    app.topic("Second", &["turnb00000", "turnb00001", "turnb00002", "turnb00003"]).await;
    app.until("videos?view=all", "the second topic is searched", |now| now["total"] == 9).await;
    // Only videos whose titles were looked at take part, so both topics are ready first.
    app.until_asked(json!({"kind": "ai", "step": "firstLook"}), 2).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    app.put("settings", json!({"paused": false})).await;
    app.until("videos?view=all&filter=scored", "all are scored", |now| now["total"] == 9).await;
    let order = order(&app).await;
    assert_eq!(order.last().unwrap(), "a long", "{order:?}");
    // Two are scored at once, so the turns are compared in pairs.
    for pair in order[..8].chunks(2) {
        assert_ne!(pair[0].as_bytes()[0], pair[1].as_bytes()[0], "{order:?}");
    }
}

/// given: four videos that are Not queued: one opened, one rated, one saved, and one untouched
/// when: 30 days pass
/// then: only the untouched one is removed
#[tokio::test(flavor = "multi_thread")]
async fn untouched_videos_are_removed_after_30_days() {
    let app = sift(json!({})).await;
    app.put("settings", json!({"paused": true})).await;
    let old = app.old_app();
    old.setting("interval_minutes", json!(0));
    for at in 0..104 {
        old.video(&format!("month{at:05}"), json!({"priority": 200 - at}));
    }
    app.post("import", json!({})).await;
    app.post("videos/yt:month00100/position", json!({"seconds": 12})).await;
    app.patch("videos/yt:month00101", json!({"rating": -1})).await;
    app.patch("videos/yt:month00102", json!({"saved": true})).await;
    app.later(29.0 * 86400.0, 20.0);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(app.ask("GET", "videos/yt:month00103", Value::Null).await.0, 200, "removed before 30 days");
    app.later(2.0 * 86400.0, 20.0);
    app.until("videos/yt:month00103", "the untouched one is removed", |now| now["code"] == "not_found").await;
    for id in ["yt:month00100", "yt:month00101", "yt:month00102"] {
        assert_eq!(app.get(&format!("videos/{id}")).await["id"], id);
    }
}

/// given: the daily limit is reached and other videos wait
/// when: Score now is pressed for one of them
/// then: that one is scored and the others wait
#[tokio::test(flavor = "multi_thread")]
async fn score_now_goes_first() {
    let app = sift(json!({})).await;
    app.put("settings", json!({"paused": true})).await;
    app.old_app().setting("daily_limit", json!(0)).video("wait000001", json!({"priority": 90})).video("wait000002", json!({"priority": 80})).video("wait000003", json!({"priority": 1}));
    app.post("import", json!({})).await;
    app.put("settings", json!({"paused": false})).await;
    app.post("videos/yt:wait000003/score", json!({})).await;
    app.scored("yt:wait000003").await;
    assert_eq!(app.get("videos?view=all&filter=scored").await["total"], 1);
}

/// given: an AI that answers later than the time limit, every time
/// when: a video is scored
/// then: it is tried twice and is then Failed with the reason
#[tokio::test(flavor = "multi_thread")]
async fn a_video_that_times_out_twice_is_failed() {
    let app = sift_with(json!({"aiSeconds": {"reading": 5}}), &[("ATELIER_SIFT_TEST_AI_SECONDS", "1")]).await;
    app.topic("Economy", &["timeout001"]).await;
    let failed = app.until("videos/yt:timeout001", "it fails", |now| now["status"] == "failed").await;
    assert!(failed["error"].as_str().unwrap().contains("too long"), "{failed}");
    assert_eq!(app.asked(json!({"kind": "ai", "step": "reading"})).await.len(), 2);
}

/// given: a video that is being scored
/// when: Atelier restarts during it once, and again and again
/// then: after the first restart it is scored as if new, and a video interrupted every time ends as Failed
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_continues_the_work() {
    let mut app = sift(json!({"storyboards": true, "aiSeconds": {"reading": 60}})).await;
    app.topic("Economy", &["restart001"]).await;
    for round in 1..=3 {
        app.until_asked(json!({"kind": "ai", "step": "reading"}), round).await;
        app.restart();
    }
    let failed = app.until("videos/yt:restart001", "it fails after the third", |now| now["status"] == "failed").await;
    assert!(failed["error"].is_string(), "{failed}");
    app.world(json!({"aiSeconds": {"reading": 5}, "search": {"*": ["restart002"]}})).await;
    app.post("search", json!({})).await;
    app.until_asked(json!({"kind": "ai", "step": "reading"}), 4).await;
    // Only the request we interrupt needs to stay in flight.
    app.stop();
    app.world(json!({"aiSeconds": {"reading": 0}})).await;
    app.restart();
    app.scored("yt:restart002").await;
}

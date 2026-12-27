//! Scoring: the steps for one video, the web check, the points, and what the AI account allows.
use super::*;

async fn steps(app: &Sift) -> Vec<String> {
    app.asked(json!({"kind": "ai"})).await.iter().map(|one| one["step"].as_str().unwrap().to_string()).filter(|step| ["reading", "check", "score"].contains(&step.as_str())).collect()
}

/// given: a video with captions
/// when: it is scored
/// then: reading, web check and score run in this order; the web check gets no transcript; the score gets 12 frames and asks for the common view
#[tokio::test(flavor = "multi_thread")]
async fn the_steps_of_one_video() {
    let app = sift(json!({"videos": {"steps00001": {"scores": {"common_view": "disagrees", "common_view_note": "Most coverage says prices fell."}}}})).await;
    app.topic("Economy", &["steps00001"]).await;
    let video = app.scored("yt:steps00001").await;
    assert_eq!(steps(&app).await, ["reading", "check", "score"]);
    let only = |all: Vec<Value>| all[0].clone();
    let reading = only(app.asked(json!({"kind": "ai", "step": "reading"})).await);
    let check = only(app.asked(json!({"kind": "ai", "step": "check"})).await);
    let score = only(app.asked(json!({"kind": "ai", "step": "score"})).await);
    assert!(reading["text"].as_str().unwrap().contains("Prices rose in the spring.") && reading["web"] == false);
    assert!(!check["text"].as_str().unwrap().contains("Prices rose in the spring.") && check["web"] == true);
    assert_eq!(check["effort"], "medium");
    assert_eq!(score["images"].as_array().unwrap().len(), 12);
    assert!(score["schema"]["properties"]["common_view"].is_object(), "{}", score["schema"]);
    assert_eq!(video["commonView"], json!({"view": "disagrees", "reason": "Most coverage says prices fell."}));
    assert_eq!((&video["scoredBy"]["provider"], &video["scoredBy"]["model"], &video["scoredBy"]["effort"]), (&json!("claude"), &json!("opus"), &json!("high")));
    assert!(video["scoredBy"]["date"].is_string());
}

/// given: a video without captions
/// when: it is scored
/// then: it is transcribed first, the reading gets that transcript, and its sound is judged
#[tokio::test(flavor = "multi_thread")]
async fn a_video_without_captions_is_transcribed_first() {
    let app = sift(json!({"videos": {"silent0006": {"captions": null, "language": "zh"}}, "speech": {"tag": {"added": 0.9}}})).await;
    app.topic("Economy", &["silent0006"]).await;
    app.scored("yt:silent0006").await;
    assert_eq!(app.asked(json!({"kind": "speech", "do": "recognise"})).await.len(), 1);
    assert!(app.asked(json!({"kind": "ai", "step": "reading"})).await[0]["text"].as_str().unwrap().contains("春天价格上涨了"));
    app.until_asked(json!({"kind": "speech", "do": "tag"}), 1).await;
    app.until("videos/yt:silent0006", "its sound is judged", |now| now["soundReport"].is_object()).await;
}

/// given: a web check that names one page from its search and one that it invented
/// when: the video is scored
/// then: the invented link is removed, and a claim without another link is unverified
#[tokio::test(flavor = "multi_thread")]
async fn an_invented_link_is_removed() {
    let page = |name: &str| json!({"title": name, "url": format!("https://example.com/{name}")});
    let app = sift(json!({"ai": {
        "reading": {"claims": [
            {"claim": "Prices rose", "at": 1, "kind": "fact", "support": "partial", "note": "Shown"},
            {"claim": "Wages fell", "at": 5, "kind": "fact", "support": "none", "note": "Said"},
        ]},
        "check": {"checks": [
            {"claim": 0, "verdict": "confirmed", "finding": "The report says so", "links": [page("found"), page("invented")]},
            {"claim": 1, "verdict": "false", "finding": "Another says so", "links": [page("invented")]},
        ]},
    }})).await;
    app.topic("Economy", &["links00001"]).await;
    let claims = app.scored("yt:links00001").await["claims"].clone();
    assert_eq!(claims[0]["check"]["links"], json!([{"title": "Report", "url": "https://example.com/found"}]), "{claims}");
    assert_eq!((&claims[0]["check"]["verdict"], &claims[1]["check"]["verdict"]), (&json!("confirmed"), &json!("unverified")));
    assert_eq!(claims[1]["check"]["links"], json!([]));
}

/// given: a web check that fails every time
/// when: a video is scored, and later Score now is pressed with a working check
/// then: it is Failed after two tries without a score, and Score now scores it
#[tokio::test(flavor = "multi_thread")]
async fn there_is_no_score_without_a_web_check() {
    let app = sift(json!({"aiFails": {"check": ["prose"]}})).await;
    app.topic("Economy", &["nocheck001"]).await;
    let failed = app.until("videos/yt:nocheck001", "it fails", |now| now["status"] == "failed").await;
    assert!(failed["score"].is_null() && failed["error"].is_string(), "{failed}");
    assert_eq!(app.asked(json!({"kind": "ai", "step": "score"})).await.len(), 0);
    app.world(json!({"aiFails": {"check": ["ok"]}})).await;
    app.post("videos/yt:nocheck001/score", json!({})).await;
    app.scored("yt:nocheck001").await;
}

/// given: a video without claims
/// when: it is scored
/// then: no web check runs and it gets a score
#[tokio::test(flavor = "multi_thread")]
async fn a_video_without_claims_needs_no_check() {
    let app = sift(json!({"ai": {"reading": {"claims": []}}})).await;
    app.topic("Economy", &["noclaims01"]).await;
    let video = app.scored("yt:noclaims01").await;
    assert_eq!((steps(&app).await, &video["claims"]), (vec!["reading".to_string(), "score".to_string()], &json!([])));
}

/// given: an account at its usage limit
/// when: a video is scored
/// then: it stays queued without a failed try, the status names the wait, and after the reset it is scored
#[tokio::test(flavor = "multi_thread")]
async fn a_usage_limit_is_not_a_try() {
    let app = sift(json!({"aiFails": {"reading": ["limit", "limit", "limit", "ok"]}})).await;
    app.topic("Economy", &["limited001"]).await;
    let now = app.until("status", "the wait is shown", |now| now["notice"]["kind"] == "usageLimit").await;
    assert!(now["notice"]["until"].is_string(), "{now}");
    for _ in 0..3 {
        assert_eq!(app.get("videos/yt:limited001").await["status"], "queued");
        app.later(26.0 * 3600.0, 20.0);
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    app.scored("yt:limited001").await;
}

/// given: three scored videos whose levels are all 50, 60 and 100 of 100
/// when: they are listed, and then the points of a criterion are changed
/// then: the scores are those of the old app's arithmetic, and the new order needs no AI request
#[tokio::test(flavor = "multi_thread")]
async fn points_are_counted_as_before_and_changed_without_ai() {
    let app = sift(json!({})).await;
    app.put("settings", json!({"paused": true})).await;
    let mut calm = old_analysis(50, true);
    calm["calm"] = json!(100);
    calm["sound"]["music"] = json!(100);
    let mut written = old_analysis(60, true);
    written["ai_use"] = json!("verbatim");
    written["ai_confidence"] = json!(100);
    app.old_app().video("levels0050", json!({"analysis": old_analysis(50, true)})).video("levels0060", json!({"analysis": old_analysis(60, true)}))
        .video("levels0100", json!({"analysis": old_analysis(100, true)})).video("levelscalm", json!({"analysis": calm})).video("levelsai01", json!({"analysis": written}));
    app.post("import", json!({})).await;
    let score = |list: &Value, id: &str| list["items"].as_array().unwrap().iter().find(|one| one["id"] == format!("yt:{id}")).unwrap()["score"].as_f64().unwrap();
    let list = app.get("videos?view=all&filter=scored&sort=score").await;
    // All were published five days ago, which adds 10 points.
    for (id, expected) in [("levels0050", 60.0), ("levels0060", 79.0), ("levels0100", 100.0), ("levelscalm", 60.0), ("levelsai01", 29.0)] {
        assert_eq!(score(&list, id), expected, "{id}");
    }
    let before = app.asked(json!({"kind": "ai"})).await.len();
    app.put("settings", json!({"criteria": {"calm": {"low": -5, "high": 60}}})).await;
    let changed = app.until("videos?view=all&filter=scored&sort=score", "the order changes", |now| ids(now)[1] == "yt:levelscalm").await;
    assert_eq!(score(&changed, "levelscalm"), 100.0);
    assert_eq!(app.asked(json!({"kind": "ai"})).await.len(), before);
}

/// given: the user's own criterion
/// when: it is added, and its points are changed
/// then: all scored videos are matched once with the sorting AI, and the points apply without another request
#[tokio::test(flavor = "multi_thread")]
async fn an_own_criterion_moves_the_scores() {
    let app = sift(json!({})).await;
    app.topic("Economy", &["custom0001"]).await;
    let before = app.scored("yt:custom0001").await["score"].as_f64().unwrap();
    let id = app.post("criteria", json!({"text": "Shows real prices", "points": -20})).await["id"].as_str().unwrap().to_string();
    app.until("videos/yt:custom0001", "it is matched", |now| now["score"].as_f64() == Some(before - 20.0)).await;
    assert_eq!(app.asked(json!({"kind": "ai", "step": "criteria"})).await.len(), 1);
    app.put(&format!("criteria/{id}"), json!({"points": -30})).await;
    app.until("videos/yt:custom0001", "the points apply", |now| now["score"].as_f64() == Some(before - 30.0)).await;
    app.ask("DELETE", &format!("criteria/{id}"), Value::Null).await;
    app.until("videos/yt:custom0001", "it is removed", |now| now["score"].as_f64() == Some(before)).await;
    assert_eq!(app.asked(json!({"kind": "ai", "step": "criteria"})).await.len(), 1);
}

/// given: the providers' model lists
/// when: the models for scoring are listed
/// then: each states image input and web search, and there is none of Codex or of a local provider until Codex has passed the test
#[tokio::test(flavor = "multi_thread")]
async fn scoring_offers_only_models_that_can() {
    let app = sift(json!({})).await;
    let offered = app.get("settings").await["ai"]["scoring"]["offered"].clone();
    let offered = offered.as_array().unwrap();
    assert!(!offered.is_empty());
    for one in offered {
        assert_eq!((&one["images"], &one["webSearch"], &one["provider"]), (&json!(true), &json!(true), &json!("claude")), "{one}");
    }
    let (status, _) = app.ask("PUT", "settings", json!({"ai": {"scoring": {"provider": "local", "model": "any"}}})).await;
    assert_eq!(status, 400);
}

/// given: an account of which Sift has used more than its weekly share
/// when: the background scores, and Score now is pressed for one video
/// then: only that one is scored, and the status and the settings show the share and the pause
#[tokio::test(flavor = "multi_thread")]
async fn the_background_pauses_at_the_weekly_share() {
    let app = sift(json!({"weekly": 1.0})).await;
    app.topic("Economy", &["share00001"]).await;
    app.scored("yt:share00001").await;
    // Everything recorded on this account is Sift's, so its share is the whole reading.
    app.world(json!({"weekly": 40.0, "search": {"*": ["share00002", "share00003"]}})).await;
    app.later(3700.0, 20.0);
    let now = app.until("status", "the pause is shown", |now| now["notice"]["kind"] == "weeklyShare").await;
    assert!(now["notice"]["until"].is_string(), "{now}");
    let usage = app.get("settings").await["usage"].clone();
    assert!((usage["weeklyPercent"].as_f64().unwrap() - 40.0).abs() < 1.0 && usage["videos"] == 1 && usage["limitPercent"] == 5.0, "{usage}");
    app.until("videos/yt:share00002", "searching continues", |now| now["id"] == "yt:share00002").await;
    app.post("videos/yt:share00002/score", json!({})).await;
    app.scored("yt:share00002").await;
    assert_ne!(app.get("videos/yt:share00003").await["status"], "scored");
}

/// given: a video that is being scored
/// when: the system ends its AI process because memory is short
/// then: that process was the first choice before Atelier itself, and the video is scored later without a failed try
#[tokio::test(flavor = "multi_thread")]
async fn a_job_stops_before_atelier_when_memory_is_short() {
    let app = sift(json!({"aiSeconds": {"reading": 60}})).await;
    app.topic("Economy", &["memory0001"]).await;
    let run = app.until_asked(json!({"kind": "ai", "step": "reading"}), 1).await[0]["pid"].as_u64().unwrap();
    let first = |pid: u64| std::fs::read_to_string(format!("/proc/{pid}/oom_score_adj")).unwrap().trim().parse::<i32>().unwrap();
    assert!(first(run) > first(u64::from(app.pid())), "{} and {}", first(run), first(u64::from(app.pid())));
    app.world(json!({"aiSeconds": {"reading": 0}})).await;
    for _ in 0..2 {
        // SIGKILL is what the system sends.
        let run = app.asked(json!({"kind": "ai", "step": "reading"})).await.last().unwrap()["pid"].as_u64().unwrap();
        let _ = Command::new("kill").args(["-9", &run.to_string()]).status();
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    app.scored("yt:memory0001").await;
}

/// given: Sift with a scored video
/// when: Atelier's records of short AI runs are read
/// then: every run of Sift is there with its account, model and tokens
#[tokio::test(flavor = "multi_thread")]
async fn every_run_is_recorded() {
    let app = sift(json!({})).await;
    app.topic("Economy", &["record0001"]).await;
    app.scored("yt:record0001").await;
    let asked = app.asked(json!({"kind": "ai"})).await.len();
    let db = rusqlite::Connection::open_with_flags(app.folder("data/settings.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let recorded: usize = db.query_row("SELECT count(*) FROM ai_run WHERE feature LIKE 'sift%' AND model<>'' AND input_tokens>0", [], |row| row.get(0)).unwrap();
    assert_eq!(recorded, asked);
}

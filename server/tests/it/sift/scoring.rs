//! Scoring: the steps for one video, the web check, the points, and what the AI account allows.
use super::*;

async fn steps(app: &Sift) -> Vec<String> {
    app.asked(json!({"kind": "ai"})).await.iter().map(|one| one["step"].as_str().unwrap().to_string()).filter(|step| ["reading", "check", "score"].contains(&step.as_str())).collect()
}

/// given: a video with captions
/// when: it is scored
/// then: reading, web check and score run in this order; the web check gets no transcript; the score gets 12 frames, the checked facts and no channel, and is not asked for the levels that come from the evidence
#[tokio::test(flavor = "multi_thread")]
async fn the_steps_of_one_video() {
    let app = sift(json!({"videos": {"steps00001": {"channel": "The Daily Report"}}})).await;
    app.topic("Economy", &["steps00001"]).await;
    let video = app.scored("yt:steps00001").await;
    assert_eq!(steps(&app).await, ["reading", "check", "score"]);
    let only = |all: Vec<Value>| all[0].clone();
    let reading = only(app.asked(json!({"kind": "ai", "step": "reading"})).await);
    let check = only(app.asked(json!({"kind": "ai", "step": "check"})).await);
    let score = only(app.asked(json!({"kind": "ai", "step": "score"})).await);
    let has = |one: &Value, words: &str| one["text"].as_str().unwrap().contains(words);
    assert!(has(&reading, "Prices rose in the spring.") && reading["web"] == false);
    assert!(!has(&check, "Prices rose in the spring.") && check["web"] == true);
    assert_eq!(check["effort"], "high");
    assert_eq!(score["images"].as_array().unwrap().len(), 12);
    // Who made a video is looked up, but it is no reason for a level.
    assert!(!has(&reading, "The Daily Report") && has(&check, "The Daily Report") && !has(&score, "The Daily Report"));
    assert!(has(&score, "The table shows it") && has(&score, "\"reasoning\":70"), "{}", score["text"]);
    for name in ["research", "sources", "reasoning", "common_view"] {
        assert!(score["schema"]["properties"][name].is_null(), "{name}");
    }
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

fn claim(text: &str, support: &str) -> Value {
    json!({"claim": text, "at": 1, "kind": "fact", "support": support, "note": "Shown", "counter": "", "answered": false, "certain": ""})
}

fn link(name: &str, kind: &str, shows: &str) -> Value {
    let basis = if kind == "report" { "" } else { "Counted by the statistics office in 2026" };
    json!({"title": name, "url": format!("https://example.com/{name}"), "type": kind, "published_by": "maker", "shows": shows, "basis": basis, "own": false})
}

fn page(name: &str, opened: bool) -> Value {
    json!({"title": name, "url": format!("https://example.com/{name}"), "opened": opened})
}

fn level(video: &Value, name: &str) -> Value {
    video["criteria"].as_array().unwrap().iter().find(|one| one["name"] == name).unwrap()["level"].clone()
}

/// given: a web check that names one page it opened and one that it invented
/// when: the video is scored
/// then: the invented link is removed, and a claim without another link is unverified
#[tokio::test(flavor = "multi_thread")]
async fn an_invented_link_is_removed() {
    let app = sift(json!({"ai": {
        "reading": {"claims": [claim("Prices rose", "partial"), claim("Wages fell", "none")]},
        "check": {"pages": [page("table", true)], "checks": [
            {"claim": 0, "finding": "The table shows it", "links": [link("table", "data", "supports"), link("invented", "data", "supports")]},
            {"claim": 1, "finding": "Another says so", "links": [link("invented", "data", "contradicts")]},
        ]},
    }})).await;
    app.topic("Economy", &["links00001"]).await;
    let claims = app.scored("yt:links00001").await["claims"].clone();
    let mut kept = link("table", "data", "supports");
    kept.as_object_mut().unwrap().remove("published_by");
    kept["opened"] = json!(true);
    kept["primary"] = json!(true);
    assert_eq!(claims[0]["check"]["links"], json!([kept]), "{claims}");
    assert_eq!((&claims[0]["check"]["verdict"], &claims[1]["check"]["verdict"]), (&json!("confirmed"), &json!("unverified")));
    assert_eq!(claims[1]["check"]["links"], json!([]));
}

/// given: a first web check that finds only a report about one of two claims, and a second one that finds the table behind the report
/// when: the video is scored
/// then: the report is followed in a second web check of that claim alone, and the table confirms it
#[tokio::test(flavor = "multi_thread")]
async fn a_report_is_followed_to_its_primary_source() {
    let app = sift(json!({"ai": {
        "reading": {"claims": [claim("Prices rose", "none"), claim("Wages fell", "none")]},
        "check": [
            {"pages": [page("news", true), page("census", true)], "checks": [
                {"claim": 0, "finding": "A newspaper says so", "links": [link("news", "report", "supports")]},
                {"claim": 1, "finding": "The census shows it", "links": [link("census", "data", "supports")]},
            ]},
            {"pages": [page("table", true)], "checks": [{"claim": 0, "finding": "The table shows it", "links": [link("table", "data", "supports")]}]},
        ],
    }})).await;
    app.topic("Economy", &["follow0001"]).await;
    let video = app.scored("yt:follow0001").await;
    assert_eq!(steps(&app).await, ["reading", "check", "check", "score"]);
    let second = app.asked(json!({"kind": "ai", "step": "check"})).await[1]["text"].as_str().unwrap().to_string();
    assert!(second.contains("0: (fact) Prices rose") && second.contains("https://example.com/news") && !second.contains("Wages fell"), "{second}");
    let check = &video["claims"][0]["check"];
    assert_eq!((&check["verdict"], &check["finding"]), (&json!("confirmed"), &json!("The table shows it")));
    let names: Vec<&str> = check["links"].as_array().unwrap().iter().map(|one| one["title"].as_str().unwrap()).collect();
    assert_eq!(names, ["table", "news"], "the source that decides it comes first");
    assert_eq!(video["claims"][1]["check"]["verdict"], "confirmed");
}

/// given: a first web check that names a witness's words in a newspaper and a filing on the register's own site
/// when: the video is scored
/// then: the newspaper is a report that decides nothing and is followed, and the filing decides its claim
#[tokio::test(flavor = "multi_thread")]
async fn a_witness_in_a_newspaper_is_a_report() {
    let by = |mut link: Value, who: &str| {
        link["published_by"] = json!(who);
        link
    };
    let app = sift(json!({"ai": {
        "reading": {"claims": [claim("Prices rose", "none"), claim("Wages fell", "none")]},
        "check": {"pages": [page("witness", true), page("filing", true)], "checks": [
            {"claim": 0, "finding": "A farmer says so", "links": [by(link("witness", "first_hand", "supports"), "other")]},
            {"claim": 1, "finding": "The filing shows it", "links": [by(link("filing", "document", "supports"), "holder")]},
        ]},
    }})).await;
    app.topic("Economy", &["witness001"]).await;
    let video = app.scored("yt:witness001").await;
    assert_eq!(steps(&app).await, ["reading", "check", "check", "score"]);
    let second = app.asked(json!({"kind": "ai", "step": "check"})).await[1]["text"].as_str().unwrap().to_string();
    assert!(second.contains("https://example.com/witness") && !second.contains("Wages fell"), "{second}");
    let (told, filed) = (&video["claims"][0]["check"], &video["claims"][1]["check"]);
    assert_eq!((&told["verdict"], &told["links"][0]["type"], &told["links"][0]["primary"]), (&json!("unverified"), &json!("report"), &json!(false)));
    assert_eq!((&filed["verdict"], &filed["links"][0]["type"]), (&json!("confirmed"), &json!("document")));
}

/// given: a claim that many reports repeat, and a table that was seen among the search results but never opened
/// when: the video is scored, and the second web check fails
/// then: the claim stays unverified, and its levels are those of a claim that the video only states
#[tokio::test(flavor = "multi_thread")]
async fn reports_alone_confirm_nothing() {
    let names = ["news", "agency", "broadcaster"];
    let mut links: Vec<Value> = names.iter().map(|name| link(name, "report", "supports")).collect();
    links.push(link("table", "data", "supports"));
    let mut pages: Vec<Value> = names.iter().map(|name| page(name, true)).collect();
    pages.push(page("table", false));
    let app = sift(json!({
        "ai": {
            "reading": {"claims": [claim("Prices rose", "none")], "sources": [{"name": "A famous newspaper", "type": "report", "origin": "", "interest": "", "used_for": "facts", "note": "The figure"}]},
            "check": {"pages": pages, "checks": [{"claim": 0, "finding": "Three reports say so", "links": links}]},
        },
        "aiFails": {"check": ["ok", "prose"]},
    })).await;
    app.topic("Economy", &["reports001"]).await;
    let video = app.scored("yt:reports001").await;
    assert_eq!(steps(&app).await, ["reading", "check", "check", "score"]);
    let check = &video["claims"][0]["check"];
    assert_eq!((&check["verdict"], check["links"].as_array().unwrap().len()), (&json!("unverified"), 4), "{check}");
    assert_eq!((level(&video, "research"), level(&video, "sources"), level(&video, "reasoning")), (json!(20.0), json!(20.0), json!(35.0)));
}

/// given: a video whose main claim a primary source contradicts, and which the AI rates highly otherwise
/// when: it is scored
/// then: the levels for research and reasoning follow from the contradiction
#[tokio::test(flavor = "multi_thread")]
async fn a_contradicted_main_claim_costs_points() {
    let app = sift(json!({"ai": {
        "reading": {"claims": [claim("Prices fell", "partial"), claim("Wages rose", "strong")]},
        "check": {"pages": [page("table", true)], "checks": [
            {"claim": 0, "finding": "The table shows the opposite", "links": [link("table", "data", "contradicts")]},
            {"claim": 1, "finding": "The table shows it", "links": [link("table", "data", "supports")]},
        ]},
    }})).await;
    app.topic("Economy", &["wrong00001"]).await;
    let video = app.scored("yt:wrong00001").await;
    assert_eq!(video["claims"][0]["check"]["verdict"], "false");
    assert_eq!((level(&video, "research"), level(&video, "reasoning")), (json!(25.0), json!(10.0)));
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
    let mut previous = Value::Null;
    for _ in 0..3 {
        let now = app.until("status", "the next usage limit is shown", |now| {
            now["notice"]["kind"] == "usageLimit" && now["notice"]["until"] != previous
        }).await;
        assert!(now["notice"]["until"].is_string(), "{now}");
        previous = now["notice"]["until"].clone();
        assert_eq!(app.get("videos/yt:limited001").await["status"], "queued");
        app.later(26.0 * 3600.0, 20.0);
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
    app.an_hour_later().await;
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

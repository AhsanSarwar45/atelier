//! The import from the old app, whose folder is only read.
use super::*;
use std::collections::BTreeMap;

/// The old app's folder with one topic and videos of both sites.
fn filled(app: &Sift) -> OldApp {
    let old = app.old_app();
    old.video("oldyt00001", json!({"analysis": old_analysis(60, true), "score": 79.0, "feedback": 1, "position": 120.5, "position_at": 1766700600, "subtitles": "[[0,4,\"In English.\"]]", "subtitle_status": "done", "language": "zh"}))
        .video("oldyt00002", json!({"analysis": old_analysis(50, false), "score": 60.0, "watched": 1766700700, "saved": 1}))
        .video("oldyt00003", json!({"priority": 70}))
        .video("BV1old00001", json!({"analysis": old_analysis(60, true), "score": 79.0, "channel_id": null}))
        .setting("criteria", json!({"title": {"low": -20, "high": 0}}))
        .setting("custom", json!([{"id": "c1", "text": "Shows real prices", "points": 10}]))
        .setting("languages", json!(["en", "ur"])).setting("interval_minutes", json!(90)).setting("daily_limit", json!(50))
        .setting("sponsorblock", json!({"sponsor": "show"}));
    old
}

/// Every file below `folder` with its content.
fn files(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for one in std::fs::read_dir(folder).unwrap().flatten() {
        if one.path().is_dir() {
            found.extend(files(&one.path()));
        } else {
            found.insert(one.path(), std::fs::read(one.path()).unwrap());
        }
    }
    found
}

async fn paused() -> Sift {
    let app = sift(json!({})).await;
    app.put("settings", json!({"paused": true})).await;
    app
}

/// given: the old app's folder with topics, videos of both sites, marks and settings
/// when: it is imported
/// then: topics, phrases, criteria, settings, counts, scores, ratings, positions, watched and saved are the same, and the old web check is left out
#[tokio::test(flavor = "multi_thread")]
async fn everything_moves() {
    let app = paused().await;
    let old = filled(&app);
    // The title criterion counts more in this old app, but these videos have level 0 or above there.
    assert_eq!(app.switch().await["oldApp"], true);
    let result = app.post("import", json!({})).await;
    assert_eq!((&result["youtube"], &result["bilibili"], &result["topics"]), (&json!(3), &json!(1), &json!(1)), "{result}");
    let topic = app.get("topics").await[0].clone();
    assert_eq!((&topic["name"], &topic["notes"]), (&json!("Economy"), &json!("Prices and work")));
    assert!(topic["subjects"].to_string().contains("village shop day"), "{topic}");
    let first = app.get("videos/yt:oldyt00001").await;
    assert_eq!((&first["score"], &first["rating"], &first["position"], &first["subtitleStatus"], &first["claimsChecked"]), (&json!(79.0), &json!(1), &json!(120.5), &json!("done"), &json!(false)), "{first}");
    assert_eq!((&first["claims"][0]["claim"], &first["claims"][0]["check"]), (&json!("Prices rose"), &Value::Null));
    assert_eq!(app.get("videos/yt:oldyt00001/captions").await["lines"][0], json!({"start": 0.0, "end": 4.0, "text": "Prices rose in the spring.", "en": "In English."}));
    let second = app.get("videos/yt:oldyt00002").await;
    assert_eq!((&second["score"], &second["watched"], &second["saved"]), (&json!(60.0), &json!(true), &json!(true)), "{second}");
    assert_eq!(app.get("videos/bl:BV1old00001").await["score"], 79.0);
    let settings = app.get("settings").await;
    assert_eq!((&settings["criteria"]["title"]["low"], &settings["criteria"]["reasoning"]["low"]), (&json!(-20), &json!(-40)));
    assert_eq!((&settings["languages"], &settings["searchMinutes"], &settings["dailyLimit"], &settings["segments"]["sponsor"]), (&json!(["en", "ur"]), &json!(90), &json!(50), &json!("show")));
    assert_eq!(settings["custom"][0]["text"], "Shows real prices");
    drop(old);
}

/// given: an old app whose settings were never changed, so that they are only in its code
/// when: it is imported
/// then: the languages, the search interval, the daily limit, the points and the ad segments are those it used
#[tokio::test(flavor = "multi_thread")]
async fn unchanged_settings_move_too() {
    let app = paused().await;
    app.put("settings", json!({"searchMinutes": 240, "dailyLimit": 10, "segments": {"sponsor": "off"}, "criteria": {"title": {"low": -50}}})).await;
    let _old = app.old_app();
    app.post("import", json!({})).await;
    let settings = app.get("settings").await;
    assert_eq!((&settings["languages"], &settings["searchMinutes"], &settings["dailyLimit"]), (&json!(["en", "hi", "pa", "ur"]), &json!(60), &json!(120)));
    assert_eq!((&settings["segments"]["sponsor"], &settings["criteria"]["title"]["low"]), (&json!("skip"), &json!(-5)));
}

/// given: the old app's folder, with its database open in the old app
/// when: it is imported
/// then: every file in it is the same as before
#[tokio::test(flavor = "multi_thread")]
async fn the_old_folder_is_only_read() {
    let app = paused().await;
    let _open = filled(&app);
    let before = files(&app.folder("xdg/sift"));
    app.post("import", json!({})).await;
    assert!(before == files(&app.folder("xdg/sift")), "the old folder changed");
}

/// given: an import, and then a rating, a position and a topic name changed in Atelier
/// when: it is imported again, with one more video in the old app
/// then: only that video is added, and the changes stay
#[tokio::test(flavor = "multi_thread")]
async fn a_second_import_adds_only_what_is_new() {
    let app = paused().await;
    let old = filled(&app);
    app.post("import", json!({})).await;
    app.patch("videos/yt:oldyt00001", json!({"rating": -1})).await;
    app.post("videos/yt:oldyt00001/position", json!({"seconds": 300})).await;
    let topic = app.get("topics").await[0]["id"].clone();
    app.put(&format!("topics/{topic}"), json!({"name": "Prices", "notes": "Mine"})).await;
    old.video("oldyt00009", json!({"priority": 10}));
    app.post("import", json!({})).await;
    let topics = app.get("topics").await;
    assert_eq!((topics.as_array().unwrap().len(), &topics[0]["name"]), (1, &json!("Prices")));
    let video = app.get("videos/yt:oldyt00001").await;
    assert_eq!((&video["rating"], &video["position"]), (&json!(-1), &json!(300.0)));
    assert_eq!(app.get("videos?view=all").await["total"], 5);
}

/// given: an old database in which one score does not match its reading
/// when: it is imported
/// then: the import is refused with the difference, and Sift is as it was
#[tokio::test(flavor = "multi_thread")]
async fn a_failing_import_changes_nothing() {
    let app = paused().await;
    let old = filled(&app);
    old.db.execute("UPDATE videos SET score=12.0 WHERE id='oldyt00001'", []).unwrap();
    let (status, answer) = app.ask("POST", "import", json!({})).await;
    assert!(status >= 400 && answer["error"].as_str().unwrap().contains("Video oldyt00001"), "{status} {answer}");
    assert_eq!((app.get("topics").await, app.get("videos?view=all").await["total"].clone()), (json!([]), json!(0)));
    assert_eq!(app.get("settings").await["dailyLimit"], 120);
}

/// given: an imported video
/// when: scoring runs
/// then: it keeps its score with the mark until its stored transcript is read again, the web check and a new score are done
#[tokio::test(flavor = "multi_thread")]
async fn unchecked_scores_are_checked_later() {
    let app = paused().await;
    let _old = filled(&app);
    app.post("import", json!({})).await;
    let before = app.get("videos/yt:oldyt00002").await;
    assert_eq!((&before["claimsChecked"], &before["score"]), (&json!(false), &json!(60.0)));
    app.world(json!({"aiSeconds": {"check": 3}})).await;
    app.put("settings", json!({"paused": false})).await;
    app.until_asked(json!({"kind": "ai", "step": "check"}), 1).await;
    assert_eq!(app.get("videos/yt:oldyt00002").await["score"], 60.0);
    assert!(app.asked(json!({"kind": "ai", "step": "reading"})).await[0]["text"].as_str().unwrap().contains("Prices rose in the spring."));
    let after = app.until("videos/yt:oldyt00002", "its claims are checked", |now| now["claimsChecked"] == true).await;
    assert_eq!((&after["status"], &after["watched"], &after["scoredBy"]["provider"]), (&json!("scored"), &json!(true), &json!("claude")));
}

/// given: 130 unscored videos of one topic in the old app
/// when: they are imported
/// then: the 100 best are queued and the others are Not queued
#[tokio::test(flavor = "multi_thread")]
async fn the_best_100_are_queued() {
    let app = paused().await;
    let old = app.old_app();
    for at in 0..130 {
        old.video(&format!("many{at:06}"), json!({"priority": at}));
    }
    app.post("import", json!({})).await;
    assert_eq!(app.get("videos?view=all&filter=queued").await["total"], 100);
    let left = app.get("videos?view=all&filter=notQueued&limit=50").await;
    assert_eq!(left["total"], 30);
    assert!(ids(&left).iter().all(|id| *id < "yt:many000030"), "{:?}", ids(&left));
}

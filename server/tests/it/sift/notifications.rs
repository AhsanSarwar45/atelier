//! Notifications for very high scores.
use super::*;

fn videos(ids: &[&str], scores: Value) -> Value {
    let one = |id: &str| (id.to_string(), json!({"title": format!("Video {id}"), "channel_id": format!("UC{id}"), "channel": id, "scores": scores}));
    ids.iter().map(|id| one(id)).collect::<serde_json::Map<_, _>>().into()
}

fn best() -> Value {
    let mut made = old_analysis(100, true);
    for name in ["claims", "source_list", "sections", "checked", "custom", "sound", "read", "speaker", "relevance", "sources_note", "reasoning_note", "research", "sources", "reasoning"] {
        made.as_object_mut().unwrap().remove(name);
    }
    made["firsthand"] = json!("people_concerned");
    made
}

/// given: four new videos that score 100 on one day
/// when: they are scored, one is scored again, the points change, and videos with such scores are imported
/// then: the first three send one notification each, and nothing else sends one
#[tokio::test(flavor = "multi_thread")]
async fn a_very_high_first_score_is_announced() {
    let ids = ["high000001", "high000002", "high000003", "high000004"];
    let app = sift(json!({"videos": videos(&ids, best())})).await;
    app.topic("Economy", &ids).await;
    app.until("videos?view=all&filter=scored", "all are scored", |now| now["total"] == 4).await;
    let sent = app.until("notifications", "three are sent", |now| now.as_array().unwrap().len() == 3).await;
    assert!(sent[0]["title"].as_str().unwrap().contains("100") && sent[0]["video"].as_str().unwrap().starts_with("yt:high"), "{sent}");
    app.later(86400.0, 1.0);
    app.post("videos/yt:high000001/score", json!({})).await;
    app.until_asked(json!({"kind": "ai", "step": "score"}), 5).await;
    app.scored("yt:high000001").await;
    app.old_app().video("oldhigh001", json!({"analysis": old_analysis(100, true)}));
    app.post("import", json!({})).await;
    app.put("settings", json!({"criteria": {"calm": {"low": -5, "high": 60}}})).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(app.get("notifications").await.as_array().unwrap().len(), 3);
}

/// given: a foreign video that scores 100
/// when: its translation takes some seconds
/// then: it is announced once it is translated
#[tokio::test(flavor = "multi_thread")]
async fn a_foreign_video_is_announced_when_translated() {
    let mut foreign = videos(&["foreign004"], best());
    foreign["foreign004"]["language"] = json!("zh");
    foreign["foreign004"]["captions"] = json!({"zh": [[0, 4, "一。"]]});
    let app = sift(json!({"videos": foreign, "aiSeconds": {"translate": 3}})).await;
    app.topic("Economy", &["foreign004"]).await;
    app.scored("yt:foreign004").await;
    assert_eq!(app.get("notifications").await, json!([]));
    app.until("videos/yt:foreign004", "it is translated", |now| now["subtitleStatus"] == "done").await;
    app.until("notifications", "it is announced", |now| now.as_array().unwrap().len() == 1).await;
}

/// given: the limits changed to 60 points and one a day, and then notifications disabled
/// when: videos score 88
/// then: one is announced, and the next day none
#[tokio::test(flavor = "multi_thread")]
async fn the_limits_can_be_changed() {
    let app = sift(json!({})).await;
    app.put("settings", json!({"notifications": {"enabled": true, "from": 60, "perDay": 1}})).await;
    app.topic("Economy", &["limits0001", "limits0002"]).await;
    app.until("videos?view=all&filter=scored", "both are scored", |now| now["total"] == 2).await;
    app.until("notifications", "one is sent", |now| now.as_array().unwrap().len() == 1).await;
    app.put("settings", json!({"notifications": {"enabled": false}})).await;
    app.world(json!({"search": {"*": ["limits0003"]}})).await;
    app.later(86400.0, 20.0);
    app.post("search", json!({})).await;
    app.scored("yt:limits0003").await;
    assert_eq!(app.get("notifications").await.as_array().unwrap().len(), 1);
}

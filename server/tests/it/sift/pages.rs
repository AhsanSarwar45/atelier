//! What the pages list, in which order and how quickly.
use super::*;

async fn filled(fill: impl Fn(&OldApp)) -> Sift {
    let app = sift(json!({})).await;
    app.put("settings", json!({"paused": true})).await;
    let old = app.old_app();
    // The import takes the interval over: nothing is searched by itself.
    old.setting("interval_minutes", json!(0));
    fill(&old);
    app.post("import", json!({})).await;
    app
}

/// given: scored videos of which one is watched, one disliked, one foreign without a translation and one foreign with it
/// when: For you is listed
/// then: only the plain one and the translated one are there
#[tokio::test(flavor = "multi_thread")]
async fn for_you_leaves_out_what_the_user_cannot_use() {
    let app = filled(|old| {
        let scored = |more: Value| {
            let mut row = json!({"analysis": old_analysis(60, true)});
            row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            row
        };
        old.video("plain00001", scored(json!({}))).video("watched001", scored(json!({"watched": 1766700000}))).video("disliked01", scored(json!({"feedback": -1})))
            .video("foreign002", scored(json!({"language": "zh"}))).video("foreign003", scored(json!({"language": "zh", "subtitle_status": "done", "subtitles": "[[0,4,\"One.\"]]"}))).video("queued0001", json!({}));
    }).await;
    let mut listed: Vec<String> = ids(&app.get("videos?view=forYou").await).iter().map(|id| id.to_string()).collect();
    listed.sort();
    assert_eq!(listed, ["yt:foreign003", "yt:plain00001"]);
    app.patch("videos/yt:plain00001", json!({"rating": -1})).await;
    assert_eq!(ids(&app.get("videos?view=forYou").await), ["yt:foreign003"]);
}

/// given: three good videos of one creator, and one of another that is a little worse
/// when: For you is listed
/// then: the other creator is second, because each repeat of a creator costs 5 points
#[tokio::test(flavor = "multi_thread")]
async fn for_you_varies_the_creators() {
    let app = filled(|old| {
        for (id, level, channel) in [("varied0001", 62, "A"), ("varied0002", 61, "A"), ("varied0003", 60, "A"), ("varied0004", 59, "B")] {
            old.video(id, json!({"analysis": old_analysis(level, true), "channel": channel, "channel_id": format!("UC{channel}"), "title": format!("Number {level}")}));
        }
    }).await;
    assert_eq!(ids(&app.get("videos?view=forYou").await), ["yt:varied0001", "yt:varied0004", "yt:varied0002", "yt:varied0003"]);
}

/// given: videos of several states, dates and titles
/// when: All videos is searched, sorted and filtered, and the library is opened
/// then: each list has exactly the matching ones in the requested order
#[tokio::test(flavor = "multi_thread")]
async fn lists_can_be_searched_sorted_and_filtered() {
    let app = filled(|old| {
        old.video("listed0001", json!({"title": "Rice prices", "title_en": "Rice prices", "published": days_ago(3), "analysis": old_analysis(50, true)}))
            .video("listed0002", json!({"title": "大米价格", "title_en": "Rice in the north", "published": days_ago(400), "analysis": old_analysis(60, true), "saved": 1}))
            .video("listed0003", json!({"title": "Steel", "published": days_ago(20), "status": "failed", "error": "No streams"}))
            .video("listed0004", json!({"title": "Ports", "published": days_ago(10)}));
    }).await;
    for (query, expected) in [
        ("q=rice&sort=score", vec!["yt:listed0002", "yt:listed0001"]),
        ("q=rice&sort=date", vec!["yt:listed0001", "yt:listed0002"]),
        ("q=大米", vec!["yt:listed0002"]),
        ("sort=date&days=30", vec!["yt:listed0001", "yt:listed0004", "yt:listed0003"]),
        ("filter=failed", vec!["yt:listed0003"]),
        ("filter=queued", vec!["yt:listed0004"]),
        ("q=100%25", vec![]),
    ] {
        assert_eq!(ids(&app.get(&format!("videos?view=all&{query}")).await), expected, "{query}");
    }
    assert_eq!(ids(&app.get("videos?view=library&filter=saved").await), ["yt:listed0002"]);
    let page = app.get("videos?view=all&sort=date&offset=1&limit=2").await;
    assert_eq!((&page["total"], ids(&page)), (&json!(4), vec!["yt:listed0004", "yt:listed0003"]));
}

/// given: two creators, one with better videos
/// when: the creators are listed, sorted and searched, and one is opened
/// then: the better one is first, with its reputation and number of videos, and its page lists its videos
#[tokio::test(flavor = "multi_thread")]
async fn creators_have_a_reputation_and_a_page() {
    let app = filled(|old| {
        for at in 0..3 {
            old.video(&format!("good{at:06}"), json!({"analysis": old_analysis(80, true), "channel": "Good Shop", "channel_id": "UCgood"}));
            old.video(&format!("weak{at:06}"), json!({"analysis": old_analysis(20, true), "channel": "Weak Shop", "channel_id": "UCweak"}));
        }
    }).await;
    app.world(json!({})).await;
    let list = app.get("creators?sort=reputation").await;
    let found = |at: usize| (list["items"][at]["name"].clone(), list["items"][at]["scored"].clone());
    // `old_analysis` rows carry a creator key of their own, so the import must take it from the channel's ID.
    assert_eq!((found(0), found(1)), ((json!("Good Shop"), json!(3)), (json!("Weak Shop"), json!(3))), "{list}");
    assert!(list["items"][0]["reputation"].as_f64() > list["items"][1]["reputation"].as_f64());
    assert_eq!(app.get("creators?q=weak").await["total"], 1);
    let page = app.get(&format!("creators/{}", list["items"][0]["key"].as_str().unwrap())).await;
    assert_eq!((&page["name"], page["videos"]["total"].clone()), (&json!("Good Shop"), json!(3)));
}

/// given: a topic
/// when: it is paused, renamed and deleted
/// then: a paused topic is not searched, the name changes, and deleting removes its unscored videos and keeps the saved one
#[tokio::test(flavor = "multi_thread")]
async fn topics_can_be_changed() {
    let app = filled(|old| {
        old.video("topical001", json!({})).video("topical002", json!({"analysis": old_analysis(60, true), "saved": 1}));
    }).await;
    let id = app.get("topics").await[0]["id"].clone();
    app.put(&format!("topics/{id}"), json!({"name": "Prices", "notes": "", "enabled": false})).await;
    app.put("settings", json!({"paused": false, "searchMinutes": 60, "dailyLimit": 0})).await;
    let before = app.asked(json!({"kind": "yt-dlp", "what": "search"})).await.len();
    app.post("search", json!({})).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(app.asked(json!({"kind": "yt-dlp", "what": "search"})).await.len(), before, "a paused topic was searched");
    assert_eq!(app.get("topics").await[0]["name"], "Prices");
    app.ask("DELETE", &format!("topics/{id}"), Value::Null).await;
    assert_eq!((app.get("topics").await, ids(&app.get("videos?view=all").await)), (json!([]), vec!["yt:topical002"]));
}

/// given: a new topic whose second search waits for its turn
/// when: the topic is paused, and the turn comes
/// then: nothing more is searched
#[tokio::test(flavor = "multi_thread")]
async fn a_paused_topic_is_not_searched_on() {
    let app = sift(json!({})).await;
    app.put("settings", json!({"paused": true})).await;
    // The 5 seconds between two searches take 50.
    app.later(0.0, 0.1);
    let id = app.topic("Economy", &["village001"]).await;
    let runs = |now: &Value| now[0]["subjects"].as_array().unwrap().iter().flat_map(|one| one["phrases"].as_array().unwrap())
        .filter(|phrase| phrase["site"] == "youtube").map(|phrase| phrase["runs"].as_i64().unwrap()).sum::<i64>();
    app.until("topics", "the first search ended", |now| runs(now) == 1).await;
    app.put(&format!("topics/{id}"), json!({"enabled": false})).await;
    app.later(600.0, 20.0);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(app.asked(json!({"kind": "yt-dlp", "what": "search"})).await.len(), 1, "a paused topic was searched on");
}

/// given: 300,000 videos of which 3,000 are scored
/// when: a list of 30 is requested in every order, and searched
/// then: the database needs at most 10 ms for each, in the median of 7
#[tokio::test(flavor = "multi_thread")]
async fn lists_are_quick_with_300000_videos() {
    let app = filled(|old| {
        let analysis = old_analysis(60, true).to_string();
        old.db.execute_batch("BEGIN").unwrap();
        let mut add = old.db.prepare("INSERT INTO videos(id,platform,url,topic_id,title,channel,channel_id,creator,duration,published,views,status,priority,found,analysed,language,analysis,transcript) VALUES(?1,'youtube','',1,?2,?3,?3,'yt:'||?3,600,?4,?5,?6,?7,?8,?8,'en',?9,'[]')").unwrap();
        let found = chrono::Utc::now().timestamp();
        for at in 0..300_000_i64 {
            let scored = at % 100 == 0;
            add.execute(rusqlite::params![format!("n{at:010}"), format!("Market number {at}"), format!("UC{}", at % 5000), days_ago_from(at % 900), at, if scored { "done" } else { "queued" }, at % 100, found - at, scored.then_some(&analysis)]).unwrap();
        }
        drop(add);
        old.db.execute_batch("COMMIT").unwrap();
    }).await;
    quiet().await;
    for query in ["view=forYou", "view=all&sort=score", "view=all&sort=date&days=30", "view=all&sort=added&filter=notQueued&offset=3000", "view=all&q=number 77", "view=library&filter=saved"] {
        let mut spent = Vec::new();
        for _ in 0..7 {
            let answer = reqwest::get(format!("http://127.0.0.1:{}/api/sift/videos?{query}&limit=30", app.port)).await.unwrap();
            let timing = answer.headers()["server-timing"].to_str().unwrap().to_string();
            spent.push(timing.split("db;dur=").nth(1).unwrap().split([',', ';']).next().unwrap().trim().parse::<f64>().unwrap());
        }
        spent.sort_by(f64::total_cmp);
        println!("{query}: {} ms", spent[3]);
        assert!(spent[3] <= 10.0, "{query}: {spent:?} ms");
    }
}

fn days_ago_from(days: i64) -> String {
    static TODAY: std::sync::OnceLock<chrono::NaiveDate> = std::sync::OnceLock::new();
    (*TODAY.get_or_init(|| chrono::Utc::now().date_naive()) - chrono::Duration::days(days)).to_string()
}

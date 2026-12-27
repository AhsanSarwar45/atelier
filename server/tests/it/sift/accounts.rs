//! The optional YouTube and Bilibili accounts.
use super::*;

const YOUTUBE: &str = "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t1999999999\tLOGIN_INFO\tyoutube-secret-7f3\n";
const BILIBILI: &str = "# Netscape HTTP Cookie File\n.bilibili.com\tTRUE\t/\tTRUE\t1999999999\tSESSDATA\tbilibili-secret-9c1\n";

/// Every file below `folder`.
fn files(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder).into_iter().flatten().flatten().flat_map(|one| if one.path().is_dir() { files(&one.path()) } else { vec![one.path()] }).collect()
}

/// given: a new install
/// when: the accounts are listed
/// then: none is added, and each has its warning
#[tokio::test(flavor = "multi_thread")]
async fn both_are_disabled_with_a_warning() {
    let app = sift(json!({})).await;
    let accounts = app.get("accounts").await;
    for site in ["youtube", "bilibili"] {
        assert!(accounts[site]["added"] == false && accounts[site]["warning"].as_str().is_some_and(|text| !text.is_empty()), "{accounts}");
    }
    assert!(accounts["youtube"]["warning"].as_str().unwrap().contains("banned"));
}

/// given: both accounts added
/// when: videos are searched, scored and opened, and then the accounts are removed
/// then: the sign-in data is in files that only the user can read, in no log, command line, answer or chat, and is gone after removal
#[tokio::test(flavor = "multi_thread")]
async fn sign_in_data_stays_private() {
    let app = sift(json!({"bilibili": {"results": [{"bvid": "BV1private01"}]}})).await;
    app.put("accounts/youtube", json!({"cookies": YOUTUBE})).await;
    app.put("accounts/bilibili", json!({"cookies": BILIBILI})).await;
    app.topic("Economy", &["private002"]).await;
    app.scored("yt:private002").await;
    app.scored("bl:BV1private01").await;
    app.world(json!({"expired": {"private002": 1}})).await;
    app.post("videos/yt:private002/prepare", json!({"opened": true, "at": 0})).await;
    app.until_asked(json!({"kind": "yt-dlp", "cookies": true}), 1).await;
    use std::os::unix::fs::PermissionsExt;
    let secrets = ["youtube-secret-7f3", "bilibili-secret-9c1"];
    let holding: Vec<PathBuf> = files(&app.folder("data")).into_iter().filter(|file| std::fs::read(file).is_ok_and(|data| secrets.iter().any(|secret| String::from_utf8_lossy(&data).contains(secret)))).collect();
    assert_eq!(holding.len(), 2, "{holding:?}");
    for file in &holding {
        assert_eq!(std::fs::metadata(file).unwrap().permissions().mode() & 0o777, 0o600, "{file:?}");
    }
    let accounts = app.get("accounts").await.to_string();
    let programs: String = app.asked(json!({})).await.iter().filter(|one| one["kind"] != "http").map(|one| one.to_string()).collect();
    assert!(secrets.iter().all(|secret| !accounts.contains(secret) && !programs.contains(secret)));
    for site in ["youtube", "bilibili"] {
        app.ask("DELETE", &format!("accounts/{site}"), Value::Null).await;
    }
    assert!(holding.iter().all(|file| !file.exists()), "{holding:?}");
}

/// given: a YouTube account
/// when: the background searches and scores, and then the user opens a video
/// then: only the lookup of the opened video uses the account
#[tokio::test(flavor = "multi_thread")]
async fn the_background_never_uses_the_youtube_account() {
    let app = sift(json!({})).await;
    app.put("accounts/youtube", json!({"cookies": YOUTUBE})).await;
    app.topic("Economy", &["account001", "account002"]).await;
    app.scored("yt:account001").await;
    app.scored("yt:account002").await;
    assert_eq!(app.asked(json!({"kind": "yt-dlp", "cookies": true})).await.len(), 0);
    app.world(json!({"expired": {"account001": 1}})).await;
    app.post("videos/yt:account001/prepare", json!({"opened": true, "at": 0})).await;
    assert_eq!(app.until_asked(json!({"kind": "yt-dlp", "cookies": true}), 1).await[0]["id"], "account001");
}

/// given: a Bilibili account, and one video with captions and one without
/// when: both are scored
/// then: the first uses its captions, the second speech recognition, and the background sends the account only when it asks for captions
#[tokio::test(flavor = "multi_thread")]
async fn bilibili_captions_replace_speech_recognition() {
    let app = sift(json!({"search": {"*": []}, "bilibili": {"results": [{"bvid": "BV1caption01"}, {"bvid": "BV1silent001"}], "captions": {"BV1caption01": [[0, 4, "字幕在这里。"]]}}})).await;
    app.put("accounts/bilibili", json!({"cookies": BILIBILI})).await;
    app.post("topics", json!({"name": "Economy", "notes": ""})).await;
    app.scored("bl:BV1caption01").await;
    app.scored("bl:BV1silent001").await;
    assert_eq!(app.get("videos/bl:BV1caption01/captions").await["lines"][0]["text"], "字幕在这里。");
    assert_eq!(app.asked(json!({"kind": "speech", "do": "recognise"})).await.len(), 1);
    for one in app.asked(json!({"kind": "http"})).await {
        if one["cookie"].as_str().is_some_and(|cookie| cookie.contains("SESSDATA")) {
            assert!(one["path"].as_str().unwrap().contains("/player/"), "the account was sent to {one}");
        }
    }
}

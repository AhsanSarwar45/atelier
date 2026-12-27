//! English captions and the English sound track.
use super::*;

fn lines(count: usize) -> Value {
    (0..count).map(|at| json!([at * 5, at * 5 + 5, format!("第{at}行文字。")])).collect()
}

/// given: a Chinese video of 100 minutes that is not translated
/// when: the user opens it at 50 minutes
/// then: the lines from there are translated before the first ones, and the captions show them as they arrive
#[tokio::test(flavor = "multi_thread")]
async fn captions_begin_at_the_users_position() {
    let app = sift(json!({"videos": {"foreign001": {"language": "zh", "duration": 6000, "captions": {"zh": lines(1200)}}}, "aiSeconds": {"translate": 1}})).await;
    app.put("settings", json!({"backgroundTranslation": false})).await;
    app.topic("Economy", &["foreign001"]).await;
    app.scored("yt:foreign001").await;
    app.post("videos/yt:foreign001/prepare", json!({"opened": true, "at": 3000})).await;
    app.until("videos/yt:foreign001/captions", "the user's place is translated", |now| now["lines"][600]["en"].is_string()).await;
    let asked = app.until_asked(json!({"kind": "ai", "step": "translate"}), 6).await;
    let first = |line: i64| asked.iter().position(|one| one["numbers"].as_array().unwrap().contains(&json!(line)));
    assert!(first(600).is_some_and(|at| at < 6) && first(0).is_none_or(|at| at >= 6), "{:?} {:?}", first(600), first(0));
    app.until("videos/yt:foreign001", "all is translated", |now| now["subtitleStatus"] == "done").await;
    assert_eq!(app.get("videos/yt:foreign001/captions").await["lines"][0], json!({"start": 0.0, "end": 5.0, "text": "第0行文字。", "en": "English line 0"}));
}

/// given: a user who understands Chinese
/// when: a Chinese video is scored and opened
/// then: it is never translated
#[tokio::test(flavor = "multi_thread")]
async fn an_understood_language_is_not_translated() {
    let app = sift(json!({"videos": {"known00001": {"title": "菜市场的一天", "language": "zh", "captions": {"zh": lines(4)}}}})).await;
    app.put("settings", json!({"languages": ["en", "zh"]})).await;
    app.topic("Economy", &["known00001"]).await;
    let video = app.scored("yt:known00001").await;
    app.post("videos/yt:known00001/prepare", json!({"opened": true, "at": 0})).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!((app.asked(json!({"kind": "ai", "step": "translate"})).await.len(), &video["title"]), (0, &json!("菜市场的一天")));
    assert_eq!(ids(&app.get("videos?view=forYou").await), ["yt:known00001"]);
}

/// given: an AI that leaves out one line of four
/// when: the video is translated
/// then: only that line is requested again
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_line_is_requested_alone() {
    let app = sift(json!({"videos": {"skipped001": {"language": "zh", "captions": {"zh": lines(4)}}}, "ai": {"skipLines": [2]}})).await;
    app.topic("Economy", &["skipped001"]).await;
    app.scored("yt:skipped001").await;
    app.until("videos/yt:skipped001", "it is translated", |now| now["subtitleStatus"] == "done").await;
    let asked: Vec<Value> = app.asked(json!({"kind": "ai", "step": "translate"})).await.iter().map(|one| one["numbers"].clone()).collect();
    assert_eq!(asked, [json!([0, 1, 2, 3]), json!([2])]);
    assert_eq!(app.get("videos/yt:skipped001/captions").await["lines"][2]["en"], "English line 2");
}

/// given: an AI that cannot translate
/// when: the translation fails, and Try again is pressed with a working one
/// then: the failure has a reason, and then it is translated
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_translation_can_be_tried_again() {
    let app = sift(json!({"videos": {"failed0001": {"language": "zh", "captions": {"zh": lines(4)}}}, "aiFails": {"translate": ["prose"]}})).await;
    app.topic("Economy", &["failed0001"]).await;
    app.scored("yt:failed0001").await;
    let failed = app.until("videos/yt:failed0001", "it fails", |now| now["subtitleStatus"] == "failed").await;
    assert!(failed["subtitleError"].is_string(), "{failed}");
    app.world(json!({"aiFails": {"translate": ["ok"]}})).await;
    app.post("videos/yt:failed0001/translate", json!({"at": 0})).await;
    app.until("videos/yt:failed0001", "it is translated", |now| now["subtitleStatus"] == "done").await;
}

/// The strength of one tone in `sound`, 44.1 kHz mono (Goertzel).
fn tone(sound: &[f32], from: f64, to: f64, hertz: f64) -> f64 {
    let part = &sound[(from * 44100.0) as usize..(to * 44100.0) as usize];
    let step = 2.0 * (std::f64::consts::TAU * hertz / 44100.0).cos();
    let (mut one, mut two) = (0.0, 0.0);
    for sample in part {
        (one, two) = (f64::from(*sample) + step * one - two, one);
    }
    (one * one + two * two - step * one * two).max(0.0).sqrt() * 2.0 / part.len() as f64
}

/// given: a translated video in which somebody speaks during the first 14 of 30 seconds
/// when: the English sound is requested piece by piece
/// then: the pieces join without a gap, the original voice is silent during English speech, and the other sounds stay
#[tokio::test(flavor = "multi_thread")]
async fn english_audio_replaces_only_the_voice() {
    let app = sift(json!({"videos": {"english001": {"language": "zh", "captions": {"zh": [[0, 4, "一。"], [4, 9, "二。"], [9, 14, "三。"]]}}}})).await;
    app.topic("Economy", &["english001"]).await;
    app.until("videos/yt:english001", "it is translated", |now| now["subtitleStatus"] == "done").await;
    let piece = |name: String| reqwest::get(format!("http://127.0.0.1:{}/api/sift/videos/yt:english001/english/1/{name}", app.port));
    let mut whole = piece("init".into()).await.unwrap().error_for_status().unwrap().bytes().await.unwrap().to_vec();
    for number in 0.. {
        let made = piece(number.to_string()).await.unwrap();
        if made.status() == 404 {
            break;
        }
        whole.extend(made.error_for_status().unwrap().bytes().await.unwrap());
    }
    let scratch = tempfile::tempdir().unwrap();
    let file = scratch.path().join("english.mp4");
    std::fs::write(&file, whole).unwrap();
    let times = Command::new("ffprobe").args(["-v", "error", "-show_entries", "packet=pts,duration", "-of", "csv=p=0"]).arg(&file).output().unwrap();
    let times: Vec<(i64, i64)> = String::from_utf8_lossy(&times.stdout).lines().filter_map(|line| {
        let mut parts = line.split(',').map(|part| part.parse().ok());
        Some((parts.next()??, parts.next()??))
    }).collect();
    assert!(times.len() > 1200, "{} blocks", times.len());
    assert!(times.windows(2).all(|pair| pair[0].0 + pair[0].1 == pair[1].0), "a gap between two blocks");
    let sound = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&file).args(["-ac", "1", "-ar", "44100", "-f", "f32le", "-"]).output().unwrap().stdout;
    let sound: Vec<f32> = sound.chunks_exact(4).map(|four| f32::from_le_bytes(four.try_into().unwrap())).collect();
    let (english, voice, rest) = (tone(&sound, 0.5, 2.5, 1320.0), tone(&sound, 0.5, 2.5, 440.0), tone(&sound, 0.5, 2.5, 880.0));
    assert!(english > 0.02 && rest > 0.02 && voice < rest / 50.0, "English {english}, original voice {voice}, other sounds {rest}");
    let (video, voice) = (tone(&sound, 22.0, 28.0, 220.0), tone(&sound, 22.0, 28.0, 440.0));
    assert!(video.max(voice) > 0.005, "the original sound is missing where nobody speaks");
}

/// given: a translated video whose original sound loads slowly
/// when: a piece of its English sound is requested
/// then: the English is spoken meanwhile, once for each passage, at the speed that fits its time
#[tokio::test(flavor = "multi_thread")]
async fn english_is_spoken_while_the_original_loads() {
    let text = "This line has so many words that nobody could say all of them at a normal speed in only four seconds.";
    let app = sift(json!({"videos": {"spoken0001": {"language": "zh", "captions": {"zh": [[0, 4, "一。"], [4, 9, "二。"], [9, 14, "三。"]]}}},
        "ai": {"translate": {"lines": [{"n": 0, "en": text}, {"n": 1, "en": "A short line."}, {"n": 2, "en": "Another one."}]}}})).await;
    app.topic("Economy", &["spoken0001"]).await;
    app.until("videos/yt:spoken0001", "it is translated", |now| now["subtitleStatus"] == "done").await;
    // The voice is chosen from other places first. Only then does a piece begin.
    let piece = |number: u32| reqwest::get(format!("http://127.0.0.1:{}/api/sift/videos/yt:spoken0001/english/1/{number}", app.port));
    assert_eq!(piece(2).await.unwrap().status(), 200);
    app.world(json!({"slowLinks": 1.0})).await;
    let before = app.asked(json!({"kind": "speech"})).await.len();
    assert_eq!(piece(0).await.unwrap().status(), 200);
    let done = app.asked(json!({"kind": "speech"})).await.split_off(before);
    assert_eq!(done.first().map(|one| one["do"].clone()), Some(json!("speak")), "the original sound was loaded first: {done:?}");
    let spoken: Vec<_> = done.iter().filter(|one| one["text"] == text).collect();
    assert_eq!(spoken.len(), 1, "it was spoken more than once: {done:?}");
    assert!(spoken[0]["speed"].as_f64().unwrap() > 1.2, "{spoken:?}");
}

/// given: more than 2 GB of cached sound
/// when: another piece is made
/// then: the oldest files are removed until the cache is below 2 GB, and the newest stay
#[tokio::test(flavor = "multi_thread")]
async fn the_cache_stays_below_2_gb() {
    let app = sift(json!({"videos": {"cached0001": {"language": "zh"}}})).await;
    app.topic("Economy", &["cached0001"]).await;
    app.until("videos/yt:cached0001", "it is translated", |now| now["subtitleStatus"] == "done").await;
    let cache = app.folder("data/sift/cache");
    for (at, name) in ["oldest", "older", "newest"].iter().enumerate() {
        // Only the length counts; these files take no space on the disk.
        let file = std::fs::File::create(cache.join(name)).unwrap();
        file.set_len(900_000_000).unwrap();
        file.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600 * (3 - at as u64))).unwrap();
    }
    let answer = reqwest::get(format!("http://127.0.0.1:{}/api/sift/videos/yt:cached0001/english/1/0", app.port)).await.unwrap();
    assert_eq!(answer.status(), 200);
    let begun = Instant::now();
    while cache.join("oldest").exists() {
        assert!(begun.elapsed() < Duration::from_secs(10), "the cache is above 2 GB");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(cache.join("older").exists() && cache.join("newest").exists());
}

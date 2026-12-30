//! YouTube, read with yt-dlp.

use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use super::limiter::{Ask, Turn};
use super::{chapters, day, ytdlp, Captions, Found, Kind, Part, Row, Sheet, Site, Track, Trouble};
use crate::sift::accounts::{Account, Copy};
use crate::sift::{clock, Sift};

/// The apps yt-dlp can look like that need no token from a browser, those that
/// are given the most first. YouTube refuses them one by one, so Sift begins
/// with the one that worked last.
pub const IDENTITIES: [&str; 4] = ["tv_samsung", "visionos", "ios_producer", "web_embedded"];
/// Those that YouTube gives no captions, also when the video has some.
const WITHOUT_CAPTIONS: [&str; 1] = ["ios_producer"];
/// Those that work with the user's account.
const WITH_ACCOUNT: [&str; 2] = ["tv_downgraded", "web"];
const LAST: &str = "youtube.identity";
/// How long Sift begins with the one that worked last. Then it begins with the
/// first again, which YouTube may no longer refuse.
const STAYS: f64 = 6.0 * 3600.0;
/// How long one of them has to answer.
const PATIENCE: Duration = Duration::from_secs(10);
const SEARCH: Duration = Duration::from_secs(60);
/// How long before it expires a link is replaced.
const MARGIN: f64 = 1800.0;
/// How long a link works that does not say.
const USUAL: f64 = 5400.0;

/// The part of a results address that asks for videos of the last month, the
/// last year, or any time.
pub fn span(days: Option<u32>) -> &'static str {
    match days {
        Some(..=31) => "EgQIBBAB",
        Some(_) => "EgQIBRAB",
        None => "EgIQAQ%253D%253D",
    }
}

pub async fn search(sift: &Sift, phrase: &str, days: Option<u32>) -> Result<Vec<Row>, Trouble> {
    let phrase: String = url_encoded(phrase);
    list(sift, &format!("https://www.youtube.com/results?search_query={phrase}&sp={}", span(days)), 20).await
}

pub async fn uploads(sift: &Sift, channel: &str) -> Result<Vec<Row>, Trouble> {
    list(sift, &format!("https://www.youtube.com/channel/{channel}/videos"), 8).await
}

fn url_encoded(text: &str) -> String {
    text.bytes().map(|byte| match byte {
        b' ' => "+".into(),
        byte if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) => char::from(byte).to_string(),
        byte => format!("%{byte:02X}"),
    }).collect()
}

async fn list(sift: &Sift, address: &str, most: u32) -> Result<Vec<Row>, Trouble> {
    let most = most.to_string();
    let out = ytdlp::run(sift, &["--flat-playlist", "--extractor-args", "youtubetab:approximate_date", "--playlist-end", &most, "-j", address], SEARCH).await?;
    Ok(String::from_utf8_lossy(&out).lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).filter_map(|entry| row(&entry)).collect())
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string)
}

/// A video of a list. What is live, or has no length yet, is left out.
fn row(entry: &Value) -> Option<Row> {
    let own = text(&entry["id"]).filter(|own| Site::of(&Site::YouTube.id(own)).is_some())?;
    if matches!(entry["live_status"].as_str(), Some("is_live" | "is_upcoming")) {
        return None;
    }
    Some(Row {
        thumb: Some(format!("https://i.ytimg.com/vi/{own}/hqdefault.jpg")),
        title: text(&entry["title"])?,
        channel: text(&entry["channel"]).or_else(|| text(&entry["uploader"])).unwrap_or_default(),
        creator: text(&entry["channel_id"]),
        duration: entry["duration"].as_f64().filter(|seconds| *seconds > 0.0)?,
        published: entry["timestamp"].as_f64().map(clock::date).or_else(|| entry["upload_date"].as_str().and_then(day)),
        views: entry["view_count"].as_i64(),
        own,
    })
}

/// The identities in the order they are tried, those with the user's account
/// first. `refused` gave links that YouTube then refused, so it comes last.
fn order(last: Option<&str>, account: bool, refused: Option<&str>) -> Vec<&'static str> {
    let mut own = IDENTITIES;
    let place = |name: Option<&str>| IDENTITIES.iter().position(|one| Some(*one) == name);
    own.rotate_left(place(refused).map(|at| at + 1).or(place(last)).unwrap_or_default());
    let mut order: Vec<_> = WITH_ACCOUNT.into_iter().filter(|_| account).chain(own).collect();
    if let Some(at) = order.iter().position(|name| Some(*name) == refused) {
        order.rotate_left(at + 1);
    }
    order
}

/// Look a video up. The identities are tried one after another until one
/// gives its streams.
pub async fn lookup(sift: &Sift, own: &str, turn: Turn, account: Option<Account>, refused: Option<&str>) -> Result<Found, Trouble> {
    let kept: Option<(String, f64)> = sift.store.kept(LAST).ok().flatten();
    let last = kept.filter(|(_, since)| sift.clock.now() - since < STAYS).map(|(identity, _)| identity);
    let order = order(last.as_deref(), account.is_some(), refused);
    let mut worst = None;
    let mut poor = None;
    for (at, identity) in order.into_iter().enumerate() {
        if at > 0 {
            // Another request was refused as every identity in the meantime.
            if sift.limiter(Site::YouTube).pauses(sift.clock.now(), turn) {
                break;
            }
            sift.limiter(Site::YouTube).also(&sift.clock, &sift.store, Ask::Lookup);
        }
        let cookies = account.as_ref().filter(|_| WITH_ACCOUNT.contains(&identity)).map(Account::copy).transpose().map_err(Trouble::Offline)?;
        match ask(sift, None, own, identity, cookies.as_ref().map(Copy::file)).await {
            Ok(found) if found.parts[0].tracks.iter().any(|track| track.kind == Kind::Video) => {
                if cookies.is_none() && last.as_deref() != Some(identity) {
                    let _ = sift.store.keep(LAST, &(identity, sift.clock.now()));
                }
                return Ok(found);
            }
            // It knows the video but gives it no streams.
            Ok(found) => poor = Some(found),
            Err(trouble @ Trouble::Video(_)) => return Err(trouble),
            // A refusal says the most about the requests to come.
            Err(trouble) => {
                if !matches!(worst, Some(Trouble::Refused(_))) {
                    worst = Some(trouble);
                }
            }
        }
    }
    poor.map(Ok).unwrap_or_else(|| Err(worst.unwrap_or_else(|| Trouble::Offline("The lookup gave nothing".into()))))
}

/// The captions of a video. When the identity that gave its streams is given
/// none, they are asked for once as the others.
pub async fn captions_of<'a>(sift: &Sift, own: &str, found: &'a Found) -> Option<&'a Captions> {
    if found.captions.is_some() || !found.identity.is_some_and(|identity| WITHOUT_CAPTIONS.contains(&identity)) {
        return found.captions.as_ref();
    }
    let asked = found.elsewhere.get_or_try_init(|| async {
        let mut answer = Ok(None);
        for identity in IDENTITIES.into_iter().filter(|identity| !WITHOUT_CAPTIONS.contains(identity)) {
            sift.limiter(Site::YouTube).also(&sift.clock, &sift.store, Ask::Lookup);
            answer = ask(sift, None, own, identity, None).await.map(|found| found.captions);
            if answer.is_ok() {
                break;
            }
        }
        answer
    }).await;
    asked.unwrap_or_else(|trouble| {
        // Without captions the speech can still be recognised.
        tracing::info!("Sift: the captions of {own} were not found: {}", trouble.text());
        &None
    }).as_ref()
}

/// Ask for a video as one identity.
pub async fn ask(sift: &Sift, program: Option<&Path>, own: &str, identity: &'static str, cookies: Option<&Path>) -> Result<Found, Trouble> {
    let extractor = format!("youtube:player_client={identity};skip=hls,translated_subs");
    let page = Site::YouTube.page(own);
    let cookies = cookies.map(|file| file.to_string_lossy().into_owned());
    let mut args = vec!["--skip-download", "--extractor-args", &extractor];
    if let Some(file) = &cookies {
        args.extend(["--cookies", file]);
    }
    args.extend(["-j", &page]);
    let out = match program {
        Some(program) => ytdlp::run_as(sift, program, &args, PATIENCE).await?,
        None => ytdlp::run(sift, &args, PATIENCE).await?,
    };
    let info: Value = serde_json::from_slice(&out).map_err(|_| Trouble::Unreadable("yt-dlp gave an answer that is not JSON".into()))?;
    found(&info, sift.clock.now()).map(|found| Found { identity: Some(identity), ..found }).ok_or_else(|| Trouble::Unreadable("yt-dlp gave an answer without a title".into()))
}

fn found(info: &Value, now: f64) -> Option<Found> {
    let row = Row {
        // A stream that is live has no length.
        ..row(info).or_else(|| row(&{ let mut live = info.clone(); live["duration"] = 1.into(); live["live_status"] = Value::Null; live }).map(|row| Row { duration: 0.0, ..row }))?
    };
    let formats = info["formats"].as_array().map(Vec::as_slice).unwrap_or_default();
    let captions = captions(info);
    let description = info["description"].as_str().unwrap_or_default().to_string();
    let named: Vec<(f64, String)> = info["chapters"].as_array().into_iter().flatten()
        .filter_map(|one| Some((one["start_time"].as_f64()?, text(&one["title"])?))).collect();
    let tracks = tracks(formats);
    let expires = tracks.iter().filter_map(|track| parameter(&track.urls[0], "expire")?.parse::<f64>().ok()).reduce(f64::min).map_or(now + USUAL, |at| at - MARGIN);
    let headers = info["http_headers"].as_object().or_else(|| formats.first()?["http_headers"].as_object()).into_iter().flatten()
        .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string()))).collect();
    Some(Found {
        language: text(&info["language"]).or_else(|| captions.as_ref().map(|captions| captions.language.clone())),
        chapters: if named.len() >= 2 { named } else { chapters(&description, row.duration) },
        sheets: sheets(formats),
        parts: vec![Part { start: 0.0, seconds: row.duration, name: String::new(), number: 1, tracks }],
        row, description, captions, headers, expires, looked: now,
        identity: None, elsewhere: Default::default(), whole: Default::default(),
    })
}

/// The track of captions in the language that is spoken: the uploader's, else
/// YouTube's own recognition, else any other of the uploader's.
fn captions(info: &Value) -> Option<Captions> {
    let track = |list: &str, language: &str, automatic: bool| {
        let url = info[list][language].as_array()?.iter().find(|track| track["ext"] == "json3")?["url"].as_str()?;
        Some(Captions { urls: vec![(0.0, url.into())], language: language.trim_end_matches("-orig").into(), automatic })
    };
    let names = |list: &str| -> Vec<String> { info[list].as_object().into_iter().flatten().map(|(name, _)| name.clone()).filter(|name| name != "live_chat").collect() };
    let base = |code: &str| code.split('-').next().unwrap_or_default().to_string();
    let (own, automatic) = (names("subtitles"), names("automatic_captions"));
    let spoken = text(&info["language"]).map(|code| base(&code)).or_else(|| automatic.iter().find(|name| name.ends_with("-orig")).map(|name| base(name)))
        .or_else(|| written_in(info["title"].as_str()?).map(str::to_string));
    let same = |name: &&String| spoken.as_ref().is_some_and(|spoken| base(name) == *spoken);
    let original = |name: &&String| name.ends_with("-orig");
    own.iter().find(same).and_then(|name| track("subtitles", name, false))
        .or_else(|| automatic.iter().find(|name| original(name) && same(name)).or_else(|| automatic.iter().find(original)).and_then(|name| track("automatic_captions", name, true)))
        .or_else(|| own.iter().find(|name| base(name) == "en").or(own.first()).and_then(|name| track("subtitles", name, false)))
}

/// The language of a title whose letters only one language is written in.
fn written_in(title: &str) -> Option<&'static str> {
    let has = |letters: std::ops::RangeInclusive<char>| title.chars().any(|letter| letters.contains(&letter));
    match () {
        () if has('\u{3041}'..='\u{30fa}') => Some("ja"),
        () if has('\u{ac00}'..='\u{d7a3}') => Some("ko"),
        () if has('\u{4e00}'..='\u{9fff}') => Some("zh"),
        () if has('\u{e01}'..='\u{e3a}') => Some("th"),
        () => None,
    }
}

/// The lines of a caption file: (start, seconds, text).
pub fn lines(captions: &Value) -> Vec<(f64, f64, String)> {
    let rounded = |milliseconds: f64| (milliseconds / 10.0).round() / 100.0;
    captions["events"].as_array().into_iter().flatten().filter_map(|event| {
        let words: String = event["segs"].as_array()?.iter().filter_map(|piece| piece["utf8"].as_str()).collect();
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        (!words.is_empty()).then(|| (rounded(event["tStartMs"].as_f64().unwrap_or_default()), rounded(event["dDurationMs"].as_f64().unwrap_or_default()), words))
    }).collect()
}

fn sheets(formats: &[Value]) -> Vec<Sheet> {
    let Some(format) = formats.iter().find(|format| format["format_id"] == "sb0") else { return Vec::new() };
    let count = |name: &str, most: u32| format[name].as_u64().and_then(|count| u32::try_from(count).ok()).filter(|count| (1..=most).contains(count));
    let (Some(columns), Some(rows), Some(width), Some(height)) = (count("columns", 20), count("rows", 20), count("width", 1000), count("height", 1000)) else { return Vec::new() };
    format["fragments"].as_array().into_iter().flatten().filter_map(|one| Some(Sheet { url: text(&one["url"])?, columns, rows, width, height })).collect()
}

/// The streams the player can switch between: one for each height and codec,
/// and the best sound in the original language.
fn tracks(formats: &[Value]) -> Vec<Track> {
    let codec = |format: &Value, name: &str| text(&format[name]).filter(|codec| codec != "none");
    let usable: Vec<&Value> = formats.iter().filter(|format| {
        format["protocol"].as_str().is_none_or(|protocol| protocol == "https")
            && format["container"].as_str().is_none_or(|container| container.ends_with("_dash"))
            && !format["format_id"].as_str().unwrap_or("-").ends_with("-drc")
            && format["url"].is_string() && format["has_drm"] != true
    }).collect();
    let rate = |format: &Value| format["tbr"].as_f64().unwrap_or_default();
    let family = |codecs: &str| codecs.split('.').next().unwrap_or_default().replace("vp09", "vp9");
    let mut videos: Vec<(&Value, String, String)> = usable.iter()
        .filter(|format| codec(format, "acodec").is_none() && format["height"].as_u64().is_some_and(|height| height >= 144))
        .filter(|format| format["dynamic_range"].as_str().is_none_or(|range| range == "SDR"))
        .filter_map(|format| codec(format, "vcodec").map(|codecs| (*format, family(&codecs), codecs))).collect();
    let modern = if videos.iter().any(|(_, family, _)| family == "vp9") { "vp9" } else { "av01" };
    videos.retain(|(_, family, _)| family == "avc1" || family == modern);
    let height = |format: &Value| format["height"].as_u64().unwrap_or_default();
    videos.sort_by(|(a, a_family, _), (b, b_family, _)| (a_family, height(a)).cmp(&(b_family, height(b)))
        .then(b["fps"].as_f64().unwrap_or_default().total_cmp(&a["fps"].as_f64().unwrap_or_default())).then(rate(b).total_cmp(&rate(a))));
    videos.dedup_by(|(a, a_family, _), (b, b_family, _)| a_family == b_family && height(a) == height(b));

    let audio: Vec<(&Value, String)> = usable.iter().filter(|format| codec(format, "vcodec").is_none())
        .filter_map(|format| codec(format, "acodec").map(|codecs| (*format, codecs))).collect();
    let preference = |format: &Value| format["language_preference"].as_i64().unwrap_or(-1);
    let original = audio.iter().map(|(format, _)| preference(format)).max();
    let best = |name: &str| audio.iter().filter(|(format, codecs)| Some(preference(format)) == original && codecs.starts_with(name))
        .max_by(|(a, _), (b, _)| rate(a).total_cmp(&rate(b)));

    let number = |format: &Value, name: &str| format[name].as_u64().and_then(|number| u32::try_from(number).ok()).unwrap_or_default();
    let track = |format: &Value, kind: Kind, codecs: &str| -> Option<Track> {
        let webm = format["ext"] == "webm";
        let url = text(&format["url"])?;
        Some(Track {
            id: text(&format["format_id"]).filter(|id| id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'))?,
            kind,
            mime: match (kind, webm) {
                (Kind::Video, false) => "video/mp4",
                (Kind::Video, true) => "video/webm",
                (Kind::Audio, false) => "audio/mp4",
                (Kind::Audio, true) => "audio/webm",
            },
            codecs: codecs.into(),
            width: number(format, "width"), height: number(format, "height"),
            fps: format["fps"].as_f64().unwrap_or_default(),
            bandwidth: (rate(format) * 1000.0) as u64,
            language: text(&format["language"]).or_else(|| text(&format["language_code"])),
            bytes: format["filesize"].as_u64().or_else(|| parameter(&url, "clen")?.parse().ok()),
            urls: vec![url],
            place: tokio::sync::OnceCell::new(), pieces: Default::default(), files: None,
        })
    };
    let videos = videos.iter().filter_map(|(format, _, codecs)| track(format, Kind::Video, codecs));
    videos.chain(["mp4a", "opus"].into_iter().filter_map(best).filter_map(|(format, codecs)| track(format, Kind::Audio, codecs))).collect()
}

/// A parameter of an address.
fn parameter<'a>(url: &'a str, name: &str) -> Option<&'a str> {
    url.split_once('?')?.1.split('&').find_map(|pair| pair.split_once('=').filter(|(key, _)| *key == name)).map(|(_, value)| value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_identity_after_the_one_with_refused_links_is_tried_first() {
        assert_eq!(order(None, false, None), IDENTITIES);
        assert_eq!(order(Some("ios_producer"), false, None), ["ios_producer", "web_embedded", "tv_samsung", "visionos"]);
        let mut refused = "visionos";
        let tried: Vec<_> = (0..4).map(|_| {
            refused = order(Some(refused), false, Some(refused))[0];
            refused
        }).collect();
        assert_eq!(tried, ["ios_producer", "web_embedded", "tv_samsung", "visionos"]);
        assert_eq!(order(None, true, Some("tv_samsung"))[..3], ["tv_downgraded", "web", "visionos"]);
        assert_eq!(order(None, true, Some("tv_downgraded"))[0], "web");
        assert_eq!(order(None, true, Some("web"))[0], IDENTITIES[0]);
    }

    #[test]
    fn the_best_stream_of_each_height_and_the_original_sound_are_kept() {
        let video = |id: &str, codec: &str, height: u32, fps: u32| json!({"format_id": id, "vcodec": codec, "acodec": "none", "height": height, "fps": fps, "tbr": 100, "url": "https://a/?expire=9000", "protocol": "https", "container": "mp4_dash"});
        let audio = |id: &str, preference: i32| json!({"format_id": id, "vcodec": "none", "acodec": "mp4a.40.2", "language_preference": preference, "tbr": 128, "url": "https://a/", "protocol": "https", "container": "m4a_dash"});
        let kept = tracks(&[
            video("136", "avc1.4d401f", 720, 30), video("298", "avc1.4d4020", 720, 60), video("398", "av01.0.05M.08", 720, 30), video("247", "vp9", 720, 30),
            audio("140-0", -1), audio("140-1", 10), audio("140-drc", 10),
            json!({"format_id": "18", "vcodec": "avc1.42", "acodec": "mp4a.40.2", "height": 360, "url": "https://a/", "protocol": "https"}),
        ]);
        assert_eq!(kept.iter().map(|track| track.id.as_str()).collect::<Vec<_>>(), ["298", "247", "140-1"]);
    }

    #[test]
    fn captions_in_the_spoken_language_come_first() {
        let track = |url: &str| json!([{"ext": "vtt", "url": "no"}, {"ext": "json3", "url": url}]);
        let info = json!({"language": "zh-CN", "subtitles": {"en": track("english"), "live_chat": track("chat")}, "automatic_captions": {"en": track("translated"), "zh-Hans-orig": track("own")}});
        assert_eq!(captions(&info), Some(Captions { urls: vec![(0.0, "own".into())], language: "zh-Hans".into(), automatic: true }));
        let info = json!({"language": "en", "subtitles": {"de": track("german"), "en-GB": track("english")}});
        assert_eq!(captions(&info).map(|captions| captions.urls), Some(vec![(0.0, "english".into())]));
        // YouTube does not always say which language is spoken.
        for (title, chosen) in [("28歲的我竟被撩得心動！", "chinese"), ("この街で暮らす", "japanese"), ("한국 경제", "arabic"), ("An untold story", "arabic")] {
            let info = json!({"title": title, "language": null, "subtitles": {"ar": track("arabic"), "zh-Hans": track("chinese"), "ja": track("japanese")}});
            assert_eq!(captions(&info).map(|captions| captions.urls), Some(vec![(0.0, chosen.into())]), "{title}");
        }
    }
}

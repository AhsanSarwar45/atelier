//! RuTube over the addresses that its own pages read. Its videos are open to
//! everyone, so it takes no account.

use std::time::Duration;

use serde_json::Value;

use super::{chapters, Captions, Found, Kind, Part, Row, Site, Track, Trouble};
use crate::sift::{web, Sift};

const API: &str = "https://rutube.ru/api";
const PATIENCE: Duration = Duration::from_secs(20);
/// How long the links of a video are used, in seconds. They work for a day.
const USUAL: f64 = 6.0 * 3600.0;
/// Videos taken from a search, which gives about a hundred at once.
const RESULTS: usize = 20;
/// Videos taken from a channel, which lists 20, the newest first.
const UPLOADS: usize = 8;
/// What the sound of its largest quality has, in bits a second.
const SOUND: u64 = 192_000;

/// Videos about `phrase` of the last `days`, or of any time.
pub async fn search(sift: &Sift, phrase: &str, days: Option<u32>) -> Result<Vec<Row>, Trouble> {
    let since = days.map(|days| ("created", if days > 31 { "year" } else { "month" }));
    let query: Vec<(&str, &str)> = [("query", phrase), ("format", "json")].into_iter().chain(since).collect();
    rows(&api(sift, "search/video/", &query).await?, RESULTS)
}

/// The newest videos of the channel `own`.
pub async fn uploads(sift: &Sift, own: &str) -> Result<Vec<Row>, Trouble> {
    rows(&api(sift, &format!("video/person/{own}/"), &[("page", "1"), ("format", "json")]).await?, UPLOADS)
}

async fn text(sift: &Sift, address: &str, query: &[(&str, &str)]) -> Result<String, Trouble> {
    let answer = sift.web.get(address).query(query).timeout(PATIENCE).send().await.map_err(|error| Trouble::Offline(web::why(&error)))?;
    match answer.status().as_u16() {
        200 => answer.text().await.map_err(|error| Trouble::Offline(web::why(&error))),
        404 | 410 => Err(Trouble::Video("RuTube has no such page".into())),
        status @ (401 | 403 | 429) => Err(Trouble::Refused(format!("RuTube refused the request ({status})"))),
        status => Err(Trouble::Unreadable(format!("RuTube answered {status}"))),
    }
}

async fn api(sift: &Sift, path: &str, query: &[(&str, &str)]) -> Result<Value, Trouble> {
    let answer = text(sift, &format!("{API}/{path}"), query).await?;
    serde_json::from_str(&answer).map_err(|_| Trouble::Unreadable("RuTube gave an answer that is not JSON".into()))
}

fn stated(value: &Value) -> Option<String> {
    value.as_str().map(str::trim).filter(|text| !text.is_empty()).map(String::from)
}

fn rows(answer: &Value, most: usize) -> Result<Vec<Row>, Trouble> {
    let rows = answer["results"].as_array().ok_or_else(|| Trouble::Unreadable("RuTube's list of videos has a form that Sift does not know".into()))?;
    Ok(rows.iter().filter_map(row).take(most).collect())
}

/// A video of a list. What is live, closed, sold or only sound is left out.
fn row(found: &Value) -> Option<Row> {
    let own = found["id"].as_str().filter(|own| Site::of(&Site::RuTube.id(own)).is_some())?;
    if ["is_livestream", "is_paid", "is_adult", "is_locked", "is_hidden", "is_deleted", "is_audio"].iter().any(|flag| found[*flag] == true) {
        return None;
    }
    Some(Row {
        own: own.into(),
        title: stated(&found["title"])?,
        channel: stated(&found["author"]["name"]).unwrap_or_default(),
        creator: found["author"]["id"].as_i64().map(|id| id.to_string()),
        duration: found["duration"].as_f64().filter(|seconds| *seconds > 0.0)?,
        published: day(&found["publication_ts"]).or_else(|| day(&found["created_ts"])),
        views: found["hits"].as_i64(),
        thumb: stated(&found["thumbnail_url"]),
    })
}

/// `2026-12-26` from `2026-12-26T11:00:30`.
fn day(moment: &Value) -> Option<String> {
    let day = moment.as_str()?.get(..10)?;
    super::day(&day.replace('-', "")).filter(|read| read == day)
}

/// Look a video up: its details, and its qualities. When it was published and
/// how often it was seen is only in the lists.
pub async fn lookup(sift: &Sift, own: &str) -> Result<Found, Trouble> {
    let options = api(sift, &format!("play/options/{own}/"), &[("format", "json"), ("no_404", "true")]).await?;
    let mut found = details(own, &options, sift.clock.now())?;
    let unreadable = |what: &str| Trouble::Unreadable(format!("RuTube's {what} have a form that Sift does not know"));
    let playlist = stated(&options["video_balancer"]["m3u8"]).ok_or_else(|| unreadable("details"))?;
    found.parts[0].tracks = tracks(&text(sift, &playlist, &[]).await?);
    match found.parts[0].tracks.is_empty() {
        true => Err(unreadable("streams")),
        false => Ok(found),
    }
}

fn details(own: &str, options: &Value, now: f64) -> Result<Found, Trouble> {
    let none = |why: &str| Err(Trouble::Video(why.into()));
    if let Some(languages) = options["detail"]["languages"].as_array() {
        let why = languages.iter().find(|one| one["lang"] == "eng").or(languages.first()).and_then(|one| stated(&one["title"]));
        return none(&format!("RuTube: {}", why.as_deref().unwrap_or("this video does not exist")));
    }
    if options["acl_access"]["allowed"] == false {
        let why = stated(&options["acl_access"]["err_text"]);
        return none(&format!("RuTube: {}", why.as_deref().unwrap_or("this video is not open to everyone")));
    }
    if options["live_streams"].as_object().is_some_and(|streams| !streams.is_empty()) || options["stream_type"].is_string() {
        return none("This is a live stream");
    }
    if options["drm_token"].is_string() {
        return none("This video is protected against playing it elsewhere");
    }
    let (title, seconds) = stated(&options["title"]).zip(options["duration"].as_f64().filter(|length| *length > 0.0).map(|length| length / 1000.0))
        .ok_or_else(|| Trouble::Unreadable("RuTube's details have a form that Sift does not know".into()))?;
    let description = options["description"].as_str().unwrap_or_default().to_string();
    let (language, captions) = captions(&options["captions"]);
    Ok(Found {
        row: Row {
            own: own.into(), title,
            channel: stated(&options["author"]["name"]).unwrap_or_default(),
            creator: options["author"]["id"].as_i64().map(|id| id.to_string()),
            duration: seconds,
            thumb: stated(&options["thumbnail_url"]),
            ..Row::default()
        },
        chapters: chapters(&description, seconds),
        description, language, captions,
        parts: vec![Part { seconds, number: 1, ..Part::default() }],
        expires: now + USUAL, looked: now,
        ..Found::default()
    })
}

/// The language that is spoken, as RuTube's own recognition names it, and the
/// captions in it: the uploader's when there are any.
fn captions(tracks: &Value) -> (Option<String>, Option<Captions>) {
    let tracks: Vec<Captions> = tracks.as_array().into_iter().flatten().filter(|track| track["format"] == "srt").filter_map(|track| {
        Some(Captions { urls: vec![(0.0, stated(&track["file"])?)], language: stated(&track["code"])?, automatic: track["is_autogenerated"] == true })
    }).collect();
    let spoken = tracks.iter().find(|track| track.automatic).map(|track| track.language.clone());
    let own = tracks.iter().find(|track| !track.automatic && spoken.as_ref().is_none_or(|spoken| *spoken == track.language));
    let best = own.or_else(|| tracks.iter().find(|track| track.automatic)).cloned();
    (spoken, best)
}

/// A value of a line such as `#EXT-X-STREAM-INF:BANDWIDTH=404000,CODECS="avc1.4d401f, mp4a.40.2"`.
fn attribute<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = line.split_once(':')?.1;
    loop {
        let (key, after) = rest.split_once('=')?;
        let (value, more) = match after.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"')?,
            None => after.split_at(after.find(',').unwrap_or(after.len())),
        };
        if key.trim() == name {
            return Some(value);
        }
        rest = more.trim_start_matches(',');
    }
}

/// The picture in each quality, and the sound of the best one. The playlist
/// names every quality once for each server.
fn tracks(playlist: &str) -> Vec<Track> {
    let mut found: Vec<Track> = Vec::new();
    let mut sound = false;
    let mut lines = playlist.lines().map(str::trim);
    while let Some(line) = lines.next() {
        if !line.starts_with("#EXT-X-STREAM-INF:") {
            continue;
        }
        let Some(url) = lines.next().filter(|url| url.starts_with("https://")) else { continue };
        // The name of its file is the same on each server.
        let id = url.split('?').next().and_then(|path| path.rsplit('/').next()).and_then(|name| name.split('.').next()).unwrap_or_default();
        if let Some(track) = found.iter_mut().find(|track| track.id == id) {
            track.urls.push(url.into());
            continue;
        }
        let codecs = attribute(line, "CODECS").unwrap_or_default();
        let picture = codecs.split(',').map(str::trim).find(|codec| codec.starts_with("avc1."));
        let size = attribute(line, "RESOLUTION").and_then(|size| size.split_once('x')).and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)));
        let (Some(codecs_of_picture), Some((width, height)), true) = (picture, size, Site::of(&Site::RuTube.id(id)).is_some()) else { continue };
        sound |= codecs.contains("mp4a.40.2");
        let number = |name: &str| attribute(line, name).and_then(|value| value.parse::<f64>().ok()).unwrap_or_default();
        found.push(Track {
            id: id.into(), kind: Kind::Video, mime: "video/mp4", codecs: codecs_of_picture.into(), width, height, fps: number("FRAME-RATE"),
            bandwidth: number("BANDWIDTH") as u64, language: None, urls: vec![url.into()], bytes: None,
            place: Default::default(), pieces: Default::default(), files: Some(Default::default()),
        });
    }
    let best = found.iter().max_by_key(|track| track.bandwidth).filter(|_| sound).map(|best| Track {
        id: format!("{}-sound", best.id), kind: Kind::Audio, mime: "audio/mp4", codecs: "mp4a.40.2".into(), width: 0, height: 0, fps: 0.0,
        bandwidth: SOUND, language: None, urls: best.urls.clone(), bytes: None,
        place: Default::default(), pieces: Default::default(), files: Some(Default::default()),
    });
    found.extend(best);
    found
}

/// The lines of a caption file in the SubRip format: (start, seconds, text).
pub fn lines(file: &str) -> Vec<(f64, f64, String)> {
    let moment = |text: &str| -> Option<f64> {
        let (clock, thousandths) = text.trim().split_once([',', '.'])?;
        let seconds = clock.split(':').try_fold(0_u32, |sum, part| Some(sum * 60 + part.parse::<u32>().ok()?))?;
        Some(f64::from(seconds) + thousandths.parse::<f64>().ok()? / 1000.0)
    };
    let text = file.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    text.split("\n\n").filter_map(|block| {
        let (head, words) = block.trim().split_once(" --> ")?;
        let (end, words) = words.split_once('\n')?;
        let (from, to) = (moment(head.rsplit('\n').next()?)?, moment(end)?);
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        (!words.is_empty() && to > from).then(|| (from, ((to - from) * 100.0).round() / 100.0, words))
    }).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_qualities_are_read_once_with_both_servers() {
        let stream = |rate: u32, codec: &str, size: &str, server: &str, file: &str| {
            format!("#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH={rate},FRAME-RATE=29.97,CODECS=\"{codec}, mp4a.40.2\",RESOLUTION={size}\nhttps://{server}/hls-vod/t/1/{file}.mp4.m3u8?i={size}_1\n")
        };
        let text = ["#EXTM3U\n".to_string(),
            stream(404_000, "avc1.4d401f", "640x360", "river-3.example", "aa"), stream(404_000, "avc1.4d401f", "640x360", "river-1.example", "aa"),
            stream(1_782_000, "avc1.640029", "1920x1080", "river-3.example", "bb"), stream(1_782_000, "avc1.640029", "1920x1080", "river-1.example", "bb"),
            stream(9_000_000, "hvc1.1.6", "3840x2160", "river-3.example", "cc")].concat();
        let found = tracks(&text);
        let short: Vec<_> = found.iter().map(|track| (track.id.as_str(), track.kind, track.codecs.as_str(), track.height, track.bandwidth, track.urls.len())).collect();
        assert_eq!(short, [
            ("aa", Kind::Video, "avc1.4d401f", 360, 404_000, 2), ("bb", Kind::Video, "avc1.640029", 1080, 1_782_000, 2), ("bb-sound", Kind::Audio, "mp4a.40.2", 0, SOUND, 2),
        ]);
        assert_eq!((found[0].fps, found[2].urls[0].as_str()), (29.97, "https://river-3.example/hls-vod/t/1/bb.mp4.m3u8?i=1920x1080_1"));
        assert!(tracks("#EXTM3U\n#EXT-X-STREAM-INF:\n").is_empty());
    }

    #[test]
    fn captions_in_the_spoken_language_are_chosen() {
        let track = |code: &str, automatic: bool| json!({"format": "srt", "file": format!("https://a/{code}-{automatic}.srt"), "code": code, "is_autogenerated": automatic});
        let chosen = |tracks: Value| { let (spoken, best) = captions(&tracks); (spoken, best.map(|best| (best.language, best.automatic))) };
        let ru = Some("ru".to_string());
        assert_eq!(chosen(json!([track("en", false), track("ru", true), track("ru", false)])), (ru.clone(), Some(("ru".into(), false))));
        assert_eq!(chosen(json!([track("en", false), track("ru", true)])), (ru, Some(("ru".into(), true))));
        assert_eq!(chosen(json!([track("en", false)])), (None, Some(("en".into(), false))));
        assert_eq!(chosen(json!([])), (None, None));
    }

    #[test]
    fn the_lines_of_a_caption_file_are_read() {
        let file = "\u{feff}1\r\n00:00:08,400 --> 00:00:10,720\r\nЗдравствуйте,\r\nдрузья\r\n\r\n2\r\n01:00:10,720 --> 01:00:12,000\r\nпоехали\r\n\r\n3\r\n00:00:01,000 --> 00:00:02,000\r\n\r\n";
        assert_eq!(lines(file), [(8.4, 2.32, "Здравствуйте, друзья".to_string()), (3610.72, 1.28, "поехали".to_string())]);
        assert!(lines("<html></html>").is_empty());
    }

    #[test]
    fn a_video_that_cannot_be_watched_says_why() {
        let why = |options: Value| details("ab", &options, 0.0).map(drop).map_err(|trouble| trouble.text().to_string());
        assert_eq!(why(json!({"detail": {"id": 11, "languages": [{"lang": "rus", "title": "Нет"}, {"lang": "eng", "title": "Incorrect link"}]}})), Err("RuTube: Incorrect link".into()));
        assert_eq!(why(json!({"acl_access": {"allowed": false, "err_text": ""}})), Err("RuTube: this video is not open to everyone".into()));
        assert_eq!(why(json!({"title": "a", "duration": 1000, "live_streams": {"hls": []}})), Err("This is a live stream".into()));
        assert_eq!(why(json!({"title": "a", "duration": 1000, "live_streams": {}, "stream_type": null, "drm_token": null})), Ok(()));
        assert!(why(json!({"title": "a"})).is_err());
    }

    #[test]
    fn a_day_is_read_from_a_moment() {
        assert_eq!(day(&json!("2026-12-26T11:00:30")).as_deref(), Some("2026-12-26"));
        assert_eq!(day(&json!("26 December")), None);
        assert_eq!(day(&Value::Null), None);
    }
}

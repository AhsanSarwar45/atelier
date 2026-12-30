//! Bilibili over ordinary HTTP: the search page, and the two addresses its
//! own player reads. yt-dlp takes over when those can no longer be read.

use std::sync::LazyLock;
use std::time::Duration;

use futures::StreamExt;
use regex::Regex;
use serde_json::Value;

use super::{bilibili_page, chapters, ytdlp, Captions, Found, Kind, Part, Row, Sheet, Site, Track, Trouble};
use crate::sift::index::Place;
use crate::sift::{clock, web, Sift};

const HOME: &str = "https://www.bilibili.com/";
const API: &str = "https://api.bilibili.com/x";
const VISITOR: &str = "bilibili.visitor";
const DAY: f64 = 86_400.0;
/// How long a link of a stream works.
const USUAL: f64 = 5400.0;
const PATIENCE: Duration = Duration::from_secs(20);
/// How many parts are asked for at the same time.
const TOGETHER: usize = 2;

/// Videos about `phrase` of the last `days`, or of any time.
pub async fn search(sift: &Sift, phrase: &str, days: Option<u32>) -> Result<Vec<Row>, Trouble> {
    let mut address = address("https://search.bilibili.com/video", &[("keyword", phrase)]);
    if let Some(days) = days {
        let now = sift.clock.now();
        address = format!("{address}&pubtime_begin_s={}&pubtime_end_s={}", (now - f64::from(days) * DAY) as i64, now as i64);
    }
    results(sift, &address).await
}

/// The newest videos of the creator `mid`: a search for the name, newest
/// first, without what other creators of that name made.
pub async fn uploads(sift: &Sift, name: &str, mid: &str) -> Result<Vec<Row>, Trouble> {
    let rows = results(sift, &address("https://search.bilibili.com/video", &[("keyword", name), ("order", "pubdate")])).await?;
    Ok(rows.into_iter().filter(|row| row.creator.as_deref() == Some(mid)).collect())
}

fn address(base: &str, query: &[(&str, &str)]) -> String {
    reqwest::Url::parse_with_params(base, query).map_or_else(|_| base.to_string(), String::from)
}

async fn results(sift: &Sift, address: &str) -> Result<Vec<Row>, Trouble> {
    let page = text(sift, address, None).await?;
    if page.contains("v_voucher") {
        return Err(Trouble::Refused("Bilibili asks for a check that only a person can pass".into()));
    }
    let unknown = || Trouble::Unreadable("Bilibili's search page has a form that Sift does not know".into());
    let state = bilibili_page::state(&page).ok_or_else(unknown)?;
    let found = &state["searchTypeResponse"]["searchTypeResponse"];
    match &found["result"] {
        Value::Array(rows) => Ok(rows.iter().filter_map(row).collect()),
        // A search that found nothing has no list.
        Value::Null if found.is_object() => Ok(Vec::new()),
        _ => Err(unknown()),
    }
}

fn row(found: &Value) -> Option<Row> {
    let own = found["bvid"].as_str().filter(|own| Site::of(&Site::Bilibili.id(own)).is_some())?;
    let duration = found["duration"].as_str()?.split(':').try_fold(0.0, |sum, part| Some(sum * 60.0 + part.trim().parse::<f64>().ok()?))?;
    Some(Row {
        own: own.into(),
        title: plain(found["title"].as_str()?),
        channel: plain(found["author"].as_str().unwrap_or_default()),
        creator: number(&found["mid"]),
        duration,
        published: found["pubdate"].as_f64().map(clock::date),
        views: found["play"].as_i64(),
        thumb: found["pic"].as_str().map(secure),
    }).filter(|row| !row.title.is_empty() && row.duration > 0.0)
}

/// An ID that the site writes as a number or as text.
fn number(value: &Value) -> Option<String> {
    value.as_i64().map(|number| number.to_string()).or_else(|| value.as_str().map(str::to_string)).filter(|id| !id.is_empty() && id != "0")
}

/// A title without the marks around what was searched for.
fn plain(title: &str) -> String {
    static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new("</?em[^>]*>").expect("a valid pattern"));
    let title = MARK.replace_all(title, "");
    [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&#x27;", "'"), ("&nbsp;", " "), ("&amp;", "&")].iter()
        .fold(title.into_owned(), |title, (written, meant)| title.replace(written, meant)).trim().to_string()
}

fn secure(address: &str) -> String {
    match address.split_once("//") {
        Some((_, rest)) => format!("https://{rest}"),
        None => address.to_string(),
    }
}

/// The cookies any new visitor gets. Without them the site refuses.
async fn visitor(sift: &Sift) -> Result<String, Trouble> {
    let now = sift.clock.now();
    if let Ok(Some((cookies, made))) = sift.store.kept::<(String, f64)>(VISITOR) {
        if made > now - DAY {
            return Ok(cookies);
        }
    }
    let answer = sift.web.get(HOME).timeout(PATIENCE).send().await.map_err(|error| Trouble::Offline(web::why(&error)))?;
    if answer.status().as_u16() == 412 {
        return Err(refused(412));
    }
    let cookies: Vec<&str> = answer.headers().get_all("set-cookie").iter().filter_map(|cookie| cookie.to_str().ok()?.split(';').next()).collect();
    let cookies = cookies.join("; ");
    let _ = sift.store.keep(VISITOR, &(&cookies, now));
    Ok(cookies)
}

fn refused(status: u16) -> Trouble {
    Trouble::Refused(format!("Bilibili refused the request ({status})"))
}

async fn text(sift: &Sift, address: &str, account: Option<&str>) -> Result<String, Trouble> {
    let mut cookies = visitor(sift).await?;
    if let Some(account) = account {
        cookies = format!("{cookies}; {account}");
    }
    let answer = sift.web.get(address).timeout(PATIENCE)
        .header("Referer", HOME).header("Accept-Language", "zh-CN,zh;q=0.9").header("Cookie", cookies)
        .send().await.map_err(|error| Trouble::Offline(web::why(&error)))?;
    match answer.status().as_u16() {
        200 => answer.text().await.map_err(|error| Trouble::Offline(web::why(&error))),
        status @ (403 | 412 | 429) => {
            // The next request comes as a new visitor.
            let _ = sift.store.keep(VISITOR, &("", 0.0));
            Err(refused(status))
        }
        status => Err(Trouble::Unreadable(format!("Bilibili answered {status}"))),
    }
}

/// The `data` of an answer of Bilibili's own interface.
async fn api(sift: &Sift, path: &str, query: &[(&str, &str)], account: Option<&str>) -> Result<Value, Trouble> {
    let answer = text(sift, &address(&format!("{API}/{path}"), query), account).await?;
    let mut answer: Value = serde_json::from_str(&answer).map_err(|_| Trouble::Unreadable("Bilibili gave an answer that is not JSON".into()))?;
    let message = answer["message"].as_str().unwrap_or_default().to_string();
    match answer["code"].as_i64() {
        // A refusal can have the code of a success.
        Some(0) if answer["data"]["v_voucher"].is_string() => Err(refused(352)),
        Some(0) => Ok(answer["data"].take()),
        Some(code @ (-352 | -401 | -403 | -412 | -509 | -799)) => Err(refused(code.unsigned_abs() as u16)),
        Some(code) => Err(Trouble::Video(format!("Bilibili: {message} ({code})"))),
        None => Err(Trouble::Unreadable("Bilibili gave an answer without a code".into())),
    }
}

/// Look a video up: its details, and the streams of each part. An account
/// gives its captions, and for a video the user opened also its qualities.
pub async fn lookup(sift: &Sift, own: &str, account: Option<&str>, opened: bool) -> Result<Found, Trouble> {
    let looked = match details(sift, own).await {
        Ok(found) => streams(sift, own, found, account.filter(|_| opened)).await,
        Err(trouble) => Err(trouble),
    };
    match looked {
        Ok(mut found) => {
            if let Some(account) = account {
                found.captions = captions(sift, own, &found, account).await.unwrap_or_else(|trouble| {
                    tracing::info!("Sift: Bilibili gave no captions for {own}: {}", trouble.text());
                    None
                });
            }
            Ok(found)
        }
        Err(Trouble::Unreadable(why)) => {
            tracing::info!("Sift: Couldn't read Bilibili's answer for {own}, so yt-dlp is asked: {why}");
            with_yt_dlp(sift, own).await
        }
        Err(trouble) => Err(trouble),
    }
}

async fn details(sift: &Sift, own: &str) -> Result<Found, Trouble> {
    let data = api(sift, "web-interface/view", &[("bvid", own)], None).await?;
    if data["is_upower_exclusive"] == true && data["is_upower_play"] != true {
        return Err(Trouble::Video("Only paying members of this channel can watch the whole video".into()));
    }
    details_of(own, &data, sift.clock.now()).ok_or_else(|| Trouble::Unreadable("the details have another form".into()))
}

fn details_of(own: &str, data: &Value, now: f64) -> Option<Found> {
    let pages: Vec<(i64, f64, String)> = data["pages"].as_array()?.iter()
        .map(|page| Some((page["cid"].as_i64()?, page["duration"].as_f64()?, page["part"].as_str().unwrap_or_default().trim().to_string())))
        .collect::<Option<_>>()?;
    let mut start = 0.0;
    let parts: Vec<Part> = chosen(pages).into_iter().map(|(number, seconds, name)| {
        let part = Part { start, seconds, name, number, tracks: Vec::new() };
        start += seconds;
        part
    }).collect();
    let description = data["desc"].as_str().unwrap_or_default().to_string();
    let own_chapters = if parts.len() == 1 { chapters(&description, start) } else { parts.iter().map(|part| (part.start, part.name.clone())).collect() };
    (!parts.is_empty()).then_some(())?;
    Some(Found {
        row: Row {
            own: own.into(),
            title: data["title"].as_str()?.trim().into(),
            channel: data["owner"]["name"].as_str().unwrap_or_default().into(),
            creator: number(&data["owner"]["mid"]),
            duration: start,
            published: data["pubdate"].as_f64().map(clock::date),
            views: data["stat"]["view"].as_i64(),
            thumb: data["pic"].as_str().map(secure),
        },
        description, chapters: own_chapters, parts,
        headers: vec![("Referer".into(), HOME.into())],
        expires: now + USUAL, looked: now,
        ..Found::default()
    })
}

/// The parts to play. When one part is the original sound of what the others
/// have dubbed, only that one.
fn chosen(pages: Vec<(i64, f64, String)>) -> Vec<(i64, f64, String)> {
    static ORIGINAL: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?i)英[文语]原|原声|英[文语]版|纯英|英配|english (audio|version|original)").expect("a valid pattern"));
    let original: Vec<usize> = (0..pages.len()).filter(|at| ORIGINAL.is_match(&pages[*at].2)).collect();
    if let [at] = original[..] {
        let length = pages[at].1;
        if pages.len() > 1 && pages.iter().all(|(_, seconds, _)| (seconds - length).abs() <= length / 10.0) {
            return vec![pages[at].clone()];
        }
    }
    pages
}

async fn streams(sift: &Sift, own: &str, mut found: Found, account: Option<&str>) -> Result<Found, Trouble> {
    let numbers: Vec<String> = found.parts.iter().map(|part| part.number.to_string()).collect();
    let mut answers = futures::stream::iter(numbers.iter().map(|number| async move {
        let query = [("bvid", own), ("cid", number.as_str()), ("qn", "80"), ("fnval", "4048"), ("fourk", "1"), ("try_look", "1")];
        api(sift, "player/playurl", &query, account).await
    })).buffered(TOGETHER).boxed();
    let mut at = 0;
    while let Some(answer) = answers.next().await {
        let answer = answer?;
        let part = &mut found.parts[at];
        part.tracks = tracks(&answer["dash"]).ok_or_else(|| Trouble::Unreadable("the streams have another form".into()))?;
        if let Some(length) = answer["timelength"].as_f64().filter(|length| *length > 0.0) {
            part.seconds = part.seconds.max(1.0).min(length / 1000.0 + 1.0);
        }
        at += 1;
    }
    drop(answers);
    Ok(found)
}

fn tracks(dash: &Value) -> Option<Vec<Track>> {
    let stream = |one: &Value, kind: Kind| -> Option<Track> {
        let base = &one["SegmentBase"];
        let range = |value: &Value| value.as_str().and_then(|range| range.split_once('-')).and_then(|(first, last)| Some((first.parse::<u64>().ok()?, last.parse::<u64>().ok()?)));
        let place = range(&base["Initialization"]).zip(range(&base["indexRange"])).map(|((_, init), (first, last))| Place { init: init + 1, first, last });
        let spare = one["backupUrl"].as_array().or_else(|| one["backup_url"].as_array()).into_iter().flatten();
        let number = |name: &str| one[name].as_u64().and_then(|number| u32::try_from(number).ok()).unwrap_or_default();
        Some(Track {
            id: number("id").to_string(), kind,
            mime: if kind == Kind::Video { "video/mp4" } else { "audio/mp4" },
            codecs: one["codecs"].as_str()?.into(),
            width: number("width"), height: number("height"),
            fps: rate(one["frameRate"].as_str().or_else(|| one["frame_rate"].as_str()).unwrap_or_default()),
            bandwidth: one["bandwidth"].as_u64()?,
            language: None,
            urls: one["baseUrl"].as_str().or_else(|| one["base_url"].as_str()).into_iter().chain(spare.filter_map(Value::as_str)).map(secure).collect(),
            bytes: None,
            place: tokio::sync::OnceCell::new_with(place), pieces: Default::default(), files: None,
        }).filter(|track| !track.urls.is_empty())
    };
    let all = |name: &str, kind| dash[name].as_array().into_iter().flatten().filter_map(|one| stream(one, kind)).collect::<Vec<_>>();
    // Every browser plays this codec, and each quality has it.
    let mut kept = all("video", Kind::Video);
    kept.retain(|track| track.family() == "avc1");
    kept.extend(all("audio", Kind::Audio).into_iter().max_by_key(|track| track.bandwidth));
    kept.iter().any(|track| track.kind == Kind::Video).then_some(kept)
}

/// `25`, or `16000/672`.
fn rate(text: &str) -> f64 {
    let (above, below) = text.split_once('/').unwrap_or((text, "1"));
    match (above.parse::<f64>(), below.parse::<f64>()) {
        (Ok(above), Ok(below)) if below > 0.0 => above / below,
        _ => 0.0,
    }
}

/// Bilibili shows its own recognition only to an account.
async fn captions(sift: &Sift, own: &str, found: &Found, account: &str) -> Result<Option<Captions>, Trouble> {
    let mut kept: Option<Captions> = None;
    for part in &found.parts {
        let data = api(sift, "player/wbi/v2", &[("bvid", own), ("cid", &part.number.to_string())], Some(account)).await?;
        let tracks: Vec<(&str, &str)> = data["subtitle"]["subtitles"].as_array().into_iter().flatten()
            .filter_map(|track| Some((track["lan"].as_str()?, track["subtitle_url"].as_str().filter(|url| !url.is_empty())?))).collect();
        let language = kept.as_ref().map(|kept| kept.language.clone());
        let base = |name: &str| name.trim_start_matches("ai-").to_string();
        let track = tracks.iter().find(|(name, _)| language.as_ref().is_some_and(|language| base(name) == *language))
            .or_else(|| tracks.iter().find(|(name, _)| name.starts_with("zh"))).or_else(|| tracks.iter().find(|(name, _)| name.starts_with("ai-"))).or(tracks.first());
        let Some((name, url)) = track else { return Ok(None) };
        let captions = kept.get_or_insert_with(|| Captions { urls: Vec::new(), language: base(name), automatic: name.starts_with("ai-") });
        captions.urls.push((part.start, secure(url)));
    }
    Ok(kept)
}

/// The lines of a caption file: (start, seconds, text).
pub fn lines(captions: &Value) -> Vec<(f64, f64, String)> {
    captions["body"].as_array().into_iter().flatten().filter_map(|line| {
        let (from, to) = (line["from"].as_f64()?, line["to"].as_f64()?);
        let words = line["content"].as_str()?.split_whitespace().collect::<Vec<_>>().join(" ");
        (!words.is_empty()).then(|| (from, ((to - from) * 100.0).round() / 100.0, words))
    }).collect()
}

/// The preview images of the first part, small and many to a sheet.
pub async fn sheets(sift: &Sift, own: &str, found: &Found) -> Vec<Sheet> {
    let Some(part) = found.parts.first() else { return Vec::new() };
    let Ok(data) = api(sift, "player/videoshot", &[("bvid", own), ("cid", &part.number.to_string())], None).await else { return Vec::new() };
    let count = |name: &str, most: u32| data[name].as_u64().and_then(|count| u32::try_from(count).ok()).filter(|count| (1..=most).contains(count));
    let (Some(columns), Some(rows), Some(width), Some(height)) = (count("img_x_len", 20), count("img_y_len", 20), count("img_x_size", 1000), count("img_y_size", 1000)) else { return Vec::new() };
    data["image"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|url| Sheet { url: secure(url), columns, rows, width, height }).collect()
}

async fn with_yt_dlp(sift: &Sift, own: &str) -> Result<Found, Trouble> {
    let out = ytdlp::run(sift, &["--skip-download", "-j", &Site::Bilibili.page(own)], Duration::from_secs(60)).await?;
    let entries: Vec<Value> = String::from_utf8_lossy(&out).lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
    let first = entries.first().ok_or_else(|| Trouble::Unreadable("yt-dlp gave no video".into()))?;
    let now = sift.clock.now();
    let mut start = 0.0;
    let several = entries.len() > 1;
    let parts: Vec<Part> = entries.iter().enumerate().map(|(at, entry)| {
        let seconds = entry["duration"].as_f64().unwrap_or_default();
        let name = if several { entry["title"].as_str().unwrap_or_default().to_string() } else { String::new() };
        let part = Part { start, seconds, name, number: at as i64 + 1, tracks: from_yt_dlp(entry) };
        start += seconds;
        part
    }).collect();
    Ok(Found {
        row: Row {
            own: own.into(),
            title: first["playlist_title"].as_str().filter(|_| several).or(first["title"].as_str()).unwrap_or_default().into(),
            channel: first["uploader"].as_str().unwrap_or_default().into(),
            creator: number(&first["uploader_id"]),
            duration: start,
            published: first["timestamp"].as_f64().map(clock::date),
            views: first["view_count"].as_i64(),
            thumb: first["thumbnail"].as_str().map(secure),
        },
        description: first["description"].as_str().unwrap_or_default().into(),
        chapters: if several { parts.iter().map(|part| (part.start, part.name.clone())).collect() } else { Vec::new() },
        parts,
        headers: vec![("Referer".into(), HOME.into())],
        expires: now + USUAL, looked: now,
        ..Found::default()
    })
}

fn from_yt_dlp(entry: &Value) -> Vec<Track> {
    let codec = |format: &Value, name: &str| format[name].as_str().filter(|codec| *codec != "none").map(str::to_string);
    let mut kept: Vec<Track> = Vec::new();
    let mut sound: Option<Track> = None;
    for format in entry["formats"].as_array().into_iter().flatten() {
        let (video, audio) = (codec(format, "vcodec"), codec(format, "acodec"));
        let Some(url) = format["url"].as_str() else { continue };
        let kind = if video.is_some() { Kind::Video } else { Kind::Audio };
        let number = |name: &str| format[name].as_u64().and_then(|number| u32::try_from(number).ok()).unwrap_or_default();
        let track = Track {
            id: format["format_id"].as_str().unwrap_or_default().into(), kind,
            mime: if kind == Kind::Video { "video/mp4" } else { "audio/mp4" },
            codecs: video.or(audio).unwrap_or_default(),
            width: number("width"), height: number("height"),
            fps: format["fps"].as_f64().unwrap_or_default(),
            bandwidth: (format["tbr"].as_f64().unwrap_or_default() * 1000.0) as u64,
            language: None, urls: vec![secure(url)], bytes: format["filesize"].as_u64(),
            place: tokio::sync::OnceCell::new(), pieces: Default::default(), files: None,
        };
        match kind {
            Kind::Video if track.family() == "avc1" && !kept.iter().any(|kept| kept.height == track.height) => kept.push(track),
            Kind::Audio if sound.as_ref().is_none_or(|sound| sound.bandwidth < track.bandwidth) && track.family() == "mp4a" => sound = Some(track),
            _ => {}
        }
    }
    kept.extend(sound);
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_original_sound_of_a_dubbed_video_is_kept() {
        let pages = |names: &[(&str, f64)]| names.iter().enumerate().map(|(at, (name, seconds))| (at as i64, *seconds, name.to_string())).collect::<Vec<_>>();
        assert_eq!(chosen(pages(&[("中文配音", 600.0), ("英文原声", 590.0)])).len(), 1);
        assert_eq!(chosen(pages(&[("第一集", 600.0), ("第二集 英文原声", 300.0)])).len(), 2);
        assert_eq!(chosen(pages(&[("第一集", 600.0), ("第二集", 600.0)])).len(), 2);
    }

    #[test]
    fn a_title_is_read_without_its_marks() {
        assert_eq!(plain("<em class=\"keyword\">大米</em> &amp; prices &quot;now&quot;"), "大米 & prices \"now\"");
    }
}

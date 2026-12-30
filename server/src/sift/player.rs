//! What the player asks for: the streams of a video, its captions, and the
//! segments that can be skipped.
//!
//! A page names a video, a part and a track, never an address. The bytes pass
//! through Atelier, which replaces a link that ends while the video plays.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::Path;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use bytes::Bytes;
use futures::stream::{self, StreamExt};
use futures::FutureExt;
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use super::pages::valid;
use super::routes::{Answer, On, Refused};
use super::sources::limiter::{Ask, Turn};
use super::sources::{Found, Kind, Site, Track, Trouble};
use super::streams::{self, Opened, RANGE_BYTES, SILENCE};
use super::videos::Line;
use super::{store, Sift};

/// How many links are tried for the same bytes.
const TRIES: usize = 4;
/// How long a video that may be opened next is worth waiting for its lookup.
const SOON: f64 = 60.0;
/// How long the segments of a video are kept, in seconds.
const KEPT: f64 = 6.0 * 3600.0;

#[derive(Clone)]
struct Segment {
    category: String,
    start: f64,
    end: f64,
}

#[derive(Default)]
pub struct Player {
    /// The videos that are being prepared though nobody has opened them.
    preparing: Mutex<BTreeSet<String>>,
    segments: Mutex<BTreeMap<String, (f64, Vec<Segment>)>>,
}

fn exists(sift: &Sift, id: &str) -> Result<(), Refused> {
    valid(id)?;
    let known = sift.store.read(|db| db.query_row("SELECT 1 FROM video WHERE id = ?1", [id], |_| Ok(())).optional())?;
    known.ok_or_else(|| Refused::missing("This video"))
}

/// A lookup with working links, and with where the pieces of every track are.
pub async fn playable(sift: &Sift, id: &str, turn: Turn) -> Result<Arc<Found>, Trouble> {
    let mut newer_than = 0.0;
    let mut tries = 0;
    loop {
        let found = sift.lookup(id, turn, newer_than).await?;
        tries += 1;
        match ready(sift, id, &found).await {
            Ok(()) => return Ok(found),
            Err(Trouble::Refused(_)) if tries < TRIES => newer_than = found.looked,
            Err(trouble) => return Err(trouble),
        }
    }
}

/// Read what the manifest needs, and try whether the links give whole files.
async fn ready(sift: &Sift, id: &str, found: &Found) -> Result<(), Trouble> {
    let mut learned = Vec::new();
    for track in found.parts.iter().flat_map(|part| &part.tracks) {
        learned.push(streams::learn(sift, found, track).boxed());
    }
    let learned = stream::iter(learned).buffer_unordered(16).collect::<Vec<_>>();
    let (learned, whole) = tokio::join!(learned, found.whole.get_or_try_init(|| probe(sift, id, found)));
    whole?;
    let mut why = None;
    for trouble in learned.into_iter().filter_map(Result::err) {
        if matches!(trouble, Trouble::Refused(_)) {
            return Err(trouble);
        }
        why = Some(trouble);
    }
    // One track less is no reason not to play the video.
    let usable = |kind: Kind| found.parts.iter().all(|part| part.tracks.iter().any(|track| track.kind == kind && track.known()));
    match usable(Kind::Video) && !found.parts.is_empty() {
        true => Ok(()),
        false => Err(why.unwrap_or_else(|| Trouble::Video("This video has no stream that can be played".into()))),
    }
}

/// YouTube sometimes gives links that answer up to the first megabyte only,
/// and then all of a lookup's links do.
async fn probe(sift: &Sift, id: &str, found: &Found) -> Result<(), Trouble> {
    let Some(track) = found.largest(0).filter(|_| Site::of(id).is_some_and(|(site, _)| site == Site::YouTube)) else { return Ok(()) };
    let at = match track.bytes {
        Some(bytes) if bytes <= 1_200_000 => return Ok(()),
        Some(bytes) => (bytes / 2).max(1_200_000).min(bytes - 1),
        None => 1_500_000,
    };
    match streams::open(sift, found, track, at, at).await {
        Err(trouble @ Trouble::Refused(_)) => Err(trouble),
        // Whatever else is wrong is seen when the video plays.
        _ => Ok(()),
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Opening {
    /// The user opened its page. Without this it is only likely to be next.
    opened: bool,
    /// Where it begins to play.
    at: f64,
    /// Whether it plays with the English voice.
    english: bool,
}

/// Get a video ready to play. The answer does not wait for it.
pub async fn prepare(Extension(sift): On, Path(id): Path<String>, Json(opening): Json<Opening>) -> Answer {
    exists(&sift, &id)?;
    let at = if opening.at.is_finite() { opening.at.max(0.0) } else { 0.0 };
    let job = sift.clone();
    if opening.opened {
        sift.spawn(async move {
            if let Err(why) = opened(&job, &id, at, opening.english).await {
                tracing::info!("Sift: {id} was not prepared: {}", why.text());
            }
        });
        return Ok(Json(json!({})));
    }
    let site = Site::of(&id).map(|(site, _)| site).ok_or_else(|| Refused::missing("This video"))?;
    let now = sift.clock.now();
    let late = sift.lookups.known(&id, now).is_none() && sift.limiter(site).next(now, Ask::Lookup) > now + SOON;
    if !late && sift.player.preparing.lock().unwrap_or_else(PoisonError::into_inner).insert(id.clone()) {
        sift.spawn(async move {
            let result = playable(&job, &id, Turn::First).await;
            job.player.preparing.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
            if let Err(why) = result {
                tracing::info!("Sift: {id} was not prepared: {}", why.text());
            }
        });
    }
    Ok(Json(json!({})))
}

async fn opened(sift: &Arc<Sift>, id: &str, at: f64, english: bool) -> Result<(), Trouble> {
    // What is known of it is translated while its links are looked up.
    sift.translate_opened(id, at);
    let found = playable(sift, id, Turn::Opened).await?;
    if keep_captions(sift, id, &found).await? && !sift.translates(id) {
        sift.translate_opened(id, at);
    }
    if english {
        super::english::begin(sift, id, at).await;
    }
    Ok(())
}

/// Keep the captions of a video that has no transcript yet. Whether it has
/// one now. A video without captions has none until it is scored.
async fn keep_captions(sift: &Sift, id: &str, found: &Found) -> Result<bool, Trouble> {
    let failed = |error: String| Trouble::Video(error);
    let known = sift.store.read(|db| db.query_row("SELECT 1 FROM transcript WHERE video = ?1", [id], |_| Ok(())).optional()).map_err(failed)?;
    if known.is_some() {
        return Ok(true);
    }
    let Some((lines, language, automatic)) = sift.captions(id, found).await? else { return Ok(false) };
    let source = if automatic { "automatic captions" } else { "captions" };
    let description: String = found.description.chars().take(4000).collect();
    // The uploader's captions can be in another language than the speech.
    let foreign = !sift.settings.now().understands(found.language.as_deref().unwrap_or(&language));
    sift.store.write(|db| {
        db.execute("INSERT OR IGNORE INTO transcript (video, description, language, source, lines) VALUES (?1, ?2, ?3, ?4, ?5)", params![id, description, language, source, json!(lines).to_string()])?;
        db.execute("UPDATE video SET language = ifnull(language, ?2), subtitle_status = CASE WHEN ?3 THEN ifnull(subtitle_status, 'waiting') END WHERE id = ?1", (id, &language, foreign))
    }).map_err(failed)?;
    sift.tell(super::What::Videos);
    Ok(true)
}

/// The transcript of a video, as it is stored.
pub struct Transcript {
    pub lines: Vec<Line>,
    pub language: Option<String>,
    pub source: Option<String>,
    pub english: BTreeMap<usize, String>,
}

impl Sift {
    pub fn transcript(&self, id: &str) -> Result<Option<Transcript>, String> {
        self.store.read(|db| {
            let found = db.prepare_cached("SELECT lines, language, source FROM transcript WHERE video = ?1")?
                .query_row([id], |row| Ok((store::json(row, "lines")?, row.get(1)?, row.get(2)?))).optional()?;
            let Some((lines, language, source)) = found else { return Ok(None) };
            let english = db.prepare_cached("SELECT n, text FROM translation WHERE video = ?1")?
                .query_map([id], |row| Ok((row.get::<_, i64>(0)? as usize, row.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            Ok(Some(Transcript { lines, language, source, english }))
        })
    }
}

fn hundredth(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// When the words of a line end. Automatic captions overlap the next line.
fn end(line: &Line, next: Option<&Line>) -> f64 {
    let (start, seconds, _) = line;
    let end = start + seconds;
    hundredth(next.map_or(end, |next| end.min(next.0.max(start + 0.3))))
}

pub async fn captions(Extension(sift): On, Path(id): Path<String>) -> Answer {
    exists(&sift, &id)?;
    let mut transcript = sift.transcript(&id)?;
    if transcript.is_none() {
        let found = sift.lookup(&id, Turn::Asked, 0.0).await?;
        if keep_captions(&sift, &id, &found).await? {
            transcript = sift.transcript(&id)?;
        }
    }
    let Some(transcript) = transcript else { return Ok(Json(json!({"language": null, "source": null, "lines": []}))) };
    let spoken: Vec<(usize, &Line)> = transcript.lines.iter().enumerate().filter(|(_, line)| !line.2.trim().is_empty()).collect();
    let lines: Vec<Value> = spoken.iter().enumerate().map(|(at, (n, line))| {
        let mut one = json!({"start": hundredth(line.0), "end": end(line, spoken.get(at + 1).map(|(_, line)| *line)), "text": line.2});
        if let Some(english) = transcript.english.get(n) {
            one["en"] = json!(english);
        }
        one
    }).collect();
    Ok(Json(json!({"language": transcript.language, "source": transcript.source, "lines": lines})))
}

/// The segments of a video that SponsorBlock's users marked, with what the
/// user chose to do about each.
pub async fn segments(Extension(sift): On, Path(id): Path<String>) -> Answer {
    exists(&sift, &id)?;
    let choices = sift.settings.now().segments.clone();
    let own = match Site::of(&id) {
        Some((Site::YouTube, own)) if choices.values().any(|action| action != "off") => own,
        _ => return Ok(Json(json!([]))),
    };
    let now = sift.clock.now();
    let locked = || sift.player.segments.lock().unwrap_or_else(PoisonError::into_inner);
    let kept = locked().get(&id).filter(|(at, _)| now - at < KEPT).map(|(_, found)| found.clone());
    let found = match kept {
        Some(found) => found,
        None => match marked(&sift, own, choices.keys()).await {
            Ok(found) => {
                let mut locked = locked();
                locked.retain(|_, (at, _)| now - *at < KEPT);
                locked.insert(id, (now, found.clone()));
                found
            }
            // The video plays without them.
            Err(why) => {
                tracing::info!("Sift: SponsorBlock gave no segments: {why}");
                Vec::new()
            }
        },
    };
    Ok(Json(found.iter().filter_map(|one| {
        let action = choices.get(&one.category).filter(|action| *action != "off")?;
        Some(json!({"category": one.category, "start": one.start, "end": one.end, "action": action}))
    }).collect()))
}

/// Ask for every video whose hash begins the same: the service does not learn
/// which one is watched.
async fn marked(sift: &Sift, own: &str, categories: impl Iterator<Item = &String>) -> Result<Vec<Segment>, String> {
    let hash = format!("{:x}", Sha256::digest(own.as_bytes()));
    let categories = json!(categories.collect::<Vec<_>>()).to_string();
    let answer = sift.web.get(&format!("https://sponsor.ajay.app/api/skipSegments/{}", &hash[..4]))
        .query(&[("categories", categories.as_str()), ("actionTypes", "[\"skip\"]")])
        .timeout(Duration::from_secs(10)).send().await.map_err(|error| super::web::why(&error))?;
    if answer.status() == StatusCode::NOT_FOUND {
        return Ok(Vec::new());
    }
    if !answer.status().is_success() {
        return Err(format!("it answered {}", answer.status()));
    }
    let videos: Value = answer.json().await.map_err(|error| super::web::why(&error))?;
    let video = videos.as_array().into_iter().flatten().find(|video| video["videoID"] == own);
    let mut found: Vec<Segment> = video.and_then(|video| video["segments"].as_array()).into_iter().flatten().filter_map(|one| {
        let (start, end) = (one["segment"][0].as_f64()?, one["segment"][1].as_f64()?);
        Some(Segment { category: one["category"].as_str()?.into(), start, end }).filter(|_| end > start)
    }).collect();
    found.sort_by(|a, b| a.start.total_cmp(&b.start));
    Ok(found)
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;")
}

pub async fn manifest(Extension(sift): On, Path(id): Path<String>) -> Result<Response, Refused> {
    exists(&sift, &id)?;
    let found = playable(&sift, &id, Turn::Opened).await?;
    let status: Option<String> = sift.store.read(|db| db.query_row("SELECT subtitle_status FROM video WHERE id = ?1", [&id], |row| row.get(0)))?;
    let foreign = |language: &str| !sift.settings.now().understands(language);
    // Only speech in another language is worth waiting for its captions.
    let captions = match status.is_none() && found.language.as_deref().is_some_and(foreign) {
        true => sift.captions_of(&id, &found).await,
        false => found.captions.as_ref(),
    };
    let foreign = status.is_some() || captions.is_some_and(|captions| foreign(&captions.language));
    let headers = [(header::CONTENT_TYPE, "application/dash+xml"), (header::CACHE_CONTROL, "no-store")];
    Ok((headers, written(&id, &found, foreign)).into_response())
}

/// The manifest of a video: its parts one after another, each with every
/// track, and the English voice of a foreign one.
fn written(id: &str, found: &Found, foreign: bool) -> String {
    let language = found.language.as_deref().or(found.captions.as_ref().map(|captions| captions.language.as_str()));
    let whole: f64 = found.parts.iter().map(|part| part.seconds).sum();
    let mut text = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" profiles=\"urn:mpeg:dash:profile:isoff-on-demand:2011\" minBufferTime=\"PT2S\" mediaPresentationDuration=\"PT{whole}S\">\n");
    let main = "<Role schemeIdUri=\"urn:mpeg:dash:role:2011\" value=\"main\"/>";
    for (at, part) in found.parts.iter().enumerate() {
        let number = at + 1;
        // A part begins where the last one ends.
        let _ = writeln!(text, "<Period id=\"{number}\" start=\"PT{}S\" duration=\"PT{}S\">", part.start, part.seconds);
        let mut sets: BTreeMap<(bool, &str, &str), Vec<&Track>> = BTreeMap::new();
        for track in part.tracks.iter().filter(|track| track.known()) {
            sets.entry((track.kind == Kind::Audio, track.mime, track.family())).or_default().push(track);
        }
        for ((audio, mime, _), tracks) in sets {
            let kind = if audio { "audio" } else { "video" };
            let lang = match audio {
                true => format!(" lang=\"{}\"", escaped(tracks[0].language.as_deref().or(language).unwrap_or("und"))),
                false => String::new(),
            };
            // Those with a playlist each can be cut at different times.
            let aligned = tracks.iter().all(|track| track.files.is_none());
            let _ = writeln!(text, "<AdaptationSet contentType=\"{kind}\" mimeType=\"{mime}\" segmentAlignment=\"{aligned}\"{lang}>{main}");
            for track in tracks {
                let size = match audio {
                    true => String::new(),
                    false => format!(" width=\"{}\" height=\"{}\"{}", track.width, track.height, frame_rate(track.fps)),
                };
                let _ = writeln!(
                    text, "<Representation id=\"{}\" codecs=\"{}\" bandwidth=\"{}\"{size}>{}</Representation>",
                    escaped(&track.id), escaped(&track.codecs), track.bandwidth.max(1), pieces(&format!("/api/sift/videos/{id}/media/{number}/{}", escaped(&track.id)), track));
            }
            text.push_str("</AdaptationSet>\n");
        }
        if foreign {
            let _ = writeln!(
                text, "<AdaptationSet contentType=\"audio\" mimeType=\"audio/mp4\" segmentAlignment=\"true\" lang=\"en\"><Role schemeIdUri=\"urn:mpeg:dash:role:2011\" value=\"dub\"/>\
                 <SegmentTemplate timescale=\"{}\" duration=\"{}\" startNumber=\"0\" initialization=\"/api/sift/videos/{id}/english/{number}/init\" media=\"/api/sift/videos/{id}/english/{number}/$Number$\"/>\
                 <Representation id=\"english\" codecs=\"mp4a.40.2\" bandwidth=\"160000\" audioSamplingRate=\"44100\"/></AdaptationSet>",
                super::english::RATE, super::english::SEGMENT);
        }
        text.push_str("</Period>\n");
    }
    text.push_str("</MPD>\n");
    text
}

/// Where the pieces of a track at `address` are.
fn pieces(address: &str, track: &Track) -> String {
    if let Some(files) = track.files.as_ref().and_then(tokio::sync::OnceCell::get) {
        let moment = |seconds: f64| (seconds * 1000.0).round() as u64;
        let mut times = String::new();
        for run in files.chunk_by(|a, b| moment(a.end) - moment(a.start) == moment(b.end) - moment(b.start)) {
            let (start, length) = (moment(run[0].start), moment(run[0].end) - moment(run[0].start));
            let _ = write!(times, "<S t=\"{start}\" d=\"{length}\" r=\"{}\"/>", run.len() - 1);
        }
        return format!("<SegmentTemplate timescale=\"1000\" startNumber=\"0\" initialization=\"{address}/init\" media=\"{address}/$Number$\"><SegmentTimeline>{times}</SegmentTimeline></SegmentTemplate>");
    }
    let Some(place) = track.place.get() else { return String::new() };
    format!("<BaseURL>{address}</BaseURL><SegmentBase indexRange=\"{}-{}\"><Initialization range=\"0-{}\"/></SegmentBase>", place.first, place.last, place.init - 1)
}

/// A whole number, or the fraction a rate such as 29.97 stands for.
fn frame_rate(fps: f64) -> String {
    if fps <= 0.0 {
        return String::new();
    }
    match (fps - fps.round()).abs() < 0.005 {
        true => format!(" frameRate=\"{}\"", fps.round()),
        false => format!(" frameRate=\"{}/1001\"", (fps * 1.001).round() * 1000.0),
    }
}

/// The range a request asks for. `None` is the whole file.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Range {
    From(u64, Option<u64>),
    Last(u64),
}

fn range(headers: &HeaderMap) -> Option<Range> {
    let (first, last) = headers.get(header::RANGE)?.to_str().ok()?.strip_prefix("bytes=")?.split_once('-')?;
    if first.is_empty() {
        return Some(Range::Last(last.parse().ok()?));
    }
    let first = first.parse().ok()?;
    match last {
        "" => Some(Range::From(first, None)),
        // One that asks for several ranges gets the whole file.
        last => last.parse().ok().filter(|last| *last >= first).map(|last| Range::From(first, Some(last))),
    }
}

/// What to try again with after `trouble`, when that can help.
async fn after(sift: &Sift, id: &str, found: Arc<Found>, trouble: Trouble, tries: usize) -> Result<Arc<Found>, Trouble> {
    match trouble {
        trouble if tries >= TRIES => Err(trouble),
        Trouble::Refused(_) => sift.lookup(id, Turn::Opened, found.looked).await,
        Trouble::Offline(_) => {
            tokio::time::sleep(Duration::from_millis(500)).await;
            Ok(found)
        }
        trouble => Err(trouble),
    }
}

/// A piece of a track that has a file for each, or what starts its decoder.
pub async fn piece(Extension(sift): On, Path((id, part, name, piece)): Path<(String, usize, String, String)>) -> Result<Response, Refused> {
    exists(&sift, &id)?;
    let missing = || Refused::missing("This piece");
    let at = if piece == "init" { None } else { Some(piece.parse().map_err(|_| missing())?) };
    let mut found = sift.lookup(&id, Turn::Opened, 0.0).await?;
    let mut tries = 0;
    loop {
        let track = found.track(part, &name).ok_or_else(|| Refused::missing("This stream"))?;
        let trouble = match streams::file(&sift, &found, track, at).await {
            Ok(bytes) => return Ok(([(header::CONTENT_TYPE, track.mime), (header::CACHE_CONTROL, "no-store")], bytes.ok_or_else(missing)?).into_response()),
            Err(trouble) => trouble,
        };
        tries += 1;
        found = after(&sift, &id, found, trouble, tries).await?;
    }
}

/// The bytes of a track, from one link after another.
struct Relay {
    sift: Arc<Sift>,
    id: String,
    part: usize,
    track: String,
    found: Arc<Found>,
    at: u64,
    /// The last byte that was asked for, once it is known.
    last: Option<u64>,
    whole: Option<u64>,
    answer: Option<Opened>,
    tries: usize,
    /// What this answer gave so far, and how long that took.
    given: u64,
    waited: Duration,
    ended: watch::Receiver<bool>,
}

impl Relay {
    async fn ask(&mut self) -> Result<(), Trouble> {
        loop {
            let found = self.found.clone();
            let track = found.track(self.part, &self.track).ok_or_else(|| Trouble::Video("This stream does not exist any more".into()))?;
            let last = (self.at + RANGE_BYTES - 1).min(self.last.unwrap_or(u64::MAX));
            let trouble = match streams::open(&self.sift, &found, track, self.at, last).await {
                Ok(opened) => {
                    let whole = streams::whole_of(&opened.answer).or(track.bytes).or_else(|| opened.answer.content_length().filter(|_| opened.answer.status() == StatusCode::OK));
                    if self.whole.is_some_and(|before| whole != Some(before)) {
                        return Err(Trouble::Video("This stream has changed".into()));
                    }
                    (self.whole, self.answer) = (whole, Some(opened));
                    (self.given, self.waited) = (0, Duration::ZERO);
                    return Ok(());
                }
                Err(trouble) => trouble,
            };
            self.tries += 1;
            self.found = after(&self.sift, &self.id, found, trouble, self.tries).await?;
        }
    }

    async fn next(&mut self) -> Result<Option<Bytes>, Trouble> {
        while self.last.is_none_or(|last| self.at <= last) {
            if self.answer.is_none() {
                self.ask().await?;
            }
            let Some(opened) = &mut self.answer else { continue };
            let begun = Instant::now();
            let piece = tokio::time::timeout(SILENCE, opened.answer.chunk()).await;
            self.waited += begun.elapsed();
            let why = match piece {
                Ok(Ok(Some(mut piece))) if !piece.is_empty() => {
                    if let Some(last) = self.last {
                        piece.truncate((last - self.at + 1) as usize);
                    }
                    self.at += piece.len() as u64;
                    self.given += piece.len() as u64;
                    self.tries = 0;
                    self.leave_slow_server();
                    return Ok(Some(piece));
                }
                Ok(Ok(_)) if self.given > 0 => {
                    self.answer = None;
                    continue;
                }
                Ok(Ok(_)) => "The connection ended early".into(),
                Ok(Err(error)) => super::web::why(&error),
                Err(_) => "The connection timed out".into(),
            };
            self.sift.servers.bad(&opened.url);
            self.answer = None;
            self.tries += 1;
            if self.tries >= TRIES {
                return Err(Trouble::Offline(why));
            }
        }
        Ok(None)
    }

    /// Go on with another server when this one is slower than the video plays.
    fn leave_slow_server(&mut self) {
        let Some(track) = self.found.track(self.part, &self.track).filter(|track| track.urls.len() > 1) else { return };
        let seconds = self.waited.as_secs_f64();
        let slow = self.given >= 1 << 20 && seconds > 1.0 && self.given as f64 * 8.0 / seconds < track.bandwidth as f64 * 1.2;
        if let Some(opened) = self.answer.take_if(|_| slow) {
            self.sift.servers.bad(&opened.url);
        }
    }

    /// The next bytes, for as long as Sift is enabled.
    async fn next_while_enabled(&mut self) -> Result<Option<Bytes>, Trouble> {
        let mut ended = self.ended.clone();
        tokio::select! {
            _ = ended.wait_for(|ended| *ended) => Ok(None),
            piece = self.next() => piece,
        }
    }
}

/// Bytes of one track of a video.
pub async fn media(Extension(sift): On, Path((id, part, name)): Path<(String, usize, String)>, headers: HeaderMap) -> Result<Response, Refused> {
    exists(&sift, &id)?;
    let found = sift.lookup(&id, Turn::Opened, 0.0).await?;
    let track = found.track(part, &name).filter(|track| track.files.is_none()).ok_or_else(|| Refused::missing("This stream"))?;
    let (mime, wanted) = (track.mime, range(&headers));
    let mut relay = Relay {
        id, part, track: name, at: 0, last: None, whole: None, answer: None, tries: 0, given: 0, waited: Duration::ZERO, ended: sift.ended.subscribe(), found: found.clone(), sift,
    };
    match wanted {
        Some(Range::From(first, last)) => (relay.at, relay.last) = (first, last),
        // Its size is needed first.
        Some(Range::Last(many)) => {
            relay.last = Some(0);
            relay.ask().await?;
            relay.answer = None;
            relay.at = relay.whole.unwrap_or_default().saturating_sub(many);
            relay.last = None;
        }
        None => {}
    }
    if let Err(trouble) = relay.ask().await {
        // Past the end, or something else?
        let first = std::mem::take(&mut relay.at);
        if first == 0 || !matches!(trouble, Trouble::Video(_)) {
            return Err(trouble.into());
        }
        (relay.last, relay.tries) = (Some(0), 0);
        relay.ask().await?;
        return match relay.whole {
            Some(whole) if first >= whole => Ok((StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{whole}"))]).into_response()),
            _ => Err(trouble.into()),
        };
    }
    let whole = relay.whole.filter(|whole| *whole > relay.at).ok_or_else(|| Refused::from(Trouble::Unreadable("a stream has no length".into())))?;
    let (first, last) = (relay.at, relay.last.unwrap_or(u64::MAX).min(whole - 1));
    relay.last = Some(last);
    let mut answer = Response::builder()
        .header(header::CONTENT_TYPE, mime).header(header::CACHE_CONTROL, "no-store").header(header::ACCEPT_RANGES, "bytes").header(header::CONTENT_LENGTH, last - first + 1);
    if wanted.is_some() {
        answer = answer.status(StatusCode::PARTIAL_CONTENT).header(header::CONTENT_RANGE, format!("bytes {first}-{last}/{whole}"));
    }
    let bytes = stream::unfold(Some(relay), |relay| async move {
        let mut relay = relay?;
        match relay.next_while_enabled().await {
            Ok(Some(piece)) => Some((Ok(piece), Some(relay))),
            Ok(None) => None,
            Err(trouble) => {
                tracing::info!("Sift: a stream of {} ended early: {}", relay.id, trouble.text());
                Some((Err(std::io::Error::other(trouble.text().to_string())), None))
            }
        }
    });
    answer.body(Body::from_stream(bytes.boxed())).map_err(|error| Refused::from(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_is_read() {
        let read = |text: &str| range(&HeaderMap::from_iter([(header::RANGE, text.parse().expect("a valid header"))]));
        assert_eq!(read("bytes=10-19"), Some(Range::From(10, Some(19))));
        assert_eq!(read("bytes=10-"), Some(Range::From(10, None)));
        assert_eq!(read("bytes=-500"), Some(Range::Last(500)));
        for whole in ["bytes=0-1,5-9", "bytes=9-1", "items=0-1", "bytes=-", "bytes=a-b"] {
            assert_eq!(read(whole), None, "{whole}");
        }
    }

    #[test]
    fn a_caption_ends_with_its_words_or_where_the_next_begins() {
        let line = |start: f64, seconds: f64| (start, seconds, "words".to_string());
        assert_eq!(end(&line(0.0, 5.0), Some(&line(4.0, 5.0))), 4.0);
        assert_eq!(end(&line(0.0, 5.0), Some(&line(9.0, 5.0))), 5.0);
        assert_eq!(end(&line(3.0, 5.0), Some(&line(3.0, 5.0))), 3.3);
        assert_eq!(end(&line(3.0, 0.2), None), 3.2);
    }

    #[test]
    fn a_frame_rate_is_a_number_or_a_fraction() {
        assert_eq!([25.0, 29.97, 59.94, 0.0].map(frame_rate), [" frameRate=\"25\"", " frameRate=\"30000/1001\"", " frameRate=\"60000/1001\"", ""]);
    }
}

//! The score of a video: its transcript is read, its claims are checked on
//! the web, and it is judged with both and with pictures of it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use super::ai::{self, Stop};
use super::jobs::Ended;
use super::points;
use super::queue::{self, Pick};
use super::search::{line_of, reads};
use super::settings::{Choice, Part};
use super::sources::gate::Turn;
use super::sources::{Found, Trouble};
use super::store::json;
use super::videos::Line;
use super::{frames, tells, Sift, What};

/// The most of a transcript that is read, in characters.
const LONGEST: usize = 450_000;
const LONGEST_CHINESE: usize = 130_000;
/// Passages of a transcript that is longer.
const PASSAGES: usize = 5;
/// The ratings that the points are made of.
pub const RATINGS: [&str; 10] = ["relevance", "firsthand", "research", "sources", "reasoning", "flow", "insight", "calm", "title", "visuals"];
/// What a later score without pictures keeps from the first one.
const SEEN: [&str; 3] = ["visuals", "presentation", "title_en"];

/// What the user has of a video before it is scored.
struct Video {
    title: String,
    title_en: Option<String>,
    channel: String,
    duration: f64,
    published: String,
    /// The language of its transcript.
    language: Option<String>,
    spoken: Option<String>,
    topic: String,
    notes: String,
    description: String,
    transcript: Option<Vec<Line>>,
    /// Its first reading and its judgement, when it has a score.
    reading: Option<Value>,
    judgement: Value,
    levels: BTreeMap<String, f64>,
}

pub async fn score(sift: Arc<Sift>) {
    sift.work(2, |sift, busy: Vec<Pick>| Box::pin(async move { queue::next(&sift, &busy).await }), |sift, pick| Box::pin(async move {
        let ended = async {
            sift.job_starts("score", &pick.id)?;
            sift.tell(What::Videos);
            let result = score_video(&sift, &pick).await;
            if let Err(stop) = &result {
                tracing::info!("Sift: {} was not scored: {stop:?}", pick.id);
            }
            if let Ended::Failed(why) = sift.job_ends("score", &pick.id, &result)? {
                failed(&sift, &pick, &why)?;
            }
            Ok::<_, String>(())
        };
        sift.report_error("the score of a video", ended.await);
        sift.tell(What::Videos);
        sift.tell(What::Topics);
        sift.stir();
    })).await;
}

fn failed(sift: &Sift, pick: &Pick, why: &str) -> Result<(), String> {
    sift.store.write(|db| {
        if pick.again {
            // It keeps its earlier score, and its job says why there is no new one.
            return db.execute("UPDATE job SET asked = NULL WHERE kind = 'score' AND subject = ?1", [&pick.id]).map(drop);
        }
        db.execute("UPDATE video SET status = 'failed', error = ?2 WHERE id = ?1", (&pick.id, why))?;
        db.execute("DELETE FROM job WHERE kind = 'score' AND subject = ?1", [&pick.id])?;
        db.execute("UPDATE topic SET head_start = head_start - 1 WHERE id = ?1 AND head_start > 0", [pick.topic]).map(drop)
    })
}

fn load(sift: &Sift, id: &str) -> Result<Option<Video>, String> {
    sift.store.read(|db| {
        db.query_row(
            "SELECT video.*, topic.name AS topic_name, topic.notes AS topic_notes, transcript.description, transcript.lines, transcript.language AS written,
                 reading.sections, reading.claims, reading.sources, reading.judgement, reading.levels
             FROM video LEFT JOIN topic ON topic.id = video.topic LEFT JOIN transcript ON transcript.video = video.id LEFT JOIN reading ON reading.video = video.id
             WHERE video.id = ?1", [id], |row| {
            let text = |name: &str| -> rusqlite::Result<String> { Ok(row.get::<_, Option<String>>(name)?.unwrap_or_default()) };
            let (claims, sections, sources): (Value, Value, Value) = (json(row, "claims")?, json(row, "sections")?, json(row, "sources")?);
            Ok(Video {
                title: row.get("title")?, title_en: row.get("title_en")?, channel: text("channel")?, duration: row.get("duration")?, published: text("published")?,
                language: row.get("written")?, spoken: row.get("language")?,
                topic: text("topic_name")?, notes: text("topic_notes")?, description: text("description")?,
                transcript: row.get::<_, Option<String>>("lines")?.and_then(|lines| serde_json::from_str(&lines).ok()),
                reading: claims.is_array().then(|| json!({"sections": sections, "claims": claims, "sources": sources})),
                judgement: json(row, "judgement")?, levels: json(row, "levels")?,
            })
        }).optional()
    })
}

fn stop(trouble: Trouble) -> Stop {
    match trouble {
        Trouble::Video(why) => Stop::Failed(why),
        _ => Stop::Wait,
    }
}

async fn score_video(sift: &Arc<Sift>, pick: &Pick) -> Result<(), Stop> {
    let id = pick.id.as_str();
    let mut video = load(sift, id)?.ok_or_else(|| Stop::Failed("This video was removed".into()))?;
    // Only the claims of an older score were never checked: what is stored
    // is enough, so its site is not asked.
    let review = pick.again && !pick.asked && video.transcript.is_some() && video.reading.is_some();
    let found = match review {
        true => None,
        false => Some(sift.lookup(id, if pick.asked { Turn::Asked } else { Turn::Background }, 0.0).await.map_err(stop)?),
    };
    if let Some(found) = &found {
        if !found.row.title.trim().is_empty() {
            video.title = found.row.title.clone();
        }
        video.description = found.description.chars().take(4000).collect();
        video.duration = if found.row.duration > 0.0 { found.row.duration } else { video.duration };
        video.published = found.row.published.clone().unwrap_or(video.published);
        video.channel = Some(found.row.channel.clone()).filter(|channel| !channel.is_empty()).unwrap_or(video.channel);
        video.spoken = found.language.clone().or(video.spoken);
        if video.transcript.is_none() {
            transcribe(sift, id, found, &mut video).await?;
        }
    }
    let lines = video.transcript.clone().unwrap_or_default();
    let mut done = sift.job_data("score", id)?;

    let reading = match (review, done.remove("reading")) {
        (true, _) => video.reading.clone().unwrap_or_default(),
        (false, Some(reading)) => reading,
        (false, None) => read(sift, &video, &lines, found.as_deref(), pick.asked).await?,
    };
    done.insert("reading".into(), reading.clone());
    sift.keep_job_data("score", id, &done)?;

    let claims = reading["claims"].as_array().cloned().unwrap_or_default();
    let checked = match done.remove("check") {
        _ if claims.is_empty() => json!({"claims": [], "speaker": ""}),
        Some(checked) => checked,
        None => check(sift, id, &video, &claims, pick.asked).await?,
    };
    done.insert("check".into(), checked.clone());
    sift.keep_job_data("score", id, &done)?;

    let pictures = match &found {
        Some(found) => frames::of(sift, id, found).await,
        None => Vec::new(),
    };
    let (judged, by) = judge(sift, id, &video, &lines, &reading, &checked, pictures, review, pick.asked).await?;
    keep(sift, pick, &video, &reading, &checked, judged, &by, found.as_deref())?;
    sift.refresh_points()?;
    super::notifications::look(sift)?;
    sift.stir();
    Ok(())
}

/// Get the transcript from the captions, or from the sound when there are none.
async fn transcribe(sift: &Sift, id: &str, found: &Found, video: &mut Video) -> Result<(), Stop> {
    let captions = sift.captions(id, found).await.map_err(stop)?;
    let (lines, language, source) = match captions {
        Some((lines, language, automatic)) => (lines, Some(language), if automatic { "automatic captions" } else { "captions" }),
        None => {
            let (lines, language) = sift.recognise(id, found).await?;
            (lines, language, "speech recognition")
        }
    };
    let source = (!lines.is_empty()).then_some(source);
    // The uploader's captions can be in another language than the speech.
    video.spoken = if found.captions.is_some() { video.spoken.take().or(language.clone()) } else { language.clone().or(video.spoken.take()) };
    sift.store.write(|db| {
        db.execute(
            "INSERT OR REPLACE INTO transcript (video, description, language, source, lines) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, video.description, language, source, json!(lines).to_string()])?;
        db.execute("UPDATE video SET language = ifnull(?2, language) WHERE id = ?1", (id, &video.spoken)).map(drop)
    })?;
    video.language = language;
    video.transcript = Some(lines);
    Ok(())
}

/// Chinese and Japanese are written without spaces between words.
fn unspaced(language: Option<&str>) -> bool {
    language.is_some_and(|language| language.starts_with("zh") || language.starts_with("ja"))
}

/// The transcript as the AI reads it, and how much of it is there in percent.
fn transcript(lines: &[Line], language: Option<&str>) -> (String, f64) {
    let between = if unspaced(language) { "" } else { " " };
    let mut paragraphs: Vec<(f64, String)> = Vec::new();
    for (at, _, text) in lines {
        match paragraphs.last_mut() {
            Some((start, paragraph)) if at - *start < 30.0 => {
                paragraph.push_str(between);
                paragraph.push_str(text);
            }
            _ => paragraphs.push((*at, text.clone())),
        }
    }
    let paragraphs: Vec<String> = paragraphs.into_iter().map(|(at, text)| format!("[{at:.0}] {text}")).collect();
    let size: usize = paragraphs.iter().map(|paragraph| paragraph.chars().count() + 1).sum();
    let most = if unspaced(language) { LONGEST_CHINESE } else { LONGEST };
    if size <= most {
        return (paragraphs.join("\n"), if lines.is_empty() { 0.0 } else { 100.0 });
    }
    let each = (paragraphs.len() * most / size / PASSAGES).max(1);
    let passages: Vec<String> = (0..PASSAGES).map(|at| {
        let from = at * (paragraphs.len() - each) / (PASSAGES - 1);
        paragraphs[from..from + each].join("\n")
    }).collect();
    (passages.join("\n[... part omitted ...]\n"), (100.0 * most as f64 / size as f64).round())
}

/// What every request about a video begins with.
fn about(video: &Video) -> (String, String) {
    let mut topic = format!("Viewer's topic: {}", if video.topic.is_empty() { "none" } else { &video.topic });
    if !video.notes.is_empty() {
        topic += &format!("\nWhat they want from it: {}", video.notes);
    }
    let description: String = video.description.chars().take(3000).collect();
    let details = format!("Title: {}\nChannel: {}\nPublished: {}\nLength: {} min\nDescription: {description}",
        video.title, video.channel, video.published, (video.duration / 60.0).round());
    (topic, details)
}

fn stock_phrases(video: &Video, lines: &[Line]) -> (f64, Value) {
    let text: Vec<&str> = lines.iter().map(|(_, _, text)| text.as_str()).collect();
    let (density, found) = tells::count(&text.join(" "), video.language.as_deref().unwrap_or("en"));
    (density, found.into_iter().map(|(name, many)| (name.to_string(), json!(many))).collect::<serde_json::Map<_, _>>().into())
}

fn spoken(video: &Video, lines: &[Line]) -> String {
    match lines.is_empty() {
        true => "No speech was found in this video. Judge it on the title, description and frames.".into(),
        false => format!("<transcript>\n{}\n</transcript>", transcript(lines, video.language.as_deref()).0),
    }
}

async fn read(sift: &Sift, video: &Video, lines: &[Line], found: Option<&Found>, asked: bool) -> Result<Value, Stop> {
    if lines.is_empty() {
        return Ok(json!({"sections": [], "claims": [], "sources": [], "read": 0}));
    }
    let (topic, details) = about(video);
    let mut parts = vec![topic, details];
    let chapters: Vec<String> = found.into_iter().flat_map(|found| &found.chapters).map(|(at, name)| format!("[{at:.0}] {name}")).collect();
    if !chapters.is_empty() {
        parts.push(format!("Uploader's chapters: {}", chapters.join("; ")));
    }
    parts.push(spoken(video, lines));
    let answer = sift.ask(&ai::READ, parts.join("\n\n"), Vec::new(), None, asked).await?.value;
    Ok(json!({
        "sections": sections(&answer["sections"], lines, video.duration), "claims": answer["claims"], "sources": answer["sources"],
        "read": transcript(lines, video.language.as_deref()).1,
    }))
}

/// The sections in order, each from the start of a line and the first from 0.
fn sections(answer: &Value, lines: &[Line], end: f64) -> Vec<Value> {
    let mut all: Vec<(f64, &Value)> = answer.as_array().into_iter().flatten()
        .filter(|one| one["name"].as_str().is_some_and(|name| !name.trim().is_empty()))
        .filter_map(|one| Some((one["at"].as_f64()?, one))).filter(|(at, _)| end <= 0.0 || *at < end).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut kept: Vec<Value> = Vec::new();
    let mut before = -1.0;
    for (n, (at, section)) in all.into_iter().enumerate() {
        let nearest = lines.iter().map(|line| line.0).min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs())).unwrap_or(at);
        let at = if n == 0 { 0.0 } else { (nearest * 10.0).round() / 10.0 };
        if at <= before {
            continue;
        }
        before = at;
        kept.push(json!({"at": at, "name": section["name"], "summary": section["summary"], "worth": section["worth"]}));
    }
    kept
}

/// Look the claims up on the web. The transcript is not sent.
async fn check(sift: &Sift, id: &str, video: &Video, claims: &[Value], asked: bool) -> Result<Value, Stop> {
    let site = super::sources::Site::of(id).map_or("", |(site, _)| site.title());
    let list: Vec<String> = claims.iter().enumerate().map(|(n, claim)| format!("{n}: ({}) {}", claim["kind"].as_str().unwrap_or("fact"), claim["claim"].as_str().unwrap_or_default())).collect();
    let prompt = format!("Today: {}\nVideo: {}\nOriginal title: {}\nChannel: {}\nSite: {site}\nPublished: {}\n\nClaims:\n{}",
        sift.clock.day(0), video.title_en.as_ref().unwrap_or(&video.title), video.title, video.channel, video.published, list.join("\n"));
    let answer = sift.ask(&ai::CHECK, prompt, Vec::new(), None, asked).await?;
    let address = |url: &str| url.trim_end_matches('/').split('#').next().unwrap_or_default().to_string();
    let seen: BTreeMap<String, Option<&str>> = answer.sources.iter().map(|source| (address(&source.url), source.title.as_deref())).collect();
    let mut claims = claims.to_vec();
    for one in answer.value["checks"].as_array().into_iter().flatten() {
        let Some(claim) = one["claim"].as_u64().and_then(|n| claims.get_mut(n as usize)) else { continue };
        let mut known = BTreeSet::new();
        // Only a page that the search really gave counts as evidence.
        let links: Vec<Value> = one["links"].as_array().into_iter().flatten().filter_map(|link| {
            let url = link["url"].as_str()?;
            let title = seen.get(&address(url))?;
            (url.starts_with("https://") || url.starts_with("http://")).then_some(())?;
            known.insert(address(url)).then(|| json!({"title": title.or(link["title"].as_str()), "url": url}))
        }).take(3).collect();
        let verdict = if links.is_empty() { "unverified" } else { one["verdict"].as_str().unwrap_or("unverified") };
        claim["check"] = json!({"verdict": verdict, "finding": one["finding"], "links": links});
    }
    for claim in &mut claims {
        if !claim["check"].is_object() {
            claim["check"] = json!({"verdict": "unverified", "finding": "", "links": []});
        }
    }
    Ok(json!({"claims": claims, "speaker": answer.value["speaker"]}))
}

/// The latest videos the user rated, as examples of what they like.
fn rated(sift: &Sift, id: &str) -> Result<String, String> {
    let lines: Vec<String> = sift.store.read(|db| {
        let mut query = db.prepare(
            "SELECT viewer.rating, ifnull(title_en, title), channel, judgement ->> 'verdict' FROM viewer JOIN video ON video.id = viewer.video
             JOIN reading ON reading.video = video.id WHERE viewer.rating <> 0 AND status = 'scored' AND video.id <> ?1 ORDER BY rated DESC LIMIT 10")?;
        let rows = query.query_map([id], |row| {
            let word = if row.get::<_, i64>(0)? > 0 { "LIKED" } else { "DISLIKED" };
            Ok(format!("- {word}: {} ({}). {}", row.get::<_, String>(1)?, row.get::<_, Option<String>>(2)?.unwrap_or_default(), row.get::<_, Option<String>>(3)?.unwrap_or_default()))
        })?;
        rows.collect()
    })?;
    Ok(lines.join("\n"))
}

#[allow(clippy::too_many_arguments)]
async fn judge(sift: &Sift, id: &str, video: &Video, lines: &[Line], reading: &Value, checked: &Value, pictures: Vec<Vec<u8>>, review: bool, asked: bool) -> Result<(Value, Choice), Stop> {
    let (topic, details) = about(video);
    let mut parts = vec![topic, details];
    let rated = rated(sift, id)?;
    if !rated.is_empty() {
        parts.push(format!("Videos this viewer rated earlier. Learn their standard of quality from these, not their opinions:\n{rated}"));
    }
    let (density, found) = stock_phrases(video, lines);
    parts.push(format!("Stock phrase count: {density} per 1000 words {found}"));
    if !lines.is_empty() {
        let notes = json!({"claims": checked["claims"], "source_list": reading["sources"], "speaker": checked["speaker"]});
        parts.push(format!("A first reading of the transcript found the following. Check it against the transcript, and correct it in your judgement where it is wrong.\n{notes}"));
    }
    parts.push(format!("The viewer reads: {}", reads(&sift.settings.now().languages)));
    parts.push(spoken(video, lines));
    if pictures.is_empty() {
        parts.push("No frames are available.".into());
    }
    let schema = review.then(|| {
        let mut schema = ai::SCORE.schema();
        for name in SEEN {
            schema["properties"].as_object_mut().map(|all| all.remove(name));
        }
        if let Some(required) = schema["required"].as_array_mut() {
            required.retain(|name| !SEEN.iter().any(|seen| name == seen));
        }
        schema
    });
    let answered = sift.ask(&ai::SCORE, parts.join("\n\n"), pictures, schema, asked).await?;
    let mut judged = answered.value;
    if review {
        judged["visuals"] = json!(video.levels.get("visuals").copied().unwrap_or(50.0));
        judged["presentation"] = video.judgement["presentation"].clone();
        judged["title_en"] = json!(video.title_en);
    }
    judged["stock_phrases"] = json!({"density": density, "found": found});
    Ok((judged, answered.by))
}

#[allow(clippy::too_many_arguments)]
fn keep(sift: &Sift, pick: &Pick, video: &Video, reading: &Value, checked: &Value, mut judged: Value, by: &Choice, found: Option<&Found>) -> Result<(), String> {
    let id = pick.id.as_str();
    let now = sift.clock.now();
    let settings = sift.settings.now();
    let number = |name: &str| judged[name].as_f64().unwrap_or(50.0).clamp(0.0, 100.0);
    let mut levels: BTreeMap<&str, f64> = RATINGS.into_iter().map(|name| (name, number(name))).collect();
    levels.insert("ai", points::ai_level(judged["ai_use"].as_str().unwrap_or("none"), judged["ai_confidence"].as_f64().unwrap_or_default()));
    judged["speaker"] = checked["speaker"].clone();
    judged["read"] = reading["read"].clone();
    let english = judged["title_en"].as_str().map(str::trim).filter(|title| !title.is_empty() && *title != video.title);
    let speaks = video.transcript.as_ref().is_some_and(|lines| !lines.is_empty());
    let foreign = speaks && video.spoken.as_deref().is_some_and(|language| !settings.understands(language));
    let levels = serde_json::to_string(&levels).map_err(|error| error.to_string())?;
    let view = judged["common_view"].as_str().unwrap_or("none");
    sift.store.write(|db| {
        let gone = db.execute(
            "UPDATE video SET status = 'scored', error = NULL, title = ?2, title_en = ?3, scored = ?4, judged = ?4, first_scored = CASE WHEN ?5 THEN first_scored ELSE ifnull(first_scored, ?4) END,
                 claims_checked = 1, common_view = ?6, common_view_note = ?7, stance = ?9,
                 subtitle_status = CASE WHEN NOT ?8 THEN NULL WHEN subtitle_status IN ('done', 'translating') THEN subtitle_status ELSE 'waiting' END, score = CASE WHEN ?5 THEN score END
             WHERE id = ?1",
            params![id, video.title, english, now, pick.again, view, judged["common_view_note"].as_str(), foreign, judged["stance"].as_str()])? == 0;
        if gone {
            return Ok(());
        }
        db.execute(
            "INSERT INTO reading (video, levels, sections, claims, sources, judgement, provider, model, effort, date) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT DO UPDATE SET levels = excluded.levels, sections = excluded.sections, claims = excluded.claims, sources = excluded.sources, judgement = excluded.judgement,
                 provider = excluded.provider, model = excluded.model, effort = excluded.effort, date = excluded.date",
            params![id, levels, reading["sections"].to_string(), checked["claims"].to_string(), reading["sources"].to_string(), judged.to_string(), by.provider, by.model, by.effort, now])?;
        let heard: bool = db.query_row("SELECT sound IS NOT NULL FROM reading WHERE video = ?1", [id], |row| row.get(0))?;
        if !heard && found.is_some_and(|found| found.sound(0).is_some()) {
            db.execute("INSERT OR IGNORE INTO job (kind, subject) VALUES ('sound', ?1)", [id])?;
        }
        if !pick.again {
            db.execute("UPDATE topic SET head_start = head_start - 1 WHERE id = ?1 AND head_start > 0", [pick.topic])?;
        }
        Ok(())
    })
}

/// How many videos one request rates by the user's own criteria.
const OWN: usize = 12;
/// How long a request waits for more videos, in seconds.
const GATHER: f64 = 10.0;
/// How many saved judgements one request compares with the common view.
const VIEWS: usize = 25;

/// Rate scored videos by the user's own criteria, and compare imported ones
/// with the common view.
pub async fn criteria(sift: Arc<Sift>) {
    sift.work(1, |sift, _: Vec<Batch>| Box::pin(async move {
        let next = || sift.report_error("the next videos for the criteria", next_batch(&sift)).flatten();
        next()?;
        // Videos scored at about the same time share a request.
        sift.clock.sleep(GATHER).await;
        if !sift.ready(Part::Sorting, false).await {
            return None;
        }
        next()
    }), |sift, batch| Box::pin(async move {
        let (kind, subject) = batch.job();
        let ended = async {
            sift.job_starts(kind, &subject)?;
            let result = match &batch {
                Batch::Own(ids) => rate(&sift, ids).await,
                Batch::Views(ids) => compare(&sift, ids).await,
            };
            if let Ended::Failed(why) = sift.job_ends(kind, &subject, &result)? {
                tracing::warn!("Sift: videos were not rated: {why}");
                // Tried again after an hour, so that an answer that is always
                // wrong costs little.
                let until = sift.clock.now() + 3600.0;
                sift.store.write(|db| db.execute("UPDATE job SET tries = 0, not_before = ?3 WHERE kind = ?1 AND subject = ?2", (kind, &subject, until)))?;
            }
            sift.refresh_points()
        };
        sift.report_error("the user's own criteria", ended.await);
        sift.tell(What::Videos);
        sift.stir();
    })).await;
}

#[derive(Clone)]
enum Batch {
    Own(Vec<String>),
    Views(Vec<String>),
}

impl Batch {
    fn job(&self) -> (&'static str, String) {
        match self {
            Batch::Own(ids) => ("own", ids.first().cloned().unwrap_or_default()),
            Batch::Views(ids) => ("view", ids.first().cloned().unwrap_or_default()),
        }
    }
}

fn next_batch(sift: &Sift) -> Result<Option<Batch>, String> {
    let own = sift.own_criteria()?;
    let now = sift.clock.now();
    sift.store.read(|db| {
        let rests = |kind: &str, first: Option<&String>| -> rusqlite::Result<bool> {
            db.query_row("SELECT count(*) FROM job WHERE kind = ?1 AND subject = ?2 AND not_before > ?3", params![kind, first, now], |row| row.get(0))
        };
        if !own.is_empty() {
            let missing: Vec<String> = own.iter().map(|one| format!("custom -> '$.\"{}\"' IS NULL", one.id)).collect();
            // The sound is part of what a criterion can be about.
            let mut query = db.prepare(&format!(
                "SELECT video.id FROM video JOIN reading ON reading.video = video.id
                 WHERE status = 'scored' AND ({}) AND NOT EXISTS (SELECT 1 FROM job WHERE kind = 'sound' AND subject = video.id AND tries < 4)
                     AND NOT EXISTS (SELECT 1 FROM job WHERE kind = 'score' AND subject = video.id AND state = 'running')
                 ORDER BY score DESC, video.n LIMIT {OWN}", missing.join(" OR ")))?;
            let ids = query.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
            if !ids.is_empty() && !rests("own", ids.first())? {
                return Ok(Some(Batch::Own(ids)));
            }
        }
        // Those that will be scored again get it with their new score.
        let mut query = db.prepare(&format!("SELECT id FROM video WHERE status = 'scored' AND common_view IS NULL AND claims_checked = 1 ORDER BY score DESC, n LIMIT {VIEWS}"))?;
        let ids = query.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok((!ids.is_empty() && !rests("view", ids.first())?).then_some(Batch::Views(ids)))
    })
}

async fn rate(sift: &Sift, ids: &[String]) -> Result<(), Stop> {
    let own = sift.own_criteria()?;
    let mut lines = Vec::new();
    for (n, id) in ids.iter().enumerate() {
        let Some(video) = load(sift, id)? else { continue };
        let sound: Value = sift.store.read(|db| db.query_row("SELECT sound FROM reading WHERE video = ?1", [id], |row| json(row, "sound")))?;
        let transcript = video.transcript.unwrap_or_default();
        let sample: Vec<&str> = transcript.iter().skip(transcript.len() / 3).take(40).map(|(_, _, text)| text.as_str()).collect();
        let sample: String = sample.join(" ").chars().take(900).collect();
        lines.push(line_of(&json!({
            "n": n, "title": video.title_en.unwrap_or(video.title), "channel": video.channel, "minutes": (video.duration / 60.0).round(), "published": video.published,
            "presentation": video.judgement["presentation"], "summary": video.judgement["summary"], "verdict": video.judgement["verdict"], "stance": video.judgement["stance_note"],
            "visual_quality": video.levels.get("visuals"), "calm": video.levels.get("calm"), "music_loudness": sound["music"], "sound_effects_per_minute": sound["perMinute"],
            "transcript_sample": sample,
        })));
    }
    let list: Vec<String> = own.iter().enumerate().map(|(n, one)| format!("{n}: {}", one.text)).collect();
    let answer = sift.ask(&ai::OWN, format!("Criteria:\n{}\n\nVideos:\n{}", list.join("\n"), lines.join("\n")), Vec::new(), None, false).await?.value;
    let rated: BTreeMap<u64, &Value> = answer["videos"].as_array().into_iter().flatten().filter_map(|one| Some((one["n"].as_u64()?, &one["criteria"]))).collect();
    if !rated.keys().any(|n| (*n as usize) < ids.len()) {
        return Err(Stop::Failed("The answer rated no video".into()));
    }
    sift.store.write(|db| {
        for (n, id) in ids.iter().enumerate() {
            // One that the answer left out is asked for again.
            let Some(rated) = rated.get(&(n as u64)) else { continue };
            for (c, one) in own.iter().enumerate() {
                let found = rated.as_array().into_iter().flatten().find(|rating| rating["c"].as_u64() == Some(c as u64));
                let value = json!({"match": found.and_then(|one| one["match"].as_f64()).unwrap_or(0.0).clamp(0.0, 100.0), "note": found.and_then(|one| one["note"].as_str()).unwrap_or_default()});
                db.execute("UPDATE reading SET custom = json_set(custom, ?2, json(?3)) WHERE video = ?1", params![id, format!("$.\"{}\"", one.id), value.to_string()])?;
            }
        }
        Ok(())
    })?;
    Ok(())
}

async fn compare(sift: &Sift, ids: &[String]) -> Result<(), Stop> {
    let mut lines = Vec::new();
    for (n, id) in ids.iter().enumerate() {
        let Some(video) = load(sift, id)? else { continue };
        let claims: Vec<&Value> = video.reading.iter().flat_map(|reading| reading["claims"].as_array().into_iter().flatten()).map(|claim| &claim["claim"]).collect();
        lines.push(line_of(&json!({
            "n": n, "topic": video.topic, "title": video.title_en.unwrap_or(video.title), "summary": video.judgement["summary"], "verdict": video.judgement["verdict"],
            "stance": video.judgement["stance"], "stance_note": video.judgement["stance_note"], "claims": claims,
        })));
    }
    let prompt = format!("The viewer reads: {}\n\n{}", reads(&sift.settings.now().languages), lines.join("\n"));
    let answer = sift.ask(&ai::VIEW, prompt, Vec::new(), None, false).await?.value;
    let views: Vec<(&String, &Value)> = answer["views"].as_array().into_iter().flatten().filter_map(|one| Some((ids.get(one["n"].as_u64()? as usize)?, one))).collect();
    if views.is_empty() {
        return Err(Stop::Failed("The answer compared no video".into()));
    }
    sift.store.write(|db| {
        for (id, view) in views {
            db.execute("UPDATE video SET common_view = ?2, common_view_note = ?3 WHERE id = ?1", params![id, view["common_view"].as_str(), view["common_view_note"].as_str()])?;
        }
        Ok(())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(many: usize, text: &str) -> Vec<Line> {
        (0..many).map(|at| (at as f64 * 10.0, 10.0, text.to_string())).collect()
    }

    #[test]
    fn a_long_transcript_is_read_in_five_passages() {
        let (text, read) = transcript(&lines(6, "word"), Some("en"));
        assert_eq!((text.as_str(), read), ("[0] word word word\n[30] word word word", 100.0));
        assert_eq!(transcript(&lines(3, "字"), Some("zh")).0, "[0] 字字字");
        let (text, read) = transcript(&lines(9000, &"x".repeat(100)), Some("en"));
        assert_eq!(text.matches("[... part omitted ...]").count(), 4);
        assert!(text.chars().count() <= LONGEST + 200, "{}", text.chars().count());
        assert!(text.starts_with("[0] ") && text.contains("\n[89970] "), "it holds the start and the end");
        assert!((45.0..55.0).contains(&read), "{read}");
    }

    #[test]
    fn sections_begin_at_lines() {
        let answer = json!([{"at": 31, "name": "Later", "summary": "", "worth": 80}, {"at": 4, "name": "First", "summary": "", "worth": 50}, {"at": 33, "name": "The same line"}, {"at": 900, "name": "After the end"}]);
        let found = sections(&answer, &lines(10, "word"), 100.0);
        assert_eq!(found.iter().map(|one| (one["at"].as_f64().unwrap(), one["name"].as_str().unwrap())).collect::<Vec<_>>(), [(0.0, "First"), (30.0, "Later")]);
    }
}

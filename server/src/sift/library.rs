//! The lists of videos.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;
use std::time::Instant;

use axum::extract::Query;
use axum::http::HeaderMap;
use axum::{Extension, Json};
use rusqlite::types::Value as Sql;
use rusqlite::{params_from_iter, Connection, OptionalExtension, Row};
use serde::Deserialize;
use serde_json::{json, Value};

use super::points::{self, Judged, Own};
use super::routes::{On, Refused};
use super::settings::Settings;
use super::store::json;
use super::{clock, queue, Sift};

/// How many of the best videos For you chooses from, and how many it shows.
const CHOICE: usize = 300;
const SHOWN: usize = 100;
/// In For you, one place in so many is for a video that disagrees with the
/// common view and has at least this score.
const DIFFERENT: usize = 5;
const DIFFERENT_FROM: f64 = 60.0;
/// The most one request returns.
const PAGE: usize = 100;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Wanted {
    view: String,
    filter: String,
    sort: String,
    q: String,
    topic: Option<i64>,
    creator: Option<String>,
    days: Option<i64>,
    offset: usize,
    limit: Option<usize>,
    /// These videos only, with commas between their IDs. Nothing else applies.
    ids: String,
}

impl Wanted {
    pub fn of_creator(key: String) -> Self {
        Self { creator: Some(key), limit: Some(PAGE), ..Self::default() }
    }
}

/// A page of a list: how many there are, and the IDs of those on it.
struct Page {
    total: usize,
    ids: Vec<String>,
    /// The reasons of those that For you shows for their different view.
    different: BTreeMap<String, String>,
}

pub async fn list(Extension(sift): On, Query(wanted): Query<Wanted>) -> Result<(HeaderMap, Json<Value>), Refused> {
    let began = Instant::now();
    let answer = answer(&sift, &wanted)?;
    let mut headers = HeaderMap::new();
    if let Ok(timing) = format!("db;dur={:.2}", began.elapsed().as_secs_f64() * 1000.0).parse() {
        headers.insert("server-timing", timing);
    }
    Ok((headers, Json(answer)))
}

pub fn answer(sift: &Sift, wanted: &Wanted) -> Result<Value, Refused> {
    let limit = wanted.limit.unwrap_or(30).clamp(1, PAGE);
    let page = match wanted.view.as_str() {
        _ if !wanted.ids.is_empty() => these(sift, wanted)?,
        "forYou" => for_you(sift, wanted, limit)?,
        "" | "all" if wanted.sort == "order" => in_order(sift, wanted, limit)?,
        "" | "all" | "library" => found(sift, wanted, limit)?,
        other => return Err(Refused::bad(format!("{other} is not a list"))),
    };
    let mut items = cards(sift, &page.ids)?;
    for item in &mut items {
        if let Some(reason) = item["id"].as_str().and_then(|id| page.different.get(id)) {
            item["differentView"] = json!({"reason": reason});
        }
    }
    Ok(json!({"total": page.total, "items": items}))
}

/// The videos that were asked for by ID, without those that no longer exist.
fn these(sift: &Sift, wanted: &Wanted) -> Result<Page, String> {
    let ids: Vec<String> = sift.store.read(|db| {
        let mut known = db.prepare_cached("SELECT id FROM video WHERE id = ?1")?;
        wanted.ids.split(',').take(PAGE).filter_map(|id| known.query_row([id], |row| row.get(0)).optional().transpose()).collect()
    })?;
    Ok(Page { total: ids.len(), ids, different: BTreeMap::new() })
}

/// The queue in the order in which it is scored.
fn in_order(sift: &Sift, wanted: &Wanted, limit: usize) -> Result<Page, String> {
    let ids = queue::order(sift)?;
    Ok(Page { total: ids.len(), ids: ids.into_iter().skip(wanted.offset).take(limit).collect(), different: BTreeMap::new() })
}

/// The conditions of a list, and the values in them.
#[derive(Default)]
struct Where {
    parts: Vec<String>,
    values: Vec<Sql>,
}

impl Where {
    fn add(&mut self, part: impl Into<String>, value: impl Into<Sql>) {
        self.parts.push(part.into());
        self.values.push(value.into());
    }

    fn text(&self) -> String {
        if self.parts.is_empty() { "TRUE".into() } else { self.parts.join(" AND ") }
    }
}

/// The condition that a title or the channel contains `text`, as it is written.
fn containing(conditions: &mut Where, text: &str) {
    if text.chars().count() >= 3 {
        return conditions.add("video.n IN (SELECT rowid FROM video_text WHERE video_text MATCH ?)", format!("\"{}\"", text.replace('"', "\"\"")));
    }
    // The index knows three characters or more.
    let pattern = format!("%{}%", text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    conditions.add("(ifnull(title, '') || char(10) || ifnull(title_en, '') || char(10) || ifnull(channel, '')) LIKE ? ESCAPE '\\'", pattern);
}

fn found(sift: &Sift, wanted: &Wanted, limit: usize) -> Result<Page, Refused> {
    let mut conditions = Where::default();
    let library = wanted.view == "library";
    let (from, order) = if library {
        match wanted.filter.as_str() {
            "" | "saved" => ("viewer JOIN video ON video.id = viewer.video AND viewer.saved IS NOT NULL", "viewer.saved DESC"),
            "continue" => ("viewer JOIN video ON video.id = viewer.video AND viewer.position IS NOT NULL AND viewer.watched IS NULL", "viewer.seen DESC"),
            "watched" => ("viewer JOIN video ON video.id = viewer.video AND viewer.watched IS NOT NULL", "viewer.watched DESC"),
            other => return Err(Refused::bad(format!("{other} is not a list of the library"))),
        }
    } else {
        match wanted.filter.as_str() {
            "" => {}
            status @ ("scored" | "queued" | "failed" | "notQueued") => conditions.add("status = ?", status.to_string()),
            other => return Err(Refused::bad(format!("{other} is not a status"))),
        }
        ("video", match wanted.sort.as_str() {
            "" | "score" => "score DESC, video.n",
            "date" => "published DESC, video.n",
            "added" => "found DESC, video.n",
            other => return Err(Refused::bad(format!("{other} is not an order"))),
        })
    };
    if let Some(topic) = wanted.topic {
        conditions.add("topic = ?", topic);
    }
    if let Some(creator) = &wanted.creator {
        conditions.add("creator = ?", creator.clone());
    }
    if let Some(days) = wanted.days.filter(|days| *days > 0) {
        conditions.add("published >= ?", sift.clock.day(days));
    }
    let text = wanted.q.trim();
    if !text.is_empty() {
        containing(&mut conditions, text);
    }
    // Without a search the numbers are known without counting.
    let known = !library && wanted.creator.is_none() && text.is_empty() && wanted.days.is_none_or(|days| days <= 0);
    let offset = wanted.offset;
    Ok(sift.store.read(|db| {
        let total = if known {
            let mut tally = Where::default();
            if !wanted.filter.is_empty() {
                tally.add("status = ?", wanted.filter.clone());
            }
            if let Some(topic) = wanted.topic {
                tally.add("topic = ?", topic);
            }
            db.query_row(&format!("SELECT ifnull(sum(count), 0) FROM tally WHERE {}", tally.text()), params_from_iter(&tally.values), |row| row.get::<_, i64>(0))?
        } else {
            db.query_row(&format!("SELECT count(*) FROM {from} WHERE {}", conditions.text()), params_from_iter(&conditions.values), |row| row.get(0))?
        };
        let mut query = db.prepare_cached(&format!("SELECT video.id FROM {from} WHERE {} ORDER BY {order} LIMIT {limit} OFFSET {offset}", conditions.text()))?;
        let ids = query.query_map(params_from_iter(&conditions.values), |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(Page { total: total as usize, ids, different: BTreeMap::new() })
    })?)
}

/// A scored video that For you can show.
#[derive(Clone, Debug, Default)]
struct Good {
    id: String,
    score: f64,
    channel: Option<String>,
    topic: Option<i64>,
    subject: Option<String>,
    title: String,
    stance: Option<String>,
    /// Why it disagrees with the common view, when it does.
    disagrees: Option<String>,
}

/// What For you never shows: watched, disliked, or in a language that the
/// user does not understand and not translated yet.
const USABLE: &str = "status = 'scored' AND ifnull(subtitle_status, 'done') = 'done'
    AND NOT EXISTS (SELECT 1 FROM viewer WHERE viewer.video = video.id AND (viewer.watched IS NOT NULL OR viewer.rating < 0))";

fn for_you(sift: &Sift, wanted: &Wanted, limit: usize) -> Result<Page, Refused> {
    let mut conditions = Where { parts: vec![USABLE.into()], ..Where::default() };
    if let Some(topic) = wanted.topic {
        conditions.add("topic = ?", topic);
    }
    if let Some(days) = wanted.days.filter(|days| *days > 0) {
        conditions.add("published >= ?", sift.clock.day(days));
    }
    if !wanted.q.trim().is_empty() {
        containing(&mut conditions, wanted.q.trim());
    }
    let (best, topics) = sift.store.read(|db| {
        let pool = |more: &str, most: usize| -> rusqlite::Result<Vec<Good>> {
            let mut query = db.prepare_cached(&format!(
                "SELECT video.id, score, creator, topic, subject, ifnull(title_en, title), stance, CASE WHEN common_view = 'disagrees' THEN ifnull(common_view_note, '') END
                 FROM video WHERE {} {more} ORDER BY score DESC, video.n LIMIT {most}", conditions.text()))?;
            let rows = query.query_map(params_from_iter(&conditions.values), |row| Ok(Good {
                id: row.get(0)?, score: row.get::<_, Option<f64>>(1)?.unwrap_or_default(), channel: row.get(2)?, topic: row.get(3)?, subject: row.get(4)?,
                title: row.get(5)?, stance: row.get(6)?, disagrees: row.get(7)?,
            }))?;
            rows.collect()
        };
        let mut best = pool("", CHOICE)?;
        for more in pool(&format!("AND common_view = 'disagrees' AND score >= {DIFFERENT_FROM}"), SHOWN / DIFFERENT)? {
            if !best.iter().any(|one| one.id == more.id) {
                best.push(more);
            }
        }
        let topics = db.prepare_cached("SELECT id, name FROM topic")?.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<BTreeMap<i64, String>>>()?;
        Ok((best, topics))
    })?;
    let (chosen, different) = with_different_views(varied(best, &topics));
    let ids: Vec<String> = chosen.into_iter().take(SHOWN).map(|one| one.id).collect();
    Ok(Page { total: ids.len(), ids: ids.into_iter().skip(wanted.offset).take(limit).collect(), different })
}

/// Words that say nothing about what a video is about.
const COMMON: &str = "the and for with from that this what why how who are was were its into about does not you your his her their our has have will can all new full part episode version interview documentary explained lecture professor history analysis";

fn key(of: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    hasher.finish()
}

/// The pairs of neighbouring words that both tell what a title is about.
/// `topic` is the name of its topic in lower case.
fn pairs(title: &str, topic: &str) -> Vec<u64> {
    static LEFT_OUT: LazyLock<HashSet<&str>> = LazyLock::new(|| COMMON.split(' ').collect());
    let title = title.to_lowercase();
    let words: Vec<&str> = title.split(|letter: char| !letter.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).collect();
    let tells = |word: &str| word.len() >= 3 && !LEFT_OUT.contains(word) && !topic.contains(word);
    let telling: Vec<bool> = words.iter().map(|word| tells(word)).collect();
    let mut pairs: Vec<u64> = (1..words.len()).filter(|&at| telling[at - 1] && telling[at]).map(|at| key(&words[at - 1..=at])).collect();
    pairs.sort_unstable();
    pairs.dedup();
    pairs
}

/// The best first, but not one after the other of the same creator, subject,
/// story or standpoint.
fn varied(best: Vec<Good>, topics: &BTreeMap<i64, String>) -> Vec<Good> {
    struct Left {
        worth: f64,
        channel: Option<u64>,
        /// The subject and the standpoint, each within its topic.
        subject: Option<u64>,
        side: Option<u64>,
        pairs: Vec<u64>,
        /// The last chosen video that tells the same story.
        same_story_as: Option<usize>,
    }
    let topics: BTreeMap<i64, String> = topics.iter().map(|(id, name)| (*id, name.to_lowercase())).collect();
    let mut left: Vec<Left> = best.iter().map(|good| Left {
        worth: good.score,
        channel: good.channel.as_ref().map(key),
        subject: good.topic.zip(good.subject.as_ref()).map(key),
        side: good.topic.zip(good.stance.as_ref().filter(|stance| matches!(stance.as_str(), "favourable" | "critical"))).map(key),
        pairs: pairs(&good.title, good.topic.and_then(|topic| topics.get(&topic)).map_or("", String::as_str)),
        same_story_as: None,
    }).collect();
    let mut telling: HashMap<u64, Vec<usize>> = HashMap::new();
    for (at, one) in left.iter().enumerate() {
        for pair in &one.pairs {
            telling.entry(*pair).or_default().push(at);
        }
    }
    let mut waiting: Vec<usize> = (0..left.len()).collect();
    let better = |left: &[Left], one: usize, other: usize| left[one].worth > left[other].worth;
    let mut order = Vec::with_capacity(left.len());
    let mut first = (0..waiting.len()).reduce(|first, at| if better(&left, at, first) { at } else { first });
    // Nobody sees what comes after the shown ones, so that stays in order.
    while let Some(at) = first.filter(|_| order.len() < SHOWN) {
        let next = waiting.remove(at);
        order.push(next);
        for pair in std::mem::take(&mut left[next].pairs) {
            for &other in &telling[&pair] {
                if left[other].same_story_as != Some(next) {
                    left[other].same_story_as = Some(next);
                    left[other].worth -= 12.0;
                }
            }
        }
        let (channel, subject, side) = (left[next].channel, left[next].subject, left[next].side);
        first = None;
        for (at, &index) in waiting.iter().enumerate() {
            let other = &mut left[index];
            if channel.is_some() && other.channel == channel {
                other.worth -= 5.0;
            }
            if subject.is_some() && other.subject == subject {
                other.worth -= 8.0;
            }
            if side.is_some() && other.side == side {
                other.worth -= 2.0;
            }
            if first.is_none_or(|first| better(&left, index, waiting[first])) {
                first = Some(at);
            }
        }
    }
    waiting.sort_by(|one, other| left[*other].worth.total_cmp(&left[*one].worth));
    order.extend(waiting);
    let mut best: Vec<Option<Good>> = best.into_iter().map(Some).collect();
    order.into_iter().filter_map(|at| best[at].take()).collect()
}

/// Give one place in five to a video that disagrees with the common view, as
/// long as there are any. Returns the reasons of those that got one.
fn with_different_views(order: Vec<Good>) -> (Vec<Good>, BTreeMap<String, String>) {
    let mut order: std::collections::VecDeque<Good> = order.into();
    let differs = |one: &Good| one.disagrees.is_some() && one.score >= DIFFERENT_FROM;
    let mut shown: Vec<Good> = Vec::new();
    let mut reasons = BTreeMap::new();
    while !order.is_empty() {
        let mut five: Vec<Good> = order.drain(..order.len().min(DIFFERENT)).collect();
        if !five.iter().any(differs) {
            if let Some(at) = order.iter().position(differs) {
                let moved = order.remove(at);
                order.push_front(five.pop().unwrap_or_default());
                five.extend(moved);
            }
        }
        if let Some(one) = five.iter().find(|one| differs(one)) {
            reasons.insert(one.id.clone(), one.disagrees.clone().unwrap_or_default());
        }
        shown.extend(five);
    }
    (shown, reasons)
}

/// The title as the user reads it: in English unless they can read the original.
pub fn title_for(settings: &Settings, title: String, english: Option<String>, language: Option<&str>) -> String {
    title_en(settings, &title, english, language).unwrap_or(title)
}

/// The title in English, unless the user can read the title as it is.
fn title_en(settings: &Settings, title: &str, title_en: Option<String>, language: Option<&str>) -> Option<String> {
    let indian = |letter: char| ('\u{900}'..='\u{d7f}').contains(&letter);
    // Letters that only Urdu has.
    let urdu = |letter: char| "ٹڈڑںےھ".contains(letter);
    let readable = language.is_some_and(|language| language != "en" && settings.understands(language)) && !title.contains(indian);
    title_en.filter(|english| !readable && english != title && !(settings.understands("ur") && title.contains(urdu)))
}

/// What a list and a page both show of a video.
const COLUMNS: &str = "video.*, viewer.rating, viewer.saved, viewer.watched, viewer.position, topic.name AS topic_name, creator.rating AS creator_rating,
    reading.levels, reading.custom, reading.sound, reading.judgement ->> 'verdict' AS verdict, reading.judgement ->> 'summary' AS summary, reading.judgement ->> 'ai_use' AS ai_use, reading.judgement ->> 'ai_confidence' AS ai_confidence,
    (SELECT state = 'running' FROM job WHERE kind = 'score' AND subject = video.id) AS scoring
    FROM video LEFT JOIN viewer ON viewer.video = video.id LEFT JOIN topic ON topic.id = video.topic LEFT JOIN creator ON creator.key = video.creator LEFT JOIN reading ON reading.video = video.id";

/// The points of a scored video.
fn judged(row: &Row) -> rusqlite::Result<Judged> {
    Ok(Judged {
        levels: json(row, "levels")?, sound: json(row, "sound")?, own: json(row, "custom")?, published: row.get("published")?,
        creator: row.get::<_, Option<f64>>("creator_rating")?.unwrap_or_default(),
    })
}

fn card(row: &Row, settings: &Settings, own: &[Own], now: f64) -> rusqlite::Result<Value> {
    let (title, language): (String, Option<String>) = (row.get("title")?, row.get("language")?);
    let status: String = row.get("status")?;
    let mut card = json!({
        "id": row.get::<_, String>("id")?, "site": row.get::<_, String>("site")?,
        "titleEn": title_en(settings, &title, row.get("title_en")?, language.as_deref()), "title": title, "language": language,
        "channel": row.get::<_, Option<String>>("channel")?, "creator": row.get::<_, Option<String>>("creator")?,
        "duration": row.get::<_, f64>("duration")?.round() as i64, "published": row.get::<_, Option<String>>("published")?, "views": row.get::<_, Option<i64>>("views")?, "thumb": row.get::<_, Option<String>>("thumb")?,
        "topic": row.get::<_, Option<String>>("topic_name")?, "subject": row.get::<_, Option<String>>("subject")?,
        "error": row.get::<_, Option<String>>("error")?, "score": row.get::<_, Option<f64>>("score")?, "scoring": row.get::<_, Option<bool>>("scoring")?.unwrap_or_default(),
        "rating": row.get::<_, Option<i64>>("rating")?.unwrap_or_default(), "saved": row.get::<_, Option<f64>>("saved")?.is_some(),
        "watched": row.get::<_, Option<f64>>("watched")?.is_some(), "position": row.get::<_, Option<f64>>("position")?,
        "subtitleStatus": row.get::<_, Option<String>>("subtitle_status")?, "claimsChecked": row.get::<_, bool>("claims_checked")?,
        "verdict": row.get::<_, Option<String>>("verdict")?, "summary": row.get::<_, Option<String>>("summary")?, "aiUse": row.get::<_, Option<String>>("ai_use")?, "aiConfidence": row.get::<_, Option<f64>>("ai_confidence")?,
        "differentView": null,
    });
    if status == "scored" {
        let points = points::score(&judged(row)?, &settings.criteria, own, now);
        let telling = |name: &str| matches!(name, "ai" | "music" | "effects" | "relevance" | "creator");
        card["points"] = points.points.iter().filter(|(name, points)| telling(name) && points.abs() >= 1.0).map(|(name, points)| (name.clone(), json!(points))).collect::<serde_json::Map<_, _>>().into();
        card["own"] = points.own.iter().filter(|(_, points)| points.abs() >= 1.0)
            .filter_map(|(id, points)| Some(json!({"text": own.iter().find(|one| one.id == *id)?.text, "points": points}))).collect();
    }
    card["status"] = json!(status);
    Ok(card)
}

fn cards(sift: &Sift, ids: &[String]) -> Result<Vec<Value>, String> {
    let (settings, own, now) = (sift.settings.now(), sift.own_criteria()?, sift.clock.now());
    sift.store.read(|db| {
        let mut query = db.prepare_cached(&format!("SELECT {COLUMNS} WHERE video.id = ?1"))?;
        ids.iter().map(|id| query.query_row([id], |row| card(row, &settings, &own, now))).collect()
    })
}

/// The uploader's names of chapters or parts, in English when translated.
fn named(names: Vec<(f64, String)>, english: &BTreeMap<String, String>) -> Value {
    names.into_iter().map(|(at, name)| {
        let at = if at.fract() == 0.0 { json!(at as i64) } else { json!(at) };
        json!({"at": at, "start": at, "name": english.get(&name).unwrap_or(&name)})
    }).collect()
}

/// Everything about one video.
pub fn whole(db: &Connection, id: &str, settings: &Settings, own: &[Own], now: f64) -> rusqlite::Result<Value> {
    let english = db.prepare_cached("SELECT name, text FROM heading WHERE video = ?1")?
        .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<BTreeMap<String, String>>>()?;
    db.query_row(&format!("SELECT reading.sections, reading.claims, reading.sources, reading.judgement, reading.provider, reading.model, reading.effort, reading.date, transcript.source AS transcript_source,
            (SELECT error FROM job WHERE kind = 'score' AND subject = video.id AND state = 'waiting') AS new_error, (SELECT asked FROM job WHERE kind = 'score' AND subject = video.id) AS asked,
            creator.reputation, creator.scored AS creator_scored, {COLUMNS} LEFT JOIN transcript ON transcript.video = video.id WHERE video.id = ?1"), [id], |row| {
        let mut video = card(row, settings, own, now)?;
        let judgement: Value = json(row, "judgement")?;
        let status = video["status"].as_str() == Some("scored");
        let parts: Vec<(f64, f64, String, i64)> = json(row, "parts")?;
        let parts = named(parts.into_iter().map(|(at, _, name, _)| (at, name)).collect(), &english);
        let sections: Vec<Value> = json(row, "sections")?;
        let chapters = match sections.is_empty() {
            false => json!(sections),
            true if parts.as_array().is_some_and(|parts| !parts.is_empty()) => parts.clone(),
            true => named(json(row, "chapters")?, &english),
        };
        for (name, value) in [
            ("claims", json!(json::<Vec<Value>>(row, "claims")?)), ("chapters", chapters), ("parts", parts), ("sources", json!(json::<Vec<Value>>(row, "sources")?)), ("soundReport", json::<Value>(row, "sound")?),
            ("subtitleError", json!(row.get::<_, Option<String>>("subtitle_error")?)), ("transcriptSource", json!(row.get::<_, Option<String>>("transcript_source")?)),
            ("foundBy", json!(row.get::<_, String>("found_by")?)), ("asked", json!(row.get::<_, Option<f64>>("asked")?.is_some())), ("rescoreError", json!(row.get::<_, Option<String>>("new_error")?.filter(|_| status))),
            ("creatorReputation", json!(row.get::<_, Option<f64>>("reputation")?)), ("creatorScored", json!(row.get::<_, Option<i64>>("creator_scored")?)),
        ] {
            video[name] = value;
        }
        for (name, from) in [
            ("stance", "stance"), ("stanceNote", "stance_note"), ("sourcesNote", "sources_note"), ("reasoningNote", "reasoning_note"), ("presentation", "presentation"),
            ("speaker", "speaker"), ("aiEvidence", "ai_evidence"), ("stockPhrases", "stock_phrases"), ("read", "read"),
        ] {
            video[name] = judgement[from].clone();
        }
        if !video["aiEvidence"].is_array() {
            video["aiEvidence"] = json!([]);
        }
        if !status {
            return Ok(video);
        }
        let judged = judged(row)?;
        let points = points::score(&judged, &settings.criteria, own, now);
        video["criteria"] = points.points.iter().map(|(name, points)| json!({"name": name, "points": points, "level": judged.levels.get(name)})).collect();
        video["own"] = points.own.iter().filter_map(|(id, points)| {
            Some(json!({"id": id, "text": own.iter().find(|one| one.id == *id)?.text, "points": points, "note": judged.own.get(id)?.note}))
        }).collect();
        let view: Option<String> = row.get("common_view")?;
        video["commonView"] = match view.filter(|view| view != "none") {
            Some(view) => json!({"view": view, "reason": row.get::<_, Option<String>>("common_view_note")?}),
            None => Value::Null,
        };
        video["scoredBy"] = json!({
            "provider": row.get::<_, Option<String>>("provider")?, "model": row.get::<_, Option<String>>("model")?, "effort": row.get::<_, Option<String>>("effort")?,
            "date": row.get::<_, Option<f64>>("date")?.map(clock::stamp),
        });
        Ok(video)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good(id: &str, score: f64) -> Good {
        Good { id: id.into(), score, title: id.into(), ..Good::default() }
    }

    fn ids(list: &[Good]) -> Vec<&str> {
        list.iter().map(|one| one.id.as_str()).collect()
    }

    #[test]
    fn the_same_story_comes_later() {
        let story = |id: &str, title: &str, score| Good { title: title.into(), topic: Some(1), ..good(id, score) };
        let list = vec![story("a", "Rice farm strike", 90.0), story("b", "Inside the rice farm vote", 89.0), story("c", "Steel towns", 80.0)];
        assert_eq!(ids(&varied(list.clone(), &BTreeMap::new())), ["a", "c", "b"]);
        // The words of the topic itself do not make two videos the same story.
        assert_eq!(ids(&varied(list, &BTreeMap::from([(1, "Rice farm".into())]))), ["a", "b", "c"]);
        // Nor do two words that are apart in the title, or the start of a word of the topic.
        let list = vec![story("a", "Artemis II astronauts return", 90.0), story("b", "What Artemis astronauts eat", 89.0), story("c", "Steel towns", 80.0)];
        assert_eq!(ids(&varied(list, &BTreeMap::new())), ["a", "b", "c"]);
        let list = vec![story("a", "Robot arms at work", 90.0), story("b", "Why robot arms fail", 89.0), story("c", "Steel towns", 80.0)];
        assert_eq!(ids(&varied(list, &BTreeMap::from([(1, "Robotics".into())]))), ["a", "b", "c"]);
    }

    #[test]
    fn a_different_view_gets_one_place_in_five() {
        let mut list: Vec<Good> = (0..12).map(|at| good(&format!("{at}"), 99.0 - at as f64)).collect();
        list.push(Good { disagrees: Some("Why".into()), ..good("other", 65.0) });
        list.push(Good { disagrees: Some("Why".into()), ..good("weak", 40.0) });
        let (list, reasons) = with_different_views(list);
        assert_eq!(ids(&list), ["0", "1", "2", "3", "other", "4", "5", "6", "7", "8", "9", "10", "11", "weak"]);
        assert_eq!(reasons.into_keys().collect::<Vec<_>>(), ["other"]);
    }

    #[test]
    fn a_title_the_user_can_read_stays_alone() {
        let settings = Settings { languages: vec!["en".into(), "ur".into(), "hi".into()], ..Settings::default() };
        let english = |title: &str, language: &str| title_en(&settings, title, Some("In English".into()), Some(language));
        assert_eq!(english("价格上涨", "zh"), Some("In English".into()));
        assert_eq!(english("کراچی میں کیا ہے", "ur"), None);
        assert_eq!(english("दिल्ली", "hi"), Some("In English".into()));
    }
}

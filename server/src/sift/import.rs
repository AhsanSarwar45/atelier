//! The import from the old Sift app.
//!
//! Its folder is only read, and may be in use: the database is copied first,
//! and the copy is opened. Everything is added in one transaction, or nothing
//! is. A later import adds what is new and changes nothing that is there.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::{Extension, Json};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row, Transaction};
use serde_json::{json, Map, Value};

use super::points::{self, Judged, Match, Own, Range};
use super::routes::{Answer, On, Refused};
use super::settings::{self, Settings};
use super::store::json;
use super::{queue, switch, tells, videos::Line, Sift, What};

const DATABASE: &str = "sift.db";
/// The IDs that the topics and criteria of the old app have here.
const MOVED: &str = "imported";
/// How far a computed score may be from the stored one: both are rounded.
const CLOSE: f64 = 0.1;
const DAY: f64 = 86400.0;

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Moved {
    topics: BTreeMap<i64, i64>,
    criteria: BTreeMap<String, i64>,
}

pub async fn import(Extension(sift): On) -> Answer {
    let folder = switch::old_app().filter(|folder| folder.join(DATABASE).is_file()).ok_or_else(|| Refused::missing("The old app's database"))?;
    let copy = Copy::of(&folder, &sift.folder).map_err(|error| format!("The old app's database could not be copied: {error}"))?;
    let old = copy.open().map_err(|error| format!("Couldn't read the old app's database: {error}"))?;
    let result = all(&sift, &old).map_err(|why| if why == super::store::CLOSED { why.into() } else { Refused::conflict(why) });
    drop(old);
    let counts = result?;
    sift.refresh_creators()?;
    for what in [What::Settings, What::Topics, What::Videos] {
        sift.tell(what);
    }
    sift.stir();
    Ok(Json(counts))
}

/// A copy of the old database in a folder that is removed afterwards.
struct Copy(PathBuf);

impl Copy {
    fn of(from: &Path, own: &Path) -> std::io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let copy = Self(own.join(format!("import-{}", NEXT.fetch_add(1, Ordering::Relaxed))));
        let names = ["", "-wal", "-journal"].map(|more| format!("{DATABASE}{more}"));
        let state = || names.each_ref().map(|name| std::fs::metadata(from.join(name)).ok().map(|file| (file.len(), file.modified().ok())));
        for _ in 0..20 {
            let _ = std::fs::remove_dir_all(&copy.0);
            std::fs::create_dir_all(&copy.0)?;
            let before = state();
            for (name, _) in names.iter().zip(&before).filter(|(_, file)| file.is_some()) {
                std::fs::copy(from.join(name), copy.0.join(name))?;
            }
            // The old app may have written meanwhile.
            if state() == before {
                return Ok(copy);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(std::io::Error::other("the old app is writing to it"))
    }

    fn open(&self) -> rusqlite::Result<Connection> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let db = Connection::open_with_flags(self.0.join(DATABASE), flags)?;
        db.query_row("PRAGMA quick_check", [], |row| row.get::<_, String>(0)).and_then(|state| match state.as_str() {
            "ok" => Ok(()),
            _ => Err(rusqlite::Error::InvalidQuery),
        })?;
        Ok(db)
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What the points of the old app were made of.
struct Before {
    criteria: BTreeMap<String, Range>,
    /// With the IDs they have here.
    own: Vec<Own>,
    ids: BTreeMap<String, i64>,
    ratings: BTreeMap<String, i64>,
}

fn all(sift: &Sift, old: &Connection) -> Result<Value, String> {
    let now = sift.clock.now();
    let before: Option<Moved> = sift.store.kept(MOVED)?;
    let average = super::creators::average(sift)?;
    let chosen = settings_of(old).map_err(|error| error.to_string())?;
    // The settings of the old app replace those here once.
    let next = match before {
        None => sift.settings.with(&changes(&chosen))?,
        Some(_) => (*sift.settings.now()).clone(),
    };
    let (counts, next) = sift.store.change(|db| {
        let unread = |error: rusqlite::Error| format!("The old app's database: {error}");
        let first = before.is_none();
        let mut moved = before.unwrap_or_default();
        let topics = topics(db, old, &mut moved, now).map_err(unread)?;
        let own = own_criteria(db, &chosen, &mut moved, first, now).map_err(unread)?;
        let mut criteria = points::defaults();
        criteria.extend(serde_json::from_value::<BTreeMap<String, Range>>(known(&chosen["criteria"])).unwrap_or_default());
        let ratings = old.prepare("SELECT key, rating FROM creators").and_then(|mut query| query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()).map_err(unread)?;
        let sum = Before { criteria, own, ids: moved.criteria.clone(), ratings };
        let mut added: BTreeMap<String, i64> = BTreeMap::from([("youtube".into(), 0), ("bilibili".into(), 0)]);
        let mut query = old.prepare("SELECT * FROM videos ORDER BY found, rowid").map_err(unread)?;
        let mut rows = query.query([]).map_err(unread)?;
        while let Some(row) = rows.next().map_err(unread)? {
            if let Some(site) = video(db, row, &moved, &sum, &next, now)? {
                *added.entry(site).or_default() += 1;
            }
        }
        queue::trim_in(db, average, now).map_err(unread)?;
        settings::keep(db, &next)?;
        let text = serde_json::to_string(&moved).map_err(|error| error.to_string())?;
        db.execute("INSERT INTO setting VALUES (?1, ?2) ON CONFLICT DO UPDATE SET value = excluded.value", (MOVED, text)).map_err(unread)?;
        Ok((json!({"youtube": added["youtube"], "bilibili": added["bilibili"], "topics": topics}), next))
    })?;
    sift.settings.replace(next);
    Ok(counts)
}

/// The settings that were ever changed in the old app.
fn settings_of(old: &Connection) -> rusqlite::Result<Value> {
    let mut query = old.prepare("SELECT key, value FROM settings")?;
    let rows = query.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
    let all: Map<String, Value> = rows.collect::<rusqlite::Result<Vec<_>>>()?.into_iter().filter_map(|(key, value)| Some((key, serde_json::from_str(&value).ok()?))).collect();
    Ok(all.into())
}

/// Only the criteria that Sift has.
fn known(criteria: &Value) -> Value {
    criteria.as_object().into_iter().flatten().filter(|(name, _)| points::known(name)).map(|(name, range)| (name.clone(), range.clone())).collect::<Map<_, _>>().into()
}

/// The settings that the old app used, which has its defaults only in its code.
/// Those of the points and the ad segments are the same here.
fn changes(chosen: &Value) -> Value {
    let same = Settings::default();
    let mut used = json!({
        "criteria": points::defaults(), "languages": ["en", "hi", "pa", "ur"], "interval_minutes": 60, "daily_limit": 120, "sponsorblock": same.segments,
    });
    settings::merge(&mut used, &json!({"criteria": known(&chosen["criteria"]), "sponsorblock": chosen["sponsorblock"].as_object().cloned().unwrap_or_default()}));
    for name in ["languages", "interval_minutes", "daily_limit"] {
        if !chosen[name].is_null() {
            used[name] = chosen[name].clone();
        }
    }
    json!({"criteria": used["criteria"], "languages": used["languages"], "searchMinutes": used["interval_minutes"], "dailyLimit": used["daily_limit"], "segments": used["sponsorblock"]})
}

/// Add the topics with their search phrases, and tell how many are new.
fn topics(db: &Transaction, old: &Connection, moved: &mut Moved, now: f64) -> rusqlite::Result<usize> {
    let mut count = 0;
    let mut query = old.prepare("SELECT id, name, notes, enabled, created FROM topics ORDER BY id")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let (id, name): (i64, String) = (row.get(0)?, row.get(1)?);
        if moved.topics.contains_key(&id) {
            continue;
        }
        let same: Option<i64> = db.query_row("SELECT id FROM topic WHERE name = ?1 COLLATE NOCASE", [&name], |row| row.get(0)).optional()?;
        if let Some(same) = same {
            moved.topics.insert(id, same);
            continue;
        }
        db.execute("INSERT INTO topic (name, notes, enabled, created) VALUES (?1, ?2, ?3, ?4)",
            params![name, row.get::<_, String>(2)?, row.get::<_, bool>(3)?, row.get::<_, Option<f64>>(4)?.unwrap_or(now)])?;
        let here = db.last_insert_rowid();
        let mut phrases = old.prepare_cached("SELECT platform, ifnull(subject, ''), text, angle, runs, last_run FROM queries WHERE topic_id = ?1 AND platform IN ('youtube', 'bilibili')")?;
        let mut phrases = phrases.query([id])?;
        while let Some(phrase) = phrases.next()? {
            let (site, subject): (String, String) = (phrase.get(0)?, phrase.get(1)?);
            let subject = if subject.is_empty() { &name } else { &subject };
            let last: f64 = phrase.get(5)?;
            db.execute("INSERT OR IGNORE INTO phrase (topic, site, subject, text, kind, runs, last_run) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![here, site, subject, phrase.get::<_, String>(2)?, phrase.get::<_, String>(3)?, phrase.get::<_, i64>(4)?, last])?;
            if last > 0.0 {
                db.execute("INSERT INTO searched VALUES (?1, ?2, ?3) ON CONFLICT DO UPDATE SET at = max(at, excluded.at)", params![here, site, last])?;
            }
        }
        moved.topics.insert(id, here);
        count += 1;
    }
    Ok(count)
}

/// Add the user's own criteria once, and return those of the old app.
fn own_criteria(db: &Transaction, chosen: &Value, moved: &mut Moved, first: bool, now: f64) -> rusqlite::Result<Vec<Own>> {
    let mut all = Vec::new();
    for one in chosen["custom"].as_array().into_iter().flatten() {
        let (Some(id), Some(text), Some(points)) = (one["id"].as_str(), one["text"].as_str(), one["points"].as_f64()) else { continue };
        if first && !moved.criteria.contains_key(id) {
            let same: Option<i64> = db.query_row("SELECT id FROM criterion WHERE text = ?1 COLLATE NOCASE", [text], |row| row.get(0)).optional()?;
            let here = match same {
                Some(same) => same,
                None => {
                    db.execute("INSERT INTO criterion (text, points, created) VALUES (?1, ?2, ?3)", params![text, points, now])?;
                    db.last_insert_rowid()
                }
            };
            moved.criteria.insert(id.into(), here);
        }
        // One that was added there later is only needed to check the scores.
        let here = moved.criteria.get(id).map_or_else(|| id.to_string(), i64::to_string);
        all.push(Own { id: here, text: text.into(), points });
    }
    Ok(all)
}

/// Add one video, unless it is here already, and return its site.
fn video(db: &Transaction, row: &Row, moved: &Moved, before: &Before, settings: &Settings, now: f64) -> Result<Option<String>, String> {
    let unread = |error: rusqlite::Error| format!("The old app's database: {error}");
    let site: String = row.get("platform").map_err(unread)?;
    let prefix = match site.as_str() {
        "youtube" => "yt",
        "bilibili" => "bl",
        _ => return Ok(None),
    };
    let old: String = row.get("id").map_err(unread)?;
    let id = format!("{prefix}:{}", old.strip_prefix(&format!("{prefix}:")).unwrap_or(&old));
    if super::sources::Site::of(&id).is_none() || db.prepare_cached("SELECT 1 FROM video WHERE id = ?1").and_then(|mut query| query.exists([&id])).map_err(unread)? {
        return Ok(None);
    }
    let there: Option<i64> = row.get("topic_id").map_err(unread)?;
    let topic = there.and_then(|topic| moved.topics.get(&topic)).copied();
    // The topic may have been deleted here since the first import.
    let topic = topic.filter(|topic| db.prepare_cached("SELECT 1 FROM topic WHERE id = ?1").and_then(|mut query| query.exists([topic])).unwrap_or(false));
    if there.is_some() && topic.is_none() {
        return Ok(None);
    }
    let analysis: Option<Value> = row.get::<_, Option<String>>("analysis").map_err(unread)?.and_then(|text| serde_json::from_str(&text).ok());
    let status: String = row.get("status").map_err(unread)?;
    let analysis = analysis.filter(|analysis| status == "done" && analysis.is_object());
    let title: String = row.get("title").map_err(unread)?;
    let judged = analysis.as_ref().map(|analysis| judged(row, analysis, before)).transpose().map_err(unread)?;
    let score: Option<f64> = row.get("score").map_err(unread)?;
    if let (Some(judged), Some(score)) = (&judged, score) {
        let analysed = row.get::<_, Option<f64>>("analysed").map_err(unread)?.unwrap_or(now);
        // The old app counted a video's age from midnight in the computer's time zone.
        let then = points::score(judged, &before.criteria, &before.own, analysed - DAY).total;
        let today = points::score(judged, &before.criteria, &before.own, now + DAY).total;
        if score < then.min(today) - CLOSE || score > then.max(today) + CLOSE {
            return Err(format!("“{title}” ({id}) has the score {score} in the old app, and {today} here. Nothing was imported."));
        }
    }
    add(db, row, &id, &site, topic, &title, analysis.as_ref().zip(judged), settings, now).map_err(unread)?;
    Ok(Some(site))
}

fn judged(row: &Row, analysis: &Value, before: &Before) -> rusqlite::Result<Judged> {
    let mut levels: BTreeMap<String, f64> = super::scoring::RATINGS.into_iter().filter_map(|name| Some((name.to_string(), analysis[name].as_f64()?))).collect();
    levels.insert("ai".into(), points::ai_level(analysis["ai_use"].as_str().unwrap_or("none"), analysis["ai_confidence"].as_f64().unwrap_or_default()));
    let own = analysis["custom"].as_object().into_iter().flatten().filter_map(|(id, one)| {
        let one: Match = serde_json::from_value(one.clone()).ok()?;
        Some((before.ids.get(id).map_or_else(|| id.clone(), i64::to_string), one))
    }).collect();
    let creator: Option<String> = row.get("creator")?;
    Ok(Judged {
        levels, own, sound: serde_json::from_value(analysis["sound"].clone()).ok(), published: row.get("published")?,
        creator: creator.and_then(|key| before.ratings.get(&key)).copied().unwrap_or(0) as f64,
    })
}

#[allow(clippy::too_many_arguments)]
fn add(db: &Transaction, row: &Row, id: &str, site: &str, topic: Option<i64>, title: &str, analysed: Option<(&Value, Judged)>, settings: &Settings, now: f64) -> rusqlite::Result<()> {
    let text = |name: &str| row.get::<_, Option<String>>(name);
    let number = |name: &str| row.get::<_, Option<f64>>(name);
    let channel = text("channel_id")?.filter(|channel| !channel.is_empty()).map(|channel| format!("{}:{channel}", &id[..2]));
    let (found, scored, language) = (number("found")?.unwrap_or(now), number("analysed")?, text("language")?);
    let status = match (&analysed, text("status")?.as_deref()) {
        (Some(_), _) => "scored",
        (None, Some("failed")) => "failed",
        // The best of each topic stay in the queue.
        _ if topic.is_some() => "queued",
        _ => "notQueued",
    };
    let lines: Vec<Line> = json(row, "transcript")?;
    let subtitles: Vec<Line> = json(row, "subtitles")?;
    let done = matches!(text("subtitle_status")?.as_deref(), Some("ready" | "done")) && !subtitles.is_empty();
    let foreign = !lines.is_empty() && language.as_deref().is_some_and(|language| !settings.understands(language));
    let mut start = 0.0;
    let parts: Vec<Value> = json::<Vec<(i64, f64, String)>>(row, "parts")?.into_iter().map(|(number, seconds, name)| {
        let part = json!([start, seconds, name, number]);
        start += seconds;
        part
    }).collect();
    let score = number("score")?.or_else(|| analysed.as_ref().map(|(_, judged)| points::score(judged, &settings.criteria, &[], now).total));
    db.prepare_cached(
        "INSERT INTO video (id, site, topic, subject, title, title_en, channel, creator, duration, published, views, thumb, language, status, error, score, promise, found, found_by, scored,
             subtitle_status, parts)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, 'import', ?19, ?20, ?21)")?
        .execute(params![
            id, site, topic, text("subject")?, title, text("title_en")?.filter(|english| !english.is_empty() && english != title), text("channel")?, channel.or(text("creator")?),
            number("duration")?.unwrap_or_default(), text("published")?, row.get::<_, Option<i64>>("views")?, text("thumb")?, language, status, text("error")?.filter(|_| status == "failed"),
            score.filter(|_| status == "scored"), number("priority")?.unwrap_or_default().clamp(0.0, 100.0), found, scored.filter(|_| status == "scored"),
            if done { Some("done") } else if foreign && status == "scored" { Some("waiting") } else { None }, (parts.len() > 1).then(|| json!(parts).to_string()),
        ])?;
    let at = scored.unwrap_or(found);
    let (rating, saved): (i64, bool) = (row.get("feedback")?, row.get("saved")?);
    let (watched, position) = (number("watched")?, number("position")?);
    if rating != 0 || saved || watched.is_some() || position.is_some() {
        db.prepare_cached("INSERT INTO viewer (video, rating, rated, saved, watched, position, seen) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?
            .execute(params![id, rating.signum(), (rating != 0).then_some(at), saved.then_some(at), watched, position, number("position_at")?.or(watched)])?;
    }
    if !lines.is_empty() {
        db.prepare_cached("INSERT INTO transcript (video, description, language, source, lines) VALUES (?1, ?2, ?3, ?4, ?5)")?
            .execute(params![id, text("description")?.unwrap_or_default(), language, text("transcript_source")?, json!(lines).to_string()])?;
    }
    if done {
        let places: BTreeMap<i64, usize> = lines.iter().enumerate().rev().map(|(n, line)| ((line.0 * 1000.0) as i64, n)).collect();
        for (n, (at, _, english)) in subtitles.iter().enumerate() {
            // Most have one for each line. Others are found by their time.
            let n = if subtitles.len() == lines.len() { Some(n) } else { places.get(&((at * 1000.0) as i64)).copied() };
            if let Some(n) = n {
                db.prepare_cached("INSERT OR IGNORE INTO translation VALUES (?1, ?2, ?3)")?.execute(params![id, n as i64, english])?;
            }
        }
        for (name, english) in json::<BTreeMap<String, String>>(row, "headings")? {
            db.prepare_cached("INSERT INTO heading VALUES (?1, ?2, ?3)")?.execute(params![id, name, english])?;
        }
    }
    let Some((analysis, judged)) = analysed else { return Ok(()) };
    let mut judgement = analysis.clone();
    if let Some(all) = judgement.as_object_mut() {
        for left_out in ["sections", "claims", "source_list", "sound", "custom", "sources_note", "common_view", "common_view_note"] {
            all.remove(left_out);
        }
        let words: Vec<&str> = lines.iter().map(|(_, _, text)| text.as_str()).collect();
        let (density, found) = tells::count(&words.join(" "), language.as_deref().unwrap_or("en"));
        all.insert("stock_phrases".into(), json!({"density": density, "found": found.into_iter().map(|(name, many)| (name.to_string(), json!(many))).collect::<Map<_, _>>()}));
    }
    let own: BTreeMap<_, _> = judged.own.into_iter().filter(|(id, _)| id.parse::<i64>().is_ok()).collect();
    db.prepare_cached("INSERT INTO reading (video, levels, custom, sections, claims, sources, judgement, sound, date) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)")?
        .execute(params![
            id, json!(judged.levels).to_string(), json!(own).to_string(), analysis["sections"].to_string(), claims(&analysis["claims"]).to_string(), sources(&analysis["source_list"]).to_string(),
            judgement.to_string(), analysis["sound"].is_object().then(|| sound(&analysis["sound"]).to_string()), scored,
        ])?;
    Ok(())
}

/// The claims without the old app's check, which took the word of the media.
/// They are checked again when the video is scored again.
fn claims(old: &Value) -> Value {
    old.as_array().into_iter().flatten().cloned().map(|mut claim| {
        if let Some(all) = claim.as_object_mut() {
            all.remove("check");
        }
        if claim["support"] == "wrong" {
            claim["support"] = json!("none");
        }
        claim
    }).collect()
}

/// The sources with the types they have here, and without the old app's
/// opinion of who can be trusted. It did not record what makes a source a
/// primary one, so when that is unsure the type is not one of those.
fn sources(old: &Value) -> Value {
    old.as_array().into_iter().flatten().cloned().map(|mut source| {
        let kind = match source["type"].as_str().unwrap_or_default() {
            "document_or_data" => "document",
            "first_hand" => "first_hand",
            "research" => "not_peer_reviewed",
            "independent_expert" | "think_tank" | "advocacy" => "opinion",
            "unnamed" => "unnamed",
            _ => "report",
        };
        source["type"] = json!(kind);
        if let Some(all) = source.as_object_mut() {
            all.remove("trust");
        }
        source
    }).collect()
}

/// A sound report with the names it has here.
fn sound(report: &Value) -> Value {
    let mut report = report.clone();
    let rename = |one: &mut Value| {
        for (old, new) in [("music_db", "musicDb"), ("per_minute", "perMinute")] {
            if let Some((all, value)) = one.as_object_mut().and_then(|all| all.remove(old).map(|value| (all, value))) {
                all.insert(new.into(), value);
            }
        }
    };
    rename(&mut report);
    report["clips"].as_array_mut().into_iter().flatten().for_each(rename);
    report
}

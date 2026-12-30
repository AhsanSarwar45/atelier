//! Finding videos: the searches of every topic, and the first look at the titles.

use std::collections::BTreeMap;
use std::sync::Arc;

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use super::ai::{self, Stop};
use super::jobs::Ended;
use super::queue::{self, MOST};
use super::settings::Part;
use super::sources::limiter::{Ask, Turn};
use super::sources::{bilibili, rutube, youtube, ytdlp, Row, Site, Trouble};
use super::{Sift, What};

/// How far back each search of a topic looks, in days, one after the other.
const SPANS: [Option<u32>; 4] = [Some(365), Some(31), None, Some(31)];
/// Phrases of one search of a topic on one site.
const PHRASES: usize = 3;
/// Uploads of a creator are looked for this far back, in days.
const UPLOADS: i64 = 90;
const DAY: f64 = 86400.0;
/// What a video is worth that could not be sorted.
pub const PLAIN: f64 = 40.0;
/// Titles looked at in one request.
const BATCH: usize = 50;

impl Site {
    /// Phrases of the first search of a topic.
    fn first_phrases(self) -> usize {
        match self {
            Site::YouTube => 10,
            Site::Bilibili | Site::RuTube => 5,
        }
    }

    /// Creators whose uploads are looked at in one search of a topic.
    fn creators(self) -> usize {
        match self {
            Site::YouTube => 4,
            Site::Bilibili | Site::RuTube => 1,
        }
    }
}

struct Phrase {
    id: i64,
    subject: String,
    text: String,
    runs: i64,
}

/// Search one site for every topic, for as long as Sift is enabled.
pub async fn search(sift: Arc<Sift>, site: Site) {
    if site == Site::YouTube {
        sift.downloads.wait(&ytdlp::PROGRAMS).await;
    }
    let mut bell = sift.bell.subscribe();
    loop {
        bell.borrow_and_update();
        match sift.report_error("the next search", next_topic(&sift, site)).flatten() {
            Some((topic, first)) => {
                if let Err(error) = search_topic(&sift, site, topic, first).await {
                    tracing::warn!("Sift: a search on {} ended: {error}", site.title());
                    sift.clock.sleep(60.0).await;
                }
            }
            None => sift.wait(&mut bell, 60.0).await,
        }
    }
}

/// The topic that has waited longest, and whether the user is waiting for it.
fn next_topic(sift: &Sift, site: Site) -> Result<Option<(i64, bool)>, String> {
    let every = f64::from(sift.settings.now().search_minutes) * 60.0;
    // 0 minutes: never by itself.
    let due = if every > 0.0 { sift.clock.now() - every } else { 0.0 };
    sift.store.read(|db| {
        db.query_row(
            "SELECT topic.id, ifnull(searched.at, 0) FROM topic LEFT JOIN searched ON searched.topic = topic.id AND searched.site = ?1
             WHERE enabled AND ifnull(searched.at, 0) <= ?2 AND EXISTS (SELECT 1 FROM phrase WHERE phrase.topic = topic.id AND phrase.site = ?1)
             ORDER BY ifnull(searched.at, 0), topic.created, topic.id LIMIT 1",
            (site.name(), due), |row| Ok((row.get(0)?, row.get::<_, f64>(1)? == 0.0))).optional()
    })
}

/// Note what a site's answer says about the requests to come.
pub(super) fn heard<T>(sift: &Sift, site: Site, answer: Result<T, Trouble>) -> Result<T, Trouble> {
    if sift.limiter(site).heard(&sift.clock, &sift.store, &answer) {
        sift.tell(What::Status);
        sift.stir();
    }
    answer
}

/// Search a site for a topic when it is its turn. Nothing is searched when the
/// topic was paused or deleted, or got another plan, while this waited.
async fn searched(sift: &Sift, site: Site, turn: Turn, topic: i64, phrase: Option<i64>, request: impl std::future::Future<Output = Result<Vec<Row>, Trouble>>) -> Result<Option<Result<Vec<Row>, Trouble>>, String> {
    sift.limiter(site).turn(&sift.clock, &sift.store, turn, Ask::Search).await;
    let wanted: bool = sift.store.read(|db| {
        db.query_row(
            "SELECT EXISTS (SELECT 1 FROM topic JOIN phrase ON phrase.topic = topic.id WHERE topic.id = ?1 AND enabled AND phrase.id = ifnull(?2, phrase.id))",
            (topic, phrase), |row| row.get(0))
    })?;
    if !wanted {
        return Ok(None);
    }
    let found = heard(sift, site, request.await);
    if found.is_ok() {
        tracing::info!("Sift: {} was searched", site.title());
    }
    Ok(Some(found))
}

async fn search_topic(sift: &Sift, site: Site, topic: i64, first: bool) -> Result<(), String> {
    let turn = if first { Turn::First } else { Turn::Background };
    // New videos of good creators first: they are the most likely to be good.
    for (key, own, name) in pick_creators(sift, site, topic)? {
        let Some(found) = searched(sift, site, turn, topic, None, async {
            match site {
                Site::YouTube => youtube::uploads(sift, &own).await,
                Site::Bilibili => bilibili::uploads(sift, &name, &own).await,
                Site::RuTube => rutube::uploads(sift, &own).await,
            }
        }).await? else { return Ok(()) };
        let now = sift.clock.now();
        sift.store.write(|db| db.execute("UPDATE creator SET looked = ?2 WHERE key = ?1", (key, now)))?;
        match found {
            Ok(mut rows) => {
                let since = sift.clock.day(UPLOADS);
                rows.retain(|row| row.published.as_ref().is_none_or(|published| *published >= since));
                add(sift, site, topic, None, &rows, "uploads")?;
            }
            Err(Trouble::Video(_)) => {}
            Err(_) => return Ok(()),
        }
    }
    let phrases = pick_phrases(sift, site, topic)?;
    for phrase in phrases {
        let days = SPANS[phrase.runs as usize % SPANS.len()];
        let Some(found) = searched(sift, site, turn, topic, Some(phrase.id), async {
            match site {
                Site::YouTube => youtube::search(sift, &phrase.text, days).await,
                Site::Bilibili => bilibili::search(sift, &phrase.text, days).await,
                Site::RuTube => rutube::search(sift, &phrase.text, days).await,
            }
        }).await? else { return Ok(()) };
        let now = sift.clock.now();
        sift.store.write(|db| db.execute("UPDATE phrase SET runs = runs + 1, last_run = ?2 WHERE id = ?1", (phrase.id, now)))?;
        match found {
            Ok(rows) => add(sift, site, topic, Some(&phrase.subject), &rows, "search")?,
            Err(Trouble::Video(why)) => tracing::info!("Sift: a search on {} found nothing: {why}", site.title()),
            // The rest of this search waits until the site answers again.
            Err(why) => {
                tracing::info!("Sift: {} was not searched: {}", site.title(), why.text());
                sift.clock.sleep(5.0).await;
                return Ok(());
            }
        }
    }
    let now = sift.clock.now();
    sift.store.write(|db| {
        // A topic that was deleted meanwhile has no row to keep.
        db.execute("INSERT INTO searched SELECT id, ?2, ?3 FROM topic WHERE id = ?1 ON CONFLICT DO UPDATE SET at = excluded.at", (topic, site.name(), now))
    })?;
    sift.tell(What::Topics);
    sift.stir();
    Ok(())
}

/// The phrases of this search: each for another subject, the least searched first.
fn pick_phrases(sift: &Sift, site: Site, topic: i64) -> Result<Vec<Phrase>, String> {
    sift.store.read(|db| {
        let ran: usize = db.query_row("SELECT count(*) FROM phrase WHERE topic = ?1 AND site = ?2 AND runs > 0", (topic, site.name()), |row| row.get(0))?;
        let known: bool = db.query_row("SELECT EXISTS (SELECT 1 FROM video WHERE topic = ?1 AND site = ?2)", (topic, site.name()), |row| row.get(0))?;
        let many = if known && ran == 0 { PHRASES } else { PHRASES.max(site.first_phrases().saturating_sub(ran)) };
        let mut query = db.prepare(
            "SELECT id, subject, text, runs FROM phrase WHERE topic = ?1 AND site = ?2
             ORDER BY runs, sum(runs) OVER (PARTITION BY subject), last_run, random()")?;
        let phrases = query.query_map((topic, site.name()), |row| Ok(Phrase { id: row.get(0)?, subject: row.get(1)?, text: row.get(2)?, runs: row.get(3)? }))?;
        let mut picked: Vec<Phrase> = Vec::new();
        for phrase in phrases {
            let phrase = phrase?;
            if picked.len() < many && !picked.iter().any(|one| one.subject == phrase.subject) {
                picked.push(phrase);
            }
        }
        Ok(picked)
    })
}

/// Creators of a topic whose new uploads are looked for: (key, own ID, name).
fn pick_creators(sift: &Sift, site: Site, topic: i64) -> Result<Vec<(String, String, String)>, String> {
    let average = super::creators::average(sift)?;
    let since = sift.clock.now() - DAY;
    let rows: Vec<(String, String)> = sift.store.read(|db| {
        let mut query = db.prepare(
            "SELECT key, name FROM creator WHERE site = ?1 AND ai_scripts = 0 AND rating >= 0 AND (reputation >= ?2 + 2 OR rating > 0) AND looked < ?3
                 AND EXISTS (SELECT 1 FROM video WHERE creator = creator.key AND status = 'scored' AND topic = ?4)
             ORDER BY looked, reputation DESC, key LIMIT ?5")?;
        let rows = query.query_map(params![site.name(), average, since, topic, site.creators() as i64], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    })?;
    // The old app knew some Bilibili creators only by their name, not by their number.
    let own = |key: &str| Site::of(key).map(|(_, own)| own.to_string()).filter(|own| site != Site::Bilibili || own.bytes().all(|byte| byte.is_ascii_digit()));
    Ok(rows.into_iter().filter_map(|(key, name)| Some((key.clone(), own(&key)?, name))).collect())
}

/// Keep what a search found. A video that is known already stays as it is.
fn add(sift: &Sift, site: Site, topic: i64, subject: Option<&str>, rows: &[Row], by: &str) -> Result<(), String> {
    let now = sift.clock.now();
    let new = sift.store.write(|db| {
        if !db.query_row("SELECT count(*) FROM topic WHERE id = ?1", [topic], |row| row.get::<_, bool>(0))? {
            return Ok(0);
        }
        // A full queue takes a new video once its title was looked at.
        let queued = || db.query_row("SELECT ifnull(sum(count), 0) FROM tally WHERE topic = ?1 AND status = 'queued'", [topic], |row| row.get::<_, usize>(0));
        let mut new = 0;
        for row in rows {
            let id = site.id(&row.own);
            if Site::of(&id).is_none() || row.title.trim().is_empty() {
                continue;
            }
            let creator = row.creator.as_deref().map(|own| site.id(own));
            new += db.execute(
                "INSERT INTO video (id, site, topic, subject, title, channel, creator, duration, published, views, thumb, status, found, found_by)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?14, ?12, ?13) ON CONFLICT (id) DO NOTHING",
                params![id, site.name(), topic, subject, row.title, row.channel, creator, row.duration, row.published, row.views, row.thumb, now, by, if queued()? < MOST { "queued" } else { "notQueued" }])?;
            db.execute(
                "UPDATE video SET published = ifnull(published, ?2), views = ifnull(?3, views), creator = ifnull(creator, ?4) WHERE id = ?1
                     AND (published IS NULL AND ?2 IS NOT NULL OR ?3 > ifnull(views, 0) OR creator IS NULL AND ?4 IS NOT NULL)",
                params![id, row.published, row.views, creator])?;
        }
        Ok(new)
    })?;
    if new > 0 {
        sift.tell(What::Videos);
        sift.tell(What::Topics);
        sift.stir();
    }
    Ok(())
}

/// The first look at the titles of new videos, three batches at once.
pub async fn sort(sift: Arc<Sift>) {
    sift.work(3, |sift, busy: Vec<Vec<i64>>| Box::pin(async move {
        let batch = sift.report_error("the next titles", next_batch(&sift, &busy))?;
        (!batch.is_empty() && sift.ready(Part::Sorting, false).await).then_some(batch)
    }), |sift, batch| Box::pin(async move {
        let subject = batch[0].to_string();
        let ended = async {
            sift.job_starts("sort", &subject)?;
            let result = look_at(&sift, &batch).await;
            if let Ended::Failed(why) = sift.job_ends("sort", &subject, &result)? {
                tracing::warn!("Sift: titles were not sorted: {why}");
                let (average, now) = (super::creators::average(&sift)?, sift.clock.now());
                sift.store.write(|db| {
                    for n in &batch {
                        db.execute("UPDATE video SET promise = ?2, status = CASE status WHEN 'notQueued' THEN 'queued' ELSE status END WHERE n = ?1 AND promise IS NULL", (n, PLAIN))?;
                    }
                    db.execute("DELETE FROM job WHERE kind = 'sort' AND subject = ?1", [&subject])?;
                    queue::trim_in(db, average, now)
                })?;
            }
            Ok::<_, String>(())
        };
        sift.report_error("the first look at titles", ended.await);
        sift.tell(What::Videos);
        sift.tell(What::Topics);
        sift.stir();
    })).await;
}

fn next_batch(sift: &Sift, busy: &[Vec<i64>]) -> Result<Vec<i64>, String> {
    let now = sift.clock.now();
    sift.store.read(|db| {
        let mut query = db.prepare(
            "SELECT n, topic FROM video WHERE status IN ('queued', 'notQueued') AND promise IS NULL AND topic IN (SELECT id FROM topic WHERE enabled) ORDER BY topic, n")?;
        let mut rows = query.query([])?;
        let (mut batch, mut of) = (Vec::new(), None);
        while let Some(row) = rows.next()? {
            let (n, topic): (i64, i64) = (row.get(0)?, row.get(1)?);
            if busy.iter().any(|batch| batch.contains(&n)) {
                continue;
            }
            if batch.len() == BATCH || of.is_some_and(|of| of != topic) {
                break;
            }
            of = Some(topic);
            batch.push(n);
        }
        let waits: bool = match batch.first() {
            Some(n) => db.query_row("SELECT count(*) FROM job WHERE kind = 'sort' AND subject = ?1 AND not_before > ?2", (n.to_string(), now), |row| row.get(0))?,
            None => false,
        };
        Ok(if waits { Vec::new() } else { batch })
    })
}

async fn look_at(sift: &Sift, batch: &[i64]) -> Result<(), Stop> {
    let settings = sift.settings.now();
    let (head, subjects, lines) = sift.store.read(|db| {
        let topic: i64 = db.query_row("SELECT topic FROM video WHERE n = ?1", [batch[0]], |row| row.get(0))?;
        let (name, notes): (String, String) = db.query_row("SELECT name, notes FROM topic WHERE id = ?1", [topic], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut query = db.prepare("SELECT subject FROM phrase WHERE topic = ?1 GROUP BY subject ORDER BY min(id)")?;
        let subjects = query.query_map([topic], |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        let mut lines = Vec::new();
        let mut query = db.prepare("SELECT title, channel, duration, views FROM video WHERE n = ?1")?;
        for (n, video) in batch.iter().enumerate() {
            let line = query.query_row([video], |row| {
                let minutes = (row.get::<_, f64>(2)? / 6.0).round() / 10.0;
                Ok(json!({"n": n, "title": row.get::<_, String>(0)?, "channel": row.get::<_, Option<String>>(1)?, "minutes": minutes, "views": row.get::<_, Option<i64>>(3)?}))
            }).optional()?;
            lines.extend(line.map(|line| line_of(&line)));
        }
        let notes = if notes.is_empty() { "none".into() } else { notes };
        Ok((format!("Topic: {name}\nNotes: {notes}"), subjects, lines))
    })?;
    let list: Vec<String> = subjects.iter().enumerate().map(|(n, name)| format!("{n}: {name}")).collect();
    let prompt = format!("The viewer reads: {}\n{head}\nSubjects:\n{}\n\n{}", reads(&settings.languages), list.join("\n"), lines.join("\n"));
    let answer = sift.ask(&ai::SORT, prompt, Vec::new(), None, false).await?.value;
    let looks: BTreeMap<usize, &Value> = answer["videos"].as_array().into_iter().flatten().filter_map(|one| Some((one["n"].as_u64()? as usize, one))).collect();
    if looks.keys().filter(|n| **n < batch.len()).count() * 2 < batch.len() {
        return Err(Stop::Failed("The answer left out most of the videos".into()));
    }
    let (average, now) = (super::creators::average(sift)?, sift.clock.now());
    sift.store.write(|db| {
        for (n, video) in batch.iter().enumerate() {
            let look = looks.get(&n).copied().unwrap_or(&Value::Null);
            let subject = look["subject"].as_u64().and_then(|n| subjects.get(n as usize));
            let title: Option<String> = db.query_row("SELECT title FROM video WHERE n = ?1", [video], |row| row.get(0)).optional()?;
            let english = look["title_en"].as_str().map(str::trim).filter(|english| !english.is_empty() && Some(*english) != title.as_deref());
            db.execute(
                "UPDATE video SET promise = ?2, subject = ifnull(?3, subject), title_en = ifnull(?4, title_en), different = ?5, status = CASE status WHEN 'notQueued' THEN 'queued' ELSE status END
                 WHERE n = ?1 AND promise IS NULL",
                params![video, look["promise"].as_f64().map_or(PLAIN, |promise| promise.clamp(0.0, 100.0)), subject, english, look["different"] == true])?;
        }
        queue::trim_in(db, average, now)
    })?;
    Ok(())
}

/// One line of JSON with `n` first, as the prompts describe it.
pub(super) fn line_of(line: &Value) -> String {
    let rest: Vec<String> = line.as_object().into_iter().flatten().filter(|(name, _)| *name != "n").map(|(name, value)| format!("{}: {value}", json!(name))).collect();
    format!("{{\"n\": {}, {}}}", line["n"], rest.join(", "))
}

/// The languages a user reads, in words.
pub(super) fn reads(languages: &[String]) -> String {
    let words = |code: &String| match code.as_str() {
        "en" => "English".to_string(),
        "ur" => "Urdu in Arabic or Latin letters".to_string(),
        "hi" => "Hindi in Latin letters".to_string(),
        "pa" => "Punjabi in Latin or Arabic letters".to_string(),
        other => other.to_string(),
    };
    languages.iter().map(words).collect::<Vec<_>>().join(", ")
}

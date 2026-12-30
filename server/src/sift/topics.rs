//! Topics, and the plan of what is searched for each.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Extension, Path};
use axum::Json;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

use super::ai::{self, Stop};
use super::jobs::{Ended, TRIES};
use super::routes::{Answer, On, Refused};
use super::settings::Part;
use super::sources::Site;
use super::{Sift, What};

/// Videos of a new topic that are scored whatever the daily limit is.
const HEAD_START: i64 = 8;
/// After every phrase was searched this often, a new plan is made.
const ROUNDS: i64 = 4;
/// How long a plan that failed twice waits, in seconds.
const REST: f64 = 3600.0;

#[derive(Deserialize)]
pub struct Wanted {
    name: Option<String>,
    notes: Option<String>,
    enabled: Option<bool>,
}

fn tidy(text: &str, most: usize) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(most).collect()
}

fn name_of(text: &str) -> Result<String, Refused> {
    Some(tidy(text, 80)).filter(|name| !name.is_empty()).ok_or_else(|| Refused::bad("A topic needs a name"))
}

fn is_free(db: &Connection, name: &str, except: i64) -> rusqlite::Result<bool> {
    db.query_row("SELECT count(*) = 0 FROM topic WHERE lower(name) = lower(?1) AND id <> ?2", (name, except), |row| row.get(0))
}

fn all(sift: &Sift) -> Result<Value, String> {
    sift.store.read(|db| {
        let mut subjects: BTreeMap<i64, Vec<(String, Vec<Value>)>> = BTreeMap::new();
        let mut query = db.prepare("SELECT topic, subject, site, text, kind, runs FROM phrase ORDER BY topic, id")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let (topic, subject): (i64, String) = (row.get(0)?, row.get(1)?);
            let phrase = json!({"site": row.get::<_, String>(2)?, "text": row.get::<_, String>(3)?, "kind": row.get::<_, String>(4)?, "runs": row.get::<_, i64>(5)?});
            let list = subjects.entry(topic).or_default();
            match list.iter_mut().find(|(name, _)| *name == subject) {
                Some((_, phrases)) => phrases.push(phrase),
                None => list.push((subject, vec![phrase])),
            }
        }
        let mut counts: BTreeMap<(i64, String), i64> = BTreeMap::new();
        let mut query = db.prepare("SELECT topic, status, count FROM tally")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            counts.insert((row.get(0)?, row.get(1)?), row.get(2)?);
        }
        let mut query = db.prepare(
            "SELECT id, name, notes, enabled, created,
                 (SELECT max(at) FROM searched WHERE topic = topic.id AND at > 0),
                 (SELECT error FROM job WHERE kind = 'plan' AND subject = topic.id AND tries >= ?1),
                 EXISTS (SELECT 1 FROM searched WHERE topic = topic.id AND at = 0)
             FROM topic ORDER BY created, id")?;
        let topics = query.query_map([TRIES], |row| {
            let id: i64 = row.get(0)?;
            let count = |status: &str| counts.get(&(id, status.to_string())).copied().unwrap_or(0);
            let subjects: Vec<Value> = subjects.get(&id).into_iter().flatten().map(|(name, phrases)| json!({"name": name, "phrases": phrases})).collect();
            Ok(json!({
                "id": id, "name": row.get::<_, String>(1)?, "notes": row.get::<_, String>(2)?, "enabled": row.get::<_, bool>(3)?,
                "searched": row.get::<_, Option<f64>>(5)?.map(super::clock::stamp), "error": row.get::<_, Option<String>>(6)?,
                "searching": row.get::<_, bool>(7)?, "subjects": subjects,
                "videos": {"scored": count("scored"), "queued": count("queued"), "failed": count("failed"), "notQueued": count("notQueued")},
            }))
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Value::Array(topics))
    })
}

fn one(sift: &Sift, id: i64) -> Answer {
    let topics = all(sift)?;
    topics.as_array().into_iter().flatten().find(|topic| topic["id"] == id).cloned().map(Json).ok_or_else(|| Refused::missing("This topic"))
}

pub async fn list(Extension(sift): On) -> Answer {
    Ok(Json(all(&sift)?))
}

pub fn create(sift: &Sift, name: &str, notes: &str) -> Result<i64, Refused> {
    let name = name_of(name)?;
    let notes: String = notes.trim().chars().take(1000).collect();
    let now = sift.clock.now();
    let id = sift.store.write(|db| {
        if !is_free(db, &name, 0)? {
            return Ok(None);
        }
        db.execute("INSERT INTO topic (name, notes, created, head_start) VALUES (?1, ?2, ?3, ?4)", (&name, &notes, now, HEAD_START))?;
        Ok(Some(db.last_insert_rowid()))
    })?;
    sift.tell(What::Topics);
    sift.stir();
    id.ok_or_else(|| Refused::conflict("You already have a topic with this name"))
}

pub async fn add(Extension(sift): On, Json(wanted): Json<Wanted>) -> Answer {
    let id = create(&sift, wanted.name.as_deref().unwrap_or_default(), wanted.notes.as_deref().unwrap_or_default())?;
    one(&sift, id)
}

pub async fn change(Extension(sift): On, Path(id): Path<i64>, Json(wanted): Json<Wanted>) -> Answer {
    let name = wanted.name.as_deref().map(name_of).transpose()?;
    let notes = wanted.notes.map(|notes| notes.trim().chars().take(1000).collect::<String>());
    let done = sift.store.write(|db| {
        let before: Option<(String, String)> = db.query_row("SELECT name, notes FROM topic WHERE id = ?1", [id], |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
        let Some(before) = before else { return Ok(Some(false)) };
        let after = (name.clone().unwrap_or_else(|| before.0.clone()), notes.clone().unwrap_or_else(|| before.1.clone()));
        if !is_free(db, &after.0, id)? {
            return Ok(None);
        }
        db.execute("UPDATE topic SET name = ?2, notes = ?3, enabled = ifnull(?4, enabled) WHERE id = ?1", (id, &after.0, &after.1, wanted.enabled))?;
        if after != before {
            // Another topic needs another plan.
            db.execute("DELETE FROM phrase WHERE topic = ?1", [id])?;
            db.execute("DELETE FROM searched WHERE topic = ?1", [id])?;
            db.execute("DELETE FROM job WHERE kind = 'plan' AND subject = ?1", [id.to_string()])?;
        }
        Ok(Some(true))
    })?;
    match done {
        None => return Err(Refused::conflict("You already have a topic with this name")),
        Some(false) => return Err(Refused::missing("This topic")),
        Some(true) => {}
    }
    sift.tell(What::Topics);
    sift.stir();
    one(&sift, id)
}

/// Delete a topic and what was found for it, but not the videos that were
/// scored or that the user saved.
pub async fn delete(Extension(sift): On, Path(id): Path<i64>) -> Answer {
    let gone = sift.store.write(|db| {
        db.execute(
            "DELETE FROM video WHERE topic = ?1 AND status <> 'scored'
                 AND id NOT IN (SELECT video FROM viewer WHERE saved IS NOT NULL OR rating <> 0 OR position IS NOT NULL OR watched IS NOT NULL)", [id])?;
        // One that stays can only be scored on request.
        db.execute("UPDATE video SET status = 'notQueued' WHERE topic = ?1 AND status = 'queued'", [id])?;
        db.execute("DELETE FROM job WHERE kind = 'plan' AND subject = ?1", [id.to_string()])?;
        db.execute("DELETE FROM topic WHERE id = ?1", [id])
    })?;
    if gone == 0 {
        return Err(Refused::missing("This topic"));
    }
    sift.tell(What::Topics);
    sift.tell(What::Videos);
    Ok(Json(json!({})))
}

/// Search every topic now, whatever the time since the last search is.
pub async fn search_now(Extension(sift): On) -> Answer {
    sift.store.write(|db| {
        for site in Site::ALL {
            db.execute("INSERT INTO searched SELECT id, ?1, 0 FROM topic WHERE enabled ON CONFLICT DO UPDATE SET at = 0", [site.name()])?;
        }
        Ok(())
    })?;
    sift.tell(What::Topics);
    sift.stir();
    Ok(Json(json!({})))
}

/// Make search plans, one at a time.
pub async fn plan(sift: Arc<Sift>) {
    sift.work(1, |sift, busy: Vec<i64>| Box::pin(async move {
        let now = sift.clock.now();
        let topic: Option<i64> = sift.report_error("the next search plan", sift.store.read(|db| {
            let mut query = db.prepare(
                "SELECT topic.id FROM topic LEFT JOIN job ON job.kind = 'plan' AND job.subject = topic.id
                 WHERE enabled AND ifnull(job.not_before, 0) <= ?1 AND ifnull((SELECT min(runs) FROM phrase WHERE topic = topic.id), ?2) >= ?2
                 ORDER BY EXISTS (SELECT 1 FROM phrase WHERE topic = topic.id), created, topic.id")?;
            let topics = query.query_map((now, ROUNDS), |row| row.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
            Ok(topics.into_iter().find(|topic| !busy.contains(topic)))
        }))?;
        (topic.is_some() && sift.ready(Part::Scoring, false).await).then_some(topic).flatten()
    }), |sift, topic| Box::pin(async move {
        let subject = topic.to_string();
        let ended = async {
            sift.job_starts("plan", &subject)?;
            let result = make_plan(&sift, topic).await;
            let ended = sift.job_ends("plan", &subject, &result)?;
            if matches!(ended, Ended::Failed(_)) {
                let until = sift.clock.now() + REST;
                sift.store.write(|db| db.execute("UPDATE job SET not_before = ?2 WHERE kind = 'plan' AND subject = ?1", (&subject, until)))?;
            }
            Ok::<_, String>(())
        };
        sift.report_error("a search plan", ended.await);
        sift.tell(What::Topics);
        sift.stir();
    })).await;
}

async fn make_plan(sift: &Sift, topic: i64) -> Result<(), Stop> {
    let (name, notes, current) = sift.store.read(|db| {
        let (name, notes): (String, String) = db.query_row("SELECT name, notes FROM topic WHERE id = ?1", [topic], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut query = db.prepare("SELECT subject || ': ' || text FROM phrase WHERE topic = ?1 ORDER BY id")?;
        let current = query.query_map([topic], |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok((name, notes, current))
    })?;
    let mut prompt = format!("Today: {}\nTopic: {name}\nNotes: {}", sift.clock.day(0), if notes.is_empty() { "none" } else { &notes });
    if !current.is_empty() {
        prompt += "\n\nThe current plan. Keep the names of subjects that still fit, replace up to a third, and write new phrases:\n";
        prompt += &current.join("\n");
    }
    let answer = sift.ask(&ai::PLAN, prompt, Vec::new(), None, false).await?.value;
    let mut phrases = Vec::new();
    for subject in answer["subjects"].as_array().into_iter().flatten() {
        let name = tidy(subject["name"].as_str().unwrap_or_default(), 80);
        for (key, site, kind) in [
            ("field", Site::YouTube, "field"), ("analysis", Site::YouTube, "analysis"), ("native", Site::YouTube, "native"),
            ("bilibili_field", Site::Bilibili, "field"), ("bilibili_analysis", Site::Bilibili, "analysis"),
            ("rutube_field", Site::RuTube, "field"), ("rutube_analysis", Site::RuTube, "analysis"),
        ] {
            let text = tidy(subject[key].as_str().unwrap_or_default(), 100);
            if !text.is_empty() && !name.is_empty() {
                phrases.push((site.name(), name.clone(), text, kind));
            }
        }
    }
    if phrases.is_empty() {
        return Err(Stop::Failed("The search plan had no phrases".into()));
    }
    sift.store.write(|db| {
        // The topic may be gone or renamed since.
        let same: bool = db.query_row("SELECT count(*) FROM topic WHERE id = ?1 AND name = ?2 AND notes = ?3", (topic, &name, &notes), |row| row.get(0))?;
        if same {
            db.execute("DELETE FROM phrase WHERE topic = ?1", [topic])?;
            for (site, subject, text, kind) in phrases {
                db.execute("INSERT OR IGNORE INTO phrase (topic, site, subject, text, kind) VALUES (?1, ?2, ?3, ?4, ?5)", params![topic, site, subject, text, kind])?;
            }
        }
        Ok(())
    })?;
    Ok(())
}

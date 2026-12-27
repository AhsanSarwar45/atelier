//! Notifications for very high first scores.

use rusqlite::params;
use serde_json::{json, Value};

use super::Sift;
use crate::push::{self, Note};

const DAY: f64 = 86_400.0;

/// Whether a scored video is announced is decided once: when it gets its first
/// score here, or, for a foreign one, when its translation has ended.
pub fn look(sift: &Sift) -> Result<(), String> {
    let (now, limits) = (sift.clock.now(), sift.settings.now().notifications.clone());
    let notes = sift.store.write(|db| {
        let mut query = db.prepare(
            "SELECT id, ifnull(title_en, title), ifnull(channel, ''), ifnull(score, 0) FROM video
             WHERE first_scored IS NOT NULL AND announced IS NULL AND ifnull(subtitle_status, 'done') IN ('done', 'failed') ORDER BY first_scored")?;
        let new = query.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, f64>(3)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut left = i64::from(limits.per_day) - db.query_row("SELECT count(*) FROM video WHERE announced > ?1", [now - DAY], |row| row.get::<_, i64>(0))?;
        let mut notes = Vec::new();
        for (id, title, channel, score) in new {
            let told = limits.enabled && score >= limits.from && left > 0;
            db.execute("UPDATE video SET announced = ?2 WHERE id = ?1", params![id, if told { now } else { 0.0 }])?;
            if told {
                left -= 1;
                notes.push(Note { title: titled(score, &title), body: channel, href: format!("/sift/video?id={id}"), tag: None, needs_action: false });
            }
        }
        Ok(notes)
    })?;
    if notes.is_empty() {
        return Ok(());
    }
    let database = sift.database.clone();
    sift.spawn(async move {
        let http = reqwest::Client::new();
        for note in notes {
            if let Err(error) = push::deliver(&database, &http, &note).await {
                tracing::warn!("Sift: a notification could not be sent: {error}");
            }
        }
    });
    Ok(())
}

fn titled(score: f64, title: &str) -> String {
    format!("{score:.0} points: {title}")
}

/// The notifications that were sent, the latest first.
pub fn sent(sift: &Sift) -> Result<Vec<Value>, String> {
    sift.store.read(|db| {
        let mut query = db.prepare("SELECT id, ifnull(title_en, title), ifnull(score, 0) FROM video WHERE announced > 0 ORDER BY announced DESC, first_scored DESC LIMIT 50")?;
        let rows = query.query_map([], |row| Ok(json!({"video": row.get::<_, String>(0)?, "title": titled(row.get(2)?, &row.get::<_, String>(1)?)})))?;
        rows.collect()
    })
}

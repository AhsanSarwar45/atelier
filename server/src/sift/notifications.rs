//! Notifications for very high first scores.

use rusqlite::{params, Row};
use serde_json::{json, Value};

use super::library::title_for;
use super::settings::Settings;
use super::Sift;
use crate::push::{self, Note};

const DAY: f64 = 86_400.0;

/// Whether a scored video is announced is decided once: when it gets its first
/// score here, or, for a foreign one, when its translation has ended.
pub fn look(sift: &Sift) -> Result<(), String> {
    let (now, settings) = (sift.clock.now(), sift.settings.now());
    let limits = &settings.notifications;
    let notes = sift.store.write(|db| {
        let mut query = db.prepare(
            "SELECT id, title, title_en, language, ifnull(channel, ''), ifnull(score, 0) FROM video
             WHERE first_scored IS NOT NULL AND announced IS NULL AND ifnull(subtitle_status, 'done') IN ('done', 'failed') ORDER BY first_scored")?;
        let new = query.query_map([], |row| Ok((row.get::<_, String>(0)?, title(&settings, row)?, row.get::<_, String>(4)?, row.get::<_, f64>(5)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut left = i64::from(limits.per_day) - db.query_row("SELECT count(*) FROM video WHERE announced > ?1", [now - DAY], |row| row.get::<_, i64>(0))?;
        let mut notes = Vec::new();
        for (id, title, channel, score) in new {
            let told = limits.enabled && score >= limits.from && left > 0;
            db.execute("UPDATE video SET announced = ?2 WHERE id = ?1", params![id, if told { now } else { 0.0 }])?;
            if told {
                left -= 1;
                notes.push(Note { title: titled(score, &title), body: channel, href: format!("/sift/video?id={id}"), tag: None, at: chrono::Utc::now().to_rfc3339(), kind: "video".into(), needs_action: false, in_tray: false });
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

/// The title in the columns 1 to 3: the original, the English one and the language.
fn title(settings: &Settings, row: &Row) -> rusqlite::Result<String> {
    Ok(title_for(settings, row.get(1)?, row.get(2)?, row.get::<_, Option<String>>(3)?.as_deref()))
}

fn titled(score: f64, title: &str) -> String {
    format!("{score:.0} points: {title}")
}

/// The notifications that were sent, the latest first.
pub fn sent(sift: &Sift) -> Result<Vec<Value>, String> {
    let settings = sift.settings.now();
    sift.store.read(|db| {
        let mut query = db.prepare("SELECT id, title, title_en, language, ifnull(score, 0) FROM video WHERE announced > 0 ORDER BY announced DESC, first_scored DESC LIMIT 50")?;
        let rows = query.query_map([], |row| Ok(json!({"video": row.get::<_, String>(0)?, "title": titled(row.get(4)?, &title(&settings, row)?)})))?;
        rows.collect()
    })
}

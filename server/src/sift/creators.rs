//! Scores and creators' reputations, computed again whenever something they
//! depend on changes.

use std::collections::BTreeMap;

use rusqlite::params;

use super::points::{self, Judged, Own};
use super::store::json;
use super::{Sift, What};

/// The average reputation, as the store remembers it.
const AVERAGE: &str = "average";
/// How many average videos every creator starts with.
const START: f64 = 2.0;

/// The mean merit of every scored video.
pub fn average(sift: &Sift) -> Result<f64, String> {
    Ok(sift.store.kept(AVERAGE)?.unwrap_or(50.0))
}

/// How much a video counts for its creator: half as much every two years.
fn weight(published: Option<&str>, now: f64) -> f64 {
    published.and_then(|date| super::clock::days_since(date, now)).map_or(0.7, |days| 0.5_f64.powf(days.max(0.0) / 730.0).max(0.25))
}

#[derive(Default)]
struct Creator {
    name: String,
    site: String,
    merits: f64,
    weights: f64,
    scored: i64,
    ai_scripts: i64,
    rating: i64,
    ratings: Vec<i64>,
}

struct Scored {
    n: i64,
    score: Option<f64>,
    creator: Option<String>,
    judged: Judged,
}

impl Sift {
    /// The user's own criteria.
    pub fn own_criteria(&self) -> Result<Vec<Own>, String> {
        self.store.read(|db| {
            let mut query = db.prepare("SELECT id, text, points FROM criterion ORDER BY created, id")?;
            let rows = query.query_map([], |row| Ok(Own { id: row.get::<_, i64>(0)?.to_string(), text: row.get(1)?, points: row.get(2)? }))?;
            rows.collect()
        })
    }

    /// Compute every score and reputation again, and keep what changed.
    pub fn refresh_points(&self) -> Result<(), String> {
        self.points_again(true)
    }

    /// Compute the reputations again and leave the scores as they are.
    pub fn refresh_creators(&self) -> Result<(), String> {
        self.points_again(false)
    }

    fn points_again(&self, scores: bool) -> Result<(), String> {
        let _one = self.refreshing.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (settings, own, now) = (self.settings.now(), self.own_criteria()?, self.clock.now());
        let (videos, mut creators) = self.store.read(|db| {
            let mut creators: BTreeMap<String, Creator> = BTreeMap::new();
            let mut query = db.prepare(
                "SELECT video.creator, video.site, video.channel, viewer.rating FROM viewer JOIN video ON video.id = viewer.video
                 WHERE viewer.rating <> 0 AND video.creator IS NOT NULL")?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let one = creators.entry(row.get(0)?).or_default();
                (one.site, one.name) = (row.get(1)?, row.get::<_, Option<String>>(2)?.unwrap_or_default());
                let rating: i64 = row.get(3)?;
                one.rating += rating;
                one.ratings.push(rating);
            }
            let mut query = db.prepare(
                "SELECT video.n, video.score, video.creator, video.site, video.channel, video.published, reading.levels, reading.custom, reading.sound,
                     reading.judgement ->> 'ai_use' AS ai_use, reading.judgement ->> 'ai_confidence' AS ai_confidence
                 FROM video JOIN reading ON reading.video = video.id WHERE video.status = 'scored' ORDER BY video.scored")?;
            let mut rows = query.query([])?;
            let mut videos = Vec::new();
            while let Some(row) = rows.next()? {
                let creator: Option<String> = row.get("creator")?;
                if let Some(key) = &creator {
                    let one = creators.entry(key.clone()).or_default();
                    (one.site, one.name) = (row.get("site")?, row.get::<_, Option<String>>("channel")?.unwrap_or_default());
                    one.scored += 1;
                    let machine = matches!(row.get::<_, Option<String>>("ai_use")?.as_deref(), Some("partly_verbatim" | "verbatim"));
                    one.ai_scripts += i64::from(machine && row.get::<_, Option<f64>>("ai_confidence")?.is_some_and(|sure| sure >= 60.0));
                }
                videos.push(Scored {
                    n: row.get("n")?, score: row.get("score")?, creator,
                    judged: Judged { levels: json(row, "levels")?, sound: json(row, "sound")?, own: json(row, "custom")?, published: row.get("published")?, creator: 0.0 },
                });
            }
            Ok((videos, creators))
        })?;
        let mut merits = 0.0;
        let mut changed = Vec::new();
        for video in &videos {
            let merit = points::merit(&video.judged, &settings.criteria, &own, now);
            merits += merit;
            let creator = video.creator.as_ref().and_then(|key| creators.get_mut(key));
            let rating = creator.as_ref().map_or(0, |creator| creator.rating);
            if let Some(creator) = creator {
                let weight = weight(video.judged.published.as_deref(), now);
                creator.merits += merit * weight;
                creator.weights += weight;
            }
            let judged = Judged { creator: rating as f64, ..video.judged.clone() };
            let total = points::score(&judged, &settings.criteria, &own, now).total;
            if scores && video.score != Some(total) {
                changed.push((video.n, total));
            }
        }
        let average = if videos.is_empty() { 50.0 } else { merits / videos.len() as f64 };
        for creator in creators.values_mut() {
            for rating in &creator.ratings {
                creator.merits += if *rating > 0 { 100.0 } else { 0.0 };
                creator.weights += 1.0;
            }
        }
        let tenth = |value: f64| (value * 10.0).round() / 10.0;
        self.store.write(|db| {
            for (n, total) in &changed {
                db.execute("UPDATE video SET score = ?2 WHERE n = ?1", (n, total))?;
            }
            let mut keep = db.prepare(
                "INSERT INTO creator (key, site, name, reputation, scored, ai_scripts, rating) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT DO UPDATE SET name = excluded.name, reputation = excluded.reputation, scored = excluded.scored, ai_scripts = excluded.ai_scripts, rating = excluded.rating
                 WHERE (name, reputation, scored, ai_scripts, rating) IS NOT (excluded.name, excluded.reputation, excluded.scored, excluded.ai_scripts, excluded.rating)")?;
            for (key, one) in &creators {
                let reputation = tenth((START * average + one.merits) / (START + one.weights));
                keep.execute(params![key, one.site, one.name, reputation, one.scored, one.ai_scripts, one.rating])?;
            }
            // Those whose videos and ratings are all gone.
            let mut query = db.prepare("SELECT key FROM creator WHERE scored > 0 OR rating <> 0")?;
            let keys = query.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
            for key in keys.iter().filter(|key| !creators.contains_key(*key)) {
                db.execute("UPDATE creator SET scored = 0, rating = 0, ai_scripts = 0, reputation = 0 WHERE key = ?1", [key])?;
            }
            Ok(())
        })?;
        self.store.keep(AVERAGE, &tenth(average))?;
        if !changed.is_empty() {
            self.tell(What::Videos);
        }
        Ok(())
    }
}

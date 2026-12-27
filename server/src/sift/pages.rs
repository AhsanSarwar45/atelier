//! What a page asks about one video, the creators and the user's own criteria.

use axum::extract::{Path, Query};
use axum::{Extension, Json};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

use super::routes::{Answer, On, Refused};
use super::sources::Site;
use super::{library, queue, Sift, What};

/// A video counts as watched from this share of it.
const WATCHED: f64 = 0.9;
/// The most own criteria, and the lengths one can have.
const CRITERIA: i64 = 20;
const TEXT: std::ops::RangeInclusive<usize> = 2..=160;

/// The ID in an address, when it can be one of Sift's videos.
pub fn valid(id: &str) -> Result<(), Refused> {
    Site::of(id).map(drop).ok_or_else(|| Refused::missing("This video"))
}

fn shown(sift: &Sift, id: &str) -> Answer {
    let (settings, own) = (sift.settings.now(), sift.own_criteria()?);
    let found = sift.store.read(|db| library::whole(db, id, &settings, &own, sift.clock.now()).optional())?;
    found.map(Json).ok_or_else(|| Refused::missing("This video"))
}

pub async fn video(Extension(sift): On, Path(id): Path<String>) -> Answer {
    valid(&id)?;
    shown(&sift, &id)
}

#[derive(Deserialize)]
pub struct Marks {
    rating: Option<i64>,
    saved: Option<bool>,
    watched: Option<bool>,
}

pub async fn mark(Extension(sift): On, Path(id): Path<String>, Json(marks): Json<Marks>) -> Answer {
    valid(&id)?;
    if marks.rating.is_some_and(|rating| !(-1..=1).contains(&rating)) {
        return Err(Refused::bad("A rating is -1, 0 or 1"));
    }
    let now = sift.clock.now();
    let known = sift.store.write(|db| {
        if db.query_row("SELECT 1 FROM video WHERE id = ?1", [&id], |_| Ok(())).optional()?.is_none() {
            return Ok(false);
        }
        db.execute("INSERT OR IGNORE INTO viewer (video) VALUES (?1)", [&id])?;
        if let Some(rating) = marks.rating {
            db.execute("UPDATE viewer SET rating = ?2, rated = ?3 WHERE video = ?1", params![id, rating, (rating != 0).then_some(now)])?;
        }
        if let Some(saved) = marks.saved {
            db.execute("UPDATE viewer SET saved = CASE WHEN ?2 THEN ifnull(saved, ?3) END WHERE video = ?1", params![id, saved, now])?;
        }
        if let Some(watched) = marks.watched {
            db.execute("UPDATE viewer SET watched = CASE WHEN ?2 THEN ?3 END, position = NULL WHERE video = ?1", params![id, watched, now])?;
        }
        Ok(true)
    })?;
    if !known {
        return Err(Refused::missing("This video"));
    }
    if marks.rating.is_some() {
        // The user's ratings count for every video of the creator.
        sift.refresh_points()?;
        sift.stir();
    }
    sift.tell(What::Videos);
    shown(&sift, &id)
}

#[derive(Deserialize)]
pub struct Position {
    seconds: f64,
}

/// Remember how far the user has watched.
pub async fn position(Extension(sift): On, Path(id): Path<String>, Json(at): Json<Position>) -> Answer {
    valid(&id)?;
    if !at.seconds.is_finite() || at.seconds < 0.0 {
        return Err(Refused::bad("A position is a number of seconds"));
    }
    let now = sift.clock.now();
    let watched = sift.store.write(|db| {
        let Some(duration) = db.query_row("SELECT duration FROM video WHERE id = ?1", [&id], |row| row.get::<_, f64>(0)).optional()? else { return Ok(None) };
        let watched = duration > 0.0 && at.seconds >= duration * WATCHED;
        // The first seconds are no place to go on from, and a watched video starts anew.
        let position = (at.seconds > 5.0 && !watched).then_some(at.seconds);
        db.execute(
            "INSERT INTO viewer (video, position, seen, watched) VALUES (?1, ?2, ?3, CASE WHEN ?4 THEN ?3 END)
             ON CONFLICT DO UPDATE SET position = excluded.position, seen = excluded.seen, watched = CASE WHEN ?4 THEN ?3 ELSE watched END",
            params![id, position, now, watched])?;
        Ok(Some(watched))
    })?;
    let watched = watched.ok_or_else(|| Refused::missing("This video"))?;
    sift.tell(What::Videos);
    Ok(Json(json!({"watched": watched})))
}

pub async fn score_now(Extension(sift): On, Path(id): Path<String>) -> Answer {
    valid(&id)?;
    if !queue::ask_for_score(&sift, &id)? {
        return Err(Refused::missing("This video"));
    }
    shown(&sift, &id)
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Creators {
    q: String,
    sort: String,
    offset: usize,
    limit: Option<usize>,
}

pub async fn creators(Extension(sift): On, Query(wanted): Query<Creators>) -> Answer {
    let order = match wanted.sort.as_str() {
        "" | "reputation" => "reputation DESC",
        "videos" => "creator.scored DESC, reputation DESC",
        "name" => "name COLLATE NOCASE",
        other => return Err(Refused::bad(format!("{other} is not an order"))),
    };
    let pattern = format!("%{}%", wanted.q.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    let (limit, offset) = (wanted.limit.unwrap_or(30).clamp(1, 100), wanted.offset);
    let average = super::creators::average(&sift)?;
    let (total, items) = sift.store.read(|db| {
        let total: i64 = db.query_row("SELECT count(*) FROM creator WHERE scored > 0 AND name LIKE ?1 ESCAPE '\\'", [&pattern], |row| row.get(0))?;
        let mut query = db.prepare_cached(&format!(
            "SELECT key, name, site, scored, reputation, rating, ai_scripts, (SELECT max(score) FROM video WHERE creator = key AND status = 'scored') FROM creator
             WHERE scored > 0 AND name LIKE ?1 ESCAPE '\\' ORDER BY {order}, key LIMIT {limit} OFFSET {offset}"))?;
        let mut items = query.query_map([&pattern], |row| Ok(json!({
            "key": row.get::<_, String>(0)?, "name": row.get::<_, String>(1)?, "site": row.get::<_, String>(2)?, "scored": row.get::<_, i64>(3)?,
            "reputation": row.get::<_, f64>(4)?, "rating": row.get::<_, i64>(5)?, "aiScripts": row.get::<_, i64>(6)?, "best": row.get::<_, Option<f64>>(7)?,
        })))?.collect::<rusqlite::Result<Vec<Value>>>()?;
        // The best videos of each, for the images that show the creator.
        let mut best = db.prepare_cached("SELECT id, site, thumb FROM video WHERE creator = ?1 AND status = 'scored' ORDER BY score DESC, id LIMIT 3")?;
        for creator in &mut items {
            let videos = best.query_map([creator["key"].as_str()], |row| Ok(json!({
                "id": row.get::<_, String>(0)?, "site": row.get::<_, String>(1)?, "thumb": row.get::<_, Option<String>>(2)?,
            })))?.collect::<rusqlite::Result<Vec<Value>>>()?;
            creator["videos"] = json!(videos);
        }
        Ok((total, items))
    })?;
    Ok(Json(json!({"total": total, "items": items, "average": average})))
}

pub async fn creator(Extension(sift): On, Path(key): Path<String>) -> Answer {
    let found = sift.store.read(|db| {
        db.query_row("SELECT name, site, scored, reputation, rating, ai_scripts FROM creator WHERE key = ?1", [&key], |row| Ok(json!({
            "key": key, "name": row.get::<_, String>(0)?, "site": row.get::<_, String>(1)?, "scored": row.get::<_, i64>(2)?,
            "reputation": row.get::<_, f64>(3)?, "rating": row.get::<_, i64>(4)?, "aiScripts": row.get::<_, i64>(5)?,
        }))).optional()
    })?;
    let mut found = found.ok_or_else(|| Refused::missing("This creator"))?;
    found["average"] = json!(super::creators::average(&sift)?);
    found["videos"] = library::answer(&sift, &library::Wanted::of_creator(key))?;
    Ok(Json(found))
}

#[derive(Deserialize)]
pub struct Criterion {
    text: Option<String>,
    points: Option<f64>,
}

impl Criterion {
    fn points(&self) -> Result<Option<f64>, Refused> {
        match self.points {
            Some(points) if !(-100.0..=100.0).contains(&points) => Err(Refused::bad("The points are not between -100 and 100")),
            points => Ok(points),
        }
    }

    fn text(&self) -> Result<Option<String>, Refused> {
        let text = self.text.as_ref().map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "));
        match text {
            Some(text) if !TEXT.contains(&text.chars().count()) => Err(Refused::bad("A criterion has 2 to 160 characters")),
            text => Ok(text),
        }
    }
}

/// Count the points again and tell the pages.
fn criteria_changed(sift: &Sift) -> Result<(), String> {
    sift.refresh_points()?;
    sift.tell(What::Settings);
    sift.tell(What::Videos);
    sift.stir();
    Ok(())
}

pub async fn add_criterion(Extension(sift): On, Json(wanted): Json<Criterion>) -> Answer {
    let text = wanted.text()?.ok_or_else(|| Refused::bad("A criterion needs a text"))?;
    let points = wanted.points()?.unwrap_or(10.0);
    let now = sift.clock.now();
    let id = sift.store.write(|db| {
        let (count, same): (i64, i64) = db.query_row("SELECT count(*), ifnull(sum(text = ?1 COLLATE NOCASE), 0) FROM criterion", [&text], |row| Ok((row.get(0)?, row.get(1)?)))?;
        if count >= CRITERIA || same > 0 {
            return Ok(Err(if same > 0 { "This criterion already exists".to_string() } else { format!("There can be {CRITERIA} criteria") }));
        }
        db.execute("INSERT INTO criterion (text, points, created) VALUES (?1, ?2, ?3)", params![text, points, now])?;
        let id = db.last_insert_rowid();
        // The IDs of deleted criteria are used again.
        db.execute("UPDATE reading SET custom = json_remove(custom, ?1) WHERE custom <> '{}'", [format!("$.\"{id}\"")])?;
        Ok(Ok(id))
    })?.map_err(Refused::conflict)?;
    criteria_changed(&sift)?;
    Ok(Json(json!({"id": id.to_string(), "text": text, "points": points})))
}

pub async fn change_criterion(Extension(sift): On, Path(id): Path<i64>, Json(wanted): Json<Criterion>) -> Answer {
    let (text, points) = (wanted.text()?, wanted.points()?);
    let known = sift.store.write(|db| {
        let before: Option<String> = db.query_row("SELECT text FROM criterion WHERE id = ?1", [id], |row| row.get(0)).optional()?;
        let Some(before) = before else { return Ok(false) };
        db.execute("UPDATE criterion SET text = ifnull(?2, text), points = ifnull(?3, points) WHERE id = ?1", params![id, text, points])?;
        if text.is_some_and(|text| text != before) {
            // Another text is another question.
            db.execute("UPDATE reading SET custom = json_remove(custom, ?1) WHERE custom <> '{}'", [format!("$.\"{id}\"")])?;
        }
        Ok(true)
    })?;
    if !known {
        return Err(Refused::missing("This criterion"));
    }
    criteria_changed(&sift)?;
    Ok(Json(json!({})))
}

pub async fn delete_criterion(Extension(sift): On, Path(id): Path<i64>) -> Answer {
    if sift.store.write(|db| db.execute("DELETE FROM criterion WHERE id = ?1", [id]))? == 0 {
        return Err(Refused::missing("This criterion"));
    }
    criteria_changed(&sift)?;
    Ok(Json(json!({})))
}

pub async fn notifications(Extension(sift): On) -> Answer {
    Ok(Json(json!(super::notifications::sent(&sift)?)))
}

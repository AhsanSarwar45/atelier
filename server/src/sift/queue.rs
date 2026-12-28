//! Which video is scored next, and which leave the queue.

use std::collections::BTreeMap;
use std::sync::Arc;

use rusqlite::{Connection, OptionalExtension};

use super::jobs::TRIES;
use super::search::PLAIN;
use super::settings::Part;
use super::sources::limiter::{Ask, Turn};
use super::sources::Site;
use super::{Sift, What};

/// Videos that wait for their score, for each topic.
pub const MOST: usize = 100;
const DAY: f64 = 86400.0;
/// A video that is not queued is kept this long unless the user touched it.
const KEPT: f64 = 30.0 * DAY;
/// Longer videos come last, in seconds.
const LONG: f64 = 14_400.0;
/// One in so many videos of a topic is one whose title takes another view than
/// most. This only decides what is scored. How it is scored, and where it comes
/// in a list, is the same for every view.
const DIFFERENT: usize = 5;

/// A video that waits for its score.
#[derive(Clone, Debug)]
pub struct Waiting {
    pub id: String,
    site: String,
    promise: f64,
    published: Option<String>,
    duration: f64,
    subject: Option<String>,
    creator: Option<String>,
    reputation: Option<f64>,
    different: bool,
}

impl Waiting {
    /// Whether it can have a place that is kept for another view.
    fn can_differ(&self) -> bool {
        self.different && self.promise >= PLAIN
    }
}

/// A video to score.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub id: String,
    pub topic: Option<i64>,
    /// The user waits for it.
    pub asked: bool,
    /// It has a score already, as an import whose claims were not checked here.
    pub again: bool,
    /// One of the first videos of a new topic.
    pub first: bool,
}

impl Pick {
    pub fn turn(&self) -> Turn {
        match () {
            () if self.asked => Turn::Asked,
            () if self.first => Turn::First,
            () => Turn::Background,
        }
    }
}

/// What was scored in the last day, or is being scored.
#[derive(Default)]
struct Lately {
    topics: BTreeMap<i64, usize>,
    sites: BTreeMap<String, usize>,
    subjects: BTreeMap<(i64, String), usize>,
    creators: BTreeMap<String, usize>,
    /// Those of each topic that take another view.
    different: BTreeMap<i64, usize>,
    all: usize,
}

fn lately(db: &Connection, since: f64, busy: &[Pick]) -> rusqlite::Result<Lately> {
    let mut found = Lately::default();
    let mut add = |id: Option<&str>| -> rusqlite::Result<()> {
        let mut query = db.prepare_cached(match id {
            Some(_) => "SELECT topic, site, subject, creator, different FROM video WHERE id = ?1",
            None => "SELECT topic, site, subject, creator, different FROM video WHERE judged >= ?1",
        })?;
        let mut rows = match id {
            Some(id) => query.query([id])?,
            None => query.query([since])?,
        };
        while let Some(row) = rows.next()? {
            let (topic, subject): (Option<i64>, Option<String>) = (row.get(0)?, row.get(2)?);
            found.all += 1;
            *found.sites.entry(row.get(1)?).or_default() += 1;
            if let Some(topic) = topic {
                *found.topics.entry(topic).or_default() += 1;
                *found.different.entry(topic).or_default() += usize::from(row.get::<_, bool>(4)?);
                if let Some(subject) = subject {
                    *found.subjects.entry((topic, subject)).or_default() += 1;
                }
            }
            if let Some(creator) = row.get::<_, Option<String>>(3)? {
                *found.creators.entry(creator).or_default() += 1;
            }
        }
        Ok(())
    };
    add(None)?;
    for pick in busy {
        add(Some(&pick.id))?;
    }
    Ok(found)
}

/// The place of a video in the queue, without what was scored lately.
fn rank(video: &Waiting, average: f64, now: f64) -> f64 {
    let age = match video.published.as_deref().and_then(|date| super::clock::days_since(date, now)) {
        None => -10.0,
        Some(days) if days <= 31.0 => 20.0,
        Some(days) if days <= 183.0 => 14.0,
        Some(days) if days <= 366.0 => 7.0,
        Some(days) if days <= 1096.0 => -10.0,
        Some(_) => -20.0,
    };
    let long = if video.duration > LONG { 100.0 } else { 0.0 };
    video.promise + age - long + 1.5 * video.reputation.map_or(0.0, |reputation| reputation - average)
}

/// The queued videos of a topic, and those whose titles were not looked at yet
/// only when `unsorted`.
fn waiting(db: &Connection, topic: i64, unsorted: bool) -> rusqlite::Result<Vec<Waiting>> {
    let mut query = db.prepare_cached(
        "SELECT video.id, video.site, ifnull(promise, ?3), published, duration, subject, video.creator, CASE WHEN creator.scored > 0 OR creator.rating <> 0 THEN creator.reputation END, different
         FROM video LEFT JOIN creator ON creator.key = video.creator
         WHERE topic = ?1 AND status = 'queued' AND (?2 OR promise IS NOT NULL) ORDER BY video.n")?;
    let rows = query.query_map((topic, unsorted, PLAIN), |row| {
        Ok(Waiting {
            id: row.get(0)?, site: row.get(1)?, promise: row.get(2)?, published: row.get(3)?, duration: row.get(4)?,
            subject: row.get(5)?, creator: row.get(6)?, reputation: row.get(7)?, different: row.get(8)?,
        })
    })?;
    rows.collect()
}

/// The videos of a topic that wait, the next one first.
fn in_order(mut videos: Vec<Waiting>, topic: i64, lately: &Lately, average: f64, now: f64) -> Vec<Waiting> {
    let place = |video: &Waiting| {
        let subject = video.subject.as_ref().and_then(|subject| lately.subjects.get(&(topic, subject.clone()))).copied().unwrap_or(0);
        let creator = video.creator.as_ref().and_then(|creator| lately.creators.get(creator)).copied().unwrap_or(0);
        rank(video, average, now) - 10.0 * subject as f64 - 8.0 * creator as f64
    };
    videos.sort_by(|a, b| place(b).total_cmp(&place(a)));
    videos
}

/// The IDs of every queued video, in the order they will be scored.
pub fn order(sift: &Sift) -> Result<Vec<String>, String> {
    let (average, now) = (super::creators::average(sift)?, sift.clock.now());
    sift.store.read(|db| {
        let mut ids: Vec<String> = db.prepare(
            "SELECT video.id FROM job JOIN video ON video.id = job.subject WHERE kind = 'score' AND asked IS NOT NULL AND status = 'queued' ORDER BY asked")?
            .query_map([], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
        let mut lately = lately(db, now - DAY, &[])?;
        let mut topics: Vec<(i64, Vec<Waiting>)> = Vec::new();
        for topic in topics_in_use(db)? {
            topics.push((topic, waiting(db, topic, true)?.into_iter().filter(|video| !ids.contains(&video.id)).collect()));
        }
        // Play the choice of the next video through to the end.
        while let Some(at) = (0..topics.len()).filter(|at| !topics[*at].1.is_empty()).min_by_key(|at| lately.topics.get(&topics[*at].0).copied().unwrap_or(0)) {
            let (topic, videos) = &mut topics[at];
            *videos = in_order(std::mem::take(videos), *topic, &lately, average, now);
            let video = videos.remove(next_of(db, *topic, videos, &lately)?.unwrap_or(0));
            *lately.topics.entry(*topic).or_default() += 1;
            *lately.different.entry(*topic).or_default() += usize::from(video.different);
            *lately.sites.entry(video.site.clone()).or_default() += 1;
            if let Some(subject) = &video.subject {
                *lately.subjects.entry((*topic, subject.clone())).or_default() += 1;
            }
            if let Some(creator) = &video.creator {
                *lately.creators.entry(creator.clone()).or_default() += 1;
            }
            ids.push(video.id);
        }
        Ok(ids)
    })
}

fn topics_in_use(db: &Connection) -> rusqlite::Result<Vec<i64>> {
    db.prepare_cached("SELECT id FROM topic WHERE enabled ORDER BY created, id")?.query_map([], |row| row.get(0))?.collect()
}

/// The place of the next video among those of a topic, which are in order.
fn next_of(db: &Connection, topic: i64, videos: &[Waiting], lately: &Lately) -> rusqlite::Result<Option<usize>> {
    let many = |of: &BTreeMap<i64, usize>| of.get(&topic).copied().unwrap_or(0);
    let due = (many(&lately.topics) + 1) / DIFFERENT > many(&lately.different) && videos.iter().any(Waiting::can_differ);
    let left: Vec<&Waiting> = videos.iter().filter(|video| !due || video.can_differ()).collect();
    let site = next_site(db, topic, &left, lately)?;
    Ok(left.into_iter().find(|video| Some(&video.site) == site.as_ref()).and_then(|next| videos.iter().position(|video| video.id == next.id)))
}

/// The site whose turn it is: the one with the fewest scored for each of the
/// subjects that are searched there.
fn next_site(db: &Connection, topic: i64, videos: &[&Waiting], lately: &Lately) -> rusqlite::Result<Option<String>> {
    let mut best: Option<(f64, String)> = None;
    for site in Site::ALL.map(Site::name).into_iter().filter(|site| videos.iter().any(|video| video.site == *site)) {
        let subjects: i64 = db.prepare_cached("SELECT count(DISTINCT subject) FROM phrase WHERE topic = ?1 AND site = ?2")?.query_row((topic, site), |row| row.get(0))?;
        let load = lately.sites.get(site).copied().unwrap_or(0) as f64 / subjects.max(1) as f64;
        if best.as_ref().is_none_or(|(least, _)| load < *least) {
            best = Some((load, site.to_string()));
        }
    }
    Ok(best.map(|(_, site)| site))
}

/// Keep the best of each topic in the queue. What was scored lately does not
/// count here: it changes by the hour.
pub fn trim_in(db: &Connection, average: f64, now: f64) -> rusqlite::Result<()> {
    let topics: Vec<i64> = db.prepare("SELECT topic FROM tally WHERE status = 'queued' AND count > ?1 AND topic > 0")?.query_map([MOST as i64], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
    for topic in topics {
        let mut videos = waiting(db, topic, false)?;
        videos.sort_by(|a, b| rank(b, average, now).total_cmp(&rank(a, average, now)));
        for video in videos.iter().skip(MOST) {
            db.execute(
                "UPDATE video SET status = 'notQueued' WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM job WHERE kind = 'score' AND subject = ?1 AND (asked IS NOT NULL OR state = 'running'))",
                [&video.id])?;
        }
    }
    Ok(())
}

/// Remove what nobody looked at, once a day.
pub async fn clean(sift: Arc<Sift>) {
    loop {
        let before = sift.clock.now() - KEPT;
        let gone = sift.report_error("removing old videos", sift.store.write(|db| {
            db.execute(
                "DELETE FROM video WHERE status = 'notQueued' AND found < ?1
                     AND NOT EXISTS (SELECT 1 FROM video_chat WHERE video_chat.video = video.id)
                     AND NOT EXISTS (SELECT 1 FROM viewer WHERE viewer.video = video.id AND (rating <> 0 OR saved IS NOT NULL OR watched IS NOT NULL OR position IS NOT NULL OR seen IS NOT NULL))",
                [before])
        }));
        if gone.is_some_and(|gone| gone > 0) {
            sift.tell(What::Videos);
            sift.tell(What::Topics);
        }
        sift.report_error("the scores of the day", sift.refresh_points());
        sift.clock.sleep(DAY / 4.0).await;
    }
}

/// The next video to score, or `None` while there is none or it has to wait.
pub async fn next(sift: &Sift, busy: &[Pick]) -> Option<Pick> {
    if let Some(pick) = sift.report_error("the next video", next_asked(sift, busy)).flatten() {
        if sift.ready(Part::Scoring, true).await {
            return Some(pick);
        }
        return None;
    }
    let settings = sift.settings.now();
    if settings.paused || settings.agent(Part::Scoring).is_none() {
        return None;
    }
    let pick = sift.report_error("the next video", next_in_background(sift, busy, settings.daily_limit as usize)).flatten()?;
    sift.ready(Part::Scoring, false).await.then_some(pick)
}

fn next_asked(sift: &Sift, busy: &[Pick]) -> Result<Option<Pick>, String> {
    let now = sift.clock.now();
    sift.store.read(|db| {
        let mut query = db.prepare_cached(
            "SELECT video.id, video.topic, video.status = 'scored' FROM job JOIN video ON video.id = job.subject
             WHERE kind = 'score' AND asked IS NOT NULL AND tries < ?1 AND not_before <= ?2 ORDER BY asked")?;
        let picks = query.query_map((TRIES, now), |row| Ok(Pick { id: row.get(0)?, topic: row.get(1)?, asked: true, again: row.get(2)?, first: false }))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(picks.into_iter().find(|pick| !busy.iter().any(|one| one.id == pick.id)))
    })
}

fn next_in_background(sift: &Sift, busy: &[Pick], limit: usize) -> Result<Option<Pick>, String> {
    let (average, now) = (super::creators::average(sift)?, sift.clock.now());
    // A site that has to rest does not hold up the other one.
    let open: Vec<&str> = Site::ALL.into_iter().filter(|site| sift.limiter(*site).next(now, Ask::Lookup) <= now + 60.0).map(Site::name).collect();
    let busy_here = |id: &str| busy.iter().any(|pick| pick.id == id);
    sift.store.read(|db| {
        let lately = lately(db, now - DAY, busy)?;
        let resting: Vec<String> = db.prepare_cached("SELECT subject FROM job WHERE kind = 'score' AND (not_before > ?1 OR tries >= ?2)")?
            .query_map((now, TRIES), |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
        let pick_from = |topic: i64| -> rusqlite::Result<Option<Pick>> {
            let mut videos = waiting(db, topic, false)?;
            videos.retain(|video| !busy_here(&video.id) && !resting.contains(&video.id) && open.contains(&video.site.as_str()));
            let videos = in_order(videos, topic, &lately, average, now);
            let next = next_of(db, topic, &videos, &lately)?;
            Ok(next.map(|at| Pick { id: videos[at].id.clone(), topic: Some(topic), asked: false, again: false, first: false }))
        };
        // The first videos of a new topic, whatever the daily limit is.
        let mut query = db.prepare_cached("SELECT id, head_start FROM topic WHERE enabled AND head_start > 0 ORDER BY created, id")?;
        let mut new: Vec<(i64, usize)> = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        new.sort_by_key(|(topic, _)| lately.topics.get(topic).copied().unwrap_or(0));
        for (topic, left) in new {
            if busy.iter().filter(|pick| pick.topic == Some(topic) && !pick.asked && !pick.again).count() < left {
                if let Some(pick) = pick_from(topic)? {
                    return Ok(Some(Pick { first: true, ..pick }));
                }
            }
        }
        if lately.all >= limit {
            return Ok(None);
        }
        let unchecked = || -> rusqlite::Result<Option<Pick>> {
            let mut query = db.prepare_cached("SELECT id, topic FROM video WHERE status = 'scored' AND claims_checked = 0 ORDER BY score DESC, n LIMIT 200")?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                if !busy_here(&id) && !resting.contains(&id) {
                    return Ok(Some(Pick { id, topic: row.get(1)?, asked: false, again: true, first: false }));
                }
            }
            Ok(None)
        };
        let mut topics = topics_in_use(db)?;
        topics.sort_by_key(|topic| lately.topics.get(topic).copied().unwrap_or(0));
        let queued = || -> rusqlite::Result<Option<Pick>> {
            for topic in topics {
                if let Some(pick) = pick_from(topic)? {
                    return Ok(Some(pick));
                }
            }
            Ok(None)
        };
        // Imported videos that were not scored here take turns with new ones.
        let last_was_old = sift.turns.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
        Ok(match last_was_old {
            true => match queued()? { Some(pick) => Some(pick), None => unchecked()? },
            false => match unchecked()? { Some(pick) => Some(pick), None => queued()? },
        })
    })
}

/// Score a video before anything else. Whether it exists.
pub fn ask_for_score(sift: &Sift, id: &str) -> Result<bool, String> {
    let now = sift.clock.now();
    let known = sift.store.write(|db| {
        let status: Option<String> = db.query_row("SELECT status FROM video WHERE id = ?1", [id], |row| row.get(0)).optional()?;
        let Some(status) = status else { return Ok(false) };
        if status != "scored" {
            db.execute("UPDATE video SET status = 'queued', error = NULL WHERE id = ?1", [id])?;
        }
        db.execute(
            "INSERT INTO job (kind, subject, asked) VALUES ('score', ?1, ?2)
             ON CONFLICT DO UPDATE SET asked = ifnull(asked, excluded.asked), tries = CASE WHEN state = 'running' THEN tries ELSE 0 END, interrupted = 0, not_before = 0, error = NULL",
            (id, now))?;
        Ok(true)
    })?;
    if known {
        sift.try_account(Part::Scoring);
        sift.tell(What::Videos);
        sift.stir();
    }
    Ok(known)
}

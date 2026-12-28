//! The English captions of videos in a language the user does not understand.
//!
//! The video the user opened last is translated from where they watch, with
//! several requests at once. The others follow in the background.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::Path;
use axum::{Extension, Json};
use futures::stream::{FuturesUnordered, StreamExt};
use futures::FutureExt;
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{watch, Semaphore};

use super::ai::{self, Stop};
use super::routes::{Answer, On, Refused};
use super::settings::Part;
use super::{notifications, pages, store, Sift, What};

/// How many lines one request translates, and how many before them it sees.
const LINES: usize = 50;
const BEFORE: usize = 6;
/// How often the lines that are still missing are asked for.
const ROUNDS: usize = 4;
/// How many requests in a row may fail.
const FAILURES: usize = 3;
/// How many requests are made at once for the opened video, and for all others.
const OPENED: usize = 6;
const OTHERS: usize = 2;

/// Where the user is in a video, and whether it is the one they watch.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Want {
    at: f64,
    opened: bool,
}

pub struct Translations {
    running: Mutex<BTreeMap<String, watch::Sender<Want>>>,
    opened: Semaphore,
    others: Semaphore,
}

impl Default for Translations {
    fn default() -> Self {
        Self { running: Mutex::default(), opened: Semaphore::new(OPENED), others: Semaphore::new(OTHERS) }
    }
}

/// A video for as long as it is being translated.
struct Running {
    sift: Arc<Sift>,
    id: String,
    want: watch::Receiver<Want>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.sift.translations.running.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.id);
    }
}

impl Running {
    /// `None` when it is already being translated.
    fn start(sift: &Arc<Sift>, id: &str, want: Want) -> Option<Self> {
        let mut running = sift.translations.running.lock().unwrap_or_else(PoisonError::into_inner);
        if running.contains_key(id) {
            return None;
        }
        let (sender, receiver) = watch::channel(want);
        running.insert(id.into(), sender);
        Some(Self { sift: sift.clone(), id: id.into(), want: receiver })
    }
}

/// What is translated of a video.
struct Source {
    title: String,
    channel: String,
    foreign: bool,
    /// Whether its captions are English, though its speech is not.
    written: bool,
    status: Option<String>,
    /// The lines with words: (number, start, seconds, text).
    lines: Vec<(usize, f64, f64, String)>,
    english: std::collections::BTreeSet<usize>,
    /// The names of its parts or chapters that are not English yet.
    names: Vec<String>,
}

fn load(sift: &Sift, id: &str) -> Result<Option<Source>, String> {
    let settings = sift.settings.now();
    let Some(transcript) = sift.transcript(id)? else { return Ok(None) };
    let written = transcript.language.as_deref().is_some_and(|language| language.split(['-', '_']).next() == Some("en"));
    sift.store.read(|db| {
        db.query_row(
            "SELECT title, ifnull(channel, ''), subtitle_status, language, parts, chapters, (SELECT sections FROM reading WHERE video = video.id AND sections <> '[]') IS NOT NULL AS named FROM video WHERE id = ?1", [id],
            |row| {
                let parts: Vec<(f64, f64, String, i64)> = store::json(row, "parts")?;
                let chapters: Vec<(f64, String)> = store::json(row, "chapters")?;
                // A scored video has chapters of its own, in English.
                let names = match row.get::<_, bool>("named")? {
                    _ if parts.len() > 1 => parts.into_iter().map(|part| part.2).collect(),
                    true => Vec::new(),
                    false => chapters.into_iter().map(|chapter| chapter.1).collect(),
                };
                let foreign = row.get::<_, Option<String>>(3)?.is_some_and(|language| !settings.understands(&language));
                Ok(Source { title: row.get(0)?, channel: row.get(1)?, status: row.get(2)?, foreign, written, lines: Vec::new(), english: transcript.english.keys().copied().collect(), names })
            }).optional()?.map(|mut source: Source| {
                let known = db.prepare_cached("SELECT name FROM heading WHERE video = ?1")?.query_map([id], |row| row.get(0))?.collect::<rusqlite::Result<std::collections::BTreeSet<String>>>()?;
                let asian = |name: &str| name.chars().any(|letter| letter > '\u{2e80}');
                source.names.retain(|name| !name.trim().is_empty() && !known.contains(name) && (source.foreign || asian(name)));
                source.names.sort();
                source.names.dedup();
                source.lines = transcript.lines.into_iter().enumerate().filter(|(_, line)| !line.2.trim().is_empty()).map(|(n, (start, seconds, text))| (n, start, seconds, text)).collect();
                Ok(source)
            }).transpose()
    })
}

impl Source {
    /// Whether its lines are to be translated.
    fn waits(&self) -> bool {
        self.foreign && !self.lines.is_empty() && !matches!(self.status.as_deref(), Some("done" | "failed"))
    }
}

/// The English of numbered entries, of those that were asked for.
fn numbered(answer: &Value, asked: &[usize]) -> Vec<(usize, String)> {
    answer.as_array().into_iter().flatten().filter_map(|one| {
        let n = usize::try_from(one["n"].as_u64()?).ok().filter(|n| asked.contains(n))?;
        let english = one["en"].as_str()?.split_whitespace().collect::<Vec<_>>().join(" ");
        (!english.is_empty()).then_some((n, english))
    }).collect()
}

impl Sift {
    /// Whether a video is being translated now.
    pub fn translates(&self, id: &str) -> bool {
        self.translations.running.lock().unwrap_or_else(PoisonError::into_inner).contains_key(id)
    }

    /// Translate the video the user opened, from `at` on, when it needs it.
    pub fn translate_opened(self: &Arc<Self>, id: &str, at: f64) {
        for (other, want) in &*self.translations.running.lock().unwrap_or_else(PoisonError::into_inner) {
            want.send_modify(|want| *want = if other == id { Want { at, opened: true } } else { Want { opened: false, ..*want } });
        }
        if let Some(running) = Running::start(self, id, Want { at, opened: true }) {
            self.spawn(run(running));
        }
    }

    pub fn translations_were_interrupted(&self) -> Result<(), String> {
        self.store.write(|db| db.execute("UPDATE video SET subtitle_status = 'waiting' WHERE subtitle_status = 'translating'", []).map(drop))
    }

    fn set_subtitles(&self, id: &str, status: &str, error: Option<&str>) -> Result<(), String> {
        self.store.write(|db| db.execute("UPDATE video SET subtitle_status = ?2, subtitle_error = ?3 WHERE id = ?1 AND subtitle_status IS NOT NULL", params![id, status, error]))?;
        self.tell(What::Videos);
        Ok(())
    }
}

/// Translate one video, and record how it ended.
async fn run(running: Running) {
    let (sift, id) = (running.sift.clone(), running.id.clone());
    let result = async {
        let Some(mut source) = load(&sift, &id)? else { return Ok(()) };
        if source.written && source.waits() {
            keep_english(&sift, &id, &source.lines)?;
            source.status = Some("done".into());
        }
        let opened = running.want.borrow().opened;
        if !source.waits() && source.names.is_empty() || !sift.ready(Part::Translation, opened).await {
            return Ok(());
        }
        let names = async {
            if let Err(stop) = names(&sift, &id, &source).await {
                tracing::info!("Sift: the chapter names of {id} were not translated: {stop:?}");
            }
        };
        if !source.waits() {
            names.await;
            return Ok(());
        }
        sift.store.write(|db| db.execute("UPDATE video SET subtitle_status = 'waiting' WHERE id = ?1 AND subtitle_status IS NULL", [&id]))?;
        sift.set_subtitles(&id, "translating", None)?;
        let (ended, ()) = tokio::join!(lines(&sift, &id, &source, running.want.clone()), names);
        match ended {
            Ok(()) => sift.set_subtitles(&id, "done", None)?,
            Err(Stop::Failed(why)) => sift.set_subtitles(&id, "failed", Some(&why))?,
            Err(_) => return sift.set_subtitles(&id, "waiting", None),
        }
        notifications::look(&sift)
    };
    sift.report_error("a translation", result.await);
    drop(running);
    sift.stir();
}

/// Take English captions as the translation.
fn keep_english(sift: &Sift, id: &str, lines: &[(usize, f64, f64, String)]) -> Result<(), String> {
    sift.store.write(|db| {
        for (n, _, _, text) in lines {
            db.prepare_cached("INSERT OR REPLACE INTO translation VALUES (?1, ?2, ?3)")?.execute((id, *n as i64, text))?;
        }
        db.execute("UPDATE video SET subtitle_status = 'done', subtitle_error = NULL WHERE id = ?1", [id]).map(drop)
    })?;
    sift.tell(What::Videos);
    notifications::look(sift)
}

async fn names(sift: &Sift, id: &str, source: &Source) -> Result<(), Stop> {
    for names in source.names.chunks(100) {
        let mut prompt = format!("Video: {}\n", source.title);
        for (n, name) in names.iter().enumerate() {
            prompt += &format!("{}\n", json!({"n": n, "name": name}));
        }
        let answer = sift.ask(&ai::HEADINGS, prompt, Vec::new(), None, true).await?.value;
        let english = numbered(&answer["names"], &(0..names.len()).collect::<Vec<_>>());
        sift.store.write(|db| {
            for (n, english) in &english {
                db.execute("INSERT OR REPLACE INTO heading VALUES (?1, ?2, ?3)", (id, &names[*n], english))?;
            }
            Ok(())
        })?;
        sift.tell(What::Videos);
    }
    Ok(())
}

/// A request for some lines, with the ones before them for the context. `at`
/// are their places among the lines with words.
fn prompt(source: &Source, at: &[usize]) -> String {
    let mut prompt = format!("Title: {}\nChannel: {}\n", source.title, source.channel);
    let first = at.first().copied().unwrap_or_default();
    let before: Vec<&str> = source.lines[first.saturating_sub(BEFORE)..first].iter().map(|line| line.3.as_str()).collect();
    if !before.is_empty() {
        prompt += &format!("Context only, do not translate: {}\n", before.join(" / "));
    }
    prompt += "Lines to translate:\n";
    for at in at {
        let (n, _, _, text) = &source.lines[*at];
        prompt += &format!("{{\"n\": {n}, \"text\": {}}}\n", json!(text));
    }
    prompt
}

/// Take the block that is needed next: from where the user is to the end,
/// and then what is before it.
fn next(blocks: &mut Vec<Vec<usize>>, now: usize) -> Option<Vec<usize>> {
    let at = (0..blocks.len()).min_by_key(|at| (blocks[*at].last().is_none_or(|last| *last < now), blocks[*at].first().copied()))?;
    Some(blocks.remove(at))
}

async fn lines(sift: &Sift, id: &str, source: &Source, mut wanted: watch::Receiver<Want>) -> Result<(), Stop> {
    let mut english = source.english.clone();
    let mut why = "The translation skipped lines".to_string();
    let mut failures = 0;
    for round in 0..ROUNDS {
        let missing = |at: &usize| !english.contains(&source.lines[*at].0);
        let all: Vec<usize> = (0..source.lines.len()).collect();
        let left: Vec<usize> = all.iter().copied().filter(missing).collect();
        if left.is_empty() || round > 0 && left.len() * 50 <= all.len() {
            break;
        }
        let mut blocks: Vec<Vec<usize>> = match round {
            0 => all.chunks(LINES).map(|block| block.iter().copied().filter(missing).collect()).filter(|block: &Vec<usize>| !block.is_empty()).collect(),
            _ => left.chunks(LINES).map(<[usize]>::to_vec).collect(),
        };
        let mut asking = FuturesUnordered::new();
        while !blocks.is_empty() || !asking.is_empty() {
            let want = *wanted.borrow_and_update();
            let places = if want.opened { &sift.translations.opened } else { &sift.translations.others };
            let now = source.lines.iter().position(|(_, start, seconds, _)| start + seconds >= want.at).unwrap_or_default();
            while !blocks.is_empty() {
                let Ok(place) = places.try_acquire() else { break };
                let Some(block) = next(&mut blocks, now) else { break };
                asking.push(async move {
                    let answer = sift.ask(&ai::TRANSLATE, prompt(source, &block), Vec::new(), None, want.opened).await;
                    drop(place);
                    (block, answer)
                }.boxed());
            }
            tokio::select! {
                Some((block, answer)) = asking.next() => match answer {
                    Ok(answer) => {
                        let numbers: Vec<usize> = block.iter().map(|at| source.lines[*at].0).collect();
                        let found = numbered(&answer.value["lines"], &numbers);
                        sift.store.write(|db| {
                            let mut add = db.prepare_cached("INSERT OR REPLACE INTO translation VALUES (?1, ?2, ?3)")?;
                            found.iter().try_for_each(|(n, text)| add.execute((id, *n as i64, text)).map(drop))
                        })?;
                        english.extend(found.iter().map(|(n, _)| *n));
                        failures = if found.is_empty() { failures + 1 } else { 0 };
                        sift.tell(What::Videos);
                    }
                    Err(Stop::Failed(reason)) => (failures, why) = (failures + 1, reason),
                    // Ended from outside, for example when memory was short.
                    Err(Stop::Again) => {
                        blocks.push(block);
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                    Err(Stop::Wait) => return Err(Stop::Wait),
                },
                _ = wanted.changed() => {}
                _ = places.acquire(), if !blocks.is_empty() => {}
            }
            if failures >= FAILURES {
                return Err(Stop::Failed(why));
            }
        }
    }
    let done = source.lines.iter().filter(|line| english.contains(&line.0)).count();
    if done * 5 >= source.lines.len() * 4 { Ok(()) } else { Err(Stop::Failed(why)) }
}

/// Translate scored videos in the background, the best first.
pub async fn translate(sift: Arc<Sift>) {
    sift.work(1, |sift, busy: Vec<String>| Box::pin(async move {
        if !sift.settings.now().background_translation || !sift.ready(Part::Translation, false).await {
            return None;
        }
        sift.report_error("the next translation", sift.store.read(|db| {
            let mut query = db.prepare_cached("SELECT id FROM video WHERE subtitle_status = 'waiting' AND status = 'scored' ORDER BY score DESC LIMIT 20")?;
            let ids = query.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(ids.into_iter().find(|id| !busy.contains(id) && !sift.translates(id)))
        })).flatten()
    }), |sift, id| Box::pin(async move {
        if let Some(running) = Running::start(&sift, &id, Want::default()) {
            run(running).await;
        }
    })).await;
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct From {
    at: f64,
}

/// Translate a video from another place on, or again after a failure.
pub async fn again(Extension(sift): On, Path(id): Path<String>, Json(from): Json<From>) -> Answer {
    pages::valid(&id)?;
    let changed = sift.store.write(|db| {
        db.execute("UPDATE video SET subtitle_status = CASE subtitle_status WHEN 'failed' THEN 'waiting' ELSE subtitle_status END, subtitle_error = NULL WHERE id = ?1", [&id])
    })?;
    if changed == 0 {
        return Err(Refused::missing("This video"));
    }
    sift.try_account(Part::Translation);
    sift.translate_opened(&id, if from.at.is_finite() { from.at } else { 0.0 });
    sift.tell(What::Videos);
    Ok(Json(json!({})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_place_comes_first() {
        let mut blocks = vec![vec![0, 1], vec![2, 3], vec![4, 5], vec![6, 7]];
        let order: Vec<usize> = std::iter::from_fn(|| next(&mut blocks, 3)).map(|block| block[0]).collect();
        assert_eq!(order, [2, 4, 6, 0]);
    }

    #[test]
    fn only_the_lines_that_were_asked_for_are_kept() {
        let answer = json!([{"n": 1, "en": " One\n line "}, {"n": 2, "en": " "}, {"n": 9, "en": "Another"}, {"n": -1, "en": "None"}]);
        assert_eq!(numbered(&answer, &[1, 2]), [(1, "One line".to_string())]);
    }
}

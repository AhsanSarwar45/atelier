//! Work that goes on after a restart, and how often it is tried.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures::future::BoxFuture;
use rusqlite::OptionalExtension;
use tokio::task::JoinSet;

use super::ai::Stop;
use super::Sift;

/// How often work is tried before it has failed.
pub const TRIES: i64 = 2;

/// How a piece of work ended.
#[derive(Debug, PartialEq)]
pub enum Ended {
    Done,
    /// It is made again: by itself it did not fail.
    Later,
    /// It has failed for good, with the reason.
    Failed(String),
}

impl Sift {
    pub fn job_starts(&self, kind: &str, subject: &str) -> Result<(), String> {
        self.store.write(|db| {
            db.execute("INSERT INTO job (kind, subject, state) VALUES (?1, ?2, 'running') ON CONFLICT DO UPDATE SET state = 'running'", (kind, subject)).map(drop)
        })
    }

    /// Record how a try ended.
    pub fn job_ends(&self, kind: &str, subject: &str, result: &Result<(), Stop>) -> Result<Ended, String> {
        let now = self.clock.now();
        self.store.write(|db| {
            match result {
                Ok(()) => {
                    db.execute("DELETE FROM job WHERE kind = ?1 AND subject = ?2", (kind, subject))?;
                    Ok(Ended::Done)
                }
                Err(Stop::Failed(why)) => {
                    let tries: i64 = db.query_row(
                        "UPDATE job SET state = 'waiting', tries = tries + 1, error = ?3 WHERE kind = ?1 AND subject = ?2 RETURNING tries",
                        (kind, subject, why), |row| row.get(0))?;
                    Ok(if tries >= TRIES { Ended::Failed(why.clone()) } else { Ended::Later })
                }
                Err(stop) => {
                    // What waits for a site or the connection asks again in a while.
                    let rest = if *stop == Stop::Wait { 60.0 } else { 0.0 };
                    db.execute("UPDATE job SET state = 'waiting', not_before = ?3 WHERE kind = ?1 AND subject = ?2", (kind, subject, now + rest))?;
                    Ok(Ended::Later)
                }
            }
        })
    }

    pub fn job_data(&self, kind: &str, subject: &str) -> Result<BTreeMap<String, serde_json::Value>, String> {
        let text: Option<String> = self.store.read(|db| {
            db.query_row("SELECT data FROM job WHERE kind = ?1 AND subject = ?2", (kind, subject), |row| row.get(0)).optional().map(Option::flatten)
        })?;
        Ok(text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default())
    }

    pub fn keep_job_data(&self, kind: &str, subject: &str, data: &BTreeMap<String, serde_json::Value>) -> Result<(), String> {
        let text = serde_json::to_string(data).map_err(|error| error.to_string())?;
        self.store.write(|db| db.execute("UPDATE job SET data = ?3 WHERE kind = ?1 AND subject = ?2", (kind, subject, text)).map(drop))
    }

    /// Work that was running when Atelier ended. Being interrupted once is
    /// not a try. Each further time is one: the work itself may be the cause.
    pub fn jobs_were_interrupted(&self) -> Result<(), String> {
        self.store.write(|db| {
            db.execute(
                "UPDATE job SET state = 'waiting', interrupted = interrupted + 1, tries = tries + (interrupted >= 1),
                     error = CASE WHEN interrupted >= 1 THEN 'Atelier ended several times while this was in progress' ELSE error END
                 WHERE state = 'running'", [])?;
            db.execute(
                "UPDATE video SET status = 'failed', error = (SELECT error FROM job WHERE kind = 'score' AND subject = video.id)
                 WHERE status = 'queued' AND id IN (SELECT subject FROM job WHERE kind = 'score' AND tries >= ?1)", [TRIES])?;
            db.execute("DELETE FROM job WHERE kind = 'score' AND tries >= ?1 AND subject IN (SELECT id FROM video WHERE status = 'failed')", [TRIES]).map(drop)
        })
    }

    /// Do pieces of work, at most `most` at once, for as long as Sift is
    /// enabled. `next` names one that is not among those in progress. One
    /// that panicked is left alone until Sift starts again.
    pub async fn work<T: Clone + Send + 'static>(
        self: Arc<Self>, most: usize,
        next: impl Fn(Arc<Sift>, Vec<T>) -> BoxFuture<'static, Option<T>>, does: impl Fn(Arc<Sift>, T) -> BoxFuture<'static, ()>,
    ) {
        let mut bell = self.bell.subscribe();
        let mut running = JoinSet::new();
        let mut busy: BTreeMap<tokio::task::Id, T> = BTreeMap::new();
        let mut broken = Vec::new();
        loop {
            bell.borrow_and_update();
            while busy.len() < most {
                let known = busy.values().chain(&broken).cloned().collect();
                let Some(one) = next(self.clone(), known).await else { break };
                let task = running.spawn(does(self.clone(), one.clone()));
                busy.insert(task.id(), one);
            }
            tokio::select! {
                Some(ended) = running.join_next_with_id() => match ended {
                    Ok((id, ())) => { busy.remove(&id); }
                    Err(error) => {
                        tracing::error!("Sift: a piece of work ended with a panic: {error}");
                        broken.extend(busy.remove(&error.id()));
                    }
                },
                () = self.wait(&mut bell, 60.0) => {}
            }
        }
    }
}

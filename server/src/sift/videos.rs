//! What is known of a video: looked up once, and used for everything until
//! its links end.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::params;
use serde_json::{json, Value};

use super::search::heard;
use super::sources::limiter::{Ask, Turn};
use super::sources::{bilibili, rutube, youtube, Captions, Found, Site, Trouble};
use super::Sift;

/// A line of speech: (start, seconds, text).
pub type Line = (f64, f64, String);

type Slot = Arc<tokio::sync::Mutex<Option<Arc<Found>>>>;

/// How many lookups are remembered.
const MOST: usize = 200;

#[derive(Default)]
pub struct Lookups(Mutex<BTreeMap<String, Slot>>);

impl Lookups {
    fn slot(&self, id: &str, now: f64) -> Slot {
        let mut slots = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if slots.len() >= MOST && !slots.contains_key(id) {
            // Those in use are referenced elsewhere too.
            slots.retain(|_, slot| Arc::strong_count(slot) > 1 || slot.try_lock().is_ok_and(|found| found.as_ref().is_some_and(|found| found.expires > now)));
            while slots.len() >= MOST {
                let oldest = slots.iter().filter_map(|(id, slot)| Some((slot.try_lock().ok()?.as_ref()?.looked, id.clone()))).min_by(|a, b| a.0.total_cmp(&b.0));
                let Some((_, id)) = oldest else { break };
                slots.remove(&id);
            }
        }
        slots.entry(id.into()).or_default().clone()
    }

    /// The lookup of a video, when its links still work.
    pub fn known(&self, id: &str, now: f64) -> Option<Arc<Found>> {
        let slot = self.0.lock().unwrap_or_else(PoisonError::into_inner).get(id)?.clone();
        let found = slot.try_lock().ok()?.clone();
        found.filter(|found| found.expires > now)
    }

    /// Forget a video, so that it is looked up again.
    pub fn forget(&self, id: &str) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).remove(id);
    }
}

impl Sift {
    /// Everything about a video, from a lookup after `newer_than` whose links
    /// still work, else from a new one. The links of the lookup at `newer_than`
    /// were refused.
    pub async fn lookup(&self, id: &str, turn: Turn, newer_than: f64) -> Result<Arc<Found>, Trouble> {
        let (site, own) = Site::of(id).ok_or_else(|| Trouble::Video("This video does not exist".into()))?;
        let usable = |found: &Arc<Found>| found.expires > self.clock.now() && found.looked > newer_than;
        if let Some(found) = self.lookups.known(id, self.clock.now()).filter(usable) {
            return Ok(found);
        }
        let slot = self.lookups.slot(id, self.clock.now());
        let mut locked = match turn {
            // The user waits for this one only, and not behind the background.
            Turn::Opened => slot.lock().await,
            _ => loop {
                self.limiter(site).turn(&self.clock, &self.store, turn, Ask::Lookup).await;
                let locked = slot.lock().await;
                // The site may have refused the one that had this video.
                if !self.limiter(site).pauses(self.clock.now(), turn) {
                    break locked;
                }
            },
        };
        if let Some(found) = locked.clone().filter(usable) {
            return Ok(found);
        }
        let refused = locked.as_ref().filter(|found| found.looked <= newer_than).and_then(|found| found.identity);
        let request = async {
            let account = self.account(site);
            let opened = turn == Turn::Opened;
            match site {
                Site::YouTube => youtube::lookup(self, own, turn, account.filter(|_| opened), refused).await,
                // Bilibili gives its captions only to somebody who is signed in.
                Site::Bilibili => bilibili::lookup(self, own, account.as_ref().map(|account| account.header.as_str()), opened).await,
                Site::RuTube => rutube::lookup(self, own).await,
            }
        };
        // The others had their turn before.
        if turn == Turn::Opened {
            self.limiter(site).turn(&self.clock, &self.store, turn, Ask::Lookup).await;
        }
        let found = heard(self, site, request.await)?;
        let found = Arc::new(found);
        *locked = Some(found.clone());
        self.report_error("a video's details", self.remember(id, &found));
        Ok(found)
    }

    /// Keep what a lookup says that a search did not.
    fn remember(&self, id: &str, found: &Found) -> Result<(), String> {
        let row = &found.row;
        let parts: Option<Value> = (found.parts.len() > 1).then(|| found.parts.iter().map(|part| json!([part.start, part.seconds, part.name, part.number])).collect());
        let chapters = (!found.chapters.is_empty()).then(|| json!(found.chapters).to_string());
        self.store.write(|db| {
            db.execute(
                "UPDATE video SET chapters = ifnull(?10, chapters), views = ifnull(?2, views), published = ifnull(?3, published), thumb = ifnull(thumb, ?4), language = ifnull(?5, language),
                     channel = ifnull(nullif(?6, ''), channel), creator = ifnull(creator, ?7), duration = CASE WHEN ?8 > 0 THEN ?8 ELSE duration END, parts = ifnull(?9, parts)
                 WHERE id = ?1",
                params![id, row.views, row.published, row.thumb, found.language, row.channel, row.creator.as_deref().and_then(|own| Some(Site::of(id)?.0.id(own))), row.duration, parts.map(|parts| parts.to_string()), chapters]).map(drop)
        })
    }

    /// The captions of a video, which YouTube may have to be asked for again.
    pub async fn captions_of<'a>(&self, id: &str, found: &'a Found) -> Option<&'a Captions> {
        match Site::of(id) {
            Some((Site::YouTube, own)) => youtube::captions_of(self, own, found).await,
            _ => found.captions.as_ref(),
        }
    }

    /// The lines of a video's captions, or `None` when it has none.
    pub async fn captions(&self, id: &str, found: &Found) -> Result<Option<(Vec<Line>, String, bool)>, Trouble> {
        let Some(captions) = self.captions_of(id, found).await else { return Ok(None) };
        let mut lines = Vec::new();
        for (start, url) in &captions.urls {
            let mut request = self.web.get(url);
            for (name, value) in &found.headers {
                request = request.header(name, value);
            }
            let offline = |error: reqwest::Error| Trouble::Offline(super::web::why(&error));
            let answer = request.send().await.map_err(offline)?;
            if !answer.status().is_success() {
                // Without captions the speech can still be recognised.
                tracing::info!("Sift: the captions of {id} answered {}", answer.status());
                return Ok(None);
            }
            let file = answer.bytes().await.map_err(offline)?;
            let json = |lines: fn(&Value) -> Vec<Line>| serde_json::from_slice(&file).map(|file| lines(&file)).unwrap_or_default();
            let part = match Site::of(id) {
                Some((Site::RuTube, _)) => rutube::lines(&String::from_utf8_lossy(&file)),
                Some((Site::Bilibili, _)) => json(bilibili::lines),
                _ => json(youtube::lines),
            };
            lines.extend(part.into_iter().map(|(at, seconds, text)| (start + at, seconds, text)));
        }
        Ok(Some((lines, captions.language.clone(), captions.automatic)).filter(|(lines, ..)| !lines.is_empty()))
    }
}

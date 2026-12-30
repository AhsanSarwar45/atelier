//! What each chat holds on disk: the bytes of its rows, and the stored
//! images and files they name.
//!
//! Kept in a database of its own beside the chats (`storage.db`), filled the
//! way the search index is filled: by reading `workbench.db` and never writing
//! to it. A chat is measured again only once it has been sent something since
//! it was last measured, so the storage screen and the cleanup rules can
//! answer "how much would this free" without reading every chat again.
//!
//! Also where the cleanup writes down which of a chat's images or files it
//! has removed: the events that named them are left as they were, so the
//! names stay in the chat, and only the mark says they no longer hold a file.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use regex::Regex;

use super::store::{trim_saves, TRIM_OVER};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

/// How long to rest after measuring a chat this large, so the first fill of a
/// large store is never the heavy read that slows the chats themselves.
const HEAVY_BATCH: i64 = 8 * 1024 * 1024;
const REST: Duration = Duration::from_millis(15);

/// Whether a row's text may name a stored file, before it is searched.
fn instr_asset(text: &str) -> bool {
    text.contains("asset")
}

/// A call's whole input, output and diff as one measured row.
fn detail_row(
    call: &str,
    seq: i64,
    (input, output, diff): (Option<String>, Option<String>, Option<String>),
) -> (&'static str, String, i64, i64, i64, Option<String>) {
    let length = |text: &Option<String>| text.as_ref().map_or(0, |text| text.len() as i64);
    let bytes = length(&input) + length(&output) + length(&diff);
    // Counted only where a trim would shorten it (store/maintenance.rs).
    let saves = output.as_deref().filter(|output| output.len() > TRIM_OVER).map_or(0, |output| trim_saves(output) as i64);
    let all = [input, output, diff].into_iter().flatten().collect::<String>();
    ("detail", call.to_string(), seq, bytes, saves, instr_asset(&all).then_some(all))
}

/// The two kinds of stored file a rule can remove.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, PartialOrd, Ord)]
pub enum Kind {
    Images,
    Files,
}

impl Kind {
    pub fn of(asset: &str) -> Kind {
        match asset.rsplit_once('.').map(|(_, ext)| ext) {
            Some("png" | "jpg" | "jpeg" | "gif" | "webp") => Kind::Images,
            _ => Kind::Files,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Kind::Images => "images",
            Kind::Files => "files",
        }
    }

    fn from_word(word: &str) -> Option<Kind> {
        match word {
            "images" => Some(Kind::Images),
            "files" => Some(Kind::Files),
            _ => None,
        }
    }
}

/// One stored file named by one chat, at the newest event that names it.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetRef {
    pub asset: String,
    pub session_id: String,
    pub last_seq: i64,
}

/// Everything the index holds, read at once.
#[derive(Clone, Debug, Default)]
pub struct Indexed {
    /// Event bytes and the newest event read, by chat.
    pub chats: HashMap<String, (i64, i64)>,
    pub refs: Vec<AssetRef>,
    /// Through which event a chat's images or files were removed.
    pub cleared: HashMap<(String, Kind), i64>,
    /// Files another copy of the app on this computer still shows, from the
    /// list the copies keep beside the shared store (`AssetReferences`).
    pub elsewhere: HashSet<String>,
    /// Tool output a trim would shorten, by chat: how many events, and about
    /// how many bytes it would save.
    pub trimmable: HashMap<String, (i64, i64)>,
    /// The files each archived chat names, kept for as long as it is
    /// archived.
    pub archived: HashMap<String, Vec<String>>,
}

impl Indexed {
    /// Whether this file is still shown by any chat the index holds, leaving
    /// out the chats named in `gone`.
    pub fn in_use(&self, asset: &str, gone: &HashSet<String>) -> bool {
        if self.elsewhere.contains(asset) {
            return true;
        }
        if self
            .archived
            .iter()
            .any(|(id, assets)| !gone.contains(id) && assets.iter().any(|a| a == asset))
        {
            return true;
        }
        self.refs
            .iter()
            .any(|r| r.asset == asset && !gone.contains(&r.session_id) && self.still_shows(r))
    }

    /// Every file `in_use` would say is in use, found in one pass, for
    /// checking many files at once: asking `in_use` of each file in a large
    /// store reads every chat's names once per file.
    pub fn shown<'a>(&'a self, gone: &HashSet<String>) -> HashSet<&'a str> {
        let refs = self
            .refs
            .iter()
            .filter(|r| !gone.contains(&r.session_id) && self.still_shows(r))
            .map(|r| r.asset.as_str());
        let archived = self
            .archived
            .iter()
            .filter(|(id, _)| !gone.contains(*id))
            .flat_map(|(_, assets)| assets.iter().map(String::as_str));
        self.elsewhere.iter().map(String::as_str).chain(archived).chain(refs).collect()
    }

    /// Whether this chat still shows the file it names: not when the chat's
    /// files of that kind were cleared through an event at or after this one.
    fn still_shows(&self, r: &AssetRef) -> bool {
        self.cleared
            .get(&(r.session_id.clone(), Kind::of(&r.asset)))
            .is_none_or(|through| r.last_seq > *through)
    }
}

/// How far the index has got, for the screen to show while it fills.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub chats: usize,
    pub measured: usize,
    /// Every chat has been measured at least once.
    pub ready: bool,
}

impl Progress {
    pub fn ready(&self) -> bool {
        self.ready
    }
}

/// Raised when the index learns to count something new in old events.
const INDEX_VERSION: i64 = 2;

fn asset_name() -> &'static Regex {
    static NAME: OnceLock<Regex> = OnceLock::new();
    NAME.get_or_init(|| Regex::new(r"\b[0-9a-f]{64}\.[a-z0-9]{1,12}\b").expect("asset pattern"))
}

/// Every stored file name in one event's text.
pub fn names_in(text: &str) -> impl Iterator<Item = &str> {
    asset_name().find_iter(text).map(|found| found.as_str())
}

pub struct StorageIndex {
    path: PathBuf,
    chats: PathBuf,
    // A preview can open the index alongside its first background fill.
    // Serialize setup only, so both cannot try to enable WAL at once.
    opening: Mutex<()>,
    /// One fill at a time; a second caller waits and then finds little to do.
    filling: Mutex<()>,
    progress: Mutex<Progress>,
    /// Whether one fill has ever finished, after which a fill only catches up
    /// and is quick enough to wait for.
    filled: std::sync::atomic::AtomicBool,
    /// Counts the fills that changed what the index holds, so a caller can
    /// tell that nothing moved since it last looked (`changes`).
    changes: std::sync::atomic::AtomicU64,
}

impl StorageIndex {
    pub fn new(path: PathBuf, chats: PathBuf) -> Self {
        Self {
            path,
            chats,
            opening: Mutex::new(()),
            filling: Mutex::new(()),
            progress: Mutex::new(Progress::default()),
            filled: std::sync::atomic::AtomicBool::new(false),
            changes: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// A number that moves whenever a fill changed what the index holds.
    pub fn changes(&self) -> u64 {
        self.changes.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn filled(&self) -> bool {
        self.filled.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Start a fill on a thread of its own unless one is under way.
    pub fn fill_in_background(self: &std::sync::Arc<Self>) {
        if self.filling.try_lock().is_err() {
            return;
        }
        let index = self.clone();
        std::thread::spawn(move || {
            if let Err(error) = index.refresh() {
                tracing::warn!(%error, "storage index not filled");
            }
        });
    }

    /// How far the last fill got, without waiting for one under way.
    pub fn progress(&self) -> Progress {
        *self.progress.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn open(&self) -> rusqlite::Result<Connection> {
        let _opening = self.opening.lock().unwrap_or_else(|p| p.into_inner());
        let connection = Connection::open(&self.path)?;
        connection.busy_timeout(Duration::from_secs(10))?;
        connection.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS measured (
               session_id TEXT PRIMARY KEY,
               through_seq INTEGER NOT NULL,
               bytes INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS asset_ref (
               asset TEXT NOT NULL,
               session_id TEXT NOT NULL,
               last_seq INTEGER NOT NULL,
               PRIMARY KEY (asset, session_id)
             ) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS asset_ref_by_session ON asset_ref(session_id);
             CREATE TABLE IF NOT EXISTS cleared (
               session_id TEXT NOT NULL,
               kind TEXT NOT NULL,
               through_seq INTEGER NOT NULL,
               PRIMARY KEY (session_id, kind)
             );
             CREATE TABLE IF NOT EXISTS trimmable (
               session_id TEXT PRIMARY KEY,
               events INTEGER NOT NULL,
               bytes INTEGER NOT NULL
             );
             -- How many times each chat's events had been rewritten in place
             -- when it was last measured (`event_rewrite` in the chat record).
             CREATE TABLE IF NOT EXISTS rewrite_seen (
               session_id TEXT PRIMARY KEY,
               generation INTEGER NOT NULL
             );
             -- The newest stored event a fill has looked at (`event.rowid` in
             -- the chat record), so the next asks only the chats that stored
             -- one since.
             CREATE TABLE IF NOT EXISTS kept (
               name TEXT PRIMARY KEY,
               value INTEGER NOT NULL
             );
             -- Each row of a chat as last measured, so a chat that changed
             -- is measured by its changed rows alone: `source` is item,
             -- detail, notice or view; `saves` what a trim would free.
             CREATE TABLE IF NOT EXISTS row_measure (
               session_id TEXT NOT NULL,
               source TEXT NOT NULL,
               key TEXT NOT NULL,
               bytes INTEGER NOT NULL,
               saves INTEGER NOT NULL,
               PRIMARY KEY (session_id, source, key)
             ) WITHOUT ROWID;
             -- The stored files each of those rows names, with its seq.
             CREATE TABLE IF NOT EXISTS row_asset (
               session_id TEXT NOT NULL,
               source TEXT NOT NULL,
               key TEXT NOT NULL,
               asset TEXT NOT NULL,
               seq INTEGER NOT NULL,
               PRIMARY KEY (session_id, source, key, asset)
             ) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS row_asset_by_asset ON row_asset(session_id, asset, seq);
             -- The newest item seq (`transcript_projection.projected_seq`)
             -- each chat's items were measured through.
             CREATE TABLE IF NOT EXISTS measured_items (
               session_id TEXT PRIMARY KEY,
               through_seq INTEGER NOT NULL
             );",
        )?;
        // An index written before it counted long tool output never reads
        // old events again, so it measures every chat once more. What a
        // cleanup cleared is kept.
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version < INDEX_VERSION {
            connection.execute_batch(&format!(
                "BEGIN IMMEDIATE;
                 DELETE FROM measured; DELETE FROM asset_ref; DELETE FROM trimmable; DELETE FROM rewrite_seen;
                 DELETE FROM kept; DELETE FROM row_measure; DELETE FROM row_asset; DELETE FROM measured_items;
                 PRAGMA user_version = {INDEX_VERSION};
                 COMMIT;"
            ))?;
        }
        Ok(connection)
    }

    fn open_chats(&self) -> rusqlite::Result<Connection> {
        let connection = Connection::open_with_flags(
            &self.chats,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        connection.busy_timeout(Duration::from_secs(10))?;
        Ok(connection)
    }

    /// Catch every chat up to its newest event, and forget the chats that are
    /// gone. Blocking: call it off the async threads.
    pub fn refresh(&self) -> Result<Progress, String> {
        let _filling = self.filling.lock().unwrap_or_else(|p| p.into_inner());
        let report = |progress: Progress| {
            *self.progress.lock().unwrap_or_else(|p| p.into_inner()) = progress;
            progress
        };
        if !self.chats.exists() {
            self.filled.store(true, std::sync::atomic::Ordering::Relaxed);
            return Ok(report(Progress { ready: true, ..Progress::default() }));
        }
        let text = |e: rusqlite::Error| e.to_string();
        let chats = self.open_chats().map_err(text)?;
        let mut index = self.open().map_err(text)?;
        let sessions: Vec<String> = chats
            .prepare("SELECT id FROM session")
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .map_err(text)?;
        let known: HashMap<String, i64> = index
            .prepare("SELECT session_id, through_seq FROM measured")
            .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
            .map_err(text)?;
        let present: HashSet<&str> = sessions.iter().map(String::as_str).collect();
        let gone: Vec<&String> = known.keys().filter(|id| !present.contains(id.as_str())).collect();
        let moved = || self.changes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if !gone.is_empty() {
            moved();
            let transaction = index.transaction().map_err(text)?;
            for id in gone {
                for table in ["measured", "asset_ref", "cleared", "trimmable", "rewrite_seen", "row_measure", "row_asset", "measured_items"] {
                    transaction
                        .execute(&format!("DELETE FROM {table} WHERE session_id = ?1"), [id])
                        .map_err(text)?;
                }
            }
            transaction.commit().map_err(text)?;
        }
        if self.forget_rewritten(&chats, &mut index).map_err(text)? {
            moved();
        }
        // Only the chats that stored an event since the last fill are asked
        // for their newest; with thousands of chats, asking each one was most
        // of what a fill that found nothing read.
        let seen: Option<i64> = index
            .query_row("SELECT value FROM kept WHERE name = 'events_seen'", [], |r| r.get(0))
            .optional()
            .map_err(text)?;
        let (spoke, newest_event) = super::store::chats_with_events_after(&chats, seen).map_err(text)?;
        let known: HashMap<String, i64> = index
            .prepare("SELECT session_id, through_seq FROM measured")
            .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
            .map_err(text)?;
        let mut progress = Progress {
            chats: sessions.len(),
            measured: self.progress().measured.min(sessions.len()),
            ready: self.filled(),
        };
        // A fill that only catches up is not shown as starting again.
        let mut counted = 0;
        for id in &sessions {
            let through = known.get(id).copied().unwrap_or(i64::MIN);
            let quiet = known.contains_key(id) && spoke.as_ref().is_some_and(|spoke| !spoke.contains(id));
            let newest: Option<i64> = if quiet {
                None
            } else {
                chats
                    .query_row("SELECT event_seq FROM transcript_projection WHERE session_id = ?1", [id], |r| r.get(0))
                    .optional()
                    .map_err(text)?
            };
            if newest.is_some_and(|newest| newest > through) {
                moved();
                let since = known.get(id).copied();
                self.measure(&chats, &mut index, id, newest.unwrap_or_default(), since).map_err(text)?;
            } else if !known.contains_key(id) {
                moved();
                index
                    .execute(
                        "INSERT OR IGNORE INTO measured (session_id, through_seq, bytes) VALUES (?1, ?2, 0)",
                        params![id, through.max(-1)],
                    )
                    .map_err(text)?;
            }
            counted += 1;
            if counted > progress.measured && counted % 50 == 0 {
                progress.measured = counted;
                report(progress);
            }
        }
        if seen != Some(newest_event) {
            index
                .execute(
                    "INSERT INTO kept (name, value) VALUES ('events_seen', ?1)
                     ON CONFLICT(name) DO UPDATE SET value = excluded.value",
                    [newest_event],
                )
                .map_err(text)?;
        }
        progress.measured = sessions.len();
        progress.ready = true;
        self.filled.store(true, std::sync::atomic::Ordering::Relaxed);
        Ok(report(progress))
    }

    /// Chats whose events were rewritten in place since they were measured
    /// (shortened, cleaned of base64, restored from an archive) are measured
    /// again from their first event. What a rule removed stays removed.
    fn forget_rewritten(&self, chats: &Connection, index: &mut Connection) -> rusqlite::Result<bool> {
        let has_table = chats
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'event_rewrite'",
                [],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !has_table {
            return Ok(false);
        }
        let now: Vec<(String, i64)> = chats
            .prepare("SELECT session_id, generation FROM event_rewrite")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let seen: HashMap<String, i64> = index
            .prepare("SELECT session_id, generation FROM rewrite_seen")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let changed: Vec<&(String, i64)> = now.iter().filter(|(id, at)| seen.get(id) != Some(at)).collect();
        if changed.is_empty() {
            return Ok(false);
        }
        let transaction = index.transaction()?;
        for (id, generation) in changed {
            for table in ["measured", "asset_ref", "trimmable", "row_measure", "row_asset", "measured_items"] {
                transaction.execute(&format!("DELETE FROM {table} WHERE session_id = ?1"), [id])?;
            }
            transaction.execute(
                "INSERT INTO rewrite_seen (session_id, generation) VALUES (?1, ?2)
                 ON CONFLICT(session_id) DO UPDATE SET generation = ?2",
                params![id, generation],
            )?;
        }
        transaction.commit()?;
        Ok(true)
    }

    /// Bring one chat's measure up to its event numbered `newest`. A chat
    /// measured before (`since`, the event it was measured through) is
    /// measured by the rows changed since then, through
    /// `transcript_item_changed` and the seq keys of its notices; one never
    /// measured, or rewritten since (`forget_rewritten`), is read whole. Each
    /// row's bytes, what a trim would free from it and the stored files it
    /// names are kept per row, so the chat's totals move by what changed.
    fn measure(&self, chats: &Connection, index: &mut Connection, id: &str, newest: i64, since: Option<i64>) -> rusqlite::Result<()> {
        let items_through: i64 = chats
            .query_row("SELECT projected_seq FROM transcript_projection WHERE session_id=?1", [id], |r| r.get(0))
            .optional()?
            .unwrap_or(0);
        let items_since: Option<i64> = match since {
            Some(_) => index
                .query_row("SELECT through_seq FROM measured_items WHERE session_id=?1", [id], |r| r.get(0))
                .optional()?,
            None => None,
        };
        let whole = since.is_none() || items_since.is_none();
        let (since, items_since) = (since.unwrap_or(i64::MIN), items_since.unwrap_or(i64::MIN));
        // (source, key, seq, bytes, saves, text naming files)
        let mut rows: Vec<(&'static str, String, i64, i64, i64, Option<String>)> = Vec::new();
        let mut removed: Vec<(&'static str, String)> = Vec::new();
        let named = |text: &str| (instr_asset(text)).then(|| text.to_string());
        {
            let mut items = chats.prepare_cached(
                "SELECT item_key, updated_seq, json FROM transcript_item INDEXED BY transcript_item_changed
                  WHERE session_id=?1 AND updated_seq>?2",
            )?;
            let mut detail = chats.prepare_cached("SELECT input, output, diff FROM tool_detail WHERE session_id=?1 AND tool_call_id=?2")?;
            let mut found = items.query(params![id, items_since])?;
            while let Some(row) = found.next()? {
                let key: String = row.get(0)?;
                let seq: i64 = row.get(1)?;
                let json: String = row.get(2)?;
                rows.push(("item", key.clone(), seq, json.len() as i64, 0, named(&json)));
                if let Some(call) = key.strip_prefix("tool:") {
                    if let Some(row) = detail
                        .query_row(params![id, call], |r| {
                            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?))
                        })
                        .optional()?
                    {
                        rows.push(detail_row(call, seq, row));
                    }
                }
            }
        }
        if whole {
            // A call's detail kept without its item (a truncated chat) counts too.
            let mut details = chats.prepare("SELECT tool_call_id, input, output, diff FROM tool_detail WHERE session_id=?1")?;
            let measured: HashSet<String> = rows.iter().filter(|row| row.0 == "detail").map(|row| row.1.clone()).collect();
            let mut found = details.query([id])?;
            while let Some(row) = found.next()? {
                let call: String = row.get(0)?;
                if !measured.contains(&call) {
                    rows.push(detail_row(&call, 0, (row.get(1)?, row.get(2)?, row.get(3)?)));
                }
            }
        } else {
            let mut gone = chats.prepare_cached(
                "SELECT item_key FROM removed_item AS removed WHERE session_id=?1 AND seq>?2
                   AND NOT EXISTS (SELECT 1 FROM transcript_item AS item
                     WHERE item.session_id=removed.session_id AND item.item_key=removed.item_key)",
            )?;
            for key in gone.query_map(params![id, items_since], |r| r.get::<_, String>(0))? {
                let key = key?;
                if let Some(call) = key.strip_prefix("tool:") {
                    removed.push(("detail", call.to_string()));
                }
                removed.push(("item", key));
            }
        }
        {
            let mut notices = chats.prepare_cached("SELECT seq, json FROM chat_notice WHERE session_id=?1 AND seq>?2")?;
            for row in notices.query_map(params![id, since], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
                let (seq, json) = row?;
                rows.push(("notice", seq.to_string(), seq, json.len() as i64, 0, named(&json)));
            }
            let mut views = chats.prepare_cached("SELECT slot, seq, json FROM view_event WHERE session_id=?1 AND seq>?2")?;
            for row in views.query_map(params![id, since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))? {
                let (slot, seq, json) = row?;
                rows.push(("view", slot, seq, json.len() as i64, 0, named(&json)));
            }
        }

        let transaction = index.transaction()?;
        if whole {
            for table in ["row_measure", "row_asset", "asset_ref", "trimmable"] {
                transaction.execute(&format!("DELETE FROM {table} WHERE session_id = ?1"), [id])?;
            }
        }
        // The stored files whose last naming may have moved.
        let mut touched: HashSet<String> = HashSet::new();
        let forget = |source: &str, key: &str, touched: &mut HashSet<String>| -> rusqlite::Result<()> {
            let mut assets = transaction.prepare_cached("SELECT asset FROM row_asset WHERE session_id=?1 AND source=?2 AND key=?3")?;
            for asset in assets.query_map(params![id, source, key], |r| r.get::<_, String>(0))? {
                touched.insert(asset?);
            }
            transaction.prepare_cached("DELETE FROM row_asset WHERE session_id=?1 AND source=?2 AND key=?3")?.execute(params![id, source, key])?;
            transaction.prepare_cached("DELETE FROM row_measure WHERE session_id=?1 AND source=?2 AND key=?3")?.execute(params![id, source, key])?;
            Ok(())
        };
        for (source, key) in &removed {
            forget(source, key, &mut touched)?;
        }
        for (source, key, seq, bytes, saves, text) in &rows {
            if !whole {
                forget(source, key, &mut touched)?;
            }
            transaction
                .prepare_cached("INSERT OR REPLACE INTO row_measure (session_id, source, key, bytes, saves) VALUES (?1,?2,?3,?4,?5)")?
                .execute(params![id, source, key, bytes, saves])?;
            for asset in text.as_deref().into_iter().flat_map(names_in).collect::<HashSet<_>>() {
                touched.insert(asset.to_string());
                transaction
                    .prepare_cached("INSERT OR REPLACE INTO row_asset (session_id, source, key, asset, seq) VALUES (?1,?2,?3,?4,?5)")?
                    .execute(params![id, source, key, asset, seq])?;
            }
        }
        for asset in &touched {
            let last: Option<i64> = transaction.query_row(
                "SELECT MAX(seq) FROM row_asset WHERE session_id=?1 AND asset=?2",
                params![id, asset],
                |r| r.get(0),
            )?;
            match last {
                Some(seq) => transaction.execute(
                    "INSERT INTO asset_ref (asset, session_id, last_seq) VALUES (?1, ?2, ?3)
                     ON CONFLICT(asset, session_id) DO UPDATE SET last_seq = ?3",
                    params![asset, id, seq],
                )?,
                None => transaction.execute("DELETE FROM asset_ref WHERE asset=?1 AND session_id=?2", params![asset, id])?,
            };
        }
        let (bytes, long, spare): (i64, i64, i64) = transaction.query_row(
            "SELECT COALESCE(SUM(bytes),0), COALESCE(SUM(saves > 0),0), COALESCE(SUM(saves),0) FROM row_measure WHERE session_id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        transaction.execute(
            "INSERT INTO measured (session_id, through_seq, bytes) VALUES (?1, ?2, ?3)
             ON CONFLICT(session_id) DO UPDATE SET through_seq = ?2, bytes = ?3",
            params![id, newest, bytes],
        )?;
        transaction.execute(
            "INSERT INTO measured_items (session_id, through_seq) VALUES (?1, ?2)
             ON CONFLICT(session_id) DO UPDATE SET through_seq = ?2",
            params![id, items_through],
        )?;
        transaction.execute("DELETE FROM trimmable WHERE session_id = ?1", [id])?;
        if long > 0 {
            transaction.execute(
                "INSERT INTO trimmable (session_id, events, bytes) VALUES (?1, ?2, ?3)",
                params![id, long, spare],
            )?;
        }
        transaction.commit()?;
        if whole && bytes > HEAVY_BATCH {
            std::thread::sleep(REST);
        }
        Ok(())
    }

    /// The chat database this index reads, which names this copy of the app
    /// in the list the copies share.
    pub fn chats_path(&self) -> &Path {
        &self.chats
    }

    /// Everything the index holds.
    pub fn read(&self) -> Result<Indexed, String> {
        let text = |e: rusqlite::Error| e.to_string();
        let index = self.open().map_err(text)?;
        let chats = index
            .prepare("SELECT session_id, bytes, through_seq FROM measured")
            .and_then(|mut s| {
                s.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?))))?
                    .collect()
            })
            .map_err(text)?;
        let refs = index
            .prepare("SELECT asset, session_id, last_seq FROM asset_ref")
            .and_then(|mut s| {
                s.query_map([], |r| {
                    Ok(AssetRef {
                        asset: r.get(0)?,
                        session_id: r.get(1)?,
                        last_seq: r.get(2)?,
                    })
                })?
                .collect()
            })
            .map_err(text)?;
        let cleared = index
            .prepare("SELECT session_id, kind, through_seq FROM cleared")
            .and_then(|mut s| {
                s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get(2)?)))?
                    .collect::<rusqlite::Result<Vec<(String, String, i64)>>>()
            })
            .map_err(text)?
            .into_iter()
            .filter_map(|(id, kind, through)| Kind::from_word(&kind).map(|kind| ((id, kind), through)))
            .collect();
        let trimmable = index
            .prepare("SELECT session_id, events, bytes FROM trimmable")
            .and_then(|mut s| {
                s.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?))))?
                    .collect()
            })
            .map_err(text)?;
        Ok(Indexed {
            chats,
            refs,
            cleared,
            trimmable,
            ..Indexed::default()
        })
    }

    /// Write down that these chats' images or files are removed through the
    /// event given.
    pub fn mark_cleared(&self, cleared: &[(String, Kind, i64)]) -> Result<(), String> {
        let text = |e: rusqlite::Error| e.to_string();
        let mut index = self.open().map_err(text)?;
        let transaction = index.transaction().map_err(text)?;
        for (id, kind, through) in cleared {
            transaction
                .execute(
                    "INSERT INTO cleared (session_id, kind, through_seq) VALUES (?1, ?2, ?3)
                     ON CONFLICT(session_id, kind) DO UPDATE SET through_seq = MAX(through_seq, ?3)",
                    params![id, kind.word(), through],
                )
                .map_err(text)?;
        }
        transaction.commit().map_err(text)
    }

    /// Whether the chat database hands freed pages back to the disk.
    pub fn reclaims(&self) -> bool {
        self.open_chats()
            .and_then(|chats| chats.query_row("PRAGMA auto_vacuum", [], |r| r.get::<_, i64>(0)))
            .is_ok_and(|mode| mode == 2)
    }

    /// Bytes no chat uses inside the chat database, which new chats fill
    /// before the file grows again.
    pub fn unused_chat_bytes(&self) -> Option<u64> {
        let chats = self.open_chats().ok()?;
        let pages: i64 = chats.query_row("PRAGMA freelist_count", [], |r| r.get(0)).optional().ok()??;
        let size: i64 = chats.query_row("PRAGMA page_size", [], |r| r.get(0)).optional().ok()??;
        Some((pages.max(0) * size.max(0)) as u64)
    }
}

/// Which stored files each copy of the app on this computer references, kept
/// beside the media store the copies share. Every copy writes its own list
/// before it plans a cleanup and reads the others', so one copy never removes
/// a file that another copy's chat still shows. A copy is identified by the
/// path of its chat database; a copy whose database has been removed (a deleted
/// worktree) no longer references anything.
pub struct AssetReferences {
    path: PathBuf,
    media: PathBuf,
}

impl AssetReferences {
    pub const FILE: &'static str = ".references.db";

    pub fn beside(media: &Path) -> Self {
        Self { path: media.join(Self::FILE),
            media: media.to_path_buf(),
        }
    }

    fn open(&self) -> rusqlite::Result<Connection> {
        super::store::legacy_names::rename_asset_reference_file(&self.media, Self::FILE);
        let connection = Connection::open(&self.path)?;
        connection.busy_timeout(Duration::from_secs(10))?;
        super::store::legacy_names::rename_asset_reference_table(&connection)?;
        connection.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS asset_reference (
               copy TEXT NOT NULL,
               asset TEXT NOT NULL,
               PRIMARY KEY (copy, asset)
             ) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS asset_reference_by_asset ON asset_reference(asset);
             CREATE TABLE IF NOT EXISTS copies (
               copy TEXT PRIMARY KEY,
               published_at INTEGER NOT NULL
             );",
        )?;
        Ok(connection)
    }

    /// Write down what this copy shows now, its archived chats included, and
    /// forget copies that have been removed.
    pub fn publish(&self, copy: &Path, indexed: &Indexed) -> Result<(), String> {
        let text = |e: rusqlite::Error| e.to_string();
        let copy_name = copy.to_string_lossy().to_string();
        let shown: HashSet<&str> = indexed
            .refs
            .iter()
            .filter(|r| indexed.still_shows(r))
            .map(|r| r.asset.as_str())
            .chain(indexed.archived.values().flatten().map(String::as_str))
            .collect();
        let mut connection = self.open().map_err(text)?;
        let copies: Vec<String> = connection
            .prepare("SELECT DISTINCT copy FROM asset_reference")
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .map_err(text)?;
        let had: HashSet<String> = connection
            .prepare("SELECT asset FROM asset_reference WHERE copy = ?1")
            .and_then(|mut s| s.query_map([&copy_name], |r| r.get(0))?.collect())
            .map_err(text)?;
        let transaction = connection.transaction().map_err(text)?;
        for other in copies.iter().filter(|other| **other != copy_name && !Path::new(other).exists()) {
            transaction.execute("DELETE FROM asset_reference WHERE copy = ?1", [other]).map_err(text)?;
            transaction.execute("DELETE FROM copies WHERE copy = ?1", [other]).map_err(text)?;
        }
        transaction
            .execute(
                "INSERT INTO copies (copy, published_at) VALUES (?1, ?2)
                 ON CONFLICT(copy) DO UPDATE SET published_at = ?2",
                params![copy_name, chrono::Utc::now().timestamp()],
            )
            .map_err(text)?;
        for asset in had.iter().filter(|asset| !shown.contains(asset.as_str())) {
            transaction
                .execute("DELETE FROM asset_reference WHERE copy = ?1 AND asset = ?2", params![copy_name, asset])
                .map_err(text)?;
        }
        for asset in shown.iter().filter(|asset| !had.contains(**asset)) {
            transaction
                .execute("INSERT OR IGNORE INTO asset_reference (copy, asset) VALUES (?1, ?2)", params![copy_name, asset])
                .map_err(text)?;
        }
        transaction.commit().map_err(text)
    }

    /// Say that what `copy` last wrote down still stands, without reading
    /// or comparing the list again.
    pub fn still_stands(&self, copy: &Path) -> Result<(), String> {
        let text = |e: rusqlite::Error| e.to_string();
        let connection = self.open().map_err(text)?;
        connection
            .execute(
                "UPDATE copies SET published_at = ?2 WHERE copy = ?1",
                params![copy.to_string_lossy().as_ref(), chrono::Utc::now().timestamp()],
            )
            .map(|_| ())
            .map_err(text)
    }

    /// Whether `copy` has said what it shows within the last `within`.
    pub fn published_lately(&self, copy: &Path, within: Duration) -> bool {
        let Ok(connection) = self.open() else {
            return false;
        };
        connection
            .query_row(
                "SELECT published_at FROM copies WHERE copy = ?1",
                [copy.to_string_lossy().as_ref()],
                |r| r.get::<_, i64>(0),
            )
            .ok()
            .is_some_and(|at| chrono::Utc::now().timestamp() - at <= within.as_secs() as i64)
    }

    /// The files any other copy still shows.
    pub fn elsewhere(&self, copy: &Path) -> Result<HashSet<String>, String> {
        let text = |e: rusqlite::Error| e.to_string();
        let connection = self.open().map_err(text)?;
        let mut referenced: HashSet<String> = connection
            .prepare("SELECT DISTINCT asset FROM asset_reference WHERE copy != ?1")
            .and_then(|mut s| s.query_map([copy.to_string_lossy().as_ref()], |r| r.get(0))?.collect())
            .map_err(text)?;
        // An older build running at the same time still writes the old file.
        referenced.extend(super::store::legacy_names::old_asset_references(
            &self.media,
            copy,
        ));
        Ok(referenced)
    }
}

/// The path of one stored file, when the name is one this store could hold.
pub fn stored_file(media: &Path, asset: &str) -> Option<PathBuf> {
    let (digest, ext) = asset.split_once('.')?;
    let fits = digest.len() == 64
        && digest.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && !ext.is_empty()
        && ext.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    fits.then(|| media.join(asset))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chat record as the app keeps it, and its raw connection.
    fn chats_db(path: &Path) -> Chats {
        let store = crate::workbench::store::Store::open(path).unwrap();
        Chats { connection: Connection::open(path).unwrap(), store }
    }

    #[test]
    fn a_fresh_preview_and_background_fill_can_open_the_index_together() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workbench.db");
        let chats = chats_db(&path);
        chats.chat("first");
        let index = StorageIndex::new(dir.path().join("storage.db"), path);
        let ready = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                ready.wait();
                index.refresh().unwrap();
            });
            ready.wait();
            index.read().unwrap();
        });
        assert!(index.read().unwrap().chats.contains_key("first"));
    }

    struct Chats {
        connection: Connection,
        store: crate::workbench::store::Store,
    }

    impl std::ops::Deref for Chats {
        type Target = Connection;
        fn deref(&self) -> &Connection {
            &self.connection
        }
    }

    impl Chats {
        fn chat(&self, id: &str) {
            self.connection
                .execute(
                    "INSERT INTO session (id,provider,project_id,project_path,cwd,permission_mode,origin,created_at,last_active_at)
                     VALUES (?1,'claude','p','/p','/p','default','app','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
                    [id],
                )
                .unwrap();
        }

        /// Append an event of `kind` with `fields` to chat `id` at `seq`.
        fn say(&self, id: &str, seq: i64, kind: &str, fields: serde_json::Value) {
            let mut value = serde_json::json!({"type": kind, "sessionId": id, "seq": seq, "at": "2026-01-01T00:00:00Z"});
            value.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
            assert!(self.store.append_event(&serde_json::from_value(value).unwrap()).unwrap());
        }

        /// A call that answered with `output`.
        fn call(&self, id: &str, seq: i64, output: &str) {
            let call = format!("call-{seq}");
            self.say(id, seq, "tool.started", serde_json::json!({"toolCallId": call, "name": "Bash"}));
            self.say(id, seq + 1, "tool.completed", serde_json::json!({"toolCallId": call, "output": output}));
        }
    }

    const PNG: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png";
    const PDF: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.pdf";

    #[test]
    fn a_file_another_copy_shows_is_in_use_until_that_copy_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("media");
        std::fs::create_dir_all(&media).unwrap();
        let copy = |name: &str, shows: &[&str]| {
            let folder = dir.path().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            let chats = chats_db(&folder.join("workbench.db"));
            chats.chat("c");
            for (seq, asset) in shows.iter().enumerate() {
                chats.say("c", seq as i64 + 1, "notice", serde_json::json!({"text": "a file", "asset": asset}));
            }
            let index = StorageIndex::new(folder.join("storage.db"), folder.join("workbench.db"));
            index.refresh().unwrap();
            (folder, index)
        };
        let (a_folder, a) = copy("a", &[PNG, PDF]);
        let (b_folder, b) = copy("b", &[PNG]);
        let references = AssetReferences::beside(&media);
        references
            .publish(&a_folder.join("workbench.db"), &a.read().unwrap()).unwrap();
        references
            .publish(&b_folder.join("workbench.db"), &b.read().unwrap()).unwrap();

        // Copy A has cleared its own chat's images: only B keeps the PNG.
        let mut seen_by_a = a.read().unwrap();
        a.mark_cleared(&[("c".into(), Kind::Images, 9), ("c".into(), Kind::Files, 9)]).unwrap();
        seen_by_a.cleared = a.read().unwrap().cleared;
        seen_by_a.elsewhere = references
            .elsewhere(&a_folder.join("workbench.db")).unwrap();
        assert!(seen_by_a.in_use(PNG, &HashSet::new()));
        assert!(!seen_by_a.in_use(PDF, &HashSet::new()));

        // Once B's folder has been removed, the next publish removes B's references.
        drop(b);
        std::fs::remove_dir_all(&b_folder).unwrap();
        references
            .publish(&a_folder.join("workbench.db"), &seen_by_a).unwrap();
        assert!(references
            .elsewhere(&a_folder.join("workbench.db")).unwrap().is_empty());
    }

    /// A chat measured a step at a time, by the rows changed at each step,
    /// ends with the measure a first reading of the whole chat gives: the same
    /// bytes, the same files at the same seq, the same output to trim.
    #[test]
    fn a_chat_measured_as_it_changes_matches_one_measured_whole() {
        let dir = tempfile::tempdir().unwrap();
        let chats = chats_db(&dir.path().join("workbench.db"));
        chats.chat("a");
        let stepwise = StorageIndex::new(dir.path().join("stepwise.db"), dir.path().join("workbench.db"));
        chats.say("a", 1, "notice", serde_json::json!({"text": "a file", "asset": PNG}));
        chats.call("a", 2, "short output");
        stepwise.refresh().unwrap();
        chats.call("a", 4, &"a line of output\n".repeat(TRIM_OVER / 17 + 100));
        chats.call("a", 9, &format!("wrote /assets/{PDF}"));
        stepwise.refresh().unwrap();
        chats.say("a", 11, "message.started", serde_json::json!({"messageId": "m", "role": "assistant"}));
        chats.say("a", 12, "text.delta", serde_json::json!({"messageId": "m", "text": format!("here is /assets/{PNG} again")}));
        chats.say("a", 13, "message.completed", serde_json::json!({"messageId": "m"}));
        stepwise.refresh().unwrap();
        let whole = StorageIndex::new(dir.path().join("whole.db"), dir.path().join("workbench.db"));
        whole.refresh().unwrap();
        let (stepwise, whole) = (stepwise.read().unwrap(), whole.read().unwrap());
        let refs = |read: &Indexed| {
            let mut refs: Vec<String> = read.refs.iter().map(|r| format!("{r:?}")).collect();
            refs.sort();
            refs
        };
        assert_eq!(stepwise.chats, whole.chats);
        assert_eq!(refs(&stepwise), refs(&whole));
        assert_eq!(stepwise.trimmable, whole.trimmable);
        assert_eq!(whole.trimmable["a"].0, 1);
        assert_eq!(refs(&whole).len(), 2, "{:?}", refs(&whole));
    }

    #[test]
    fn a_rewritten_chat_is_measured_again_and_long_output_is_counted() {
        let dir = tempfile::tempdir().unwrap();
        let chats = chats_db(&dir.path().join("workbench.db"));
        chats.chat("a");
        chats.call("a", 1, &"a line of output\n".repeat(TRIM_OVER / 17 + 100));
        // Long, but a trim leaves a widget whole, so it is not counted.
        chats.call("a", 3, &format!("atelier-widget {}", "x".repeat(TRIM_OVER + 1000)));
        let index = StorageIndex::new(dir.path().join("storage.db"), dir.path().join("workbench.db"));
        index.refresh().unwrap();
        let read = index.read().unwrap();
        assert_eq!(read.trimmable["a"].0, 1);
        let before = read.chats["a"].0;

        chats
            .execute_batch(
                "UPDATE tool_detail SET output = '\"short\"';
                 UPDATE transcript_item SET json = '{}';
                 CREATE TABLE IF NOT EXISTS event_rewrite (session_id TEXT PRIMARY KEY, generation INTEGER NOT NULL);
                 INSERT INTO event_rewrite VALUES ('a', 1);",
            )
            .unwrap();
        index.refresh().unwrap();
        let read = index.read().unwrap();
        assert!(read.chats["a"].0 < before / 10, "{}", read.chats["a"].0);
        assert!(!read.trimmable.contains_key("a"));
    }

    #[test]
    fn an_index_from_before_long_output_was_counted_measures_every_chat_again() {
        let dir = tempfile::tempdir().unwrap();
        let chats = chats_db(&dir.path().join("workbench.db"));
        chats.chat("a");
        chats.call("a", 1, &"a line of output\n".repeat(TRIM_OVER / 17 + 100));
        let index = StorageIndex::new(dir.path().join("storage.db"), dir.path().join("workbench.db"));
        index.refresh().unwrap();
        // As the older build left it: chat measured, no long output counted.
        let old = Connection::open(dir.path().join("storage.db")).unwrap();
        old.execute_batch("DELETE FROM trimmable; PRAGMA user_version = 0;").unwrap();
        drop(old);

        let index = StorageIndex::new(dir.path().join("storage.db"), dir.path().join("workbench.db"));
        index.refresh().unwrap();
        assert_eq!(index.read().unwrap().trimmable["a"].0, 1);
    }

    #[test]
    fn storage_index_reads_new_events_once_and_forgets_deleted_chats() {
        let dir = tempfile::tempdir().unwrap();
        let chats = chats_db(&dir.path().join("workbench.db"));
        chats.chat("a");
        chats.chat("b");
        chats.say("a", 1, "notice", serde_json::json!({"text": "an image", "images": [{"asset": PNG}]}));
        chats.say("a", 2, "notice", serde_json::json!({"text": "hi"}));
        chats.say("b", 1, "notice", serde_json::json!({"text": format!(r#"```atelier-widget {{"asset":"{PDF}"}}```"#)}));
        let index = StorageIndex::new(dir.path().join("storage.db"), dir.path().join("workbench.db"));
        assert!(index.refresh().unwrap().ready());
        let read = index.read().unwrap();
        assert_eq!(read.chats["a"].1, 2);
        assert!(read.chats["a"].0 > 0);
        assert!(read.refs.contains(&AssetRef { asset: PNG.into(), session_id: "a".into(), last_seq: 1 }));
        assert!(read.refs.contains(&AssetRef { asset: PDF.into(), session_id: "b".into(), last_seq: 1 }));

        chats.say("a", 3, "notice", serde_json::json!({"text": "again", "asset": PNG}));
        chats.execute("DELETE FROM session WHERE id = 'b'", []).unwrap();
        index.refresh().unwrap();
        let read = index.read().unwrap();
        assert!(!read.chats.contains_key("b"));
        assert_eq!(read.refs, vec![AssetRef { asset: PNG.into(), session_id: "a".into(), last_seq: 3 }]);
    }

    #[test]
    fn an_image_in_a_fork_is_in_use_after_its_source_is_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let chats = chats_db(&dir.path().join("workbench.db"));
        chats.chat("source");
        chats.say("source", 1, "message.started", serde_json::json!({"messageId": "m1", "role": "user"}));
        chats.say("source", 2, "image", serde_json::json!({"messageId": "m1", "image": {"type": "image", "asset": PNG}}));
        chats.say("source", 3, "message.completed", serde_json::json!({"messageId": "m1"}));
        let index = StorageIndex::new(dir.path().join("storage.db"), dir.path().join("workbench.db"));
        index.refresh().unwrap();
        assert!(index.read().unwrap().in_use(PNG, &HashSet::new()), "the source shows it");

        let source = chats.store.get_session("source").unwrap().unwrap();
        let mut fork = source.clone();
        fork.id = "fork".into();
        let end = chats.store.fork_point("source", None).unwrap().unwrap();
        chats.store.fork_session(&source, &fork, end).unwrap();
        chats.execute("DELETE FROM session WHERE id = 'source'", []).unwrap();
        index.refresh().unwrap();
        assert!(index.read().unwrap().in_use(PNG, &HashSet::new()));
    }

    #[test]
    fn a_cleared_file_is_in_use_only_where_a_later_event_names_it_again() {
        let mut indexed = Indexed::default();
        indexed.refs = vec![
            AssetRef { asset: PNG.into(), session_id: "a".into(), last_seq: 5 },
            AssetRef { asset: PNG.into(), session_id: "b".into(), last_seq: 9 },
        ];
        indexed.cleared.insert(("a".into(), Kind::Images), 5);
        let none = HashSet::new();
        assert!(indexed.in_use(PNG, &none), "chat b still shows it");
        assert!(!indexed.in_use(PNG, &HashSet::from(["b".to_string()])));
        indexed.cleared.insert(("b".into(), Kind::Images), 8);
        assert!(indexed.in_use(PNG, &none), "named again after b was cleared");
        // A file of the other kind is not covered by an images mark.
        indexed.refs.push(AssetRef { asset: PDF.into(), session_id: "a".into(), last_seq: 1 });
        assert!(indexed.in_use(PDF, &none));
    }

    #[test]
    fn the_files_shown_are_exactly_those_in_use_whichever_chats_are_gone() {
        let name = |n: usize, ext: &str| format!("{n:064x}.{ext}");
        let mut indexed = Indexed::default();
        for (n, session, seq) in [(1, "a", 5), (1, "b", 9), (2, "a", 3), (3, "b", 2), (4, "a", 7)] {
            for ext in ["png", "pdf"] {
                indexed.refs.push(AssetRef { asset: name(n, ext), session_id: session.into(), last_seq: seq });
            }
        }
        indexed.cleared.insert(("a".into(), Kind::Images), 5);
        indexed.cleared.insert(("b".into(), Kind::Files), 8);
        indexed.archived.insert("kept".into(), vec![name(5, "png"), name(3, "pdf")]);
        indexed.elsewhere.insert(name(6, "png"));
        let every: Vec<String> = (1..=7).flat_map(|n| [name(n, "png"), name(n, "pdf")]).collect();
        for gone in [vec![], vec!["a"], vec!["b"], vec!["kept"], vec!["a", "b", "kept"]] {
            let gone: HashSet<String> = gone.into_iter().map(String::from).collect();
            let shown = indexed.shown(&gone);
            for asset in &every {
                assert_eq!(shown.contains(asset.as_str()), indexed.in_use(asset, &gone), "{asset} without {gone:?}");
            }
        }
    }

    #[test]
    fn only_names_shaped_like_stored_files_are_paths() {
        let media = Path::new("/m");
        assert_eq!(stored_file(media, PNG), Some(media.join(PNG)));
        assert_eq!(stored_file(media, "../etc/passwd"), None);
        assert_eq!(stored_file(media, &PNG.replace(".png", "./x")), None);
        assert_eq!(Kind::of(PNG), Kind::Images);
        assert_eq!(Kind::of(PDF), Kind::Files);
    }
}

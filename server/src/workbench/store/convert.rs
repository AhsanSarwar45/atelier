//! The one-time move off the event log.
//!
//! Every chat used to keep every event it was sent in one table, and its
//! items, subagents, notices and counts were read back from it. Those now live
//! in their own rows, written as each event arrives. This fills them from the
//! log for each chat an older build wrote, then drops the log.
//!
//! Each chat is converted in its own transactions and marked when done, so a
//! conversion truncated goes on from the next chat the next time.

use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// How many events a chat's items are built from at a time.
const RUN: i64 = 256;

/// The kinds `keep_what_items_cannot_say` keeps something of.
const KEPT_KINDS: &str = "'provider.message','notice','tool.started','tool.completed','tool.progress','diff',\
     'message.started','message.completed','note','ask.permission','agent.started'";

impl Store {
    /// Convert every chat in the event log to rows, then drop the log.
    ///
    /// One move at a time: a lock file beside the database keeps a second
    /// process from moving, or dropping, while this one moves. The log is
    /// dropped only once every chat in it is checked as moved, in the same
    /// write transaction as the drop, so nothing can be appended between.
    pub(super) fn convert_event_log(&self) -> rusqlite::Result<()> {
        if !table_exists(&self.connection, "event")? {
            return Ok(());
        }
        let source = self.connection.path().filter(|path| !path.is_empty()).map(PathBuf::from);
        let _lock = match &source {
            Some(source) => Some(move_lock(source)?),
            None => None,
        };
        // Another process may have finished the move while this one waited.
        if !table_exists(&self.connection, "event")? {
            return Ok(());
        }
        self.connection
            .execute_batch("CREATE TABLE IF NOT EXISTS log_converted (session_id TEXT PRIMARY KEY) WITHOUT ROWID;")?;
        let started = std::time::Instant::now();
        let mut chats = self.logged_chats()?;
        {
            let mut converted = self.connection.prepare("SELECT 1 FROM log_converted WHERE session_id=?1")?;
            chats.retain(|chat| !converted.exists([chat]).unwrap_or(false));
        }
        tracing::info!(chats = chats.len(), "migrating chats from event log");
        match &source {
            Some(source) if chats.len() > 1 => self.move_in_parallel(source, &chats)?,
            _ => {
                for chat in &chats {
                    self.move_chat(chat)?;
                }
            }
        }
        let transaction =
            rusqlite::Transaction::new_unchecked(&self.connection, rusqlite::TransactionBehavior::Immediate)?;
        let unmoved = self.unmoved_chats()?;
        if !unmoved.is_empty() {
            // Moved again on the next open; the log stays until then.
            for chat in &unmoved {
                transaction.execute("DELETE FROM log_converted WHERE session_id=?1", [chat])?;
            }
            transaction.commit()?;
            tracing::error!(unmoved = unmoved.len(), first = %unmoved[0], "migration incomplete; keeping event table");
            return Ok(());
        }
        tracing::info!(seconds = started.elapsed().as_secs(), "all chats migrated; dropping event table");
        transaction.execute_batch(
            "DROP TABLE IF EXISTS event;
             DROP TABLE IF EXISTS event_ref;
             DROP TABLE IF EXISTS event_ref_filled;
             DROP TABLE IF EXISTS event_scrub;
             DROP TABLE IF EXISTS log_converted;",
        )?;
        transaction.commit()?;
        tracing::info!(seconds = started.elapsed().as_secs(), "the event log has been removed");
        Ok(())
    }

    /// Every chat in the log that is not marked moved, or whose rows stop
    /// short of its newest event.
    fn unmoved_chats(&self) -> rusqlite::Result<Vec<String>> {
        let mut newest = self.connection.prepare("SELECT MAX(seq) FROM event WHERE session_id=?1")?;
        let mut moved = self.connection.prepare(
            "SELECT p.projected_seq FROM log_converted c JOIN transcript_projection p USING (session_id)
              WHERE c.session_id=?1",
        )?;
        let mut unmoved = Vec::new();
        for chat in self.logged_chats()? {
            let newest: i64 = newest.query_row([&chat], |row| row.get(0))?;
            let reached: Option<i64> = moved.query_row([&chat], |row| row.get(0)).optional()?;
            if reached.is_none_or(|reached| reached < newest) {
                unmoved.push(chat);
            }
        }
        Ok(unmoved)
    }

    /// Fill one chat's rows from its log and mark it done. Says whether its
    /// items had to be built, as against kept from before.
    fn move_chat(&self, session_id: &str) -> rusqlite::Result<bool> {
        let mut built = false;
        while !self.build_items_from_log(session_id, &mut built)? {}
        self.keep_from_log(session_id)?;
        Ok(built)
    }

    /// Move `chats` on every core at once. Each worker builds its share into
    /// its own scratch database, reading the log from this one; this thread
    /// copies each finished batch in with one statement a table and marks
    /// its chats done, so a move truncated goes on from the next batch.
    fn move_in_parallel(&self, source: &Path, chats: &[String]) -> rusqlite::Result<()> {
        let workers = std::thread::available_parallelism().map_or(4, |count| count.get()).clamp(1, chats.len());
        let next = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        let (sender, receiver) = std::sync::mpsc::channel::<rusqlite::Result<PathBuf>>();
        let started = std::time::Instant::now();
        std::thread::scope(|scope| {
            for worker in 0..workers {
                let sender = sender.clone();
                let (next, failed) = (&next, &failed);
                scope.spawn(move || {
                    if let Err(error) = move_share(source, chats, next, failed, worker, &sender) {
                        failed.store(true, Ordering::Relaxed);
                        let _ = sender.send(Err(error));
                    }
                });
            }
            drop(sender);
            let mut moved = 0;
            for batch in receiver {
                match batch.and_then(|path| self.take_moved(&path)) {
                    Ok(count) => moved += count,
                    Err(error) => {
                        failed.store(true, Ordering::Relaxed);
                        return Err(error);
                    }
                }
                tracing::info!(moved, chats = chats.len(), seconds = started.elapsed().as_secs(), "migrating chats from event log");
            }
            Ok(())
        })
    }

    /// Copy one scratch database's chats in, mark them done and delete it.
    fn take_moved(&self, path: &Path) -> rusqlite::Result<usize> {
        self.connection.execute("ATTACH DATABASE ?1 AS moved", [path.to_string_lossy()])?;
        let taken = (|| {
            let transaction = self.connection.unchecked_transaction()?;
            // Items and subagents come back only for chats whose items were
            // built; the rest kept theirs.
            for (table, chats) in [
                ("transcript_projection", "log_converted"),
                ("chat_notice", "log_converted"),
                ("tool_detail", "log_converted"),
                ("view_event", "log_converted"),
                ("transcript_item", "built"),
                ("transcript_agent", "built"),
                ("removed_item", "built"),
            ] {
                let columns = columns(&transaction, table)?;
                let order = if table == "transcript_agent" { " ORDER BY rowid" } else { "" };
                transaction.execute(
                    &format!("DELETE FROM main.{table} WHERE session_id IN (SELECT session_id FROM moved.{chats})"),
                    [],
                )?;
                transaction.execute(
                    &format!(
                        "INSERT INTO main.{table} ({columns}) SELECT {columns} FROM moved.{table}
                          WHERE session_id IN (SELECT session_id FROM moved.{chats}){order}"
                    ),
                    [],
                )?;
            }
            let columns = columns(&transaction, "provider_event")?;
            transaction.execute(
                &format!("INSERT OR IGNORE INTO main.provider_event ({columns}) SELECT {columns} FROM moved.provider_event"),
                [],
            )?;
            transaction.execute(
                "INSERT INTO main.chat_change (session_id, changed)
                   SELECT session_id,
                          (SELECT COALESCE(MAX(changed),0) FROM main.chat_change) + row_number() OVER (ORDER BY session_id)
                     FROM moved.log_converted WHERE true
                 ON CONFLICT(session_id) DO UPDATE SET changed=excluded.changed",
                [],
            )?;
            let taken = transaction
                .execute("INSERT OR IGNORE INTO main.log_converted SELECT session_id FROM moved.log_converted", [])?;
            transaction.commit()?;
            Ok(taken)
        })();
        self.connection.execute("DETACH DATABASE moved", [])?;
        remove_scratch(path);
        taken
    }

    /// Bring a scratch database one chat further: copy the rows the source
    /// already holds for it, so a current chat keeps its items, then move it.
    fn move_chat_from_source(&self, session_id: &str, copies: &[String]) -> rusqlite::Result<()> {
        for copy in copies {
            self.connection.prepare_cached(copy)?.execute([session_id])?;
        }
        if self.move_chat(session_id)? {
            self.connection
                .prepare_cached("INSERT OR IGNORE INTO built VALUES (?1)")?
                .execute([session_id])?;
        }
        Ok(())
    }

    /// Every chat with an event, found one index probe a chat.
    fn logged_chats(&self) -> rusqlite::Result<Vec<String>> {
        let mut chats = Vec::new();
        let mut next: Option<String> =
            self.connection.query_row("SELECT MIN(session_id) FROM event", [], |row| row.get(0))?;
        let mut after = self.connection.prepare("SELECT MIN(session_id) FROM event WHERE session_id > ?1")?;
        while let Some(chat) = next {
            next = after.query_row([&chat], |row| row.get(0))?;
            chats.push(chat);
        }
        Ok(chats)
    }

    /// Bring a chat's items a run of events nearer its log, and say whether
    /// they hold all of it. A chat with none, or with items an older fold
    /// left, starts again from its last reset.
    fn build_items_from_log(&self, session_id: &str, built: &mut bool) -> rusqlite::Result<bool> {
        let (newest_seq, reset_seq): (i64, i64) = self.connection.query_row(
            "SELECT (SELECT COALESCE(MAX(seq),0) FROM event WHERE session_id=?1),
                    (SELECT COALESCE(MAX(seq),0) FROM event WHERE type='transcript.reset' AND session_id=?1)",
            [session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let stored: Option<(i64, i64, i64)> = self
            .connection
            .query_row(
                "SELECT projected_seq, reset_seq, fold_version FROM transcript_projection WHERE session_id=?1",
                [session_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let current = |(projected, stored_reset, fold): (i64, i64, i64)| {
            fold == TRANSCRIPT_FOLD_VERSION && stored_reset == reset_seq && projected >= newest_seq
        };
        if stored.is_some_and(current) {
            // Items an older build already folded may predate the column
            // that says how far the chat has gone.
            self.connection.execute(
                "UPDATE transcript_projection SET event_seq=MAX(event_seq,?2) WHERE session_id=?1",
                params![session_id, newest_seq],
            )?;
            return Ok(true);
        }
        *built = true;
        self.projected_agents.borrow_mut().remove(session_id);
        let transaction = self.connection.unchecked_transaction()?;
        let from = match stored {
            Some((projected, stored_reset, fold)) if fold == TRANSCRIPT_FOLD_VERSION && stored_reset == reset_seq => {
                projected
            }
            _ => {
                for table in ["transcript_item", "transcript_agent", "removed_item"] {
                    transaction.execute(&format!("DELETE FROM {table} WHERE session_id = ?1"), [session_id])?;
                }
                transaction.execute(
                    r#"INSERT INTO transcript_projection
                         (session_id,projected_seq,reset_seq,fold_version,event_seq)
                       VALUES (?1,?2,?2,?3,?4)
                       ON CONFLICT(session_id) DO UPDATE SET
                         projected_seq=excluded.projected_seq,
                         reset_seq=excluded.reset_seq,
                         fold_version=excluded.fold_version,
                         event_seq=excluded.event_seq,
                         live_agents='[]', finished_agents=0"#,
                    params![session_id, reset_seq, TRANSCRIPT_FOLD_VERSION, newest_seq],
                )?;
                reset_seq
            }
        };
        let provider = self.provider_of(session_id)?;
        let mut events = self.logged_events(session_id, from, newest_seq, RUN)?;
        for event in &mut events {
            in_todays_words(&provider, event);
        }
        let done = (events.len() as i64) < RUN;
        let reached = if done {
            newest_seq
        } else {
            events.last().and_then(|event| event.fields.get("seq")).and_then(Value::as_i64).unwrap_or(newest_seq)
        };
        if !events.is_empty() {
            let agents = self.projected_agents_without_ensuring(session_id)?;
            self.project_events(&transaction, session_id, &events, agents)?;
        }
        transaction.execute(
            "UPDATE transcript_projection SET projected_seq=?2, event_seq=MAX(event_seq,?3) WHERE session_id=?1",
            params![session_id, reached, newest_seq],
        )?;
        transaction.commit()?;
        Ok(done)
    }

    /// At most `limit` of the chat's logged events after `after` and up to `upto`.
    fn logged_events(&self, session_id: &str, after: i64, upto: i64, limit: i64) -> rusqlite::Result<Vec<Event>> {
        self.connection
            .prepare_cached(
                "SELECT seq, json FROM event WHERE session_id = ?1 AND seq > ?2 AND seq <= ?3
                  ORDER BY seq LIMIT ?4",
            )?
            .query_map(params![session_id, after, upto, limit], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .filter_map(|row| {
                let (seq, json) = match row {
                    Ok(row) => row,
                    Err(error) => return Some(Err(error)),
                };
                // A row that is not an event says nothing, as the log's own
                // reader would have refused it.
                let mut event: Event = serde_json::from_str(&json).ok()?;
                event.fields.insert("seq".to_string(), json!(seq));
                super::super::wire::bound_event(&mut event);
                Some(Ok(event))
            })
            .collect()
    }

    /// Keep from a chat's log what its items cannot say, in one transaction
    /// that also marks the chat done: the provider's ids, the notices, each
    /// call's whole input and output, the counts, the view and its place in
    /// the list of changed chats.
    fn keep_from_log(&self, session_id: &str) -> rusqlite::Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute(
            "INSERT OR IGNORE INTO provider_event
               SELECT session_id, provider, provider_thread_id, provider_event_id FROM event
                WHERE session_id=?1 AND provider IS NOT NULL AND provider_thread_id IS NOT NULL
                  AND provider_event_id IS NOT NULL",
            [session_id],
        )?;
        for table in ["chat_notice", "tool_detail"] {
            transaction.execute(&format!("DELETE FROM {table} WHERE session_id=?1"), [session_id])?;
        }
        transaction.execute(
            "UPDATE transcript_projection SET replied_seq=0, turns=0, tool_calls=0, subagents=0,
               forgettings=0, entries=0, timeline=0
              WHERE session_id=?1",
            [session_id],
        )?;
        let kept: Vec<(i64, String, String, String)> = self
            .connection
            .prepare(&format!(
                "SELECT seq, at, type, json FROM event WHERE session_id=?1 AND type IN ({KEPT_KINDS}) ORDER BY seq"
            ))?
            .query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let provider = self.provider_of(session_id)?;
        for (seq, at, kind, json) in kept {
            if let Ok(mut event) = serde_json::from_str::<Event>(&json) {
                in_todays_words(&provider, &mut event);
                self.keep_what_items_cannot_say(session_id, seq, &at, &kind, &event, &json)?;
            }
        }
        transaction.execute("DELETE FROM view_event WHERE session_id=?1", [session_id])?;
        let viewed: Vec<(i64, String)> = self
            .connection
            .prepare(&format!(
                "SELECT seq, json FROM event WHERE session_id=?1 AND type IN ('session.pinned',{}) ORDER BY seq",
                VIEW_STATUS_TYPES.iter().map(|kind| format!("'{kind}'")).collect::<Vec<_>>().join(",")
            ))?
            .query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (seq, json) in viewed {
            if let Ok(event) = serde_json::from_str::<Event>(&json) {
                self.file_view_event(session_id, seq, &event, &json)?;
            }
        }
        transaction.execute(
            "INSERT INTO chat_change (session_id, changed)
               VALUES (?1, (SELECT COALESCE(MAX(changed),0)+1 FROM chat_change))
             ON CONFLICT(session_id) DO UPDATE SET changed=excluded.changed",
            [session_id],
        )?;
        transaction.execute("INSERT OR IGNORE INTO log_converted VALUES (?1)", [session_id])?;
        transaction.commit()
    }
}

/// Give a logged event the words this build keeps its counts and its marks by:
/// the name of a note, and the file a command goes on writing to.
fn in_todays_words(provider: &str, event: &mut Event) {
    match event.kind {
        EventKind::Note => {
            let mut note = json!({"kind":"note", "noteKind":event.fields.get("kind")});
            crate::provider_cli::stored(provider, &mut note);
            event.fields.insert("kind".into(), note["noteKind"].take());
        }
        EventKind::ToolCompleted => {
            let answer = event.fields.get("output").and_then(Value::as_str).unwrap_or_default();
            if let Some(file) = crate::provider_cli::background_output(provider, answer) {
                event.fields.insert("backgroundOutput".into(), json!(file));
            }
        }
        _ => {}
    }
}

/// Chats a worker moves before handing its scratch database in.
const BATCH_CHATS: usize = 400;

/// One worker's part of `move_in_parallel`: take the next chat until none
/// are left, and hand in a scratch database every batch.
fn move_share(
    source: &Path,
    chats: &[String],
    next: &AtomicUsize,
    failed: &AtomicBool,
    worker: usize,
    sender: &std::sync::mpsc::Sender<rusqlite::Result<PathBuf>>,
) -> rusqlite::Result<()> {
    let mut batch = 0;
    let mut scratch: Option<(PathBuf, Store, Vec<String>, std::time::Instant, usize)> = None;
    loop {
        if failed.load(Ordering::Relaxed) {
            return Ok(());
        }
        let Some(chat) = chats.get(next.fetch_add(1, Ordering::Relaxed)) else {
            break;
        };
        if scratch.is_none() {
            batch += 1;
            let path = scratch_path(source, worker, batch);
            let (store, copies) = open_scratch(&path, source)?;
            scratch = Some((path, store, copies, std::time::Instant::now(), 0));
        }
        let (_, store, copies, began, count) = scratch.as_mut().expect("opened above");
        store.move_chat_from_source(chat, copies)?;
        *count += 1;
        if *count >= BATCH_CHATS || began.elapsed() >= Duration::from_secs(2) {
            let (path, store, ..) = scratch.take().expect("present");
            drop(store);
            if sender.send(Ok(path)).is_err() {
                return Ok(());
            }
        }
    }
    if let Some((path, store, ..)) = scratch {
        drop(store);
        let _ = sender.send(Ok(path));
    }
    Ok(())
}

/// Hold the move's lock file beside `source` until the guard drops,
/// waiting while another process holds it.
fn move_lock(source: &Path) -> rusqlite::Result<std::fs::File> {
    let mut name = source.as_os_str().to_os_string();
    name.push(".move-lock");
    let io = |error: std::io::Error| rusqlite::Error::ToSqlConversionFailure(Box::new(error));
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(name).map_err(io)?;
    file.lock().map_err(io)?;
    Ok(file)
}

fn scratch_path(source: &Path, worker: usize, batch: usize) -> PathBuf {
    let mut name = source.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".move-{worker}-{batch}"));
    source.with_file_name(name)
}

fn remove_scratch(path: &Path) {
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_os_string();
        name.push(suffix);
        let _ = std::fs::remove_file(name);
    }
}

/// A fresh database with every table, written without a journal, with the
/// source attached read-only as `old`. The log is read from there, since the
/// scratch database has none. Also gives the statements that copy one chat's
/// existing rows from the source.
fn open_scratch(path: &Path, source: &Path) -> rusqlite::Result<(Store, Vec<String>)> {
    remove_scratch(path);
    let store = Store::open_unmoved(path)?;
    // Dropped so that `event` names the source's log.
    store.connection.execute_batch(
        "DROP TABLE IF EXISTS event;
         PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF; PRAGMA cache_size = -16384;
         CREATE TABLE IF NOT EXISTS log_converted (session_id TEXT PRIMARY KEY) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS built (session_id TEXT PRIMARY KEY) WITHOUT ROWID;",
    )?;
    store
        .connection
        .execute("ATTACH DATABASE ?1 AS old", [format!("file:{}?mode=ro", uri_path(source))])?;
    store.connection.execute_batch("PRAGMA old.cache_size = -16384;")?;
    let mut copies = Vec::new();
    for table in ["transcript_projection", "transcript_item", "transcript_agent", "removed_item"] {
        let columns = columns(&store.connection, table)?;
        let order = if table == "transcript_agent" { " ORDER BY rowid" } else { "" };
        copies.push(format!(
            "INSERT OR REPLACE INTO main.{table} ({columns}) SELECT {columns} FROM old.{table} WHERE session_id=?1{order}"
        ));
    }
    // Which provider the chat is with, to read its events by.
    let columns = columns(&store.connection, "session")?;
    copies.push(format!("INSERT OR REPLACE INTO main.session ({columns}) SELECT {columns} FROM old.session WHERE id=?1"));
    Ok((store, copies))
}

/// A path written for a `file:` URI.
fn uri_path(path: &Path) -> String {
    let mut written = String::new();
    for byte in path.to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            written.push(byte as char);
        } else {
            written.push_str(&format!("%{byte:02X}"));
        }
    }
    written
}

/// A table's stored columns, as `main` has them, for copying rows across.
fn columns(connection: &Connection, table: &str) -> rusqlite::Result<String> {
    let names: Vec<String> = connection
        .prepare(&format!("PRAGMA main.table_info({table})"))?
        .query_map([], |row| row.get(1))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(names.join(","))
}

/// Write `events` into an event log as a build before this one kept it, for
/// the next `Store::open` of `path` to convert.
#[cfg(test)]
pub(crate) fn write_old_log(path: &std::path::Path, events: &[Event]) {
    let mut connection = Connection::open(path).unwrap();
    let transaction = connection.transaction().unwrap();
    transaction
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS event (
               session_id TEXT NOT NULL, seq INTEGER NOT NULL, at TEXT NOT NULL,
               type TEXT NOT NULL, json TEXT NOT NULL,
               provider TEXT, provider_thread_id TEXT, provider_event_id TEXT,
               PRIMARY KEY (session_id, seq));",
        )
        .unwrap();
    let mut insert = transaction
        .prepare(
            "INSERT INTO event (session_id, seq, at, type, json, provider, provider_thread_id, provider_event_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .unwrap();
    for event in events {
        let fields = &event.fields;
        let text = |name: &str| fields.get(name).and_then(Value::as_str).map(str::to_string);
        let identity = fields.get("providerEvent");
        let from = |name: &str| identity.and_then(|value| value.get(name)).and_then(Value::as_str).map(str::to_string);
        insert
            .execute(params![
                text("sessionId").unwrap(),
                fields.get("seq").and_then(Value::as_i64).unwrap(),
                text("at").unwrap_or_default(),
                serde_json::to_value(event.kind).unwrap().as_str().unwrap(),
                serde_json::to_string(event).unwrap(),
                from("provider"),
                from("threadId"),
                from("eventId"),
            ])
            .unwrap();
    }
    drop(insert);
    transaction.commit().unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(value: Value) -> Event {
        serde_json::from_value(value).unwrap()
    }

    fn chat_events() -> Vec<Event> {
        vec![
            event(json!({"type":"session.pinned","sessionId":"old","seq":1,"at":"t1","title":"Named manually","titleSource":"user"})),
            event(json!({"type":"message.started","sessionId":"old","seq":2,"at":"t2","messageId":"q","role":"user"})),
            event(json!({"type":"text.delta","sessionId":"old","seq":3,"at":"t2","messageId":"q","text":"find the bug"})),
            event(json!({"type":"message.completed","sessionId":"old","seq":4,"at":"t2","messageId":"q"})),
            event(json!({"type":"tool.started","sessionId":"old","seq":5,"at":"t3","toolCallId":"t","name":"Bash","input":{"command":"ls"}})),
            event(json!({"type":"tool.completed","sessionId":"old","seq":6,"at":"t3","toolCallId":"t","output":"a b c"})),
            event(json!({"type":"notice","sessionId":"old","seq":7,"at":"t4","text":"kept"})),
            event(json!({"type":"report.available","sessionId":"old","seq":8,"at":"t5","project":"keystone","slug":"review"})),
            event(json!({"type":"session.state","sessionId":"old","seq":9,"at":"t6","state":"idle"})),
        ]
    }

    fn chats_events(chats: usize) -> Vec<Event> {
        (0..chats)
            .flat_map(|chat| {
                chat_events().into_iter().map(move |event| {
                    let mut value = serde_json::to_value(&event).unwrap();
                    value["sessionId"] = json!(format!("chat-{chat}"));
                    serde_json::from_value::<Event>(value).unwrap()
                })
            })
            .collect()
    }

    /// Two opens of one older database at once, as two processes would: one
    /// moves while the other waits, and every chat comes through.
    #[test]
    fn two_opens_at_once_move_every_chat() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        drop(Store::open(&path).unwrap());
        write_old_log(&path, &chats_events(40));

        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| drop(Store::open(&path).unwrap()));
            }
        });
        let store = Store::open(&path).unwrap();
        assert!(!table_exists(&store.connection, "event").unwrap());
        for chat in 0..40 {
            let items = store.transcript_items(&format!("chat-{chat}"), None, 40).unwrap().items;
            assert!(items.iter().any(|item| item["text"] == "find the bug"), "chat-{chat}: {items:?}");
        }
    }

    /// A chat marked moved whose rows stop short of its log keeps the log:
    /// it is unmarked, nothing is dropped, and the next open moves it.
    #[test]
    fn the_log_stays_until_every_chat_is_moved() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        write_old_log(&path, &chat_events());
        store
            .connection
            .execute_batch(
                "CREATE TABLE log_converted (session_id TEXT PRIMARY KEY) WITHOUT ROWID;
                 INSERT INTO log_converted VALUES ('old');",
            )
            .unwrap();

        store.convert_event_log().unwrap();
        assert!(table_exists(&store.connection, "event").unwrap(), "a chat short of its log keeps it");

        store.convert_event_log().unwrap();
        assert!(!table_exists(&store.connection, "event").unwrap());
        assert_eq!(store.newest_seq("old").unwrap(), 9);
    }

    /// What a chat was asked reads Atelier's own lines from the item rows:
    /// one that carries no request is left out, the user's words are kept.
    #[test]
    fn asks_leave_out_atelier_lines_that_ask_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let mut seq = 0;
        for (id, from, text) in [
            ("a", Value::Null, "fix the login"),
            ("b", json!({"kind":"ledger"}), "a ledger summary"),
            ("c", json!({"kind":"tell","asks":1}), "also check the logout"),
        ] {
            let mut started = json!({"type":"message.started","sessionId":"s","messageId":id,"role":"user"});
            if !from.is_null() {
                started["from"] = from;
            }
            for mut value in [
                started,
                json!({"type":"text.delta","sessionId":"s","messageId":id,"text":text}),
                json!({"type":"message.completed","sessionId":"s","messageId":id}),
            ] {
                seq += 1;
                value["seq"] = json!(seq);
                value["at"] = json!(format!("2026-01-01T00:00:{seq:02}Z"));
                store.append_event(&event(value)).unwrap();
            }
            // The message table is filled by the chat's actor beside the events.
            store.open_message("s", id, "user", &format!("2026-01-01T00:00:{seq:02}Z")).unwrap();
            store.grow_message("s", id, text).unwrap();
        }
        assert_eq!(store.asks("s").unwrap(), vec!["fix the login", "also check the logout"]);
    }

    /// A database an older build left is moved off its event log on open:
    /// every chat's items, notices, call details, view and count are filled
    /// from it, and the log is dropped.
    #[test]
    fn opening_an_old_database_moves_every_chat_off_the_log_and_drops_it() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        drop(Store::open(&path).unwrap());
        write_old_log(&path, &chat_events());
        // A row no build could read does not stop the move.
        Connection::open(&path)
            .unwrap()
            .execute("INSERT INTO event VALUES ('old', 10, 't7', 'notice', 'not json', NULL, NULL, NULL)", [])
            .unwrap();

        let store = Store::open(&path).unwrap();
        for table in ["event", "event_ref", "event_ref_filled", "log_converted"] {
            assert!(!table_exists(&store.connection, table).unwrap(), "{table} has been removed");
        }
        // The unreadable row still took seq 10: the chat goes on after it.
        assert_eq!(store.newest_seq("old").unwrap(), 10);
        let items = store.transcript_items("old", None, 40).unwrap().items;
        let kinds: Vec<&str> = items.iter().filter_map(|item| item["kind"].as_str()).collect();
        assert!(kinds.contains(&"message") && kinds.contains(&"tool") && kinds.contains(&"notice"), "{kinds:?}");
        let message = items.iter().find(|item| item["kind"] == "message").unwrap();
        assert_eq!(message["text"], "find the bug");
        assert_eq!(
            store.tool_details("old", "t").unwrap().unwrap()["output"],
            "a b c"
        );
        assert_eq!(store.explicit_title("old").unwrap().as_deref(), Some("Named manually"));

        // A second open has nothing left to move.
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.transcript_items("old", None, 40).unwrap().items, items);
    }

    /// The log's own names for things become today's: a compaction is counted,
    /// and a command sent to the background names the file it writes to.
    #[test]
    fn an_old_log_is_read_in_the_words_of_its_provider() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        // More than one chat, so that they move through scratch databases.
        for (chat, provider) in [("c", "claude"), ("x", "codex")] {
            store.create_session(&super::super::tests::session(chat, provider, None, "2026-09-27T00:00:00Z")).unwrap();
        }
        drop(store);
        write_old_log(
            &path,
            &[
                event(json!({"type":"tool.started","sessionId":"c","seq":1,"at":"t1","toolCallId":"t","name":"Bash","input":{}})),
                event(json!({"type":"tool.completed","sessionId":"c","seq":2,"at":"t2","toolCallId":"t","ok":true,"output":"Output is being written to: /tmp/out."})),
                event(json!({"type":"note","sessionId":"x","seq":1,"at":"t1","noteId":"n","rank":"note","kind":"thread/compacted","text":"Compacted","body":null})),
            ],
        );
        let store = Store::open(&path).unwrap();
        assert_eq!(store.background_outputs("c", &["t".to_string()]).unwrap(), vec![("t".to_string(), "/tmp/out".to_string())]);
        assert_eq!(store.token_stats("x").unwrap().forgettings, 1);
        let note = store.transcript_items("x", None, 40).unwrap().items.remove(0);
        assert_eq!((&note["noteKind"], &note["family"]), (&json!("compacted"), &json!("memory")));
    }

    /// The provider's ids move too, so history the provider sends again
    /// after the move is still not stored twice.
    #[test]
    fn history_sent_again_after_the_move_is_not_stored_twice() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        drop(Store::open(&path).unwrap());
        let said = |seq: i64| {
            event(json!({"type":"notice","sessionId":"old","seq":seq,"at":"t","text":"once",
                "providerEvent":{"provider":"codex","threadId":"th","eventId":"e1"}}))
        };
        write_old_log(&path, &[said(1)]);
        let store = Store::open(&path).unwrap();
        assert!(!store.append_event(&said(2)).unwrap(), "the provider's event is already stored");
        assert_eq!(store.newest_seq("old").unwrap(), 1);
    }

    /// A move truncated goes on from the chats not yet done.
    #[test]
    fn a_move_cut_short_goes_on_from_where_it_stopped() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        drop(Store::open(&path).unwrap());
        write_old_log(&path, &chat_events());
        let other: Vec<Event> = chat_events()
            .into_iter()
            .map(|mut event| {
                event.fields.insert("sessionId".into(), json!("other"));
                event
            })
            .collect();
        write_old_log(&path, &other);
        {
            // As a first open that moved only "old" before it stopped.
            let first = Store::open_unmoved(&path).unwrap();
            first
                .connection
                .execute_batch("CREATE TABLE log_converted (session_id TEXT PRIMARY KEY) WITHOUT ROWID;")
                .unwrap();
            first.move_chat("old").unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.newest_seq("other").unwrap(), 9);
        assert!(!store.transcript_items("other", None, 40).unwrap().items.is_empty());
        assert!(!table_exists(&store.connection, "event").unwrap());
    }
}

//! Topic ledgers (docs/designs/ledgers-and-watchers.md): a named record for
//! one area of work in a project. Chats attach to topics; a worker sees its
//! orchestrator's. Each entry is typed, carries the fields its type requires,
//! and gets a status from the evidence it gives, so the guards can tell a
//! settled result from one nobody understood.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::path::Path;

use crate::provider_cli;

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS ledger_topic (
  project TEXT NOT NULL,
  slug TEXT NOT NULL,
  name TEXT NOT NULL,
  summary TEXT NOT NULL DEFAULT '',
  path TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  PRIMARY KEY (project, slug)
);
CREATE TABLE IF NOT EXISTS ledger_attach (
  session TEXT NOT NULL,
  project TEXT NOT NULL,
  slug TEXT NOT NULL,
  at TEXT NOT NULL,
  PRIMARY KEY (session, slug)
);
CREATE TABLE IF NOT EXISTS ledger_entry (
  project TEXT NOT NULL,
  slug TEXT NOT NULL,
  number INTEGER NOT NULL,
  kind TEXT NOT NULL,
  status TEXT NOT NULL,
  chat TEXT,
  data TEXT NOT NULL,
  history TEXT NOT NULL DEFAULT '[]',
  created_at TEXT NOT NULL,
  PRIMARY KEY (project, slug, number)
);
DROP TABLE IF EXISTS ledger_charter;
DROP TABLE IF EXISTS ledger_charter_proposal;
CREATE TABLE IF NOT EXISTS watcher (
  session TEXT NOT NULL,
  id TEXT NOT NULL,
  config TEXT NOT NULL,
  paused INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  PRIMARY KEY (session, id)
);
CREATE TABLE IF NOT EXISTS watcher_run (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  session TEXT NOT NULL,
  watcher TEXT NOT NULL,
  chat TEXT NOT NULL,
  at TEXT NOT NULL,
  trigger TEXT NOT NULL,
  status TEXT NOT NULL,
  result TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS watcher_run_by_watcher ON watcher_run (session, watcher, seq);
CREATE TABLE IF NOT EXISTS watcher_preset (
  scope_key TEXT NOT NULL,
  id TEXT NOT NULL,
  preset TEXT NOT NULL,
  PRIMARY KEY (scope_key, id)
);
CREATE TABLE IF NOT EXISTS watcher_note (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  chat TEXT NOT NULL,
  about TEXT NOT NULL,
  key TEXT NOT NULL,
  text TEXT NOT NULL,
  at TEXT NOT NULL,
  sent_at TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS watcher_note_waiting ON watcher_note (chat, key) WHERE sent_at IS NULL;
CREATE TABLE IF NOT EXISTS watcher_fact (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  session TEXT NOT NULL,
  watcher TEXT NOT NULL,
  chat TEXT NOT NULL,
  at TEXT NOT NULL,
  claim TEXT NOT NULL,
  fact TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS watcher_fact_by_chat ON watcher_fact (session, watcher, chat, seq);
DROP TABLE IF EXISTS watcher_budget;
CREATE TABLE IF NOT EXISTS watcher_tray (
    chat TEXT PRIMARY KEY,
    at TEXT NOT NULL
);
"#;

/// How many ledger entries a watcher run recorded. `watcher_run_totals` indexes
/// this expression, so a query has to use it as written here: a run's result is
/// far too large to parse on every read of the Watchers section.
pub const RUN_ENTRIES: &str = "CASE WHEN json_valid(result) THEN COALESCE(json_array_length(json_extract(result, '$.entries')), 0) ELSE 0 END";
/// How many warnings a watcher run raised, indexed the same way.
pub const RUN_WARNINGS: &str = "CASE WHEN json_valid(result) THEN COALESCE(json_array_length(json_extract(result, '$.warnings')), 0) + COALESCE(json_array_length(json_extract(result, '$.drift')), 0) + COALESCE(json_array_length(json_extract(result, '$.concerns')), 0) ELSE 0 END";

/// Columns added after a table was first made: `(table, column, type)`.
const ADDED: &[(&str, &str, &str)] = &[
    ("watcher_note", "watcher", "TEXT NOT NULL DEFAULT ''"),
    ("watcher_note", "quote", "TEXT"),
    ("watcher_note", "outcome", "TEXT"),
    ("watcher_note", "reason", "TEXT"),
    ("watcher_note", "reply", "TEXT"),
    ("watcher_note", "outcome_at", "TEXT"),
    ("watcher_note", "judge_cost", "REAL NOT NULL DEFAULT 0"),
    ("watcher_note", "judge_unknown", "INTEGER NOT NULL DEFAULT 0"),
    ("watcher_run", "project", "TEXT NOT NULL DEFAULT ''"),
    ("watcher_run", "cost", "REAL NOT NULL DEFAULT 0"),
    ("watcher_run", "unknown_cost", "INTEGER NOT NULL DEFAULT 0"),
    ("ledger_entry", "folder", "TEXT NOT NULL DEFAULT ''"),
    ("ledger_entry", "needs_review", "TEXT"),
    ("ledger_entry", "review_sent", "INTEGER NOT NULL DEFAULT 0"),
    ("ledger_entry", "to_ask", "INTEGER NOT NULL DEFAULT 0"),
];

pub fn ensure_schema(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(SCHEMA)?;
    for (table, column, kind) in ADDED {
        let has: bool = connection
            .prepare(&format!("SELECT 1 FROM pragma_table_info('{table}') WHERE name = ?1"))?
            .exists(params![column])?;
        if !has {
            connection.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"))?;
        }
    }
    // These read columns from ADDED, so they come after it.
    connection.execute_batch(&format!(
        "CREATE INDEX IF NOT EXISTS watcher_run_totals ON watcher_run (session, watcher, at, cost, unknown_cost, {RUN_ENTRIES}, {RUN_WARNINGS});
         CREATE INDEX IF NOT EXISTS watcher_note_by_watcher ON watcher_note (watcher, at);"
    ))?;
    resume_account_pauses(connection)
}

/// What all of a watcher's runs add up to: `(runs, entries, warnings)`.
pub fn run_totals(db: &Connection, session: &str, watcher: &str) -> Result<(i64, i64, i64), String> {
    db.query_row(&run_totals_sql(), params![session, watcher], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).map_err(|e| e.to_string())
}

fn run_totals_sql() -> String {
    format!("SELECT COUNT(*), COALESCE(SUM({RUN_ENTRIES}), 0), COALESCE(SUM({RUN_WARNINGS}), 0) FROM watcher_run WHERE session = ?1 AND watcher = ?2")
}

/// Whether a failed model call failed because its account could not run it
/// (signed out, at its usage or rate limit, the service or network down)
/// rather than because of the watcher itself.
pub fn account_failure(error: &str) -> bool {
    // The error does not say which provider wrote it.
    provider_cli::all().iter().filter_map(|cli| cli.reader().failure(error)).any(|failure| failure.kind.is_the_accounts())
}

/// Watchers paused before an account failure stopped counting as the
/// watcher's own: they run again.
fn resume_account_pauses(connection: &Connection) -> rusqlite::Result<()> {
    let paused: Vec<(String, String, String)> = connection
        .prepare("SELECT session, id, json_extract(config, '$.pausedReason') FROM watcher WHERE paused = 1 AND json_extract(config, '$.pausedReason') IS NOT NULL")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (session, id, reason) in paused {
        if account_failure(&reason) {
            connection.execute(
                "UPDATE watcher SET paused = 0, config = json_remove(config, '$.pausedReason') WHERE session = ?1 AND id = ?2",
                params![session, id],
            )?;
        }
    }
    Ok(())
}

// --- Watcher notes ------------------------------------------------------------

/// A watcher's note for chat `chat`, about chat `about` (a worker, for a
/// note held for its orchestrator). `watcher` is `session/id`; `quote` is
/// the words of the chat it is about, so a repeat of a dismissed note can be
/// told from one with new evidence.
pub struct Note {
    pub chat: String,
    pub about: String,
    pub key: String,
    pub text: String,
    pub watcher: String,
    pub quote: Option<String>,
}

/// Keep note `note` as sent, so its answer and outcome can be read. False,
/// and nothing kept, when the same note (chat and key) was already sent.
pub fn sent_note(db: &Connection, note: &Note) -> Result<bool, String> {
    let sent: bool = db
        .query_row("SELECT EXISTS (SELECT 1 FROM watcher_note WHERE chat = ?1 AND key = ?2)", params![note.chat, note.key], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if sent {
        return Ok(false);
    }
    let at = now();
    db.execute(
        "INSERT INTO watcher_note (chat, about, key, text, at, sent_at, watcher, quote) VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7)",
        params![note.chat, note.about, note.key, note.text, at, note.watcher, note.quote],
    ).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Notes `ids` were acted on.
pub fn acted_notes(db: &Connection, ids: &[i64]) -> Result<(), String> {
    for id in ids {
        db.execute("UPDATE watcher_note SET outcome = 'acted', outcome_at = ?2 WHERE seq = ?1 AND outcome IS NULL", params![id, now()])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// How long a sent note may go unanswered before it counts as expired.
pub const EXPIRES_AFTER: chrono::Duration = chrono::Duration::hours(24);

/// A note's outcome as of now: acted or dismissed when it was, expired once
/// it went unanswered for a day after it was sent, else none yet.
fn outcome_now(outcome: Option<String>, sent_at: Option<&str>, reply: Option<&str>) -> Option<String> {
    if outcome.is_some() {
        return outcome;
    }
    let sent = chrono::DateTime::parse_from_rfc3339(sent_at?).ok()?;
    (reply.is_none() && chrono::Utc::now().signed_duration_since(sent) > EXPIRES_AFTER).then(|| "expired".to_string())
}

/// Every note for chat `chat` or about it, newest last,
/// with its outcome.
pub fn all_notes(db: &Connection, chat: &str) -> Result<Vec<Value>, String> {
    let mut statement = db.prepare(
        "SELECT seq, chat, about, key, text, at, sent_at, watcher, quote, outcome, reason, reply FROM watcher_note
         WHERE chat = ?1 OR about = ?1 ORDER BY seq",
    ).map_err(|e| e.to_string())?;
    let rows = statement.query_map(params![chat], |row| {
        let sent: Option<String> = row.get(6)?;
        let reply: Option<String> = row.get(11)?;
        let outcome = outcome_now(row.get(9)?, sent.as_deref(), reply.as_deref());
        Ok(json!({"id": row.get::<_, i64>(0)?, "chat": row.get::<_, String>(1)?, "about": row.get::<_, String>(2)?,
                  "key": row.get::<_, String>(3)?, "text": row.get::<_, String>(4)?, "at": row.get::<_, String>(5)?,
                  "sentAt": sent, "watcher": row.get::<_, String>(7)?, "quote": row.get::<_, Option<String>>(8)?,
                  "outcome": outcome, "reason": row.get::<_, Option<String>>(10)?, "reply": reply}))
    }).map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// A watcher's notes over a time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NoteStats {
    pub notes: i64,
    pub acted: i64,
    /// What reading whether they were acted on cost, where that is known.
    pub judge_cost: f64,
    /// How many were read at a cost the provider did not state.
    pub judge_unknown: i64,
}

/// Watcher `watcher`'s notes raised since `since`.
pub fn note_stats(db: &Connection, watcher: &str, since: &str) -> Result<NoteStats, String> {
    db.query_row(
        "SELECT COUNT(*), COALESCE(SUM(outcome = 'acted'), 0), COALESCE(SUM(judge_cost), 0), COALESCE(SUM(judge_unknown), 0) FROM watcher_note WHERE watcher = ?1 AND at >= ?2",
        params![watcher, since],
        |row| Ok(NoteStats { notes: row.get(0)?, acted: row.get(1)?, judge_cost: row.get(2)?, judge_unknown: row.get(3)? }),
    ).map_err(|e| e.to_string())
}

/// The outcome judge's call cost `cost`, `None` when that is unknown: each of notes `ids` it read takes
/// an equal share, so it counts in the cost of the watcher that raised it.
pub fn judged_notes(db: &Connection, ids: &[i64], cost: Option<f64>) -> Result<(), String> {
    if ids.is_empty() {
        return Ok(());
    }
    let share = cost.unwrap_or(0.0) / ids.len() as f64;
    for id in ids {
        db.execute("UPDATE watcher_note SET judge_cost = judge_cost + ?2, judge_unknown = ?3 WHERE seq = ?1", params![id, share, cost.is_none()])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Whether a note under `key` about `about` was dismissed with the same
/// quote: raising it again would repeat what the chat already answered.
pub fn dismissed_before(db: &Connection, about: &str, key: &str, quote: Option<&str>) -> Result<bool, String> {
    db.query_row(
        "SELECT 1 FROM watcher_note WHERE about = ?1 AND key = ?2 AND outcome = 'dismissed' AND IFNULL(quote, '') = IFNULL(?3, '') LIMIT 1",
        params![about, key, quote],
        |_| Ok(()),
    ).optional().map(|found| found.is_some()).map_err(|e| e.to_string())
}

/// The notes watcher `watcher` raised about chat `about`, newest last, with
/// what became of each: the thread a run is told.
pub fn note_threads(db: &Connection, watcher: &str, about: &str, most: usize) -> Result<Vec<Value>, String> {
    threads(db, "watcher = ?1", watcher, about, most)
}

/// The latest `most` notes the other watchers than `watcher` raised about
/// chat `about`, oldest first, in the form `note_threads` gives.
pub fn others_notes(db: &Connection, watcher: &str, about: &str, most: usize) -> Result<Vec<Value>, String> {
    threads(db, "watcher != ?1", watcher, about, most)
}

fn threads(db: &Connection, whose: &str, watcher: &str, about: &str, most: usize) -> Result<Vec<Value>, String> {
    let mut statement = db.prepare(&format!(
        "SELECT seq, text, quote, sent_at, outcome, reason, reply FROM watcher_note
         WHERE {whose} AND about = ?2 ORDER BY seq DESC LIMIT ?3",
    )).map_err(|e| e.to_string())?;
    let rows = statement.query_map(params![watcher, about, most as i64], |row| {
        let sent: Option<String> = row.get(3)?;
        let reply: Option<String> = row.get(6)?;
        Ok(json!({"id": row.get::<_, i64>(0)?, "text": row.get::<_, String>(1)?, "quote": row.get::<_, Option<String>>(2)?,
                  "sent": sent.is_some(), "outcome": outcome_now(row.get(4)?, sent.as_deref(), reply.as_deref()),
                  "reason": row.get::<_, Option<String>>(5)?, "reply": reply}))
    }).map_err(|e| e.to_string())?;
    let mut found: Vec<Value> = rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    found.reverse();
    Ok(found)
}

/// Note `id`, waiting for chat `chat` or already sent to it, is dismissed
/// for `reason`: it leaves the tray and is not raised again on the same
/// evidence.
pub fn dismiss_note(db: &Connection, chat: &str, id: i64, reason: &str) -> Result<bool, String> {
    let changed = db.execute(
        "UPDATE watcher_note SET outcome = 'dismissed', reason = ?3, outcome_at = ?4, sent_at = IFNULL(sent_at, ?4)
         WHERE seq = ?2 AND (chat = ?1 OR about = ?1)",
        params![chat, id, reason, now()],
    ).map_err(|e| e.to_string())?;
    Ok(changed > 0)
}

/// Chat `chat` answered: the notes sent to it that have no answer yet take
/// `reply` as their answer. Their ids, texts and watchers, for the outcome judge.
pub fn answer_notes(db: &Connection, chat: &str, reply: &str) -> Result<Vec<(i64, String, String)>, String> {
    let answered: Vec<(i64, String, String)> = {
        let mut statement = db.prepare(
            "SELECT seq, text, watcher FROM watcher_note WHERE chat = ?1 AND sent_at IS NOT NULL AND reply IS NULL AND outcome IS NULL ORDER BY seq",
        ).map_err(|e| e.to_string())?;
        let rows = statement.query_map(params![chat], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?
    };
    for (id, _, _) in &answered {
        db.execute("UPDATE watcher_note SET reply = ?2 WHERE seq = ?1", params![id, reply]).map_err(|e| e.to_string())?;
    }
    Ok(answered)
}

/// The facts watcher `watcher` of `session` checked on chat `chat`, oldest
/// first, at most `most` of the latest: its coverage log.
pub fn facts(db: &Connection, session: &str, watcher: &str, chat: &str, most: usize) -> Result<Vec<(String, String)>, String> {
    let mut statement = db.prepare(
        "SELECT claim, fact FROM watcher_fact WHERE session = ?1 AND watcher = ?2 AND chat = ?3 ORDER BY seq DESC LIMIT ?4",
    ).map_err(|e| e.to_string())?;
    let rows = statement.query_map(params![session, watcher, chat, most as i64], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|e| e.to_string())?;
    let mut found: Vec<(String, String)> = rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    found.reverse();
    Ok(found)
}

/// Keep what a run on chat `chat` checked. The same claim checked again
/// keeps only its latest fact.
pub fn keep_facts(db: &Connection, session: &str, watcher: &str, chat: &str, checked: &[(String, String)]) -> Result<(), String> {
    for (claim, fact) in checked {
        db.execute(
            "DELETE FROM watcher_fact WHERE session = ?1 AND watcher = ?2 AND chat = ?3 AND claim = ?4",
            params![session, watcher, chat, claim],
        ).map_err(|e| e.to_string())?;
        db.execute(
            "INSERT INTO watcher_fact (session, watcher, chat, at, claim, fact) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![session, watcher, chat, now(), claim, fact],
        ).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// How many entries chat `chat` recorded after `since`.
pub fn entries_since(db: &Connection, chat: &str, since: &str) -> Result<i64, String> {
    db.query_row("SELECT COUNT(*) FROM ledger_entry WHERE chat = ?1 AND created_at > ?2", params![chat, since], |row| row.get(0))
        .map_err(|e| e.to_string())
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Every entry type, as agents and the scribe name them.
pub const TYPES: &[&str] = &["tried", "measured", "decided", "researched", "ruled-out", "in-progress"];

/// Fields every type takes besides its own: what its result rests on.
const SHARED: &[&str] = &["commit", "files", "evidence"];

/// Fields the ledger keeps itself; an entry read back and sent again may
/// carry them, and they are dropped rather than refused.
const KEPT: &[&str] = &["id", "type", "status", "chat", "history", "review", "topic", "title", "createdAt", "chatTitle", "because"];

/// The fields each type must give. With `optional` and `shape`, the one
/// list of what an entry takes: the check, `atelier tool ledger fields` and
/// the scribe's prompt all read it.
pub fn required(kind: &str) -> &'static [&'static str] {
    match kind {
        "tried" => &["approach", "expected", "actual", "verdict"],
        "measured" => &["metric", "unit", "method", "commit", "result"],
        "decided" => &["question", "options", "choice", "reason", "decided_by"],
        "researched" => &["question", "finding", "sources", "confidence"],
        "ruled-out" => &["approach", "reason"],
        "in-progress" => &["approach", "expected"],
        _ => &[],
    }
}

/// The fields each type may also give.
pub fn optional(kind: &str) -> Vec<&'static str> {
    let own: &[&str] = match kind {
        "tried" => &["explanation"],
        "measured" => &["input", "hardware", "build"],
        "decided" | "ruled-out" => &["relies_on", "revisit_if"],
        "researched" => &["applies_to"],
        _ => &[],
    };
    own.iter().chain(SHARED).copied().filter(|field| !required(kind).contains(field)).collect()
}

/// What a field holds, where its name does not say.
pub fn shape(field: &str) -> &'static str {
    match field {
        "verdict" => " (kept, discarded, unexplained)",
        "method" => " (the command run)",
        "result" => " {runs, warmup, min, median, max}",
        "options" => " [{option, rejected}]",
        "decided_by" => " (agent, owner)",
        "sources" => " [{url, version}]",
        "confidence" => " (primary, secondary, inferred)",
        "relies_on" => " [entry numbers]",
        "files" => " [paths]",
        "commit" => " (a sha or HEAD)",
        _ => "",
    }
}

/// A type's fields as `atelier tool ledger fields TYPE` prints them.
pub fn fields_text(kind: &str) -> String {
    let list = |names: &[&str]| names.iter().map(|name| format!("{name}{}", shape(name))).collect::<Vec<_>>().join(", ");
    format!("{kind}\n  needs: {}\n  also: {}\n", list(required(kind)), list(&optional(kind)))
}

fn text<'a>(entry: &'a Value, field: &str) -> &'a str {
    entry.get(field).and_then(Value::as_str).map(str::trim).unwrap_or("")
}

fn given(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(Value::Array(_)) | Some(Value::Object(_)) => true,
        Some(_) => true,
    }
}

/// Refuse an entry of an unknown type or missing a field its type requires.
pub fn validate(entry: &Value) -> Result<String, String> {
    let kind = text(entry, "type").to_string();
    if !TYPES.contains(&kind.as_str()) {
        return Err(format!("an entry's type is one of {}", TYPES.join(", ")));
    }
    let missing: Vec<&str> = required(&kind).iter().copied().filter(|field| !given(entry.get(*field))).collect();
    // A list of options or sources is required to exist; it may be empty
    // only where the status says so.
    let takes = || format!(
        "A {kind} entry takes {}; also {}. See `atelier tool ledger fields {kind}` or the atelier-ledger skill.",
        required(&kind).join(", "), optional(&kind).join(", "),
    );
    if !missing.is_empty() {
        return Err(format!("a {kind} entry needs {}. {}", missing.join(", "), takes()));
    }
    let also = optional(&kind);
    let unknown: Vec<String> = entry.as_object().into_iter().flat_map(|object| object.keys())
        .filter(|field| !required(&kind).contains(&field.as_str()) && !also.contains(&field.as_str()) && !KEPT.contains(&field.as_str()))
        .map(|field| format!("`{field}`"))
        .collect();
    if !unknown.is_empty() {
        let fields = if unknown.len() == 1 { "field" } else { "fields" };
        return Err(format!("a {kind} entry has no {fields} {}. {}", unknown.join(", "), takes()));
    }
    if kind == "tried" && !["kept", "discarded", "unexplained"].contains(&text(entry, "verdict")) {
        return Err("a tried entry's verdict is kept, discarded or unexplained".into());
    }
    if kind == "measured" && !entry["result"].is_object() {
        return Err("a measured entry's result gives runs, warmup, min, median and max".into());
    }
    Ok(kind)
}

/// Whether `method` starts with a program that can be run here: on the path,
/// or a file in the project.
fn runnable(method: &str, folder: &Path) -> bool {
    let Some(first) = method.split_whitespace().next() else { return false };
    let first = first.trim_start_matches("./");
    if first.contains('/') || folder.join(first).is_file() {
        return folder.join(first).is_file();
    }
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(first).is_file()))
        .unwrap_or(false)
}

/// The status an entry earns from what it gives.
pub fn status_of(kind: &str, entry: &Value, folder: &Path) -> &'static str {
    match kind {
        "tried" => {
            let verdict = text(entry, "verdict");
            if verdict == "unexplained" || (verdict == "discarded" && text(entry, "explanation").is_empty()) {
                "unexplained"
            } else if text(entry, "evidence").is_empty() {
                "weak"
            } else {
                "settled"
            }
        }
        "measured" => {
            let runs = entry["result"]["runs"].as_u64().unwrap_or(0);
            if !runnable(text(entry, "method"), folder) {
                "unreproducible"
            } else if runs < 2 {
                "noisy"
            } else {
                "settled"
            }
        }
        "researched" => {
            let sourced = entry["sources"].as_array().is_some_and(|sources| !sources.is_empty());
            if !sourced || text(entry, "confidence") == "inferred" { "unsourced" } else { "settled" }
        }
        "ruled-out" => {
            if entry["relies_on"].as_array().is_some_and(|links| !links.is_empty()) { "settled" } else { "weak" }
        }
        "in-progress" => "in-progress",
        _ => "settled",
    }
}

/// Why an entry has the status it was graded, with what lifts it; empty
/// for an entry that is settled or not graded.
pub fn because(kind: &str, status: &str, entry: &Value, slug: &str, number: i64) -> String {
    let explain = format!("atelier tool ledger explain {slug} {number} --explanation TEXT --evidence TEXT");
    match (kind, status) {
        ("tried", "unexplained") if text(entry, "verdict") == "unexplained" => format!("its verdict is unexplained; once you know why, add the explanation with `{explain}`"),
        ("tried", "unexplained") => format!("it was discarded with no explanation; add one with `{explain}`"),
        ("tried", "weak") => format!("its explanation has no evidence; add it with `{explain}`"),
        ("measured", "unreproducible") => "its method does not start with a command found here".into(),
        ("measured", "noisy") => "its result has fewer than 2 runs".into(),
        ("researched", "unsourced") => "it has no sources, or its confidence is inferred".into(),
        ("ruled-out", "weak") => "its relies_on names no entry that shows it".into(),
        _ => String::new(),
    }
}

/// The line an entry is known by.
pub fn title_of(kind: &str, entry: &Value) -> String {
    match kind {
        "measured" => {
            let median = &entry["result"]["median"];
            format!("{}: {} {} median", text(entry, "metric"), median, text(entry, "unit")).replace('"', "")
        }
        "decided" => format!("{} → {}", text(entry, "question"), text(entry, "choice")),
        "researched" => text(entry, "question").to_string(),
        _ => text(entry, "approach").to_string(),
    }
}

/// The project folder's head commit, for an entry that says `HEAD`.
fn resolve_commit(folder: &Path, commit: &str) -> Option<String> {
    let out = std::process::Command::new("git").arg("-C").arg(folder).args(["rev-parse", "--verify", "--quiet"])
        .arg(format!("{commit}^{{commit}}")).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Where an entry made in `folder` at `commit` is judged: in the project
/// folder once the commit is on its branch, else in the folder it was made
/// in; `None` when that folder is gone and the commit is not on the
/// project's branch, so nothing can be judged.
fn judged_in(project: &Path, folder: &str, commit: &str) -> Option<std::path::PathBuf> {
    if folder.is_empty() || Path::new(folder) == project || commit.is_empty() || on_branch(project, commit) {
        return Some(project.to_path_buf());
    }
    Path::new(folder).is_dir().then(|| std::path::PathBuf::from(folder))
}

/// Whether `commit` is reachable from the folder's head.
fn on_branch(folder: &Path, commit: &str) -> bool {
    std::process::Command::new("git").arg("-C").arg(folder).args(["merge-base", "--is-ancestor", commit, "HEAD"])
        .output().is_ok_and(|out| out.status.success())
}

/// Whether any of `files` changed between `commit` and the folder's head.
fn changed_since(folder: &Path, commit: &str, files: &[String]) -> bool {
    if files.is_empty() || commit.is_empty() {
        return false;
    }
    let out = std::process::Command::new("git").arg("-C").arg(folder)
        .args(["diff", "--quiet", commit, "HEAD", "--"]).args(files).output();
    matches!(out, Ok(out) if out.status.code() == Some(1))
}

fn files_of(entry: &Value) -> Vec<String> {
    entry["files"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

// --- Topics and attachments --------------------------------------------------

#[derive(Clone, Debug, serde::Serialize)]
pub struct Topic {
    pub project: String,
    pub slug: String,
    pub name: String,
    pub summary: String,
    pub path: String,
}

fn topic_from(row: &rusqlite::Row) -> rusqlite::Result<Topic> {
    Ok(Topic { project: row.get(0)?, slug: row.get(1)?, name: row.get(2)?, summary: row.get(3)?, path: row.get(4)? })
}

pub fn create_topic(db: &Connection, project: &str, slug: &str, name: &str, summary: &str, path: &str) -> Result<(), String> {
    valid_slug(slug)?;
    if name.trim().is_empty() {
        return Err("topic name is required".into());
    }
    if let Some(close) = close_topic(db, project, slug, name)? {
        return Err(format!(
            "{slug} is close to the topic {} ({}); topics are areas, not tasks, so attach {} instead",
            close.slug, close.name, close.slug
        ));
    }
    let made = db.execute(
        "INSERT OR IGNORE INTO ledger_topic (project, slug, name, summary, path, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![project, slug, name.trim(), summary.trim(), path, now()],
    ).map_err(|e| e.to_string())?;
    if made == 0 {
        return Err(format!("topic {slug} already exists"));
    }
    Ok(())
}

pub fn topic(db: &Connection, project: &str, slug: &str) -> Result<Topic, String> {
    db.query_row("SELECT project, slug, name, summary, path FROM ledger_topic WHERE project = ?1 AND slug = ?2", params![project, slug], topic_from)
        .optional().map_err(|e| e.to_string())?
        .ok_or_else(|| format!("topic {slug} not found in this project; list topics with: atelier tool ledger topic list"))
}

pub fn topics(db: &Connection, project: &str) -> Result<Vec<Topic>, String> {
    let mut statement = db.prepare("SELECT project, slug, name, summary, path FROM ledger_topic WHERE project = ?1 ORDER BY slug")
        .map_err(|e| e.to_string())?;
    let rows = statement.query_map(params![project], topic_from).map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// The stems of a topic's slug and name: lower-case words of three letters
/// or more, without a plural `s`, and without words that say nothing.
fn stems(slug: &str, name: &str) -> std::collections::BTreeSet<String> {
    format!("{} {name}", slug.replace('-', " "))
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|word| word.chars().count() >= 3 && !COMMON.contains(&word.as_str()))
        .map(|word| match word.strip_suffix('s') {
            Some(stem) if stem.chars().count() >= 3 && !stem.ends_with('s') => stem.to_string(),
            _ => word,
        })
        .collect()
}

/// How much two topics' stems overlap for them to be one area.
const CLOSE_OVERLAP: f64 = 0.5;

/// The project's topic that slug `slug` and name `name` are too close to: one
/// with the same slug stem, or sharing at least half of all their stems.
pub fn close_topic(db: &Connection, project: &str, slug: &str, name: &str) -> Result<Option<Topic>, String> {
    let mine = stems(slug, name);
    let slug_stem = stems(slug, "");
    Ok(topics(db, project)?.into_iter().find(|topic| {
        if topic.slug == slug {
            return false;
        }
        let theirs = stems(&topic.slug, &topic.name);
        let shared = mine.intersection(&theirs).count() as f64;
        let all = mine.union(&theirs).count().max(1) as f64;
        (!slug_stem.is_empty() && slug_stem == stems(&topic.slug, "")) || shared / all >= CLOSE_OVERLAP
    }))
}

/// How long a topic with no entries and no chats is kept.
const UNUSED_FOR: chrono::Duration = chrono::Duration::days(14);

/// Remove the project's topics that are older than two weeks and have no
/// entries and no chats; a topic with entries is never removed this way.
pub fn remove_unused(db: &Connection, project: &str) -> Result<usize, String> {
    let before = (chrono::Utc::now() - UNUSED_FOR).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    db.execute(
        "DELETE FROM ledger_topic WHERE project = ?1 AND created_at < ?2
           AND NOT EXISTS (SELECT 1 FROM ledger_entry e WHERE e.project = ledger_topic.project AND e.slug = ledger_topic.slug)
           AND NOT EXISTS (SELECT 1 FROM ledger_attach a WHERE a.project = ledger_topic.project AND a.slug = ledger_topic.slug)",
        params![project, before],
    ).map_err(|e| e.to_string())
}

/// Give chat `to` a copy of chat `from`'s topics: a worker or a fork starts
/// with its parent's, and later changes to either do not reach the other.
pub fn copy_topics(db: &Connection, from: &str, to: &str) -> Result<usize, String> {
    db.execute(
        "INSERT OR IGNORE INTO ledger_attach (session, project, slug, at) SELECT ?2, project, slug, ?3 FROM ledger_attach WHERE session = ?1",
        params![from, to, now()],
    ).map_err(|e| e.to_string())
}

fn valid_slug(slug: &str) -> Result<(), String> {
    if slug.is_empty() || !slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return Err("a topic's slug is lower-case letters, digits and dashes".into());
    }
    Ok(())
}

/// Rename topic `slug`: its name, its summary, and its slug when `new_slug`
/// differs. Its entries and the chats attached to it go with it.
pub fn update_topic(db: &Connection, project: &str, slug: &str, new_slug: &str, name: &str, summary: &str) -> Result<(), String> {
    topic(db, project, slug)?;
    valid_slug(new_slug)?;
    if name.trim().is_empty() {
        return Err("topic name is required".into());
    }
    if new_slug != slug && topic(db, project, new_slug).is_ok() {
        return Err(format!("topic {new_slug} already exists; merge into it instead"));
    }
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE ledger_topic SET slug = ?3, name = ?4, summary = ?5 WHERE project = ?1 AND slug = ?2",
        params![project, slug, new_slug, name.trim(), summary.trim()],
    ).map_err(|e| e.to_string())?;
    for table in ["ledger_entry", "ledger_attach"] {
        tx.execute(&format!("UPDATE {table} SET slug = ?3 WHERE project = ?1 AND slug = ?2"), params![project, slug, new_slug])
            .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())
}

/// Move every entry of topic `from` to the end of topic `into`, numbered
/// after its own, each keeping in its history the number it had; the chats
/// attached to `from` are attached to `into`; `from` is removed.
pub fn merge_topic(db: &Connection, project: &str, from: &str, into: &str) -> Result<usize, String> {
    if from == into {
        return Err("a topic cannot be merged into itself".into());
    }
    let source = topic(db, project, from)?;
    let target = topic(db, project, into)?;
    let last: i64 = db.query_row(
        "SELECT COALESCE(MAX(number), 0) FROM ledger_entry WHERE project = ?1 AND slug = ?2",
        params![project, into],
        |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    let moved = rows(db, &source)?;
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    // An entry names the entries it relies on by number, so those links move
    // with the numbers.
    let renumbered: std::collections::HashMap<i64, i64> =
        moved.iter().enumerate().map(|(at, row)| (row.number, last + 1 + at as i64)).collect();
    for mut row in moved.iter().cloned() {
        if row.data["relies_on"].is_array() {
            row.data["relies_on"] = relies_on(&row.data).iter().filter_map(|link| renumbered.get(link)).copied().collect();
        }
        let was = format!("{from} #{}", row.number);
        push_history(&mut row, json!({"kind": "merge", "at": now(), "by": "owner", "was": was}));
        tx.execute(
            "UPDATE ledger_entry SET slug = ?4, number = ?5, data = ?6, history = ?7 WHERE project = ?1 AND slug = ?2 AND number = ?3",
            params![project, from, row.number, into, renumbered[&row.number], row.data.to_string(), row.history.to_string()],
        ).map_err(|e| e.to_string())?;
    }
    tx.execute(
        "INSERT OR IGNORE INTO ledger_attach (session, project, slug, at) SELECT session, project, ?3, at FROM ledger_attach WHERE project = ?1 AND slug = ?2",
        params![project, from, target.slug],
    ).map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM ledger_attach WHERE project = ?1 AND slug = ?2", params![project, from]).map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM ledger_topic WHERE project = ?1 AND slug = ?2", params![project, from]).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(moved.len())
}

/// Remove topic `slug`, its entries, and every chat's attachment to it.
pub fn delete_topic(db: &Connection, project: &str, slug: &str) -> Result<(), String> {
    topic(db, project, slug)?;
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    for table in ["ledger_entry", "ledger_attach", "ledger_topic"] {
        tx.execute(&format!("DELETE FROM {table} WHERE project = ?1 AND slug = ?2"), params![project, slug]).map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())
}

/// How many entries topic `slug` holds and how many chats are attached to it.
pub fn topic_counts(db: &Connection, project: &str, slug: &str) -> Result<(i64, i64), String> {
    let count = |table: &str| db.query_row(
        &format!("SELECT COUNT(*) FROM {table} WHERE project = ?1 AND slug = ?2"),
        params![project, slug],
        |row| row.get::<_, i64>(0),
    ).map_err(|e| e.to_string());
    Ok((count("ledger_entry")?, count("ledger_attach")?))
}

/// The one project that has topic `slug`, for an owner's request that names no chat.
pub fn project_of_topic(db: &Connection, slug: &str) -> Result<String, String> {
    let mut statement = db.prepare("SELECT project FROM ledger_topic WHERE slug = ?1").map_err(|e| e.to_string())?;
    let found: Vec<String> = statement.query_map(params![slug], |row| row.get(0)).map_err(|e| e.to_string())?
        .collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(format!("{slug} is not a topic")),
        _ => Err(format!("{slug} is a topic in several projects; name the project")),
    }
}

pub fn attach(db: &Connection, session: &str, project: &str, slug: &str) -> Result<bool, String> {
    topic(db, project, slug)?;
    let added = db.execute(
        "INSERT OR IGNORE INTO ledger_attach (session, project, slug, at) VALUES (?1, ?2, ?3, ?4)",
        params![session, project, slug, now()],
    ).map_err(|e| e.to_string())?;
    Ok(added > 0)
}

pub fn detach(db: &Connection, session: &str, slug: &str) -> Result<(), String> {
    let mine: Vec<String> = attached(db, session, None)?.into_iter().map(|t| t.slug).collect();
    if mine == [slug] {
        return Err(format!("{slug} is this chat's only topic, and a chat always has one; attach the right topic first, then detach {slug}"));
    }
    db.execute("DELETE FROM ledger_attach WHERE session = ?1 AND slug = ?2", params![session, slug]).map_err(|e| e.to_string())?;
    Ok(())
}

/// The topics chat `session` is attached to. A worker keeps a copy of its
/// orchestrator's; one made before workers got copies, with none of its
/// own, reads those of its orchestrator `parent`.
pub fn attached(db: &Connection, session: &str, parent: Option<&str>) -> Result<Vec<Topic>, String> {
    let mut statement = db.prepare(
        "SELECT t.project, t.slug, t.name, t.summary, t.path FROM ledger_attach a
         JOIN ledger_topic t ON t.project = a.project AND t.slug = a.slug
         WHERE a.session = CASE WHEN EXISTS (SELECT 1 FROM ledger_attach WHERE session = ?1) THEN ?1 ELSE ?2 END
         ORDER BY a.at, t.slug",
    ).map_err(|e| e.to_string())?;
    let rows = statement.query_map(params![session, parent.unwrap_or("")], topic_from).map_err(|e| e.to_string())?;
    let mut topics: Vec<Topic> = Vec::new();
    for topic in rows {
        let topic = topic.map_err(|e| e.to_string())?;
        if !topics.iter().any(|t| t.slug == topic.slug && t.project == topic.project) {
            topics.push(topic);
        }
    }
    Ok(topics)
}

/// Words that say nothing about what a chat is about.
const COMMON: &[&str] = &[
    "about", "after", "again", "also", "because", "before", "being", "could", "does", "doing", "from", "have", "into",
    "just", "like", "make", "more", "much", "need", "only", "over", "please", "should", "some", "than", "that", "their",
    "them", "then", "there", "these", "they", "this", "what", "when", "where", "which", "while", "with", "would", "your",
];

fn words(text: &str) -> std::collections::BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|word| word.chars().count() >= 4 && !COMMON.contains(&word.as_str()))
        .collect()
}

/// The project's topics that `text` is about: those sharing at least two of
/// their name's and summary's words with it (or the only one, when the topic
/// has only one).
pub fn related(db: &Connection, project: &str, text: &str, except: &[String]) -> Result<Vec<Topic>, String> {
    let said = words(text);
    let mut found: Vec<(usize, Topic)> = topics(db, project)?
        .into_iter()
        .filter(|topic| !except.contains(&topic.slug))
        .filter_map(|topic| {
            let own = words(&format!("{} {} {}", topic.name, topic.summary, topic.slug.replace('-', " ")));
            let shared = own.intersection(&said).count();
            (shared > 0 && shared >= own.len().min(2)).then_some((shared, topic))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(found.into_iter().map(|(_, topic)| topic).collect())
}

// --- Entries -------------------------------------------------------------------
//
// The database functions below do no git and run no programs: the route
// resolves commits before an entry is written (`resolve_commits`) and works
// out staleness after the rows are read (`present`), outside the writer.

/// Replace a `commit` naming a ref (such as `HEAD`) with its sha.
pub fn resolve_commits(folder: &Path, entry: &mut Value) {
    if let Some(commit) = entry.get("commit").and_then(Value::as_str).filter(|c| !c.trim().is_empty()) {
        if let Some(sha) = resolve_commit(folder, commit) {
            entry["commit"] = json!(sha);
        }
    }
}

/// Add an entry to a topic, made in `folder` (the chat's worktree); the row as kept.
pub fn add(db: &Connection, topic: &Topic, chat: Option<&str>, folder: &str, mut entry: Value) -> Result<Row, String> {
    let kind = validate(&entry)?;
    if let Some(object) = entry.as_object_mut() {
        for kept in KEPT {
            object.remove(*kept);
        }
    }
    let judged = if folder.is_empty() { topic.path.as_str() } else { folder };
    let status = status_of(&kind, &entry, Path::new(judged));
    let number: i64 = db.query_row(
        "SELECT COALESCE(MAX(number), 0) + 1 FROM ledger_entry WHERE project = ?1 AND slug = ?2",
        params![topic.project, topic.slug], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    db.execute(
        "INSERT INTO ledger_entry (project, slug, number, kind, status, chat, data, created_at, folder) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![topic.project, topic.slug, number, kind, status, chat, entry.to_string(), now(), folder],
    ).map_err(|e| e.to_string())?;
    stored(db, topic, number)
}

#[derive(Clone)]
pub struct Row {
    pub number: i64,
    pub kind: String,
    pub status: String,
    pub chat: Option<String>,
    pub data: Value,
    pub history: Value,
    pub created_at: String,
    /// Why the Scribe doubts this entry's evidence, until someone reviews it.
    pub needs_review: Option<String>,
    /// The folder the entry was made in, where its commit is judged.
    pub folder: String,
}

pub fn rows(db: &Connection, topic: &Topic) -> Result<Vec<Row>, String> {
    let mut statement = db.prepare(
        "SELECT number, kind, status, chat, data, history, created_at, needs_review, folder FROM ledger_entry WHERE project = ?1 AND slug = ?2 ORDER BY number",
    ).map_err(|e| e.to_string())?;
    let found = statement.query_map(params![topic.project, topic.slug], |row| {
        let data: String = row.get(4)?;
        let history: String = row.get(5)?;
        Ok(Row {
            number: row.get(0)?,
            kind: row.get(1)?,
            status: row.get(2)?,
            chat: row.get(3)?,
            data: serde_json::from_str(&data).unwrap_or(Value::Null),
            history: serde_json::from_str(&history).unwrap_or(json!([])),
            created_at: row.get(6)?,
            needs_review: row.get(7)?,
            folder: row.get(8)?,
        })
    }).map_err(|e| e.to_string())?;
    found.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// What an entry relies on, as entry numbers in the same topic.
fn relies_on(data: &Value) -> Vec<i64> {
    data["relies_on"].as_array().into_iter().flatten().filter_map(|link| {
        link.as_i64().or_else(|| link.as_str().and_then(|s| s.trim_start_matches('#').parse().ok()))
    }).collect()
}

/// A topic's entries as readers see them: the stored status, made stale when
/// the files an entry rests on changed since its commit, and decisions
/// flagged for review when what they rely on went stale. Runs git.
pub fn present(topic: &Topic, rows: Vec<Row>) -> Vec<Value> {
    let project = Path::new(&topic.path);
    let mut checked = std::collections::HashMap::<(String, String, Vec<String>), bool>::new();
    let mut stale = std::collections::HashSet::<i64>::new();
    let mut unverifiable = std::collections::HashSet::<i64>::new();
    for row in &rows {
        if matches!(row.status.as_str(), "in-progress" | "abandoned") {
            continue;
        }
        let commit = row.data["commit"].as_str().unwrap_or("").to_string();
        let Some(folder) = judged_in(project, &row.folder, &commit) else {
            unverifiable.insert(row.number);
            continue;
        };
        let key = (folder.display().to_string(), commit, files_of(&row.data));
        let changed = *checked.entry(key.clone()).or_insert_with(|| changed_since(&folder, &key.1, &key.2));
        if changed {
            stale.insert(row.number);
        }
    }
    rows.into_iter().map(|row| {
        let status = if unverifiable.contains(&row.number) {
            "unverifiable".to_string()
        } else if stale.contains(&row.number) {
            "stale".to_string()
        } else {
            row.status.clone()
        };
        let review = relies_on(&row.data).iter().any(|link| stale.contains(link));
        shown(topic, row, status, review)
    }).collect()
}

fn shown(topic: &Topic, row: Row, status: String, review: bool) -> Value {
    let mut object: Map<String, Value> = row.data.as_object().cloned().unwrap_or_default();
    object.insert("id".into(), json!(row.number));
    object.insert("topic".into(), json!(topic.slug));
    object.insert("type".into(), json!(row.kind));
    object.insert("chat".into(), json!(row.chat));
    object.insert("title".into(), json!(title_of(&row.kind, &row.data)));
    object.insert("review".into(), json!(review));
    object.insert("history".into(), row.history);
    object.insert("createdAt".into(), json!(row.created_at));
    if let Some(doubt) = &row.needs_review {
        object.insert("needsReview".into(), json!(doubt));
    }
    if !row.folder.is_empty() {
        object.insert("folder".into(), json!(row.folder));
    }
    let reason = because(&row.kind, &status, &row.data, &topic.slug, row.number);
    if !reason.is_empty() {
        object.insert("because".into(), json!(reason));
    }
    object.insert("status".into(), json!(status));
    Value::Object(object)
}

fn stored(db: &Connection, topic: &Topic, number: i64) -> Result<Row, String> {
    rows(db, topic)?.into_iter().find(|row| row.number == number)
        .ok_or_else(|| format!("#{number} is not an entry of {}", topic.slug))
}

fn write_row(db: &Connection, topic: &Topic, row: &Row) -> Result<(), String> {
    db.execute(
        "UPDATE ledger_entry SET kind = ?4, status = ?5, data = ?6, history = ?7 WHERE project = ?1 AND slug = ?2 AND number = ?3",
        params![topic.project, topic.slug, row.number, row.kind, row.status, row.data.to_string(), row.history.to_string()],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// Save an entry someone has reviewed: a contest, an explanation or an
/// outcome answers the Scribe's doubt, so its needs-review mark goes.
fn write_reviewed(db: &Connection, topic: &Topic, row: &mut Row) -> Result<(), String> {
    write_row(db, topic, row)?;
    db.execute(
        "UPDATE ledger_entry SET needs_review = NULL WHERE project = ?1 AND slug = ?2 AND number = ?3",
        params![topic.project, topic.slug, row.number],
    ).map_err(|e| e.to_string())?;
    row.needs_review = None;
    Ok(())
}

fn push_history(row: &mut Row, item: Value) {
    if !row.history.is_array() {
        row.history = json!([]);
    }
    if let Some(items) = row.history.as_array_mut() {
        items.push(item);
    }
}

/// The part of an entry a contest argues with.
fn argued(row: &Row) -> Value {
    let keep = ["explanation", "evidence", "reason", "finding", "choice", "verdict", "result"];
    let object = row.data.as_object().map(|o| o.iter().filter(|(k, _)| keep.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect());
    Value::Object(object.unwrap_or_default())
}

/// Dispute an entry with evidence. An attempt goes back to unexplained; any
/// other entry is contested. Only the user reopens the user's decision.
pub fn contest(db: &Connection, topic: &Topic, number: i64, by: &str, owner: bool, reason: &str, evidence: &str) -> Result<Row, String> {
    if reason.trim().is_empty() {
        return Err("reason is required: why the entry is wrong".into());
    }
    if evidence.trim().is_empty() && !owner {
        return Err("a contest needs evidence: a measurement, profile, log, test or source that shows the entry is wrong".into());
    }
    let mut row = stored(db, topic, number)?;
    if row.kind == "decided" && text(&row.data, "decided_by") == "owner" && !owner {
        return Err("this decision is the user's; only the user can reopen it. Ask the user".into());
    }
    let before = argued(&row);
    row.status = if row.kind == "tried" && !owner { "unexplained".into() } else { "contested".into() };
    push_history(&mut row, json!({"kind": "contest", "at": now(), "by": by, "before": before, "reason": reason, "evidence": evidence}));
    write_reviewed(db, topic, &mut row)?;
    Ok(row)
}

/// Give an attempt the explanation it lacked, with its evidence.
pub fn explain(db: &Connection, topic: &Topic, number: i64, by: &str, explanation: &str, evidence: &str) -> Result<Row, String> {
    if explanation.trim().is_empty() {
        return Err("cause is required: why the outcome differed from what was expected".into());
    }
    let mut row = stored(db, topic, number)?;
    if row.kind != "tried" {
        return Err(format!("#{number} is not an attempt; contest it instead"));
    }
    let before = argued(&row);
    row.data["explanation"] = json!(explanation.trim());
    if !evidence.trim().is_empty() {
        row.data["evidence"] = json!(evidence.trim());
    }
    if text(&row.data, "verdict") == "unexplained" {
        row.data["verdict"] = json!("discarded");
    }
    row.status = status_of("tried", &row.data, Path::new(if row.folder.is_empty() { &topic.path } else { &row.folder })).into();
    push_history(&mut row, json!({"kind": "explain", "at": now(), "by": by, "before": before}));
    write_reviewed(db, topic, &mut row)?;
    Ok(row)
}

/// Record why an agent repeats a settled entry anyway.
pub fn repeat_despite(db: &Connection, topic: &Topic, number: i64, by: &str, reason: &str) -> Result<(), String> {
    if reason.trim().is_empty() {
        return Err(format!("reason is required: why #{number} should be retried"));
    }
    let mut row = stored(db, topic, number)?;
    push_history(&mut row, json!({"kind": "repeat", "at": now(), "by": by, "reason": reason}));
    write_row(db, topic, &row)
}

/// Record the outcome of an in-progress entry. The caller resolves
/// the outcome's commit first.
pub fn finish(db: &Connection, topic: &Topic, number: i64, by: &str, mut outcome: Value) -> Result<Row, String> {
    let mut row = stored(db, topic, number)?;
    if row.kind != "in-progress" {
        return Err(format!("#{number} is not in progress"));
    }
    if !outcome.is_object() {
        return Err("outcome must be a tried entry".into());
    }
    if outcome.get("type").is_none() {
        outcome["type"] = json!("tried");
    }
    let kind = validate(&outcome)?;
    if let Some(object) = outcome.as_object_mut() {
        object.remove("type");
    }
    let was = row.data.clone();
    push_history(&mut row, json!({"kind": "finish", "at": now(), "by": by, "was": was}));
    row.status = status_of(&kind, &outcome, Path::new(if row.folder.is_empty() { &topic.path } else { &row.folder })).into();
    row.kind = kind;
    row.data = outcome;
    write_reviewed(db, topic, &mut row)?;
    Ok(row)
}

/// Mark the work chat `chat` left in progress as abandoned; how many.
pub fn abandon(db: &Connection, chat: &str) -> Result<usize, String> {
    db.execute("UPDATE ledger_entry SET status = 'abandoned' WHERE chat = ?1 AND kind = 'in-progress' AND status = 'in-progress'", params![chat])
        .map_err(|e| e.to_string())
}

/// Entries matching every word of `query` and of `kind`, when given.
pub fn search(entries: Vec<Value>, query: &str, kind: Option<&str>) -> Vec<Value> {
    let wanted: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    entries.into_iter()
        .filter(|entry| kind.is_none_or(|kind| entry["type"] == kind))
        .filter(|entry| {
            let said = entry.to_string().to_lowercase();
            wanted.iter().all(|word| said.contains(word))
        })
        .collect()
}

// --- What a chat is told ---------------------------------------------------------

/// How many entries the summary lists; the rest are a search away.
const SUMMARY_MOST: usize = 30;

pub fn summary_line(entry: &Value) -> String {
    let kind = entry["type"].as_str().unwrap_or("");
    let mut line = format!("#{} {} [{}] {}", entry["id"], kind, entry["status"].as_str().unwrap_or(""), entry["title"].as_str().unwrap_or(""));
    // Each part is labelled by its field name, so a chat that copies the
    // listing writes the fields the ledger reads.
    let add = |line: &mut String, field: &str| {
        let said = text(entry, field);
        if !said.is_empty() {
            line.push_str(&format!("; {field}: {said}"));
        }
    };
    match kind {
        "tried" => {
            for field in ["expected", "actual", "explanation", "evidence", "verdict"] {
                add(&mut line, field);
            }
        }
        "decided" | "ruled-out" => add(&mut line, "reason"),
        "researched" => add(&mut line, "finding"),
        "in-progress" => {
            if let Some(chat) = entry["chat"].as_str() {
                line.push_str(&format!("; by chat {chat}"));
            }
        }
        _ => {}
    }
    if entry["review"] == true {
        line.push_str(" (needs review: what it relies on is stale)");
    }
    line
}

/// One entry as a watcher reads it when its activity does not cite it:
/// `short_line`, with an attempt's verdict.
pub fn watcher_line(entry: &Value) -> String {
    let mut line = short_line(entry);
    let verdict = text(entry, "verdict");
    if entry["type"] == "tried" && !verdict.is_empty() {
        line.push_str(&format!("; verdict: {verdict}"));
    }
    line
}

/// How many of a topic's latest entries the short summary names.
const SHORT_MOST: usize = 8;
/// How long one entry's title may be in the short summary.
const SHORT_TITLE: usize = 100;
/// How much the short summary's entry lines may hold, across all topics.
const SHORT_BUDGET: usize = 2000;

/// The text a chat is told about its topics' entries, or empty when none
/// has any. It is short: each topic's counts and its latest titles, with
/// the commands that read the rest. A chat gets it on attach, after every
/// compaction and with a worker's brief, so a full dump would fill its
/// context with entries it may never need.
pub fn context(sections: &[(Topic, Vec<Value>)]) -> String {
    let mut parts = Vec::new();
    let mut spent = 0;
    for (topic, listed) in sections {
        if listed.is_empty() {
            continue;
        }
        let mut part = format!("## Ledger: {} ({}): {}", topic.name, topic.slug, counts(listed));
        let mut named = 0;
        for entry in listed.iter().rev().take(SHORT_MOST) {
            let line = short_line(entry);
            if spent + line.len() > SHORT_BUDGET {
                break;
            }
            spent += line.len();
            named += 1;
            part.push('\n');
            part.push_str(&line);
        }
        if listed.len() > named {
            part.push_str(&format!("\n… {} more: atelier tool ledger search {} WORDS", listed.len() - named, topic.slug));
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return String::new();
    }
    format!(
        "What this work's ledger holds. Before trying, measuring or deciding something, search it with `atelier tool ledger search SLUG WORDS`; `atelier tool ledger context` prints every entry in full. Do not repeat a settled entry without a reason; retry an unexplained one only to find out why. Record what you try, measure, decide and find with `atelier tool ledger add`: `atelier tool ledger fields TYPE` lists the fields each type takes, and the atelier-ledger skill explains them.\n\n{}",
        parts.join("\n\n")
    )
}

/// Every entry of each topic in full, for a chat that asks for it.
pub fn context_full(sections: &[(Topic, Vec<Value>)]) -> String {
    let mut parts = Vec::new();
    for (topic, listed) in sections {
        if listed.is_empty() {
            continue;
        }
        let lines: Vec<String> = listed.iter().rev().take(SUMMARY_MOST).map(summary_line).collect();
        let mut part = format!("## Ledger: {} ({})\n{}", topic.name, topic.slug, lines.join("\n"));
        if listed.len() > SUMMARY_MOST {
            part.push_str(&format!("\n… {} older entries: atelier tool ledger search {} WORDS", listed.len() - SUMMARY_MOST, topic.slug));
        }
        parts.push(part);
    }
    parts.join("\n\n")
}

/// How many entries a topic holds, by type: "37 entries: 20 tried, 9 decided".
fn counts(listed: &[Value]) -> String {
    let mut kinds: Vec<(String, usize)> = Vec::new();
    for entry in listed {
        let kind = entry["type"].as_str().unwrap_or("other").to_string();
        match kinds.iter_mut().find(|(seen, _)| *seen == kind) {
            Some((_, n)) => *n += 1,
            None => kinds.push((kind, 1)),
        }
    }
    kinds.sort_by(|a, b| b.1.cmp(&a.1));
    let each: Vec<String> = kinds.iter().map(|(kind, n)| format!("{n} {kind}")).collect();
    let total = if listed.len() == 1 { "1 entry".to_string() } else { format!("{} entries", listed.len()) };
    format!("{total}: {}", each.join(", "))
}

/// One entry as its number, type, status and clipped title.
fn short_line(entry: &Value) -> String {
    let title = entry["title"].as_str().unwrap_or("");
    let title = match title.char_indices().nth(SHORT_TITLE) {
        Some((cut, _)) => format!("{}…", &title[..cut]),
        None => title.to_string(),
    };
    let mut line = format!("#{} {} [{}] {}", entry["id"], entry["type"].as_str().unwrap_or(""), entry["status"].as_str().unwrap_or(""), title);
    if entry["review"] == true {
        line.push_str(" (needs review)");
    }
    line
}


/// The Scribe doubts entry `number` of `topic`: it is marked for review with
/// `reason`, and the flag goes with its chat's next report.
pub fn doubt(db: &Connection, topic: &Topic, number: i64, reason: &str) -> Result<bool, String> {
    let changed = db.execute(
        "UPDATE ledger_entry SET needs_review = ?4, review_sent = 0 WHERE project = ?1 AND slug = ?2 AND number = ?3",
        params![topic.project, topic.slug, number, reason],
    ).map_err(|e| e.to_string())?;
    Ok(changed > 0)
}

/// The review flags on chat `chat`'s entries not yet reported, as lines;
/// they are marked reported.
pub fn take_reviews(db: &Connection, chat: &str) -> Result<Vec<String>, String> {
    let found: Vec<(String, i64, String)> = {
        let mut statement = db.prepare(
            "SELECT slug, number, needs_review FROM ledger_entry WHERE chat = ?1 AND needs_review IS NOT NULL AND review_sent = 0 ORDER BY slug, number",
        ).map_err(|e| e.to_string())?;
        let rows = statement.query_map(params![chat], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?
    };
    if !found.is_empty() {
        db.execute("UPDATE ledger_entry SET review_sent = 1 WHERE chat = ?1 AND needs_review IS NOT NULL", params![chat])
            .map_err(|e| e.to_string())?;
    }
    Ok(found.into_iter().map(|(slug, number, why)| format!("#{number} ({slug}) needs review: {why}")).collect())
}

/// The Scribe recorded entry `number` of `topic` without the explanation it
/// needs: the chat that ran it is asked why, once its attempt is over.
pub fn ask_later(db: &Connection, topic: &Topic, number: i64) -> Result<(), String> {
    db.execute(
        "UPDATE ledger_entry SET to_ask = 1 WHERE project = ?1 AND slug = ?2 AND number = ?3",
        params![topic.project, topic.slug, number],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// Chat `chat`'s attempts the Scribe recorded without an explanation and
/// has not asked about yet, as (topic, number, title); they are marked
/// asked, so no attempt is asked about twice.
pub fn take_unexplained(db: &Connection, chat: &str) -> Result<Vec<(String, i64, String)>, String> {
    let found: Vec<(String, i64, String, String)> = {
        let mut statement = db.prepare(
            "SELECT slug, number, kind, data FROM ledger_entry WHERE chat = ?1 AND to_ask = 1 AND status = 'unexplained' ORDER BY slug, number",
        ).map_err(|e| e.to_string())?;
        let rows = statement.query_map(params![chat], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))).map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?
    };
    if !found.is_empty() {
        db.execute("UPDATE ledger_entry SET to_ask = 2 WHERE chat = ?1 AND to_ask = 1", params![chat])
            .map_err(|e| e.to_string())?;
    }
    Ok(found.into_iter().map(|(slug, number, kind, data)| {
        let data: Value = serde_json::from_str(&data).unwrap_or(Value::Null);
        (slug, number, title_of(&kind, &data))
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Watchers section asks for the totals every few seconds, and a
    /// result can be hundreds of kilobytes: the index has to answer alone.
    #[test]
    fn a_watchers_totals_are_read_without_its_results() {
        let db = Connection::open_in_memory().unwrap();
        ensure_schema(&db).unwrap();
        let add = |watcher: &str, result: &str| {
            db.execute("INSERT INTO watcher_run (session, watcher, chat, at, trigger, status, result) VALUES ('s', ?1, 'c', 'x', 't', 'ok', ?2)", params![watcher, result]).unwrap();
        };
        add("w", r#"{"entries":[1,2],"warnings":[1],"drift":[1],"concerns":[1,2]}"#);
        add("w", r#"{"entries":[3]}"#);
        add("w", "{}");
        add("w", "cut off {");
        add("other", r#"{"entries":[1],"warnings":[1]}"#);
        assert_eq!(run_totals(&db, "s", "w").unwrap(), (4, 3, 4));
        assert_eq!(run_totals(&db, "s", "none").unwrap(), (0, 0, 0));
        // SQLite's program for the query: a call to a JSON function in it means
        // it parses results instead of taking the numbers from the index.
        let program: Vec<String> = db
            .prepare(&format!("EXPLAIN {}", run_totals_sql())).unwrap()
            .query_map(params!["s", "w"], |row| Ok(row.get::<_, Option<String>>(5)?.unwrap_or_default())).unwrap()
            .collect::<Result<_, _>>().unwrap();
        assert!(!program.iter().any(|step| step.starts_with("json_")), "{program:?}");
    }

    #[test]
    fn the_summary_a_chat_is_told_stays_short_however_long_the_ledger_is() {
        let topic = Topic { project: "p".into(), slug: "scale".into(), name: "Path tracer scale".into(), summary: String::new(), path: String::new() };
        let long = "word ".repeat(400);
        let entries: Vec<Value> = (1..=40)
            .map(|n| json!({"id": n, "type": if n % 3 == 0 { "decided" } else { "tried" }, "status": "settled", "title": format!("Entry {n} {long}"), "reason": long, "actual": long, "explanation": long}))
            .collect();
        let sections = vec![(topic, entries)];
        let short = context(&sections);
        assert!(short.len() < 3000, "the summary is {} characters long", short.len());
        assert!(short.contains("40 entries: 27 tried, 13 decided"), "{short}");
        assert!(short.contains("#40 tried [settled] Entry 40"), "{short}");
        assert!(short.contains("atelier tool ledger search scale WORDS"), "{short}");
        assert!(!short.contains("#30 "), "an older entry was listed: {short}");
        let full = context_full(&sections);
        assert!(full.contains("; explanation: word"), "the full read lost an entry's detail");
    }

    #[test]
    fn related_needs_two_shared_words_unless_the_topic_has_one() {
        let db = Connection::open_in_memory().unwrap();
        ensure_schema(&db).unwrap();
        create_topic(&db, "p", "tiles", "Tile lookup speed", "", "").unwrap();
        create_topic(&db, "p", "uploads", "Uploads", "", "").unwrap();
        let slugs = |text: &str| related(&db, "p", text, &[]).unwrap().into_iter().map(|t| t.slug).collect::<Vec<_>>();
        assert_eq!(slugs("Why is the tile lookup slow?"), vec!["tiles"]);
        assert!(slugs("The tile colour is wrong").is_empty());
        assert_eq!(slugs("Make uploads resumable"), vec!["uploads"]);
        assert!(slugs("Rename the settings page title").is_empty());
    }
}

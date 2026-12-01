//! Topic ledgers (docs/designs/ledgers-and-watchers.md): a named record for
//! one area of work in a project. Chats attach to topics; a worker sees its
//! orchestrator's. Each entry is typed, carries the fields its type requires,
//! and gets a status from the evidence it gives, so the guards can tell a
//! settled result from one nobody understood.
//!
//! Each chat also has a charter: its goal, what done means, its constraints
//! and its non-goals. Only the owner changes the goal, done-when and
//! non-goals; an agent's change to them waits for the owner.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::path::Path;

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
CREATE TABLE IF NOT EXISTS ledger_charter (
  session TEXT PRIMARY KEY,
  charter TEXT NOT NULL,
  at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ledger_charter_proposal (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  session TEXT NOT NULL,
  charter TEXT NOT NULL,
  status TEXT NOT NULL,
  by_chat TEXT,
  at TEXT NOT NULL
);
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
"#;

pub fn ensure_schema(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(SCHEMA)
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Every entry type, as agents and the scribe name them.
pub const TYPES: &[&str] = &["tried", "measured", "decided", "researched", "ruled-out", "in-progress"];

/// The fields each type must give.
fn required(kind: &str) -> &'static [&'static str] {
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
    if !missing.is_empty() {
        return Err(format!("a {kind} entry needs {}", missing.join(", ")));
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

#[derive(Clone, Debug)]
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
        return Err("give the topic a name".into());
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
        .ok_or_else(|| format!("{slug} is not a topic in this project; attach to the topic of your area from: atelier tool ledger topic list"))
}

pub fn topics(db: &Connection, project: &str) -> Result<Vec<Topic>, String> {
    let mut statement = db.prepare("SELECT project, slug, name, summary, path FROM ledger_topic WHERE project = ?1 ORDER BY slug")
        .map_err(|e| e.to_string())?;
    let rows = statement.query_map(params![project], topic_from).map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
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
        return Err("give the topic a name".into());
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
    db.execute("DELETE FROM ledger_attach WHERE session = ?1 AND slug = ?2", params![session, slug]).map_err(|e| e.to_string())?;
    Ok(())
}

/// The topics chat `session` is attached to, and those of its orchestrator
/// `parent`, each once.
pub fn attached(db: &Connection, session: &str, parent: Option<&str>) -> Result<Vec<Topic>, String> {
    let mut statement = db.prepare(
        "SELECT t.project, t.slug, t.name, t.summary, t.path FROM ledger_attach a
         JOIN ledger_topic t ON t.project = a.project AND t.slug = a.slug
         WHERE a.session = ?1 OR a.session = ?2 ORDER BY a.at, t.slug",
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

/// Add an entry to a topic; the row as kept.
pub fn add(db: &Connection, topic: &Topic, chat: Option<&str>, mut entry: Value) -> Result<Row, String> {
    let kind = validate(&entry)?;
    if let Some(object) = entry.as_object_mut() {
        for kept in ["id", "type", "status", "chat", "history", "review", "topic", "title", "createdAt", "chatTitle"] {
            object.remove(kept);
        }
    }
    let status = status_of(&kind, &entry, Path::new(&topic.path));
    let number: i64 = db.query_row(
        "SELECT COALESCE(MAX(number), 0) + 1 FROM ledger_entry WHERE project = ?1 AND slug = ?2",
        params![topic.project, topic.slug], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    db.execute(
        "INSERT INTO ledger_entry (project, slug, number, kind, status, chat, data, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![topic.project, topic.slug, number, kind, status, chat, entry.to_string(), now()],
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
}

pub fn rows(db: &Connection, topic: &Topic) -> Result<Vec<Row>, String> {
    let mut statement = db.prepare(
        "SELECT number, kind, status, chat, data, history, created_at FROM ledger_entry WHERE project = ?1 AND slug = ?2 ORDER BY number",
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
    let folder = Path::new(&topic.path);
    let mut checked = std::collections::HashMap::<(String, Vec<String>), bool>::new();
    let mut stale = std::collections::HashSet::<i64>::new();
    for row in &rows {
        if matches!(row.status.as_str(), "in-progress" | "abandoned") {
            continue;
        }
        let key = (row.data["commit"].as_str().unwrap_or("").to_string(), files_of(&row.data));
        let changed = *checked.entry(key.clone()).or_insert_with(|| changed_since(folder, &key.0, &key.1));
        if changed {
            stale.insert(row.number);
        }
    }
    rows.into_iter().map(|row| {
        let status = if stale.contains(&row.number) { "stale".to_string() } else { row.status.clone() };
        let review = relies_on(&row.data).iter().any(|link| stale.contains(link));
        shown(topic, row, status, review)
    }).collect()
}

fn shown(topic: &Topic, row: Row, status: String, review: bool) -> Value {
    let mut object: Map<String, Value> = row.data.as_object().cloned().unwrap_or_default();
    object.insert("id".into(), json!(row.number));
    object.insert("topic".into(), json!(topic.slug));
    object.insert("type".into(), json!(row.kind));
    object.insert("status".into(), json!(status));
    object.insert("chat".into(), json!(row.chat));
    object.insert("title".into(), json!(title_of(&row.kind, &row.data)));
    object.insert("review".into(), json!(review));
    object.insert("history".into(), row.history);
    object.insert("createdAt".into(), json!(row.created_at));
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
/// other entry is contested. Only the owner reopens the owner's decision.
pub fn contest(db: &Connection, topic: &Topic, number: i64, by: &str, owner: bool, reason: &str, evidence: &str) -> Result<Row, String> {
    if reason.trim().is_empty() {
        return Err("say why the entry is wrong".into());
    }
    if evidence.trim().is_empty() && !owner {
        return Err("a contest needs evidence: a measurement, profile, log, test or source that shows the entry is wrong".into());
    }
    let mut row = stored(db, topic, number)?;
    if row.kind == "decided" && text(&row.data, "decided_by") == "owner" && !owner {
        return Err("this decision is the owner's; only the owner can reopen it. Ask the owner".into());
    }
    let before = argued(&row);
    row.status = if row.kind == "tried" && !owner { "unexplained".into() } else { "contested".into() };
    push_history(&mut row, json!({"kind": "contest", "at": now(), "by": by, "before": before, "reason": reason, "evidence": evidence}));
    write_row(db, topic, &row)?;
    Ok(row)
}

/// Give an attempt the explanation it lacked, with its evidence.
pub fn explain(db: &Connection, topic: &Topic, number: i64, by: &str, explanation: &str, evidence: &str) -> Result<Row, String> {
    if explanation.trim().is_empty() {
        return Err("give the technical cause: why the outcome differed from what was expected".into());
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
    row.status = status_of("tried", &row.data, Path::new(&topic.path)).into();
    push_history(&mut row, json!({"kind": "explain", "at": now(), "by": by, "before": before}));
    write_row(db, topic, &row)?;
    Ok(row)
}

/// Record why an agent repeats a settled entry anyway.
pub fn repeat_despite(db: &Connection, topic: &Topic, number: i64, by: &str, reason: &str) -> Result<(), String> {
    if reason.trim().is_empty() {
        return Err(format!("say why #{number} is worth repeating"));
    }
    let mut row = stored(db, topic, number)?;
    push_history(&mut row, json!({"kind": "repeat", "at": now(), "by": by, "reason": reason}));
    write_row(db, topic, &row)
}

/// Turn work in progress into the attempt it became. The caller resolves
/// the outcome's commit first.
pub fn finish(db: &Connection, topic: &Topic, number: i64, by: &str, mut outcome: Value) -> Result<Row, String> {
    let mut row = stored(db, topic, number)?;
    if row.kind != "in-progress" {
        return Err(format!("#{number} is not in progress"));
    }
    if !outcome.is_object() {
        return Err("give the outcome as a tried entry".into());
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
    row.status = status_of(&kind, &outcome, Path::new(&topic.path)).into();
    row.kind = kind;
    row.data = outcome;
    write_row(db, topic, &row)?;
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
    let add = |line: &mut String, label: &str, field: &str| {
        let said = text(entry, field);
        if !said.is_empty() {
            line.push_str(&format!("; {label}: {said}"));
        }
    };
    match kind {
        "tried" => {
            add(&mut line, "expected", "expected");
            add(&mut line, "actual", "actual");
            add(&mut line, "why", "explanation");
            add(&mut line, "verdict", "verdict");
        }
        "decided" => add(&mut line, "because", "reason"),
        "researched" => add(&mut line, "finding", "finding"),
        "ruled-out" => add(&mut line, "because", "reason"),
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

/// The text a chat is told about its topics' entries, or empty when none
/// has any.
pub fn context(sections: &[(Topic, Vec<Value>)]) -> String {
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
    if parts.is_empty() {
        return String::new();
    }
    format!(
        "What this work's ledger already holds. Do not repeat a settled entry without a reason; retry an unexplained one only to find out why. Record what you try, measure, decide and find with `atelier tool ledger add`.\n\n{}",
        parts.join("\n\n")
    )
}

// --- Charter -------------------------------------------------------------------------

/// The fields only the owner changes.
const OWNERS: &[&str] = &["goal", "done_when", "non_goals"];

pub fn validate_charter(charter: &Value) -> Result<Value, String> {
    if text(charter, "goal").is_empty() {
        return Err("a charter needs a goal".into());
    }
    let list = |field: &str| charter.get(field).cloned().filter(Value::is_array).unwrap_or(json!([]));
    let constraints: Vec<Value> = list("constraints").as_array().unwrap().iter().map(|c| match c {
        Value::String(text) => json!({"text": text, "source": "agent"}),
        other => other.clone(),
    }).collect();
    Ok(json!({
        "goal": text(charter, "goal"),
        "done_when": list("done_when"),
        "constraints": constraints,
        "non_goals": list("non_goals"),
    }))
}

pub fn charter(db: &Connection, session: &str) -> Result<Option<Value>, String> {
    let kept: Option<String> = db.query_row("SELECT charter FROM ledger_charter WHERE session = ?1", params![session], |row| row.get(0))
        .optional().map_err(|e| e.to_string())?;
    Ok(kept.and_then(|text| serde_json::from_str(&text).ok()))
}

/// A chat's charter, or its orchestrator's.
pub fn charter_for(db: &Connection, session: &str, parent: Option<&str>) -> Result<Option<Value>, String> {
    match charter(db, session)? {
        Some(found) => Ok(Some(found)),
        None => match parent {
            Some(parent) => charter(db, parent),
            None => Ok(None),
        },
    }
}

fn keep_charter(db: &Connection, session: &str, charter: &Value) -> Result<(), String> {
    db.execute(
        "INSERT INTO ledger_charter (session, charter, at) VALUES (?1, ?2, ?3) ON CONFLICT(session) DO UPDATE SET charter = excluded.charter, at = excluded.at",
        params![session, charter.to_string(), now()],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// Set a chat's charter. The owner's applies; an agent's applies only when it
/// leaves the owner's fields alone, and otherwise waits as a proposal.
pub fn set_charter(db: &Connection, session: &str, owner: bool, by: &str, charter: &Value) -> Result<Value, String> {
    let charter = validate_charter(charter)?;
    let current = self::charter(db, session)?;
    let touches_owners = match &current {
        None => true,
        Some(current) => OWNERS.iter().any(|field| current[*field] != charter[*field]),
    };
    if owner || !touches_owners {
        keep_charter(db, session, &charter)?;
        return Ok(json!({"applied": true, "charter": charter}));
    }
    db.execute("UPDATE ledger_charter_proposal SET status = 'replaced' WHERE session = ?1 AND status = 'waiting'", params![session])
        .map_err(|e| e.to_string())?;
    db.execute(
        "INSERT INTO ledger_charter_proposal (session, charter, status, by_chat, at) VALUES (?1, ?2, 'waiting', ?3, ?4)",
        params![session, charter.to_string(), by, now()],
    ).map_err(|e| e.to_string())?;
    let id = db.last_insert_rowid();
    Ok(json!({"applied": false, "proposal": {"id": id, "status": "waiting", "charter": charter},
              "note": "The goal, done-when and non-goals are the owner's. Your change waits for the owner's approval in the chat's Ledger view."}))
}

pub fn proposals(db: &Connection, session: &str) -> Result<Vec<Value>, String> {
    let mut statement = db.prepare("SELECT id, charter, status, by_chat, at FROM ledger_charter_proposal WHERE session = ?1 AND status = 'waiting' ORDER BY id")
        .map_err(|e| e.to_string())?;
    let found = statement.query_map(params![session], |row| {
        let charter: String = row.get(1)?;
        Ok(json!({"id": row.get::<_, i64>(0)?, "charter": serde_json::from_str::<Value>(&charter).unwrap_or(Value::Null),
                  "status": row.get::<_, String>(2)?, "by": row.get::<_, Option<String>>(3)?, "at": row.get::<_, String>(4)?}))
    }).map_err(|e| e.to_string())?;
    found.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// The owner answers a waiting charter change.
pub fn answer_proposal(db: &Connection, session: &str, id: i64, approve: bool) -> Result<Value, String> {
    let kept: Option<String> = db.query_row(
        "SELECT charter FROM ledger_charter_proposal WHERE id = ?1 AND session = ?2 AND status = 'waiting'", params![id, session], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?;
    let charter: Value = serde_json::from_str(&kept.ok_or_else(|| format!("{id} is not a waiting charter change"))?).map_err(|e| e.to_string())?;
    db.execute("UPDATE ledger_charter_proposal SET status = ?2 WHERE id = ?1", params![id, if approve { "approved" } else { "declined" }])
        .map_err(|e| e.to_string())?;
    if approve {
        keep_charter(db, session, &charter)?;
    }
    Ok(json!({"charter": self::charter(db, session)?}))
}

#[cfg(test)]
mod tests {
    use super::*;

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

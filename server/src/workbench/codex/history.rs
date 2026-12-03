//! Read-only Codex discovery and persisted-setting functions.

use super::transport::{CodexTransport, CodexTransportError};
use serde_json::{json, Value};
use std::fs::{self, File};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

const MODES: &[&str] = &["untrusted", "on-request", "never"];
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

pub(crate) fn machine_context(text: &str) -> bool {
    let text = text.trim_start();
    [
        "<codex_internal_context",
        "<environment_context>",
        "<skills_instructions>",
        "<permissions instructions>",
        "<apps_instructions>",
        "<plugins_instructions>",
        "# AGENTS.md instructions for ",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
}

fn human_message(row: &Value) -> bool {
    let payload = &row["payload"];
    if row["type"] == "event_msg" && payload["type"] == "user_message" {
        return true;
    }
    if row["type"] != "response_item" || payload["type"] != "message" || payload["role"] != "user" {
        return false;
    }
    let mut saw_text = false;
    for text in payload["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str())
        .filter(|text| !text.trim().is_empty())
    {
        saw_text = true;
        if !machine_context(text) {
            return true;
        }
    }
    // An image-only input is still a human turn.
    !saw_text
        && payload["content"]
            .as_array()
            .is_some_and(|content| !content.is_empty())
}

/// When something last happened in the chat, as the rollout itself says.
///
/// Not the file's modification time, and not the user's index. A rollout is
/// rewritten for reasons that are not the conversation, and a chat nobody has
/// worked in since March then reports the moment this app happened to look at
/// it. The rows carry the truth (bw-t26l.22).
pub fn last_happened_at(path: &Path) -> Option<String> {
    remembered(path, Asked::Happened, |_| true)
}

pub fn last_spoke_at(path: &Path) -> Option<String> {
    remembered(path, Asked::Spoke, human_message)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
enum Asked {
    Happened,
    Spoke,
    Source,
}

/// What one rollout answered, and how long it was and when it was written
/// when it did.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Answered {
    len: u64,
    /// Just past the last whole row when it was read. A row still being
    /// written at the time is read again from its start.
    whole: u64,
    modified: Option<SystemTime>,
    answer: Option<Value>,
}

type Answers = HashMap<(PathBuf, Asked), Answered>;

fn answers() -> &'static Mutex<Answers> {
    static ANSWERS: OnceLock<Mutex<Answers>> = OnceLock::new();
    ANSWERS.get_or_init(|| {
        Mutex::new(
            ANSWER_STORE
                .get()
                .map(|store| load_answers(store))
                .unwrap_or_default(),
        )
    })
}

/// Where the rollout answers are kept between runs, when they are kept.
static ANSWER_STORE: OnceLock<PathBuf> = OnceLock::new();

/// Keep what every rollout answered in `store`, so a restart does not read
/// them all again.
///
/// Kept only in memory, the first discovery after every start read every
/// rollout on the machine from its end back to its last matching row —
/// measured at 346 MB against 2.3 GB of rollouts, the same as with no
/// memory at all. A rollout is read again only when its size or clock moved
/// (bw-sppo.2).
pub fn keep_answers_in(store: PathBuf) {
    let _ = ANSWER_STORE.set(store);
}

fn load_answers(store: &Path) -> Answers {
    fs::read(store)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<((PathBuf, Asked), Answered)>>(&bytes).ok())
        .map(|known| known.into_iter().collect())
        .unwrap_or_default()
}

/// Write what is known, leaving out rollouts that have been removed. Written beside
/// and renamed over, so a reader never finds half a file.
fn save_answers(store: &Path, known: &Answers) -> std::io::Result<()> {
    let kept: Vec<(&(PathBuf, Asked), &Answered)> =
        known.iter().filter(|((path, _), _)| path.exists()).collect();
    let beside = store.with_extension("json.part");
    fs::write(&beside, serde_json::to_vec(&kept)?)?;
    fs::rename(&beside, store)
}

/// Save the answers if anything changed since the last save, at most twice a
/// minute. Discovery calls this once it has asked every rollout.
pub fn saved_answers() {
    static SAVED: Mutex<Option<(std::time::Instant, usize)>> = Mutex::new(None);
    let Some(store) = ANSWER_STORE.get() else {
        return;
    };
    let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    let recently = saved.is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(30));
    let known = answers().lock().unwrap_or_else(|e| e.into_inner());
    let learned = LEARNED.load(std::sync::atomic::Ordering::Relaxed);
    // Before the first save what was learned is counted from the start: a
    // start that learned nothing has nothing to write.
    if recently || saved.map_or(0, |(_, then)| then) == learned {
        return;
    }
    match save_answers(store, &known) {
        Ok(()) => *saved = Some((std::time::Instant::now(), learned)),
        Err(error) => tracing::warn!(%error, "could not cache Codex rollout responses"),
    }
}

/// How many answers have been read from a rollout rather than remembered.
static LEARNED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A rollout's answer, read again only when the file changed, and then only
/// the part it added.
///
/// Discovery asks every rollout on the machine each time the sidebar loads,
/// and a load follows any write to any chat. A thread with no person's
/// message near its end was read from its last byte to its first on every one
/// of those — the same ten old files, nine megabytes a second, around the
/// clock (bw-69sa.1). A rollout only grows, so a later matching row can only
/// be in what it added; a file that shrank or was rewritten in place is read
/// whole again.
fn remembered(path: &Path, asked: Asked, accept: impl Fn(&Value) -> bool) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    let (len, modified) = (meta.len(), meta.modified().ok());
    let key = (path.to_path_buf(), asked);
    let known = answers()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .cloned();
    let answer = match known {
        Some(known) if known.len == len && known.modified == modified => {
            return known
                .answer
                .and_then(|answer| answer.as_str().map(str::to_string))
        }
        Some(known) if known.len < len => last_row_timestamp(path, known.whole, &accept)
            .map(Value::String)
            .or(known.answer),
        _ => last_row_timestamp(path, 0, &accept).map(Value::String),
    };
    LEARNED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    answers().lock().unwrap_or_else(|e| e.into_inner()).insert(
        key,
        Answered {
            len,
            whole: whole_rows_end(path, len),
            modified,
            answer: answer.clone(),
        },
    );
    answer.and_then(|answer| answer.as_str().map(str::to_string))
}

/// Where the rollout's last whole row ends, looking back from `len`: just past
/// its last newline, or the start when there is none.
fn whole_rows_end(path: &Path, len: u64) -> u64 {
    const BLOCK: u64 = 64 * 1024;
    let Ok(mut file) = File::open(path) else {
        return 0;
    };
    let mut end = len;
    while end > 0 {
        let start = end.saturating_sub(BLOCK);
        let mut bytes = vec![0; (end - start) as usize];
        if file.seek(SeekFrom::Start(start)).is_err() || file.read_exact(&mut bytes).is_err() {
            return 0;
        }
        if let Some(newline) = bytes.iter().rposition(|byte| *byte == b'\n') {
            return start + newline as u64 + 1;
        }
        end = start;
    }
    0
}

/// The timestamp of the last row the test accepts, read backwards in complete
/// JSONL rows. Long command output can put that row megabytes behind the
/// file's end; a fixed tail window silently answers with a later row that does
/// not match. Blocks are joined across their boundary and reading stops at the
/// first matching row, so the common case remains one bounded tail read.
///
/// `floor` is where an earlier read already looked: nothing before it is read.
fn last_row_timestamp(path: &Path, floor: u64, accept: impl Fn(&Value) -> bool) -> Option<String> {
    const BLOCK: u64 = 256 * 1024;
    let mut file = File::open(path).ok()?;
    let mut end = file.metadata().ok()?.len();
    let mut suffix = Vec::new();
    while end > floor {
        let start = end.saturating_sub(BLOCK).max(floor);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut bytes = vec![0; (end - start) as usize];
        file.read_exact(&mut bytes).ok()?;
        bytes.extend_from_slice(&suffix);
        let complete_from = if start == floor {
            0
        } else if let Some(newline) = bytes.iter().position(|byte| *byte == b'\n') {
            suffix = bytes[..newline].to_vec();
            newline + 1
        } else {
            suffix = bytes;
            end = start;
            continue;
        };
        for line in String::from_utf8_lossy(&bytes[complete_from..])
            .lines()
            .rev()
        {
            let Ok(row) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            if accept(&row) {
                if let Some(at) = row["timestamp"].as_str() {
                    return Some(at.to_string());
                }
            }
        }
        end = start;
    }
    None
}

/// Who began a thread, `person` or `agent`, as its own record says; `unknown`
/// when nothing does.
///
/// Codex writes the answer into the first line of the rollout, `session_meta`:
/// `source` is `"cli"` or `"vscode"` for a person's own thread and
/// an object naming the subagent kind for one another thread started —
/// `{"subagent":{"other":"guardian"}}` is what every one of the user's 144
/// guardian review threads carried. The index's `thread/list` answers the
/// same field on the thread when it has it, and is asked first (bw-p61.17).
///
/// `"exec"` is a non-interactive `codex exec` run, and a program begins
/// those: the app for every external review (bw-s7cd), and scripts and skills
/// by the thousand — 4,733 of the user's threads were one image-generation
/// script's runs, every one `"exec"` with `thread_source` `"user"`, and they
/// buried the user's own chats in the sidebar (bw-6usxb). Nothing in the
/// record tells a run typed manually from one a script started, so every
/// `"exec"` thread is the agents' own; the switch that shows every chat still
/// shows them.
pub fn begun_by(thread: &Value) -> &'static str {
    let source = thread
        .get("source")
        .filter(|source| !source.is_null())
        .cloned()
        .or_else(|| {
            thread["path"]
                .as_str()
                .and_then(|path| session_source(Path::new(path)))
        })
        .unwrap_or(Value::Null);
    match source {
        Value::Null => "unknown",
        Value::String(kind) if kind == "exec" => "agent",
        source if by_a_subagent(&source) => "agent",
        _ => "person",
    }
}

fn by_a_subagent(source: &Value) -> bool {
    match source {
        Value::Object(map) => map.keys().any(|key| key.eq_ignore_ascii_case("subagent")),
        Value::String(kind) => {
            let kind = kind.to_ascii_lowercase().replace('_', "");
            kind.starts_with("subagent")
        }
        _ => false,
    }
}

/// What a rollout's `session_meta`, its first line, says began the thread.
///
/// Two fields carry that now. `codex exec` keeps `source` at `"exec"` and
/// files the kind it was handed under `thread_source` — measured against
/// codex-cli 0.153.4, where `codex exec --thread-source subAgentReview` wrote
/// `"source":"exec","thread_source":"subAgentReview"`. Whichever of the two
/// names a subagent is the answer; `source` is the answer otherwise, as it
/// always was.
fn session_source(path: &Path) -> Option<Value> {
    // The first line is written once, so a rollout that has not shrunk
    // answers what it answered before.
    let len = fs::metadata(path).ok()?.len();
    let key = (path.to_path_buf(), Asked::Source);
    if let Some(known) = answers().lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        if known.len <= len && known.answer.is_some() {
            return known.answer.clone();
        }
    }
    let answer = read_session_source(path);
    LEARNED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    answers().lock().unwrap_or_else(|e| e.into_inner()).insert(
        key,
        Answered {
            len,
            whole: len,
            modified: None,
            answer: answer.clone(),
        },
    );
    answer
}

fn read_session_source(path: &Path) -> Option<Value> {
    let file = File::open(path).ok()?;
    let mut line = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(file), &mut line).ok()?;
    let row: Value = serde_json::from_str(line.trim()).ok()?;
    if row["type"] != "session_meta" {
        return None;
    }
    let handed = row["payload"]["thread_source"].clone();
    if by_a_subagent(&handed) {
        return Some(handed);
    }
    let source = row["payload"]["source"].clone();
    (!source.is_null()).then_some(source)
}

/// Every thread of the Codex account at `home`, read from its own state
/// database, newest first, in the shape `thread/list` gave.
///
/// A Codex app-server was started for this and kept open two minutes: about
/// 100 MB for one query, and a program the RAM chip had to explain. The
/// database already holds every field the listing uses, so it is opened
/// read-only instead (bw-xeeqg.19). The rows are the ones `thread/list` with
/// `useStateDbOnly` returned, measured against codex-cli 0.153.4 on the
/// owner's 751 threads: not archived, with a first message, and with a
/// rollout still on disk. A missing column is an error, not an empty list.
///
/// The listing is asked for every few seconds while a project is open. Read
/// afresh it cost the whole database, 80 MB on the user's account, since
/// each row carries its thread's first message twice; and, because the rows
/// were sorted by SQLite with those messages, 70 MB more written to a
/// temporary file and read back. So the rows are kept:
///
/// - while the database's files sit as they did, the answer costs two
///   questions to the file system;
/// - once they moved, which is all the time while a Codex chat runs, each
///   thread's change time is read from an index and only the rows that
///   changed are read again;
/// - every row is read again once a day, for a change that left a thread's
///   change time alone;
/// - and the rows are kept in a file beside the rollout answers, so a start
///   reads the changed rows too, not the database.
///
/// A kept row holds the title made from the thread's first message, not the
/// message: the three copies of it are 68 of the database's 80 MB.
pub fn state_threads(home: &Path) -> Result<Vec<Value>, String> {
    let database = newest_state_database(home)
        .ok_or_else(|| format!("no Codex state database in {}", home.display()))?;
    let stamp = state_stamp(&database);
    let kept = listed()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(load_listed)
        .get(&database)
        .cloned();
    let threads = match kept {
        Some(kept) if stamp.is_some() && Some(&kept.stamp) == stamp.as_ref() => kept.threads,
        kept => {
            let rows = read_state_rows(&database, kept.as_ref())?;
            let threads = Arc::new(listed_threads(&rows.rows));
            // Kept only if nothing was written while it was read.
            if let Some(stamp) = stamp.filter(|stamp| state_stamp(&database).as_ref() == Some(stamp)) {
                let mut listed = listed().lock().unwrap_or_else(|e| e.into_inner());
                let listed = listed.get_or_insert_with(HashMap::new);
                listed.insert(
                    database.clone(),
                    Listed { stamp, read_whole_at: rows.read_whole_at, rows: Arc::new(rows.rows), threads: threads.clone() },
                );
                if rows.changed {
                    saved_listed(listed);
                }
            }
            threads
        }
    };
    // A rollout deleted manually leaves its row behind; `thread/list` left
    // such a thread out, and there is nothing in it to open.
    Ok(threads
        .iter()
        .filter(|thread| thread["path"].as_str().is_some_and(|path| Path::new(path).exists()))
        .cloned()
        .collect())
}

/// Every state database read so far; None until the kept file was looked for.
fn listed() -> &'static Mutex<Option<HashMap<PathBuf, Listed>>> {
    static LISTED: Mutex<Option<HashMap<PathBuf, Listed>>> = Mutex::new(None);
    &LISTED
}

/// The file the rows are kept in, beside the rollout answers.
fn listed_store() -> Option<PathBuf> {
    Some(ANSWER_STORE.get()?.with_file_name("codex-threads.json"))
}

type KeptListed = Vec<(PathBuf, StateStamp, std::time::SystemTime, Vec<(i64, StateRow)>)>;

fn load_listed() -> HashMap<PathBuf, Listed> {
    listed_store().map(|store| load_listed_from(&store)).unwrap_or_default()
}

fn load_listed_from(store: &Path) -> HashMap<PathBuf, Listed> {
    fs::read(store)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<KeptListed>(&bytes).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|(database, stamp, read_whole_at, rows)| {
            let rows: HashMap<i64, StateRow> = rows.into_iter().collect();
            let threads = Arc::new(listed_threads(&rows));
            (database, Listed { stamp, read_whole_at, rows: Arc::new(rows), threads })
        })
        .collect()
}

/// Write the rows of every database still there. Written beside and renamed
/// over, so a reader never finds half a file.
fn save_listed(store: &Path, listed: &HashMap<PathBuf, Listed>) -> std::io::Result<()> {
    let kept: Vec<_> = listed
        .iter()
        .filter(|(database, _)| database.exists())
        .map(|(database, listed)| (database, listed.stamp, listed.read_whole_at, listed.rows.iter().collect::<Vec<_>>()))
        .collect();
    let beside = store.with_extension("json.part");
    fs::write(&beside, serde_json::to_vec(&kept)?)?;
    fs::rename(&beside, store)
}

/// How long changed rows wait to be written, so a running Codex chat, which
/// changes its row every few seconds, does not have the file written as often.
const LISTED_SAVED_EVERY: Duration = Duration::from_secs(300);

/// Write the rows if they were not written lately. Rows that changed since
/// are read again from the database by the next start, which costs little.
fn saved_listed(listed: &HashMap<PathBuf, Listed>) {
    static SAVED: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let Some(store) = listed_store() else {
        return;
    };
    let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    if saved.is_some_and(|at| at.elapsed() < LISTED_SAVED_EVERY) {
        return;
    }
    let written = save_listed(&store, listed);
    match written {
        Ok(()) => *saved = Some(std::time::Instant::now()),
        Err(error) => tracing::warn!(%error, "could not cache the Codex thread list"),
    }
}

/// One state database as last read.
#[derive(Clone)]
struct Listed {
    stamp: StateStamp,
    /// When every row was last read, changed or not.
    read_whole_at: std::time::SystemTime,
    /// Every row of `threads` by its rowid.
    rows: Arc<HashMap<i64, StateRow>>,
    /// The listing made from them.
    threads: Arc<Vec<Value>>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct StateRow {
    updated: Option<i64>,
    archived: bool,
    id: Option<String>,
    /// The thread as listed; `None` for one with no first message yet.
    thread: Option<Value>,
}

struct StateRows {
    rows: HashMap<i64, StateRow>,
    read_whole_at: std::time::SystemTime,
    /// Whether any row differs from the kept ones.
    changed: bool,
}

/// How long changed rows alone are read before every row is read again.
const READ_WHOLE_EVERY: Duration = Duration::from_secs(24 * 3600);

const STATE_ROW_SQL: &str = "SELECT rowid, id, rollout_path, cwd, name, title, preview, first_user_message, \
     updated_at, git_branch, source, thread_source, archived FROM threads";

/// The listing: threads not archived and with a first message, newest first,
/// as `ORDER BY updated_at DESC, id DESC` gave them.
fn listed_threads(rows: &HashMap<i64, StateRow>) -> Vec<Value> {
    let mut listed: Vec<&StateRow> = rows.values().filter(|row| !row.archived && row.thread.is_some()).collect();
    listed.sort_by(|a, b| (b.updated, &b.id).cmp(&(a.updated, &a.id)));
    listed.into_iter().filter_map(|row| row.thread.clone()).collect()
}

fn state_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(i64, StateRow)> {
    let text = |index: usize| row.get::<_, Option<String>>(index);
    let (id, path, cwd) = (text(1)?, text(2)?, text(3)?);
    let (name, title, preview, first) = (text(4)?, text(5)?, text(6)?, text(7)?);
    let (updated, branch) = (row.get::<_, Option<i64>>(8)?, text(9)?);
    let (source, handed) = (text(10)?, text(11)?);
    let archived = row.get::<_, Option<i64>>(12)?.unwrap_or(0) != 0;
    // A thread renamed in Codex keeps the new name in `title` and
    // leaves `name` empty; an unnamed one's title is its first
    // message.
    let name = name.filter(|name| !name.is_empty()).or_else(|| {
        title.filter(|title| {
            !title.is_empty() && Some(title) != preview.as_ref() && Some(title) != first.as_ref()
        })
    });
    let thread = preview.as_deref().is_some_and(|preview| !preview.is_empty()).then(|| {
        json!({
            "id": id, "path": path, "cwd": cwd, "name": name,
            "title": preview.as_deref().and_then(crate::workbench::metadata::conversation_title),
            "updatedAt": updated, "gitInfo": {"branch": branch},
            "source": listed_source(source.as_deref(), handed.as_deref()),
        })
    });
    Ok((row.get(0)?, StateRow { updated, archived, id, thread }))
}

/// The rows of `threads`: every one read when none is kept or the kept ones
/// are due, otherwise the kept ones with the changed rows read again.
fn read_state_rows(database: &Path, kept: Option<&Listed>) -> Result<StateRows, String> {
    let failed = |error: rusqlite::Error| format!("{}: {error}", database.display());
    let connection = rusqlite::Connection::open_with_flags(
        database,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(failed)?;
    connection.busy_timeout(Duration::from_secs(2)).map_err(failed)?;
    let due = |kept: &&Listed| kept.read_whole_at.elapsed().map_or(true, |since| since >= READ_WHOLE_EVERY);
    let Some(kept) = kept.filter(|kept| !due(kept)) else {
        // Put in order afterwards, not by SQLite: its sort carries every
        // column of every row, and one too large for memory goes to a file
        // on disk.
        let rows = connection
            .prepare(STATE_ROW_SQL)
            .map_err(failed)?
            .query_map([], state_row)
            .map_err(failed)?
            .collect::<Result<HashMap<_, _>, _>>()
            .map_err(failed)?;
        return Ok(StateRows { rows, read_whole_at: std::time::SystemTime::now(), changed: true });
    };
    // Both answered from an index alone, with no row of the table read.
    let now: Vec<(i64, Option<i64>)> = connection
        .prepare("SELECT rowid, updated_at FROM threads")
        .map_err(failed)?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(failed)?
        .collect::<Result<_, _>>()
        .map_err(failed)?;
    let archived: std::collections::HashSet<i64> = connection
        .prepare("SELECT rowid FROM threads WHERE archived > 0")
        .map_err(failed)?
        .query_map([], |row| row.get(0))
        .map_err(failed)?
        .collect::<Result<_, _>>()
        .map_err(failed)?;
    let mut one = connection.prepare(&format!("{STATE_ROW_SQL} WHERE rowid=?1")).map_err(failed)?;
    let mut rows = HashMap::with_capacity(now.len());
    let mut changed = now.len() != kept.rows.len();
    for (rowid, updated) in now {
        match kept.rows.get(&rowid) {
            Some(row) if row.updated == updated && row.archived == archived.contains(&rowid) => {
                rows.insert(rowid, row.clone());
            }
            _ => {
                use rusqlite::OptionalExtension;
                changed = true;
                if let Some((rowid, row)) = one.query_row([rowid], state_row).optional().map_err(failed)? {
                    rows.insert(rowid, row);
                }
            }
        }
    }
    Ok(StateRows { rows, read_whole_at: kept.read_whole_at, changed })
}

/// A state database as the file system describes it: the length and change
/// time of the file and of its write-ahead log, where Codex's newest writes
/// are until they are folded in.
type StateStamp = [Option<(u64, std::time::SystemTime)>; 2];

fn state_stamp(database: &Path) -> Option<StateStamp> {
    let seen = |path: &Path| {
        let meta = fs::metadata(path).ok()?;
        Some((meta.len(), meta.modified().ok()?))
    };
    let mut log = database.as_os_str().to_owned();
    log.push("-wal");
    Some([Some(seen(database)?), seen(Path::new(&log))])
}

/// The highest-numbered `state_N.sqlite`: Codex starts a new file when its
/// schema changes and leaves the old one behind.
fn newest_state_database(home: &Path) -> Option<PathBuf> {
    fs::read_dir(home)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let number = name
                .to_str()?
                .strip_prefix("state_")?
                .strip_suffix(".sqlite")?
                .parse::<u32>()
                .ok()?;
            Some((number, entry.path()))
        })
        .max_by_key(|(number, _)| *number)
        .map(|(_, path)| path)
}

/// `source` as `thread/list` gave it: the kind's name, or the object a
/// subagent's thread stores as JSON text. A `codex exec` run is stored as
/// `"exec"` whoever began it, with the kind it was handed in `thread_source`
/// (bw-s7cd); a subagent's kind there is the answer.
fn listed_source(source: Option<&str>, handed: Option<&str>) -> Value {
    let Some(source) = source else { return Value::Null };
    if source == "exec" {
        if let Some(handed) = handed.map(|kind| Value::String(kind.into())) {
            if by_a_subagent(&handed) {
                return handed;
            }
        }
    }
    if source.starts_with('{') {
        if let Ok(object) = serde_json::from_str::<Value>(source) {
            return object;
        }
    }
    Value::String(source.into())
}

pub async fn read_thread(
    transport: &CodexTransport,
    thread_id: &str,
) -> Result<Value, CodexTransportError> {
    let result = transport
        .call(
            "thread/read",
            json!({"threadId": thread_id, "includeTurns": true}),
            REQUEST_TIMEOUT,
        )
        .await?;
    Ok(result.get("thread").cloned().unwrap_or(Value::Null))
}

pub async fn thread_usage(
    transport: &CodexTransport,
    thread_id: &str,
) -> Result<Option<(i64, i64, i64)>, CodexTransportError> {
    let result = transport
        .call(
            "account/usage/read",
            json!({"threadId": thread_id}),
            REQUEST_TIMEOUT,
        )
        .await?;
    let Some(usage) = result.get("threadUsage").filter(|usage| !usage.is_null()) else {
        return Ok(None);
    };
    let (mut input, mut output, mut total) = (0, 0, 0);
    for group in usage["groups"].as_array().into_iter().flatten() {
        let group_input = group["inputTokens"].as_i64().unwrap_or_default();
        let group_output = group["outputTokens"].as_i64().unwrap_or_default();
        input += group_input;
        output += group_output;
        total += group["totalTokens"]
            .as_i64()
            .unwrap_or(group_input + group_output);
    }
    Ok(Some((input, output, total)))
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThreadSettings {
    pub model: String,
    pub permission_mode: String,
    pub collaboration_mode: Option<String>,
}

impl Default for ThreadSettings {
    fn default() -> Self {
        Self {
            model: "default".into(),
            permission_mode: "on-request".into(),
            collaboration_mode: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RolloutUsage {
    pub input: i64,
    pub output: i64,
    pub total: i64,
    pub context_used: i64,
    pub context_window: i64,
}

fn tail(path: &Path, limit: u64) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let length = size.min(limit);
    file.seek(SeekFrom::Start(size - length)).ok()?;
    let mut bytes = Vec::with_capacity(length as usize);
    file.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn thread_settings(path: Option<&Path>) -> ThreadSettings {
    let fallback = ThreadSettings::default();
    let Some(text) = path.and_then(|path| tail(path, 8 * 1024 * 1024)) else {
        return fallback;
    };
    for line in text.lines().rev() {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let payload = row.get("payload").unwrap_or(&row);
        let settings = if row["type"] == "turn_context" || payload["type"] == "turn_context" {
            Some(payload)
        } else if row["type"] == "event_msg" && payload["type"] == "thread_settings_applied" {
            payload.get("thread_settings")
        } else {
            None
        };
        let Some(settings) = settings else { continue };
        let permission = settings["approval_policy"]
            .as_str()
            .filter(|mode| MODES.contains(mode))
            .unwrap_or(&fallback.permission_mode);
        return ThreadSettings {
            model: settings["model"]
                .as_str()
                .filter(|model| !model.is_empty())
                .unwrap_or(&fallback.model)
                .to_string(),
            permission_mode: permission.to_string(),
            collaboration_mode: settings["collaboration_mode"]["mode"]
                .as_str()
                .map(str::to_string),
        };
    }
    fallback
}

pub fn rollout_usage(path: Option<&Path>) -> Option<RolloutUsage> {
    let text = path.and_then(|path| tail(path, 512 * 1024))?;
    for line in text.lines().rev() {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let payload = row.get("payload").unwrap_or(&row);
        let total = payload
            .get("info")
            .and_then(|info| info.get("total_token_usage"));
        if payload["type"] != "token_count" || total.is_none() {
            continue;
        }
        let total = total.unwrap();
        let last = &payload["info"]["last_token_usage"];
        return Some(RolloutUsage {
            input: total["input_tokens"].as_i64().unwrap_or_default(),
            output: total["output_tokens"].as_i64().unwrap_or_default(),
            total: total["total_tokens"].as_i64().unwrap_or_default(),
            context_used: last["total_tokens"].as_i64().unwrap_or_default(),
            context_window: payload["info"]["model_context_window"]
                .as_i64()
                .unwrap_or_default(),
        });
    }
    None
}

#[derive(Clone, Debug, PartialEq)]
pub struct EffortMenu {
    pub efforts: Vec<Value>,
    pub default_effort: Option<String>,
}

fn effort_words(value: &str) -> String {
    let mut chars = value.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
}

pub fn effort_menu(models: &[Value], active_model: Option<&str>) -> EffortMenu {
    let selected = models
        .iter()
        .find(|model| model["model"].as_str() == active_model)
        .or_else(|| models.iter().find(|model| model["isDefault"] == true))
        .or_else(|| models.first());
    let offered = selected
        .and_then(|model| model["supportedReasoningEfforts"].as_array())
        .cloned()
        .unwrap_or_default();
    let efforts: Vec<Value> = offered
        .into_iter()
        .filter_map(|choice| {
            let value = choice["reasoningEffort"]
                .as_str()
                .or_else(|| choice["effort"].as_str())?;
            if value.is_empty() {
                return None;
            }
            let mut row = json!({"value": value, "displayName": effort_words(value)});
            if let Some(description) = choice.get("description") {
                row["description"] = description.clone();
            }
            Some(row)
        })
        .collect();
    let stated = selected.and_then(|model| {
        model["defaultReasoningEffort"]
            .as_str()
            .or_else(|| model["defaultEffort"].as_str())
    });
    let default_effort = stated
        .filter(|stated| efforts.iter().any(|effort| effort["value"] == *stated))
        .map(str::to_string)
        .or_else(|| {
            efforts
                .first()
                .and_then(|effort| effort["value"].as_str())
                .map(str::to_string)
        });
    EffortMenu {
        efforts,
        default_effort,
    }
}

pub async fn menu(
    transport: &CodexTransport,
    cwd: &Path,
    active_model: Option<&str>,
    profile: Option<&str>,
) -> Value {
    // Each list is optional across app-server generations. One old method
    // must not erase the capabilities the other two reported.
    let (model_result, skill_result, collaboration_result) = tokio::join!(
        transport.call(
            "model/list",
            json!({"includeHidden":false}),
            REQUEST_TIMEOUT,
        ),
        transport.call(
            "skills/list",
            json!({"cwds":[cwd],"forceReload":false}),
            REQUEST_TIMEOUT,
        ),
        transport.call("collaborationMode/list", json!({}), REQUEST_TIMEOUT),
    );
    let models = model_result
        .ok()
        .and_then(|result| result["data"].as_array().cloned())
        .unwrap_or_default();
    let skill_entries = skill_result
        .ok()
        .and_then(|result| result["data"].as_array().cloned())
        .unwrap_or_default();
    let presets = collaboration_result
        .ok()
        .and_then(|result| result["data"].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|preset| preset["mode"].is_string())
        .collect::<Vec<_>>();
    let skills = skill_entries
        .iter()
        .flat_map(|entry| entry["skills"].as_array().into_iter().flatten())
        .filter(|skill| skill["enabled"] != false)
        .cloned()
        .collect::<Vec<_>>();
    let efforts = effort_menu(&models, active_model);
    let native = [
        ("compact","Compact this conversation now",Value::Null),
        ("review","Review uncommitted changes, or follow the supplied instructions",json!("[instructions]")),
        ("status","Show this Codex thread and its background commands",Value::Null),
        ("usage","Show Codex account usage limit and reset times",Value::Null),
        ("model","Show or change the model",json!("[model]")),
        ("permissions","Show or change the permission mode",json!("[mode]")),
    ].into_iter().map(|(name,description,hint)|json!({"name":name,"description":description,"argumentHint":hint,"kind":"command","execution":"native"}));
    let commands = native.chain(skills.iter().map(|skill| json!({
            "name":skill["name"],
            "description":skill.get("description").or_else(||skill.get("shortDescription")).cloned().unwrap_or_else(||json!("")),
            "kind":"skill", "execution":"skill"
        }))).collect::<Vec<_>>();
    json!({
        "commands": commands,
        "skills": skills.iter().map(|skill|skill["name"].clone()).collect::<Vec<_>>(),
        "skillPaths": Value::Object(skills.iter().filter_map(|skill|Some((skill["name"].as_str()?.to_string(),skill["path"].clone()))).collect()),
        "models": std::iter::once(json!({"value":"default","displayName":"Default","description":"Use the Codex default model"}))
            .chain(models.iter().map(|model|json!({"value":model["model"],"displayName":model["displayName"],"description":model["description"]}))).collect::<Vec<_>>(),
        "efforts": efforts.efforts,
        "defaultEffort": efforts.default_effort,
        "permissionModes": MODES,
        "collaborationModes": presets.iter().map(|preset|json!({"value":preset["mode"],"displayName":preset.get("name").cloned().unwrap_or_else(||preset["mode"].clone())})).collect::<Vec<_>>(),
        "collaborationPresets": presets,
        "agentControls": ["stop","say"],
        "agentDefinitions": agent_definitions(cwd, profile)
    })
}

pub(crate) fn agent_definitions(cwd: &Path, profile: Option<&str>) -> Vec<Value> {
    let personal = crate::workbench::profiles::system_dir("codex")
        .map(|system| crate::workbench::profiles::chat_dir("codex", profile, &system))
        .map(|home| home.join("agents"));
    let mut found = std::collections::BTreeMap::new();
    for (directory, source) in personal
        .into_iter()
        .map(|path| (path, "user"))
        .chain(std::iter::once((cwd.join(".codex/agents"), "project")))
    {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
                continue;
            }
            let Some(name) = path
                .file_stem()
                .and_then(|name| name.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            let text = fs::read_to_string(path).unwrap_or_default();
            let description = text
                .lines()
                .find_map(|line| {
                    let value = line
                        .trim()
                        .strip_prefix("description")?
                        .trim_start()
                        .strip_prefix('=')?
                        .trim();
                    value
                        .strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                        .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                        .map(str::to_string)
                })
                .unwrap_or_default();
            found.insert(
                name.clone(),
                json!({"name":name,"description":description,"source":source}),
            );
        }
    }
    found.into_values().collect()
}

#[cfg(test)]
mod tests {
    /// The chat list reads each account's state database itself, and lists
    /// what `thread/list` listed: not archived, begun, rollout on disk; newest
    /// first; the name a thread was given; who began it (bw-xeeqg.19).
    #[test]
    fn codex_threads_are_read_from_the_newest_state_database() {
        let home = tempfile::tempdir().unwrap();
        let rollout = |id: &str| {
            let path = home.path().join(format!("{id}.jsonl"));
            std::fs::write(&path, "{}\n").unwrap();
            path.display().to_string()
        };
        // An older schema's file is left behind by Codex and never read.
        std::fs::write(home.path().join("state_4.sqlite"), "not a database").unwrap();
        let database = rusqlite::Connection::open(home.path().join("state_5.sqlite")).unwrap();
        database
            .execute_batch(
                "CREATE TABLE threads (id TEXT PRIMARY KEY, rollout_path TEXT NOT NULL, \
                 updated_at INTEGER NOT NULL, source TEXT NOT NULL, cwd TEXT NOT NULL, \
                 title TEXT NOT NULL, archived INTEGER NOT NULL DEFAULT 0, git_branch TEXT, \
                 first_user_message TEXT NOT NULL DEFAULT '', thread_source TEXT, \
                 preview TEXT NOT NULL DEFAULT '', name TEXT);",
            )
            .unwrap();
        let add = |id: &str, path: &str, at: i64, source: &str, handed: Option<&str>, title: &str,
                   archived: i64, preview: &str, name: Option<&str>| {
            database
                .execute(
                    "INSERT INTO threads VALUES (?1, ?2, ?3, ?4, '/project', ?5, ?6, 'main', ?7, ?8, ?7, ?9)",
                    rusqlite::params![id, path, at, source, title, archived, preview, handed, name],
                )
                .unwrap();
        };
        add("person", &rollout("person"), 30, "vscode", None, "Fix the hook", 0, "the hook fails", None);
        add("named", &rollout("named"), 20, "cli", Some("user"), "ask", 0, "ask", Some("Kept name"));
        add("review", &rollout("review"), 40, "exec", Some("subAgentReview"), "review", 0, "review", None);
        add("guardian", &rollout("guardian"), 10, r#"{"subagent":{"other":"guardian"}}"#, Some("subagent"), "g", 0, "g", None);
        add("archived", &rollout("archived"), 50, "cli", None, "old", 1, "old", None);
        add("unbegun", &rollout("unbegun"), 60, "cli", None, "", 0, "", None);
        add("deleted", &home.path().join("deleted.jsonl").display().to_string(), 70, "cli", None, "d", 0, "d", None);
        drop(database);

        let threads = super::state_threads(home.path()).unwrap();
        let ids: Vec<&str> = threads.iter().map(|thread| thread["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["review", "person", "named", "guardian"]);
        let by_id = |id: &str| threads.iter().find(|thread| thread["id"] == id).unwrap();
        assert_eq!(by_id("person")["name"], "Fix the hook");
        assert_eq!(by_id("named")["name"], "Kept name");
        assert!(by_id("guardian")["name"].is_null());
        assert_eq!(by_id("person")["cwd"], "/project");
        assert_eq!(by_id("person")["gitInfo"]["branch"], "main");
        assert_eq!(by_id("person")["updatedAt"], 30);
        let begun: Vec<&str> = ids.iter().map(|id| super::begun_by(by_id(id))).collect();
        assert_eq!(begun, ["agent", "person", "person", "agent"]);

        // The listing follows the database: a thread that spoke moves up, a
        // new one appears, an archived or deleted one leaves.
        let database = rusqlite::Connection::open(home.path().join("state_5.sqlite")).unwrap();
        database.execute("UPDATE threads SET updated_at=80, name='Renamed' WHERE id='guardian'", []).unwrap();
        database.execute("UPDATE threads SET archived=1 WHERE id='review'", []).unwrap();
        database.execute("DELETE FROM threads WHERE id='named'", []).unwrap();
        database.execute("UPDATE threads SET updated_at=61, preview='begun', title='begun' WHERE id='unbegun'", []).unwrap();
        database
            .execute(
                "INSERT INTO threads VALUES ('new', ?1, 90, 'cli', '/project', 'n', 0, 'main', 'n', NULL, 'n', NULL)",
                [rollout("new")],
            )
            .unwrap();
        drop(database);
        let threads = super::state_threads(home.path()).unwrap();
        let ids: Vec<&str> = threads.iter().map(|thread| thread["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["new", "guardian", "unbegun", "person"]);
        assert_eq!(threads[1]["name"], "Renamed");
    }

    /// Once the rows are kept, a database that moved is asked for its
    /// changed rows alone: a row that did not change is not read again.
    #[test]
    fn only_the_codex_threads_that_changed_are_read_again() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("state_5.sqlite");
        let database = rusqlite::Connection::open(&path).unwrap();
        database
            .execute_batch(
                "CREATE TABLE threads (id TEXT PRIMARY KEY, rollout_path TEXT NOT NULL, \
                 updated_at INTEGER NOT NULL, source TEXT NOT NULL, cwd TEXT NOT NULL, \
                 title TEXT NOT NULL, archived INTEGER NOT NULL DEFAULT 0, git_branch TEXT, \
                 first_user_message TEXT NOT NULL DEFAULT '', thread_source TEXT, \
                 preview TEXT NOT NULL DEFAULT '', name TEXT);
                 CREATE INDEX idx_threads_updated_at ON threads(updated_at DESC, id DESC);
                 CREATE INDEX idx_threads_archived ON threads(archived);
                 INSERT INTO threads VALUES ('one', '/r/one', 10, 'cli', '/project', 'one', 0, 'main', 'one', NULL, 'one', NULL);
                 INSERT INTO threads VALUES ('two', '/r/two', 20, 'cli', '/project', 'two', 0, 'main', 'two', NULL, 'two', NULL);",
            )
            .unwrap();
        let whole = super::read_state_rows(&path, None).unwrap();
        let kept = super::Listed {
            stamp: super::state_stamp(&path).unwrap(),
            read_whole_at: whole.read_whole_at,
            rows: std::sync::Arc::new(whole.rows),
            threads: Default::default(),
        };
        // A change that leaves the change time alone is what a read of the
        // changed rows does not see, and what shows it read no other row.
        database.execute("UPDATE threads SET cwd='/moved' WHERE id='one'", []).unwrap();
        database.execute("UPDATE threads SET cwd='/moved', updated_at=30 WHERE id='two'", []).unwrap();
        let rows = super::read_state_rows(&path, Some(&kept)).unwrap().rows;
        let cwd = |id: &str| {
            rows.values().find(|row| row.id.as_deref() == Some(id)).unwrap().thread.as_ref().unwrap()["cwd"].clone()
        };
        assert_eq!(cwd("one"), "/project", "a row that did not change was read again");
        assert_eq!(cwd("two"), "/moved");

        // The kept rows outlive a restart, and a start reads only what
        // changed since: the row moved above is still the kept one.
        let store = home.path().join("codex-threads.json");
        let listed = std::collections::HashMap::from([(path.clone(), kept.clone())]);
        super::save_listed(&store, &listed).unwrap();
        let loaded = super::load_listed_from(&store).remove(&path).unwrap();
        assert_eq!(loaded.stamp, kept.stamp);
        assert_eq!(loaded.threads.len(), 2);
        let after_a_start = super::read_state_rows(&path, Some(&loaded)).unwrap();
        assert!(after_a_start.changed);
        assert!(after_a_start.rows.values().any(|row| row.thread.as_ref().unwrap()["cwd"] == "/project"));
        std::fs::write(&store, "not json").unwrap();
        assert!(super::load_listed_from(&store).is_empty());

        let due = super::Listed { read_whole_at: kept.read_whole_at - super::READ_WHOLE_EVERY, ..kept };
        let rows = super::read_state_rows(&path, Some(&due)).unwrap().rows;
        assert!(
            rows.values().all(|row| row.thread.as_ref().unwrap()["cwd"] == "/moved"),
            "every row is read again once in a while"
        );
    }

    /// A database without the columns the listing needs is an error, so the
    /// account is left out rather than listed wrong.
    #[test]
    fn a_codex_state_database_without_the_columns_is_an_error() {
        let home = tempfile::tempdir().unwrap();
        assert!(super::state_threads(home.path()).is_err());
        rusqlite::Connection::open(home.path().join("state_5.sqlite"))
            .unwrap()
            .execute_batch("CREATE TABLE threads (id TEXT PRIMARY KEY);")
            .unwrap();
        assert!(super::state_threads(home.path()).is_err());
    }

    /// What the last run learned about each rollout is known after a
    /// restart, and a rollout that has been removed is not kept (bw-sppo.2).
    #[test]
    fn rollout_answers_outlive_a_restart() {
        use super::{load_answers, save_answers, Answered, Asked};
        let directory = tempfile::tempdir().unwrap();
        let rollout = directory.path().join("rollout.jsonl");
        std::fs::write(&rollout, "{}\n").unwrap();
        let gone = directory.path().join("gone.jsonl");
        let answered = Answered {
            len: 3,
            whole: 3,
            modified: Some(std::time::SystemTime::UNIX_EPOCH),
            answer: Some(serde_json::json!("2026-01-01T00:00:00Z")),
        };
        let known = std::collections::HashMap::from([
            ((rollout.clone(), Asked::Spoke), answered.clone()),
            ((gone, Asked::Spoke), answered),
        ]);
        let store = directory.path().join("answers.json");
        save_answers(&store, &known).unwrap();
        let loaded = load_answers(&store);
        assert_eq!(loaded.len(), 1);
        let kept = &loaded[&(rollout, Asked::Spoke)];
        assert_eq!(kept.whole, 3);
        assert_eq!(kept.answer, Some(serde_json::json!("2026-01-01T00:00:00Z")));

        std::fs::write(&store, "not json").unwrap();
        assert!(load_answers(&store).is_empty());
    }

    /// An unchanged rollout answers without being opened, and one that grew is
    /// read only for what it added (bw-69sa.1).
    #[test]
    fn a_rollout_is_read_again_only_for_what_it_added() {
        use super::{last_happened_at, last_spoke_at};
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("rollout.jsonl");
        let spoke = |at: &str| {
            format!("{{\"timestamp\":\"{at}\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"user_message\"}}}}\n")
        };
        let worked = |at: &str| {
            format!("{{\"timestamp\":\"{at}\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"agent_message\"}}}}\n")
        };
        std::fs::write(&path, spoke("2026-01-01T00:00:00Z") + &worked("2026-01-01T00:00:05Z")).unwrap();
        assert_eq!(last_spoke_at(&path).as_deref(), Some("2026-01-01T00:00:00Z"));

        // Unreadable, yet unchanged: the answer stands without a read.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(last_spoke_at(&path).as_deref(), Some("2026-01-01T00:00:00Z"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

        // What was already read is not read again: the old row is changed in
        // place, the file grows by a row that is not a person's, and the
        // answer is still the one the old row gave.
        let old = std::fs::read_to_string(&path).unwrap();
        let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.write_all(old.replacen("2026-01-01T00:00:00Z", "2026-02-02T00:00:00Z", 1).as_bytes()).unwrap();
        file.write_all(worked("2026-01-01T00:00:09Z").as_bytes()).unwrap();
        drop(file);
        assert_eq!(last_spoke_at(&path).as_deref(), Some("2026-01-01T00:00:00Z"));
        assert_eq!(last_happened_at(&path).as_deref(), Some("2026-01-01T00:00:09Z"));

        // A later person's row in the growth is the new answer.
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(spoke("2026-01-01T00:00:12Z").as_bytes()).unwrap();
        drop(file);
        assert_eq!(last_spoke_at(&path).as_deref(), Some("2026-01-01T00:00:12Z"));

        // A row caught half-written is read again whole once it is finished.
        let row = spoke("2026-01-01T00:00:20Z");
        let (head, rest) = row.split_at(row.len() / 2);
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(head.as_bytes()).unwrap();
        drop(file);
        assert_eq!(
            last_spoke_at(&path).as_deref(),
            Some("2026-01-01T00:00:12Z")
        );
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(rest.as_bytes()).unwrap();
        drop(file);
        assert_eq!(
            last_spoke_at(&path).as_deref(),
            Some("2026-01-01T00:00:20Z")
        );

        // A rewrite that shrinks the file is read whole again.
        std::fs::write(&path, spoke("2026-03-03T00:00:00Z")).unwrap();
        assert_eq!(last_spoke_at(&path).as_deref(), Some("2026-03-03T00:00:00Z"));
    }

    /**
     * A thread is the agents' own when its rollout says a subagent began it.
     *
     * The guardian's review threads carry `{"subagent":{"other":"guardian"}}`
     * and a person's terminal thread carries `"cli"`; the index says the same
     * on the thread when it has the field, and a thread with neither is not
     * placed on a guess (bw-p61.17).
     */
    #[test]
    fn a_thread_a_subagent_began_is_the_agents_own() {
        use super::begun_by;
        use serde_json::json;
        let directory = tempfile::tempdir().unwrap();
        let guardian = directory.path().join("guardian.jsonl");
        std::fs::write(
            &guardian,
            "{\"timestamp\":\"t\",\"type\":\"session_meta\",\"payload\":{\"id\":\"g\",\"source\":{\"subagent\":{\"other\":\"guardian\"}}}}\n{\"type\":\"event_msg\"}\n",
        )
        .unwrap();
        let terminal = directory.path().join("terminal.jsonl");
        std::fs::write(
            &terminal,
            "{\"timestamp\":\"t\",\"type\":\"session_meta\",\"payload\":{\"id\":\"c\",\"source\":\"cli\"}}\n",
        )
        .unwrap();
        assert_eq!(begun_by(&json!({"path": guardian})), "agent");
        assert_eq!(begun_by(&json!({"path": terminal})), "person");
        assert_eq!(begun_by(&json!({"path": terminal, "source": "subAgentReview"})), "agent");
        assert_eq!(begun_by(&json!({"source": "vscode"})), "person");
        assert_eq!(begun_by(&json!({"path": directory.path().join("missing.jsonl")})), "unknown");
    }

    /*
     * A review worker the app spawns runs `codex exec`, and the CLI files its
     * kind under `thread_source`, keeping `source` at `"exec"` — measured
     * against codex-cli 0.153.4 on 2026-09-20, where
     * `codex exec --thread-source subAgentReview` wrote
     * `"source":"exec","thread_source":"subAgentReview"`. Reading `source`
     * alone made every external review the user's own chat and drew eight of
     * them in the sidebar with the switch off (bw-s7cd).
     */
    #[test]
    fn a_review_worker_naming_its_thread_a_subagents_is_the_agents_own() {
        use super::begun_by;
        use serde_json::json;
        let directory = tempfile::tempdir().unwrap();
        let worker = directory.path().join("worker.jsonl");
        std::fs::write(
            &worker,
            "{\"timestamp\":\"t\",\"type\":\"session_meta\",\"payload\":{\"id\":\"w\",\"source\":\"exec\",\"thread_source\":\"subAgentReview\",\"originator\":\"codex_exec\"}}\n",
        )
        .unwrap();
        let by_hand = directory.path().join("by-hand.jsonl");
        std::fs::write(
            &by_hand,
            "{\"timestamp\":\"t\",\"type\":\"session_meta\",\"payload\":{\"id\":\"h\",\"source\":\"exec\",\"thread_source\":\"user\",\"originator\":\"codex_exec\"}}\n",
        )
        .unwrap();
        assert_eq!(begun_by(&json!({"path": worker})), "agent");
        // A run whose kind is "user" is a script's as often as not — 4,733
        // image-generation runs carried exactly this — so it is the agents'
        // own too (bw-6usxb).
        assert_eq!(begun_by(&json!({"path": by_hand})), "agent");
        assert_eq!(begun_by(&json!({"path": worker, "source": "exec"})), "agent");
        assert_eq!(begun_by(&json!({"path": by_hand, "source": "exec"})), "agent");
        assert_eq!(begun_by(&json!({"source": "exec"})), "agent");
        // An interactive thread is still the user's.
        assert_eq!(begun_by(&json!({"source": "cli"})), "person");
    }

    use super::*;
    use std::io::Write;

    #[test]
    fn native_codex_history_finds_the_human_clock_before_a_large_final_turn() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        writeln!(
            file,
            "{}",
            json!({"type":"response_item","timestamp":"2026-08-30T22:05:00Z","payload":{"type":"message","id":"user-1","role":"user","content":[{"type":"input_text","text":"Resume"}]}})
        )
        .unwrap();
        for index in 0..700 {
            writeln!(
                file,
                "{}",
                json!({"type":"response_item","payload":{"type":"function_call_output","output":"x".repeat(2048),"index":index}})
            )
            .unwrap();
        }
        writeln!(
            file,
            "{}",
            json!({"type":"response_item","timestamp":"2026-09-01T00:00:00Z","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<codex_internal_context source=\"goal\">Continue automatically</codex_internal_context>"}]}})
        )
        .unwrap();

        assert_eq!(
            last_spoke_at(file.path()).as_deref(),
            Some("2026-08-30T22:05:00Z")
        );
    }

    #[test]
    fn native_codex_history_reads_latest_settings_and_usage_from_the_rollout_tail() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        writeln!(
            file,
            "{}",
            json!({"type":"turn_context","payload":{"model":"old","approval_policy":"never"}})
        )
        .unwrap();
        writeln!(file, "not json").unwrap();
        writeln!(file, "{}", json!({"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":10,"output_tokens":20,"total_tokens":30},"last_token_usage":{"total_tokens":7},"model_context_window":200000}}})).unwrap();
        writeln!(file, "{}", json!({"type":"turn_context","payload":{"model":"gpt-5.4","approval_policy":"on-request","collaboration_mode":{"mode":"plan"}}})).unwrap();
        let settings = thread_settings(Some(file.path()));
        assert_eq!(settings.model, "gpt-5.4");
        assert_eq!(settings.permission_mode, "on-request");
        assert_eq!(settings.collaboration_mode.as_deref(), Some("plan"));
        assert_eq!(
            rollout_usage(Some(file.path())).unwrap(),
            RolloutUsage {
                input: 10,
                output: 20,
                total: 30,
                context_used: 7,
                context_window: 200000
            }
        );
    }

    #[test]
    fn native_codex_history_builds_effort_contracts() {
        let menu = effort_menu(
            &[
                json!({"model":"gpt-5","isDefault":true,"supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high","description":"More"}],"defaultReasoningEffort":"high"}),
            ],
            Some("gpt-5"),
        );
        assert_eq!(menu.default_effort.as_deref(), Some("high"));
        assert_eq!(
            menu.efforts[1],
            json!({"value":"high","displayName":"High","description":"More"})
        );
    }
}

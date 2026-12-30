//! Backward-compatible storage for chat sessions and their event log.
//!
//! This deliberately opens the same `workbench.db` schema as the existing
//! Node server. Moving the writer into Axum must not make an existing conversation
//! disappear or require an export/import step.

use crate::provider_cli::lines::COMPACTED;
use crate::workbench::projection::fold_from;
use crate::workbench::protocol::{Event, EventKind};
use crate::workbench::records;
use rusqlite::types::Value as SqlValue;
use rusqlite::{
    params, params_from_iter, Connection, OptionalExtension, Row, Transaction, TransactionBehavior,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

mod convert;
#[cfg(test)]
pub(crate) use convert::write_old_log;
pub(crate) mod legacy_names;
mod maintenance;
pub use maintenance::{archive_file, archived_chats, archived_session, drop_archive, trim_saves, ArchivedChat, TRIM_OVER};

/// Which fold built the rows a chat is read back from.
///
/// The projection is a disposable cache of a fold this build performs, so a
/// build that folds differently cannot trust rows an older one left: they are
/// not stale, they are wrong, and no amount of catching up on new events
/// repairs them. Raising this number is how a fold change says so -- each chat
/// once kept its rows again from the event log; there is no log now, so a fold
/// change must carry the rows it changes forward itself.
///
/// 1: an image a call answered with is kept on the call's row (bw-343e.1).
/// 2: a call's row keeps when it began and ended (bw-iavgo.1).
/// 3: a call's row keeps the widgets the presenter printed (bw-yh4nu).
const TRANSCRIPT_FOLD_VERSION: i64 = 3;

/// `events` with each run of streamed pieces of one message made one piece.
///
/// A piece adds its text to the message, and the first of a thinking run
/// makes the row from its own fields, so the run folds to what its pieces
/// fold to one by one; the joined piece carries the last one's seq.
fn joined_pieces(events: &[Event]) -> Vec<Event> {
    let mut joined: Vec<Event> = Vec::with_capacity(events.len());
    for event in events {
        let piece = matches!(event.kind, EventKind::TextDelta | EventKind::ThinkingDelta);
        if let Some(last) = joined.last_mut().filter(|last| {
            piece && last.kind == event.kind && last.fields.get("messageId") == event.fields.get("messageId")
        }) {
            let text = event.fields.get("text").and_then(Value::as_str).unwrap_or_default();
            let mut sum = last.fields.get("text").and_then(Value::as_str).unwrap_or_default().to_string();
            sum.push_str(text);
            last.fields.insert("text".into(), json!(sum));
            if let Some(seq) = event.fields.get("seq") {
                last.fields.insert("seq".into(), seq.clone());
            }
            continue;
        }
        joined.push(event.clone());
    }
    joined
}

/// The kinds a chat's view keeps only the newest of.
const VIEW_STATUS_TYPES: &[&str] = &[
    "session.started", "session.state", "session.menu", "todo",
    "cost", "context", "error", "thinking.progress",
];

/// The slots of a chat's view that `event` sets (`view_event`).
///
/// A status event sets one, its kind. A pin sets each setting it carries,
/// by the rule both folds read it with (`projection.rs` and `fold.ts`). Where
/// the two read a field differently, each reading has its own slot, so the
/// newest pin under either reading is kept: the browser's fold takes a
/// missing mode or model as a value and ignores `clearModel`, the server's
/// does the opposite. Folding the kept events in seq order then ends on what
/// folding every one does.
fn view_slots(event: &Event) -> Vec<String> {
    let kind = serde_json::to_value(event.kind).ok();
    let Some(kind) = kind.as_ref().and_then(Value::as_str) else {
        return Vec::new();
    };
    if VIEW_STATUS_TYPES.contains(&kind) {
        let mut slots = vec![kind.to_string()];
        let field = |name: &str| event.fields.get(name);
        // A session started here, not only read: the chat was driven here.
        if kind == "session.started" && field("readOnly").and_then(Value::as_i64).or_else(|| field("readOnly").and_then(Value::as_bool).map(i64::from)) != Some(1) {
            slots.push("session.started:driven".into());
        }
        // The spend a chat shows is its newest count of tokens, whatever
        // other cost came after.
        if kind == "cost" && field("cost").and_then(|cost| cost.get("kind")).and_then(Value::as_str) == Some("tokens") {
            slots.push("cost:tokens".into());
        }
        return slots;
    }
    if kind != "session.pinned" {
        return Vec::new();
    }
    let field = |name: &str| event.fields.get(name);
    let mut slots = Vec::new();
    if serde_json::to_value(event).ok().as_ref().and_then(explicit_title_from_event).is_some() {
        slots.push("pin:title".into());
    }
    for name in ["permissionMode", "model", "effort", "collaborationMode"] {
        match field(name) {
            Some(sent) if !sent.is_null() => slots.push(format!("pin:{name}")),
            None if matches!(name, "permissionMode" | "model") => slots.push(format!("pin:{name}:missing")),
            _ => {}
        }
    }
    if field("clearModel").and_then(Value::as_bool) == Some(true) {
        slots.push("pin:model:cleared".into());
    }
    if field("autoApprove").is_some_and(Value::is_boolean) {
        slots.push("pin:autoApprove".into());
    }
    if field("workers").is_some() {
        slots.push("pin:workers".into());
    }
    for option in field("configOptions").and_then(Value::as_array).into_iter().flatten() {
        slots.push(format!("pin:config:{}", option["id"]));
    }
    slots
}

/// Where a kept catalogue records the CLI build that told it.
pub(crate) const CATALOGUE_BUILD: &str = "cliBuild";

/// The parts of a provider's menu that describe the provider rather than one
/// chat: its commands, skills and agents stay with the chat that announced
/// them (bw-y5dc.1).
pub const PROVIDER_CATALOGUE_FIELDS: &[&str] = &[
    "models",
    "efforts",
    "permissionModes",
    "collaborationModes",
    "providers",
    "configOptions",
];

/// The provider's own `/` commands in a menu, without Atelier's.
///
/// They are kept beside the catalogue so a stopped chat can list them when they
/// types a slash; they are shown, never used to accept a command, which only
/// the chat's own woken session does. Atelier's rows are left out because they
/// are read afresh from the library, which may have changed since (bw-zldt.2).
/// Where a provider catalogue keeps each folder's `/` commands.
const COMMANDS_BY_FOLDER: &str = "commandsByFolder";

pub fn native_commands(menu: &Value) -> Vec<Value> {
    menu["commands"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["execution"] != "shared" && !c["name"].as_str().is_some_and(|name| name.starts_with("skill:")))
        .cloned()
        .collect()
}

const LEGACY_MIGRATIONS: &[&str] = &[
    r#"CREATE TABLE session (
         id TEXT PRIMARY KEY,
         provider TEXT NOT NULL,
         external_id TEXT,
         project_id TEXT NOT NULL,
         project_path TEXT NOT NULL,
         cwd TEXT NOT NULL,
         model TEXT,
         permission_mode TEXT NOT NULL,
         title TEXT,
         state TEXT NOT NULL,
         origin TEXT NOT NULL,
         created_at TEXT NOT NULL,
         last_active_at TEXT NOT NULL,
         ended_at TEXT
       );
       CREATE TABLE event (
         session_id TEXT NOT NULL,
         seq INTEGER NOT NULL,
         at TEXT NOT NULL,
         type TEXT NOT NULL,
         json TEXT NOT NULL,
         PRIMARY KEY (session_id, seq)
       );
       CREATE INDEX event_by_session ON event(session_id, seq);"#,
    r#"CREATE TABLE bead_link (
         session_id TEXT NOT NULL,
         bead_id TEXT NOT NULL,
         via TEXT NOT NULL,
         first_seen_at TEXT NOT NULL,
         PRIMARY KEY (session_id, bead_id)
       );"#,
    r#"CREATE TABLE message (
         session_id TEXT NOT NULL,
         message_id TEXT NOT NULL,
         role TEXT NOT NULL,
         text TEXT NOT NULL,
         at TEXT NOT NULL,
         PRIMARY KEY (session_id, message_id)
       );
       CREATE INDEX message_by_session ON message(session_id, at);
       CREATE TABLE turn (
         session_id TEXT NOT NULL,
         project_id TEXT NOT NULL,
         provider TEXT NOT NULL,
         day TEXT NOT NULL,
         at TEXT NOT NULL,
         usd REAL,
         input INTEGER,
         output INTEGER,
         total INTEGER,
         PRIMARY KEY (session_id, at)
       );
       CREATE INDEX turn_by_day ON turn(day, project_id);"#,
    "ALTER TABLE session ADD COLUMN imported_at TEXT;",
    "ALTER TABLE session ADD COLUMN imported_recipe INTEGER;",
    "ALTER TABLE session ADD COLUMN last_spoke_at TEXT;",
    r#"ALTER TABLE session ADD COLUMN followed_to INTEGER;
       ALTER TABLE session ADD COLUMN followed_drawn INTEGER;"#,
    r#"CREATE TABLE summary_run (
         project TEXT NOT NULL,
         session_id TEXT NOT NULL,
         at TEXT NOT NULL,
         ms INTEGER NOT NULL,
         PRIMARY KEY (project, session_id, at)
       );
       CREATE INDEX summary_run_by_project ON summary_run(project, at);"#,
    "ALTER TABLE session ADD COLUMN effort TEXT;",
    r#"UPDATE event
       SET json = json_object(
         'type', 'session.menu',
         'sessionId', session_id,
         'seq', seq,
         'at', at
       )
       WHERE type = 'session.menu';"#,
    r#"CREATE TABLE IF NOT EXISTS session_external_alias (
         provider TEXT NOT NULL,
         external_id TEXT NOT NULL,
         session_id TEXT NOT NULL,
         PRIMARY KEY (provider, external_id)
       );
       CREATE INDEX IF NOT EXISTS session_external_alias_by_session
         ON session_external_alias(session_id);"#,
    r#"UPDATE session
       SET title = (
         SELECT json_extract(event.json, '$.title')
         FROM event
         WHERE event.session_id = session.id
           AND event.type = 'session.pinned'
           AND json_type(event.json, '$.title') = 'text'
           AND (
             json_extract(event.json, '$.titleSource') = 'user'
             OR (
               json_type(event.json, '$.titleSource') IS NULL
               AND json_type(event.json, '$.acp') IS NULL
               AND json_type(event.json, '$.providerEvent') IS NULL
               AND json_type(event.json, '$.configOptions') IS NULL
               AND json_type(event.json, '$.permissionMode') = 'null'
               AND json_type(event.json, '$.model') = 'null'
               AND json_type(event.json, '$.effort') = 'null'
               AND json_type(event.json, '$.collaborationMode') = 'null'
             )
           )
         ORDER BY event.seq DESC
         LIMIT 1
       )
       WHERE EXISTS (
         SELECT 1 FROM event
         WHERE event.session_id = session.id
           AND event.type = 'session.pinned'
           AND json_type(event.json, '$.title') = 'text'
           AND (
             json_extract(event.json, '$.titleSource') = 'user'
             OR (
               json_type(event.json, '$.titleSource') IS NULL
               AND json_type(event.json, '$.acp') IS NULL
               AND json_type(event.json, '$.providerEvent') IS NULL
               AND json_type(event.json, '$.configOptions') IS NULL
               AND json_type(event.json, '$.permissionMode') = 'null'
               AND json_type(event.json, '$.model') = 'null'
               AND json_type(event.json, '$.effort') = 'null'
               AND json_type(event.json, '$.collaborationMode') = 'null'
             )
           )
       );"#,
];

/// The native owner of the existing workbench database.
pub struct Store {
    connection: Connection,
    /// Each chat's subagents as last folded, with the newest lifecycle row and
    /// the count of them they were folded from (`projected_agents`).
    agents_folded: std::cell::RefCell<HashMap<String, ((i64, i64), Vec<Value>)>>,
    /// The writer's stored subagents of each chat it has written to, with the
    /// seq the chat's items had them at (`project_appended`).
    projected_agents: std::cell::RefCell<HashMap<String, (i64, Vec<Value>)>>,
    /// Each chat's subagents and their states as last read (`agent_states`).
    agent_states_seen: std::cell::RefCell<HashMap<String, ((i64, i64), Vec<(i64, Value)>)>>,
    /// A reader beside the writer (`open_reader`), which writes nothing.
    reader: bool,
    /// The chats mid-turn as last asked for, and the database's change
    /// counters then (`active_session_ids`).
    active_seen: std::cell::RefCell<Option<((u64, i64), Vec<String>)>>,
    /// The replies being streamed, by chat and message: the pieces not yet
    /// added to the stored message (`grow_message`).
    growing: std::cell::RefCell<HashMap<(String, String), Growing>>,
    /// `growing` as it was when the open event batch began, put back if the
    /// batch is rolled back.
    growing_at_batch: std::cell::RefCell<Option<HashMap<(String, String), Growing>>>,
}

/// What has already been said about one chat, and to whom (`session_notice`).
///
/// Both fields are the chat's `state` as it stood at the time, not a flag: the
/// question a tray asks is never "has this been read" but "has this been read
/// in the state it is in NOW", or a chat dismissed while it wanted permission
/// would stay silent when it went on to stop with an error.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    /// The state the user last read this chat in.
    pub read_state: Option<String>,
    /// The state last pushed to a device.
    pub announced_state: Option<String>,
    /// When the chat reached `since_state`, which is when whatever the tray
    /// has to say about it appeared. `None` for a chat that was already
    /// sitting in its state before this was written down.
    pub since: Option<String>,
    /// The state `since` is the arrival time of. Kept beside it for the same
    /// reason the two above are states rather than flags: a time without the
    /// state it belongs to would be read as the arrival of whatever the chat
    /// happens to be doing later.
    pub since_state: Option<String>,
}

/// The page of this app that a chat is about, to go back to from the chat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SessionPage {
    pub title: String,
    pub href: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    #[serde(alias = "brand")]
    pub provider: String,
    pub external_id: Option<String>,
    pub project_id: String,
    pub project_path: String,
    pub cwd: String,
    pub model: Option<String>,
    pub permission_mode: String,
    pub effort: Option<String>,
    pub collaboration_mode: Option<String>,
    /// Which account this chat runs on, or `None` for the directory the
    /// server booted with. Fixed when the chat starts: the CLI reads its
    /// config directory once, at spawn.
    pub profile: Option<String>,
    pub title: Option<String>,
    pub state: String,
    pub origin: String,
    pub created_at: String,
    pub last_active_at: String,
    pub last_spoke_at: Option<String>,
    /// Who began this chat, as its provider's own record says: `person` or
    /// `agent`. `None` until the record has been read for it, and `None` is
    /// never a reason to hide a chat — a chat is not put out of sight on a
    /// guess (bw-p61.17).
    pub begun_by: Option<String>,
    /// Whether the user named this chat manually. Such a name is shown as it
    /// was typed, and the project's name template leaves it alone
    /// (workbench::chat_name).
    #[serde(default)]
    pub named_by_owner: bool,
    /// Whether the app approves this chat's tool requests for the user.
    /// Kept apart from the permission mode so it holds in any mode, plan
    /// included (`workbench::answering`).
    #[serde(default)]
    pub auto_approve: bool,
    /// The orchestrator chat that started this one as its worker
    /// (docs/designs/orchestrator-workers.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    /// The provider, account and model this chat's workers run on. A chat
    /// with this set is an orchestrator; its workers cannot choose another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workers: Option<WorkersChoice>,
}

impl Session {
    /// A watcher's own chat (routes/workbench/watchers.rs): started by the
    /// app beside the chat it watches, never a worker of it and never watched.
    pub fn is_watcher_chat(&self) -> bool {
        self.origin == "watcher"
    }

    /// A worker: started by an orchestrator, not a watcher's chat.
    pub fn is_worker(&self) -> bool {
        self.parent_session_id.is_some() && !self.is_watcher_chat()
    }
}

/// The user's choice of where an orchestrator's workers run.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkersChoice {
    #[serde(alias = "brand")]
    pub provider: String,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
}

/// `Some(None)` clears a nullable setting; `None` leaves it untouched.
#[derive(Clone, Debug, Default)]
pub struct SessionPatch {
    /// Only ever changed together with `external_id`: a chat moves to another
    /// provider by starting a new conversation there (`switch_profile`).
    pub provider: Option<String>,
    pub external_id: Option<Option<String>>,
    pub title: Option<Option<String>>,
    pub state: Option<String>,
    /// Whether `state` comes from a turn that was cancelled: by Stop, or by a
    /// message sent while it ran.
    pub cancelled: bool,
    pub model: Option<Option<String>>,
    pub permission_mode: Option<String>,
    pub effort: Option<Option<String>>,
    pub collaboration_mode: Option<Option<String>>,
    pub profile: Option<Option<String>>,
    pub named_by_owner: Option<bool>,
    pub auto_approve: Option<bool>,
    /// The workers choice as saved JSON; `Some(None)` turns workers off.
    pub workers: Option<Option<String>>,
}

/// One match, as the panel draws it: the sentence it fell in, the words that
/// matched inside that sentence, and enough about the chat to name it and open
/// it (search-panel.tsx, `Match`).
///
/// `text` is the whole message and `sentence` the part worth reading. Both,
/// because a caller that wants the message should not have to search again for
/// it, and the panel should not have to hold a chat's worth of words to draw
/// one line.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub session_id: String,
    pub message_id: String,
    pub role: String,
    pub text: String,
    pub sentence: String,
    #[serde(rename = "match")]
    pub matched: String,
    pub at: String,
    pub title: Option<String>,
    pub project_id: String,
}

#[derive(Clone, Debug)]
pub struct Turn {
    pub session_id: String,
    pub project_id: String,
    pub provider: String,
    pub at: String,
    pub usd: Option<f64>,
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub total: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Spend {
    pub day: String,
    pub project_id: String,
    pub provider: String,
    pub usd: f64,
    pub tokens: i64,
}

/// A chat stopped by a usage limit that still stands (`standing_usage_limits`).
#[derive(Clone, Debug, PartialEq)]
pub struct StandingLimit {
    pub session_id: String,
    pub provider: String,
    /// The notice's own seq, so one notice is acted on once.
    pub seq: i64,
    /// When the notice was written, which is what a bare "9pm" is the next
    /// one after.
    pub at: String,
    pub signal: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionActivity {
    pub label: String,
    /// What the chat is doing, in the words of its own call — the command in
    /// flight. Empty when its standing carries nothing beyond itself.
    pub detail: String,
    /// The call in flight, as the tool and arguments it was made with, for the
    /// rail to say in the same words the call's own card uses (bw-gci9). Null
    /// when nothing is running or the standing predates this.
    pub call: Value,
    pub busy_since: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TokenStats {
    pub turns: i64,
    pub tool_calls: i64,
    pub forgettings: i64,
    pub subagent_count: i64,
    pub cost: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptItemPage {
    pub items: Vec<serde_json::Value>,
    pub cursor: Option<i64>,
    pub has_older: bool,
    pub newest_seq: i64,
}

/// The files a sweep's calls go on writing to, by the call's id.
const BACKGROUND_OUTPUTS_SQL: &str = r#"SELECT tool_call_id, background_output FROM tool_detail
   WHERE session_id = ?1 AND tool_call_id IN (SELECT value FROM json_each(?2))
     AND background_output IS NOT NULL"#;

/// The calls the chat's items show still running, read off the item keys
/// alone, so no other item's JSON is opened.
/// The condition is `transcript_item_running`'s, word for word, so SQLite
/// answers from that index.
const UNFINISHED_TOOLS_SQL: &str = r#"SELECT substr(item_key,6) FROM transcript_item INDEXED BY transcript_item_running
   WHERE session_id = ?1 AND item_key >= 'tool:' AND item_key < 'tool;'
     AND json_extract(json,'$.status') = 'running'
     AND COALESCE(json_extract(json,'$.endedAt'),0) = 0"#;

/// Whether a permission, question or plan in the transcript still waits for the
/// user, read from its card's `json`. A plan with nothing to choose is only
/// published.
const OPEN_ASK: &str = "item_key >= 'ask:' AND item_key < 'ask;' AND json_extract(json,'$.chosen') IS NULL";
const OPEN_QUESTION: &str = "item_key >= 'question:' AND item_key < 'question;'
     AND json_extract(json,'$.answers') IS NULL AND json_extract(json,'$.unanswered') IS NULL";
const OPEN_PLAN: &str = "item_key >= 'plan:' AND item_key < 'plan;'
     AND json_extract(json,'$.status') = 'proposed' AND json_array_length(json,'$.actions') > 0";
/// A plan whose answer is a message. It needs no agent to wait for the answer,
/// so it stays open when the agent ends.
const ANSWERED_BY_MESSAGE: &str = "json_extract(json,'$.asMessage') IS NOT NULL";

/// What every connection, the writer and each reader, reads the file with.
///
/// SQLite's own default is a 2 MB page cache, too small to hold even the
/// index pages one busy chat's reads walk. 16 MB fit one chat's, but the
/// database is 19 GB and the chat list's and a big chat's index pages were
/// still read again each time. Each connection keeps 64 MB of its own (four
/// connections, so 256 MB at most, and only as it fills), and maps the first
/// 512 MB of the file, so the pages read most are served from the kernel's
/// page cache, shared by every connection and given back under pressure,
/// rather than copied into each connection's own memory.
/// The pieces of one streamed reply waiting to be stored.
#[derive(Clone)]
struct Growing {
    text: String,
    /// When the stored message was last written.
    stored_at: std::time::Instant,
}

/// How long a streamed reply's new text may wait before it is stored, and how
/// much of it. Storing rewrites the whole message, so a reply stored with
/// every piece wrote its own length thousands of times.
const GROWN_WAITS: std::time::Duration = std::time::Duration::from_secs(2);
const GROWN_MAX_BYTES: usize = 16 * 1024;

/// How much streamed text a chat holds back from its items before folding it
/// (`project_appended`).
const PENDING_DELTA_BYTES: usize = 64 * 1024;

/// The item a streamed piece adds its text to, for a piece.
fn piece_key(event: &Event) -> Option<String> {
    let id = event.fields.get("messageId").and_then(Value::as_str)?;
    match event.kind {
        EventKind::TextDelta => Some(format!("message:{id}")),
        EventKind::ThinkingDelta => Some(format!("thinking:{id}")),
        _ => None,
    }
}

const CONNECTION_PRAGMAS: &str = "PRAGMA cache_size = -65536; PRAGMA mmap_size = 536870912;";

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let store = Self::open_unmoved(path)?;
        store.convert_event_log()?;
        Ok(store)
    }

    /// `open` without moving an older database off its event log: for the
    /// move's own scratch databases, which must never run a move of their own.
    fn open_unmoved(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        }
        crate::io_count::install();
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(10))?;
        connection.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        connection.execute_batch(CONNECTION_PRAGMAS)?;
        migrate(&mut connection)?;
        // Tests read back what was appended, as the event log once let them.
        #[cfg(test)]
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS recorded_event (
               session_id TEXT NOT NULL, seq INTEGER NOT NULL, json TEXT NOT NULL,
               PRIMARY KEY (session_id, seq));",
        )?;
        let store = Self {
            connection,
            agents_folded: Default::default(),
            projected_agents: Default::default(),
            agent_states_seen: Default::default(),
            reader: false,
            active_seen: Default::default(),
            growing: Default::default(),
            growing_at_batch: Default::default(),
        };
        Ok(store)
    }

    /// Another connection to a database `open` has already brought up to
    /// date, for reads that must not queue behind the writer's appends. It is
    /// query-only: a read that tried to write would fail rather than take the
    /// write lock the sends and stops need (bw-0xeav.3).
    pub fn open_reader(path: &Path) -> rusqlite::Result<Self> {
        crate::io_count::install();
        let connection = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        connection.busy_timeout(Duration::from_secs(10))?;
        connection.execute_batch("PRAGMA query_only = 1;")?;
        connection.execute_batch(CONNECTION_PRAGMAS)?;
        Ok(Self {
            connection,
            agents_folded: Default::default(),
            projected_agents: Default::default(),
            agent_states_seen: Default::default(),
            reader: true,
            active_seen: Default::default(),
            growing: Default::default(),
            growing_at_batch: Default::default(),
        })
    }

    /// Read what follows as of one moment, until `end_read`.
    pub fn begin_read(&self) -> rusqlite::Result<()> {
        self.connection.execute_batch("BEGIN DEFERRED")
    }

    pub fn end_read(&self) -> rusqlite::Result<()> {
        self.connection.execute_batch("COMMIT")
    }

    /// The last positional migration understood by this build.
    pub fn schema_version(&self) -> rusqlite::Result<usize> {
        self.connection
            .query_row("SELECT version FROM schema_version", [], |row| {
                row.get::<_, i64>(0)
            })
            .map(|version| version.max(0) as usize)
    }

    /// Persist one completed compaction measurement. The key makes repeated
    /// observation of the same beat idempotent.
    pub fn note_summary_run(
        &self,
        project: &str,
        session_id: &str,
        at: &str,
        ms: i64,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            "INSERT OR REPLACE INTO summary_run (project, session_id, at, ms) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![project, session_id, at, ms],
        )?;
        Ok(())
    }

    /// Recent compaction lengths for one project, newest first.
    pub fn summary_runs(&self, project: &str, limit: usize) -> rusqlite::Result<Vec<i64>> {
        let mut query = self
            .connection
            .prepare("SELECT ms FROM summary_run WHERE project = ?1 ORDER BY at DESC LIMIT ?2")?;
        let rows = query
            .query_map(rusqlite::params![project, limit as i64], |row| row.get(0))?
            .collect();
        rows
    }

    pub fn create_session(&self, session: &Session) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"INSERT INTO session
                 (id, provider, external_id, project_id, project_path, cwd, model,
                  permission_mode, effort, collaboration_mode, profile, title, state,
                  origin, created_at, last_active_at, last_spoke_at, begun_by, auto_approve,
                  parent_session_id, workers)
               VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)"#,
            params![
                session.id,
                session.provider,
                session.external_id,
                session.project_id,
                session.project_path,
                session.cwd,
                session.model,
                session.permission_mode,
                session.effort,
                session.collaboration_mode,
                session.profile,
                session.title,
                session.state,
                session.origin,
                session.created_at,
                session.last_active_at,
                session.last_spoke_at,
                session.begun_by,
                session.auto_approve,
                session.parent_session_id,
                session.workers.as_ref().map(|choice| serde_json::to_string(choice).unwrap_or_default()),
            ],
        )?;
        Ok(())
    }

    pub fn delete_session(&mut self, id: &str) -> rusqlite::Result<()> {
        self.agents_folded.borrow_mut().remove(id);
        self.agent_states_seen.borrow_mut().remove(id);
        self.projected_agents.borrow_mut().remove(id);
        let transaction = self.connection.transaction()?;
        // Its `chat_change` row stays, so its number is never given out again.
        for table in ["view_event", "provider_event", "chat_notice", "tool_detail"] {
            transaction.execute(&format!("DELETE FROM {table} WHERE session_id = ?1"), [id])?;
        }
        transaction.execute("DELETE FROM bead_link WHERE session_id = ?1", [id])?;
        transaction.execute("DELETE FROM session_handoff WHERE session_id = ?1", [id])?;
        transaction.execute("DELETE FROM session_page WHERE session_id = ?1", [id])?;
        transaction.execute("DELETE FROM session_notice WHERE session_id = ?1", [id])?;
        transaction.execute("DELETE FROM session_external_alias WHERE session_id = ?1", [id])?;
        // Its open tasks stay, unassigned, for any other chat to take.
        super::tasks::release_session(&transaction, id, chrono::Utc::now().timestamp_millis())?;
        // Everything else kept by chat. `turn` stays: it is what was spent,
        // and the spend totals still count it.
        for table in [
            "message", "queued_message", "transcript_item", "transcript_projection", "transcript_agent", "pending_delta",
            "removed_item", "merge_request",
        ] {
            transaction.execute(&format!("DELETE FROM {table} WHERE session_id = ?1"), [id])?;
        }
        #[cfg(test)]
        transaction.execute("DELETE FROM recorded_event WHERE session_id = ?1", [id])?;
        transaction.execute("DELETE FROM session WHERE id = ?1", [id])?;
        transaction.commit()
    }

    /// What has already been said about every chat that has anything said about
    /// it. A chat with no row has had nothing said, which is the same answer as
    /// a row of two nulls and is spelled the same way by [`Notice::default`].
    pub fn notices(&self) -> rusqlite::Result<HashMap<String, Notice>> {
        let mut statement = self
            .connection
            .prepare("SELECT session_id, read_state, announced_state, since, since_state FROM session_notice")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                Notice {
                    read_state: row.get(1)?,
                    announced_state: row.get(2)?,
                    since: row.get(3)?,
                    since_state: row.get(4)?,
                },
            ))
        })?;
        rows.collect()
    }

    /// Write down that the user has read these chats, in the states given.
    ///
    /// One transaction for the lot: clearing a tray is one act, and half of it
    /// landing would leave the user having read some of what they pressed once.
    pub fn mark_read(&mut self, states: &[(String, String)], at: &str) -> rusqlite::Result<()> {
        let transaction = self.connection.transaction()?;
        for (session_id, state) in states {
            transaction.execute(
                "INSERT INTO session_notice (session_id, read_state, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(session_id) DO UPDATE SET read_state = ?2, updated_at = ?3",
                params![session_id, state, at],
            )?;
        }
        transaction.commit()
    }

    /// Forget everything said about every chat in one project.
    ///
    /// For when the project itself is deleted. The chats stay — the button that
    /// deletes a project promises its cards and files are untouched, and a
    /// transcript is the user's work, not the list's — but nothing will ever
    /// announce them again, so a row saying who has heard what about them is
    /// dead weight that only grows (bw-altj).
    pub fn forget_notices_for_project(&self, project_id: &str) -> rusqlite::Result<usize> {
        self.connection.execute(
            "DELETE FROM session_notice
             WHERE session_id IN (SELECT id FROM session WHERE project_id = ?1)",
            [project_id],
        )
    }

    /// Write down that a device has been told about this chat, in this state.
    pub fn mark_announced(&self, session_id: &str, state: &str, at: &str) -> rusqlite::Result<()> {
        self.connection.execute(
            "INSERT INTO session_notice (session_id, announced_state, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(session_id) DO UPDATE SET announced_state = ?2, updated_at = ?3",
            params![session_id, state, at],
        )?;
        Ok(())
    }

    pub fn update_session(
        &self,
        id: &str,
        patch: SessionPatch,
        touch_at: Option<&str>,
    ) -> rusqlite::Result<()> {
        if let Some(next) = patch.external_id.as_ref() {
            self.keep_the_conversation_it_leaves(id, next.as_deref())?;
        }
        let mut sets = Vec::new();
        let mut values = Vec::<SqlValue>::new();
        let mut nullable = |column: &str, value: Option<Option<String>>| {
            if let Some(value) = value {
                sets.push(format!("{column} = ?"));
                values.push(value.map(SqlValue::Text).unwrap_or(SqlValue::Null));
            }
        };
        nullable("external_id", patch.external_id);
        nullable("title", patch.title);
        nullable("model", patch.model);
        nullable("effort", patch.effort);
        nullable("collaboration_mode", patch.collaboration_mode);
        nullable("profile", patch.profile);
        nullable("workers", patch.workers);
        if let Some(provider) = patch.provider {
            sets.push("provider = ?".to_string());
            values.push(SqlValue::Text(provider));
        }
        if let Some(state) = patch.state {
            self.note_when_it_appeared(id, &state, patch.cancelled)?;
            sets.push("state = ?".to_string());
            values.push(SqlValue::Text(state));
        }
        if let Some(mode) = patch.permission_mode {
            sets.push("permission_mode = ?".to_string());
            values.push(SqlValue::Text(mode));
        }
        if let Some(named) = patch.named_by_owner {
            sets.push("named_by_owner = ?".to_string());
            values.push(SqlValue::Integer(named.into()));
        }
        if let Some(on) = patch.auto_approve {
            sets.push("auto_approve = ?".to_string());
            values.push(SqlValue::Integer(on.into()));
        }
        if let Some(at) = touch_at {
            // Forwards only. A chat's activity clock answers "when did anything
            // last happen here", and every event in a replay carries a time —
            // an ACP `session/load` stamps its whole batch with the one clock
            // the listing gave, so the closing "asleep" event of a load would
            // otherwise drag the clock back over the `SessionInfoUpdate.updatedAt`
            // the agent had just reported a moment earlier in the same batch,
            // and a chat worked in at half past would report the hour
            // (bw-t26l.22).
            sets.push(
                "last_active_at = CASE WHEN last_active_at < ?                 THEN ? ELSE last_active_at END"
                    .to_string(),
            );
            values.push(SqlValue::Text(at.to_string()));
            values.push(SqlValue::Text(at.to_string()));
        }
        if sets.is_empty() {
            return Ok(());
        }
        values.push(SqlValue::Text(id.to_string()));
        self.connection.execute(
            &format!("UPDATE session SET {} WHERE id = ?", sets.join(", ")),
            params_from_iter(values),
        )?;
        Ok(())
    }

    /// Remember the conversation a chat is leaving as still being that chat.
    ///
    /// Called from `update_session`, the one path that re-points a chat, so
    /// every way of leaving a conversation keeps it: a profile switch, which
    /// empties the id before the next account starts a new one, and a provider
    /// that lost the conversation and was given a replacement. The provider
    /// still lists the conversation left behind, and without this the next
    /// full restore would find it owned by no chat and add it to the sidebar
    /// as a second one (bw-cedp.1).
    fn keep_the_conversation_it_leaves(&self, id: &str, next: Option<&str>) -> rusqlite::Result<()> {
        let was: Option<(String, Option<String>)> = self
            .connection
            .query_row(
                "SELECT provider, external_id FROM session WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        match was {
            Some((provider, Some(left))) if Some(left.as_str()) != next => {
                self.remember_external_alias(id, &provider, &left)
            }
            _ => Ok(()),
        }
    }

    /// Write down when a chat reached a state there is something to say about.
    ///
    /// Called from `update_session`, which is the one path every state change
    /// takes, so there is no way for a chat to arrive somewhere announceable
    /// without the moment being kept. Only an arrival counts: a chat told it is
    /// still doing what it was already doing has not appeared again, and
    /// restamping it would make every notification read as new (bw-zvgc).
    ///
    /// The clock is this machine's, at the moment the state changed, and not
    /// the event's own: a replayed record carries the times of the day it was
    /// written, and a chat whose history is loaded at noon would otherwise tell
    /// the tray it had been waiting since last Tuesday.
    ///
    /// What was said and read is about one arrival, not about the state: a
    /// chat that worked and is idle again has a new reply, so both are
    /// cleared. A chat that was only started or opened again has no reply, and
    /// neither does one whose turn was cancelled, so its idle state counts as
    /// said and read.
    fn note_when_it_appeared(&self, id: &str, state: &str, cancelled: bool) -> rusqlite::Result<()> {
        if !crate::workbench::notice::worth_announcing(state) {
            return Ok(());
        }
        let was: Option<String> = self
            .connection
            .query_row("SELECT state FROM session WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?;
        if was.as_deref() == Some(state) {
            return Ok(());
        }
        let at = chrono::Utc::now().to_rfc3339();
        self.connection.execute(
            "INSERT INTO session_notice (session_id, since, since_state, updated_at)
             VALUES (?1, ?2, ?3, ?2)
             ON CONFLICT(session_id) DO UPDATE SET since = ?2, since_state = ?3, updated_at = ?2",
            params![id, at, state],
        )?;
        let opening = matches!(was.as_deref(), Some("starting" | "dormant"));
        let heard = if (opening || cancelled) && crate::workbench::notice::is_an_update(state) {
            Some(state)
        } else if !opening && was.as_deref().is_some_and(super::status::is_active) {
            None
        } else {
            return Ok(());
        };
        self.connection.execute(
            "UPDATE session_notice SET read_state = ?2, announced_state = ?2 WHERE session_id = ?1",
            params![id, heard],
        )?;
        Ok(())
    }

    pub fn mark_spoke(&self, id: &str, at: &str) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE session SET last_spoke_at = ?1 WHERE id = ?2",
            params![at, id],
        )?;
        Ok(())
    }

    /// Record who began this chat — `person` or `agent` — as the provider's
    /// own record tells it.
    ///
    /// The restore list cannot read records — it answers from the database
    /// alone, and must answer before provider discovery has finished. So the
    /// answer discovery already worked out is kept here the first time it is
    /// seen, which is also what corrects the rows adopted before there was any
    /// such rule (bw-p61.17).
    pub fn mark_begun_by(&self, id: &str, who: &str) -> rusqlite::Result<()> {
        self.connection.execute(
            "UPDATE session SET begun_by = ?1 WHERE id = ?2",
            params![who, id],
        )?;
        Ok(())
    }

    /// Put each saved chat back in the folder its provider's record says it
    /// was begun in, given as `(provider, external id, folder)`.
    ///
    /// Rows adopted while the record was read by its last `cd` carry that
    /// folder, and the list files a chat by the folder it holds — so a chat
    /// begun in the home folder stayed in a project it once visited
    /// (bw-6twt.1). Returns how many rows moved.
    pub fn correct_folders(&mut self, found: &[(String, String, String)]) -> rusqlite::Result<usize> {
        let transaction = self.connection.transaction()?;
        let mut moved = 0;
        {
            let mut statement = transaction.prepare(
                "UPDATE session SET cwd = ?3 WHERE provider = ?1 AND external_id = ?2 AND cwd <> ?3
                   AND id NOT IN (SELECT session_id FROM session_moved)",
            )?;
            for (provider, external_id, cwd) in found {
                moved += statement.execute(params![provider, external_id, cwd])?;
            }
        }
        transaction.commit()?;
        Ok(moved)
    }

    /// Move a chat to `cwd` for good: the provider's record of where it began
    /// no longer moves it back.
    pub fn move_session(&mut self, id: &str, cwd: &str) -> rusqlite::Result<usize> {
        let transaction = self.connection.transaction()?;
        let moved = transaction.execute("UPDATE session SET cwd = ?2 WHERE id = ?1", params![id, cwd])?;
        transaction.execute("INSERT OR IGNORE INTO session_moved (session_id) VALUES (?1)", [id])?;
        transaction.commit()?;
        Ok(moved)
    }

    pub fn get_session(&self, id: &str) -> rusqlite::Result<Option<Session>> {
        self.connection
            .query_row(
                "SELECT * FROM session WHERE id = ?1",
                [id],
                session_from_row,
            )
            .optional()
    }

    pub fn session_by_external_id(&self, external_id: &str) -> rusqlite::Result<Option<Session>> {
        self.connection
            .query_row(
                // Two lookups, one on each index; an OR across a join
                // reads every row of the session table (bw-xeeqg.11).
                r#"SELECT session.* FROM session
                    WHERE session.id IN (
                      SELECT id FROM session WHERE external_id = ?1
                      UNION
                      SELECT session_id FROM session_external_alias WHERE external_id = ?1
                    )
                    ORDER BY session.last_active_at DESC LIMIT 1"#,
                [external_id],
                session_from_row,
            )
            .optional()
    }

    fn remember_external_alias(
        &self,
        session_id: &str,
        provider: &str,
        external_id: &str,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"INSERT INTO session_external_alias (provider, external_id, session_id)
               VALUES (?1, ?2, ?3)
               ON CONFLICT (provider, external_id)
               DO UPDATE SET session_id = excluded.session_id"#,
            params![provider, external_id, session_id],
        )?;
        Ok(())
    }

    /// The model this provider was last started on anywhere in this app.
    ///
    /// Not scoped to a project on purpose: the thing being remembered is which
    /// model the user likes to work with on this machine, and a runtime that
    /// holds one model at a time makes that a property of the machine rather
    /// than of any one repository.
    pub fn last_model_for_provider(&self, provider: &str) -> rusqlite::Result<Option<String>> {
        self.connection
            .query_row(
                "SELECT model FROM session WHERE provider = ?1 AND model IS NOT NULL \
                 ORDER BY COALESCE(last_spoke_at, last_active_at) DESC LIMIT 1",
                [provider],
                |row| row.get::<_, String>(0),
            )
            .optional()
    }

/// Whether a saved chat's folder is really in the project it is filed under.
///
/// Provider discovery used to adopt every chat an adapter listed into
/// whichever project was open at the time, and those rows are still on disk:
/// 455 of the 643 filed under one project on the user's own machine are
    /// located in other checkouts, in /tmp and in the home folder. The folder is the
/// answer, so the rows correct themselves as they are read rather than needing
/// the store rewritten under a running app (bw-t9no.2).
///
/// A project with no folder of its own claims nothing, so nothing is dropped.
/// Every checkout git knows the project by counts as its folder, wherever git
/// keeps it; `folders` holds each project's once per listing (bw-ggbj.1).
/// A chat inside a project nested in it — one of `others`, or a folder with
/// its own `.atelier` — is that project's, not this one's (bw-6twt.1).
fn belongs_to_its_project(
    session: &Session,
    folders: &mut std::collections::HashMap<String, Vec<std::path::PathBuf>>,
    others: &[std::path::PathBuf],
) -> bool {
    if session.project_path.is_empty() {
        return true;
    }
    let folders = folders
        .entry(session.project_path.clone())
        .or_insert_with(|| {
            crate::workbench::provider::folders_of(std::path::Path::new(&session.project_path))
        });
    crate::workbench::provider::belongs_to_project(std::path::Path::new(&session.cwd), folders, others,
        )
}

    /// What the sweep asks for: the chats in the middle of a turn.
    ///
    /// A row and its last status event can disagree — a chat put to sleep
    /// changes the row without an event — so either one being active puts the
    /// chat in front of the status decision (bw-1fw6).
    ///
    /// Both are on the chat's own row: `state`, and `said_state`, the state
    /// its newest `session.state` event names (`note_the_state_said`). The
    /// sweep asks this every five seconds, so it must not reach the events at
    /// all: asking each chat's events cost one seek per chat into a table of
    /// millions of rows, and before that a pass over every state row ever
    /// kept, 620 MB a tick on the user's store (bw-y18u.1). That it reads no
    /// event is asserted in a test.
    fn active_session_sql() -> String {
        let placeholders = super::status::ACTIVE_STATES
            .iter()
            .map(|state| format!("'{state}'"))
            .collect::<Vec<_>>()
            .join(",");
        format!("SELECT id FROM session WHERE state IN ({placeholders}) OR said_state IN ({placeholders})")
    }

    /// The chats in the middle of a turn, by id — what the registry's sweep
    /// looks for, without loading every chat ever kept to find them.
    ///
    /// The sweep asks every five seconds, and on a store of thousands of
    /// chats each answer is thousands of seeks. Nothing can change the answer
    /// but a write, so the last one stands until this connection has written
    /// or another has committed: a server nobody is using asks the disk
    /// nothing.
    pub fn active_session_ids(&self) -> rusqlite::Result<Vec<String>> {
        let moved = self.moved()?;
        if let Some((at, found)) = self.active_seen.borrow().as_ref() {
            if *at == moved {
                return Ok(found.clone());
            }
        }
        let mut statement = self.connection.prepare_cached(&Self::active_session_sql())?;
        let found: Vec<String> = statement.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
        *self.active_seen.borrow_mut() = Some((moved, found.clone()));
        Ok(found)
    }

    /// Two numbers of which one moves with every change to the database:
    /// the rows this connection has changed, and the commits of every other
    /// connection. Reading them touches no page of the file.
    fn moved(&self) -> rusqlite::Result<(u64, i64)> {
        let others: i64 = self
            .connection
            .prepare_cached("PRAGMA data_version")?
            .query_row([], |row| row.get(0))?;
        // SAFETY: the handle is this connection's own and is only read from.
        let own = unsafe { rusqlite::ffi::sqlite3_total_changes64(self.connection.handle()) };
        Ok((own as u64, others))
    }

    /// The file each of these calls goes on writing to, for the ones that sent
    /// a command to the background.
    pub fn background_outputs(
        &self,
        session_id: &str,
        tool_call_ids: &[String],
    ) -> rusqlite::Result<Vec<(String, String)>> {
        let ids = serde_json::to_string(tool_call_ids).unwrap_or_else(|_| "[]".into());
        let mut statement = self.connection.prepare(BACKGROUND_OUTPUTS_SQL)?;
        let found = statement
            .query_map(rusqlite::params![session_id, ids], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect();
        found
    }

    pub fn list_sessions(&self, project_id: Option<&str>) -> rusqlite::Result<Vec<Session>> {
        let (sql, parameter): (&str, Option<&str>) = match project_id {
            Some(project_id) => (
                "SELECT * FROM session WHERE project_id = ?1 ORDER BY COALESCE(last_spoke_at, last_active_at) DESC",
                Some(project_id),
            ),
            None => (
                "SELECT * FROM session ORDER BY COALESCE(last_spoke_at, last_active_at) DESC",
                None,
            ),
        };
        let mut statement = self.connection.prepare(sql)?;
        let found = match parameter {
            Some(project_id) => statement
                .query_map([project_id], session_from_row)?
                .collect(),
            None => statement.query_map([], session_from_row)?.collect(),
        };
        found
    }

    /// Restore-list rows: every saved chat located in the project, wherever it was
    /// started, except the ones an agent started.
    ///
    /// This is the quick answer the list draws before provider discovery
    /// finishes, so it must hold the same chats the full answer does. It used
    /// to also require a title, a recorded message or an app origin — a guard
    /// against the SDK's unnamed review agents, which `begun_by` now keeps out
    /// by who started them. That guard hid every untitled chat begun in a
    /// terminal, which the full answer shows, so those rows dropped out on
    /// every refresh and came back when discovery finished (bw-og6k).
    ///
    /// `everything` deliberately exposes every row for diagnosis. `others` are
    /// the registered projects' roots, whose chats stay their own.
    pub fn list_restore_sessions(
        &self,
        project_id: Option<&str>,
        everything: bool,
        others: &[std::path::PathBuf],
    ) -> rusqlite::Result<Vec<Session>> {
        if everything {
            let mut found = self.list_sessions(project_id)?;
            let mut folders = std::collections::HashMap::new();
            found.retain(|session| Self::belongs_to_its_project(session, &mut folders, others));
            return Ok(found);
        }
        let visible = "COALESCE(begun_by, '') <> 'agent'";
        let sql = match project_id {
            Some(_) => format!(
                "SELECT * FROM session WHERE project_id=?1 AND {visible} ORDER BY COALESCE(last_spoke_at,last_active_at) DESC"
            ),
            None => format!(
                "SELECT * FROM session WHERE {visible} ORDER BY COALESCE(last_spoke_at,last_active_at) DESC"
            ),
        };
        let mut statement = self.connection.prepare(&sql)?;
        let mut found: Vec<Session> = match project_id {
            Some(project_id) => statement
                .query_map([project_id], session_from_row)?
                .collect::<rusqlite::Result<_>>()?,
            None => statement
                .query_map([], session_from_row)?
                .collect::<rusqlite::Result<_>>()?,
        };
        let mut folders = std::collections::HashMap::new();
        found.retain(|session| Self::belongs_to_its_project(session, &mut folders, others));
        Ok(found)
    }

    /// Run once as the app starts, when no provider is attached to any chat.
    /// A permission or plan still open in a transcript was asked by a process
    /// that is gone, so each is closed as one nobody answered; otherwise it
    /// would wait again beside the chat's next question. A question stays
    /// open, since its answer can go as a message, unless it is for a secret
    /// or the user has written to the chat since. A message that waited in the
    /// queue was written when it was queued (`writtenAt`), not when it was sent.
    pub fn mark_all_dormant(&self) -> rusqlite::Result<usize> {
        let nobody = super::lifecycle::NOBODY_ANSWERED;
        for (open, closed) in [
            (OPEN_ASK.to_string(), format!("json_set(json, '$.chosen', '{nobody}')")),
            (
                format!(
                    "{OPEN_QUESTION} AND (
                       EXISTS (SELECT 1 FROM json_each(transcript_item.json, '$.questions') asked
                                WHERE json_extract(asked.value, '$.secret') = 1)
                       OR EXISTS (SELECT 1 FROM transcript_item later
                                   WHERE later.session_id = transcript_item.session_id
                                     AND later.position > transcript_item.position
                                     AND later.item_key >= 'message:' AND later.item_key < 'message;'
                                     AND json_extract(later.json, '$.role') = 'user'
                                     AND json_extract(later.json, '$.from') IS NULL
                                     AND COALESCE(json_extract(later.json, '$.writtenAt') >= json_extract(transcript_item.json, '$.askedAt'), 1)
                                     AND json_extract(later.json, '$.parentId') IS NULL))"
                ),
                "json_set(json, '$.unanswered', json('true'))".to_string(),
            ),
            (format!("{OPEN_PLAN} AND NOT {ANSWERED_BY_MESSAGE}"), format!("json_set(json, '$.status', 'dismissed', '$.actionId', '{nobody}')")),
        ] {
            self.connection.execute(
                &format!("UPDATE transcript_item SET json = {closed} WHERE session_id IN (SELECT id FROM session) AND {open}"),
                [],
            )?;
        }
        self.connection.execute(
            "UPDATE session SET state = 'dormant' WHERE state NOT IN ('dormant','stopped','errored')",
            [],
        )
    }

    pub fn next_seq(&self, session_id: &str) -> rusqlite::Result<i64> {
        self.connection.query_row(
            "SELECT COALESCE((SELECT event_seq FROM transcript_projection WHERE session_id = ?1), 0) + 1",
            [session_id],
            |row| row.get(0),
        )
    }

    /// The notices only this app recorded since the chat's last reset, as
    /// fresh events to append after the next one.
    ///
    /// A reset replaces the transcript with the provider's own record. That
    /// record re-derives what it holds, but not the sign-in, limit and other
    /// notices this app saw happen, nor its own asides. Those are kept: they
    /// are put back at the end of the new transcript, so no reload ever loses
    /// one. A notice the replay itself carried is left to the replay.
    pub fn kept_across_reset(&self, session_id: &str) -> rusqlite::Result<Vec<Event>> {
        let mut statement = self.connection.prepare(
            r#"SELECT json FROM chat_notice
                WHERE session_id=?1 AND replay=0
                  AND seq > COALESCE((SELECT reset_seq FROM transcript_projection WHERE session_id=?1),0)
                ORDER BY seq"#,
        )?;
        let rows = statement
            .query_map([session_id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|json| {
                let mut event: Event = serde_json::from_str(&json).map_err(json_error)?;
                // A copy, not the provider's event: its identity would make the
                // store take it for the original and skip it.
                event.fields.remove("providerEvent");
                event.fields.insert("seq".into(), json!(0));
                Ok(event)
            })
            .collect()
    }

    pub fn chats_told_to_sign_in(&self) -> rusqlite::Result<Vec<String>> {
        let mut statement = self.connection.prepare(
            r#"SELECT DISTINCT session_id FROM chat_notice INDEXED BY chat_notice_by_kind
                WHERE signal_kind='authentication' AND type='provider.message'"#,
        )?;
        let found = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(found)
    }

    /// The chat's notices whose condition still stands: for each condition,
    /// its newest notice, unless that one says it cleared or the agent has
    /// replied since. A reply is the turn going through.
    ///
    /// The same rule the chat draws by (`currentProviderMessages`), read off
    /// the same rows, so the chat's status can never say something its
    /// transcript does not.
    pub fn current_notices(&self, session_id: &str) -> rusqlite::Result<Vec<Value>> {
        Ok(self
            .standing_notices(session_id)?
            .into_iter()
            .map(|(_, _, signal)| signal)
            .collect())
    }

    /// Every chat started here whose usage limit still stands, with the seq
    /// and time of the notice that says so. The chats that resuming after a
    /// limit looks at (`limit_resume.rs`).
    ///
    /// Candidates come off `chat_notice_by_kind`, so the read touches
    /// limit notices alone; each is then checked against the rule `current_notices` uses.
    pub fn standing_usage_limits(&self) -> rusqlite::Result<Vec<StandingLimit>> {
        let mut statement = self.connection.prepare(
            // Only chats with a usage-limit notice after their last reply can
            // have one standing. The test reads the kind index alone, so
            // chats whose limit has passed cost no read of their notices.
            r#"SELECT DISTINCT notice.session_id, session.provider FROM chat_notice AS notice
                JOIN transcript_projection AS chat ON chat.session_id=notice.session_id
                JOIN session ON session.id=notice.session_id
                WHERE notice.signal_kind='usage_limit'
                  AND notice.seq > chat.replied_seq AND notice.seq > chat.reset_seq
                  AND session.origin='app'"#,
        )?;
        let candidates = statement
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut standing = Vec::new();
        for (session_id, provider) in candidates {
            let limit = self
                .standing_notices(&session_id)?
                .into_iter()
                .rfind(|(_, _, signal)| signal["kind"] == "usage_limit");
            if let Some((seq, at, signal)) = limit {
                standing.push(StandingLimit { session_id, provider, seq, at, signal });
            }
        }
        Ok(standing)
    }

    fn standing_notices(&self, session_id: &str) -> rusqlite::Result<Vec<(i64, String, Value)>> {
        let mut statement = self.connection.prepare(
            r#"WITH chat AS (SELECT reset_seq, replied_seq FROM transcript_projection WHERE session_id=?1)
               SELECT notice.seq, notice.at, json_extract(notice.json,'$.signal') FROM chat_notice AS notice, chat
                WHERE notice.session_id=?1 AND notice.seq IN (
                  SELECT MAX(seq) FROM chat_notice
                   WHERE session_id=?1 AND type='provider.message'
                     AND seq > (SELECT reset_seq FROM chat)
                   GROUP BY signal_id)
                  AND notice.phase='active'
                  AND notice.seq > chat.replied_seq
                ORDER BY notice.seq"#,
        )?;
        let rows = statement
            .query_map([session_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(seq, at, json)| Ok((seq, at, serde_json::from_str(&json).map_err(json_error)?)))
            .collect()
    }

    /// Append once across live, replay, and snapshot delivery of one provider event.
    pub fn append_event(&self, event: &Event) -> rusqlite::Result<bool> {
        let owns_transaction = self.connection.is_autocommit();
        if owns_transaction {
            self.connection.execute_batch("BEGIN IMMEDIATE")?;
        }
        let result = self.append_event_in_transaction(event);
        if owns_transaction {
            match result {
                Ok(changed) => {
                    self.connection.execute_batch("COMMIT")?;
                    return Ok(changed);
                }
                Err(error) => {
                    let _ = self.connection.execute_batch("ROLLBACK");
                    return Err(error);
                }
            }
        }
        result
    }

    fn append_event_in_transaction(&self, event: &Event) -> rusqlite::Result<bool> {
        let session_id = event_string(event, "sessionId")?;
        let seq = event
            .fields
            .get("seq")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| rusqlite::Error::InvalidParameterName("event.seq".to_string()))?;
        let at = event_string(event, "at")?;
        let kind = serde_json::to_value(event.kind)
            .map_err(json_error)?
            .as_str()
            .unwrap()
            .to_string();
        let identity = event
            .fields
            .get("providerEvent")
            .and_then(serde_json::Value::as_object);
        let text = |name: &str| identity.and_then(|value| value.get(name)).and_then(Value::as_str);
        // One the provider sent before is not written again.
        if let (Some(provider), Some(thread_id), Some(event_id)) =
            (text("provider"), text("threadId"), text("eventId"))
        {
            let fresh = self
                .connection
                .prepare_cached("INSERT OR IGNORE INTO provider_event VALUES (?1,?2,?3,?4)")?
                .execute(params![session_id, provider, thread_id, event_id])?;
            if fresh == 0 {
                return Ok(false);
            }
        }
        let mut json = serde_json::to_string(event).map_err(json_error)?;
        if carries_images(event.kind) && json.len() > BASE64_KEPT {
            let mut value = serde_json::to_value(event).map_err(json_error)?;
            if scrub_base64(&mut value) > 0 {
                json = serde_json::to_string(&value).map_err(json_error)?;
            }
        }
        self.connection
            .prepare_cached(
                "INSERT INTO transcript_projection (session_id,projected_seq,reset_seq,fold_version,event_seq)
                   VALUES (?1,0,0,?2,?3)
                 ON CONFLICT(session_id) DO UPDATE SET event_seq=MAX(event_seq,excluded.event_seq)",
            )?
            .execute(params![session_id, TRANSCRIPT_FOLD_VERSION, seq])?;
        self.connection
            .prepare_cached(
                "INSERT INTO chat_change (session_id, changed)
                   VALUES (?1, (SELECT COALESCE(MAX(changed),0)+1 FROM chat_change))
                 ON CONFLICT(session_id) DO UPDATE SET changed=excluded.changed",
            )?
            .execute([session_id])?;
        self.file_view_event(session_id, seq, event, &json)?;
        self.keep_what_items_cannot_say(session_id, seq, at, &kind, event, &json)?;
        #[cfg(test)]
        self.connection
            .prepare_cached("INSERT OR REPLACE INTO recorded_event VALUES (?1, ?2, ?3)")?
            .execute(params![session_id, seq, json])?;
        let stored: Event = serde_json::from_str(&json).map_err(json_error)?;
        self.project_appended(session_id, seq, stored)?;
        self.note_the_person_spoke(event, session_id, at)?;
        self.note_the_state_said(event, session_id, seq, at)?;
        Ok(true)
    }

    /// Every event appended to a chat after `since`, as it was stored. Only
    /// tests keep them; the app keeps what each event changed instead.
    #[cfg(test)]
    pub fn recorded_events(&self, session_id: &str, since: i64) -> rusqlite::Result<Vec<Event>> {
        let rows: Vec<(i64, String)> = self
            .connection
            .prepare_cached("SELECT seq, json FROM recorded_event WHERE session_id=?1 AND seq>?2 ORDER BY seq")?
            .query_map(params![session_id, since], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        rows.into_iter()
            .map(|(seq, json)| {
                let mut event: Event = serde_json::from_str(&json).map_err(json_error)?;
                event.fields.insert("seq".to_string(), json!(seq));
                super::wire::bound_event(&mut event);
                Ok(event)
            })
            .collect()
    }

    /// The same, under the name the tests were written with.
    #[cfg(test)]
    pub fn events_since(&self, session_id: &str, since: i64) -> rusqlite::Result<Vec<Event>> {
        self.recorded_events(session_id, since)
    }

    /// What the chat's items cannot answer, kept as the event arrives: its
    /// notices, a call's whole input and output, its counts and its last
    /// reply.
    fn keep_what_items_cannot_say(
        &self,
        session_id: &str,
        seq: i64,
        at: &str,
        kind: &str,
        event: &Event,
        json: &str,
    ) -> rusqlite::Result<()> {
        let field = |name: &str| event.fields.get(name);
        let text = |name: &str| field(name).and_then(Value::as_str);
        let count = |column: &str| -> rusqlite::Result<()> {
            self.connection
                .prepare_cached(&format!(
                    "UPDATE transcript_projection SET {column}={column}+1 WHERE session_id=?1"
                ))?
                .execute([session_id])?;
            Ok(())
        };
        let detail = |column: &str, value: String, only_if_empty: bool| -> rusqlite::Result<()> {
            let Some(call) = text("toolCallId") else {
                return Ok(());
            };
            self.connection
                .prepare_cached(&format!(
                    "INSERT INTO tool_detail (session_id, tool_call_id, {column}) VALUES (?1,?2,?3)
                     ON CONFLICT(session_id, tool_call_id) DO UPDATE SET {column}=excluded.{column}
                     {}",
                    if only_if_empty { format!("WHERE tool_detail.{column} IS NULL") } else { String::new() }
                ))?
                .execute(params![session_id, call, value])?;
            Ok(())
        };
        let stored: Value = serde_json::from_str(json).map_err(json_error)?;
        match event.kind {
            EventKind::ProviderMessage | EventKind::Notice => {
                let signal = &stored["signal"];
                let replay = stored["providerEvent"]["delivery"] == "replay";
                self.connection
                    .prepare_cached(
                        "INSERT OR REPLACE INTO chat_notice
                           (session_id, seq, at, type, signal_id, signal_kind, phase, replay, json)
                         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    )?
                    .execute(params![
                        session_id,
                        seq,
                        at,
                        kind,
                        signal["id"].as_str(),
                        signal["kind"].as_str(),
                        signal["phase"].as_str(),
                        replay,
                        json
                    ])?;
            }
            EventKind::ToolStarted => {
                if stored["input"].is_object() {
                    detail("input", stored["input"].to_string(), false)?;
                }
            }
            EventKind::ToolCompleted => {
                detail("output", stored["output"].to_string(), false)?;
                if let Some(file) = text("backgroundOutput") {
                    detail("background_output", file.to_string(), false)?;
                }
            }
            EventKind::ToolProgress if stored["output"].is_string() => {
                detail("output", stored["output"].to_string(), true)?
            }
            EventKind::Diff => detail(
                "diff",
                json!({"path":stored["path"],"before":stored["before"],"after":stored["after"],
                       "line":stored.get("line").cloned().unwrap_or(Value::Null)})
                .to_string(),
                false,
            )?,
            _ => {}
        }
        if matches!(kind, "message.started" | "tool.started" | "notice") {
            count("entries")?;
        }
        if matches!(
            kind,
            "message.started" | "tool.started" | "note" | "ask.permission" | "notice" | "agent.started"
        ) {
            count("timeline")?;
        }
        match event.kind {
            EventKind::ToolStarted => count("tool_calls")?,
            EventKind::AgentStarted => count("subagents")?,
            EventKind::Note if text("kind") == Some(COMPACTED) => count("forgettings")?,
            EventKind::MessageCompleted => {
                let assistant = match text("messageId") {
                    Some(id) => self
                        .connection
                        .prepare_cached(
                            "SELECT 1 FROM transcript_item WHERE session_id=?1 AND item_key=?2
                               AND json_extract(json,'$.role')='assistant'",
                        )?
                        .exists(params![session_id, format!("message:{id}")])?,
                    None => false,
                };
                if assistant {
                    count("turns")?;
                }
            }
            EventKind::MessageStarted
                if text("role") == Some("assistant") && field("parentToolCallId").is_none_or(Value::is_null) =>
            {
                self.connection
                    .prepare_cached("UPDATE transcript_projection SET replied_seq=?2 WHERE session_id=?1")?
                    .execute(params![session_id, seq])?;
            }
            _ => {}
        }
        Ok(())
    }

    /// What a chat's newest `session.state` event says, kept on the chat's
    /// own row: the state, its label, detail and call, and since when the
    /// chat has been in that state under that label.
    ///
    /// The sweep asks which chats are mid-turn every five seconds and every
    /// window asks every chat's activity when it opens. Answering from the
    /// events meant a seek per chat into a table of millions of rows: on the
    /// owner's 20 GB store 117 MB from the disk at every start for the first
    /// and 792 MB for the second. The row is in a table both read anyway.
    fn note_the_state_said(&self, event: &Event, session_id: &str, seq: i64, at: &str) -> rusqlite::Result<()> {
        if event.kind != EventKind::SessionState {
            return Ok(());
        }
        let text = |name: &str| event.fields.get(name).and_then(Value::as_str);
        let call = event.fields.get("call").filter(|call| !call.is_null()).map(Value::to_string);
        self.connection
            .prepare_cached(
                "UPDATE session SET
                   said_since = CASE WHEN said_state IS ?1 AND COALESCE(said_label,'') = ?2
                                     THEN COALESCE(said_since, ?5) ELSE ?5 END,
                   said_state = ?1, said_label = ?2, said_detail = ?3, said_call = ?4, said_state_seq = ?6
                 WHERE id = ?7 AND COALESCE(said_state_seq, 0) <= ?6",
            )?
            .execute(params![
                text("state"),
                text("label").unwrap_or(""),
                text("detail").unwrap_or(""),
                call,
                at,
                seq,
                session_id
            ])?;
        Ok(())
    }

    /// The list's own clock, kept by the one event that moves it.
    ///
    /// `last_spoke_at` is when the USER last spoke, which is what the chat
    /// list is ordered and dated by (bw-zhs9). Until now only a message sent
    /// from this app wrote it, so a chat worked in elsewhere had its clock
    /// carried by the live stream alone: the row showed the right minute until
    /// anything re-read the database, and then went back to the turn before —
    /// the manager, watching a chat they were typing in from a terminal, saw its
    /// time jump backwards the moment they opened it.
    ///
    /// Forwards only. A chat is replayed from its record on every cold open,
    /// and its whole past goes through here; the last thing they said is the
    /// latest of them, never the earliest (bw-t26l.22).
    fn note_the_person_spoke(
        &self,
        event: &Event,
        session_id: &str,
        at: &str,
    ) -> rusqlite::Result<()> {
        if event.kind != EventKind::MessageStarted
            || event.fields.get("role").and_then(Value::as_str) != Some("user")
        {
            return Ok(());
        }
        // Replay is not speech. A chat read back from its record — or from an
        // ACP `session/load`, whose updates carry no timestamp at all and are
        // stamped with the record's file clock — would otherwise report that
        // every old message in it was spoken at the moment it was read, which
        // is the very fault this exists to fix, pointing the other way.
        if event
            .fields
            .get("providerEvent")
            .and_then(|provider| provider.get("delivery"))
            .and_then(Value::as_str)
            == Some("replay")
        {
            return Ok(());
        }
        self.connection
            .prepare_cached(
                "UPDATE session SET last_spoke_at = ?1
                   WHERE id = ?2 AND (last_spoke_at IS NULL OR last_spoke_at < ?1)",
            )?
            .execute(params![at, session_id])?;
        Ok(())
    }

    /// Group a replay import into one SQLite commit. The chat actor remains
    /// the sole connection owner, so no other command can observe the batch
    /// until `commit_event_batch` returns.
    pub fn begin_event_batch(&self) -> rusqlite::Result<()> {
        self.connection.execute_batch("BEGIN IMMEDIATE")?;
        *self.growing_at_batch.borrow_mut() = Some(self.growing.borrow().clone());
        Ok(())
    }

    pub fn commit_event_batch(&self) -> rusqlite::Result<()> {
        self.connection.execute_batch("COMMIT")?;
        self.growing_at_batch.borrow_mut().take();
        Ok(())
    }

    pub fn rollback_event_batch(&self) {
        let _ = self.connection.execute_batch("ROLLBACK");
        if let Some(growing) = self.growing_at_batch.borrow_mut().take() {
            *self.growing.borrow_mut() = growing;
        }
        self.agents_folded.borrow_mut().clear();
        self.agent_states_seen.borrow_mut().clear();
        self.projected_agents.borrow_mut().clear();
    }

    /// What the chat's subagents have done so far, as the lifecycle edges that
    /// say it: each one's start, then its finish or its latest totals. Used
    /// once to restore finished subagents before accepting a new live subagent
    /// signal after a process restart.
    pub fn agent_lifecycle_events(&self, session_id: &str) -> rusqlite::Result<Vec<Event>> {
        let mut events = Vec::new();
        for agent in self.projected_agents_without_ensuring(session_id)? {
            let id = agent["id"].clone();
            let totals = |kind: &str| {
                json!({"type": kind, "sessionId": session_id, "seq": 0, "at": "",
                       "agentId": id, "seconds": agent["seconds"], "tokens": agent["tokens"],
                       "calls": agent["calls"], "state": agent["state"]})
            };
            let mut edges = vec![json!({"type": "agent.started", "sessionId": session_id, "seq": 0,
                                        "at": "", "agentId": id})];
            edges.push(totals(if agent_is_finished(&agent) { "agent.finished" } else { "agent.progress" }));
            for edge in edges {
                events.push(serde_json::from_value(edge).map_err(json_error)?);
            }
        }
        Ok(events)
    }

    /// How many entries the chat has: its messages, calls and notices.
    pub fn event_count(&self, session_id: &str) -> rusqlite::Result<i64> {
        self.projection_number(session_id, "entries")
    }

    fn projection_number(&self, session_id: &str, column: &str) -> rusqlite::Result<i64> {
        Ok(self
            .connection
            .prepare_cached(&format!("SELECT {column} FROM transcript_projection WHERE session_id=?1"))?
            .query_row([session_id], |row| row.get(0))
            .optional()?
            .unwrap_or_default())
    }

    pub fn session_activity(&self, session_id: &str) -> rusqlite::Result<SessionActivity> {
        let said: Option<(Option<String>, String, Option<String>)> = self
            .connection
            .prepare_cached("SELECT said_state, COALESCE(said_label,''), said_since FROM session WHERE id=?1")?
            .query_row([session_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .optional()?;
        let Some((Some(state), label, since)) = said else {
            return Ok(SessionActivity { label: String::new(), detail: String::new(), call: Value::Null, busy_since: None });
        };
        let counting = matches!(
            state.as_str(),
            "starting" | "thinking" | "streaming" | "running_tool" | "waiting_for_agents" | "waiting_permission"
        );
        Ok(SessionActivity {
            label: if state == "dormant" { String::new() } else { label },
            // Read by the caller that has the row in front of it.
            detail: String::new(),
            call: Value::Null,
            busy_since: if counting { since } else { None },
        })
    }

    pub fn latest_state_seq(&self, session_id: &str) -> rusqlite::Result<Option<i64>> {
        Ok(self
            .connection
            .prepare_cached("SELECT said_state_seq FROM session WHERE id=?1")?
            .query_row([session_id], |row| row.get(0))
            .optional()?
            .flatten())
    }

    pub fn session_status(&self, session_id: &str) -> rusqlite::Result<Option<Value>> {
        self.connection
            .prepare_cached("SELECT json FROM view_event WHERE session_id=?1 AND slot='session.state'")?
            .query_row([session_id], |row| row.get::<_, String>(0))
            .optional()?
            .map(|json| serde_json::from_str(&json).map_err(json_error))
            .transpose()
    }
    /// The activity of every chat that ever reported one.
    ///
    /// This is the query behind every chat-list snapshot, so it is asked on
    /// every socket open and again whenever a live feed falls behind. It is
    /// answered from the chats' own rows (`note_the_state_said`) and reads no
    /// event. It used to read them: first the whole event table (bw-uxoe),
    /// then every state row ever stored, then the newest state row of each
    /// chat, which was still a seek per chat into the largest table for every
    /// connection that was asked.
    pub fn session_activities(&self) -> rusqlite::Result<HashMap<String, SessionActivity>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT id, said_state, COALESCE(said_label,''), COALESCE(said_detail,''), \
                    COALESCE(said_call,''), said_since \
               FROM session WHERE said_state IS NOT NULL",
        )?;
        let found = statement
            .query_map([], |row| {
                let state: String = row.get(1)?;
                let label: String = row.get(2)?;
                let counting = matches!(
                    state.as_str(),
                    "starting" | "thinking" | "streaming" | "running_tool" | "waiting_for_agents" | "waiting_permission"
                );
                let activity = if counting {
                    SessionActivity {
                        label,
                        detail: row.get(3)?,
                        call: serde_json::from_str(&row.get::<_, String>(4)?).unwrap_or(Value::Null),
                        busy_since: row.get(5)?,
                    }
                } else {
                    SessionActivity {
                        label: if state == "dormant" { String::new() } else { label },
                        detail: String::new(),
                        call: Value::Null,
                        busy_since: None,
                    }
                };
                Ok((row.get(0)?, activity))
            })?
            .collect();
        found
    }

    pub fn token_stats(&self, session_id: &str) -> rusqlite::Result<TokenStats> {
        let counts: Option<(i64, i64, i64, i64)> = self
            .connection
            .prepare_cached(
                "SELECT turns, tool_calls, subagents, forgettings FROM transcript_projection WHERE session_id=?1",
            )?
            .query_row([session_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
            .optional()?;
        let (turns, tool_calls, subagent_count, forgettings) = counts.unwrap_or_default();
        let cost = self
            .connection
            .prepare_cached("SELECT json_extract(json,'$.cost') FROM view_event WHERE session_id=?1 AND slot='cost:tokens'")?
            .query_row([session_id], |row| row.get::<_, String>(0))
            .optional()?
            .and_then(|text| serde_json::from_str(&text).ok());
        Ok(TokenStats { turns, tool_calls, forgettings, subagent_count, cost })
    }
    pub fn timeline_count(&self, session_id: &str) -> rusqlite::Result<i64> {
        self.projection_number(session_id, "timeline")
    }
    pub fn followed_to(&self, session_id: &str) -> rusqlite::Result<Option<i64>> {
        let found = self
            .connection
            .query_row("SELECT provider,imported_recipe,followed_to FROM session WHERE id=?1", [session_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?, row.get(2)?))
            })
            .optional()?;
        // A byte that an older version counted to is not one to read on from.
        Ok(found.and_then(|(provider, version, to)| (version? >= records::version(&provider)).then_some(to)?))
    }
    pub fn imported_by(&self, session_id: &str) -> rusqlite::Result<Option<i64>> {
        self.connection.query_row(
            "SELECT CASE WHEN imported_recipe IS NOT NULL THEN imported_recipe WHEN imported_at IS NOT NULL THEN 0 ELSE NULL END FROM session WHERE id=?1",
            [session_id],
            |row| row.get(0),
        ).optional().map(Option::flatten)
    }
    pub fn mark_imported(&self, session_id: &str) -> rusqlite::Result<usize> {
        let provider = self.connection.query_row("SELECT provider FROM session WHERE id=?1", [session_id], |row| row.get::<_, String>(0)).optional()?;
        let Some(provider) = provider else { return Ok(0) };
        self.connection.execute(
            "UPDATE session SET imported_at=?1,imported_recipe=?2,followed_to=NULL,followed_drawn=NULL WHERE id=?3",
            rusqlite::params![chrono::Utc::now().to_rfc3339(), records::version(&provider), session_id],
        )
    }
    /// Where the outside follower has read to, and NOTHING about whether this
    /// chat's own history was ever read in.
    ///
    /// It used to say both. The follower starts at the end of the record — the
    /// import is what puts everything before that on the page — and it wrote
    /// that cursor down as an import of its own. A chat whose import is slow
    /// was therefore marked imported milliseconds after it was opened, and the
    /// import that followed found the work already claimed and left. Every
    /// external chat read through ACP `session/load` opened blank: the adapter
    /// takes seconds to start, and the follower needs four milliseconds
    /// (measured 2026-09-03, bw-t26l.20). Only `mark_imported` says imported.
    pub fn remember_followed(&self, session_id: &str, at: i64) -> rusqlite::Result<usize> {
        self.connection.execute(
            "UPDATE session SET followed_to=?1,followed_drawn=0 WHERE id=?2",
            rusqlite::params![at, session_id],
        )
    }
    /// Mark a chat as run by a driver of this process from one byte of its
    /// record on. A mark already there stays: it is the start of a stretch
    /// not handed back yet.
    pub fn begin_driving(&self, session_id: &str, from: i64) -> rusqlite::Result<usize> {
        self.connection.execute(
            "UPDATE session SET driven_from=COALESCE(driven_from,?1) WHERE id=?2",
            rusqlite::params![from, session_id],
        )
    }
    /// The chat's driven stretch has been handed back.
    pub fn end_driving(&self, session_id: &str) -> rusqlite::Result<usize> {
        self.connection
            .execute("UPDATE session SET driven_from=NULL WHERE id=?1", [session_id])
    }
    /// Where the chat's driven stretch began, if it has one not handed back.
    pub fn driven_from(&self, session_id: &str) -> rusqlite::Result<Option<i64>> {
        self.connection
            .query_row("SELECT driven_from FROM session WHERE id=?1", [session_id], |row| row.get(0))
            .optional()
            .map(Option::flatten)
    }
    /// Every chat still marked as driven. Read once at start, when no driver
    /// of this process can be running any of them.
    pub fn still_driving(&self) -> rusqlite::Result<Vec<String>> {
        let mut statement = self
            .connection
            .prepare("SELECT id FROM session WHERE driven_from IS NOT NULL")?;
        let ids = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>();
        ids
    }
    /// Whether the transcript of chat `session_id` holds the message `message_id`.
    pub fn has_message(&self, session_id: &str, message_id: &str) -> rusqlite::Result<bool> {
        self.connection
            .prepare_cached("SELECT 1 FROM transcript_item WHERE session_id = ?1 AND item_key = ?2")?
            .exists(params![session_id, format!("message:{message_id}")])
    }

    /// The questions chat `session_id` asked that the user has not answered,
    /// oldest first, as their cards.
    pub fn open_questions(&self, session_id: &str) -> rusqlite::Result<Vec<Value>> {
        self.open_cards(session_id, OPEN_QUESTION)
    }

    /// The permissions and plans that wait for the user in chat `session_id`.
    pub fn open_approvals(&self, session_id: &str) -> rusqlite::Result<Vec<Value>> {
        let mut cards = self.open_cards(session_id, OPEN_ASK)?;
        cards.extend(self.open_cards(session_id, OPEN_PLAN)?);
        Ok(cards)
    }

    fn open_cards(&self, session_id: &str, open: &str) -> rusqlite::Result<Vec<Value>> {
        let cards = self
            .connection
            .prepare_cached(&format!("SELECT json FROM transcript_item WHERE session_id = ?1 AND {open} ORDER BY position"))?
            .query_map([session_id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(cards.iter().filter_map(|card| serde_json::from_str(card).ok()).collect())
    }

    /// The tool calls this chat started since its transcript last began and
    /// never reported the end of.
    pub fn unfinished_tools(&self, session_id: &str) -> rusqlite::Result<Vec<String>> {
        let mut statement = self.connection.prepare(UNFINISHED_TOOLS_SQL)?;
        let calls = statement
            .query_map([session_id], |row| row.get::<_, Option<String>>(0))?
            .filter_map(|call| call.transpose())
            .collect::<rusqlite::Result<Vec<String>>>();
        calls
    }
    pub fn was_driven_here(&self, session_id: &str) -> rusqlite::Result<bool> {
        self.connection
            .prepare_cached("SELECT 1 FROM view_event WHERE session_id=?1 AND slot='session.started:driven'")?
            .exists([session_id])
    }

    /// Events needed to rebuild only the non-transcript portion of a view.
    /// Transcript rows and agents already live in indexed projection tables;
    /// replaying their raw deltas here defeats on-demand history loading.
    pub fn view_events(&self, session_id: &str) -> rusqlite::Result<Vec<Event>> {
        let rows: Vec<(i64, String)> = self
            .connection
            .prepare_cached("SELECT DISTINCT seq, json FROM view_event WHERE session_id = ?1 AND seq > 0 ORDER BY seq")?
            .query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        rows.into_iter().map(|row| {
            let (seq, json): (i64, String) = row;
            let mut event: Event = serde_json::from_str(&json).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    1,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })?;
            event
                .fields
                .insert("seq".to_string(), serde_json::json!(seq));
            super::wire::bound_event(&mut event);
            Ok(event)
        })
        .collect()
    }

    /// File `event` under each slot of the chat's view it sets, unless a
    /// newer event already holds that slot.
    fn file_view_event(&self, session_id: &str, seq: i64, event: &Event, json: &str) -> rusqlite::Result<()> {
        let slots = view_slots(event);
        if slots.is_empty() {
            return Ok(());
        }
        let mut file = self.connection.prepare_cached(
            "INSERT INTO view_event (session_id, slot, seq, json) VALUES (?1,?2,?3,?4)
             ON CONFLICT(session_id, slot) DO UPDATE SET seq = excluded.seq, json = excluded.json
               WHERE excluded.seq > view_event.seq",
        )?;
        for slot in slots {
            file.execute(params![session_id, slot, seq, json])?;
        }
        Ok(())
    }

    /// Durable values selected for provider-owned config options.
    ///
    /// The provider's available options are deliberately absent: they are a
    /// property of the installed provider and live only in the database actor.
    /// A reconnect uses these value-only patches to restore the chat's choices
    /// onto the provider's newly advertised definitions.
    pub fn steering_menu(&self, session_id: &str) -> rusqlite::Result<Value> {
        let mut selected = HashMap::<String, Value>::new();
        let mut title = None;
        let mut statement = self.connection.prepare(
            r#"SELECT DISTINCT seq, json FROM view_event
               WHERE session_id=?1 AND slot >= 'pin:' AND slot < 'pin;'
               ORDER BY seq DESC"#,
        )?;
        let rows = statement.query_map([session_id], |row| row.get::<_, String>(1))?;
        for row in rows {
            let event: Value = serde_json::from_str(&row?).map_err(json_error)?;
            if title.is_none() {
                title = explicit_title_from_event(&event).map(str::to_string);
            }
            for patch in event["configOptions"].as_array().into_iter().flatten() {
                if let Some(id) = patch["id"].as_str() {
                    selected
                        .entry(id.to_string())
                        .or_insert_with(|| patch["currentValue"].clone());
                }
            }
        }
        let mut options = selected
            .into_iter()
            .map(|(id, current)| json!({"id": id, "currentValue": current}))
            .collect::<Vec<_>>();
        options.sort_by(|left, right| left["id"].as_str().cmp(&right["id"].as_str()));
        let mut answer = json!({"configOptions": options});
        if let Some(title) = title {
            answer["title"] = json!(title);
        }
        Ok(answer)
    }

    /// Write down what a chat's provider just offered, for the stopped chats
    /// of the same provider account that cannot ask it (bw-y5dc.1).
    ///
    /// The provider's `/` commands are kept for each folder apart, since a
    /// project's worktrees can each hold commands of their own, and a menu
    /// that names none -- one sent before the adapter announced them -- keeps
    /// the ones already written (bw-zldt.2).
    pub fn remember_provider_catalogue(&self, session_id: &str, menu: &Value) -> rusqlite::Result<()> {
        let Some(session) = self.get_session(session_id)? else {
            return Ok(());
        };
        let installed = super::provider_build::current(&session.provider);
        let build = menu[CATALOGUE_BUILD].as_str().map(str::to_string).or_else(|| installed.clone());
        // An agent started before a CLI update goes on announcing the old
        // CLI's lists. They must not replace what the installed one told.
        if build != installed
            && self.stored_catalogue(&session)?.is_some_and(|kept| kept[CATALOGUE_BUILD].as_str() == installed.as_deref())
        {
            return Ok(());
        }
        self.remember_catalogue_from(&session, menu, build.as_deref())
    }

    /// The catalogue a menu told, kept with the CLI build that told it, so a
    /// catalogue from before a CLI update is known to be stale.
    pub fn remember_catalogue_from(&self, session: &Session, menu: &Value, build: Option<&str>) -> rusqlite::Result<()> {
        let session = session.clone();
        let kept = self.stored_catalogue(&session)?.unwrap_or_default();
        // A list a menu leaves empty is kept from before. An imported chat's
        // menu names no models, and once it was written over the catalogue
        // every stopped chat on that account lost its model and effort lists
        // (bw-2m8so.1).
        let mut catalogue = PROVIDER_CATALOGUE_FIELDS
            .iter()
            .filter_map(|field| {
                let said = |source: &Value| source.get(*field).filter(|value| !value.is_null() && value.as_array().is_none_or(|list| !list.is_empty())).cloned();
                said(menu).or_else(|| said(&kept)).map(|value| ((*field).to_string(), value))
            })
            .collect::<serde_json::Map<_, _>>();
        let mut folders = kept.get(COMMANDS_BY_FOLDER).and_then(Value::as_object).cloned().unwrap_or_default();
        let commands = native_commands(menu);
        if !commands.is_empty() {
            folders.insert(session.cwd.clone(), Value::Array(commands));
        }
        if !folders.is_empty() {
            catalogue.insert(COMMANDS_BY_FOLDER.into(), Value::Object(folders));
        }
        if let Some(build) = build {
            catalogue.insert(CATALOGUE_BUILD.into(), Value::String(build.to_string()));
        }
        let at = menu["at"].as_str().map(str::to_string).unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
        self.connection.execute(
            "INSERT INTO provider_catalogue (provider, profile, project_id, project_path, at, json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (provider, profile, project_id, project_path)
             DO UPDATE SET at = excluded.at, json = excluded.json",
            params![
                session.provider,
                session.profile.unwrap_or_default(),
                session.project_id,
                session.project_path,
                at,
                Value::Object(catalogue).to_string(),
            ],
        )?;
        Ok(())
    }

    /// What this chat's provider account last offered in this chat's project,
    /// with the `/` commands it offered in this chat's folder.
    pub fn provider_catalogue(&self, session_id: &str) -> rusqlite::Result<Option<Value>> {
        let Some(session) = self.get_session(session_id)? else {
            return Ok(None);
        };
        Ok(self.stored_catalogue(&session)?.map(|mut catalogue| {
            let commands = catalogue
                .as_object_mut()
                .and_then(|fields| fields.remove(COMMANDS_BY_FOLDER))
                .and_then(|mut folders| folders.get_mut(&session.cwd).map(Value::take));
            if let (Some(commands), Some(fields)) = (commands, catalogue.as_object_mut()) {
                fields.insert("commands".into(), commands);
            }
            catalogue
        }))
    }

    /// The models and efforts a provider account last offered, for a screen
    /// that sets a default before any chat runs: what it offered in this
    /// folder if a chat there has run, else what it offered most recently
    /// anywhere. Also the CLI build that told it, when that was recorded.
    pub fn account_lists(&self, provider: &str, profile: &str, project_path: &str) -> rusqlite::Result<Option<(Value, Option<String>)>> {
        self.connection
            .query_row(
                "SELECT json FROM provider_catalogue WHERE provider = ?1 AND profile = ?2
                 ORDER BY (project_path = ?3) DESC, at DESC LIMIT 1",
                params![provider, profile, project_path],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(|json| serde_json::from_str::<Value>(&json).map_err(json_error))
            .transpose()
            .map(|catalogue| {
                catalogue.map(|catalogue| {
                    let build = catalogue[CATALOGUE_BUILD].as_str().map(str::to_string);
                    (json!({"models": catalogue["models"], "efforts": catalogue["efforts"]}), build)
                })
            })
    }

    /// Whether this chat's account and project catalogue was told by a CLI
    /// build other than `current`, the one installed now. A catalogue kept
    /// before builds were recorded counts as stale, so it is asked for once.
    /// Nothing is stale when the CLI is not found, or when nothing was kept.
    pub fn catalogue_is_stale(&self, session_id: &str, current: Option<&str>) -> rusqlite::Result<bool> {
        let (Some(current), Some(session)) = (current, self.get_session(session_id)?) else {
            return Ok(false);
        };
        Ok(self
            .stored_catalogue(&session)?
            .is_some_and(|catalogue| catalogue[CATALOGUE_BUILD].as_str() != Some(current)))
    }

    /// When this chat's account and project catalogue was last told.
    pub fn catalogue_told_at(&self, session: &Session) -> rusqlite::Result<Option<String>> {
        self.connection
            .query_row(
                "SELECT at FROM provider_catalogue
                 WHERE provider = ?1 AND profile = ?2 AND project_id = ?3 AND project_path = ?4",
                params![
                    session.provider,
                    session.profile.as_deref().unwrap_or_default(),
                    session.project_id,
                    session.project_path,
                ],
                |row| row.get::<_, String>(0),
            )
            .optional()
    }

    fn stored_catalogue(&self, session: &Session) -> rusqlite::Result<Option<Value>> {
        self.connection
            .query_row(
                "SELECT json FROM provider_catalogue
                 WHERE provider = ?1 AND profile = ?2 AND project_id = ?3 AND project_path = ?4",
                params![
                    session.provider,
                    session.profile.as_deref().unwrap_or_default(),
                    session.project_id,
                    session.project_path,
                ],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(|json| serde_json::from_str(&json).map_err(json_error))
            .transpose()
    }

    /// The title the user explicitly chose, distinct from the provider's
    /// generated session title. Old rename events predate `titleSource`; their
    /// exact app-written shape remains recognizable so the first shipped
    /// version of Rename is repaired on upgrade rather than asking for another
    /// rename.
    pub(crate) fn explicit_title(&self, session_id: &str) -> rusqlite::Result<Option<String>> {
        let mut statement = self.connection.prepare(
            "SELECT json FROM view_event WHERE session_id=?1 AND slot='pin:title'",
        )?;
        let rows = statement.query_map([session_id], |row| row.get::<_, String>(0))?;
        for row in rows {
            let event: Value = serde_json::from_str(&row?).map_err(json_error)?;
            if let Some(title) = explicit_title_from_event(&event) {
                return Ok(Some(title.to_string()));
            }
        }
        Ok(None)
    }

    pub fn open_message(
        &self,
        session_id: &str,
        message_id: &str,
        role: &str,
        at: &str,
    ) -> rusqlite::Result<()> {
        self.connection
            .prepare_cached("INSERT OR IGNORE INTO message (session_id, message_id, role, text, at) VALUES (?1,?2,?3,'',?4)")?
            .execute(params![session_id, message_id, role, at])?;
        // An agent's reply arrives as thousands of deltas and is buffered in
        // memory (`grow_message`). A user message is stored at once: it is a
        // single piece, and it is read back as soon as it is sent.
        if role == "assistant" && !self.reader {
            self.growing.borrow_mut().insert(
                (session_id.to_string(), message_id.to_string()),
                Growing { text: String::new(), stored_at: std::time::Instant::now() },
            );
        }
        Ok(())
    }

    /// Add a piece to a message.
    ///
    /// A delta of a reply opened by this process is buffered, and the stored
    /// message is rewritten at most every `GROWN_WAITS` or `GROWN_MAX_BYTES` bytes,
    /// when anything else happens in the chat (`store_grown`) and before the
    /// messages are read here.
    pub fn grow_message(
        &self,
        session_id: &str,
        message_id: &str,
        text: &str,
    ) -> rusqlite::Result<()> {
        let key = (session_id.to_string(), message_id.to_string());
        let mut growing = self.growing.borrow_mut();
        let Some(buffered) = growing.get_mut(&key) else {
            return self.add_to_message(session_id, message_id, text);
        };
        buffered.text.push_str(text);
        if buffered.text.len() < GROWN_MAX_BYTES && buffered.stored_at.elapsed() < GROWN_WAITS {
            return Ok(());
        }
        let text = std::mem::take(&mut buffered.text);
        buffered.stored_at = std::time::Instant::now();
        drop(growing);
        self.add_to_message(session_id, message_id, &text)
    }

    fn add_to_message(&self, session_id: &str, message_id: &str, text: &str) -> rusqlite::Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        self.connection
            .prepare_cached("UPDATE message SET text = text || ?1 WHERE session_id = ?2 AND message_id = ?3")?
            .execute(params![text, session_id, message_id])?;
        Ok(())
    }

    /// Store the buffered text of a chat's streamed replies and stop buffering them:
    /// something other than a piece of text happened in the chat, so its
    /// replies so far are complete. `None` is every chat.
    pub fn store_grown(&self, session_id: Option<&str>) -> rusqlite::Result<()> {
        if self.growing.borrow().is_empty() {
            return Ok(());
        }
        let ended: Vec<_> = {
            let mut growing = self.growing.borrow_mut();
            let keys: Vec<_> = growing
                .keys()
                .filter(|(session, _)| session_id.is_none_or(|id| id == session))
                .cloned()
                .collect();
            keys.into_iter().filter_map(|key| growing.remove(&key).map(|buffered| (key, buffered))).collect()
        };
        for ((session, message), buffered) in ended {
            self.add_to_message(&session, &message, &buffered.text)?;
        }
        Ok(())
    }

    /// Store all buffered text and keep buffering: the messages are about to be
    /// read on this connection.
    fn store_grown_now(&self) -> rusqlite::Result<()> {
        if self.growing.borrow().is_empty() {
            return Ok(());
        }
        let buffered: Vec<_> = self
            .growing
            .borrow_mut()
            .iter_mut()
            .filter(|(_, buffered)| !buffered.text.is_empty())
            .map(|(key, buffered)| {
                buffered.stored_at = std::time::Instant::now();
                (key.clone(), std::mem::take(&mut buffered.text))
            })
            .collect();
        for ((session, message), text) in buffered {
            self.add_to_message(&session, &message, &text)?;
        }
        Ok(())
    }

    /// Store what has waited `GROWN_WAITS`, so a reply that stopped arriving
    /// part way is not buffered indefinitely. The replies stay buffered.
    pub fn store_grown_that_waited(&self) -> rusqlite::Result<()> {
        if self.growing.borrow().is_empty() {
            return Ok(());
        }
        let waited: Vec<_> = self
            .growing
            .borrow_mut()
            .iter_mut()
            .filter(|(_, buffered)| {
                !buffered.text.is_empty() && buffered.stored_at.elapsed() >= GROWN_WAITS
            })
            .map(|(key, buffered)| {
                buffered.stored_at = std::time::Instant::now();
                (key.clone(), std::mem::take(&mut buffered.text))
            })
            .collect();
        for ((session, message), text) in waited {
            self.add_to_message(&session, &message, &text)?;
        }
        Ok(())
    }

    pub fn retract_message(&self, session_id: &str, message_id: &str) -> rusqlite::Result<()> {
        self.growing.borrow_mut().remove(&(session_id.to_string(), message_id.to_string()));
        self.connection.execute(
            "DELETE FROM message WHERE session_id = ?1 AND message_id = ?2",
            params![session_id, message_id],
        )?;
        Ok(())
    }

    /**
     * Queue a message the user sent while the agent was running a turn,
     * instead of interrupting the turn.
     *
     * Queued messages belong to the user, not the provider: they are stored
     * here rather than in the event stream so they survive a reload and a
     * restart, and every window showing the chat sees the same queue. A
     * queued message becomes an ordinary message only when it is sent, either
     * when the turn ends or when the user sends it immediately.
     *
     * The `sending` column prevents double sends. Two drains can check the
     * same chat at the same moment (the five-second sweep and the event that
     * ended the turn), and both would otherwise take the same message and send
     * it twice. Taking a message is a conditional update, so exactly one of
     * them gets it, and a failed send puts it back (bw-r54j.2).
     */
    pub fn queue_message(
        &self,
        session_id: &str,
        id: &str,
        text: &str,
        images: &Value,
        parts: Option<&Value>,
        from: Option<&Value>,
        at: &str,
    ) -> rusqlite::Result<Value> {
        let position: i64 = self
            .connection
            .query_row(
                "SELECT COALESCE(MAX(position), 0) + 1 FROM queued_message WHERE session_id = ?1",
                params![session_id],
                |row| row.get(0),
            )
            .unwrap_or(1);
        self.connection.prepare_cached(
            "INSERT INTO queued_message (id, session_id, position, text, images, parts, queued_at, sending, origin)
             VALUES (?1,?2,?3,?4,?5,?6,?7,0,?8)",
        )?.execute(params![
            id,
            session_id,
            position,
            text,
            images.to_string(),
            parts.map(Value::to_string),
            at,
            from.map(Value::to_string)
        ])?;
        Ok(queued_row(id, session_id, text, images.clone(), parts.cloned(), from.cloned(), at, false))
    }

    /// Every queued message of this chat, oldest first.
    pub fn queued_messages(&self, session_id: &str) -> rusqlite::Result<Vec<Value>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT id, text, images, parts, queued_at, pushed, origin FROM queued_message
             WHERE session_id = ?1 ORDER BY position",
        )?;
        let rows = statement.query_map(params![session_id], |row| {
            let id: String = row.get(0)?;
            let text: String = row.get(1)?;
            let images: String = row.get(2)?;
            let parts: Option<String> = row.get(3)?;
            let at: String = row.get(4)?;
            let pushed: bool = row.get(5)?;
            let from: Option<String> = row.get(6)?;
            Ok(queued_row(
                &id,
                session_id,
                &text,
                serde_json::from_str(&images).unwrap_or_else(|_| json!([])),
                parts.and_then(|parts| serde_json::from_str(&parts).ok()),
                from.and_then(|from| serde_json::from_str(&from).ok()),
                &at,
                pushed,
            ))
        })?;
        rows.collect()
    }

    /// Whether this chat has a queued message no sender has claimed yet.
    pub fn has_queued_message(&self, session_id: &str) -> rusqlite::Result<bool> {
        self.connection
            .prepare_cached("SELECT EXISTS (SELECT 1 FROM queued_message WHERE session_id = ?1 AND sending = 0)")?
            .query_row(params![session_id], |row| row.get(0))
    }

    /**
     * Claim one queued message for sending, or nothing when another sender
     * already has it.
     *
     * `id` names a message the user pushed; without one this takes the
     * oldest, which is what a settled chat does on its own.
     */
    pub fn take_queued(
        &self,
        session_id: &str,
        id: Option<&str>,
    ) -> rusqlite::Result<Option<Value>> {
        let queued = self.queued_messages(session_id)?;
        let wanted = match id {
            Some(id) => queued.into_iter().find(|row| row["id"] == json!(id)),
            None => queued.into_iter().next(),
        };
        let Some(wanted) = wanted else {
            return Ok(None);
        };
        let taken = self
            .connection
            .prepare_cached("UPDATE queued_message SET sending = 1 WHERE id = ?1 AND sending = 0")?
            .execute(params![wanted["id"].as_str().unwrap_or_default()])?;
        Ok((taken == 1).then_some(wanted))
    }

    /**
     * Move a queued message to the front of its chat's queue, because the
     * user chose to send it now.
     *
     * The turn is being interrupted for this message, so it is the one sent
     * when the turn ends, ahead of any message queued before it, and it is
     * marked pushed: the user has sent it, and it is shown as sent. None when
     * it is no longer queued: already being sent, dropped, or not in this chat.
     */
    pub fn put_first(&self, session_id: &str, id: &str) -> rusqlite::Result<Option<Value>> {
        let moved = self.connection.prepare_cached(
            "UPDATE queued_message
             SET position = (SELECT MIN(position) - 1 FROM queued_message WHERE session_id = ?1),
                 pushed = 1
             WHERE id = ?2 AND session_id = ?1 AND sending = 0",
        )?.execute(params![session_id, id])?;
        if moved == 0 {
            return Ok(None);
        }
        Ok(self.queued_messages(session_id)?.into_iter().find(|row| row["id"] == json!(id)))
    }

    /**
     * Return pushed messages to the queue, because the turn they were pushed
     * into was stopped rather than ended for them. Returns the changed rows,
     * in queue order.
     */
    pub fn unpush_queued(&self, session_id: &str) -> rusqlite::Result<Vec<Value>> {
        let pushed: Vec<Value> = self
            .queued_messages(session_id)?
            .into_iter()
            .filter(|row| row["pushed"] == json!(true))
            .collect();
        self.connection
            .prepare_cached("UPDATE queued_message SET pushed = 0 WHERE session_id = ?1")?
            .execute(params![session_id])?;
        Ok(pushed
            .into_iter()
            .map(|mut row| {
                row["pushed"] = json!(false);
                row
            })
            .collect())
    }

    /// Put a claimed message back, because the send it was claimed for failed.
    /// It is waiting again, so it is no longer drawn as sent.
    pub fn release_queued(&self, id: &str) -> rusqlite::Result<()> {
        self.connection
            .prepare_cached("UPDATE queued_message SET sending = 0, pushed = 0 WHERE id = ?1")?
            .execute(params![id])?;
        Ok(())
    }

    /**
     * Delete a queued message at the user's request.
     *
     * A message already claimed for sending cannot be dropped: it is being
     * sent, and deleting the row here would leave the transcript with a
     * message that is neither queued nor recoverable. Those return None, the
     * same as an id this chat never queued.
     */
    pub fn drop_queued(&self, session_id: &str, id: &str) -> rusqlite::Result<Option<Value>> {
        let queued = self
            .queued_messages(session_id)?
            .into_iter()
            .find(|row| row["id"] == json!(id));
        let gone = self
            .connection
            .prepare_cached("DELETE FROM queued_message WHERE id = ?1 AND session_id = ?2 AND sending = 0")?
            .execute(params![id, session_id])?;
        Ok((gone == 1).then_some(queued).flatten())
    }

    /// Forget a claimed message once its send was accepted.
    pub fn forget_queued(&self, id: &str) -> rusqlite::Result<()> {
        self.connection
            .prepare_cached("DELETE FROM queued_message WHERE id = ?1")?
            .execute(params![id])?;
        Ok(())
    }

    pub fn search(&self, query: &str, limit: usize) -> rusqlite::Result<Vec<SearchHit>> {
        self.store_grown_now()?;
        let escaped = query
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let mut statement = self.connection.prepare(
            r#"SELECT m.session_id, m.message_id, m.role, m.text, m.at, s.title, s.project_id
               -- Left, so a message is never dropped for want of a chat row to
               -- name it. A hit the user cannot place still says the word
               -- was said; a hit that is not returned says it never was.
               FROM message m LEFT JOIN session s ON s.id = m.session_id
               WHERE m.text LIKE ?1 ESCAPE '\' ORDER BY m.at DESC LIMIT ?2"#,
        )?;
        let found = statement
            .query_map(params![format!("%{escaped}%"), limit as i64], |row| {
                let text: String = row.get(3)?;
                let (sentence, matched) = Self::sentence_around(&text, query);
                Ok(SearchHit {
                    session_id: row.get(0)?,
                    message_id: row.get(1)?,
                    role: row.get(2)?,
                    text,
                    sentence,
                    matched,
                    at: row.get(4)?,
                    title: row.get(5)?,
                    project_id: row.get::<_, Option<String>>(6)?.unwrap_or_default(),
                })
            })?
            .collect();
        found
    }

    /// A compact, provider-neutral handoff for a fresh process that takes an
    /// existing chat over under another account. The local transcript remains
    /// authoritative; this is only enough conversational context for the new
    /// provider session to continue coherently.
    pub fn account_handoff(&self, session_id: &str) -> rusqlite::Result<String> {
        self.store_grown_now()?;
        let mut statement = self.connection.prepare(
            "SELECT role, text FROM message WHERE session_id=?1 AND text<>'' ORDER BY at DESC LIMIT 80",
        )?;
        let mut messages = statement
            .query_map([session_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        messages.reverse();
        let mut kept = Vec::new();
        let mut length = 0usize;
        for (role, text) in messages.into_iter().rev() {
            let line = format!("{}: {}", if role == "assistant" { "Assistant" } else { "User" }, text);
            if length + line.len() > 60_000 && !kept.is_empty() {
                break;
            }
            length += line.len();
            kept.push(line);
        }
        kept.reverse();
        Ok(kept.join("\n\n"))
    }

    /// Every message of a chat, oldest first, as `User:` and `Assistant:`
    /// paragraphs: what `atelier tool chat read` prints for an agent handed a
    /// reference to this chat (bw-mi3s.3). The user's messages are their own
    /// words, without the context Atelier added to them; the watcher notes,
    /// worker reports and team notes the chat was sent keep their text.
    pub fn chat_text(&self, session_id: &str) -> rusqlite::Result<String> {
        self.store_grown_now()?;
        let mut statement = self
            .connection
            .prepare("SELECT role, text FROM message WHERE session_id=?1 AND text<>'' ORDER BY at ASC")?;
        let lines = statement
            .query_map([session_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(|(role, text)| {
                if role == "assistant" {
                    format!("Assistant: {text}")
                } else {
                    format!("User: {}", super::metadata::conversation_words(&text))
                }
            })
            .collect::<Vec<_>>();
        Ok(lines.join("\n\n"))
    }

    /// One item of a chat, as what it is and its text: what a reference to it
    /// (`@chat:<chat>#<item>`) carries, and what `atelier tool chat read CHAT
    /// --message ITEM` prints. A message is `assistant` or `user`, by who wrote
    /// it, and the user's words are without the blocks Atelier added to them;
    /// anything else is what its kind is called, such as `tool call`.
    pub fn linked_item(&self, session_id: &str, link: &str) -> rusqlite::Result<Option<(String, String)>> {
        use super::item_text::{self, Named};
        self.store_grown_now()?;
        let item = |key: &str| -> rusqlite::Result<Option<Value>> {
            self.connection
                .prepare_cached("SELECT json FROM transcript_item WHERE session_id=?1 AND item_key=?2")?
                .query_row(params![session_id, key], |row| row.get::<_, String>(0))
                .optional()?
                .map(|json| serde_json::from_str(&json).map_err(json_error))
                .transpose()
        };
        match item_text::named(link) {
            Named::Message(id) => {
                let found = self
                    .connection
                    .query_row(
                        "SELECT role, text FROM message WHERE session_id=?1 AND message_id=?2",
                        [session_id, id],
                        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                    )
                    .optional()?;
                let drawn = item(&format!("message:{id}"))?;
                let (role, words) = match (found, &drawn) {
                    (Some(found), _) => found,
                    (None, Some(drawn)) => {
                        let field = |name: &str| drawn[name].as_str().unwrap_or_default().to_string();
                        (field("role"), field("text"))
                    }
                    (None, None) => return Ok(None),
                };
                let words = if role == "assistant" { words } else { super::metadata::persons_words(&words) };
                let text = item_text::message(&words, &drawn.unwrap_or_default());
                Ok(Some((role, text)))
            }
            Named::Presented(call) => Ok(item(&format!("tool:{call}"))?
                .and_then(|call| item_text::presented(&call))
                .map(|text| ("assistant".into(), text))),
            Named::Other { noun, key, id } => {
                let Some(mut found) = item(key)? else { return Ok(None) };
                // The stored row keeps only the start of a call's bodies.
                if found["kind"] == "tool" {
                    if let Some(Value::Object(whole)) = self.tool_details(session_id, id)? {
                        for (field, value) in whole {
                            if !value.is_null() {
                                found[field] = value;
                            }
                        }
                    }
                }
                Ok(Some((noun.into(), item_text::other(&found))))
            }
        }
    }

    /// What chat `session_id` was asked to do, oldest first: the user's own
    /// words and the lines Atelier sent that carry a request (`tell::asking`),
    /// without the blocks Atelier added; not its ledger summaries, warnings or
    /// reports.
    pub fn asks(&self, session_id: &str) -> rusqlite::Result<Vec<String>> {
        self.store_grown_now()?;
        let mut statement = self.connection.prepare(
            "SELECT m.text FROM message m WHERE m.session_id=?1 AND m.role='user' AND m.text<>''
               AND NOT EXISTS (
                 SELECT 1 FROM transcript_item i WHERE i.session_id=m.session_id
                   AND i.item_key='message:'||m.message_id
                   AND json_extract(i.json, '$.from') IS NOT NULL
                   AND COALESCE(json_extract(i.json, '$.from.asks'), 0)<>1)
             ORDER BY m.at ASC",
        )?;
        let texts = statement
            .query_map([session_id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(texts.iter().map(|text| super::metadata::persons_words(text).trim().to_string()).filter(|text| !text.is_empty()).collect())
    }

    /// The chat's last reply, as the agent wrote it.
    pub fn last_reply(&self, session_id: &str) -> rusqlite::Result<Option<String>> {
        self.store_grown_now()?;
        self.connection
            .query_row(
                "SELECT text FROM message WHERE session_id=?1 AND role='assistant' AND text<>'' ORDER BY at DESC, rowid DESC LIMIT 1",
                [session_id],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn save_account_handoff(&self, session_id: &str, context: &str) -> rusqlite::Result<()> {
        self.connection.execute(
            "INSERT INTO session_handoff(session_id, context) VALUES (?1,?2) ON CONFLICT(session_id) DO UPDATE SET context=excluded.context",
            params![session_id, context],
        )?;
        Ok(())
    }

    pub fn saved_account_handoff(&self, session_id: &str) -> rusqlite::Result<Option<String>> {
        self.connection
            .query_row("SELECT context FROM session_handoff WHERE session_id=?1", [session_id], |row| row.get(0))
            .optional()
    }

    pub fn clear_account_handoff(&self, session_id: &str) -> rusqlite::Result<()> {
        self.connection.execute("DELETE FROM session_handoff WHERE session_id=?1", [session_id])?;
        Ok(())
    }

    /// Remember the page of this app that a chat is about.
    pub fn set_session_page(&self, session_id: &str, page: &SessionPage) -> rusqlite::Result<()> {
        self.connection.execute(
            "INSERT INTO session_page(session_id, title, href) VALUES (?1,?2,?3) ON CONFLICT(session_id) DO UPDATE SET title=excluded.title, href=excluded.href",
            params![session_id, page.title, page.href],
        )?;
        Ok(())
    }

    pub fn session_page(&self, session_id: &str) -> rusqlite::Result<Option<SessionPage>> {
        self.connection
            .query_row("SELECT title, href FROM session_page WHERE session_id=?1", [session_id], |row| {
                Ok(SessionPage { title: row.get(0)?, href: row.get(1)? })
            })
            .optional()
    }

    /// The sentence a match fell in, and the words as they were actually
    /// written there.
    ///
    /// The words, not the query: someone searching `periwinkle` should see
    /// `PERIWINKLE` marked in the line, and the panel marks by finding the
    /// returned string in the returned sentence — a lowercased query would
    /// mark nothing (`split`, search-panel.tsx).
    ///
    /// A sentence ends at `.`, `?`, `!` or a line break, and is capped: a chat
    /// can say two thousand words without a full stop, and a panel row is one
    /// line high.
    fn sentence_around(text: &str, query: &str) -> (String, String) {
        const MOST: usize = 240;
        let hay = text.to_lowercase();
        let needle = query.to_lowercase();
        let Some(at) = hay.find(&needle).filter(|_| !needle.is_empty()) else {
            return (text.chars().take(MOST).collect(), String::new());
        };
        // Byte offsets from the lowercased copy only line up with the original
        // while lowercasing keeps every character's width, which it does not
        // for every alphabet. When they do not, the whole message stands in for
        // the sentence and nothing is marked — a poorer answer, never a panic.
        let Some(matched) = text.get(at..at + needle.len()).map(str::to_string) else {
            return (text.chars().take(MOST).collect(), String::new());
        };
        let ends = |c: char| matches!(c, '.' | '?' | '!' | '\n' | '\r');
        let from = text[..at].rfind(ends).map(|i| i + 1).unwrap_or(0);
        let to = text[at..]
            .find(ends)
            .map(|i| at + i + 1)
            .unwrap_or(text.len());
        let sentence = text[from..to].trim();
        if sentence.chars().count() <= MOST {
            return (sentence.to_string(), matched);
        }
        // Kept around the match rather than from the start, so the words that
        // matched are in what is kept.
        let want = MOST / 2;
        let start = text[from..at]
            .char_indices()
            .rev()
            .take(want)
            .last()
            .map(|(i, _)| from + i)
            .unwrap_or(at);
        let end = text[at..to]
            .char_indices()
            .take(want)
            .last()
            .map(|(i, c)| at + i + c.len_utf8())
            .unwrap_or(to);
        (format!("…{}…", text[start..end].trim()), matched)
    }

    pub fn remember_turn(&self, turn: &Turn) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"INSERT OR REPLACE INTO turn
                 (session_id, project_id, provider, day, at, usd, input, output, total)
               VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)"#,
            params![
                turn.session_id,
                turn.project_id,
                turn.provider,
                turn.at.get(..10).unwrap_or(&turn.at),
                turn.at,
                turn.usd,
                turn.input,
                turn.output,
                turn.total,
            ],
        )?;
        Ok(())
    }

    /// What one finished turn added, taken from the `cost` event that ends it.
    ///
    /// Nothing wrote to this table outside its own unit test, so
    /// `/api/workbench/spend` answered `[]` for every project on every day it
    /// was ever asked, and read as "nothing has been spent" rather than as
    /// "nobody is counting" (bw-t26l.20).
    ///
    /// The event carries the running total for the whole chat, because that is
    /// what the chat header draws. This table is summed across chats and days,
    /// so writing the running total on every turn would count the first turn
    /// once more for each turn after it. Only this turn's own share is
    /// recorded: what the chat has now, less what it has already been charged
    /// for here.
    ///
    /// A provider that names no dollars — it speaks tokens, and a
    /// subscription has no per-turn price to report — leaves `usd` null rather
    /// than claiming zero, which is a different statement.
    pub fn remember_turn_cost(
        &self,
        session_id: &str,
        at: &str,
        cost: &serde_json::Value,
    ) -> rusqlite::Result<()> {
        let Some((project_id, provider)) = self
            .connection
            .query_row(
                "SELECT project_id, provider FROM session WHERE id = ?1",
                params![session_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?
        else {
            return Ok(());
        };
        let number = |field: &str| cost[field].as_i64().unwrap_or_default().max(0);
        let usd = cost["usd"].as_f64().filter(|usd| *usd > 0.0);
        let (was_usd, was_input, was_output, was_total) = self.connection.query_row(
            r#"SELECT COALESCE(SUM(usd), 0), COALESCE(SUM(input), 0),
                      COALESCE(SUM(output), 0), COALESCE(SUM(total), 0)
               FROM turn WHERE session_id = ?1"#,
            params![session_id],
            |row| Ok((row.get::<_, f64>(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        let share = |now: i64, was: i64| Some(now - was).filter(|share| *share > 0);
        let turn = Turn {
            session_id: session_id.to_string(),
            project_id,
            provider,
            // The day is cut from this, so an event that arrived without a
            // clock would file itself under the empty day and never group.
            at: if at.len() >= 10 {
                at.to_string()
            } else {
                chrono::Utc::now().to_rfc3339()
            },
            usd: usd.map(|usd| usd - was_usd).filter(|share| *share > 0.0),
            input: share(number("input"), was_input),
            output: share(number("output"), was_output),
            total: share(number("total"), was_total),
        };
        // A turn that added nothing anyone can count is not a row. The header
        // still redraws its running total from the event itself.
        if turn.usd.is_none() && turn.total.is_none() && turn.input.is_none() {
            return Ok(());
        }
        self.remember_turn(&turn)
    }

    pub fn spend(&self) -> rusqlite::Result<Vec<Spend>> {
        let mut statement = self.connection.prepare(
            r#"SELECT day, project_id, provider,
                      COALESCE(SUM(usd), 0), COALESCE(SUM(total), 0)
               FROM turn GROUP BY day, project_id, provider ORDER BY day"#,
        )?;
        let found = statement
            .query_map([], |row| {
                Ok(Spend {
                    day: row.get(0)?,
                    project_id: row.get(1)?,
                    provider: row.get(2)?,
                    usd: row.get(3)?,
                    tokens: row.get(4)?,
                })
            })?
            .collect();
        found
    }

    /// The tokens every chat on an account used since `since`. `profile` is
    /// `None` for the computer's own account.
    pub fn account_tokens(&self, provider: &str, profile: Option<&str>, since: &str) -> rusqlite::Result<i64> {
        self.connection.query_row(
            "SELECT COALESCE(SUM(turn.total), 0) FROM turn JOIN session ON session.id = turn.session_id
             WHERE turn.provider = ?1 AND turn.at >= ?3 AND COALESCE(NULLIF(session.profile, 'system'), '') = COALESCE(?2, '')",
            params![provider, profile, since],
            |row| row.get(0),
        )
    }

    /// A call's whole input, output and change, as it was sent: the chat's
    /// items keep only the start of each.
    pub fn tool_details(&self, session_id: &str, tool_id: &str) -> rusqlite::Result<Option<Value>> {
        let found: Option<(Option<String>, Option<String>, Option<String>)> = self
            .connection
            .prepare_cached("SELECT input, output, diff FROM tool_detail WHERE session_id=?1 AND tool_call_id=?2")?
            .query_row(params![session_id, tool_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .optional()?;
        let Some((input, output, diff)) = found else {
            return Ok(None);
        };
        let row: Option<String> = self
            .connection
            .prepare_cached("SELECT json FROM transcript_item WHERE session_id=?1 AND item_key='tool:' || ?2")?
            .query_row(params![session_id, tool_id], |row| row.get(0))
            .optional()?;
        let read = |text: Option<String>, otherwise: Value| -> rusqlite::Result<Value> {
            match text {
                Some(text) => serde_json::from_str(&text).map_err(json_error),
                None => Ok(otherwise),
            }
        };
        // A call whose arguments are not an object has none: the user
        // is handed an empty object rather than a null it would read a
        // key off (bw-t26l.20).
        let mut call = read(row, json!({}))?;
        call["input"] = read(input, json!({}))?;
        crate::provider_cli::stored(&self.provider_of(session_id)?, &mut call);
        Ok(Some(json!({
            "input": call["input"],
            "output": read(output, Value::Null)?,
            "diff": read(diff, Value::Null)?,
        })))
    }

    /// Fold `events` into the chat's stored items and subagents, rewriting
    /// only the rows each one can affect, inside the caller's transaction.
    /// `agents` are the chat's stored subagents; the subagents after `events`
    /// are returned.
    fn project_events(
        &self,
        transaction: &rusqlite::Connection,
        session_id: &str,
        events: &[Event],
        mut agents: Vec<Value>,
    ) -> rusqlite::Result<Vec<Value>> {
        let events = joined_pieces(events);
        let mut subagents_changed = false;
        let mut next_position: i64 = transaction.query_row(
            "SELECT COALESCE(MAX(position), 0) + 1 FROM transcript_item WHERE session_id = ?1",
            [session_id],
            |row| row.get(0),
        )?;

        for event in &events {
            let selected = projection_items_for_event(transaction, session_id, event, &agents)?;
            let positions: HashMap<String, i64> = selected
                .iter()
                .filter_map(|(position, item)| item_key(item).map(|key| (key, *position)))
                .collect();
            let before: std::collections::HashSet<String> = positions.keys().cloned().collect();
            let mut view = crate::workbench::projection::empty_view();
            view.insert(
                "items".into(),
                Value::Array(selected.into_iter().map(|(_, item)| item).collect()),
            );
            // Subagents are copied only for an event that can change them, to
            // tell afterwards what changed; every other event moves them in
            // and back out.
            let was = crate::workbench::projection::changes_agents(&event.kind).then(|| agents.clone());
            view.insert("agents".into(), Value::Array(std::mem::take(&mut agents)));
            let mut projection = fold_from(&mut view, std::slice::from_ref(event));
            let after: std::collections::HashSet<String> =
                projection.items().iter().filter_map(item_key).collect();

            for key in before.difference(&after) {
                transaction.execute(
                    "DELETE FROM transcript_item WHERE session_id = ?1 AND item_key = ?2",
                    params![session_id, key],
                )?;
                // The search index drops a removed message's words by this
                // note, as a removed row has nothing left to tell it.
                if key.starts_with("message:") {
                    transaction
                        .prepare_cached("INSERT OR REPLACE INTO removed_item VALUES (?1,?2,?3)")?
                        .execute(params![
                            session_id,
                            key,
                            event.fields.get("seq").and_then(Value::as_i64).unwrap_or_default()
                        ])?;
                }
            }
            for item in projection.items() {
                let Some(key) = item_key(item) else { continue };
                super::waiting::note_root_grants(transaction, session_id, item)?;
                let position = positions.get(&key).copied().unwrap_or_else(|| {
                    let position = next_position;
                    next_position += 1;
                    position
                });
                transaction.execute(
                    r#"INSERT INTO transcript_item
                         (session_id,item_key,position,updated_seq,visible,json)
                       VALUES (?1,?2,?3,?4,?5,?6)
                       ON CONFLICT(session_id,item_key) DO UPDATE SET
                         updated_seq=excluded.updated_seq,
                         visible=excluded.visible,
                         json=excluded.json"#,
                    params![
                        session_id,
                        key,
                        position,
                        event
                            .fields
                            .get("seq")
                            .and_then(Value::as_i64)
                            .unwrap_or_default(),
                        item_visible(item),
                        serde_json::to_string(item).map_err(json_error)?,
                    ],
                )?;
            }
            agents = projection.take_agents();
            let Some(was) = was else { continue };
            let same_subagents = |left: &[Value], right: &[Value]| {
                left.len() == right.len()
                    && left.iter().zip(right).all(|(left, right)| left["id"] == right["id"])
            };
            if agents == was {
                // Nothing a subagent shows changed.
                continue;
            }
            subagents_changed = true;
            let kept = agents.len() >= was.len() && same_subagents(&agents[..was.len()], &was);
            if kept {
                // The same subagents in the same order, perhaps with new ones
                // after them: only the ones that changed and the new ones are
                // written, not every subagent the chat ever ran. Rewriting them
                // all for each new subagent made a chat of 800 subagents write
                // 320,000 rows.
                for agent in &agents[was.len()..] {
                    transaction
                        .prepare_cached(
                            r#"INSERT INTO transcript_agent
                                 (session_id,agent_id,tool_call_id,json) VALUES (?1,?2,?3,?4)"#,
                        )?
                        .execute(params![
                            session_id,
                            agent["id"].as_str().unwrap_or_default(),
                            agent["toolCallId"].as_str(),
                            serde_json::to_string(agent).map_err(json_error)?,
                        ])?;
                }
                for (was, now) in was.iter().zip(&agents) {
                    if was != now {
                        transaction
                            .prepare_cached(
                                "UPDATE transcript_agent SET tool_call_id=?3, json=?4
                                  WHERE session_id=?1 AND agent_id=?2",
                            )?
                            .execute(params![
                                session_id,
                                now["id"].as_str().unwrap_or_default(),
                                now["toolCallId"].as_str(),
                                serde_json::to_string(now).map_err(json_error)?,
                            ])?;
                    }
                }
            } else {
                transaction.execute(
                    "DELETE FROM transcript_agent WHERE session_id = ?1",
                    [session_id],
                )?;
                for agent in &agents {
                    transaction.execute(
                        r#"INSERT INTO transcript_agent
                             (session_id,agent_id,tool_call_id,json) VALUES (?1,?2,?3,?4)"#,
                        params![
                            session_id,
                            agent["id"].as_str().unwrap_or_default(),
                            agent["toolCallId"].as_str(),
                            serde_json::to_string(agent).map_err(json_error)?,
                        ],
                    )?;
                }
            }
        }
        if subagents_changed {
            let (finished, live): (Vec<&Value>, Vec<&Value>) =
                agents.iter().partition(|agent| agent_is_finished(agent));
            transaction
                .prepare_cached(
                    "UPDATE transcript_projection SET live_agents=?2, finished_agents=?3 WHERE session_id=?1",
                )?
                .execute(params![
                    session_id,
                    serde_json::to_string(&live).map_err(json_error)?,
                    finished.len() as i64,
                ])?;
        }
        Ok(agents)
    }

    /// Fold one written event into the chat's items and subagents.
    fn project_appended(&self, session_id: &str, seq: i64, mut event: Event) -> rusqlite::Result<()> {
        event.fields.insert("seq".into(), json!(seq));
        super::wire::bound_event(&mut event);
        // A reply streams in as many small pieces, and folding each into its
        // item rewrote the whole item every time: a 600 KB reply in 2,000
        // pieces wrote about a gigabyte. A piece whose item already exists
        // waits in `pending_delta` and is folded with the next other event, or
        // once `PENDING_DELTA_BYTES` bytes wait; a page shows the waiting text on top
        // of its item (`with_pending_deltas`).
        if let Some(key) = piece_key(&event) {
            let there = self
                .connection
                .prepare_cached("SELECT 1 FROM transcript_item WHERE session_id=?1 AND item_key=?2")?
                .exists(params![session_id, key])?;
            if there {
                let text = event.fields.get("text").and_then(Value::as_str).unwrap_or_default();
                self.connection
                    .prepare_cached("INSERT OR REPLACE INTO pending_delta VALUES (?1,?2,?3,?4)")?
                    .execute(params![session_id, seq, key, text])?;
                let waiting: i64 = self
                    .connection
                    .prepare_cached("SELECT COALESCE(SUM(length(text)),0) FROM pending_delta WHERE session_id=?1")?
                    .query_row([session_id], |row| row.get(0))?;
                if (waiting as usize) < PENDING_DELTA_BYTES {
                    return Ok(());
                }
                return self.fold_pending_deltas(session_id, None);
            }
        }
        self.fold_pending_deltas(session_id, Some(event))
    }

    /// Fold the chat's waiting pieces, then `event`.
    fn fold_pending_deltas(&self, session_id: &str, event: Option<Event>) -> rusqlite::Result<()> {
        let pending: Vec<(i64, String, String)> = self
            .connection
            .prepare_cached("SELECT seq, item_key, text FROM pending_delta WHERE session_id=?1 ORDER BY seq")?
            .query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut events = Vec::with_capacity(pending.len() + 1);
        if !pending.is_empty() {
            self.connection
                .prepare_cached("DELETE FROM pending_delta WHERE session_id=?1")?
                .execute([session_id])?;
            for (seq, key, text) in pending {
                let (kind, id) = key.split_once(':').unwrap_or_default();
                let kind = if kind == "thinking" { "thinking.delta" } else { "text.delta" };
                let piece = json!({"type": kind, "sessionId": session_id, "messageId": id, "text": text, "seq": seq});
                events.push(serde_json::from_value(piece).map_err(json_error)?);
            }
        }
        events.extend(event);
        self.fold_appended(session_id, events)
    }

    /// `rows` with the text still waiting in `pending_delta` added to its items.
    fn with_pending_deltas(&self, session_id: &str, rows: &mut [(i64, Value)]) -> rusqlite::Result<()> {
        let pending: Vec<(String, String)> = self
            .connection
            .prepare_cached("SELECT item_key, text FROM pending_delta WHERE session_id=?1 ORDER BY seq")?
            .query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        if pending.is_empty() {
            return Ok(());
        }
        let mut waiting: HashMap<String, String> = HashMap::new();
        for (key, text) in pending {
            waiting.entry(key).or_default().push_str(&text);
        }
        for (_, item) in rows.iter_mut() {
            let key = format!(
                "{}:{}",
                item["kind"].as_str().unwrap_or_default(),
                item["id"].as_str().unwrap_or_default()
            );
            if let Some(text) = waiting.get(&key) {
                let current = item["text"].as_str().unwrap_or_default();
                item["text"] = json!(format!("{current}{text}"));
            }
        }
        Ok(())
    }

    fn fold_appended(&self, session_id: &str, events: Vec<Event>) -> rusqlite::Result<()> {
        let Some(last) = events.last() else {
            return Ok(());
        };
        let seq = last.fields.get("seq").and_then(Value::as_i64).unwrap_or_default();
        if last.kind == EventKind::TranscriptReset {
            self.projected_agents.borrow_mut().remove(session_id);
            for table in ["transcript_item", "transcript_agent", "removed_item", "pending_delta"] {
                self.connection
                    .prepare_cached(&format!("DELETE FROM {table} WHERE session_id=?1"))?
                    .execute([session_id])?;
            }
            self.connection
                .prepare_cached(
                    "UPDATE transcript_projection SET projected_seq=?2, reset_seq=?2,
                       live_agents='[]', finished_agents=0
                      WHERE session_id=?1",
                )?
                .execute(params![session_id, seq])?;
            return Ok(());
        }
        let projected: i64 = self
            .connection
            .prepare_cached("SELECT projected_seq FROM transcript_projection WHERE session_id=?1")?
            .query_row([session_id], |row| row.get(0))
            .optional()?
            .unwrap_or_default();
        // The subagents cached from the last folded event, if nothing else has
        // changed the items since; read again otherwise.
        let cached_agents = self
            .projected_agents
            .borrow_mut()
            .remove(session_id)
            .filter(|(at, _)| *at == projected)
            .map(|(_, agents)| agents);
        let agents = match cached_agents {
            Some(agents) => agents,
            None => self.projected_agents_without_ensuring(session_id)?,
        };
        let agents = self.project_events(&self.connection, session_id, &events, agents)?;
        self.connection
            .prepare_cached("UPDATE transcript_projection SET projected_seq=?2 WHERE session_id=?1")?
            .execute(params![session_id, seq])?;
        self.projected_agents.borrow_mut().insert(session_id.to_string(), (seq, agents));
        Ok(())
    }

    fn provider_of(&self, session_id: &str) -> rusqlite::Result<String> {
        Ok(self
            .connection
            .prepare_cached("SELECT provider FROM session WHERE id=?1")?
            .query_row([session_id], |row| row.get(0))
            .optional()?
            .unwrap_or_default())
    }

    /// The items of a page, in the words this build uses.
    fn as_now(&self, session_id: &str, rows: Vec<(i64, Value)>) -> rusqlite::Result<Vec<Value>> {
        let provider = self.provider_of(session_id)?;
        let mut items: Vec<Value> = rows
            .into_iter()
            .map(|(_, mut item)| {
                crate::provider_cli::stored(&provider, &mut item);
                item
            })
            .collect();
        // Backfill missing timestamps on legacy message rows from the message table.
        let missing_ids: Vec<&str> = items
            .iter()
            .filter(|item| {
                item["kind"] == "message"
                    && item.get("at").and_then(Value::as_i64).unwrap_or_default() <= 0
            })
            .filter_map(|item| item["id"].as_str())
            .collect();
        if !missing_ids.is_empty() {
            let mut times = HashMap::new();
            let ids_json = serde_json::to_string(&missing_ids).map_err(json_error)?;
            let mut query = self.connection.prepare_cached(
                "SELECT message_id, at FROM message
                 WHERE session_id = ?1 AND message_id IN (SELECT value FROM json_each(?2))",
            )?;
            let found = query.query_map(params![session_id, ids_json], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for entry in found {
                let (message_id, at) = entry?;
                if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(&at) {
                    let ms = parsed.timestamp_millis();
                    if ms > 0 {
                        times.insert(message_id, ms);
                    }
                }
            }
            for item in &mut items {
                if item["kind"] == "message"
                    && item.get("at").and_then(Value::as_i64).unwrap_or_default() <= 0
                {
                    if let Some(ms) = item["id"].as_str().and_then(|id| times.get(id)).copied() {
                        item["at"] = json!(ms);
                    } else if let Some(written) =
                        item.get("writtenAt").and_then(Value::as_i64).filter(|ms| *ms > 0)
                    {
                        item["at"] = json!(written);
                    }
                }
            }
        }
        Ok(items)
    }

    /// A fixed-size page of complete visible transcript items, in reading order.
    ///
    /// The chat's stored items are the record: the writer keeps them as it
    /// writes each event, so a page is a few rows, however long the chat.
    pub fn transcript_items(
        &self,
        session_id: &str,
        before: Option<i64>,
        limit: usize,
    ) -> rusqlite::Result<TranscriptItemPage> {
        let newest_seq = self.newest_seq(session_id)?;
        let max_seq = before.filter(|cursor| *cursor > 0).unwrap_or(i64::MAX);
        let read = |row: &rusqlite::Row<'_>| -> rusqlite::Result<(i64, Value)> {
            let json: String = row.get(1)?;
            Ok((row.get(0)?, serde_json::from_str(&json).map_err(json_error)?))
        };
        let mut rows: Vec<(i64, Value)> = self
            .connection
            .prepare_cached(
                r#"SELECT position, json FROM transcript_item INDEXED BY transcript_item_by_nesting
                     WHERE session_id = ?1 AND visible = 1 AND nested = 0 AND position < ?2
                     ORDER BY position DESC LIMIT ?3"#,
            )?
            .query_map(params![session_id, max_seq, limit as i64], read)?
            .collect::<rusqlite::Result<_>>()?;
        rows.reverse();
        let oldest = rows.first().map(|row| row.0);
        let has_older = match oldest {
            Some(cursor) => self.connection.prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM transcript_item INDEXED BY transcript_item_by_nesting \
                 WHERE session_id=?1 AND visible=1 AND nested=0 AND position<?2)",
            )?.query_row(params![session_id, cursor], |row| row.get::<_, bool>(0))?,
            None => false,
        };
        // The subagents' newest rows below the page, counted apart from the
        // chat's own items: a subagent's thought begun before the page's
        // oldest item is still on it while it runs.
        let nested = self
            .connection
            .prepare_cached(
                r#"SELECT position,json FROM transcript_item INDEXED BY transcript_item_by_nesting
                   WHERE session_id=?1 AND visible=1 AND nested=1 AND position<?2
                   ORDER BY position DESC LIMIT ?3"#,
            )?
            .query_map(params![session_id, max_seq, limit as i64], read)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.extend(nested);
        rows.sort_by_key(|row| row.0);
        self.with_pending_deltas(session_id, &mut rows)?;
        Ok(TranscriptItemPage {
            items: self.as_now(session_id, rows)?,
            cursor: if has_older { oldest } else { None },
            has_older,
            newest_seq,
        })
    }

    /// The seq of the chat's newest event, 0 for a chat with none.
    pub fn newest_seq(&self, session_id: &str) -> rusqlite::Result<i64> {
        Ok(self
            .connection
            .prepare_cached("SELECT event_seq FROM transcript_projection WHERE session_id=?1")?
            .query_row([session_id], |row| row.get(0))
            .optional()?
            .unwrap_or_default())
    }

    /// Every subagent the chat ran since its last reset, each with its place
    /// in start order, which is the cursor a page of finished ones moves by.
    fn agent_states(&self, session_id: &str) -> rusqlite::Result<Vec<(i64, Value)>> {
        Ok(self
            .projected_agents_without_ensuring(session_id)?
            .into_iter()
            .enumerate()
            .map(|(place, agent)| (place as i64 + 1, agent))
            .collect())
    }

    /// Every subagent of this type in every chat, with the chat's id.
    pub fn agents_of_type(&self, agent_type: &str) -> rusqlite::Result<Vec<(String, Value)>> {
        self.connection
            .prepare("SELECT session_id, json FROM transcript_agent WHERE json_extract(json,'$.agentType')=?1")?
            .query_map([agent_type], |row| Ok((row.get(0)?, row.get::<_, String>(1)?)))?
            .map(|row| {
                let (session, json) = row?;
                Ok((session, serde_json::from_str(&json).map_err(json_error)?))
            })
            .collect()
    }

    pub fn snapshot_agents(&self, session_id: &str) -> rusqlite::Result<(Vec<Value>, usize)> {
        // The live subagents and a count of the rest, however many the chat
        // has run.
        let stored: Option<(String, i64)> = self
            .connection
            .prepare_cached("SELECT live_agents, finished_agents FROM transcript_projection WHERE session_id=?1")?
            .query_row([session_id], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        match stored {
            Some((live, finished)) => Ok((serde_json::from_str(&live).map_err(json_error)?, finished as usize)),
            None => Ok((Vec::new(), 0)),
        }
    }

    /// The cursor is the subagent's place in start order, stable across new events.
    pub fn finished_agents(&self, session_id: &str, after: Option<i64>, limit: usize) -> rusqlite::Result<Value> {
        let rows = self.agent_states(session_id)?;
        let selected = rows
            .into_iter()
            .filter(|(place, row)| *place > after.unwrap_or(0) && agent_is_finished(row))
            .take(limit.saturating_add(1))
            .collect::<Vec<_>>();
        let has_more = selected.len() > limit;
        let page = &selected[..selected.len().min(limit)];
        let cursor = if has_more { page.last().map(|(place, _)| *place) } else { None };
        let agents = page.iter().map(|(_, agent)| agent.clone()).collect::<Vec<_>>();
        Ok(serde_json::json!({"agents":agents,"cursor":cursor,"hasMore":has_more}))
    }

    pub fn projected_agents(&self, session_id: &str) -> rusqlite::Result<Vec<serde_json::Value>> {
        self.projected_agents_without_ensuring(session_id)
    }

    /// Page one subagent's private transcript by the call that owns its rows.
    /// This is deliberately independent from the parent chat cursor: a large
    /// subagent cannot starve the main transcript, and exhausting the main
    /// transcript cannot make older subagent words unreachable.
    pub fn agent_transcript_items(
        &self,
        session_id: &str,
        parent_id: &str,
        before: Option<i64>,
        limit: usize,
    ) -> rusqlite::Result<TranscriptItemPage> {
        let newest_seq = self.newest_seq(session_id)?;
        let max_seq = before.filter(|cursor| *cursor > 0).unwrap_or(i64::MAX);
        let mut rows: Vec<(i64, Value)> = self
            .connection
            .prepare_cached(
                r#"SELECT position, json FROM transcript_item INDEXED BY transcript_item_by_parent
                     WHERE session_id=?1 AND parent_id=?2 AND position<?3 AND visible=1
                     ORDER BY position DESC LIMIT ?4"#,
            )?
            .query_map(params![session_id, parent_id, max_seq, limit as i64 + 1], |row| {
                let json: String = row.get(1)?;
                Ok((row.get(0)?, serde_json::from_str::<Value>(&json).map_err(json_error)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let has_older = rows.len() > limit;
        rows.truncate(limit);
        rows.reverse();
        self.with_pending_deltas(session_id, &mut rows)?;
        let oldest = rows.first().map(|row| row.0);
        Ok(TranscriptItemPage {
            items: self.as_now(session_id, rows)?,
            cursor: oldest.filter(|_| has_older),
            has_older,
            newest_seq,
        })
    }

    fn projected_agents_without_ensuring(
        &self,
        session_id: &str,
    ) -> rusqlite::Result<Vec<serde_json::Value>> {
        let mut statement = self
            .connection
            .prepare("SELECT json FROM transcript_agent WHERE session_id = ?1 ORDER BY rowid")?;
        let found = statement
            .query_map([session_id], |row| row.get::<_, String>(0))?
            .map(|row| serde_json::from_str(&row?).map_err(json_error))
            .collect();
        found
    }

    /// What the chat's subagent with this id, or started by this call, was
    /// asked to do; its kind when it was asked nothing. None for an id the
    /// chat has no subagent for.
    pub fn agent_name(&self, session_id: &str, id: &str) -> rusqlite::Result<Option<String>> {
        let found: Option<String> = self
            .connection
            .query_row(
                "SELECT json FROM transcript_agent WHERE session_id = ?1 AND (agent_id = ?2 OR tool_call_id = ?2) LIMIT 1",
                rusqlite::params![session_id, id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(json) = found else { return Ok(None) };
        let agent: Value = serde_json::from_str(&json).map_err(json_error)?;
        Ok(["what", "agentType"]
            .iter()
            .filter_map(|field| agent[*field].as_str())
            .map(str::trim)
            .find(|name| !name.is_empty())
            .map(str::to_string))
    }

    /// The connection, for modules that keep their own tables in this
    /// database (workbench/tasks) and run on the writer or a reader.
    pub(crate) fn connection(&self) -> &Connection {
        &self.connection
    }
}

fn agent_is_finished(agent: &Value) -> bool {
    matches!(agent["state"].as_str(), Some("done" | "failed" | "stopped"))
}

fn item_key(item: &Value) -> Option<String> {
    Some(format!(
        "{}:{}",
        item["kind"].as_str()?,
        item["id"].as_str()?
    ))
}

fn item_visible(item: &Value) -> bool {
    !(item["kind"] == "note" && item["rank"] == "detail")
}

fn projection_items_for_event(
    transaction: &rusqlite::Connection,
    session_id: &str,
    event: &Event,
    agents: &[Value],
) -> rusqlite::Result<Vec<(i64, Value)>> {
    let field = |name: &str| {
        event
            .fields
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let keys: Vec<String> = match event.kind {
        // An image a call answered with names the call, not a message, and
        // the row it has to reach is that call's. Asking for `message:` with
        // nothing after the colon loaded no row at all, so the image had
        // nowhere to land even once the fold knew where to put it (bw-343e.1).
        EventKind::Image if !field("toolCallId").is_empty() => {
            vec![format!("tool:{}", field("toolCallId"))]
        }
        EventKind::Image
        | EventKind::ImageCompare
        | EventKind::Widget
        | EventKind::TextDelta => vec![format!("message:{}", field("messageId"))],
        EventKind::ThinkingDelta => vec![format!("thinking:{}", field("messageId"))],
        EventKind::MessageCompleted | EventKind::MessageRetracted => vec![
            format!("message:{}", field("messageId")),
            format!("thinking:{}", field("messageId")),
        ],
        EventKind::ToolStarted
        | EventKind::ToolCompleted
        | EventKind::ToolProgress
        | EventKind::Diff => vec![format!("tool:{}", field("toolCallId"))],
        EventKind::AgentFinished | EventKind::AgentResumed => agents
            .iter()
            .find(|agent| agent["id"].as_str() == Some(field("agentId")))
            .and_then(|agent| agent["toolCallId"].as_str())
            .map(|id| vec![format!("tool:{id}")])
            .unwrap_or_default(),
        EventKind::AskResolved => vec![format!("ask:{}", field("askId"))],
        EventKind::QuestionResolved => vec![format!("question:{}", field("requestId"))],
        EventKind::PlanResolved => vec![format!("plan:{}", field("proposalId"))],
        EventKind::PlanProposed => {
            return projection_items_matching(transaction, session_id, "plan:%")
        }
        EventKind::TranscriptReset => {
            return projection_items_matching(transaction, session_id, "%")
        }
        _ => Vec::new(),
    };
    let mut found = Vec::new();
    for key in keys {
        let row = transaction
            .query_row(
                "SELECT position,json FROM transcript_item WHERE session_id=?1 AND item_key=?2",
                params![session_id, key],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        if let Some((position, json)) = row {
            found.push((position, serde_json::from_str(&json).map_err(json_error)?));
        }
    }
    found.sort_by_key(|(position, _)| *position);
    Ok(found)
}

fn projection_items_matching(
    transaction: &rusqlite::Connection,
    session_id: &str,
    pattern: &str,
) -> rusqlite::Result<Vec<(i64, Value)>> {
    let mut statement = transaction.prepare(
        "SELECT position,json FROM transcript_item WHERE session_id=?1 AND item_key LIKE ?2 ORDER BY position",
    )?;
    let found = statement
        .query_map(params![session_id, pattern], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .map(|row| {
            let (position, json) = row?;
            Ok((position, serde_json::from_str(&json).map_err(json_error)?))
        })
        .collect();
    found
}

pub(crate) fn session_from_row(row: &Row<'_>) -> rusqlite::Result<Session> {
    Ok(Session {
        id: row.get("id")?,
        provider: row.get("provider")?,
        external_id: row.get("external_id")?,
        project_id: row.get("project_id")?,
        project_path: row.get("project_path")?,
        cwd: row.get("cwd")?,
        model: row.get("model")?,
        permission_mode: row.get("permission_mode")?,
        effort: row.get("effort")?,
        collaboration_mode: row.get("collaboration_mode")?,
        profile: row.get("profile")?,
        title: row.get("title")?,
        state: row.get("state")?,
        origin: row.get("origin")?,
        created_at: row.get("created_at")?,
        last_active_at: row.get("last_active_at")?,
        last_spoke_at: row.get("last_spoke_at")?,
        begun_by: row.get("begun_by")?,
        named_by_owner: row.get::<_, Option<i64>>("named_by_owner")?.unwrap_or(0) != 0,
        auto_approve: row.get::<_, Option<i64>>("auto_approve")?.unwrap_or(0) != 0,
        parent_session_id: row.get("parent_session_id")?,
        workers: row
            .get::<_, Option<String>>("workers")?
            .and_then(|json| serde_json::from_str(&json).ok()),
    })
}

/// The longest run of base64 a stored tool event keeps whole.
///
/// A screenshot or a PDF read came back from the agent as base64, and the
/// tool event kept it: the raw ACP echo holds it twice (`rawOutput` and
/// `content`), each progress report again, and the image itself is already
/// its own `image` event. One PDF read of twenty pages stored 5 MB per event;
/// the manager's record reached 11 GB, and reading it filled the page cache
/// the service is limited by (bw-xeeqg.14). Nothing reads these runs back —
/// the transcript shows the `image` event — so they are kept as a note.
const BASE64_KEPT: usize = 4096;

fn carries_images(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::ToolStarted | EventKind::ToolProgress | EventKind::ToolCompleted
    )
}

/// Whether `text` is one long run of base64, bare or as a `data:` URL.
fn is_base64_run(text: &str) -> bool {
    if text.len() <= BASE64_KEPT {
        return false;
    }
    let body = match text.strip_prefix("data:") {
        Some(rest) => match rest.find(";base64,") {
            Some(at) => &rest[at + 8..],
            None => return false,
        },
        None => text,
    };
    body.len() > BASE64_KEPT
        && body.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'-' | b'_' | b'\n' | b'\r')
        })
}

/// Replace every long base64 run in `value` with a short note; how many were.
fn scrub_base64(value: &mut Value) -> usize {
    match value {
        Value::String(text) if is_base64_run(text) => {
            *text = format!("[{} bytes of base64 not stored]", text.len());
            1
        }
        Value::Array(items) => items.iter_mut().map(scrub_base64).sum(),
        Value::Object(fields) => fields.values_mut().map(scrub_base64).sum(),
        _ => 0,
    }
}

/// The chats that changed after the change numbered `seen`, and the number
/// of the newest change now, for an index that follows the chat database
/// from another file and keeps the number it got to.
///
/// Each event a chat is sent gives it the next number (`chat_change`), so
/// the chats numbered past `seen` are all that said anything since. `None`
/// for the chats means every one of them: nothing has been seen yet, or the
/// numbers end before `seen`, so they were given out again.
pub fn chats_with_events_after(
    chats: &Connection,
    seen: Option<i64>,
) -> rusqlite::Result<(Option<std::collections::HashSet<String>>, i64)> {
    let newest: i64 = chats.query_row("SELECT COALESCE(MAX(changed), 0) FROM chat_change", [], |row| row.get(0))?;
    let spoke = match seen {
        Some(seen) if newest >= seen => Some(
            chats
                .prepare_cached("SELECT session_id FROM chat_change WHERE changed>?1")?
                .query_map([seen], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?,
        ),
        _ => None,
    };
    Ok((spoke, newest))
}

fn event_string<'a>(event: &'a Event, field: &str) -> rusqlite::Result<&'a str> {
    event
        .fields
        .get(field)
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| rusqlite::Error::InvalidParameterName(format!("event.{field}")))
}

fn explicit_title_from_event(event: &Value) -> Option<&str> {
    let marked = event.get("titleSource").and_then(Value::as_str) == Some("user");
    let legacy = event.get("titleSource").is_none()
        && event.get("acp").is_none()
        && event.get("providerEvent").is_none()
        && event.get("configOptions").is_none()
        && ["permissionMode", "model", "effort", "collaborationMode"]
            .into_iter()
            .all(|field| event.get(field) == Some(&Value::Null));
    (marked || legacy)
        .then(|| event.get("title").and_then(Value::as_str))
        .flatten()
}

fn queued_row(
    id: &str,
    session_id: &str,
    text: &str,
    images: Value,
    parts: Option<Value>,
    from: Option<Value>,
    at: &str,
    pushed: bool,
) -> Value {
    let mut row = json!({
        "id": id,
        "sessionId": session_id,
        "text": text,
        "images": images,
        "parts": parts,
        "queuedAt": at,
        "pushed": pushed,
    });
    // Where a line Atelier sent on its own came from (`tell_chat`); absent
    // for what the user wrote.
    if let Some(from) = from {
        row["from"] = from;
    }
    row
}

fn table_exists(connection: &Connection, name: &str) -> rusqlite::Result<bool> {
    connection
        .prepare_cached("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1")?
        .exists([name])
}

fn json_error(error: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(error))
}

fn migrate(connection: &mut Connection) -> rusqlite::Result<()> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Before the numbered steps, which use the current column names.
    legacy_names::rename_provider_columns(&transaction)?;
    legacy_names::rename_queue_tables(&transaction)?;
    legacy_names::rename_subagent_names(&transaction)?;
    transaction
        .execute_batch("CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL);")?;
    let stored = transaction
        .query_row("SELECT version FROM schema_version", [], |row| {
            row.get::<_, i64>(0)
        })
        .optional()?;
    let mut version = stored.unwrap_or(0).max(0) as usize;
    if stored.is_none() {
        transaction.execute("INSERT INTO schema_version VALUES (0)", [])?;
    }
    let from = version;
    for migration in LEGACY_MIGRATIONS.iter().skip(version) {
        transaction.execute_batch(migration)?;
        version += 1;
    }
    reconcile_capabilities(&transaction)?;
    // A migration may rewrite stored events, and `view_event` holds copies
    // of some. They are dropped, and each chat is filed again from its log.
    if version > from && table_exists(&transaction, "event")? {
        transaction.execute_batch("DELETE FROM view_event;")?;
    }
    transaction.execute("UPDATE schema_version SET version = ?1", [version as i64])?;
    transaction.commit()
}

fn reconcile_capabilities(transaction: &Transaction<'_>) -> rusqlite::Result<()> {
    // The event log of an older build, there until `convert_event_log` moves
    // it to rows and drops it. Steps that fill a new column from it run only
    // while it is there; a chat written since sets its own.
    let logged = table_exists(transaction, "event")?;
    // The event table's own key is (session_id, seq), so this index was an
    // exact copy of it: every append wrote it twice and it stored a second
    // copy of the key on disk. It is dropped here, not in the numbered list,
    // because that list is replayed from whatever version a database is at
    // (bw-xeeqg.7).
    transaction.execute_batch("DROP INDEX IF EXISTS event_by_session;")?;
    // A chat is found by the provider's own id without knowing its provider,
    // and both keys that hold that id begin with the provider, so the lookup
    // read every chat and every alias (bw-xeeqg.11).
    transaction.execute_batch(
        "CREATE INDEX IF NOT EXISTS session_by_external_id ON session(external_id)
           WHERE external_id IS NOT NULL;
         CREATE INDEX IF NOT EXISTS session_external_alias_by_external_id
           ON session_external_alias(external_id);",
    )?;
    if !columns(transaction, "session")?
        .iter()
        .any(|name| name == "collaboration_mode")
    {
        transaction.execute_batch("ALTER TABLE session ADD COLUMN collaboration_mode TEXT;")?;
    }
    // Who began this chat, `person` or `agent`. Left NULL until the provider's
    // own record has been read for it, and NULL means visible: a chat is never
    // hidden on a guess. A chat begun at this app's own button is a person's
    // from the start, so the rows already saved that way are placed at once
    // (bw-p61.17).
    if !columns(transaction, "session")?
        .iter()
        .any(|name| name == "begun_by")
    {
        transaction.execute_batch(
            "ALTER TABLE session ADD COLUMN begun_by TEXT;
             UPDATE session SET begun_by='person' WHERE origin='app' AND begun_by IS NULL;",
        )?;
    }

    // What each chat's newest `session.state` event says, so the sweep for
    // chats mid-turn and the chat list's activity read the chats and not
    // their events (`note_the_state_said`). Filled once from the events; a
    // chat mid-turn at that moment counts from its newest state event.
    if !columns(transaction, "session")?
        .iter()
        .any(|name| name == "said_state")
    {
        transaction.execute_batch(
            r#"ALTER TABLE session ADD COLUMN said_state TEXT;
               ALTER TABLE session ADD COLUMN said_state_seq INTEGER;
               ALTER TABLE session ADD COLUMN said_label TEXT;
               ALTER TABLE session ADD COLUMN said_detail TEXT;
               ALTER TABLE session ADD COLUMN said_call TEXT;
               ALTER TABLE session ADD COLUMN said_since TEXT;"#,
        )?;
        if logged {
            transaction.execute_batch(
            r#"UPDATE session SET said_state_seq =
                 (SELECT MAX(seq) FROM event WHERE event.session_id=session.id AND event.type='session.state');
               UPDATE session SET (said_state, said_label, said_detail, said_call, said_since) =
                 (SELECT json_extract(json,'$.state'), COALESCE(json_extract(json,'$.label'),''),
                         COALESCE(json_extract(json,'$.detail'),''), json_extract(json,'$.call'),
                         json_extract(json,'$.at')
                    FROM event
                   WHERE event.session_id=session.id AND event.seq=session.said_state_seq)
                WHERE said_state_seq IS NOT NULL;"#,
            )?;
        }
    }

    // Which account the chat runs on. Added here rather than in the numbered
    // list because this runs on every open and the list is replayed from
    // whatever version a database is at, where a second ADD COLUMN fails.
    if !columns(transaction, "session")?
        .iter()
        .any(|name| name == "profile")
    {
        transaction.execute_batch("ALTER TABLE session ADD COLUMN profile TEXT;")?;
    }
    // Whether the user named the chat manually, so a project's name template
    // can leave that name alone without reading the chat's events on every
    // list. Filled once from the same events `explicit_title` reads.
    if !columns(transaction, "session")?
        .iter()
        .any(|name| name == "named_by_owner")
    {
        transaction.execute_batch(
            "ALTER TABLE session ADD COLUMN named_by_owner INTEGER NOT NULL DEFAULT 0;",
        )?;
        if logged {
            transaction.execute_batch(
            r#"UPDATE session SET named_by_owner = 1
               WHERE EXISTS (
                 SELECT 1 FROM event
                 WHERE event.session_id = session.id
                   AND event.type = 'session.pinned'
                   AND json_type(event.json, '$.title') = 'text'
                   AND (
                     json_extract(event.json, '$.titleSource') = 'user'
                     OR (
                       json_type(event.json, '$.titleSource') IS NULL
                       AND json_type(event.json, '$.acp') IS NULL
                       AND json_type(event.json, '$.providerEvent') IS NULL
                       AND json_type(event.json, '$.configOptions') IS NULL
                       AND json_type(event.json, '$.permissionMode') = 'null'
                       AND json_type(event.json, '$.model') = 'null'
                       AND json_type(event.json, '$.effort') = 'null'
                       AND json_type(event.json, '$.collaborationMode') = 'null'
                     )
                   )
               );"#,
            )?;
        }
    }
    if !columns(transaction, "session")?
        .iter()
        .any(|name| name == "auto_approve")
    {
        legacy_names::take_auto_approve_out_of_the_mode(transaction)?;
    }
    // Orchestrator chats and their workers (docs/designs/orchestrator-workers.md).
    if !columns(transaction, "session")?
        .iter()
        .any(|name| name == "parent_session_id")
    {
        transaction.execute_batch(
            r#"ALTER TABLE session ADD COLUMN parent_session_id TEXT;
               ALTER TABLE session ADD COLUMN workers TEXT;"#,
        )?;
    }
    /*
      A chat's settings and status as they stand: for each thing the screen
      draws from them, the newest event that set it. Opening a chat read them
      out of the event log, every pin the chat ever wrote among them, so an
      old chat opened on hundreds of pages where a new one took a few. Each
      event is filed here as it is written, in the same transaction, under
      every slot it sets (`view_slots`); a later one for the same slot takes
      its place, so a chat's rows stay a handful however long it runs.
      A row with the empty slot marks a chat whose older events are filed
      too, so the open finds the mark and the rows in one read; a chat not
      yet filled is read from the log until the writer gets to it.
    */
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS view_event (
           session_id TEXT NOT NULL,
           slot TEXT NOT NULL,
           seq INTEGER NOT NULL,
           json TEXT NOT NULL,
           PRIMARY KEY (session_id, slot)
         ) WITHOUT ROWID;",
    )?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS queued_message (
           id TEXT PRIMARY KEY,
           session_id TEXT NOT NULL,
           position INTEGER NOT NULL,
           text TEXT NOT NULL,
           images TEXT NOT NULL,
           parts TEXT,
           queued_at TEXT NOT NULL,
           sending INTEGER NOT NULL DEFAULT 0
         );
         CREATE INDEX IF NOT EXISTS queued_message_in_order
           ON queued_message(session_id, position);",
    )?;
    // Whether the user sent it now: the turn is being ended for it, so it is
    // drawn as sent rather than as waiting (`put_first`).
    if !columns(transaction, "queued_message")?
        .iter()
        .any(|name| name == "pushed")
    {
        transaction
            .execute_batch("ALTER TABLE queued_message ADD COLUMN pushed INTEGER NOT NULL DEFAULT 0;")?;
    }
    // Where a line Atelier sent on its own came from, kept while it waits so
    // it is still drawn as an automated message once sent.
    if !columns(transaction, "queued_message")?
        .iter()
        .any(|name| name == "origin")
    {
        transaction.execute_batch("ALTER TABLE queued_message ADD COLUMN origin TEXT;")?;
    }
    /*
      The choices a provider last offered, one row per provider account and
      project: a project's own settings can narrow what its provider allows. Kept beside the chats rather than in any one chat's history:
      they are the installed provider's facts, and a chat restored from its
      own old menu would bring back a catalogue from before an upgrade. What a
      stopped chat is shown until its next message wakes it; the menu the woken
      provider announces then replaces it (bw-y5dc.1).
    */
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS provider_catalogue (
           provider TEXT NOT NULL,
           profile TEXT NOT NULL,
           project_id TEXT NOT NULL,
           project_path TEXT NOT NULL,
           at TEXT NOT NULL,
           json TEXT NOT NULL,
           PRIMARY KEY (provider, profile, project_id, project_path)
         );",
    )?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_handoff (
           session_id TEXT PRIMARY KEY,
           context TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS session_page (
           session_id TEXT PRIMARY KEY,
           title TEXT NOT NULL,
           href TEXT NOT NULL
         );",
    )?;
    /*
      What has already been said about a chat, and to whom.

      Two different questions, which the app used to answer from three private
      copies that could not agree: the tray kept one in the browser, the page
      kept another in the tab, and the push watcher kept a third in memory that
      died with the process (bw-altj). One row per chat, here, beside the chat.

      `read_state` is the state the user last READ the chat in — what the tray
      compares against, so a chat cleared while it wanted permission comes back
      the moment it wants something else. `announced_state` is the state last
      PUSHED to a device. They are deliberately apart: announcing something is
      not the user having read it, and a push that emptied the tray would take
      the row away before they ever looked.
    */
    // Chats the user moved to another folder of their project. The
    // provider's record still names the folder a chat began in, and reading
    // it back (`correct_folders`) must not undo the move.
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_moved (session_id TEXT PRIMARY KEY);",
    )?;

    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_notice (
           session_id TEXT PRIMARY KEY,
           read_state TEXT,
           announced_state TEXT,
           updated_at TEXT NOT NULL
         );",
    )?;

    // When each chat reached the state it is being announced in, and which
    // state that was. Added after the table (bw-zvgc): a notification that
    // cannot say when it appeared leaves the user unable to tell a chat that
    // stopped a minute ago from one that stopped last night, and nothing
    // anywhere was writing that time down.
    let notice_columns = columns(transaction, "session_notice")?;
    for column in ["since", "since_state"] {
        if !notice_columns.iter().any(|name| name == column) {
            transaction
                .execute_batch(&format!("ALTER TABLE session_notice ADD COLUMN {column} TEXT;"))?;
        }
    }

    if logged {
        // The provider's ids, which `convert_event_log` reads from the log.
        let event_columns = columns(transaction, "event")?;
        for column in ["provider", "provider_thread_id", "provider_event_id"] {
            if !event_columns.iter().any(|name| name == column) {
                transaction.execute_batch(&format!("ALTER TABLE event ADD COLUMN {column} TEXT;"))?;
            }
        }
        transaction.execute_batch("CREATE INDEX IF NOT EXISTS event_by_type ON event(type, session_id, seq);")?;
    }
    transaction.execute_batch(
        r#"CREATE TABLE IF NOT EXISTS transcript_item (
             session_id TEXT NOT NULL,
             item_key TEXT NOT NULL,
             position INTEGER NOT NULL,
             updated_seq INTEGER NOT NULL,
             visible INTEGER NOT NULL,
             json TEXT NOT NULL,
             PRIMARY KEY (session_id, item_key),
             UNIQUE (session_id, position)
           );
           CREATE INDEX IF NOT EXISTS transcript_item_page
             ON transcript_item(session_id, visible, position DESC);
           -- The items changed since a seq, for the jobs that follow a chat
           -- (search, the storage measure) without reading its history.
           CREATE INDEX IF NOT EXISTS transcript_item_changed
             ON transcript_item(session_id, updated_seq);
           -- The calls still running, so finding them reads no finished
           -- call's JSON (`UNFINISHED_TOOLS_SQL` repeats this condition).
           CREATE INDEX IF NOT EXISTS transcript_item_running
             ON transcript_item(session_id, item_key)
             WHERE item_key >= 'tool:' AND item_key < 'tool;'
               AND json_extract(json,'$.status') = 'running'
               AND COALESCE(json_extract(json,'$.endedAt'),0) = 0;
           CREATE TABLE IF NOT EXISTS removed_item (
             session_id TEXT NOT NULL,
             item_key TEXT NOT NULL,
             seq INTEGER NOT NULL,
             PRIMARY KEY (session_id, item_key)
           ) WITHOUT ROWID;
           CREATE TABLE IF NOT EXISTS pending_delta (
             session_id TEXT NOT NULL,
             seq INTEGER NOT NULL,
             item_key TEXT NOT NULL,
             text TEXT NOT NULL,
             PRIMARY KEY (session_id, seq)
           ) WITHOUT ROWID;
           CREATE TABLE IF NOT EXISTS transcript_projection (
             session_id TEXT PRIMARY KEY,
             projected_seq INTEGER NOT NULL,
             reset_seq INTEGER NOT NULL,
             fold_version INTEGER NOT NULL DEFAULT 0
           );
           CREATE TABLE IF NOT EXISTS transcript_agent (
             session_id TEXT NOT NULL,
             agent_id TEXT NOT NULL,
             tool_call_id TEXT,
             json TEXT NOT NULL,
             PRIMARY KEY (session_id, agent_id)
           );"#,
    )?;

    // A database written before the fold was versioned has the table but not
    // the column; every chat in it reads as fold 0 and rebuilds once.
    if !columns(transaction, "transcript_projection")?
        .iter()
        .any(|name| name == "fold_version")
    {
        transaction.execute_batch(
            "ALTER TABLE transcript_projection ADD COLUMN fold_version INTEGER NOT NULL DEFAULT 0;",
        )?;
    }
    // The newest event the writer has written for the chat. The items are
    // current when they hold it (`projected_seq = event_seq`), which a
    // chat's open reads off this one row rather than the event log. Rows
    // from before read as 0, behind, and are caught up by the fill.
    if !columns(transaction, "transcript_projection")?
        .iter()
        .any(|name| name == "event_seq")
    {
        transaction.execute_batch(
            "ALTER TABLE transcript_projection ADD COLUMN event_seq INTEGER NOT NULL DEFAULT 0;",
        )?;
    }
    // Whether an item is a subagent's row: a tool call, message or thought
    // inside a subagent, other than a failed call. A page takes the chat's own
    // items and the subagents' rows by separate counts, each off this index,
    // so neither walks past the other kind of row when one is rare.
    if !columns(transaction, "transcript_item")?
        .iter()
        .any(|name| name == "nested")
    {
        transaction.execute_batch(
            r#"ALTER TABLE transcript_item ADD COLUMN nested INTEGER GENERATED ALWAYS AS (
                 COALESCE(json_extract(json,'$.kind'),'') IN ('tool','message','thinking')
                 AND json_extract(json,'$.parentId') IS NOT NULL
                 AND NOT (json_extract(json,'$.kind') IS 'tool' AND json_extract(json,'$.status') IS 'failed')
               ) VIRTUAL;
               CREATE INDEX IF NOT EXISTS transcript_item_by_nesting
                 ON transcript_item(session_id, visible, nested, position);"#,
        )?;
    }
    // One row per chat, read on every open: kept in its key's own tree, so
    // finding it is one lookup rather than the key's index and then the row.
    let clustered: bool = transaction.query_row(
        "SELECT sql LIKE '%WITHOUT ROWID%' FROM sqlite_master WHERE name='transcript_projection'",
        [],
        |row| row.get(0),
    )?;
    if !clustered {
        transaction.execute_batch(
            "CREATE TABLE transcript_projection_by_chat (
               session_id TEXT PRIMARY KEY,
               projected_seq INTEGER NOT NULL,
               reset_seq INTEGER NOT NULL,
               fold_version INTEGER NOT NULL DEFAULT 0,
               event_seq INTEGER NOT NULL DEFAULT 0
             ) WITHOUT ROWID;
             INSERT INTO transcript_projection_by_chat
               SELECT session_id, projected_seq, reset_seq, fold_version, event_seq FROM transcript_projection;
             DROP TABLE transcript_projection;
             ALTER TABLE transcript_projection_by_chat RENAME TO transcript_projection;",
        )?;
    }
    // The chat's live subagents and how many have finished, kept on its
    // projection row as its subagents change, so an open reads them with the
    // row rather than every subagent the chat ever ran. Rows from before are
    // marked as an older fold, so they are built again from the chat's last
    // reset before an open reads them.
    if !columns(transaction, "transcript_projection")?
        .iter()
        .any(|name| name == "live_agents")
    {
        transaction.execute_batch(
            "ALTER TABLE transcript_projection ADD COLUMN live_agents TEXT NOT NULL DEFAULT '[]';
             ALTER TABLE transcript_projection ADD COLUMN finished_agents INTEGER NOT NULL DEFAULT 0;
             UPDATE transcript_projection SET fold_version = 0;",
        )?;
    }

    // Where in its record a driver of this process began running the chat,
    // NULL when none does, so a chat whose driver died with the server is
    // handed back on the next start rather than read again from where its
    // driver was attached (bw-6n29).
    if !columns(transaction, "session")?
        .iter()
        .any(|name| name == "driven_from")
    {
        transaction.execute_batch("ALTER TABLE session ADD COLUMN driven_from INTEGER;")?;
    }

    // A chat is kept as its items, subagents and settings alone; there is no log
    // of the events that built them. What the items cannot answer is kept in
    // these, each written as the event arrives:
    //
    // - `provider_event`: the provider's id for each event it sent, so one it
    //   sends again (a reload, a resume, a replayed record) is not shown twice.
    // - `chat_notice`: the notices (sign-in, usage limit, the app's asides),
    //   which say what still stands and are put back after a reset.
    // - `tool_detail`: a call's whole input, output and change; its item keeps
    //   them cut to a few thousand characters. Also the file a command sent to
    //   the background goes on writing to.
    // - `chat_change`: when each chat last changed, on one count across every
    //   chat, so the search and storage indexes read only the chats that did.
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS provider_event (
           session_id TEXT NOT NULL,
           provider TEXT NOT NULL,
           thread_id TEXT NOT NULL,
           event_id TEXT NOT NULL,
           PRIMARY KEY (session_id, provider, thread_id, event_id)
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS chat_notice (
           session_id TEXT NOT NULL,
           seq INTEGER NOT NULL,
           at TEXT NOT NULL,
           type TEXT NOT NULL,
           signal_id TEXT,
           signal_kind TEXT,
           phase TEXT,
           replay INTEGER NOT NULL DEFAULT 0,
           json TEXT NOT NULL,
           PRIMARY KEY (session_id, seq)
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS chat_notice_by_kind ON chat_notice(signal_kind, session_id);
         CREATE TABLE IF NOT EXISTS tool_detail (
           session_id TEXT NOT NULL,
           tool_call_id TEXT NOT NULL,
           input TEXT,
           output TEXT,
           diff TEXT,
           PRIMARY KEY (session_id, tool_call_id)
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS chat_change (
           session_id TEXT PRIMARY KEY,
           changed INTEGER NOT NULL
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS chat_change_by_count ON chat_change(changed);",
    )?;
    if !columns(transaction, "tool_detail")?
        .iter()
        .any(|name| name == "background_output")
    {
        transaction.execute_batch("ALTER TABLE tool_detail ADD COLUMN background_output TEXT;")?;
        mark_background_outputs(transaction)?;
    }
    // What a chat's counts and its last reply are, kept as each event arrives.
    let projection_columns = columns(transaction, "transcript_projection")?;
    for column in [
        "replied_seq",
        "turns",
        "tool_calls",
        "subagents",
        "forgettings",
        "entries",
        "timeline",
    ] {
        if !projection_columns.iter().any(|name| name == column) {
            transaction.execute_batch(&format!(
                "ALTER TABLE transcript_projection ADD COLUMN {column} INTEGER NOT NULL DEFAULT 0;"
            ))?;
        }
    }
    // A subagent's rows, found by the call that started it.
    if !columns(transaction, "transcript_item")?
        .iter()
        .any(|name| name == "parent_id")
    {
        transaction.execute_batch(
            "ALTER TABLE transcript_item ADD COLUMN parent_id TEXT
               GENERATED ALWAYS AS (json_extract(json,'$.parentId')) VIRTUAL;
             CREATE INDEX IF NOT EXISTS transcript_item_by_parent
               ON transcript_item(session_id, parent_id, position) WHERE parent_id IS NOT NULL;",
        )?;
    }

    // Tasks (docs/tasks.md): the app's own record of work, keyed by project
    // and number, with one event row per change.
    super::tasks::ensure_schema(transaction)?;
    super::grids::ensure_schema(transaction)?;
    // What the user has read and a device been told of what waits on them
    // besides a chat's own question (`waiting.rs`).
    super::waiting::ensure_schema(transaction)?;
    // Chats that ask to merge over uncommitted changes (`merge_request.rs`).
    super::merge_request::ensure_schema(transaction)?;
    // Each item's way through a workflow (`workflows.rs`).
    super::workflows::ensure_schema(transaction)?;
    // The repositories an agent may start in (`repository_trust.rs`).
    super::repository_trust::ensure_schema(transaction)?;
    // Topic ledgers and watchers (`ledger.rs`).
    super::ledger::ensure_schema(transaction)?;
    // What changed when, for every window's copies (`changes.rs`). Last: its
    // triggers sit on the tables made above.
    super::changes::ensure_schema(transaction)?;

    one_row_per_external_chat(transaction)
}

/// Read once, for calls stored before the file they write to had a column,
/// which of them name one. Only work that still runs is ever asked about, so
/// only its calls are read.
fn mark_background_outputs(transaction: &Transaction<'_>) -> rusqlite::Result<()> {
    let running: Vec<(String, String, String, String)> = transaction
        .prepare(
            r#"SELECT session.provider, detail.session_id, detail.tool_call_id, json_extract(detail.output,'$')
                 FROM transcript_projection AS chat
                 JOIN session ON session.id = chat.session_id
                 JOIN json_each(chat.live_agents) AS agent
                 JOIN tool_detail AS detail ON detail.session_id = chat.session_id
                  AND detail.tool_call_id = json_extract(agent.value,'$.toolCallId')
                WHERE chat.live_agents <> '[]' AND json_type(detail.output) = 'text'"#,
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (provider, session_id, call, answer) in running {
        if let Some(file) = crate::provider_cli::background_output(&provider, &answer) {
            transaction.execute(
                "UPDATE tool_detail SET background_output=?3 WHERE session_id=?1 AND tool_call_id=?2",
                params![session_id, call, file.to_string_lossy()],
            )?;
        }
    }
    Ok(())
}

/**
 * One row per external session (a chat open in another program), enforced by the database.
 *
 * A chat opened in a terminal is discovered rather than created here, and the
 * discovery caches a row for it the first time it is seen. Two of those
 * requests in flight at once each looked, each found nothing, and each cached
 * a row: the recovery for that race asked the database which row had won, and
 * the database had no opinion, because nothing said the pair was unique.
 * Measured on a real install: four rows for one terminal chat, all four
 * written in the same millisecond, all four drawn in the sidebar under the
 * same name (bw-t26l.20).
 *
 * So the pair is made unique, once, and the duplicates already written are
 * collapsed onto the row that read the most of the chat. What the losers hold
 * of the transcript is a shorter copy of the same conversation and is read
 * again from the provider on the next open; what they hold of the user's own
 * work — the cards they were linked to, the spend they were billed — is moved
 * onto the survivor rather than dropped.
 */
fn one_row_per_external_chat(transaction: &Transaction<'_>) -> rusqlite::Result<()> {
    let already: Option<String> = transaction
        .query_row(
            "SELECT name FROM sqlite_master WHERE type='index' AND name='session_by_external'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if already.is_some() {
        return Ok(());
    }

    // The survivor of each group, and every row it replaces. Ordered by how
    // much of the chat each one actually read, so the row the user has been
    // looking at is the one that stays.
    let mut statement = transaction.prepare(
        r#"SELECT provider, external_id, id,
                  COALESCE((SELECT event_seq FROM transcript_projection
                             WHERE transcript_projection.session_id = session.id), 0) AS depth
             FROM session
            WHERE external_id IS NOT NULL
              AND EXISTS (SELECT 1 FROM session AS peer
                           WHERE peer.provider = session.provider
                             AND peer.external_id = session.external_id
                             AND peer.id <> session.id)
            ORDER BY provider, external_id, depth DESC,
                     COALESCE(last_spoke_at, last_active_at) DESC, created_at DESC, id"#,
    )?;
    let ranked: Vec<(String, String)> = statement
        .query_map([], |row| {
            Ok((
                format!(
                    "{}\u{0}{}",
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?
                ),
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);

    let mut winner: Option<String> = None;
    let mut group = String::new();
    for (key, id) in ranked {
        if key != group {
            group = key;
            winner = Some(id);
            continue;
        }
        let Some(keep) = winner.as_deref() else {
            continue;
        };
        // The user's own work first, so nothing of theirs is deleted with
        // the row. `OR IGNORE` because the survivor may already carry the
        // same card or the same billed turn.
        transaction.execute(
            "UPDATE OR IGNORE bead_link SET session_id = ?1 WHERE session_id = ?2",
            [keep, id.as_str()],
        )?;
        transaction.execute(
            "UPDATE OR IGNORE turn SET session_id = ?1 WHERE session_id = ?2",
            [keep, id.as_str()],
        )?;
        for table in [
            "event",
            "message",
            "bead_link",
            "turn",
            "summary_run",
            "transcript_item",
            "transcript_agent",
            "transcript_projection",
            "view_event",
            "provider_event",
            "chat_notice",
            "tool_detail",
        ] {
            if !table_exists(transaction, table)? {
                continue;
            }
            transaction.execute(
                &format!("DELETE FROM {table} WHERE session_id = ?1"),
                [id.as_str()],
            )?;
        }
        transaction.execute("DELETE FROM session WHERE id = ?1", [id.as_str()])?;
    }

    transaction.execute_batch(
        "CREATE UNIQUE INDEX session_by_external ON session(provider, external_id)
           WHERE external_id IS NOT NULL;",
    )
}

fn columns(transaction: &Transaction<'_>, table: &str) -> rusqlite::Result<Vec<String>> {
    debug_assert!(matches!(
        table,
        "session"
            | "event"
            | "transcript_projection"
            | "session_notice"
            | "queued_message"
            | "tool_detail"
            | "transcript_item"
    ));
    let mut statement = transaction.prepare(&format!("PRAGMA table_xinfo({table})"))?;
    let found = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect();
    found
}

#[cfg(test)]
impl Store {
    /// Run `run` and count the pages SQLite took from the file meanwhile.
    /// The file is read through calls rather than mapped for the count, so
    /// it says what the reads needed, not what the machine had in memory.
    pub(crate) fn pages_read<R>(&self, run: impl FnOnce() -> R) -> (R, i64) {
        self.connection.execute_batch("PRAGMA mmap_size = 0").unwrap();
        let missed = |reset: bool| {
            let (mut current, mut highest) = (0, 0);
            // SAFETY: the handle is this open connection's, used on its thread.
            unsafe {
                rusqlite::ffi::sqlite3_db_status(
                    self.connection.handle(),
                    rusqlite::ffi::SQLITE_DBSTATUS_CACHE_MISS,
                    &mut current,
                    &mut highest,
                    i32::from(reset),
                );
            }
            i64::from(current)
        };
        missed(true);
        let result = run();
        (result, missed(false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether an item takes a place on a chat's page: the chat's own, or a
    /// subagent's call that failed.
    fn item_counts_toward_page(item: &Value) -> bool {
        if !item_visible(item) {
            return false;
        }
        let nested = matches!(item["kind"].as_str(), Some("tool" | "message" | "thinking"))
            && item["parentId"].as_str().is_some();
        !nested || (item["kind"] == "tool" && item["status"] == "failed")
    }

    /// A screenshot read by a tool is stored as a note, not as megabytes of
    /// base64; rows stored before are cleaned by the background pass, and
    /// short text and the `image` event are left alone (bw-xeeqg.14).
    /// Finding a chat by the provider's id reads the two indexes that hold it,
    /// not every chat (bw-xeeqg.11).
    #[test]
    fn a_chat_is_found_by_its_provider_id_without_reading_every_chat() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("workbench.db")).unwrap();
        let plan: Vec<String> = store
            .connection
            .prepare(
                r#"EXPLAIN QUERY PLAN SELECT session.* FROM session
                    WHERE session.id IN (
                      SELECT id FROM session WHERE external_id = ?1
                      UNION
                      SELECT session_id FROM session_external_alias WHERE external_id = ?1
                    )
                    ORDER BY session.last_active_at DESC LIMIT 1"#,
            )
            .unwrap()
            .query_map(["x"], |row| row.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            plan.iter().all(|step| !step.starts_with("SCAN session")),
            "{plan:?}"
        );
        assert!(plan.iter().any(|step| step.contains("session_by_external_id")), "{plan:?}");
        assert!(
            plan.iter().any(|step| step.contains("session_external_alias_by_external_id")),
            "{plan:?}"
        );
    }

    #[test]
    fn tool_events_keep_no_base64_images() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        store
            .create_session(&session("chat", "claude", None, "2026-09-27T00:00:00Z"))
            .unwrap();
        let image = "/9j/".to_string() + &"A".repeat(200_000);
        let data_url = format!("data:image/png;base64,{image}");
        let completed = |seq: i64| -> Event {
            serde_json::from_value(json!({
                "type":"tool.completed", "sessionId":"chat", "seq":seq, "at":"now",
                "toolCallId":format!("call-{seq}"), "ok":true, "output":"read 1 page",
                "acp":{"rawOutput":[{"type":"image","source":{"type":"base64","data":image}}],
                       "content":[{"content":{"type":"image","data":image}}]}
            }))
            .unwrap()
        };
        let image: Event = serde_json::from_value(json!({
            "type":"image", "sessionId":"chat", "seq":2, "at":"now", "image":{"dataUrl":data_url}
        }))
        .unwrap();
        assert!(store.append_event(&completed(1)).unwrap());
        assert!(store.append_event(&image).unwrap());
        let stored = |seq: i64| -> String {
            store
                .connection
                .query_row("SELECT json FROM recorded_event WHERE session_id='chat' AND seq=?1", [seq], |row| row.get(0))
                .unwrap()
        };

        let fresh: Value = serde_json::from_str(&stored(1)).unwrap();
        assert!(stored(1).len() < 1_000, "{} bytes stored", stored(1).len());
        assert_eq!(fresh["acp"]["rawOutput"][0]["source"]["data"], "[200004 bytes of base64 not stored]");
        assert_eq!(fresh["output"], "read 1 page");
        assert!(stored(2).len() > 200_000, "the image itself is kept");

        assert!(!is_base64_run(&"word ".repeat(2_000)));
    }

    #[test]
    fn a_replaced_provider_id_still_resolves_to_its_original_chat() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("workbench.db")).unwrap();
        store
            .create_session(&session(
                "chat",
                "codex",
                Some("rollout-gone"),
                "2026-09-13T00:00:00Z",
            ))
            .unwrap();
        store
            .update_session(
                "chat",
                SessionPatch {
                    external_id: Some(Some("replacement".into())),
                    ..SessionPatch::default()
                },
                None,
            )
            .unwrap();

        assert_eq!(
            store
                .session_by_external_id("rollout-gone")
                .unwrap()
                .unwrap()
                .id,
            "chat"
        );
        assert_eq!(
            store
                .session_by_external_id("replacement")
                .unwrap()
                .unwrap()
                .id,
            "chat"
        );
    }

    /// `atelier tool chat read` prints the whole chat in order, and the
    /// person's turns as they typed them, not with Atelier's blocks (bw-mi3s.3).
    #[test]
    fn a_chat_reads_back_in_order_in_the_persons_own_words() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("workbench.db")).unwrap();
        store.create_session(&session("chat", "claude", None, "2026-09-25T00:00:00Z")).unwrap();
        let said = [
            ("u1", "user", "Look at @bead:bw-1\n\n<atelier_references>\nadded\n</atelier_references>", "2026-09-25T00:00:01Z"),
            ("a1", "assistant", "It is in progress.", "2026-09-25T00:00:02Z"),
            ("u2", "user", "Thanks", "2026-09-25T00:00:03Z"),
        ];
        for (id, role, text, at) in said {
            store.open_message("chat", id, role, at).unwrap();
            store.grow_message("chat", id, text).unwrap();
        }
        let text = store.chat_text("chat").unwrap();
        assert!(!text.contains("atelier_references"), "{text}");
        assert!(text.starts_with("User: Look at @bead:bw-1"), "{text}");
        let assistant = text.find("Assistant: It is in progress.").unwrap();
        assert!(assistant < text.find("User: Thanks").unwrap(), "{text}");
    }

    /// A watcher's notes, a worker's report and a team note are lines of the
    /// conversation, so `atelier tool chat read` prints what they say; only
    /// context Atelier added (guidance, ledger, references) is left out.
    #[test]
    fn a_chat_reads_back_with_the_notes_and_reports_it_was_sent() {
        use super::super::metadata::{added_by_atelier, LEDGER, TEAM_NOTES, WATCHER_NOTES, WORKER_REPORT};
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("workbench.db")).unwrap();
        store.create_session(&session("chat", "claude", None, "2026-09-25T00:00:00Z")).unwrap();
        let note = format!("Verification guard notes\n\n{}", added_by_atelier(WATCHER_NOTES, "> 42 tests fail\n\nThe run was on a stale build."));
        let report = format!("Worker \"Fix\" finished\n\n{}", added_by_atelier(WORKER_REPORT, "All 12 cases pass."));
        let team = format!("Message from chat \"Other\"\n\n{}", added_by_atelier(TEAM_NOTES, "I renamed login()."));
        let ledger = format!("Go on\n\n{}", added_by_atelier(LEDGER, "LEDGER SUMMARY"));
        let said = [
            ("u1", "user", note.as_str(), "2026-09-25T00:00:01Z"),
            ("u2", "user", report.as_str(), "2026-09-25T00:00:02Z"),
            ("u3", "user", team.as_str(), "2026-09-25T00:00:03Z"),
            ("u4", "user", ledger.as_str(), "2026-09-25T00:00:04Z"),
        ];
        for (id, role, text, at) in said {
            store.open_message("chat", id, role, at).unwrap();
            store.grow_message("chat", id, text).unwrap();
        }
        let text = store.chat_text("chat").unwrap();
        assert!(text.contains("The run was on a stale build."), "{text}");
        assert!(text.contains("> 42 tests fail"), "{text}");
        assert!(text.contains("All 12 cases pass."), "{text}");
        assert!(text.contains("I renamed login()."), "{text}");
        assert!(!text.contains("LEDGER SUMMARY"), "{text}");
        assert!(!text.contains("<atelier_"), "{text}");
    }

    #[test]
    fn recovering_connections_preserves_stopped_and_failed_outcomes() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("workbench.db")).unwrap();
        for state in ["stopped", "errored", "streaming"] {
            let mut row = session(state, "codex", Some(state), "2026-09-11T00:00:00Z");
            row.state = state.into();
            store.create_session(&row).unwrap();
        }
        assert_eq!(store.mark_all_dormant().unwrap(), 1);
        assert_eq!(store.get_session("stopped").unwrap().unwrap().state, "stopped");
        assert_eq!(store.get_session("errored").unwrap().unwrap().state, "errored");
        assert_eq!(store.get_session("streaming").unwrap().unwrap().state, "dormant");
    }

    /// A message that waited in the queue is later in the transcript than a
    /// question asked while it waited, and does not close it at the next start.
    #[test]
    fn a_restart_goes_by_when_a_message_was_written() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("workbench.db")).unwrap();
        let asked = chrono::DateTime::parse_from_rfc3339("2026-09-11T00:00:10Z").unwrap().timestamp_millis();
        for (chat, written_at) in [("written-before", Some(asked - 1)), ("written-after", Some(asked)), ("sent-directly", None)] {
            store.create_session(&session(chat, "claude", Some(chat), "2026-09-11T00:00:00Z")).unwrap();
            let mut message = serde_json::json!({"type":"message.started","sessionId":chat,"seq":0,"at":"2026-09-11T00:00:20Z","messageId":"m","role":"user"});
            if let Some(written_at) = written_at {
                message["writtenAt"] = written_at.into();
            }
            for event in [
                serde_json::json!({"type":"question.requested","sessionId":chat,"seq":0,"at":"2026-09-11T00:00:10Z","requestId":"q","blocking":true,
                    "questions":[{"id":"db","header":"Database","prompt":"Which?","selection":"single","options":[]}]}),
                message,
            ] {
                assert!(store.append_event(&serde_json::from_value(event).unwrap()).unwrap());
            }
        }
        store.mark_all_dormant().unwrap();
        let open = |chat: &str| store.open_questions(chat).unwrap().len();
        assert_eq!((open("written-before"), open("written-after"), open("sent-directly")), (1, 0, 0));
    }

    /// What has been said about a chat outlives the process that said it.
    ///
    /// The whole reason the record moved here. It used to be kept in the
    /// browser tab and in the watcher's memory, and both of those are thrown
    /// away routinely — a phone discards a tab whenever it wants the memory,
    /// and a restart empties a `HashMap` — so everything already read was
    /// announced again the next time anybody looked (bw-altj).
    #[test]
    fn what_has_been_said_about_a_chat_survives_a_restart() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("workbench.db");
        {
            let mut store = Store::open(&file).unwrap();
            store
                .mark_read(&[("chat".to_string(), "errored".to_string())], "2026-09-22T00:00:00Z")
                .unwrap();
            store
                .mark_announced("chat", "idle", "2026-09-22T00:00:00Z")
                .unwrap();
        }

        let store = Store::open(&file).unwrap();
        let notices = store.notices().unwrap();
        assert_eq!(
            notices.get("chat"),
            Some(&Notice {
                read_state: Some("errored".to_string()),
                announced_state: Some("idle".to_string()),
                since: None,
                since_state: None,
            }),
            "what had been said about the chat did not outlive the process"
        );
    }

    /// Reading and announcing are two facts about one chat, not one fact.
    ///
    /// They are written by different callers at different moments, so each has
    /// to be able to land without wiping the other: a push that cleared the
    /// reading would take the row out of the tray before the user ever looked
    /// at it, and a clearing that wiped the announcement would have the next
    /// restart push it all over again.
    #[test]
    fn reading_a_chat_and_announcing_it_do_not_overwrite_each_other() {
        let root = tempfile::tempdir().unwrap();
        let mut store = Store::open(&root.path().join("workbench.db")).unwrap();

        store.mark_announced("chat", "idle", "2026-09-22T00:00:00Z").unwrap();
        store
            .mark_read(&[("chat".to_string(), "idle".to_string())], "2026-09-22T00:01:00Z")
            .unwrap();

        assert_eq!(
            store.notices().unwrap().get("chat"),
            Some(&Notice {
                read_state: Some("idle".to_string()),
                announced_state: Some("idle".to_string()),
                since: None,
                since_state: None,
            }),
            "one of the two facts wrote over the other"
        );

        // And the later word on each wins, rather than a second row appearing.
        store.mark_announced("chat", "errored", "2026-09-22T00:02:00Z").unwrap();
        assert_eq!(store.notices().unwrap().len(), 1, "a chat grew a second row");
        assert_eq!(
            store.notices().unwrap()["chat"].announced_state.as_deref(),
            Some("errored")
        );
    }

    /// When a notification appeared is written down the moment it appears.
    ///
    /// A tray row said what a chat wanted and never when it started wanting it,
    /// so a chat that stopped a minute ago and one that stopped last night read
    /// exactly alike, and nothing anywhere stored the difference (bw-zvgc). The
    /// moment is kept here, where every state change passes, and only an
    /// arrival counts: a chat told again what it is already doing has not
    /// appeared again.
    #[test]
    fn a_chat_reaching_something_worth_saying_writes_down_when() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("workbench.db")).unwrap();
        store
            .create_session(&session("chat", "claude", None, "2026-09-22T00:00:00Z"))
            .unwrap();

        // Working is not news, so there is nothing yet to time.
        store
            .update_session("chat", patched_state("streaming"), None)
            .unwrap();
        assert!(
            store.notices().unwrap().get("chat").is_none(),
            "a chat that was merely working was timed as a notification"
        );

        store
            .update_session("chat", patched_state("errored"), None)
            .unwrap();
        let first = store.notices().unwrap()["chat"].clone();
        assert_eq!(first.since_state.as_deref(), Some("errored"));
        let appeared = first.since.expect("the arrival was not written down");

        // Told again what it is already doing. Nothing appeared, so nothing
        // may be restamped — every notification would read as new otherwise.
        store
            .update_session("chat", patched_state("errored"), None)
            .unwrap();
        assert_eq!(
            store.notices().unwrap()["chat"].since.as_deref(),
            Some(appeared.as_str()),
            "a chat sitting in the state it was already in was timed again"
        );

        // A new thing to say about the same chat is timed from the new thing.
        store
            .update_session("chat", patched_state("idle"), None)
            .unwrap();
        let second = store.notices().unwrap()["chat"].clone();
        assert_eq!(second.since_state.as_deref(), Some("idle"));
        assert!(
            second.since.as_deref() > Some(appeared.as_str()),
            "a chat that went on to say something else kept the old time: {second:?}"
        );
    }

    /// When it appeared outlives the process that saw it appear.
    #[test]
    fn when_a_notification_appeared_survives_a_restart() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("workbench.db");
        let appeared = {
            let store = Store::open(&file).unwrap();
            store
                .create_session(&session("chat", "claude", None, "2026-09-22T00:00:00Z"))
                .unwrap();
            store
                .update_session("chat", patched_state("errored"), None)
                .unwrap();
            store.notices().unwrap()["chat"].since.clone()
        };

        let store = Store::open(&file).unwrap();
        assert_eq!(
            store.notices().unwrap()["chat"].since, appeared,
            "when the notification appeared did not outlive the process"
        );
        assert!(appeared.is_some());
    }

    fn patched_state(state: &str) -> SessionPatch {
        SessionPatch {
            state: Some(state.to_string()),
            ..SessionPatch::default()
        }
    }

    /// A chat that has been removed has nothing left to say.
    #[test]
    fn deleting_a_chat_takes_what_was_said_about_it() {
        let root = tempfile::tempdir().unwrap();
        let mut store = Store::open(&root.path().join("workbench.db")).unwrap();
        store
            .create_session(&session("chat", "claude", None, "2026-09-22T00:00:00Z"))
            .unwrap();
        store
            .mark_read(&[("chat".to_string(), "idle".to_string())], "2026-09-22T00:00:00Z")
            .unwrap();

        store.delete_session("chat").unwrap();

        assert!(
            store.notices().unwrap().is_empty(),
            "a deleted chat left its notice behind"
        );
    }

    pub(super) fn session(id: &str, provider: &str, external_id: Option<&str>, at: &str) -> Session {
        Session {
            id: id.to_string(),
            provider: provider.to_string(),
            external_id: external_id.map(str::to_string),
            project_id: "project-1".to_string(),
            project_path: "/project".to_string(),
            cwd: "/project".to_string(),
            model: Some("model-1".to_string()),
            permission_mode: "default".to_string(),
            effort: Some("high".to_string()),
            collaboration_mode: None,
            profile: None,
            title: Some(format!("Chat {id}")),
            state: "idle".to_string(),
            origin: "app".to_string(),
            created_at: at.to_string(),
            last_active_at: at.to_string(),
            last_spoke_at: None,
            begun_by: None,
            named_by_owner: false,
            auto_approve: false,
            parent_session_id: None,
            workers: None,
        }
    }

    /// A chat keeps the account it was started on across a restart.
    ///
    /// The CLI reads its config directory once, when it is spawned, so the
    /// profile has to survive in the record rather than being asked for again
    /// — otherwise resuming a work chat would quietly reopen it on the
    /// personal login.
    #[test]
    fn a_chat_remembers_which_account_it_runs_on() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();

        let mut named = session("work", "claude", None, "2026-09-11T00:00:00Z");
        named.profile = Some("work".to_string());
        store.create_session(&named).unwrap();
        store
            .create_session(&session("own", "claude", None, "2026-09-11T00:00:00Z"))
            .unwrap();
        drop(store);

        let reopened = Store::open(&path).unwrap();
        assert_eq!(
            reopened.get_session("work").unwrap().unwrap().profile.as_deref(),
            Some("work")
        );
        assert_eq!(
            reopened.get_session("own").unwrap().unwrap().profile,
            None,
            "no profile means the directory the server booted with"
        );
    }

    /// A chat that was in the old "Atelier automatic" mode keeps approving
    /// after auto-approve became its own setting, and is left in the asking
    /// mode its provider was really in (bw-q8ehk.1).
    #[test]
    fn a_chat_in_the_old_automatic_mode_keeps_approving() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        for (id, provider) in [("claude-auto", "claude"), ("codex-auto", "codex"), ("plain", "claude")] {
            store
                .create_session(&session(id, provider, None, "2026-09-11T00:00:00Z"))
                .unwrap();
        }
        store
            .connection
            .execute_batch(
                "UPDATE session SET permission_mode = 'atelierAuto' WHERE id != 'plain';
                 ALTER TABLE session DROP COLUMN auto_approve;",
            )
            .unwrap();
        drop(store);

        let reopened = Store::open(&path).unwrap();
        let claude = reopened.get_session("claude-auto").unwrap().unwrap();
        assert!(claude.auto_approve);
        assert_eq!(claude.permission_mode, "default");
        let codex = reopened.get_session("codex-auto").unwrap().unwrap();
        assert!(codex.auto_approve);
        assert_eq!(codex.permission_mode, "on-request");
        let plain = reopened.get_session("plain").unwrap().unwrap();
        assert!(!plain.auto_approve);
        assert_eq!(plain.permission_mode, "default");

        reopened
            .update_session(
                "plain",
                SessionPatch { auto_approve: Some(true), ..Default::default() },
                None,
            )
            .unwrap();
        assert!(reopened.get_session("plain").unwrap().unwrap().auto_approve);
    }

    /// A name the user typed is known to be theirs without reading the
    /// chat's events, on a database that had renamed chats before the flag
    /// existed as well as on a rename made since (bw-mv45).
    #[test]
    fn a_chat_named_by_hand_is_known_to_be_the_owners() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        for id in ["renamed", "titled", "later"] {
            store
                .create_session(&session(id, "claude", None, "2026-09-11T00:00:00Z"))
                .unwrap();
        }
        let pinned = |id: &str, source: &str| {
            format!(
                r#"{{"type":"session.pinned","sessionId":"{id}","seq":1,"at":"2026-09-11T00:00:00Z","title":"Mine","titleSource":"{source}","permissionMode":null,"model":null,"effort":null,"collaborationMode":null}}"#
            )
        };
        store
            .connection
            .execute_batch("ALTER TABLE session DROP COLUMN named_by_owner;")
            .unwrap();
        drop(store);
        // As an older build logged them.
        let logged: Vec<Event> = [("renamed", "user"), ("titled", "agent")]
            .into_iter()
            .map(|(id, source)| serde_json::from_str(&pinned(id, source)).unwrap())
            .collect();
        write_old_log(&path, &logged);

        let reopened = Store::open(&path).unwrap();
        assert!(reopened.get_session("renamed").unwrap().unwrap().named_by_owner);
        assert!(!reopened.get_session("titled").unwrap().unwrap().named_by_owner);

        reopened
            .update_session(
                "later",
                SessionPatch { named_by_owner: Some(true), ..Default::default() },
                None,
            )
            .unwrap();
        assert!(reopened.get_session("later").unwrap().unwrap().named_by_owner);
    }

    /// What a chat has spent is a running total, and the spend table is a sum.
    ///
    /// Three turns of one chat, each `cost` event naming everything the chat
    /// has used so far. Summed back, that has to be the last event's figure
    /// and not the three added together (bw-t26l.20).
    #[test]
    fn what_a_turn_added_is_recorded_once_however_often_the_running_total_is_said() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        store
            .create_session(&session("chat-1", "claude", None, "2026-08-20T00:00:00.000Z"))
            .unwrap();
        for (at, total) in [
            ("2026-08-20T00:01:00.000Z", 100),
            ("2026-08-20T00:02:00.000Z", 260),
            ("2026-08-20T00:03:00.000Z", 300),
        ] {
            store
                .remember_turn_cost(
                    "chat-1",
                    at,
                    &serde_json::json!({"kind":"tokens","input":total,"output":0,"total":total}),
                )
                .unwrap();
        }
        assert_eq!(
            store.spend().unwrap(),
            [Spend {
                day: "2026-08-20".to_string(),
                project_id: "project-1".to_string(),
                provider: "claude".to_string(),
                usd: 0.0,
                tokens: 300,
            }]
        );

        // A turn that added nothing writes nothing, so the same event arriving
        // twice cannot invent a second turn.
        store
            .remember_turn_cost(
                "chat-1",
                "2026-08-20T00:04:00.000Z",
                &serde_json::json!({"kind":"tokens","input":300,"output":0,"total":300}),
            )
            .unwrap();
        assert_eq!(store.spend().unwrap()[0].tokens, 300);

        // And a chat this store has never heard of is not a row at all.
        store
            .remember_turn_cost(
                "no-such-chat",
                "2026-08-20T00:05:00.000Z",
                &serde_json::json!({"kind":"tokens","total":99}),
            )
            .unwrap();
        assert_eq!(store.spend().unwrap().len(), 1);
    }

    #[test]
    fn workbench_core_store_creates_updates_and_orders_sessions() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        store
            .create_session(&session(
                "older",
                "claude",
                Some("native-older"),
                "2026-08-20T00:00:00.000Z",
            ))
            .unwrap();
        store
            .create_session(&session(
                "newer",
                "codex",
                Some("native-newer"),
                "2026-08-21T00:00:00.000Z",
            ))
            .unwrap();

        store
            .update_session(
                "older",
                SessionPatch {
                    title: Some(Some("Renamed".to_string())),
                    model: Some(None),
                    collaboration_mode: Some(Some("plan".to_string())),
                    state: Some("streaming".to_string()),
                    ..SessionPatch::default()
                },
                Some("2026-08-22T00:00:00.000Z"),
            )
            .unwrap();
        store
            .mark_spoke("newer", "2026-08-23T00:00:00.000Z")
            .unwrap();

        let older = store.get_session("older").unwrap().unwrap();
        assert_eq!(older.title.as_deref(), Some("Renamed"));
        assert_eq!(older.model, None);
        assert_eq!(older.collaboration_mode.as_deref(), Some("plan"));
        assert_eq!(older.state, "streaming");
        assert_eq!(
            store
                .session_by_external_id("native-older")
                .unwrap()
                .unwrap()
                .id,
            "older"
        );
        assert_eq!(
            store
                .list_sessions(Some("project-1"))
                .unwrap()
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            ["newer", "older"]
        );
        assert!(
            store.active_session_ids().unwrap().contains(&"older".to_string()),
            "a streaming chat was not found by the sweep's query"
        );
        assert_eq!(store.mark_all_dormant().unwrap(), 2);
        assert!(
            store.active_session_ids().unwrap().is_empty(),
            "a dormant chat was still offered to the sweep"
        );
        assert!(store
            .list_sessions(None)
            .unwrap()
            .iter()
            .all(|row| row.state == "dormant"));
    }

    #[test]
    fn workbench_core_follower_cursor_belongs_to_the_current_import() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        store
            .create_session(&session(
                "external",
                "claude",
                Some("native-external"),
                "2026-08-21T00:00:00.000Z",
            ))
            .unwrap();

        // Following says nothing about whether this chat was ever read in.
        // Said the other way — and it was — the follower's first tick claimed
        // the import, and the import that arrived seconds later left the page
        // blank because the work looked done (bw-t26l.20).
        store.remember_followed("external", 12_345).unwrap();
        assert_eq!(
            store.imported_by("external").unwrap(),
            None,
            "the follower claimed an import nobody had done"
        );
        assert_eq!(
            store.followed_to("external").unwrap(),
            None,
            "a cursor from before the import was read as though the import had happened"
        );

        store.mark_imported("external").unwrap();
        store.remember_followed("external", 12_345).unwrap();
        assert_eq!(store.followed_to("external").unwrap(), Some(12_345));

        store
            .connection()
            .execute(
                "UPDATE session SET imported_recipe=imported_recipe-1 WHERE id='external'",
                [],
            )
            .unwrap();
        assert_eq!(
            store.followed_to("external").unwrap(),
            None,
            "a byte from an older normalization recipe cannot skip current history"
        );

        store.remember_followed("external", 23_456).unwrap();
        store.mark_imported("external").unwrap();
        assert_eq!(
            store.followed_to("external").unwrap(),
            None,
            "reading the whole record invalidates the incremental follower byte"
        );
    }

    #[test]
    fn a_chat_is_marked_with_the_version_of_its_own_providers_reader() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for cli in crate::provider_cli::all() {
            let provider = cli.about().id;
            store.create_session(&session(provider, provider, Some(&format!("outside-{provider}")), "now")).unwrap();
            store.mark_imported(provider).unwrap();
            assert_eq!(store.imported_by(provider).unwrap(), Some(records::version(provider)));
        }
        assert_eq!(store.mark_imported("no such chat").unwrap(), 0);
    }

    #[test]
    fn steering_menu_never_restores_provider_catalogs() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for row in [
            session("catalog", "codex", Some("thread-1"), "2026-08-20T00:00:00Z"),
            session(
                "migrated",
                "codex",
                Some("thread-2"),
                "2026-08-21T00:00:00Z",
            ),
            session("other", "claude", Some("thread-3"), "2026-08-22T00:00:00Z"),
        ] {
            store.create_session(&row).unwrap();
        }
        let menu: Event = serde_json::from_value(json!({
            "type":"session.menu", "sessionId":"catalog", "seq":1, "at":"now",
            "models":[{"value":"gpt-5","displayName":"GPT-5"}],
            "permissionModes":["on-request"], "efforts":[{"value":"high"}],
            "collaborationModes":[{"value":"plan"}],
            "commands":[{"name":"project-only"}], "skills":["private-skill"],
            "agentDefinitions":[{"name":"private-agent"}],
            "agentControls":["stop","say"]
        }))
        .unwrap();
        assert!(store.append_event(&menu).unwrap());

        assert_eq!(
            store.steering_menu("migrated").unwrap(),
            json!({"configOptions": []})
        );
        assert_eq!(
            store.steering_menu("catalog").unwrap(),
            json!({"configOptions": []})
        );
        assert_eq!(
            store.steering_menu("other").unwrap(),
            json!({"configOptions": []})
        );
    }

    #[test]
    fn migration_removes_catalogs_already_saved_in_chat_history() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        store
            .create_session(&session(
                "chat",
                "codex",
                Some("thread"),
                "2026-08-20T00:00:00Z",
            ))
            .unwrap();
        let menu: Event = serde_json::from_value(json!({
            "type":"session.menu", "sessionId":"chat", "seq":1, "at":"now",
            "models":[{"value":"stale-model"}],
            "configOptions":[{"id":"model","options":[{"value":"stale-model"}]}]
        }))
        .unwrap();
        drop(store);
        write_old_log(&path, &[menu]);

        let connection = Connection::open(&path).unwrap();
        // Rewind to the migration this test is about, found by what it does
        // rather than by being last. Anything added after it would otherwise
        // be replayed here too, and an ALTER that is not idempotent would fail
        // a test that has nothing to do with it.
        let strips_menus = LEGACY_MIGRATIONS
            .iter()
            .position(|migration| migration.contains("'session.menu'"))
            .expect("the menu-stripping migration is in the list");
        connection
            .execute(
                "UPDATE schema_version SET version=?1",
                [strips_menus as i64],
            )
            .unwrap();
        drop(connection);

        let migrated = Store::open(&path).unwrap();
        let menu = migrated
            .view_events("chat")
            .unwrap()
            .into_iter()
            .find(|event| event.kind == EventKind::SessionMenu)
            .unwrap();
        assert!(menu.fields.get("models").is_none());
        assert!(menu.fields.get("configOptions").is_none());
    }

    #[test]
    fn migration_repairs_a_rename_overwritten_by_a_provider_title() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        store.create_session(&session("chat", "codex", Some("thread"), "2026-09-15T00:00:00Z")).unwrap();
        let rename: Event = serde_json::from_value(json!({
            "type":"session.pinned", "sessionId":"chat", "seq":1, "at":"then",
            "permissionMode":null, "model":null, "effort":null,
            "collaborationMode":null, "title":"My title"
        })).unwrap();
        store.update_session("chat", SessionPatch {
            title: Some(Some("Generated title".into())), ..SessionPatch::default()
        }, None).unwrap();
        drop(store);
        write_old_log(&path, &[rename]);

        let connection = Connection::open(&path).unwrap();
        connection.execute(
            "UPDATE schema_version SET version=?1",
            [(LEGACY_MIGRATIONS.len() - 1) as i64],
        ).unwrap();
        drop(connection);

        assert_eq!(Store::open(&path).unwrap().get_session("chat").unwrap().unwrap().title.as_deref(), Some("My title"));
    }

    #[test]
    fn steering_menu_keeps_only_this_sessions_provider_owned_option_values() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for row in [
            session("one", "codex", Some("thread-1"), "2026-08-20T00:00:00Z"),
            session("two", "codex", Some("thread-2"), "2026-08-21T00:00:00Z"),
        ] {
            store.create_session(&row).unwrap();
        }
        for id in ["one", "two"] {
            let menu: Event = serde_json::from_value(json!({
                "type":"session.menu", "sessionId":id, "seq":1, "at":"now",
                "configOptions":[{"id":"fast-mode","name":"Fast mode","type":"boolean","currentValue":false}]
            })).unwrap();
            assert!(store.append_event(&menu).unwrap());
        }
        let pinned: Event = serde_json::from_value(json!({
            "type":"session.pinned", "sessionId":"one", "seq":2, "at":"now",
            "permissionMode":null, "model":null,
            "configOptions":[{"id":"fast-mode","currentValue":true}]
        }))
        .unwrap();
        assert!(store.append_event(&pinned).unwrap());

        assert_eq!(
            store.steering_menu("one").unwrap()["configOptions"][0]["currentValue"],
            true
        );
        assert_eq!(
            store.steering_menu("two").unwrap()["configOptions"],
            json!([])
        );
    }

    /**
     * A chat that was filed under the wrong project stops being offered by it.
     *
     * Provider discovery adopted every chat an adapter listed into whichever
     * project was open, and those rows are on disk: 455 of the 643 filed under
     * one project on the user's machine are located in aspen, in keystone, in
     * /tmp and in the home folder. Reading the folder off the row is what
     * corrects them, so the switch for the agents' own chats — which shows
     * every row for diagnosis — does not bring them back either (bw-t9no.2).
     */
    #[test]
    fn restore_sessions_drop_a_chat_filed_under_a_project_it_is_not_located_in() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for (id, cwd) in [
            ("here", "/project"),
            ("worktree", "/project/worktrees/one"),
            ("another-checkout", "/elsewhere/aspen"),
            ("the-home-folder", "/home/ahsan"),
            ("a-name-that-starts-the-same", "/project-old"),
        ] {
            let mut row = session(id, "claude", None, "2026-08-20T00:00:00Z");
            row.origin = "terminal".into();
            row.cwd = cwd.into();
            store.create_session(&row).unwrap();
        }

        for everything in [false, true] {
            let listed = store
                .list_restore_sessions(Some("project-1"), everything, &[])
                .unwrap()
                .into_iter()
                .map(|row| row.id)
                .collect::<std::collections::HashSet<_>>();
            assert_eq!(
                listed,
                std::collections::HashSet::from(["here".to_string(), "worktree".to_string()]),
                "showing the agents' own chats: {everything}"
            );
        }
    }

    /// A chat saved under the folder its last `cd` named is put back in the
    /// one it was begun in, and leaves the project it only visited
    /// (bw-6twt.1).
    #[test]
    fn a_saved_chat_moves_back_to_the_folder_it_was_begun_in() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let mut row = session("wandered", "claude", Some("ext-1"), "2026-08-20T00:00:00Z");
        row.origin = "terminal".into();
        row.cwd = "/project".into();
        store.create_session(&row).unwrap();
        let listed = |store: &Store| {
            store
                .list_restore_sessions(Some("project-1"), false, &[])
                .unwrap()
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(listed(&store), ["wandered"]);
        let found = vec![
            ("claude".to_string(), "ext-1".to_string(), "/home/person".to_string()),
            ("codex".to_string(), "ext-1".to_string(), "/elsewhere".to_string()),
        ];
        assert_eq!(store.correct_folders(&found).unwrap(), 1);
        assert_eq!(store.get_session("wandered").unwrap().unwrap().cwd, "/home/person");
        assert!(listed(&store).is_empty());
        // Nothing moves a second time.
        assert_eq!(store.correct_folders(&found).unwrap(), 0);
    }

    /// A chat inside a registered project nested in this one is that
    /// project's, not this one's (bw-6twt.1).
    #[test]
    fn restore_sessions_leave_a_nested_projects_chats_to_it() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for (id, cwd) in [("home", "/project"), ("nested", "/project/dev/keystone/server")] {
            let mut row = session(id, "claude", None, "2026-08-20T00:00:00Z");
            row.cwd = cwd.into();
            store.create_session(&row).unwrap();
        }
        let others = [std::path::PathBuf::from("/project/dev/keystone")];
        let listed: Vec<_> = store
            .list_restore_sessions(Some("project-1"), false, &others)
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(listed, ["home"]);
    }

    /// A worktree git keeps outside the project's own folder is still the
    /// project's, so a saved chat located there stays on its list (bw-ggbj.1).
    #[test]
    fn restore_sessions_keep_a_chat_located_in_a_worktree_outside_the_project_folder() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("keystone");
        let beside = root.path().join("worktrees").join("keystone").join("key-1");
        std::fs::create_dir(&project).unwrap();
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .args(args)
                .current_dir(&project)
                .output()
                .expect("git is on the path");
            assert!(
                done.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&done.stderr)
            );
        };
        git(&["init", "-q", "-b", "main", "."]);
        git(&["config", "user.name", "Atelier Tester"]);
        git(&["config", "user.email", "tester@atelier.test"]);
        git(&["config", "commit.gpgsign", "false"]);
        git(&["commit", "-q", "--allow-empty", "-m", "seed"]);
        git(&["worktree", "add", "-q", &beside.display().to_string(), "-b", "key-1"]);
        let beside = beside.canonicalize().unwrap();

        let store = Store::open(&root.path().join("workbench.db")).unwrap();
        for (id, cwd) in [
            ("here", project.clone()),
            ("beside", beside.join("apps").join("web")),
            ("another-checkout", root.path().join("aspen")),
            ("a-name-that-starts-the-same", root.path().join("worktrees").join("keystone").join("key-1-old")),
        ] {
            let mut row = session(id, "claude", None, "2026-08-20T00:00:00Z");
            row.origin = "terminal".into();
            row.project_path = project.display().to_string();
            row.cwd = cwd.display().to_string();
            store.create_session(&row).unwrap();
        }

        for everything in [false, true] {
            let listed = store
                .list_restore_sessions(Some("project-1"), everything, &[])
                .unwrap()
                .into_iter()
                .map(|row| row.id)
                .collect::<std::collections::HashSet<_>>();
            assert_eq!(
                listed,
                std::collections::HashSet::from(["here".to_string(), "beside".to_string()]),
                "showing the agents' own chats: {everything}"
            );
        }
    }

    /**
     * A saved chat an agent started stays out of the list until it is asked for.
     *
     * The restore list answers from the database alone, before provider
     * discovery has finished, so the record's reading of who started a chat is
     * kept on the row the first time it is seen. Without it the rows adopted
     * before there was any such rule filled the list forever: one user's list
     * showed 125 review and harness chats against 63 of their own (bw-p61.17).
     */
    #[test]
    fn restore_sessions_hide_a_saved_chat_an_agent_started() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for id in ["their-own", "the-agents-own", "not-yet-read"] {
            let mut row = session(id, "claude", None, "2026-08-20T00:00:00Z");
            row.origin = "terminal".into();
            store.create_session(&row).unwrap();
        }
        store.mark_begun_by("their-own", "person").unwrap();
        store.mark_begun_by("the-agents-own", "agent").unwrap();

        let listed = |everything| {
            store
                .list_restore_sessions(Some("project-1"), everything, &[])
                .unwrap()
                .into_iter()
                .map(|row| row.id)
                .collect::<std::collections::HashSet<_>>()
        };
        assert_eq!(
            listed(false),
            std::collections::HashSet::from([
                "their-own".to_string(),
                // Never read, so never hidden: a chat is not put out of sight
                // on a guess.
                "not-yet-read".to_string(),
            ])
        );
        assert_eq!(listed(true).len(), 3, "the switch brings the agent's own back");
    }

    /// An untitled chat begun in a terminal is on the quick list, as it is on
    /// the full one. Hiding it made it vanish on every refresh and come back
    /// when discovery finished (bw-og6k).
    #[test]
    fn restore_sessions_keep_untitled_chats_whoever_started_them() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for id in ["empty", "spoken", "titled"] {
            let mut row = session(id, "claude", None, "2026-08-20T00:00:00Z");
            row.title = (id == "titled").then(|| "Kept title".into());
            row.origin = "terminal".into();
            store.create_session(&row).unwrap();
        }
        let message: Event = serde_json::from_value(json!({
            "type":"message.started", "sessionId":"spoken", "seq":1,
            "at":"now", "messageId":"m1", "role":"user"
        }))
        .unwrap();
        assert!(store.append_event(&message).unwrap());

        let normal = store
            .list_restore_sessions(Some("project-1"), false, &[])
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(
            normal,
            std::collections::HashSet::from(["empty".into(), "spoken".into(), "titled".into()])
        );
        assert_eq!(
            store
                .list_restore_sessions(Some("project-1"), true, &[])
                .unwrap()
                .len(),
            3
        );
    }

    /// A chat begun at the New Chat button is on the list from the moment it
    /// is made.
    ///
    /// This is the shape a local chat is deliberately created in: no title, no
    /// message, no model, no driver — it is waiting to be told which model to
    /// use. Under the old title-or-a-message rule it was dropped from the
    /// restore list at once, and unlike Claude and Codex nothing rediscovered
    /// it, so the chat the user had just asked for was never seen again
    /// (bw-u6cl.1). A chat of the same shape begun in a terminal is offered
    /// too (bw-og6k).
    #[test]
    fn restore_sessions_offer_a_chat_the_person_started_here_before_anything_is_said() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();

        let mut started_here = session("local-new", "local", None, "2026-09-04T00:00:00Z");
        started_here.title = None;
        started_here.model = None;
        started_here.origin = "app".into();
        store.create_session(&started_here).unwrap();

        let mut from_outside = session("outside-new", "claude", None, "2026-09-04T00:00:00Z");
        from_outside.title = None;
        from_outside.origin = "terminal".into();
        store.create_session(&from_outside).unwrap();

        let offered = store
            .list_restore_sessions(Some("project-1"), false, &[])
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(
            offered,
            std::collections::HashSet::from(["local-new".to_string(), "outside-new".to_string()])
        );
    }

    #[test]
    fn the_model_a_local_chat_was_last_started_on_is_remembered_across_projects() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();

        let mut older = session("local-old", "local", None, "2026-09-01T00:00:00Z");
        older.model = Some("ollama::gemma".into());
        store.create_session(&older).unwrap();

        // A newer chat in another project still speaks for this machine.
        let mut newer = session("local-new", "local", None, "2026-09-03T00:00:00Z");
        newer.model = Some("ollama::qwen".into());
        newer.project_id = "project-2".into();
        store.create_session(&newer).unwrap();

        // A chat that never chose one cannot be the answer, however recent.
        let mut unanswered = session("local-blank", "local", None, "2026-09-04T00:00:00Z");
        unanswered.model = None;
        store.create_session(&unanswered).unwrap();

        assert_eq!(
            store.last_model_for_provider("local").unwrap().as_deref(),
            Some("ollama::qwen")
        );
        assert_eq!(store.last_model_for_provider("goose").unwrap(), None);
    }

    #[test]
    fn workbench_core_store_appends_once_and_keeps_search_costs_and_links() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        store
            .create_session(&session(
                "chat-1",
                "claude",
                Some("native-1"),
                "2026-08-20T00:00:00.000Z",
            ))
            .unwrap();
        let live: Event = serde_json::from_value(serde_json::json!({
            "seq": 1,
            "sessionId": "chat-1",
            "at": "2026-08-20T00:00:01.000Z",
            "type": "text.delta",
            "messageId": "answer-1",
            "text": "kept exactly",
            "providerEvent": {
                "provider": "claude",
                "threadId": "native-1",
                "eventId": "answer-1:text:0",
                "delivery": "live"
            }
        }))
        .unwrap();
        let replay: Event = serde_json::from_value(serde_json::json!({
            "seq": 2,
            "sessionId": "chat-1",
            "at": "2026-08-20T00:00:01.000Z",
            "type": "text.delta",
            "messageId": "answer-1",
            "text": "kept exactly",
            "providerEvent": {
                "provider": "claude",
                "threadId": "native-1",
                "eventId": "answer-1:text:0",
                "delivery": "replay"
            }
        }))
        .unwrap();
        assert!(store.append_event(&live).unwrap());
        assert!(!store.append_event(&replay).unwrap());
        assert_eq!(store.next_seq("chat-1").unwrap(), 2);
        assert_eq!(store.events_since("chat-1", 0).unwrap(), [live]);

        store
            .open_message(
                "chat-1",
                "answer-1",
                "assistant",
                "2026-08-20T00:00:01.000Z",
            )
            .unwrap();
        store
            .grow_message("chat-1", "answer-1", "100% kept exactly")
            .unwrap();
        let found = store.search("% kept", 100).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text, "100% kept exactly");

        store
            .remember_turn(&Turn {
                session_id: "chat-1".to_string(),
                project_id: "project-1".to_string(),
                provider: "claude".to_string(),
                at: "2026-08-20T00:01:00.000Z".to_string(),
                usd: Some(0.25),
                input: None,
                output: None,
                total: None,
            })
            .unwrap();
        store
            .remember_turn(&Turn {
                session_id: "codex-chat".to_string(),
                project_id: "project-1".to_string(),
                provider: "codex".to_string(),
                at: "2026-08-20T00:02:00.000Z".to_string(),
                usd: None,
                input: Some(10),
                output: Some(20),
                total: Some(30),
            })
            .unwrap();
        assert_eq!(
            store.spend().unwrap(),
            [
                Spend {
                    day: "2026-08-20".to_string(),
                    project_id: "project-1".to_string(),
                    provider: "claude".to_string(),
                    usd: 0.25,
                    tokens: 0,
                },
                Spend {
                    day: "2026-08-20".to_string(),
                    project_id: "project-1".to_string(),
                    provider: "codex".to_string(),
                    usd: 0.0,
                    tokens: 30,
                },
            ]
        );

        store.retract_message("chat-1", "answer-1").unwrap();
        assert!(store.search("kept", 100).unwrap().is_empty());
    }

    #[test]
    fn workbench_core_projection_pages_visible_rows_and_persists_agents() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/workbench-contract.json"))
                .unwrap();
        let events = fixture["events"].as_array().unwrap();
        for source in &events[..events.len() - 1] {
            let event: Event = serde_json::from_value(source.clone()).unwrap();
            assert!(store.append_event(&event).unwrap());
        }

        let newest = store.transcript_items("session-1", None, 3).unwrap();
        // The watermark is the newest event stored, whether or not it drew a
        // row: the two the queue writes draw none (bw-r54j.1).
        assert_eq!(newest.newest_seq, 39);
        assert!(
            newest.items.len() <= 6,
            "one primary page plus one subagent tail"
        );
        assert!(newest.has_older);
        assert_eq!(
            newest
                .items
                .iter()
                .filter(|item| item_counts_toward_page(item))
                .map(|item| item["kind"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["plan", "provider_message", "notice"]
        );
        // The detail note exists in the durable projection but cannot consume
        // a visible transcript page slot.
        assert_eq!(
            store
                .connection()
                .query_row(
                    "SELECT visible FROM transcript_item WHERE item_key = 'note:note-1'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap(),
            0
        );
        let older = store
            .transcript_items("session-1", newest.cursor, 20)
            .unwrap();
        assert_eq!(older.items.len(), 5);
        assert!(!older.has_older);
        let agents = store.projected_agents("session-1").unwrap();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0]["state"], "done");
        assert_eq!(agents[0]["result"], "Looks good");

        let reset: Event = serde_json::from_value(events.last().unwrap().clone()).unwrap();
        assert!(store.append_event(&reset).unwrap());
        assert!(store
            .transcript_items("session-1", None, 40)
            .unwrap()
            .items
            .is_empty());
        assert!(store.projected_agents("session-1").unwrap().is_empty());
    }

    #[test]
    fn workbench_core_projection_catches_up_only_touched_rows() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for value in [
            json!({"type":"message.started","sessionId":"chat","seq":1,"at":"now","messageId":"old","role":"user"}),
            json!({"type":"text.delta","sessionId":"chat","seq":2,"at":"now","messageId":"old","text":"kept"}),
            json!({"type":"message.completed","sessionId":"chat","seq":3,"at":"now","messageId":"old"}),
        ] {
            assert!(store
                .append_event(&serde_json::from_value(value).unwrap())
                .unwrap());
        }
        assert_eq!(
            store
                .transcript_items("chat", None, 40)
                .unwrap()
                .items
                .len(),
            1
        );
        let before: i64 = store
            .connection()
            .query_row(
                "SELECT updated_seq FROM transcript_item WHERE session_id='chat' AND item_key='message:old'",
                [],
                |row| row.get(0),
            )
            .unwrap();

        let notice: Event = serde_json::from_value(json!({
            "type":"notice","sessionId":"chat","seq":4,"at":"later","text":"new"
        }))
        .unwrap();
        assert!(store.append_event(&notice).unwrap());
        let page = store.transcript_items("chat", None, 40).unwrap();
        assert_eq!(page.items.len(), 2);
        let after: i64 = store
            .connection()
            .query_row(
                "SELECT updated_seq FROM transcript_item WHERE session_id='chat' AND item_key='message:old'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(after, before, "an unrelated tail event rewrote old history");
    }

    /// Opening a chat reads the events of the rows it shows and no others.
    ///
    /// The first page picked its events by the ids inside each event's JSON,
    /// so it read every tool result, progress report and image the chat had
    /// ever stored: a gigabyte on the user's busiest chat, on the one thread
    /// every send and stop waits behind. An old call's result is stored here
    /// as text that is not JSON at all, so a page that so much as looks inside
    /// it fails. A chat stored before the id rows existed gets them filled
    /// the first time, and the page and the pruning of progress come out the
    /// same (bw-0xeav.1).
    /// A subagent's call files its events under the call as their parent, so a
    /// page tells the chat's own rows from the subagent's without reading any
    /// event's JSON. A chat an older build filed has no such ids: its old mark
    /// is dropped when the store opens, and the chat is filled once more
    /// (bw-xeeqg.2).
    #[test]
    fn a_subagents_rows_are_told_apart_by_their_parent_id() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        let append = |store: &Store, value: serde_json::Value| {
            assert!(store
                .append_event(&serde_json::from_value(value).unwrap())
                .unwrap());
        };
        append(&store, json!({"type":"tool.started","sessionId":"chat","seq":1,"at":"now","toolCallId":"task","name":"Task"}));
        append(&store, json!({"type":"tool.started","sessionId":"chat","seq":2,"at":"now","toolCallId":"child","name":"Read","parentToolCallId":"task"}));
        append(&store, json!({"type":"message.started","sessionId":"chat","seq":3,"at":"now","messageId":"inner","role":"assistant","parentToolCallId":"task"}));
        append(&store, json!({"type":"text.delta","sessionId":"chat","seq":4,"at":"now","messageId":"inner","text":"looking","parentToolCallId":"task"}));
        append(&store, json!({"type":"tool.completed","sessionId":"chat","seq":5,"at":"now","toolCallId":"task","status":"completed"}));
        append(&store, json!({"type":"message.started","sessionId":"chat","seq":6,"at":"now","messageId":"outer","role":"assistant"}));
        append(&store, json!({"type":"text.delta","sessionId":"chat","seq":7,"at":"now","messageId":"outer","text":"done"}));

        let page = store.transcript_items("chat", None, 20).unwrap();
        let parent_of = |id: &str| {
            page.items
                .iter()
                .find(|item| item["id"] == id)
                .map(|item| item["parentId"].clone())
        };
        assert_eq!(parent_of("task"), Some(serde_json::Value::Null));
        assert_eq!(parent_of("outer"), Some(serde_json::Value::Null));
        assert_eq!(parent_of("child"), Some(json!("task")));
    }

    /// Reopening a chat still shows the image an agent read.
    ///
    /// The manager's report: "images dont show when we reload a chat (the
    /// images that usually show when agent reads an image)". The read goes
    /// through the stored rows, not through the browser's own fold, and the
    /// image rides an event that names the CALL rather than a message. This
    /// is the whole road -- record the events, then read the page back the way
    /// a reopened chat does (bw-343e.1).
    #[test]
    fn an_image_an_agent_read_is_still_there_when_the_chat_is_reopened() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let mut seq = 0;
        let mut append = |body: Value| {
            seq += 1;
            let mut object = body.as_object().unwrap().clone();
            object.insert("sessionId".into(), json!("looked"));
            object.insert("seq".into(), json!(seq));
            object.insert("at".into(), json!("now"));
            assert!(store
                .append_event(&serde_json::from_value(Value::Object(object)).unwrap())
                .unwrap());
        };
        let image = json!({
            "mime":"image/png",
            "dataUrl":"data:image/png;base64,iVBORw0KGgo=",
            "alt":"Tool image"
        });
        append(json!({"type":"tool.started","toolCallId":"read","name":"Read","title":"Read shot.png"}));
        append(json!({"type":"image","messageId":null,"toolCallId":"read","image":image}));
        append(json!({"type":"tool.completed","toolCallId":"read","ok":true}));

        let page = store.transcript_items("looked", None, 40).unwrap();
        let call = page
            .items
            .iter()
            .find(|item| item["kind"] == "tool" && item["id"] == "read")
            .expect("the call is on the page");
        assert_eq!(
            call["images"],
            json!([image]),
            "the image is read back onto the call that answered with it: {call:?}"
        );

        // The other road into the same chat: the folded rows the store keeps as
        // a cache. Paging back through an open chat is served from there, and
        // it dropped the image for its own separate reason.
        let cached: Vec<Value> = store
            .connection
            .prepare("SELECT json FROM transcript_item WHERE session_id='looked'")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(|json| serde_json::from_str(&json.unwrap()).unwrap())
            .collect();
        let folded = cached
            .iter()
            .find(|item| item["kind"] == "tool" && item["id"] == "read")
            .expect("the call has a folded row");
        assert_eq!(
            folded["images"],
            json!([image]),
            "the folded row keeps the image too: {folded:?}"
        );
    }

    /// Opening a chat walks its newest ids back and stops once the page is
    /// full. Seeking the ids by prefix read every id row the chat ever had,
    /// seconds on a long chat from a cold disk, so a chat ten times longer
    /// must cost exactly the same to open (bw-yg67a.1).
    #[test]
    fn opening_a_chat_reads_the_same_rows_however_long_it_grows() {
        fn open_cost(turns: usize) -> (u64, usize, bool) {
            let directory = tempfile::tempdir().unwrap();
            let store = Store::open(&directory.path().join("workbench.db")).unwrap();
            let mut seq = 0;
            let mut append = |body: Value| {
                seq += 1;
                let mut object = body.as_object().unwrap().clone();
                object.insert("sessionId".into(), json!("long"));
                object.insert("seq".into(), json!(seq));
                object.insert("at".into(), json!("now"));
                assert!(store
                    .append_event(&serde_json::from_value(Value::Object(object)).unwrap())
                    .unwrap());
            };
            for turn in 0..turns {
                for (role, id) in [("user", format!("ask-{turn}")), ("assistant", format!("say-{turn}"))] {
                    append(json!({"type":"message.started","messageId":id,"role":role}));
                    append(json!({"type":"text.delta","messageId":id,"text":format!("turn {turn}")}));
                    append(json!({"type":"message.completed","messageId":id}));
                }
                let call = format!("call-{turn}");
                append(json!({"type":"tool.started","toolCallId":call,"name":"Agent","input":{}}));
                append(json!({"type":"agent.started","agentId":format!("subagent-{turn}"),"toolCallId":call}));
                let child = format!("child-{turn}");
                append(json!({"type":"message.started","messageId":child,"role":"assistant","parentToolCallId":call}));
                append(json!({"type":"text.delta","messageId":child,"text":"helping"}));
                append(json!({"type":"message.completed","messageId":child}));
                append(json!({"type":"tool.completed","toolCallId":call,"output":"done"}));
                append(json!({"type":"notice","text":format!("notice {turn}")}));
            }
            // The first open may file an old chat's ids; measure the next.
            store.transcript_items("long", None, 40).unwrap();
            let steps = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
            let counter = steps.clone();
            store.connection().progress_handler(
                1,
                Some(move || {
                    counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    false
                }),
            );
            let page = store.transcript_items("long", None, 40).unwrap();
            store.connection().progress_handler(1, None::<fn() -> bool>);
            (
                steps.load(std::sync::atomic::Ordering::Relaxed),
                page.items.len(),
                page.has_older,
            )
        }

        let short = open_cost(200);
        let long = open_cost(2_000);
        assert_eq!(short.1, long.1);
        assert!(short.2 && long.2);
        assert_eq!(
            short.0, long.0,
            "a chat ten times longer cost more to open: {short:?} against {long:?}"
        );
    }

    #[test]
    fn subagent_history_cannot_consume_the_parent_transcript_page() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let mut seq = 0;
        let mut append = |body: Value| {
            seq += 1;
            let mut object = body.as_object().unwrap().clone();
            object.insert("sessionId".into(), json!("nested"));
            object.insert("seq".into(), json!(seq));
            object.insert("at".into(), json!("now"));
            assert!(store
                .append_event(&serde_json::from_value(Value::Object(object)).unwrap())
                .unwrap());
        };
        for index in 0..45 {
            append(
                json!({"type":"message.started","messageId":format!("root-{index}"),"role":"assistant"}),
            );
            append(
                json!({"type":"text.delta","messageId":format!("root-{index}"),"text":format!("root {index}")}),
            );
            append(json!({"type":"message.completed","messageId":format!("root-{index}")}));
        }
        for index in 0..80 {
            append(
                json!({"type":"message.started","messageId":format!("child-{index}"),"role":"assistant","parentToolCallId":"spawn"}),
            );
            append(
                json!({"type":"text.delta","messageId":format!("child-{index}"),"text":format!("child {index}")}),
            );
            append(json!({"type":"message.completed","messageId":format!("child-{index}")}));
        }

        let newest = store.transcript_items("nested", None, 40).unwrap();
        let primary = newest
            .items
            .iter()
            .filter(|item| item_counts_toward_page(item))
            .collect::<Vec<_>>();
        let child = newest
            .items
            .iter()
            .filter(|item| !item_counts_toward_page(item))
            .collect::<Vec<_>>();
        assert_eq!(primary.len(), 40);
        assert_eq!(primary.first().unwrap()["text"], "root 5");
        assert_eq!(primary.last().unwrap()["text"], "root 44");
        assert_eq!(child.len(), 40, "the subagent panel tail stays bounded too");
        assert_eq!(child.last().unwrap()["text"], "child 79");
        assert_eq!(newest.items.len(), 80);
        assert!(newest.has_older);

        let older = store.transcript_items("nested", newest.cursor, 40).unwrap();
        assert_eq!(
            older
                .items
                .iter()
                .filter(|item| item_counts_toward_page(item))
                .count(),
            5
        );
        assert!(!older.has_older);
    }

    #[test]
    fn cold_history_expands_past_retracted_anchor_rows() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let mut seq = 0;
        let mut append = |body: Value| {
            seq += 1;
            let mut object = body.as_object().unwrap().clone();
            object.insert("sessionId".into(), json!("retracted"));
            object.insert("seq".into(), json!(seq));
            object.insert("at".into(), json!("now"));
            assert!(store
                .append_event(&serde_json::from_value(Value::Object(object)).unwrap())
                .unwrap());
        };
        for index in 0..60 {
            append(json!({
                "type":"message.started",
                "messageId":format!("root-{index}"),
                "role":"assistant"
            }));
            append(json!({
                "type":"text.delta",
                "messageId":format!("root-{index}"),
                "text":format!("root {index}")
            }));
            append(json!({"type":"message.completed","messageId":format!("root-{index}")}));
        }
        for index in 40..60 {
            append(json!({"type":"message.retracted","messageId":format!("root-{index}")}));
        }

        let newest = store.transcript_items("retracted", None, 40).unwrap();
        let primary = newest
            .items
            .iter()
            .filter(|item| item_counts_toward_page(item))
            .collect::<Vec<_>>();
        assert_eq!(primary.len(), 40);
        assert_eq!(primary.first().unwrap()["text"], "root 0");
        assert_eq!(primary.last().unwrap()["text"], "root 39");
        assert!(!newest.has_older);
    }

    #[test]
    fn subagent_history_pages_on_its_own_cursor() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let mut seq = 0;
        let mut append = |body: Value| {
            seq += 1;
            let mut object = body.as_object().unwrap().clone();
            object.insert("sessionId".into(), json!("subagent-pages"));
            object.insert("seq".into(), json!(seq));
            object.insert("at".into(), json!("now"));
            assert!(store
                .append_event(&serde_json::from_value(Value::Object(object)).unwrap())
                .unwrap());
        };
        for index in 0..45 {
            append(
                json!({"type":"message.started","messageId":format!("root-{index}"),"role":"assistant"}),
            );
            append(
                json!({"type":"text.delta","messageId":format!("root-{index}"),"text":format!("root {index}")}),
            );
            append(json!({"type":"message.completed","messageId":format!("root-{index}")}));
        }
        for index in 0..85 {
            append(
                json!({"type":"message.started","messageId":format!("child-{index}"),"role":"assistant","parentToolCallId":"spawn"}),
            );
            append(
                json!({"type":"text.delta","messageId":format!("child-{index}"),"text":format!("child {index}")}),
            );
            append(json!({"type":"message.completed","messageId":format!("child-{index}")}));
        }

        let newest = store
            .agent_transcript_items("subagent-pages", "spawn", None, 40)
            .unwrap();
        assert_eq!(newest.items.len(), 40);
        assert_eq!(newest.items.first().unwrap()["text"], "child 45");
        assert_eq!(newest.items.last().unwrap()["text"], "child 84");
        assert!(newest.has_older);

        let middle = store
            .agent_transcript_items("subagent-pages", "spawn", newest.cursor, 40)
            .unwrap();
        assert_eq!(middle.items.len(), 40);
        assert_eq!(middle.items.first().unwrap()["text"], "child 5");
        assert_eq!(middle.items.last().unwrap()["text"], "child 44");
        assert!(middle.has_older);

        let oldest = store
            .agent_transcript_items("subagent-pages", "spawn", middle.cursor, 40)
            .unwrap();
        assert_eq!(oldest.items.len(), 5);
        assert_eq!(oldest.items.first().unwrap()["text"], "child 0");
        assert_eq!(oldest.items.last().unwrap()["text"], "child 4");
        assert!(!oldest.has_older);
    }

    #[test]
    fn cold_subagent_tail_keeps_an_items_complete_early_events() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let mut seq = 0;
        let mut append = |body: Value| {
            seq += 1;
            let mut object = body.as_object().unwrap().clone();
            object.insert("sessionId".into(), json!("complete-subagent"));
            object.insert("seq".into(), json!(seq));
            object.insert("at".into(), json!("now"));
            assert!(store
                .append_event(&serde_json::from_value(Value::Object(object)).unwrap())
                .unwrap());
        };
        append(json!({
            "type":"thinking.delta","messageId":"long-thought","text":"early ",
            "parentToolCallId":"spawn"
        }));
        for index in 0..45 {
            append(
                json!({"type":"message.started","messageId":format!("root-{index}"),"role":"assistant"}),
            );
            append(
                json!({"type":"text.delta","messageId":format!("root-{index}"),"text":format!("root {index}")}),
            );
            append(json!({"type":"message.completed","messageId":format!("root-{index}")}));
        }
        append(json!({
            "type":"thinking.delta","messageId":"long-thought","text":"late",
            "parentToolCallId":"spawn"
        }));
        append(json!({"type":"message.completed","messageId":"long-thought"}));

        let newest = store.transcript_items("complete-subagent", None, 40).unwrap();
        let thought = newest
            .items
            .iter()
            .find(|item| item["kind"] == "thinking" && item["id"] == "long-thought")
            .unwrap();
        assert_eq!(thought["text"], "early late");
        assert_eq!(thought["done"], true);
    }

    /// Every notice stays a row of the transcript; which one is current is
    /// read off the order, by the same rule the chat draws by.
    #[test]
    fn notices_are_kept_and_only_the_newest_unanswered_one_is_current() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let mut seq = 0;
        let mut append = |value: Value| {
            seq += 1;
            let mut value = value;
            value["sessionId"] = json!("chat");
            value["seq"] = json!(seq);
            value["at"] = json!("2026-10-03T00:00:00Z");
            assert!(store.append_event(&serde_json::from_value(value).unwrap()).unwrap());
        };
        let sign_in = |phase: &str| json!({"type":"provider.message","signal":{
            "id":"condition:authentication","kind":"authentication","phase":phase,
            "severity":"blocking","scope":"session"
        }});
        append(sign_in("active"));
        append(sign_in("resolved"));
        append(sign_in("active"));
        assert_eq!(store.current_notices("chat").unwrap().len(), 1);
        let page = store.transcript_items("chat", None, 40).unwrap();
        let ids: Vec<_> = page.items.iter().map(|item| item["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(ids, ["provider-message-1", "provider-message-2", "provider-message-3"]);

        // The agent answering is the turn going through.
        append(json!({"type":"message.started","messageId":"reply","role":"assistant"}));
        assert!(store.current_notices("chat").unwrap().is_empty());
        // A subagent's words are not the chat's turn.
        append(sign_in("active"));
        append(json!({"type":"message.started","messageId":"subagent","role":"assistant","parentToolCallId":"t"}));
        assert_eq!(store.current_notices("chat").unwrap().len(), 1);
    }

    /// A chat counts as blocked by its usage limit while its newest limit notice
    /// stands, and only a chat started here counts at all: one begun in a
    /// terminal is that terminal's to resume.
    #[test]
    fn only_a_standing_limit_on_a_chat_started_here_is_reported() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for id in ["here", "there"] {
            let mut row = session(id, "claude", None, "2026-10-09T00:00:00Z");
            row.origin = if id == "here" { "app" } else { "terminal" }.into();
            store.create_session(&row).unwrap();
        }
        let mut seq = 0;
        let mut append = |chat: &str, value: Value| {
            seq += 1;
            let mut value = value;
            value["sessionId"] = json!(chat);
            value["seq"] = json!(seq);
            value["at"] = json!("2026-10-09T10:00:00Z");
            assert!(store.append_event(&serde_json::from_value(value).unwrap()).unwrap());
        };
        let limit = json!({"type":"provider.message","signal":{
            "id":"usage:session","kind":"usage_limit","phase":"active",
            "severity":"blocking","scope":"session","resets":"resets 9pm (Asia/Karachi)"
        }});
        append("here", limit.clone());
        append("there", limit.clone());
        let standing = store.standing_usage_limits().unwrap();
        assert_eq!(standing.len(), 1);
        assert_eq!(standing[0].session_id, "here");
        assert_eq!(standing[0].at, "2026-10-09T10:00:00Z");
        assert_eq!(standing[0].signal["resets"], "resets 9pm (Asia/Karachi)");

        append("here", json!({"type":"message.started","messageId":"reply","role":"assistant"}));
        assert!(store.standing_usage_limits().unwrap().is_empty());
    }

    /// What only this app recorded survives the provider's record replacing
    /// the transcript; what the replay itself carries is left to the replay.
    #[test]
    fn a_reset_keeps_the_notices_only_this_app_recorded() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let event = |seq: i64, value: Value| {
            let mut value = value;
            value["sessionId"] = json!("chat");
            value["seq"] = json!(seq);
            value["at"] = json!("2026-10-03T00:00:00Z");
            serde_json::from_value::<Event>(value).unwrap()
        };
        let signal = json!({"id":"condition:authentication","kind":"authentication","phase":"active","severity":"blocking","scope":"session"});
        store.append_event(&event(1, json!({"type":"provider.message","signal":signal,
            "providerEvent":{"provider":"claude","threadId":"x","eventId":"live-1","delivery":"live"}}))).unwrap();
        store.append_event(&event(2, json!({"type":"notice","text":"Signed in."}))).unwrap();
        store.append_event(&event(3, json!({"type":"provider.message","signal":signal,
            "providerEvent":{"provider":"claude","threadId":"x","eventId":"old-replay","delivery":"replay"}}))).unwrap();
        let kept = store.kept_across_reset("chat").unwrap();
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].kind, EventKind::ProviderMessage);
        assert!(kept[0].fields.get("providerEvent").is_none(), "a copy, so the store does not skip it");
        assert_eq!(kept[1].kind, EventKind::Notice);

        // After the reset only what came after it is the chat's newest generation.
        store.append_event(&event(4, json!({"type":"transcript.reset"}))).unwrap();
        assert!(store.kept_across_reset("chat").unwrap().is_empty());
    }

    #[test]
    fn snapshot_agents_leave_finished_reports_for_stable_history_pages() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let mut seq = 0;
        let mut append = |mut value: Value| {
            seq += 1;
            value["sessionId"] = json!("chat");
            value["seq"] = json!(seq);
            value["at"] = json!("2026-09-23T00:00:00Z");
            store.append_event(&serde_json::from_value(value).unwrap()).unwrap();
        };
        for id in 0..43 {
            append(json!({"type":"agent.started","agentId":format!("a{id}"),"kind":"subagent","what":"Inspect"}));
            append(json!({"type":"agent.relayed","agentId":format!("a{id}"),"text":"Keep this relay"}));
            if id < 42 {
                append(json!({"type":"agent.finished","agentId":format!("a{id}"),"state":"done","result":"Full old report"}));
            }
        }
        // Terminal tombstones survive a late progress signal.
        append(json!({"type":"agent.progress","agentId":"a0","state":"running"}));
        let (active, finished) = store.snapshot_agents("chat").unwrap();
        assert_eq!(finished, 42);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0]["id"], "a42");
        assert_eq!(active[0]["relayed"][0], "Keep this relay");
        let first = store.finished_agents("chat", None, 40).unwrap();
        assert_eq!(first["agents"].as_array().unwrap().len(), 40);
        assert_eq!(first["agents"][0]["id"], "a0");
        assert_eq!(first["agents"][0]["result"], "Full old report");
        assert_eq!(first["agents"][0]["relayed"][0], "Keep this relay");
        assert_eq!(first["hasMore"], true);
        let cursor = first["cursor"].as_i64().unwrap();
        append(json!({"type":"agent.started","agentId":"new","kind":"subagent","what":"New"}));
        append(json!({"type":"agent.finished","agentId":"new","state":"failed","result":"Failure report"}));
        let next = store.finished_agents("chat", Some(cursor), 40).unwrap();
        assert_eq!(next["agents"].as_array().unwrap().len(), 3);
        assert_eq!(next["agents"][0]["id"], "a40");
        assert_eq!(next["agents"][2]["result"], "Failure report");
        assert_eq!(next["hasMore"], false);
        assert!(next["cursor"].is_null());
        append(json!({"type":"transcript.reset"}));
        append(json!({"type":"agent.started","agentId":"a0","kind":"subagent","what":"New generation"}));
        let (active, finished) = store.snapshot_agents("chat").unwrap();
        assert_eq!(finished, 0);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0]["what"], "New generation");
        assert!(active[0]["result"].is_null());
        assert!(store.finished_agents("chat", Some(cursor), 40).unwrap()["agents"].as_array().unwrap().is_empty());
    }

    #[test]
    fn subagents_are_folded_again_only_when_their_rows_change() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let append = |store: &Store, value: Value| {
            assert!(store
                .append_event(&serde_json::from_value(value).unwrap())
                .unwrap());
        };
        append(&store, json!({"type":"agent.started","sessionId":"chat","seq":1,"at":"2026-09-23T00:00:00Z","agentId":"a","toolCallId":"t","kind":"subagent","what":"Inspect","agentType":null,"model":null}));
        assert_eq!(store.projected_agents("chat").unwrap()[0]["state"], "running");

        // Rows that are not the subagents' own leave the fold standing.
        append(&store, json!({"type":"notice","sessionId":"chat","seq":2,"at":"now","text":"unrelated"}));
        assert_eq!(store.projected_agents("chat").unwrap()[0]["what"], "Inspect");

        append(&store, json!({"type":"agent.progress","sessionId":"chat","seq":3,"at":"now","agentId":"a","seconds":7,"tokens":2,"calls":3}));
        assert_eq!(store.projected_agents("chat").unwrap()[0]["seconds"], 7);
        append(&store, json!({"type":"agent.progress","sessionId":"chat","seq":4,"at":"now","agentId":"a","seconds":9,"tokens":2,"calls":3}));
        assert_eq!(store.projected_agents("chat").unwrap()[0]["seconds"], 9);
        append(&store, json!({"type":"agent.finished","sessionId":"chat","seq":5,"at":"now","agentId":"a","state":"done","result":"Found it","seconds":9,"tokens":2,"calls":3}));
        let agents = store.projected_agents("chat").unwrap();
        assert_eq!(agents[0]["state"], "done");
        assert_eq!(agents[0]["result"], "Found it");

        store.delete_session("chat").unwrap();
        assert!(store.projected_agents("chat").unwrap().is_empty());
    }

    fn count(connection: &Connection, table: &str) -> i64 {
        connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    fn text(connection: &Connection, sql: &str) -> String {
        connection.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    /// What an older build kept outside its event log, as it was.
    fn snapshot(connection: &Connection) -> Vec<(String, i64, String)> {
        [
            ("session", "SELECT title FROM session WHERE id = 'old-chat'"),
            ("message", "SELECT text FROM message WHERE session_id = 'old-chat'"),
            ("bead_link", "SELECT bead_id FROM bead_link WHERE session_id = 'old-chat'"),
        ]
        .into_iter()
        .map(|(table, sql)| (table.to_string(), count(connection, table), text(connection, sql)))
        .collect()
    }

    #[test]
    fn workbench_database_contract_preserves_a_copied_old_database_twice() {
        let source = tempfile::tempdir().unwrap();
        let source_path = source.path().join("old-workbench.db");
        let fixture = Connection::open(&source_path).unwrap();
        fixture
            .execute_batch(&legacy_names::with_old_provider_column(include_str!(
                "../../tests/fixtures/workbench-legacy.sql"
            )))
            .unwrap();
        let before = snapshot(&fixture);
        drop(fixture);

        let destination = tempfile::tempdir().unwrap();
        let copied = destination.path().join("workbench.db");
        std::fs::copy(&source_path, &copied).unwrap();

        let opened = |store: &Store| {
            assert_eq!(snapshot(store.connection()), before);
            assert!(!table_exists(store.connection(), "event").unwrap(), "the log has been removed");
            let items = store.transcript_items("old-chat", None, 40).unwrap();
            assert_eq!(items.newest_seq, 2);
            assert_eq!(items.items.len(), 1);
            assert_eq!(items.items[0]["text"], "kept exactly", "the chat's words were moved off the log");
        };
        {
            let store = Store::open(&copied).unwrap();
            opened(&store);
            let session_columns = columns_for_test(store.connection(), "session");
            assert!(session_columns.contains(&"collaboration_mode".to_string()));
        }
        {
            let reopened = Store::open(&copied).unwrap();
            opened(&reopened);
            assert_eq!(
                reopened
                    .connection()
                    .query_row("SELECT version FROM schema_version", [], |row| row
                        .get::<_, i64>(0))
                    .unwrap(),
                LEGACY_MIGRATIONS.len() as i64
            );
        }
    }

    #[test]
    fn workbench_database_contract_builds_the_whole_schema_from_empty() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for table in [
            "session",
            "bead_link",
            "message",
            "turn",
            "summary_run",
            "transcript_item",
            "transcript_projection",
            "transcript_agent",
            "session_notice",
            "view_event",
            "provider_event",
            "chat_notice",
            "tool_detail",
            "chat_change",
        ] {
            let found: i64 = store
                .connection()
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [table],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(found, 1, "missing {table}");
        }
        assert!(!table_exists(store.connection(), "event").unwrap(), "a new database keeps no event log");
    }

    /**
     * Four rows for one terminal chat, collapsed onto the one that read most
     * of it — and made impossible afterwards (bw-t26l.20).
     *
     * The duplicates are written the way the race wrote them, with the index
     * out of the way, because that is the state every install that ran the old
     * code is in. What is asserted is what the user loses and keeps: one row
     * in the sidebar, the fullest transcript of the four, and their own card
     * link and billed turn carried over from a row that has been removed.
     */
    #[test]
    fn workbench_store_keeps_one_row_per_chat_another_program_holds() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        store.connection().execute_batch(
            r#"DROP INDEX session_by_external;
               INSERT INTO session (id,provider,external_id,project_id,project_path,cwd,
                                    permission_mode,title,state,origin,created_at,last_active_at)
                 VALUES ('thin','claude','term-1','p','/p','/p','default','App performance issues',
                         'dormant','terminal','2026-09-03T11:03:05.801Z','2026-09-03T11:03:05.801Z'),
                        ('empty','claude','term-1','p','/p','/p','default','App performance issues',
                         'dormant','terminal','2026-09-03T11:03:05.801Z','2026-09-03T11:03:05.801Z'),
                        ('full','claude','term-1','p','/p','/p','default','App performance issues',
                         'dormant','terminal','2026-09-03T11:03:05.801Z','2026-09-03T11:03:05.801Z'),
                        ('alone','codex','term-2','p','/p','/p','on-request','Something else',
                         'dormant','terminal','2026-09-03T11:03:05.801Z','2026-09-03T11:03:05.801Z');
               INSERT INTO transcript_projection (session_id,projected_seq,reset_seq,fold_version,event_seq,entries)
                 VALUES ('thin',1,0,0,1,1), ('full',2,0,0,2,2), ('alone',1,0,0,1,1);
               INSERT INTO bead_link (session_id,bead_id,via,first_seen_at)
                 VALUES ('thin','bw-1','said','2026-09-03T11:03:06.000Z');
               INSERT INTO turn (session_id,project_id,provider,day,at,usd,input,output,total)
                 VALUES ('empty','p','claude','2026-09-03','2026-09-03T11:03:06.000Z',0.5,1,2,3);"#,
        )
        .unwrap();
        drop(store);

        let store = Store::open(&path).unwrap();
        let left: Vec<String> = store
            .list_sessions(Some("p"))
            .unwrap()
            .into_iter()
            .map(|session| session.id)
            .collect();
        assert_eq!(left, vec!["full".to_string(), "alone".to_string()]);
        let linked: i64 = store
            .connection
            .query_row("SELECT COUNT(*) FROM bead_link WHERE session_id = 'full'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(linked, 1);
        assert_eq!(store.spend().unwrap().len(), 1);
        assert_eq!(store.event_count("full").unwrap(), 2);
        assert_eq!(store.event_count("alone").unwrap(), 1);

        // And the pair cannot be written twice again.
        assert!(store
            .create_session(&session("again", "claude", Some("term-1"), "2026-09-04T00:00:00.000Z"))
            .is_err());
    }

    /// A turn is counted when a completion answers a started assistant
    /// message, and counting them reads the started messages once.
    ///
    /// The count used to be asked per completion, which re-read the chat's
    /// whole message history each time; on the user's heaviest chat that was
    /// fifteen seconds with the single database thread blocked (bw-oion.1).
    #[test]
    fn workbench_core_turns_are_counted_in_one_pass_over_the_started_messages() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        store
            .create_session(&session("chat", "claude", None, "2026-08-20T00:00:00Z"))
            .unwrap();
        let message = |seq: i64, kind: &str, id: &str, role: &str| -> Event {
            serde_json::from_value(json!({
                "type": kind, "sessionId": "chat", "seq": seq,
                "at": "2026-08-20T00:00:00Z", "messageId": id, "role": role
            }))
            .unwrap()
        };
        for event in [
            // Two answered turns, each started by the assistant.
            message(1, "message.started", "m1", "assistant"),
            message(2, "message.completed", "m1", "assistant"),
            message(3, "message.started", "m2", "assistant"),
            message(4, "message.completed", "m2", "assistant"),
            // What the user said is not a turn of the agent's.
            message(5, "message.started", "m3", "user"),
            message(6, "message.completed", "m3", "user"),
            // A completion whose start never arrived is not counted either.
            message(7, "message.completed", "m4", "assistant"),
        ] {
            assert!(store.append_event(&event).unwrap());
        }

        assert_eq!(store.token_stats("chat").unwrap().turns, 2);
    }

    /// A chat's view is rebuilt from the newest pin of each setting and the
    /// newest of each status kind, kept as they are written. A pin that every
    /// later pin overrides is not kept: a title-only pin sets nothing the
    /// next one does not set again. A chat not filled yet reads them through
    /// the type index, never by visiting each of the chat's rows to test its
    /// type. That visit read about 1 GB from a cold disk to open a 2.2 GB
    /// chat (bw-xeeqg.1).
    #[test]
    fn workbench_core_a_chats_view_is_read_from_its_status_rows_alone() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        store
            .create_session(&session("chat", "claude", None, "2026-09-27T00:00:00Z"))
            .unwrap();
        let event = |seq: i64, kind: &str, extra: serde_json::Value| -> Event {
            let mut value = json!({
                "type": kind, "sessionId": "chat", "seq": seq,
                "at": "2026-09-27T00:00:00Z"
            });
            value.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            serde_json::from_value(value).unwrap()
        };
        for appended in [
            event(1, "session.pinned", json!({"title": "First"})),
            event(2, "session.state", json!({"state": "working"})),
            event(3, "text.delta", json!({"messageId": "m1", "text": "hello"})),
            event(4, "session.state", json!({"state": "idle"})),
            event(5, "session.pinned", json!({"title": "Second"})),
            event(6, "context", json!({"used": 1})),
        ] {
            assert!(store.append_event(&appended).unwrap());
        }

        let kinds: Vec<(i64, String)> = store
            .view_events("chat")
            .unwrap()
            .into_iter()
            .map(|event| {
                (
                    event.fields["seq"].as_i64().unwrap(),
                    serde_json::to_value(event.kind).unwrap().as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(
            kinds,
            vec![
                (4, "session.state".to_string()),
                (5, "session.pinned".to_string()),
                (6, "context".to_string()),
            ],
            "the newest pin of each setting and the newest of each status kind, in order"
        );
    }

    /// The sweep's background outputs, a hand back's unfinished calls, an
    /// opened call's details and the projection's head each find their rows
    /// by id or by kind. Each used to visit every row of the chat to test its
    /// type or JSON: on a 2.2 GB chat, 1 to 1.8 GB from a cold disk each time,
    /// and the first two on the writer, every sweep (bw-xeeqg.4).
    #[test]
    fn workbench_core_the_copy_of_the_event_key_is_dropped_and_caches_are_real() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        let reader = Store::open_reader(&path).unwrap();
        for connection in [&store.connection, &reader.connection] {
            let pages: i64 = connection.query_row("PRAGMA cache_size", [], |row| row.get(0)).unwrap();
            assert_eq!(pages, -65536);
        }
    }

    /// What an older build stored reads as this one writes it, and the row
    /// itself stays as it was.
    #[test]
    fn a_stored_chat_reads_in_todays_words() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let stored = |chat: &str, provider: &str, events: Value| -> Vec<Value> {
            store.create_session(&session(chat, provider, None, "2026-09-27T00:00:00Z")).unwrap();
            for (seq, event) in events.as_array().unwrap().iter().enumerate() {
                let mut event = event.clone();
                event["sessionId"] = json!(chat);
                event["seq"] = json!(seq + 1);
                event["at"] = json!("2026-09-27T00:00:00Z");
                assert!(store.append_event(&serde_json::from_value(event).unwrap()).unwrap());
            }
            store.transcript_items(chat, None, 40).unwrap().items
        };

        let claude = stored("c", "claude", json!([
            {"type":"message.started","messageId":"m1","role":"user"},
            {"type":"text.delta","messageId":"m1","text":"<command-name>/review</command-name><command-args>all of it</command-args>"},
            {"type":"message.completed","messageId":"m1"},
            {"type":"message.started","messageId":"m2","role":"user","composedHere":true},
            {"type":"text.delta","messageId":"m2","text":"[Request interrupted by user]"},
            {"type":"message.completed","messageId":"m2"},
            {"type":"note","noteId":"n1","rank":"note","kind":"mode","text":"Permission mode is now plan.","body":null},
            {"type":"message.started","messageId":"m3","role":"assistant"},
            {"type":"text.delta","messageId":"m3","text":"You've hit your session limit · resets 3pm"},
            {"type":"message.completed","messageId":"m3"}
        ]));
        assert_eq!(claude[0]["text"], "/review all of it");
        assert_eq!((&claude[1]["text"], &claude[1]["machine"]), (&json!("[Request interrupted by user]"), &Value::Null));
        assert_eq!(claude[2]["text"], "This chat will now plan without making changes.");
        assert_eq!((&claude[2]["family"], &claude[2]["audience"], &claude[2]["label"]), (&json!("background"), &json!("you"), &json!("Mode changes")));
        assert_eq!((&claude[3]["machine"]["kind"], &claude[3]["machine"]["signal"]), (&json!("kit/limit_reached"), &json!("usage_limit")));
        let row: String = store
            .connection
            .query_row("SELECT json FROM transcript_item WHERE session_id='c' AND item_key='message:m1'", [], |row| row.get(0))
            .unwrap();
        assert!(row.contains("<command-name>"), "{row}");

        let codex = stored("x", "codex", json!([
            {"type":"tool.started","toolCallId":"t1","name":"followup_task","title":"followup_task","input":{"target":"worker","message":"Go on"}},
            {"type":"tool.completed","toolCallId":"t1","ok":true,"output":"Sent"},
            {"type":"message.started","messageId":"m1","role":"assistant"},
            {"type":"text.delta","messageId":"m1","text":"Here it is.\n\n<proposed_plan>\n# Build it\n</proposed_plan>"},
            {"type":"message.completed","messageId":"m1"}
        ]));
        assert_eq!((&codex[0]["name"], &codex[0]["title"]), (&json!("FollowUpAgent"), &json!("FollowUpAgent")));
        assert_eq!(codex[0]["input"], json!({"to":"worker","prompt":"Go on"}));
        assert_eq!(store.tool_details("x", "t1").unwrap().unwrap()["input"], json!({"to":"worker","prompt":"Go on"}));
        assert_eq!(codex[1]["text"], "Here it is.");
    }

    #[test]
    fn workbench_core_a_chats_calls_are_found_by_their_ids() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        store
            .create_session(&session("chat", "claude", None, "2026-09-27T00:00:00Z"))
            .unwrap();
        let event = |seq: i64, kind: &str, extra: serde_json::Value| -> Event {
            let mut value = json!({
                "type": kind, "sessionId": "chat", "seq": seq,
                "at": "2026-09-27T00:00:00Z"
            });
            value
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            serde_json::from_value(value).unwrap()
        };
        let written = "Output is being written to: /tmp/out";
        for appended in [
            event(1, "tool.started", json!({"toolCallId": "gone", "name": "Bash", "input": {}})),
            event(2, "transcript.reset", json!({})),
            event(3, "tool.started", json!({"toolCallId": "t1", "name": "Bash", "input": {"command": "ls"}})),
            event(4, "tool.progress", json!({"toolCallId": "t1", "output": "partial"})),
            event(5, "tool.completed", json!({"toolCallId": "t1", "output": written, "backgroundOutput": "/tmp/out"})),
            event(6, "diff", json!({"toolCallId": "t1", "path": "a", "before": "x", "after": "y"})),
            event(7, "tool.started", json!({"toolCallId": "t2", "name": "Read", "input": {}})),
            event(8, "tool.completed", json!({"toolCallId": "t2", "output": written})),
            event(9, "tool.started", json!({"toolCallId": "t3", "name": "Bash", "input": {}})),
        ] {
            assert!(store.append_event(&appended).unwrap());
        }

        assert_eq!(store.unfinished_tools("chat").unwrap(), vec!["t3".to_string()]);
        assert_eq!(
            store
                .background_outputs("chat", &["t1".to_string(), "t3".to_string()])
                .unwrap(),
            vec![("t1".to_string(), "/tmp/out".to_string())]
        );
        assert_eq!(
            store.tool_details("chat", "t1").unwrap().unwrap(),
            json!({
                "input": {"command": "ls"},
                "output": written,
                "diff": {"path": "a", "before": "x", "after": "y", "line": null}
            })
        );
        assert_eq!(store.tool_details("chat", "none").unwrap(), None);
        assert_eq!(store.newest_seq("chat").unwrap(), 9);

        for (name, sql, arguments) in [
            ("background outputs", BACKGROUND_OUTPUTS_SQL, 2),
            ("unfinished tools", UNFINISHED_TOOLS_SQL, 1),
        ] {
            let mut statement = store
                .connection
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap();
            let values = ["chat", "[\"t1\"]"];
            let plan: Vec<String> = statement
                .query_map(rusqlite::params_from_iter(&values[..arguments]), |row| {
                    row.get::<_, String>(3)
                })
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            assert!(
                plan.iter()
                    .filter(|step| step.contains("SEARCH event ")
                        && !step.contains("COVERING INDEX"))
                    .all(|step| step.contains("seq=?") || step.contains("rowid=?")),
                "{name}: the chat's rows are fetched by seq, not visited one by one: {plan:?}"
            );
        }
    }

    /// A command an older build saw go to the background, still running when
    /// this one opens the database.
    #[test]
    fn an_older_databases_running_commands_get_the_file_they_write_to() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        for chat in ["claude", "codex"] {
            store.create_session(&session(chat, chat, None, "2026-09-27T00:00:00Z")).unwrap();
            for (seq, event) in [
                json!({"type":"tool.started","toolCallId":"t1","name":"Bash","input":{"command":"sleep 9"}}),
                json!({"type":"tool.completed","toolCallId":"t1","ok":true,"output":"Output is being written to: /tmp/out. Go on."}),
                json!({"type":"agent.started","agentId":"b1","toolCallId":"t1","kind":"command","what":"sleep 9"}),
            ]
            .into_iter()
            .enumerate()
            {
                let mut event = event;
                event["sessionId"] = json!(chat);
                event["seq"] = json!(seq + 1);
                event["at"] = json!("2026-09-27T00:00:00Z");
                assert!(store.append_event(&serde_json::from_value(event).unwrap()).unwrap());
            }
        }
        store.connection.execute_batch("ALTER TABLE tool_detail DROP COLUMN background_output").unwrap();
        drop(store);

        let store = Store::open(&path).unwrap();
        let written_to = |chat: &str| store.background_outputs(chat, &["t1".to_string()]).unwrap();
        assert_eq!(written_to("claude"), vec![("t1".to_string(), "/tmp/out".to_string())]);
        assert_eq!(written_to("codex"), vec![], "the words are another provider's");
    }

    /// The sweep's answer is kept until the database changes, and a change
    /// made through any connection ends it.
    #[test]
    fn the_chats_mid_turn_are_asked_again_once_anything_is_written() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        store.create_session(&session("one", "claude", None, "2026-09-01T00:00:00Z")).unwrap();
        store.create_session(&session("two", "claude", None, "2026-09-01T00:00:00Z")).unwrap();
        assert!(store.active_session_ids().unwrap().is_empty());

        store
            .update_session("one", SessionPatch { state: Some("streaming".into()), ..SessionPatch::default() }, None)
            .unwrap();
        assert_eq!(store.active_session_ids().unwrap(), ["one"]);

        let other = Connection::open(&path).unwrap();
        other.execute("UPDATE session SET state='thinking' WHERE id='two'", []).unwrap();
        let mut active = store.active_session_ids().unwrap();
        active.sort();
        assert_eq!(active, ["one", "two"]);
    }

    /// The sweep's question, which chats are mid-turn, is answered from the
    /// chats' own rows and reads no event.
    ///
    /// It used to read the events: first every state row the store had ever
    /// kept (166,534 rows and 620 MB every five seconds on the user's 6.1 GB
    /// store, bw-y18u.1), then the newest state row of each chat, which was
    /// still one seek per chat into the largest table at every start.
    #[test]
    fn workbench_core_active_chats_read_only_the_newest_state_of_each() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for id in ["working", "finished", "asleep"] {
            store
                .create_session(&session(id, "claude", None, "2026-08-20T00:00:00Z"))
                .unwrap();
        }
        let state = |session_id: &str, seq: i64, state: &str| -> Event {
            serde_json::from_value(json!({
                "type":"session.state", "sessionId":session_id, "seq":seq,
                "at":"2026-08-20T00:00:01Z", "state":state, "label":""
            }))
            .unwrap()
        };
        for event in [
            state("working", 1, "dormant"),
            state("working", 2, "streaming"),
            // Busy once, and done: the older row must not put it back in front
            // of the sweep.
            state("finished", 1, "streaming"),
            state("finished", 2, "dormant"),
        ] {
            assert!(store.append_event(&event).unwrap());
        }
        // The other half of the union: a chat whose row says it is working
        // even though no event ever said so.
        store
            .update_session(
                "asleep",
                SessionPatch {
                    state: Some("running_tool".to_string()),
                    ..SessionPatch::default()
                },
                None,
            )
            .unwrap();

        let mut found = store.active_session_ids().unwrap();
        found.sort();
        assert_eq!(found, ["asleep", "working"]);

        let plan: Vec<String> = store
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {}", Store::active_session_sql()))
            .unwrap()
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(
            !plan.iter().any(|step| step.contains("event")),
            "the events are not read to find the chats mid-turn: {plan:?}"
        );
    }

    /// A store kept by an older build learns each chat's newest said state
    /// once, when it is opened.
    #[test]
    fn an_older_store_learns_what_each_chat_last_said() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        {
            let store = Store::open(&path).unwrap();
            store.create_session(&session("working", "claude", None, "2026-08-20T00:00:00Z")).unwrap();
            store.create_session(&session("silent", "claude", None, "2026-08-20T00:00:00Z")).unwrap();
            let said: Vec<Event> = [(1, "dormant"), (2, "streaming")]
                .into_iter()
                .map(|(seq, state)| {
                    serde_json::from_value(json!({
                        "type":"session.state", "sessionId":"working", "seq":seq,
                        "at":"2026-08-20T00:00:01Z", "state":state, "label":""
                    }))
                    .unwrap()
                })
                .collect();
            convert::write_old_log(&path, &said);
            store
                .connection
                .execute_batch(
                    "ALTER TABLE session DROP COLUMN said_state; ALTER TABLE session DROP COLUMN said_state_seq;
                     ALTER TABLE session DROP COLUMN said_label; ALTER TABLE session DROP COLUMN said_detail;
                     ALTER TABLE session DROP COLUMN said_call; ALTER TABLE session DROP COLUMN said_since;",
                )
                .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.active_session_ids().unwrap(), ["working"]);
        let activities = store.session_activities().unwrap();
        assert_eq!(activities.len(), 1, "a chat that said nothing has no activity");
        assert_eq!(activities["working"].busy_since.as_deref(), Some("2026-08-20T00:00:01Z"));
    }

    /// The chat list's activity column is read from the chats' own rows and
    /// follows every state event stored, never by reading events (bw-uxoe).
    #[test]
    fn workbench_core_session_activities_read_only_the_latest_state() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for id in ["busy", "resting", "silent"] {
            store
                .create_session(&session(id, "claude", None, "2026-08-20T00:00:00Z"))
                .unwrap();
        }
        let state = |session_id: &str, seq: i64, state: &str, label: &str, at: &str| -> Event {
            serde_json::from_value(json!({
                "type":"session.state", "sessionId":session_id, "seq":seq, "at":at,
                "state":state, "label":label
            }))
            .unwrap()
        };
        for event in [
            state("busy", 1, "thinking", "Thinking", "2026-08-20T00:00:01Z"),
            state("busy", 2, "streaming", "Working", "2026-08-20T00:00:02Z"),
            state("busy", 3, "streaming", "Working", "2026-08-20T00:00:03Z"),
            state("resting", 1, "streaming", "Working", "2026-08-20T00:00:01Z"),
            state("resting", 2, "dormant", "Dormant", "2026-08-20T00:00:02Z"),
        ] {
            assert!(store.append_event(&event).unwrap());
        }

        let activities = store.session_activities().unwrap();
        assert_eq!(activities.len(), 2, "a chat with no state row has no activity");
        assert_eq!(activities["busy"].label, "Working");
        assert_eq!(
            activities["busy"].busy_since.as_deref(),
            Some("2026-08-20T00:00:02Z"),
            "since the first row of the current run, not the newest"
        );
        assert_eq!(activities["resting"].label, "");
        assert_eq!(activities["resting"].busy_since, None);
        assert_eq!(activities["busy"], store.session_activity("busy").unwrap());

        // The answer is kept, and follows what is stored after it was made.
        assert_eq!(store.session_activities().unwrap(), activities);
        assert!(store.append_event(&state("silent", 1, "thinking", "Thinking", "2026-08-20T00:00:04Z")).unwrap());
        assert!(store.append_event(&state("busy", 4, "dormant", "Dormant", "2026-08-20T00:00:05Z")).unwrap());
        let later = store.session_activities().unwrap();
        assert_eq!(later["silent"].label, "Thinking");
        assert_eq!(later["busy"].busy_since, None);
        assert_eq!(later["resting"], activities["resting"]);
        store.delete_session("silent").unwrap();
        assert!(!store.session_activities().unwrap().contains_key("silent"), "a deleted chat kept its activity");

        let plan: Vec<String> = store
            .connection
            .prepare("EXPLAIN QUERY PLAN SELECT id, said_state, said_label, said_detail, said_call, said_since FROM session WHERE said_state IS NOT NULL")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            !plan.iter().any(|step| step.contains("event")),
            "the events are not read for the chat list's activity: {plan:?}"
        );
    }

    fn columns_for_test(connection: &Connection, table: &str) -> Vec<String> {
        let mut statement = connection
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        let found = statement
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        found
    }

    /// Every connection maps the file and keeps a large page cache: the
    /// database is 19 GB and 16 MB of cache per connection meant the index
    /// pages of the chat list and of a big chat were read again every time.
    #[test]
    fn a_connection_maps_the_database_and_keeps_a_large_cache() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let writer = Store::open(&path).unwrap();
        let reader = Store::open_reader(&path).unwrap();
        for (name, store) in [("writer", &writer), ("reader", &reader)] {
            let connection = store.connection();
            let mmap: i64 = connection.query_row("PRAGMA mmap_size", [], |row| row.get(0)).unwrap();
            let cache: i64 = connection.query_row("PRAGMA cache_size", [], |row| row.get(0)).unwrap();
            let page: i64 = connection.query_row("PRAGMA page_size", [], |row| row.get(0)).unwrap();
            let cache_bytes = if cache < 0 { -cache * 1024 } else { cache * page };
            println!("{name}: mmap_size={mmap} cache_size={cache} cache_bytes={cache_bytes}");
            assert!(mmap > 0, "the {name} does not map the file: mmap_size={mmap}");
            assert!(
                cache_bytes >= 64 * 1024 * 1024,
                "the {name}'s page cache is {cache_bytes} bytes, under 64 MB"
            );
        }
    }
}

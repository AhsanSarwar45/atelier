//! Backward-compatible storage for chat sessions and their event log.
//!
//! This deliberately opens the same `workbench.db` schema as the existing
//! helper. Moving the writer into Axum must not make an existing conversation
//! disappear or require an export/import step.

use crate::workbench::projection::{fold_all, fold_from};
use crate::workbench::protocol::{Event, EventKind};
use rusqlite::types::Value as SqlValue;
use rusqlite::{
    params, params_from_iter, Connection, OptionalExtension, Row, Transaction, TransactionBehavior,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

mod upkeep;
pub use upkeep::{archive_file, archived_chats, archived_session, drop_archive, trim_saves, ArchivedChat, TRIM_OVER};

/// Provider-history normalization generations. A provider advances only when
/// replaying its record can add or correct canonical events; changing Claude
/// must not force every Codex transcript through an unrelated rebuild.
pub const IMPORT_RECIPE: i64 = 11;
pub const CLAUDE_IMPORT_RECIPE: i64 = 13;

pub fn import_recipe(brand: &str) -> i64 {
    if brand == "claude" {
        CLAUDE_IMPORT_RECIPE
    } else {
        IMPORT_RECIPE
    }
}

/// Which fold built the rows a chat is read back from.
///
/// The projection is a disposable cache of a fold this build performs, so a
/// build that folds differently cannot trust rows an older one left: they are
/// not stale, they are wrong, and no amount of catching up on new events
/// repairs them. Raising this number is how a fold change says so -- each chat
/// rebuilds its own rows the next time it is opened, and pays for it once.
///
/// 1: a picture a call answered with is kept on the call's row (bw-343e.1).
/// 2: a call's row keeps when it began and ended (bw-iavgo.1).
/// 3: a call's row keeps the widgets the presenter printed (bw-yh4nu).
const TRANSCRIPT_FOLD_VERSION: i64 = 3;

/// Events a message's id gathers into its transcript row.
const MESSAGE_REF_TYPES: &[&str] = &[
    "message.started",
    "text.delta",
    "thinking.delta",
    "message.completed",
    "message.retracted",
    "image",
    "image.compare",
    "widget",
];
/// Events a call's id gathers into its transcript row.
const TOOL_REF_TYPES: &[&str] = &["tool.started", "tool.completed", "tool.progress", "diff", "image"];
/// Events a helper's id gathers into its side-panel entry.
const AGENT_REF_TYPES: &[&str] = &[
    "agent.started",
    "agent.progress",
    "agent.finished",
    "agent.relayed",
    "agent.identified",
];
/// Events a helper's call owns, filed under that call as their parent. A
/// chat's own rows are the ones without one, and telling the two apart used to
/// mean reading each event's JSON (bw-xeeqg.2).
const PARENT_REF_TYPES: &[&str] = &[
    "message.started",
    "thinking.delta",
    "tool.started",
    "ask.permission",
    "question.requested",
    "plan.proposed",
];
/// Every event type that has an `event_ref` row.
const REF_TYPES: &[&str] = &[
    "message.started",
    "text.delta",
    "thinking.delta",
    "message.completed",
    "message.retracted",
    "image",
    "image.compare",
    "widget",
    "tool.started",
    "tool.completed",
    "tool.progress",
    "diff",
    "agent.started",
    "agent.progress",
    "agent.finished",
    "agent.relayed",
    "agent.identified",
    "ask.permission",
    "question.requested",
    "plan.proposed",
];

/// `REF_TYPES` as an SQL list.
fn ref_types_sql() -> String {
    REF_TYPES
        .iter()
        .map(|kind| format!("'{kind}'"))
        .collect::<Vec<_>>()
        .join(",")
}

/// Where the writer's background fill of older chats' id rows has got to
/// (`Store::backfill_step`). It starts empty each time the database opens.
#[derive(Debug, Default)]
pub struct Backfill {
    /// The chats left to fill, listed on the first slice.
    chats: Option<std::collections::VecDeque<String>>,
    /// The chat being filled and the newest seq whose rows are written.
    current: Option<(String, i64)>,
    /// How many chats this fill has marked filled.
    filled: usize,
}

impl Backfill {
    fn done(&self) -> bool {
        self.current.is_none() && self.chats.as_ref().is_some_and(|chats| chats.is_empty())
    }

    /// Leave the chat a slice failed on, or the listing, rather than retry
    /// it for ever: such a chat is still read through a window when opened,
    /// and filled when a call's details are asked for.
    pub fn skip(&mut self) {
        if self.current.take().is_none() {
            self.chats.get_or_insert_with(Default::default);
        }
    }
}

/// The ids one event is filed under: `m:` a message, `t:` a call, `a:` a
/// helper, `p:` the helper's call that owns it. The same types the page
/// queries gather by each id.
fn event_refs(
    kind: &str,
    message: Option<&str>,
    tool: Option<&str>,
    agent: Option<&str>,
    parent: Option<&str>,
) -> Vec<String> {
    let mut refs = Vec::new();
    if let Some(id) = message.filter(|_| MESSAGE_REF_TYPES.contains(&kind)) {
        refs.push(format!("m:{id}"));
    }
    if let Some(id) = tool.filter(|_| TOOL_REF_TYPES.contains(&kind)) {
        refs.push(format!("t:{id}"));
    }
    if let Some(id) = agent.filter(|_| AGENT_REF_TYPES.contains(&kind)) {
        refs.push(format!("a:{id}"));
    }
    if let Some(id) = parent.filter(|_| PARENT_REF_TYPES.contains(&kind)) {
        refs.push(format!("p:{id}"));
    }
    refs
}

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

/// Marks a chat's `view_event` rows as holding all its older events too.
const VIEW_FILLED_SQL: &str =
    "INSERT OR IGNORE INTO view_event (session_id, slot, seq, json) VALUES (?1, '', 0, '')";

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
        return vec![kind.to_string()];
    }
    if kind != "session.pinned" {
        return Vec::new();
    }
    let field = |name: &str| event.fields.get(name);
    let mut slots = Vec::new();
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
/// They are kept beside the catalogue so a stopped chat can list them when he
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
         brand TEXT NOT NULL,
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
         brand TEXT NOT NULL,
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
         brand TEXT NOT NULL,
         external_id TEXT NOT NULL,
         session_id TEXT NOT NULL,
         PRIMARY KEY (brand, external_id)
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
    /// Each chat's helpers as last folded, with the newest lifecycle row and
    /// the count of them they were folded from (`projected_agents`).
    agents_folded: std::cell::RefCell<HashMap<String, ((i64, i64), Vec<Value>)>>,
    /// The writer's stored helpers of each chat it has written to, with the
    /// seq the chat's items held them at (`project_appended`).
    projected_agents: std::cell::RefCell<HashMap<String, (i64, Vec<Value>)>>,
    /// Chats whose streamed pieces the writer is holding back from their
    /// items, with the seq the items stood at when the run began.
    held_pieces: std::cell::RefCell<HashMap<String, i64>>,
    /// Each chat's helpers and their states as last read (`agent_states`).
    agent_states_seen: std::cell::RefCell<HashMap<String, ((i64, i64), Vec<(i64, Value)>)>>,
    /// A reader beside the writer (`open_reader`): it may write nothing but
    /// a chat's id rows, in `ensure_event_refs`, and its own temporary table
    /// of a page's ids (`load_ref_window`).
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
    /// The state the owner last read this chat in.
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub brand: String,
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
    /// Whether the owner named this chat by hand. Such a name is shown as it
    /// was typed, and the project's name template leaves it alone
    /// (workbench::chat_name).
    #[serde(default)]
    pub named_by_owner: bool,
    /// Whether the app approves this chat's tool requests for the owner.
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

/// The owner's choice of where an orchestrator's workers run.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkersChoice {
    pub brand: String,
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
    pub brand: Option<String>,
    pub external_id: Option<Option<String>>,
    pub title: Option<Option<String>>,
    pub state: Option<String>,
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
    pub brand: String,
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
    pub brand: String,
    pub usd: f64,
    pub tokens: i64,
}

/// A chat stopped by a usage limit that still stands (`standing_usage_limits`).
#[derive(Clone, Debug, PartialEq)]
pub struct StandingLimit {
    pub session_id: String,
    pub brand: String,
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
    pub helper_count: i64,
    pub cost: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptItemPage {
    pub items: Vec<serde_json::Value>,
    pub cursor: Option<i64>,
    pub has_older: bool,
    pub newest_seq: i64,
}

/// The few events a chat's view is rebuilt from, each found through the type
/// index. Asking `type = 'session.pinned' OR seq IN (...)` of the chat's rows
/// instead made SQLite visit every row the chat has to test its type: on a
/// 2.2 GB chat that was about 1 GB read from a cold disk to find 99 rows.
const VIEW_EVENTS_SQL: &str = r#"SELECT seq, json FROM event
   WHERE session_id = ?1 AND seq IN (
     SELECT seq FROM event WHERE type = 'session.pinned' AND session_id = ?1
     UNION ALL
     SELECT MAX(seq) FROM event
     WHERE session_id = ?1 AND type IN (
       'session.started','session.state','session.menu','todo',
       'cost','context','error','thinking.progress'
     ) GROUP BY type
   ) ORDER BY seq"#;

const AGENT_STATES_SQL: &str = r#"SELECT seq,json_object('type',type,'agentId',json_extract(json,'$.agentId'),
          'state',json_extract(json,'$.state'))
     FROM event INDEXED BY event_by_type WHERE session_id=?1
       AND type IN ('agent.started','agent.progress','agent.finished')
       AND seq>COALESCE((SELECT MAX(seq) FROM event WHERE session_id=?1 AND type='transcript.reset'),0)
     ORDER BY seq"#;

/// What a sweep's calls answered. The calls' rows are found by id, so a sweep
/// reads those rows alone rather than every tool row the chat ever wrote.
const BACKGROUND_OUTPUTS_SQL: &str = r#"SELECT json_extract(json,'$.toolCallId'),
          json_extract(json,'$.output') FROM event
   WHERE session_id = ?1 AND seq IN (
     SELECT seq FROM event_ref WHERE session_id = ?1
       AND ref IN (SELECT 't:' || value FROM json_each(?2))
       AND type IN ('tool.completed','tool.progress')
   ) AND json_extract(json,'$.output') LIKE '%Output is being written to: %'"#;

/// Both sides are read from the calls' id rows, which hold the id and kind,
/// so no event's JSON is opened.
const UNFINISHED_TOOLS_SQL: &str = r#"WITH since AS (
     SELECT COALESCE(MAX(seq),0) AS seq FROM event
      WHERE type = 'transcript.reset' AND session_id = ?1)
   SELECT substr(ref,3) FROM event_ref, since
    WHERE session_id = ?1 AND ref >= 't:' AND ref < 't;'
      AND type = 'tool.started' AND event_ref.seq > since.seq
   EXCEPT
   SELECT substr(ref,3) FROM event_ref, since
    WHERE session_id = ?1 AND ref >= 't:' AND ref < 't;'
      AND type = 'tool.completed' AND event_ref.seq > since.seq"#;

const TOOL_DETAILS_SQL: &str = r#"SELECT json FROM event
   WHERE session_id = ?1 AND seq IN (
     SELECT seq FROM event_ref WHERE session_id = ?1 AND ref = 't:' || ?2
       AND type IN ('tool.started','tool.completed','diff')
   ) ORDER BY seq"#;

/// Two index lookups: one aggregate over both would visit every row of the
/// chat to test its type.
const PROJECTION_HEAD_SQL: &str = r#"SELECT
     (SELECT COALESCE(MAX(seq), 0) FROM event WHERE session_id = ?1),
     (SELECT COALESCE(MAX(seq), 0) FROM event
       WHERE type = 'transcript.reset' AND session_id = ?1)"#;

/// What every connection, the writer and each reader, reads the file with.
///
/// SQLite's own default is a 2 MB page cache, too small to hold even the
/// index pages one busy chat's reads walk. 16 MB held one chat's, but the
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
const GROWN_HELD: usize = 16 * 1024;

const CONNECTION_PRAGMAS: &str = "PRAGMA cache_size = -65536; PRAGMA mmap_size = 536870912;";

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        }
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(10))?;
        connection.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        connection.execute_batch(CONNECTION_PRAGMAS)?;
        migrate(&mut connection)?;
        Ok(Self {
            connection,
            agents_folded: Default::default(),
            projected_agents: Default::default(),
            held_pieces: Default::default(),
            agent_states_seen: Default::default(),
            reader: false,
            active_seen: Default::default(),
            growing: Default::default(),
            growing_at_batch: Default::default(),
        })
    }

    /// Another connection to a database `open` has already brought up to
    /// date, for reads that must not queue behind the writer's appends. It is
    /// query-only: a read that tried to write would fail rather than take the
    /// write lock the sends and stops need (bw-0xeav.3).
    pub fn open_reader(path: &Path) -> rusqlite::Result<Self> {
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
            held_pieces: Default::default(),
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

    /// Let a reader write for the length of `work`; the writer always may.
    fn allow_writes<T>(&self, work: impl FnOnce() -> rusqlite::Result<T>) -> rusqlite::Result<T> {
        if !self.reader {
            return work();
        }
        self.connection.execute_batch("PRAGMA query_only = 0;")?;
        let result = work();
        self.connection.execute_batch("PRAGMA query_only = 1;")?;
        result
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
                 (id, brand, external_id, project_id, project_path, cwd, model,
                  permission_mode, effort, collaboration_mode, profile, title, state,
                  origin, created_at, last_active_at, last_spoke_at, begun_by, auto_approve,
                  parent_session_id, workers)
               VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)"#,
            params![
                session.id,
                session.brand,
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
        self.held_pieces.borrow_mut().remove(id);
        let transaction = self.connection.transaction()?;
        transaction.execute("DELETE FROM event WHERE session_id = ?1", [id])?;
        transaction.execute("DELETE FROM event_ref WHERE session_id = ?1", [id])?;
        transaction.execute("DELETE FROM event_ref_filled WHERE session_id = ?1", [id])?;
        transaction.execute("DELETE FROM view_event WHERE session_id = ?1", [id])?;
        transaction.execute("DELETE FROM bead_link WHERE session_id = ?1", [id])?;
        transaction.execute("DELETE FROM session_handoff WHERE session_id = ?1", [id])?;
        transaction.execute("DELETE FROM session_notice WHERE session_id = ?1", [id])?;
        transaction.execute("DELETE FROM session_external_alias WHERE session_id = ?1", [id])?;
        // Its open tasks stay, unassigned, for any other chat to take.
        super::tasks::release_session(&transaction, id, chrono::Utc::now().timestamp_millis())?;
        // Everything else kept by chat. `turn` stays: it is what was spent,
        // and the spend totals still count it.
        for table in ["message", "held_message", "transcript_item", "transcript_projection", "transcript_agent"] {
            transaction.execute(&format!("DELETE FROM {table} WHERE session_id = ?1"), [id])?;
        }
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

    /// Write down that the owner has read these chats, in the states given.
    ///
    /// One transaction for the lot: clearing a tray is one act, and half of it
    /// landing would leave the owner having read some of what he pressed once.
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
    /// transcript is the owner's work, not the list's — but nothing will ever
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
        if let Some(brand) = patch.brand {
            sets.push("brand = ?".to_string());
            values.push(SqlValue::Text(brand));
        }
        if let Some(state) = patch.state {
            self.note_when_it_appeared(id, &state)?;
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
                "SELECT brand, external_id FROM session WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        match was {
            Some((brand, Some(left))) if Some(left.as_str()) != next => {
                self.remember_external_alias(id, &brand, &left)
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
    fn note_when_it_appeared(&self, id: &str, state: &str) -> rusqlite::Result<()> {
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
    /// was begun in, given as `(brand, external id, folder)`.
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
                "UPDATE session SET cwd = ?3 WHERE brand = ?1 AND external_id = ?2 AND cwd <> ?3
                   AND id NOT IN (SELECT session_id FROM session_moved)",
            )?;
            for (brand, external_id, cwd) in found {
                moved += statement.execute(params![brand, external_id, cwd])?;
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
        brand: &str,
        external_id: &str,
    ) -> rusqlite::Result<()> {
        self.connection.execute(
            r#"INSERT INTO session_external_alias (brand, external_id, session_id)
               VALUES (?1, ?2, ?3)
               ON CONFLICT (brand, external_id)
               DO UPDATE SET session_id = excluded.session_id"#,
            params![brand, external_id, session_id],
        )?;
        Ok(())
    }

    /// The model this brand was last started on anywhere in this app.
    ///
    /// Not scoped to a project on purpose: the thing being remembered is which
    /// model the person likes to work with on this machine, and a runtime that
    /// holds one model at a time makes that a property of the machine rather
    /// than of any one repository.
    pub fn last_model_for_brand(&self, brand: &str) -> rusqlite::Result<Option<String>> {
        self.connection
            .query_row(
                "SELECT model FROM session WHERE brand = ?1 AND model IS NOT NULL \
                 ORDER BY COALESCE(last_spoke_at, last_active_at) DESC LIMIT 1",
                [brand],
                |row| row.get::<_, String>(0),
            )
            .optional()
    }

/// Whether a saved chat is really held in the project it is filed under.
///
/// Provider discovery used to adopt every chat an adapter listed into
/// whichever project was open at the time, and those rows are still on disk:
/// 455 of the 643 filed under one project on the owner's own machine are held
/// in other checkouts, in /tmp and in the home folder. The folder is the
/// answer, so the rows correct themselves as they are read rather than needing
/// the store rewritten under a running app (bw-t9no.2).
///
/// A project with no folder of its own claims nothing, so nothing is dropped.
/// Every checkout git knows the project by counts as its folder, wherever git
/// keeps it; `folders` holds each project's once per listing (bw-ggbj.1).
/// A chat inside a project nested in it — one of `others`, or a folder with
/// its own `.atelier` — is that project's, not this one's (bw-6twt.1).
fn held_in_its_project(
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
    crate::workbench::provider::held_in(std::path::Path::new(&session.cwd), folders, others)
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
    /// kept, 620 MB a tick on the owner's store (bw-y18u.1). That it reads no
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

    /// What these calls answered, for the ones that sent a command to the
    /// background — the answer names the file the command writes to.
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

    /// Restore-list rows: every saved chat held in the project, wherever it was
    /// started, except the ones an agent started.
    ///
    /// This is the quick answer the list draws before provider discovery
    /// finishes, so it must hold the same chats the full answer does. It used
    /// to also require a title, a recorded message or an app origin — a guard
    /// against the kit's unnamed review agents, which `begun_by` now keeps out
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
            found.retain(|session| Self::held_in_its_project(session, &mut folders, others));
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
        found.retain(|session| Self::held_in_its_project(session, &mut folders, others));
        Ok(found)
    }

    pub fn mark_all_dormant(&self) -> rusqlite::Result<usize> {
        self.connection.execute(
            "UPDATE session SET state = 'dormant' WHERE state NOT IN ('dormant','stopped','errored')",
            [],
        )
    }

    pub fn next_seq(&self, session_id: &str) -> rusqlite::Result<i64> {
        self.connection.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM event WHERE session_id = ?1",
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
            r#"SELECT json FROM event INDEXED BY event_by_type
                WHERE session_id=?1 AND type IN ('provider.message','notice')
                  AND seq > COALESCE((SELECT MAX(seq) FROM event
                    WHERE session_id=?1 AND type='transcript.reset'),0)
                  AND COALESCE(json_extract(json,'$.providerEvent.delivery'),'') <> 'replay'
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
            r#"SELECT DISTINCT session_id FROM event WHERE type='provider.message'
                AND json_extract(json,'$.signal.kind')='authentication'"#,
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
    /// Candidates come off `event_by_type`, so the read touches notices
    /// alone; each is then held to the rule `current_notices` draws by.
    pub fn standing_usage_limits(&self) -> rusqlite::Result<Vec<StandingLimit>> {
        let mut statement = self.connection.prepare(
            r#"SELECT DISTINCT notice.session_id, session.brand FROM event AS notice
                JOIN session ON session.id=notice.session_id
                WHERE notice.type='provider.message' AND session.origin='app'
                  AND json_extract(notice.json,'$.signal.kind')='usage_limit'"#,
        )?;
        let candidates = statement
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut standing = Vec::new();
        for (session_id, brand) in candidates {
            let limit = self
                .standing_notices(&session_id)?
                .into_iter()
                .rfind(|(_, _, signal)| signal["kind"] == "usage_limit");
            if let Some((seq, at, signal)) = limit {
                standing.push(StandingLimit { session_id, brand, seq, at, signal });
            }
        }
        Ok(standing)
    }

    fn standing_notices(&self, session_id: &str) -> rusqlite::Result<Vec<(i64, String, Value)>> {
        let mut statement = self.connection.prepare(
            r#"SELECT notice.seq, notice.at, json_extract(notice.json,'$.signal') FROM event AS notice
                WHERE notice.session_id=?1 AND notice.seq IN (
                  SELECT MAX(seq) FROM event
                   WHERE session_id=?1 AND type='provider.message'
                     AND seq > COALESCE((SELECT MAX(seq) FROM event
                       WHERE session_id=?1 AND type='transcript.reset'),0)
                   GROUP BY json_extract(json,'$.signal.id'))
                  AND json_extract(notice.json,'$.signal.phase')='active'
                  AND NOT EXISTS (SELECT 1 FROM event AS reply
                    WHERE reply.session_id=?1 AND reply.type='message.started'
                      AND reply.seq > notice.seq
                      AND json_extract(reply.json,'$.role')='assistant'
                      AND json_extract(reply.json,'$.parentToolCallId') IS NULL)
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
        let provider = identity
            .and_then(|value| value.get("provider"))
            .and_then(serde_json::Value::as_str);
        let thread_id = identity
            .and_then(|value| value.get("threadId"))
            .and_then(serde_json::Value::as_str);
        let event_id = identity
            .and_then(|value| value.get("eventId"))
            .and_then(serde_json::Value::as_str);
        let mut json = serde_json::to_string(event).map_err(json_error)?;
        if carries_pictures(event.kind) && json.len() > BASE64_KEPT {
            let mut value = serde_json::to_value(event).map_err(json_error)?;
            if scrub_base64(&mut value) > 0 {
                json = serde_json::to_string(&value).map_err(json_error)?;
            }
        }
        // Cached, because this is the one statement an import runs thousands of
        // times in a row: opening one saved chat of the manager's writes 4,717
        // events, and re-parsing this SQL for each of them is work with nothing
        // to show for it (bw-t26l.20).
        let changed = self
            .connection
            .prepare_cached(
                r#"INSERT INTO event
                 (session_id, seq, at, type, json, provider, provider_thread_id, provider_event_id)
               VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
               ON CONFLICT(session_id, provider, provider_thread_id, provider_event_id)
                 WHERE provider_event_id IS NOT NULL DO NOTHING"#,
            )?
            .execute(params![
                session_id, seq, at, kind, json, provider, thread_id, event_id
            ])?;
        if changed == 1 {
            let refs = event_refs(
                &kind,
                event.fields.get("messageId").and_then(Value::as_str),
                event.fields.get("toolCallId").and_then(Value::as_str),
                event.fields.get("agentId").and_then(Value::as_str),
                event.fields.get("parentToolCallId").and_then(Value::as_str),
            );
            self.remember_event_refs(session_id, seq, &kind, &refs)?;
            if seq == 1 {
                // A chat begun under this build has no older events to file.
                self.connection
                    .prepare_cached("INSERT OR IGNORE INTO event_ref_filled (session_id) VALUES (?1)")?
                    .execute([session_id])?;
                self.connection
                    .prepare_cached(VIEW_FILLED_SQL)?
                    .execute([session_id])?;
            }
            self.file_view_event(session_id, seq, event, &json)?;
            // The items are a copy kept for reading; failing to keep them
            // must not lose the event. They are dropped instead, and built
            // again from the log when the chat is next opened.
            self.connection.execute_batch("SAVEPOINT project_appended")?;
            match self.project_appended(session_id, seq, &json) {
                Ok(()) => self.connection.execute_batch("RELEASE project_appended")?,
                Err(error) => {
                    tracing::warn!(session_id, seq, %error, "could not keep the chat's items current");
                    self.connection
                        .execute_batch("ROLLBACK TO project_appended; RELEASE project_appended")?;
                    self.projected_agents.borrow_mut().remove(session_id);
                    self.connection
                        .prepare_cached("DELETE FROM transcript_projection WHERE session_id=?1")?
                        .execute([session_id])?;
                }
            }
            self.remove_superseded_progress(event, session_id, seq)?;
            self.note_the_person_spoke(event, session_id, at)?;
            self.note_the_state_said(event, session_id, seq, at)?;
        }
        Ok(changed == 1)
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
    /// `last_spoke_at` is when the PERSON last spoke, which is what the chat
    /// list is ordered and dated by (bw-zhs9). Until now only a message sent
    /// from this app wrote it, so a chat worked in elsewhere had its clock
    /// carried by the live stream alone: the row showed the right minute until
    /// anything re-read the database, and then went back to the turn before —
    /// the manager, watching a chat he was typing in from a terminal, saw its
    /// time jump backwards the moment he opened it.
    ///
    /// Forwards only. A chat is replayed from its record on every cold open,
    /// and its whole past goes through here; the last thing he said is the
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

    /// Progress is a replaceable live snapshot, not permanent transcript
    /// history. Broadcast delivery still publishes every update; durable
    /// replay needs only the newest value for each logical operation.
    fn remove_superseded_progress(
        &self,
        event: &Event,
        session_id: &str,
        seq: i64,
    ) -> rusqlite::Result<usize> {
        let (kind, key) =
            match event.kind {
                EventKind::ToolProgress => ("tool.progress", "toolCallId"),
                EventKind::AgentProgress => ("agent.progress", "agentId"),
                EventKind::ThinkingProgress => return self.connection.execute(
                    "DELETE FROM event WHERE session_id=?1 AND type='thinking.progress' AND seq<?2",
                    params![session_id, seq],
                ),
                _ => return Ok(0),
            };
        let Some(owner) = event.fields.get(key).and_then(Value::as_str) else {
            return Ok(0);
        };
        // Found by id, not by reading the JSON of every earlier report
        // (bw-0xeav.1). Until a chat's older ids are filled the writer leaves
        // the old reports for later rather than reading the whole chat with
        // every send and stop waiting: the background fill
        // (`backfill_event_refs`) gets to it, and the next report prunes
        // everything before it.
        if !self.reader && !self.event_refs_ready(session_id)? {
            return Ok(0);
        }
        self.ensure_event_refs(session_id)?;
        let reference = format!("{}:{owner}", if key == "toolCallId" { 't' } else { 'a' });
        let removed = self
            .connection
            .prepare_cached(
                "DELETE FROM event WHERE session_id=?1 AND seq IN (
                   SELECT seq FROM event_ref WHERE session_id=?1 AND ref=?2 AND type=?3 AND seq<?4)",
            )?
            .execute(params![session_id, reference, kind, seq])?;
        if removed > 0 {
            self.connection
                .prepare_cached(
                    "DELETE FROM event_ref WHERE session_id=?1 AND ref=?2 AND type=?3 AND seq<?4",
                )?
                .execute(params![session_id, reference, kind, seq])?;
        }
        Ok(removed)
    }

    fn remember_event_refs(
        &self,
        session_id: &str,
        seq: i64,
        kind: &str,
        refs: &[String],
    ) -> rusqlite::Result<()> {
        let mut insert = self.connection.prepare_cached(
            "INSERT OR IGNORE INTO event_ref (session_id, ref, seq, type) VALUES (?1,?2,?3,?4)",
        )?;
        for reference in refs {
            insert.execute(params![session_id, reference, seq, kind])?;
        }
        Ok(())
    }

    fn event_refs_ready(&self, session_id: &str) -> rusqlite::Result<bool> {
        self.connection
            .prepare_cached("SELECT 1 FROM event_ref_filled WHERE session_id=?1")?
            .exists([session_id])
    }

    /// Fill a chat's id rows from its stored events, once.
    ///
    /// Events stored since this table existed already have theirs; this reads
    /// the older ones, which costs one pass over the chat's JSON the first
    /// time and nothing after. The pass is a plain read and the write lock is
    /// taken only for the inserts, so the writer's appends never wait for the
    /// reading. An event stored meanwhile brings its own rows, and one pruned
    /// meanwhile leaves a row that matches nothing.
    pub fn ensure_event_refs(&self, session_id: &str) -> rusqlite::Result<()> {
        if self.event_refs_ready(session_id)? {
            return Ok(());
        }
        let mut statement = self.connection.prepare(&format!(
            "SELECT seq, type, json_extract(json,'$.messageId'), json_extract(json,'$.toolCallId'),
                    json_extract(json,'$.agentId'), json_extract(json,'$.parentToolCallId')
               FROM event WHERE session_id=?1 AND type IN ({})",
            ref_types_sql()
        ))?;
        let rows = statement
            .query_map([session_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        let owns_transaction = self.connection.is_autocommit();
        self.allow_writes(|| {
            if owns_transaction {
                self.connection.execute_batch("BEGIN IMMEDIATE")?;
            }
            let filled = (|| {
                for (seq, kind, message, tool, agent, parent) in rows {
                    let refs = event_refs(
                        &kind,
                        message.as_deref(),
                        tool.as_deref(),
                        agent.as_deref(),
                        parent.as_deref(),
                    );
                    self.remember_event_refs(session_id, seq, &kind, &refs)?;
                }
                self.connection.execute(
                    "INSERT OR IGNORE INTO event_ref_filled (session_id) VALUES (?1)",
                    [session_id],
                )?;
                Ok(())
            })();
            if owns_transaction {
                match &filled {
                    Ok(()) => self.connection.execute_batch("COMMIT")?,
                    Err(_) => {
                        let _ = self.connection.execute_batch("ROLLBACK");
                    }
                }
            }
            filled
        })
    }

    /// The chats that have events but no `event_ref_filled` row or no status
    /// rows (`view_event`), in id order.
    ///
    /// Found by seeking the event key one chat at a time, so the list costs
    /// one index probe a chat and never reads an event.
    fn unfilled_chats(&self) -> rusqlite::Result<Vec<String>> {
        let mut chats = Vec::new();
        let mut next: Option<String> =
            self.connection
                .query_row("SELECT MIN(session_id) FROM event", [], |row| row.get(0))?;
        let mut after = self
            .connection
            .prepare("SELECT MIN(session_id) FROM event WHERE session_id > ?1")?;
        while let Some(chat) = next {
            next = after.query_row([&chat], |row| row.get(0))?;
            if !self.event_refs_ready(&chat)? || !self.view_events_ready(&chat)? {
                chats.push(chat);
            }
        }
        Ok(chats)
    }

    /// One slice of the background fill: list the chats left to fill, or file
    /// the next run of one chat's events by id, for about `budget` at most.
    /// Returns whether anything is left.
    ///
    /// A chat is read a run at a time in seq order and each run is written in
    /// its own short transaction, so the writer can answer a send between any
    /// two runs even while it fills a chat of gigabytes. An event appended
    /// meanwhile brings its own rows, which the run reaching it ignores.
    pub fn backfill_step(&self, fill: &mut Backfill, budget: Duration) -> rusqlite::Result<bool> {
        let Some(chats) = fill.chats.as_mut() else {
            fill.chats = Some(self.unfilled_chats()?.into());
            return Ok(!fill.done());
        };
        let (session_id, after) = match fill.current.take() {
            Some(current) => current,
            None => match chats.pop_front() {
                Some(chat) => (chat, 0),
                None => return Ok(false),
            },
        };
        if after == 0 && !self.view_events_ready(&session_id)? {
            self.fill_view_events(&session_id)?;
        }
        // A reader may have filled it meanwhile, for a call's details.
        if self.event_refs_ready(&session_id)? {
            return Ok(!fill.done());
        }
        let started = std::time::Instant::now();
        let mut statement = self.connection.prepare_cached(&format!(
            "SELECT seq, type, json_extract(json,'$.messageId'), json_extract(json,'$.toolCallId'),
                    json_extract(json,'$.agentId'), json_extract(json,'$.parentToolCallId')
               FROM event WHERE session_id=?1 AND seq>?2 AND +type IN ({})
              ORDER BY seq",
            ref_types_sql()
        ))?;
        let mut rows = statement.query(params![session_id, after])?;
        let mut run = Vec::new();
        let mut finished = true;
        while let Some(row) = rows.next()? {
            run.push((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
            ));
            if started.elapsed() >= budget {
                finished = false;
                break;
            }
        }
        drop(rows);
        drop(statement);
        let last = run.last().map(|row| row.0).unwrap_or(after);
        let owns_transaction = self.connection.is_autocommit();
        if owns_transaction {
            self.connection.execute_batch("BEGIN IMMEDIATE")?;
        }
        let written = (|| {
            for (seq, kind, message, tool, agent, parent) in &run {
                let refs = event_refs(
                    kind,
                    message.as_deref(),
                    tool.as_deref(),
                    agent.as_deref(),
                    parent.as_deref(),
                );
                self.remember_event_refs(&session_id, *seq, kind, &refs)?;
            }
            // A chat deleted while it was being filled gets no mark.
            if finished {
                self.connection
                    .prepare_cached(
                        "INSERT OR IGNORE INTO event_ref_filled (session_id)
                           SELECT ?1 WHERE EXISTS(SELECT 1 FROM event WHERE session_id=?1)",
                    )?
                    .execute([&session_id])
                    .map(|marked| fill.filled += marked)
            } else {
                Ok(())
            }
        })();
        if owns_transaction {
            match &written {
                Ok(()) => self.connection.execute_batch("COMMIT")?,
                Err(_) => {
                    let _ = self.connection.execute_batch("ROLLBACK");
                }
            }
        }
        written?;
        if !finished {
            fill.current = Some((session_id, last));
        }
        Ok(!fill.done())
    }

    /// Fill the id rows of up to `max_chats` chats an older build left
    /// without them, each exactly as `ensure_event_refs` would, and say how
    /// many were filled: 0 once none are left. The writer runs the same fill
    /// a slice at a time between its commands (`backfill_step`).
    pub fn backfill_event_refs(&self, max_chats: usize) -> rusqlite::Result<usize> {
        let mut fill = Backfill {
            chats: Some(self.unfilled_chats()?.into_iter().take(max_chats).collect()),
            ..Backfill::default()
        };
        while self.backfill_step(&mut fill, Duration::from_millis(50))? {}
        Ok(fill.filled)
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
    }

    /// At most `limit` of the chat's events after `after` and up to `upto`,
    /// read as `events_since` reads them.
    fn events_in(&self, session_id: &str, after: i64, upto: i64, limit: i64) -> rusqlite::Result<Vec<Event>> {
        self.connection
            .prepare_cached(
                "SELECT seq, json FROM event WHERE session_id = ?1 AND seq > ?2 AND seq <= ?3
                  ORDER BY seq LIMIT ?4",
            )?
            .query_map(params![session_id, after, upto, limit], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .map(|row| {
                let (seq, json) = row?;
                let mut event: Event = serde_json::from_str(&json).map_err(json_error)?;
                event.fields.insert("seq".to_string(), serde_json::json!(seq));
                super::wire::bound_event(&mut event);
                Ok(event)
            })
            .collect()
    }

    pub fn events_since(&self, session_id: &str, since: i64) -> rusqlite::Result<Vec<Event>> {
        let mut statement = self.connection.prepare(
            "SELECT seq, json FROM event WHERE session_id = ?1 AND seq > ?2 ORDER BY seq",
        )?;
        let rows = statement.query_map(params![session_id, since], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            let (seq, json) = row?;
            let mut event: Event = serde_json::from_str(&json).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    1,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })?;
            // Legacy helper rows kept the sequence in the indexed SQL column
            // but not always in their JSON. SQL is the durable ordering source
            // for both old and native events, so decode it back onto the wire.
            event
                .fields
                .insert("seq".to_string(), serde_json::json!(seq));
            super::wire::bound_event(&mut event);
            Ok(event)
        })
        .collect()
    }

    /// Only canonical helper edges, used once to restore terminal tombstones
    /// before accepting a new live helper signal after a process restart.
    pub fn agent_lifecycle_events(&self, session_id: &str) -> rusqlite::Result<Vec<Event>> {
        let mut statement = self.connection.prepare(
            r#"SELECT json FROM (
                 SELECT seq,json FROM event
                  WHERE session_id=?1 AND type IN
                    ('agent.started','agent.finished','agent.identified','agent.relayed')
                    AND seq > COALESCE((SELECT MAX(seq) FROM event
                      WHERE session_id=?1 AND type='transcript.reset'),0)
                 UNION ALL
                 SELECT seq,json FROM (
                   SELECT seq,json,
                          ROW_NUMBER() OVER (
                            PARTITION BY json_extract(json,'$.agentId') ORDER BY seq DESC
                          ) AS place
                     FROM event WHERE session_id=?1 AND type='agent.progress'
                       AND seq > COALESCE((SELECT MAX(seq) FROM event
                         WHERE session_id=?1 AND type='transcript.reset'),0)
                 ) WHERE place=1
               ) ORDER BY seq"#,
        )?;
        let found = statement
            .query_map([session_id], |row| {
                let json: String = row.get(0)?;
                serde_json::from_str(&json).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })
            })?
            .collect();
        found
    }

    pub fn event_count(&self, session_id: &str) -> rusqlite::Result<i64> {
        self.connection.query_row(
            "SELECT COUNT(*) FROM event WHERE session_id = ?1 AND type IN ('message.started','tool.started','notice')",
            [session_id], |row| row.get(0))
    }

    pub fn session_activity(&self, session_id: &str) -> rusqlite::Result<SessionActivity> {
        let mut statement = self.connection.prepare(
            "SELECT json_extract(json,'$.state'), COALESCE(json_extract(json,'$.label'),''), json_extract(json,'$.at') FROM event WHERE session_id=?1 AND type='session.state' ORDER BY seq DESC")?;
        let mut rows = statement.query_map([session_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        let Some((state, label, at)) = rows.next().transpose()? else {
            return Ok(SessionActivity {
                label: String::new(),
                detail: String::new(),
                call: Value::Null,
                busy_since: None,
            });
        };
        let counting = matches!(
            state.as_str(),
            "starting" | "thinking" | "streaming" | "running_tool" | "waiting_for_agents" | "waiting_permission"
        );
        let shown = if state == "dormant" { "" } else { label.as_str() };
        // Rows are read newest first and only while they repeat the newest:
        // the first different one ends the run, and every row before the
        // chat's current stretch is never read.
        let busy_since = if counting {
            let mut since = at.clone();
            for row in rows {
                let (s, l, earlier) = row?;
                if s != state || l != label {
                    break;
                }
                since = earlier;
            }
            Some(since)
        } else {
            None
        };
        Ok(SessionActivity {
            label: shown.to_string(),
            // Read by the caller that has the row in front of it: this one
            // walks back over the chat's current stretch of states, and the
            // detail belongs to the latest of them alone.
            detail: String::new(),
            call: Value::Null,
            busy_since,
        })
    }

    pub fn latest_state_seq(&self, session_id: &str) -> rusqlite::Result<Option<i64>> {
        self.connection.query_row(
            "SELECT MAX(seq) FROM event WHERE type='session.state' AND session_id=?1",
            [session_id],
            |row| row.get(0),
        )
    }

    pub fn session_status(&self, session_id: &str) -> rusqlite::Result<Option<Value>> {
        self.connection
            .query_row(
                "SELECT json FROM event WHERE session_id=?1 AND type='session.state' ORDER BY seq DESC LIMIT 1",
                [session_id],
                |row| row.get::<_, String>(0),
            )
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
        let number = |sql: &str| {
            self.connection
                .query_row(sql, [session_id], |row| row.get::<_, i64>(0))
        };
        // The assistant's message ids are gathered once and the completions
        // matched against that set. Asking `EXISTS` per completion instead
        // re-read every started message of the chat for each one, so a chat
        // with eight thousand turns paid sixty million json reads and held
        // the one database thread for fifteen seconds — every other read and
        // every incoming event queued behind it (bw-oion.1).
        let turns = number(
            "SELECT COUNT(*) FROM event c WHERE c.session_id=?1 AND c.type='message.completed' \
             AND json_extract(c.json,'$.messageId') IN ( \
               SELECT json_extract(json,'$.messageId') FROM event \
               WHERE session_id=?1 AND type='message.started' \
                 AND json_extract(json,'$.role')='assistant')",
        )?;
        let tool_calls =
            number("SELECT COUNT(*) FROM event WHERE session_id=?1 AND type='tool.started'")?;
        let helper_count =
            number("SELECT COUNT(*) FROM event WHERE session_id=?1 AND type='agent.started'")?;
        let forgettings = number("SELECT COUNT(*) FROM event WHERE session_id=?1 AND type='note' AND json_extract(json,'$.kind') IN ('compact','thread/compacted')")?;
        let cost = self.connection.query_row("SELECT json_extract(json,'$.cost') FROM event WHERE session_id=?1 AND type='cost' AND json_extract(json,'$.cost.kind')='tokens' ORDER BY seq DESC LIMIT 1",[session_id],|row|row.get::<_,String>(0)).optional()?.and_then(|text|serde_json::from_str(&text).ok());
        Ok(TokenStats {
            turns,
            tool_calls,
            forgettings,
            helper_count,
            cost,
        })
    }
    pub fn timeline_count(&self, session_id: &str) -> rusqlite::Result<i64> {
        self.connection.query_row("SELECT COUNT(*) FROM event WHERE session_id=?1 AND type IN ('message.started','tool.started','note','ask.permission','notice','agent.started')",[session_id],|row|row.get(0))
    }
    pub fn followed_to(&self, session_id: &str) -> rusqlite::Result<Option<i64>> {
        self.connection
            .query_row(
                "SELECT CASE WHEN imported_recipe>=CASE brand WHEN 'claude' THEN ?1 ELSE ?2 END THEN followed_to ELSE NULL END FROM session WHERE id=?3",
                rusqlite::params![CLAUDE_IMPORT_RECIPE, IMPORT_RECIPE, session_id],
                |row| row.get(0),
            )
            .optional()
            .map(Option::flatten)
    }
    pub fn imported_by(&self, session_id: &str) -> rusqlite::Result<Option<i64>> {
        self.connection.query_row(
            "SELECT CASE WHEN imported_recipe IS NOT NULL THEN imported_recipe WHEN imported_at IS NOT NULL THEN 0 ELSE NULL END FROM session WHERE id=?1",
            [session_id],
            |row| row.get(0),
        ).optional().map(Option::flatten)
    }
    pub fn mark_imported(&self, session_id: &str) -> rusqlite::Result<usize> {
        self.connection.execute(
            "UPDATE session SET imported_at=?1,imported_recipe=CASE brand WHEN 'claude' THEN ?2 ELSE ?3 END,followed_to=NULL,followed_drawn=NULL WHERE id=?4",
            rusqlite::params![chrono::Utc::now().to_rfc3339(), CLAUDE_IMPORT_RECIPE, IMPORT_RECIPE, session_id],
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
        Ok(self.connection.query_row("SELECT 1 FROM event WHERE session_id=?1 AND type='session.started' AND COALESCE(json_extract(json,'$.readOnly'),0)!=1 LIMIT 1",[session_id],|_|Ok(())).optional()?.is_some())
    }

    /// Events needed to rebuild only the non-transcript portion of a view.
    /// Transcript rows and agents already live in indexed projection tables;
    /// replaying their raw deltas here defeats on-demand history loading.
    pub fn view_events(&self, session_id: &str) -> rusqlite::Result<Vec<Event>> {
        // The mark sorts first, as seq 0, and is not an event.
        let mut filed: Vec<(i64, String)> = self
            .connection
            .prepare_cached("SELECT DISTINCT seq, json FROM view_event WHERE session_id = ?1 ORDER BY seq")?
            .query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let rows = if filed.first().is_some_and(|(seq, json)| *seq == 0 && json.is_empty()) {
            filed.remove(0);
            filed
        } else {
            self.connection
                .prepare_cached(VIEW_EVENTS_SQL)?
                .query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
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

    fn view_events_ready(&self, session_id: &str) -> rusqlite::Result<bool> {
        self.connection
            .prepare_cached("SELECT 1 FROM view_event WHERE session_id=?1 AND slot=''")?
            .exists([session_id])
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

    /// File a chat's older view events, from the log, once. Run by the
    /// writer, so no append lands between the read and the mark.
    fn fill_view_events(&self, session_id: &str) -> rusqlite::Result<()> {
        let rows: Vec<(i64, String)> = self
            .connection
            .prepare_cached(VIEW_EVENTS_SQL)?
            .query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let owns_transaction = self.connection.is_autocommit();
        if owns_transaction {
            self.connection.execute_batch("BEGIN IMMEDIATE")?;
        }
        let filled = (|| {
            for (seq, json) in &rows {
                // A row that is not an event says nothing the view can use,
                // as the log's own reader would have refused it.
                if let Ok(event) = serde_json::from_str::<Event>(json) {
                    self.file_view_event(session_id, *seq, &event, json)?;
                }
            }
            self.connection
                .prepare_cached(
                    "INSERT OR IGNORE INTO view_event (session_id, slot, seq, json)
                       SELECT ?1, '', 0, '' WHERE EXISTS(SELECT 1 FROM event WHERE session_id=?1)",
                )?
                .execute([session_id])?;
            Ok(())
        })();
        if owns_transaction {
            match &filled {
                Ok(()) => self.connection.execute_batch("COMMIT")?,
                Err(_) => {
                    let _ = self.connection.execute_batch("ROLLBACK");
                }
            }
        }
        filled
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
            r#"SELECT json FROM event
               WHERE session_id=?1 AND type='session.pinned'
               ORDER BY seq DESC"#,
        )?;
        let rows = statement.query_map([session_id], |row| row.get::<_, String>(0))?;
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
        let at = menu["at"].as_str().map(str::to_string).unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
        self.connection.execute(
            "INSERT INTO provider_catalogue (brand, profile, project_id, project_path, at, json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (brand, profile, project_id, project_path)
             DO UPDATE SET at = excluded.at, json = excluded.json",
            params![
                session.brand,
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

    /// The models and efforts a provider account last offered, for a chat
    /// choosing what its workers start on: what it offered in this project
    /// if it has run here, else what it offered most recently anywhere.
    pub fn account_catalogue(&self, brand: &str, profile: &str, project_id: &str, project_path: &str) -> rusqlite::Result<Option<Value>> {
        self.connection
            .query_row(
                "SELECT json FROM provider_catalogue WHERE brand = ?1 AND profile = ?2
                 ORDER BY (project_id = ?3 AND project_path = ?4) DESC, at DESC LIMIT 1",
                params![brand, profile, project_id, project_path],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(|json| serde_json::from_str::<Value>(&json).map_err(json_error))
            .transpose()
            .map(|catalogue| {
                catalogue.map(|catalogue| json!({"models": catalogue["models"], "efforts": catalogue["efforts"]}))
            })
    }

    fn stored_catalogue(&self, session: &Session) -> rusqlite::Result<Option<Value>> {
        self.connection
            .query_row(
                "SELECT json FROM provider_catalogue
                 WHERE brand = ?1 AND profile = ?2 AND project_id = ?3 AND project_path = ?4",
                params![
                    session.brand,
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

    /// The title the person explicitly chose, distinct from the provider's
    /// generated session title. Old rename events predate `titleSource`; their
    /// exact app-written shape remains recognizable so the first shipped
    /// version of Rename is repaired on upgrade rather than asking for another
    /// rename.
    pub(crate) fn explicit_title(&self, session_id: &str) -> rusqlite::Result<Option<String>> {
        let mut statement = self.connection.prepare(
            r#"SELECT json FROM event
               WHERE session_id=?1 AND type='session.pinned'
               ORDER BY seq DESC"#,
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
        // An agent's reply arrives in thousands of pieces and is held
        // (`grow_message`). What a person wrote is stored at once: it is one
        // piece, and it is read back the moment it is sent.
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
    /// A piece of a reply opened by this process is held, and the stored
    /// message is rewritten at most every `GROWN_WAITS` or `GROWN_HELD` bytes,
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
        let Some(held) = growing.get_mut(&key) else {
            return self.add_to_message(session_id, message_id, text);
        };
        held.text.push_str(text);
        if held.text.len() < GROWN_HELD && held.stored_at.elapsed() < GROWN_WAITS {
            return Ok(());
        }
        let text = std::mem::take(&mut held.text);
        held.stored_at = std::time::Instant::now();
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

    /// Store what is held of a chat's streamed replies and stop holding them:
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
            keys.into_iter().filter_map(|key| growing.remove(&key).map(|held| (key, held))).collect()
        };
        for ((session, message), held) in ended {
            self.add_to_message(&session, &message, &held.text)?;
        }
        Ok(())
    }

    /// Store everything held and keep holding: the messages are about to be
    /// read on this connection.
    fn store_grown_now(&self) -> rusqlite::Result<()> {
        if self.growing.borrow().is_empty() {
            return Ok(());
        }
        let held: Vec<_> = self
            .growing
            .borrow_mut()
            .iter_mut()
            .filter(|(_, held)| !held.text.is_empty())
            .map(|(key, held)| {
                held.stored_at = std::time::Instant::now();
                (key.clone(), std::mem::take(&mut held.text))
            })
            .collect();
        for ((session, message), text) in held {
            self.add_to_message(&session, &message, &text)?;
        }
        Ok(())
    }

    /// Store what has waited `GROWN_WAITS`, so a reply that stopped arriving
    /// part way is not held for good. The replies stay held.
    pub fn store_grown_that_waited(&self) -> rusqlite::Result<()> {
        if self.growing.borrow().is_empty() {
            return Ok(());
        }
        let waited: Vec<_> = self
            .growing
            .borrow_mut()
            .iter_mut()
            .filter(|(_, held)| !held.text.is_empty() && held.stored_at.elapsed() >= GROWN_WAITS)
            .map(|(key, held)| {
                held.stored_at = std::time::Instant::now();
                (key.clone(), std::mem::take(&mut held.text))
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
     * The messages a reader wrote while the agent was working and chose to
     * hold rather than interrupt with.
     *
     * A held message is the reader's, not the provider's: it is kept here
     * rather than in the event stream so it survives a reload and a restart,
     * and so every window watching the chat sees the same waiting line. It
     * becomes an ordinary message only when it is sent, either by the chat
     * settling or by the reader pushing it through.
     *
     * `sending` is the whole of the race control. Two drains can look at the
     * same chat in the same instant — the five-second sweep and the event that
     * ended the turn — and both would otherwise take the same line and send it
     * twice. Taking a line is a conditional update, so exactly one of them
     * comes away with it, and a send that fails puts it back (bw-r54j.2).
     */
    pub fn hold_message(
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
                "SELECT COALESCE(MAX(position), 0) + 1 FROM held_message WHERE session_id = ?1",
                params![session_id],
                |row| row.get(0),
            )
            .unwrap_or(1);
        self.connection.prepare_cached(
            "INSERT INTO held_message (id, session_id, position, text, images, parts, held_at, sending, origin)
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
        Ok(held_row(id, session_id, text, images.clone(), parts.cloned(), from.cloned(), at, false))
    }

    /// Every message this chat is holding, oldest first.
    pub fn held_messages(&self, session_id: &str) -> rusqlite::Result<Vec<Value>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT id, text, images, parts, held_at, pushed, origin FROM held_message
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
            Ok(held_row(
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

    /// Whether this chat has a held message no sender has claimed yet.
    pub fn has_waiting_message(&self, session_id: &str) -> rusqlite::Result<bool> {
        self.connection
            .prepare_cached("SELECT EXISTS (SELECT 1 FROM held_message WHERE session_id = ?1 AND sending = 0)")?
            .query_row(params![session_id], |row| row.get(0))
    }

    /**
     * Claim one held message for sending, or nothing when another sender
     * already has it.
     *
     * `id` names a message the reader pushed; without one this takes the
     * oldest, which is what a settled chat does on its own.
     */
    pub fn take_held(
        &self,
        session_id: &str,
        id: Option<&str>,
    ) -> rusqlite::Result<Option<Value>> {
        let held = self.held_messages(session_id)?;
        let wanted = match id {
            Some(id) => held.into_iter().find(|row| row["id"] == json!(id)),
            None => held.into_iter().next(),
        };
        let Some(wanted) = wanted else {
            return Ok(None);
        };
        let taken = self
            .connection
            .prepare_cached("UPDATE held_message SET sending = 1 WHERE id = ?1 AND sending = 0")?
            .execute(params![wanted["id"].as_str().unwrap_or_default()])?;
        Ok((taken == 1).then_some(wanted))
    }

    /**
     * Move a waiting message to the front of its chat's queue, because the
     * reader asked for it now.
     *
     * The turn is being interrupted for this message, so it is the one the
     * turn's end sends, whatever was waiting before it, and it is marked
     * pushed: the reader has sent it, and it is drawn as sent. None when it is
     * not waiting any more: already on its way, dropped, or never this chat's.
     */
    pub fn put_first(&self, session_id: &str, id: &str) -> rusqlite::Result<Option<Value>> {
        let moved = self.connection.prepare_cached(
            "UPDATE held_message
             SET position = (SELECT MIN(position) - 1 FROM held_message WHERE session_id = ?1),
                 pushed = 1
             WHERE id = ?2 AND session_id = ?1 AND sending = 0",
        )?.execute(params![session_id, id])?;
        if moved == 0 {
            return Ok(None);
        }
        Ok(self.held_messages(session_id)?.into_iter().find(|row| row["id"] == json!(id)))
    }

    /**
     * Put pushed messages back to plain waiting, because the turn they were
     * pushed into was stopped rather than ended for them. Answers the rows it
     * changed, first in line first.
     */
    pub fn unpush_held(&self, session_id: &str) -> rusqlite::Result<Vec<Value>> {
        let pushed: Vec<Value> = self
            .held_messages(session_id)?
            .into_iter()
            .filter(|row| row["pushed"] == json!(true))
            .collect();
        self.connection
            .prepare_cached("UPDATE held_message SET pushed = 0 WHERE session_id = ?1")?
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
    pub fn release_held(&self, id: &str) -> rusqlite::Result<()> {
        self.connection
            .prepare_cached("UPDATE held_message SET sending = 0, pushed = 0 WHERE id = ?1")?
            .execute(params![id])?;
        Ok(())
    }

    /**
     * Drop a held message at the reader's word.
     *
     * A message already claimed for sending is not the reader's to drop: it is
     * on its way, and deleting the row here would leave the transcript with a
     * message nothing is holding and nothing can put back. Those answer None,
     * the same as an id this chat never held.
     */
    pub fn drop_held(&self, session_id: &str, id: &str) -> rusqlite::Result<Option<Value>> {
        let held = self
            .held_messages(session_id)?
            .into_iter()
            .find(|row| row["id"] == json!(id));
        let gone = self
            .connection
            .prepare_cached("DELETE FROM held_message WHERE id = ?1 AND session_id = ?2 AND sending = 0")?
            .execute(params![id, session_id])?;
        Ok((gone == 1).then_some(held).flatten())
    }

    /// Forget a claimed message once its send was accepted.
    pub fn forget_held(&self, id: &str) -> rusqlite::Result<()> {
        self.connection
            .prepare_cached("DELETE FROM held_message WHERE id = ?1")?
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
               -- name it. A hit the reader cannot place still says the word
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
    /// reference to this chat (bw-mi3s.3). The person's messages are their own
    /// words, without the blocks Atelier added to them.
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
                    format!("User: {}", super::metadata::persons_words(&text))
                }
            })
            .collect::<Vec<_>>();
        Ok(lines.join("\n\n"))
    }

    /// What chat `session_id` was asked to do, oldest first: the owner's own
    /// words and the lines Atelier sent that carry a request (`tell::asking`),
    /// without the blocks Atelier added; not its ledger summaries, warnings or
    /// reports.
    pub fn asks(&self, session_id: &str) -> rusqlite::Result<Vec<String>> {
        self.store_grown_now()?;
        let mut statement = self.connection.prepare(
            "SELECT m.text FROM message m WHERE m.session_id=?1 AND m.role='user' AND m.text<>''
               AND NOT EXISTS (
                 SELECT 1 FROM event e WHERE e.session_id=m.session_id AND e.type='message.started'
                   AND json_extract(e.json, '$.messageId')=m.message_id
                   AND json_extract(e.json, '$.from') IS NOT NULL
                   AND COALESCE(json_extract(e.json, '$.from.asks'), 0)<>1)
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
                 (session_id, project_id, brand, day, at, usd, input, output, total)
               VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)"#,
            params![
                turn.session_id,
                turn.project_id,
                turn.brand,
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
    /// A provider that names no dollars — Claude speaks tokens, and a
    /// subscription has no per-turn price to report — leaves `usd` null rather
    /// than claiming zero, which is a different statement.
    pub fn remember_turn_cost(
        &self,
        session_id: &str,
        at: &str,
        cost: &serde_json::Value,
    ) -> rusqlite::Result<()> {
        let Some((project_id, brand)) = self
            .connection
            .query_row(
                "SELECT project_id, brand FROM session WHERE id = ?1",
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
            brand,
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
            r#"SELECT day, project_id, brand,
                      COALESCE(SUM(usd), 0), COALESCE(SUM(total), 0)
               FROM turn GROUP BY day, project_id, brand ORDER BY day"#,
        )?;
        let found = statement
            .query_map([], |row| {
                Ok(Spend {
                    day: row.get(0)?,
                    project_id: row.get(1)?,
                    brand: row.get(2)?,
                    usd: row.get(3)?,
                    tokens: row.get(4)?,
                })
            })?
            .collect();
        found
    }

    pub fn tool_details(&self, session_id: &str, tool_id: &str) -> rusqlite::Result<Option<Value>> {
        let mut statement = self.connection.prepare(TOOL_DETAILS_SQL)?;
        let rows =
            statement.query_map(params![session_id, tool_id], |row| row.get::<_, String>(0))?;
        let mut found = false;
        let mut input = json!({});
        let mut output = Value::Null;
        let mut diff = Value::Null;
        for row in rows {
            let event: Value = serde_json::from_str(&row?).map_err(json_error)?;
            found = true;
            match event["type"].as_str() {
                // A call whose arguments are not an object has none: the
                // reader is handed the same empty object it starts with
                // rather than a null it would read a key off (bw-t26l.20).
                Some("tool.started") => {
                    if event["input"].is_object() {
                        input = event["input"].clone()
                    }
                }
                Some("tool.completed") => output = event["output"].clone(),
                Some("diff") => {
                    diff = json!({"path":event["path"],"before":event["before"],"after":event["after"],"line":event.get("line").cloned().unwrap_or(Value::Null)})
                }
                _ => {}
            }
        }
        Ok(found.then(|| json!({"input":input,"output":output,"diff":diff})))
    }

    /// Materialise the canonical fold when the event tail has moved.
    ///
    /// The event table remains the source of truth. Projection rows are a
    /// disposable read cache with the same all-or-nothing transaction used by
    /// the helper this replaces.
    fn ensure_transcript_projection(&self, session_id: &str) -> rusqlite::Result<i64> {
        let (newest_seq, reset_seq) = self.connection.query_row(
            PROJECTION_HEAD_SQL,
            [session_id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )?;
        let held = self
            .connection
            .query_row(
                r#"SELECT projected_seq, reset_seq, fold_version
                     FROM transcript_projection WHERE session_id = ?1"#,
                [session_id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()?
            // Rows an older fold left are not behind, they are wrong, and
            // catching them up on new events does not repair them. Forgetting
            // them here puts each chat down the cold path below exactly once.
            .filter(|(_, _, fold)| *fold == TRANSCRIPT_FOLD_VERSION);
        if held.map(|(seq, reset, _)| (seq, reset)) == Some((newest_seq, reset_seq)) {
            return Ok(newest_seq);
        }

        match held {
            Some((projected_seq, held_reset, _)) if held_reset == reset_seq => {
                self.catch_up_transcript_projection(
                    session_id,
                    projected_seq,
                    newest_seq,
                    reset_seq,
                )?;
                Ok(newest_seq)
            }
            _ => {
                // A cold or incompatible projection starts empty at the last
                // reset, then uses the same row-local tail algorithm as a live
                // chat. Folding the entire event log into one growing Vec made
                // first open quadratic and blocked every other chat behind the
                // single database actor for tens of seconds.
                let transaction = self.connection.unchecked_transaction()?;
                transaction.execute(
                    "DELETE FROM transcript_item WHERE session_id = ?1",
                    [session_id],
                )?;
                transaction.execute(
                    "DELETE FROM transcript_agent WHERE session_id = ?1",
                    [session_id],
                )?;
                transaction.execute(
                    r#"INSERT INTO transcript_projection
                         (session_id,projected_seq,reset_seq,fold_version)
                       VALUES (?1,?2,?2,?3)
                       ON CONFLICT(session_id) DO UPDATE SET
                         projected_seq=excluded.projected_seq,
                         reset_seq=excluded.reset_seq,
                         fold_version=excluded.fold_version,
                         live_agents='[]', finished_agents=0"#,
                    params![session_id, reset_seq, TRANSCRIPT_FOLD_VERSION],
                )?;
                transaction.commit()?;
                self.catch_up_transcript_projection(session_id, reset_seq, newest_seq, reset_seq)?;
                Ok(newest_seq)
            }
        }
    }

    /// Whether the chat's stored items hold every event it has.
    ///
    /// Read off the chat's projection row alone: the writer notes there each
    /// event it writes (`project_appended`), so the log need not be asked.
    pub(crate) fn transcript_projection_current(&self, session_id: &str) -> rusqlite::Result<bool> {
        self.connection
            .prepare_cached(
                "SELECT 1 FROM transcript_projection
                  WHERE session_id=?1 AND projected_seq=event_seq AND fold_version=?2",
            )?
            .exists(params![session_id, TRANSCRIPT_FOLD_VERSION])
    }

    /// Bring a chat's stored items a run of events nearer its log, and say
    /// whether they are current. The writer runs this for a chat an open
    /// found behind, between its commands. A chat with none, or with items
    /// an older fold left, starts again from its last reset. Each run is its
    /// own short transaction, so the writer answers between runs even on a
    /// chat of gigabytes; chats nobody opens are never read for it.
    pub fn build_items_step(&self, session_id: &str) -> rusqlite::Result<bool> {
        if self.transcript_projection_current(session_id)? {
            return Ok(true);
        }
        const RUN: i64 = 256;
        let (newest_seq, reset_seq): (i64, i64) = self
            .connection
            .prepare_cached(PROJECTION_HEAD_SQL)?
            .query_row([session_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let held: Option<(i64, i64, i64)> = self
            .connection
            .prepare_cached(
                "SELECT projected_seq, reset_seq, fold_version FROM transcript_projection WHERE session_id=?1",
            )?
            .query_row([session_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .optional()?;
        self.projected_agents.borrow_mut().remove(session_id);
        let transaction = self.connection.unchecked_transaction()?;
        let from = match held {
            Some((projected, held_reset, fold))
                if fold == TRANSCRIPT_FOLD_VERSION && held_reset == reset_seq =>
            {
                projected
            }
            _ => {
                for table in ["transcript_item", "transcript_agent"] {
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
        let events = self.events_in(session_id, from, newest_seq, RUN)?;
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

    /// Advance an existing projection through only its unseen event tail.
    ///
    /// Each event loads and rewrites only the transcript rows it can affect.
    /// This preserves the former implementation's open-time bound: a live
    /// tail never causes an old conversation to be loaded and folded again.
    fn catch_up_transcript_projection(
        &self,
        session_id: &str,
        projected_seq: i64,
        newest_seq: i64,
        reset_seq: i64,
    ) -> rusqlite::Result<()> {
        let events = self.events_since(session_id, projected_seq)?;
        let transaction = self.connection.unchecked_transaction()?;
        if !events.is_empty() {
            let agents = self.projected_agents_without_ensuring(session_id)?;
            self.project_events(&transaction, session_id, &events, agents)?;
        }
        transaction.execute(
            r#"UPDATE transcript_projection
                 SET projected_seq=?1,reset_seq=?2,fold_version=?4,event_seq=MAX(event_seq,?1)
               WHERE session_id=?3"#,
            params![newest_seq, reset_seq, session_id, TRANSCRIPT_FOLD_VERSION],
        )?;
        transaction.commit()?;
        self.projected_agents.borrow_mut().remove(session_id);
        Ok(())
    }

    /// Fold `events` into the chat's stored items and helpers, rewriting
    /// only the rows each one can affect, inside the caller's transaction.
    /// `agents` are the chat's stored helpers; the helpers after `events`
    /// are returned.
    fn project_events(
        &self,
        transaction: &rusqlite::Connection,
        session_id: &str,
        events: &[Event],
        mut agents: Vec<Value>,
    ) -> rusqlite::Result<Vec<Value>> {
        let events = joined_pieces(events);
        let mut helpers_changed = false;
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
            // Helpers are copied only for an event that can change them, to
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
            }
            for item in projection.items() {
                let Some(key) = item_key(item) else { continue };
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
            let same_helpers = |left: &[Value], right: &[Value]| {
                left.len() == right.len()
                    && left.iter().zip(right).all(|(left, right)| left["id"] == right["id"])
            };
            if agents == was {
                // Nothing a helper shows changed.
                continue;
            }
            helpers_changed = true;
            if same_helpers(&agents, &was) {
                // The same helpers in the same order: only the ones that
                // changed are written, not every helper the chat ever ran.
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
        if helpers_changed {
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

    /// Keep the chat's stored items current with the event just written, in
    /// the same transaction, so a chat is opened from them and never from
    /// its event log. A chat whose items are not current (from before this,
    /// or trimmed) is left alone: it is read from the log until an open has
    /// the writer build them (`build_items_step`).
    fn project_appended(&self, session_id: &str, seq: i64, json: &str) -> rusqlite::Result<()> {
        if seq == 1 {
            self.connection
                .prepare_cached(
                    "INSERT OR IGNORE INTO transcript_projection
                       (session_id,projected_seq,reset_seq,fold_version) VALUES (?1,0,0,?2)",
                )?
                .execute(params![session_id, TRANSCRIPT_FOLD_VERSION])?;
        }
        let held = self
            .connection
            .prepare_cached(
                "SELECT projected_seq, event_seq, fold_version FROM transcript_projection WHERE session_id=?1",
            )?
            .query_row([session_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?))
            })
            .optional()?;
        let Some((projected, written, fold)) = held else {
            return Ok(());
        };
        if seq <= projected {
            // Written below what the items already hold: they can no longer
            // say what the log does, so they are built again.
            self.projected_agents.borrow_mut().remove(session_id);
            self.connection
                .prepare_cached("DELETE FROM transcript_projection WHERE session_id=?1")?
                .execute([session_id])?;
            return Ok(());
        }
        let mut event: Event = serde_json::from_str(json).map_err(json_error)?;
        event.fields.insert("seq".into(), json!(seq));
        super::wire::bound_event(&mut event);
        let piece = matches!(event.kind, EventKind::TextDelta | EventKind::ThinkingDelta);
        let current = fold == TRANSCRIPT_FOLD_VERSION && projected == written;
        // A reply streams in as many small pieces, and folding each into its
        // message rewrote the whole message every time: a 600 KB reply in
        // 2,000 pieces wrote about a gigabyte. The pieces are held back and
        // folded as one when anything else is written, which is at the
        // latest the message's own end. Meanwhile the chat is read from its
        // log, as one whose items are behind.
        let holding = self.held_pieces.borrow().get(session_id) == Some(&projected);
        if !(current || holding) || piece {
            if current && piece {
                self.held_pieces.borrow_mut().insert(session_id.to_string(), projected);
            }
            // Behind: note how far the log has gone, for the build.
            self.connection
                .prepare_cached(
                    "UPDATE transcript_projection SET event_seq=MAX(event_seq,?2) WHERE session_id=?1",
                )?
                .execute(params![session_id, seq])?;
            return Ok(());
        }
        self.held_pieces.borrow_mut().remove(session_id);
        let events = if holding {
            self.events_in(session_id, projected, seq, i64::MAX)?
        } else {
            vec![event]
        };
        let Some(event) = events.last() else {
            return Ok(());
        };
        if event.kind == EventKind::TranscriptReset {
            self.projected_agents.borrow_mut().remove(session_id);
            for table in ["transcript_item", "transcript_agent"] {
                self.connection
                    .prepare_cached(&format!("DELETE FROM {table} WHERE session_id=?1"))?
                    .execute([session_id])?;
            }
            self.connection
                .prepare_cached(
                    "UPDATE transcript_projection SET projected_seq=?2, reset_seq=?2, event_seq=?2,
                       live_agents='[]', finished_agents=0
                      WHERE session_id=?1",
                )?
                .execute(params![session_id, seq])?;
            return Ok(());
        }
        // The helpers held from the last event written, if nothing else has
        // moved the items since; read again otherwise.
        let held_agents = self
            .projected_agents
            .borrow_mut()
            .remove(session_id)
            .filter(|(at, _)| *at == projected)
            .map(|(_, agents)| agents);
        let agents = match held_agents {
            Some(agents) => agents,
            None => self.projected_agents_without_ensuring(session_id)?,
        };
        let agents = self.project_events(&self.connection, session_id, &events, agents)?;
        self.connection
            .prepare_cached(
                "UPDATE transcript_projection SET projected_seq=?2, event_seq=?2 WHERE session_id=?1",
            )?
            .execute(params![session_id, seq])?;
        self.projected_agents.borrow_mut().insert(session_id.to_string(), (seq, agents));
        Ok(())
    }

    /// A fixed-size page of complete visible transcript items, in reading order.
    pub fn transcript_items(
        &self,
        session_id: &str,
        before: Option<i64>,
        limit: usize,
    ) -> rusqlite::Result<TranscriptItemPage> {
        let held: Option<(i64, bool)> = self
            .connection
            .prepare_cached(
                "SELECT projected_seq, projected_seq=event_seq AND fold_version=?2
                   FROM transcript_projection WHERE session_id=?1",
            )?
            .query_row(params![session_id, TRANSCRIPT_FOLD_VERSION], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let has_projection = held.is_some();
        let current = held.filter(|(_, current)| *current).map(|(seq, _)| seq);
        // The first page is read from the chat's stored items when the
        // writer has kept them current, which it does as it writes each
        // event: a few rows, however long the chat. Items that are behind (a
        // chat from before, or trimmed, not yet filled again) are never
        // caught up here, which would put the chat's event tail on the open;
        // the page is read from the log, and negative cursors keep that
        // chat's older pages on the same log reading.
        if before.is_some_and(|cursor| cursor < 0)
            || !has_projection
            || (before.is_none() && current.is_none())
        {
            return self.event_transcript_items(session_id, before, limit);
        }
        // Current items are read as they stand. An older page of items that
        // are behind is caught up first, which a reader is let do for this
        // alone.
        let newest_seq = match current {
            Some(seq) => seq,
            None => self.allow_writes(|| self.ensure_transcript_projection(session_id))?,
        };
        let ceiling = before.unwrap_or(i64::MAX);
        let mut statement = self.connection.prepare_cached(
            r#"SELECT position, json FROM transcript_item INDEXED BY transcript_item_by_nesting
                 WHERE session_id = ?1 AND visible = 1 AND nested = 0 AND position < ?2
                 ORDER BY position DESC LIMIT ?3"#,
        )?;
        let mut rows: Vec<(i64, serde_json::Value)> = statement
            .query_map(params![session_id, ceiling, limit as i64], |row| {
                let position = row.get(0)?;
                let json: String = row.get(1)?;
                let item = serde_json::from_str(&json).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        1,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })?;
                Ok((position, item))
            })?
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
        // The helpers' newest rows below the page, counted apart from the
        // chat's own items, as the log's reading counts them
        // (`bounded_page_items`): a helper's thought begun before the page's
        // oldest item is still on it while it runs.
        let mut nested_statement = self.connection.prepare_cached(
            r#"SELECT position,json FROM transcript_item INDEXED BY transcript_item_by_nesting
               WHERE session_id=?1 AND visible=1 AND nested=1 AND position<?2
               ORDER BY position DESC LIMIT ?3"#,
        )?;
        let nested = nested_statement
            .query_map(params![session_id, ceiling, limit as i64], |row| {
                let position = row.get(0)?;
                let json: String = row.get(1)?;
                let item = serde_json::from_str(&json).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        1,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })?;
                Ok((position, item))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.extend(nested);
        rows.sort_by_key(|row| row.0);
        Ok(TranscriptItemPage {
            items: rows.into_iter().map(|row| row.1).collect(),
            cursor: if has_older { oldest } else { None },
            has_older,
            newest_seq,
        })
    }

    /// Initial chat reads need the live helpers and a count, never old reports.
    /// Read only lifecycle identity/state into Rust, then hydrate selected ids.
    ///
    /// The rows come off the type index. Left to itself, the planner walked
    /// every row of the chat in order to test its type: 600,000 rows and 8 s
    /// from disk to find 2,000, before the first page of a long chat was sent.
    ///
    /// The answer is kept until the chat stores another of those rows, which
    /// the index alone says (as in `projected_agents`): one open of a chat
    /// asks this several times over, and each asking read every helper's
    /// stored report again.
    fn agent_states(&self, session_id: &str) -> rusqlite::Result<Vec<(i64, Value)>> {
        let seen: (i64, i64) = self.connection.prepare_cached(
            "SELECT COALESCE(MAX(seq),0), COUNT(*) FROM event INDEXED BY event_by_type \
             WHERE session_id=?1 AND type IN \
               ('agent.started','agent.progress','agent.finished','transcript.reset')",
        )?.query_row([session_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        if let Some((at, states)) = self.agent_states_seen.borrow().get(session_id) {
            if *at == seen {
                return Ok(states.clone());
            }
        }
        let states = self.read_agent_states(session_id)?;
        self.agent_states_seen
            .borrow_mut()
            .insert(session_id.to_string(), (seen, states.clone()));
        Ok(states)
    }

    fn read_agent_states(&self, session_id: &str) -> rusqlite::Result<Vec<(i64, Value)>> {
        let mut statement = self.connection.prepare(AGENT_STATES_SQL)?;
        let events = statement.query_map([session_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?.map(|row| {
            let (seq, json) = row?;
            Ok((seq, serde_json::from_str::<Event>(&json).map_err(json_error)?))
        }).collect::<rusqlite::Result<Vec<_>>>()?;
        let mut starts = HashMap::new();
        for (seq, event) in &events {
            if event.kind == EventKind::AgentStarted {
                if let Some(id) = event.fields.get("agentId").and_then(Value::as_str) {
                    starts.entry(id.to_string()).or_insert(*seq);
                }
            }
        }
        let projection = fold_all(&events.into_iter().map(|(_, event)| event).collect::<Vec<_>>());
        Ok(projection.agents().iter().filter_map(|agent| {
            Some((*starts.get(agent["id"].as_str()?)?, agent.clone()))
        }).collect())
    }

    fn agents_by_ids(&self, session_id: &str, ids: &[String]) -> rusqlite::Result<Vec<Value>> {
        if ids.is_empty() { return Ok(Vec::new()); }
        // A chat not filled yet is not filled here, on its first open (see
        // `event_transcript_items`): its helpers' rows come off the type
        // index, the same rows `agent_states` has just read, and their JSON
        // says whose they are.
        if !self.event_refs_ready(session_id)? {
            let mut statement = self.connection.prepare(
                r#"SELECT json FROM event INDEXED BY event_by_type
                   WHERE type IN ('agent.started','agent.finished','agent.identified','agent.relayed','agent.progress')
                     AND session_id=?1
                     AND seq>COALESCE((SELECT MAX(seq) FROM event WHERE session_id=?1 AND type='transcript.reset'),0)
                     AND json_extract(json,'$.agentId') IN (SELECT value FROM json_each(?2))
                   ORDER BY seq"#,
            )?;
            let events = statement.query_map(params![session_id, serde_json::to_string(ids).map_err(json_error)?], |row| row.get::<_, String>(0))?
                .map(|row| serde_json::from_str::<Event>(&row?).map_err(json_error))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            return Ok(fold_all(&events).agents().to_vec());
        }
        let refs = ids.iter().map(|id| format!("a:{id}")).collect::<Vec<_>>();
        let mut statement = self.connection.prepare(
            r#"WITH picked(seq) AS (
                 SELECT seq FROM event_ref WHERE session_id=?1
                   AND ref IN (SELECT value FROM json_each(?2))
                   AND seq>COALESCE((SELECT MAX(seq) FROM event WHERE session_id=?1 AND type='transcript.reset'),0)
               ) SELECT event.json FROM picked CROSS JOIN event
                 ON event.session_id=?1 AND event.seq=picked.seq
                 WHERE event.type IN ('agent.started','agent.finished','agent.identified','agent.relayed','agent.progress')
                 ORDER BY event.seq"#,
        )?;
        let events = statement.query_map(params![session_id, serde_json::to_string(&refs).map_err(json_error)?], |row| row.get::<_, String>(0))?
            .map(|row| serde_json::from_str::<Event>(&row?).map_err(json_error))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(fold_all(&events).agents().to_vec())
    }

    pub fn snapshot_agents(&self, session_id: &str) -> rusqlite::Result<(Vec<Value>, usize)> {
        // The stored helpers, when current: the live ones and a count of the
        // rest, however many the chat has run.
        let held: Option<(String, i64)> = self
            .connection
            .prepare_cached(
                "SELECT live_agents, finished_agents FROM transcript_projection
                  WHERE session_id=?1 AND projected_seq=event_seq AND fold_version=?2",
            )?
            .query_row(params![session_id, TRANSCRIPT_FOLD_VERSION], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        if let Some((live, finished)) = held {
            return Ok((serde_json::from_str(&live).map_err(json_error)?, finished as usize));
        }
        let rows = self.agent_states(session_id)?;
        let ids = rows.iter().filter(|(_, row)| !agent_is_finished(row))
            .filter_map(|(_, row)| row["id"].as_str().map(str::to_string)).collect::<Vec<_>>();
        let finished = rows.len() - ids.len();
        Ok((self.agents_by_ids(session_id, &ids)?, finished))
    }

    /// The cursor is the agent's first start sequence, stable across new events.
    pub fn finished_agents(&self, session_id: &str, after: Option<i64>, limit: usize) -> rusqlite::Result<Value> {
        self.begin_read()?;
        let result = (|| {
            let rows = self.agent_states(session_id)?;
            let selected = rows.iter().filter(|(seq, row)| *seq > after.unwrap_or(0) && agent_is_finished(row))
                .take(limit.saturating_add(1)).collect::<Vec<_>>();
            let has_more = selected.len() > limit;
            let page = &selected[..selected.len().min(limit)];
            let ids = page.iter().filter_map(|(_, row)| row["id"].as_str().map(str::to_string)).collect::<Vec<_>>();
            let agents = self.agents_by_ids(session_id, &ids)?;
            let cursor = if has_more { page.last().map(|(seq, _)| *seq) } else { None };
            Ok(serde_json::json!({"agents":agents,"cursor":cursor,"hasMore":has_more}))
        })();
        let _ = self.end_read();
        result
    }

    pub fn projected_agents(&self, session_id: &str) -> rusqlite::Result<Vec<serde_json::Value>> {
        // The side panel is not transcript history. Rebuild it from durable
        // lifecycle edges plus only the newest progress report per agent, the
        // same bounded contract the final Node reader used. In particular, do
        // not let a stale transcript projection force a full chat catch-up.
        //
        // The status sweep asks this for every live chat every five seconds,
        // and the rows it folds carry each helper's whole report: tens of
        // megabytes a sweep on a chat that ran many helpers, read again with
        // nothing changed, and from disk once the page cache lets go of them
        // (bw-26n5). The index alone says whether anything changed: a new
        // lifecycle row raises the newest seq, a reset is itself one, and
        // pruning keeps each agent's newest progress, so the fold stands.
        let seen: (i64, i64) = self.connection.query_row(
            "SELECT COALESCE(MAX(seq),0), COUNT(*) FROM event WHERE session_id=?1 AND type IN \
               ('agent.started','agent.finished','agent.identified','agent.relayed',\
                'agent.progress','transcript.reset')",
            [session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if let Some((at, agents)) = self.agents_folded.borrow().get(session_id) {
            if *at == seen {
                return Ok(agents.clone());
            }
        }
        let agents = fold_all(&self.agent_lifecycle_events(session_id)?)
            .agents()
            .to_vec();
        self.agents_folded
            .borrow_mut()
            .insert(session_id.to_string(), (seen, agents.clone()));
        Ok(agents)
    }

    /// Read a cold conversation newest-first without constructing its complete
    /// durable projection. Negative cursors are opaque event anchors used only
    /// by this fallback; the browser already treats cursors as opaque numbers.
    ///
    /// A chat an older build left without id rows is not filled here: that
    /// read the whole chat's JSON, 15 seconds on the first open of a 2 GB
    /// chat. Its newest events are filed by id into a temporary table
    /// instead, a window that widens only until the page is full, and the
    /// page is read from that the same way; the writer's background fill
    /// (`backfill_step`) gives the chat its own rows later.
    fn event_transcript_items(
        &self,
        session_id: &str,
        before: Option<i64>,
        limit: usize,
    ) -> rusqlite::Result<TranscriptItemPage> {
        let newest_seq: i64 = self.connection.query_row(
            "SELECT COALESCE(MAX(seq),0) FROM event WHERE session_id=?1",
            [session_id],
            |row| row.get(0),
        )?;
        let ceiling = before
            .filter(|cursor| *cursor < 0)
            .map(|cursor| cursor.saturating_abs())
            .unwrap_or_else(|| newest_seq.saturating_add(1));
        let reset_seq: i64 = self.connection.query_row(
            "SELECT COALESCE(MAX(seq),0) FROM event WHERE session_id=?1 AND type='transcript.reset' AND seq<?2",
            params![session_id, ceiling],
            |row| row.get(0),
        )?;
        let filled = self.event_refs_ready(session_id)?;
        let mut span = PAGE_REF_WINDOW;
        let (refs, items, anchors) = loop {
            let refs = if filled {
                RefRows::FILLED.above(reset_seq)
            } else {
                let above = ceiling.saturating_sub(span).max(reset_seq);
                self.load_ref_window(session_id, above, ceiling)?;
                RefRows::WINDOW.above(above)
            };
            let (items, anchors, full) =
                self.event_page_items(session_id, ceiling, reset_seq, limit, &refs)?;
            if full || refs.above <= reset_seq {
                break (refs, items, anchors);
            }
            span = span.saturating_mul(4);
        };
        let oldest_anchor = items
            .iter()
            .filter(|item| item_counts_toward_page(item))
            .filter_map(item_key)
            .filter_map(|key| anchors.get(&key).copied())
            .min();
        let has_older = match oldest_anchor {
            // Each check stops at the first match, read through an index.
            Some(cursor) if cursor > reset_seq => {
                self.connection.query_row(
                    &format!(
                        r#"SELECT EXISTS(SELECT 1 FROM {table} AS start INDEXED BY {by_seq}
                        WHERE start.session_id=?1 AND start.seq>?2 AND start.seq<?3
                          AND start.type IN ('message.started','thinking.delta','tool.started')
                          AND NOT EXISTS(SELECT 1 FROM {table} AS parent INDEXED BY {by_seq}
                            WHERE parent.session_id=?1 AND parent.seq=start.seq
                              AND parent.ref>='p:' AND parent.ref<'p;'))"#,
                        table = refs.table,
                        by_seq = refs.by_seq
                    ),
                    params![session_id, refs.above, cursor],
                    |row| row.get::<_, bool>(0),
                )? || (refs.above > reset_seq
                    // Below the window nothing is filed by id; the chat's
                    // own starts are told from a helper's by their JSON.
                    && self.connection.query_row(
                        r#"SELECT EXISTS(SELECT 1 FROM event INDEXED BY event_by_type
                            WHERE type IN ('message.started','thinking.delta','tool.started')
                              AND session_id=?1 AND seq>?2 AND seq<=?3
                              AND json_extract(json,'$.parentToolCallId') IS NULL)"#,
                        params![session_id, reset_seq, refs.above],
                        |row| row.get::<_, bool>(0),
                    )?)
                    || !self.newest_rare_anchors(session_id, cursor, reset_seq, 1)?.is_empty()
            }
            _ => false,
        };
        Ok(TranscriptItemPage {
            items,
            cursor: oldest_anchor.filter(|_| has_older).map(|seq| -seq),
            has_older,
            newest_seq,
        })
    }

    /// The newest `limit` of a chat's own rows below `ceiling`, read through
    /// the id rows `refs` names, with when each began; and whether the page
    /// is full, which it may not be when `refs` is only a window.
    fn event_page_items(
        &self,
        session_id: &str,
        ceiling: i64,
        reset_seq: i64,
        limit: usize,
        refs: &RefRows,
    ) -> rusqlite::Result<(Vec<Value>, HashMap<String, i64>, bool)> {
        let wanted = limit.saturating_add(8);
        let mut candidate_count = wanted;
        loop {
            // Walk the chat's ids newest first and stop once enough of its
            // own messages and calls have started. Seeking `event_ref` by id
            // prefix instead read every id row the chat ever stored, which
            // took seconds on a long chat from a cold disk (bw-yg67a.1).
            let walk = self.walk_newest_refs(session_id, ceiling, refs, candidate_count, limit)?;
            let mut starts = walk.roots.values().copied().collect::<Vec<_>>();
            // A rare row older than the walk cannot outrank the starts it found.
            starts.extend(self.newest_rare_anchors(
                session_id,
                ceiling,
                walk.floor.saturating_sub(1).max(reset_seq),
                candidate_count,
            )?);
            starts.sort_unstable_by(|left, right| right.cmp(left));
            let cutoff = starts
                .get(candidate_count.saturating_sub(1))
                .copied()
                .unwrap_or_else(|| refs.above.saturating_add(1));
            let mut wanted_refs = Vec::new();
            let mut tools = Vec::new();
            for (key, seq) in &walk.roots {
                if *seq < cutoff {
                    continue;
                }
                let (kind, id) = key.split_once(':').unwrap_or(("", key));
                if kind == "tool" {
                    wanted_refs.push(format!("t:{id}"));
                    tools.push(id.to_string());
                } else {
                    wanted_refs.push(format!("m:{id}"));
                }
            }
            wanted_refs.extend(walk.child_messages.iter().map(|id| format!("m:{id}")));
            wanted_refs.extend(walk.child_tools.iter().map(|id| format!("t:{id}")));
            tools.extend(walk.child_tools.iter().cloned());
            wanted_refs.sort_unstable();
            wanted_refs.dedup();

            // Read only the chosen messages, calls and helpers by id, plus the
            // rare kinds newer than the cutoff. A helper starts after its call,
            // so it lies inside the walked window.
            let mut statement = self.connection.prepare(&format!(
                r#"WITH
               selected_agents(id) AS (
                 SELECT DISTINCT json_extract(json,'$.agentId') FROM event INDEXED BY event_by_type
                 WHERE type='agent.started' AND session_id=?1 AND seq>=?6 AND seq<?3
                   AND json_extract(json,'$.toolCallId') IN (SELECT value FROM json_each(?5))
               ),
               -- A picture a CALL answered with names the call and leaves
               -- messageId null, so it is filed under the call; one naming a
               -- message is filed under that (bw-343e.1).
               wanted(ref) AS (
                 SELECT value FROM json_each(?4)
                 UNION SELECT 'a:' || id FROM selected_agents
               ),
               picked(seq) AS (
                 SELECT seq FROM {table}
                 WHERE session_id=?1 AND ref IN (SELECT ref FROM wanted) AND seq>?7 AND seq<?3
                 UNION
                 SELECT seq FROM event INDEXED BY event_by_type
                 WHERE session_id=?1 AND seq>=?2 AND seq<?3 AND type IN
                   ('ask.permission','ask.resolved','question.requested','question.resolved',
                    'plan.proposed','plan.resolved','provider.message','notice','note')
               )
               -- CROSS JOIN keeps the picked seqs on the outside: a plain
               -- join let SQLite walk every row of the chat instead.
               SELECT event.seq,event.json FROM picked
               CROSS JOIN event ON event.session_id=?1 AND event.seq=picked.seq
               WHERE NOT(event.type='note' AND json_extract(event.json,'$.rank')='detail')
               ORDER BY event.seq"#,
                table = refs.table
            ))?;
            let rows = statement
                .query_map(
                    params![
                        session_id,
                        cutoff,
                        ceiling,
                        serde_json::to_string(&wanted_refs).map_err(json_error)?,
                        serde_json::to_string(&tools).map_err(json_error)?,
                        walk.floor,
                        reset_seq
                    ],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut anchors = HashMap::<String, i64>::new();
            let mut events = Vec::with_capacity(rows.len());
            for (seq, json) in rows {
                let mut event: Event = serde_json::from_str(&json).map_err(json_error)?;
                event.fields.insert("seq".into(), json!(seq));
                super::wire::bound_event(&mut event);
                if let Some(key) = event_item_anchor(&event) {
                    anchors.insert(key, seq);
                }
                events.push(event);
            }
            let projection = fold_all(&events);
            let items = bounded_page_items(projection.items(), limit);
            let primary_count = items
                .iter()
                .filter(|item| item_counts_toward_page(item))
                .count();
            if primary_count >= limit || cutoff <= refs.above.saturating_add(1) {
                return Ok((items, anchors, primary_count >= limit));
            }
            // Retractions and identity refinements can make creation anchors
            // disappear during folding. Walking a little further back is cheap
            // and guarantees a full page.
            candidate_count = candidate_count.saturating_add(wanted);
        }
    }

    /// File the events of one stretch of a chat, `above < seq < ceiling`, by
    /// id into this connection's own temporary table, the way
    /// `ensure_event_refs` files the whole chat into `event_ref`. Only the
    /// stretch's own events are read, and nothing is written to the
    /// database, so a reader does it as well as the writer.
    fn load_ref_window(&self, session_id: &str, above: i64, ceiling: i64) -> rusqlite::Result<()> {
        let mut statement = self.connection.prepare_cached(&format!(
            "SELECT seq, type, json_extract(json,'$.messageId'), json_extract(json,'$.toolCallId'),
                    json_extract(json,'$.agentId'), json_extract(json,'$.parentToolCallId')
               FROM event WHERE session_id=?1 AND seq>?2 AND seq<?3 AND +type IN ({})",
            ref_types_sql()
        ))?;
        let rows = statement
            .query_map(params![session_id, above, ceiling], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        self.allow_writes(|| {
            self.connection.execute_batch(
                "CREATE TEMP TABLE IF NOT EXISTS page_ref (
                   session_id TEXT NOT NULL,
                   ref TEXT NOT NULL,
                   seq INTEGER NOT NULL,
                   type TEXT NOT NULL,
                   PRIMARY KEY (session_id, ref, seq)
                 ) WITHOUT ROWID;
                 CREATE INDEX IF NOT EXISTS temp.page_ref_by_seq ON page_ref(session_id, seq, type);
                 DELETE FROM temp.page_ref;",
            )?;
            let mut insert = self.connection.prepare_cached(
                "INSERT OR IGNORE INTO temp.page_ref (session_id, ref, seq, type) VALUES (?1,?2,?3,?4)",
            )?;
            for (seq, kind, message, tool, agent, parent) in rows {
                for reference in event_refs(
                    &kind,
                    message.as_deref(),
                    tool.as_deref(),
                    agent.as_deref(),
                    parent.as_deref(),
                ) {
                    insert.execute(params![session_id, reference, seq, kind])?;
                }
            }
            Ok(())
        })
    }

    /// Walk a chat's ids from `ceiling` back towards `reset_seq`, newest first,
    /// and stop once `roots` of its own messages and calls have started. Each
    /// row read is one small index entry, never an event's JSON, and the walk
    /// never reads further back than the page needs (bw-yg67a.1).
    fn walk_newest_refs(
        &self,
        session_id: &str,
        ceiling: i64,
        refs: &RefRows,
        roots: usize,
        tail: usize,
    ) -> rusqlite::Result<RefWalk> {
        let mut walk = RefWalk {
            roots: HashMap::new(),
            child_messages: Vec::new(),
            child_tools: Vec::new(),
            floor: refs.above.saturating_add(1),
        };
        let mut statement = self.connection.prepare_cached(&format!(
            "SELECT seq, ref, type FROM {} INDEXED BY {}
             WHERE session_id=?1 AND seq<?2 AND seq>?3 ORDER BY seq DESC",
            refs.table, refs.by_seq
        ))?;
        let mut rows = statement.query(params![session_id, ceiling, refs.above])?;
        let mut group: Vec<(String, String)> = Vec::new();
        let mut group_seq = None;
        let finish = |walk: &mut RefWalk, seq: i64, group: &mut Vec<(String, String)>| {
            let parented = group.iter().any(|(id, _)| id.starts_with("p:"));
            for (id, kind) in group.drain(..) {
                let key = match (id.split_once(':'), kind.as_str()) {
                    (Some(("m", id)), "message.started") => ("message", id.to_string()),
                    (Some(("m", id)), "thinking.delta") => ("thinking", id.to_string()),
                    (Some(("t", id)), "tool.started") => ("tool", id.to_string()),
                    _ => continue,
                };
                if parented {
                    let ids = if key.0 == "tool" {
                        &mut walk.child_tools
                    } else {
                        &mut walk.child_messages
                    };
                    if ids.len() < tail && !ids.contains(&key.1) {
                        ids.push(key.1);
                    }
                } else {
                    walk.roots.insert(format!("{}:{}", key.0, key.1), seq);
                }
            }
            walk.floor = seq;
        };
        while let Some(row) = rows.next()? {
            let seq = row.get::<_, i64>(0)?;
            if group_seq.is_some_and(|current| current != seq) {
                finish(&mut walk, group_seq.unwrap_or(seq), &mut group);
                if walk.roots.len() >= roots {
                    return Ok(walk);
                }
            }
            group_seq = Some(seq);
            group.push((row.get(1)?, row.get(2)?));
        }
        if let Some(seq) = group_seq {
            finish(&mut walk, seq, &mut group);
        }
        // The walk reached the reset, or the bottom of the window, so nothing
        // older that these rows know of can belong to the page.
        walk.floor = refs.above.saturating_add(1);
        Ok(walk)
    }

    /// When the newest `count` rare rows (notes, asks, questions, plans,
    /// provider messages, notices) before `ceiling` began, read newest first
    /// through the type index.
    fn newest_rare_anchors(
        &self,
        session_id: &str,
        ceiling: i64,
        reset_seq: i64,
        count: usize,
    ) -> rusqlite::Result<Vec<i64>> {
        let mut statement = self.connection.prepare_cached(
            r#"SELECT seq, CASE type
                 WHEN 'note' THEN 'note:' || json_extract(json,'$.noteId')
                 WHEN 'ask.permission' THEN 'ask:' || json_extract(json,'$.askId')
                 WHEN 'question.requested' THEN 'question:' || json_extract(json,'$.requestId')
                 WHEN 'plan.proposed' THEN 'plan:' || json_extract(json,'$.proposalId')
                 ELSE type || ':' || seq END
               FROM event INDEXED BY event_by_type
               WHERE type=?4 AND session_id=?1 AND seq<?2 AND seq>?3
                 AND NOT(type='note' AND json_extract(json,'$.rank')='detail')
               ORDER BY seq DESC LIMIT ?5"#,
        )?;
        let mut started = HashMap::<String, i64>::new();
        for kind in [
            "note",
            "ask.permission",
            "question.requested",
            "plan.proposed",
            "provider.message",
            "notice",
        ] {
            let rows = statement.query_map(
                params![session_id, ceiling, reset_seq, kind, count as i64],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?)),
            )?;
            for row in rows {
                let (seq, key) = row?;
                let key = key.unwrap_or_else(|| format!("{kind}:{seq}"));
                started
                    .entry(key)
                    .and_modify(|first| *first = (*first).min(seq))
                    .or_insert(seq);
            }
        }
        Ok(started.into_values().collect())
    }

    /// Page one helper's private transcript by the canonical call that owns
    /// its rows. This is deliberately independent from the parent chat cursor:
    /// a large helper cannot starve the main transcript, and exhausting the
    /// main transcript cannot make older helper words unreachable.
    pub fn agent_transcript_items(
        &self,
        session_id: &str,
        parent_id: &str,
        before: Option<i64>,
        limit: usize,
    ) -> rusqlite::Result<TranscriptItemPage> {
        // The helper's rows are found by the `p:` id its call files them
        // under and their events by id, never by reading the JSON of every
        // event in the chat: that was 2.3 GB from a cold disk on a 2.2 GB
        // chat (bw-xeeqg.3).
        self.ensure_event_refs(session_id)?;
        let newest_seq: i64 = self.connection.query_row(
            "SELECT COALESCE(MAX(seq),0) FROM event WHERE session_id=?1",
            [session_id],
            |row| row.get(0),
        )?;
        let ceiling = before
            .filter(|cursor| *cursor < 0)
            .map(|cursor| cursor.saturating_abs())
            .unwrap_or_else(|| newest_seq.saturating_add(1));
        let reset_seq: i64 = self.connection.query_row(
            "SELECT COALESCE(MAX(seq),0) FROM event WHERE session_id=?1 AND type='transcript.reset' AND seq<?2",
            params![session_id, ceiling],
            |row| row.get(0),
        )?;
        let batch = limit.saturating_add(8);
        let mut candidate_count = batch;
        let (items, anchors) = loop {
            let mut statement = self.connection.prepare(
                r#"WITH candidate_events(item_kind,item_id,started) AS (
                     SELECT CASE event.type
                       WHEN 'message.started' THEN 'message'
                       WHEN 'thinking.delta' THEN 'thinking'
                       WHEN 'tool.started' THEN 'tool'
                       WHEN 'ask.permission' THEN 'ask'
                       WHEN 'question.requested' THEN 'question'
                       WHEN 'plan.proposed' THEN 'plan' END,
                       CASE event.type
                       WHEN 'message.started' THEN json_extract(event.json,'$.messageId')
                       WHEN 'thinking.delta' THEN json_extract(event.json,'$.messageId')
                       WHEN 'tool.started' THEN json_extract(event.json,'$.toolCallId')
                       WHEN 'ask.permission' THEN json_extract(event.json,'$.askId')
                       WHEN 'question.requested' THEN json_extract(event.json,'$.requestId')
                       WHEN 'plan.proposed' THEN json_extract(event.json,'$.proposalId') END,
                       event.seq
                     FROM event_ref
                     CROSS JOIN event ON event.session_id=?1 AND event.seq=event_ref.seq
                     WHERE event_ref.session_id=?1 AND event_ref.ref='p:' || ?4
                       AND event_ref.seq>?2 AND event_ref.seq<?3
                   ), anchors(item_kind,item_id,started) AS (
                     SELECT item_kind,item_id,MIN(started) FROM candidate_events
                     GROUP BY item_kind,item_id ORDER BY MIN(started) DESC LIMIT ?5
                   ), selected_agents(id) AS (
                     SELECT DISTINCT json_extract(event.json,'$.agentId') FROM event
                     WHERE event.session_id=?1 AND event.seq>?2 AND event.seq<?3
                       AND event.type='agent.started'
                       AND json_extract(event.json,'$.toolCallId') IN
                           (SELECT item_id FROM anchors WHERE item_kind='tool')
                   ), picked(seq) AS (
                     SELECT seq FROM event_ref
                     WHERE session_id=?1 AND seq>?2 AND seq<?3
                       AND ref IN (SELECT 'm:' || item_id FROM anchors
                                   WHERE item_kind IN ('message','thinking'))
                       AND type IN ('message.started','text.delta','thinking.delta','message.completed',
                                    'message.retracted','image','image.compare','widget')
                     UNION
                     SELECT seq FROM event_ref
                     WHERE session_id=?1 AND seq>?2 AND seq<?3
                       AND ref IN (SELECT 't:' || item_id FROM anchors WHERE item_kind='tool')
                       AND type IN ('tool.started','tool.completed','tool.progress','diff')
                     UNION
                     SELECT seq FROM event_ref
                     WHERE session_id=?1 AND seq>?2 AND seq<?3
                       AND ref IN (SELECT 'a:' || id FROM selected_agents)
                     UNION
                     -- Asks, questions and plans are few; their ids are read
                     -- from their own rows through the type index.
                     SELECT seq FROM event
                     WHERE session_id=?1 AND seq>?2 AND seq<?3
                       AND type IN ('ask.permission','ask.resolved','question.requested',
                                    'question.resolved','plan.proposed','plan.resolved')
                       AND ((type IN ('ask.permission','ask.resolved')
                              AND json_extract(json,'$.askId') IN
                                  (SELECT item_id FROM anchors WHERE item_kind='ask'))
                         OR (type IN ('question.requested','question.resolved')
                              AND json_extract(json,'$.requestId') IN
                                  (SELECT item_id FROM anchors WHERE item_kind='question'))
                         OR (type IN ('plan.proposed','plan.resolved')
                              AND json_extract(json,'$.proposalId') IN
                                  (SELECT item_id FROM anchors WHERE item_kind='plan')))
                   )
                   SELECT event.seq,event.json FROM picked
                   CROSS JOIN event ON event.session_id=?1 AND event.seq=picked.seq
                   ORDER BY event.seq"#,
            )?;
            let rows = statement
                .query_map(
                    params![
                        session_id,
                        reset_seq,
                        ceiling,
                        parent_id,
                        candidate_count as i64
                    ],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut anchors = HashMap::<String, i64>::new();
            let mut events = Vec::with_capacity(rows.len());
            for (seq, json) in rows {
                let mut event: Event = serde_json::from_str(&json).map_err(json_error)?;
                event.fields.insert("seq".into(), json!(seq));
                super::wire::bound_event(&mut event);
                if let Some(key) = event_item_anchor(&event) {
                    anchors.insert(key, seq);
                }
                events.push(event);
            }
            let projection = fold_all(&events);
            let visible = projection
                .items()
                .iter()
                .filter(|item| item_visible(item) && item["parentId"].as_str() == Some(parent_id))
                .cloned()
                .collect::<Vec<_>>();
            let start = visible.len().saturating_sub(limit);
            let items = visible[start..].to_vec();
            if items.len() >= limit || candidate_count > anchors.len() {
                break (items, anchors);
            }
            candidate_count = candidate_count.saturating_add(batch);
        };
        let oldest_anchor = items
            .iter()
            .filter_map(item_key)
            .filter_map(|key| anchors.get(&key).copied())
            .min();
        let has_older = match oldest_anchor {
            Some(cursor) => self.connection.query_row(
                r#"SELECT EXISTS(SELECT 1 FROM event_ref
                    WHERE session_id=?1 AND ref='p:' || ?4 AND seq>?2 AND seq<?3)"#,
                params![session_id, reset_seq, cursor, parent_id],
                |row| row.get::<_, bool>(0),
            )?,
            None => false,
        };
        Ok(TranscriptItemPage {
            items,
            cursor: oldest_anchor.filter(|_| has_older).map(|seq| -seq),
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

/// Where a page reads a chat's id rows from: the chat's own in `event_ref`,
/// or, for a chat not yet filled, the window `load_ref_window` filed. Rows
/// are known for every seq above `above`.
struct RefRows {
    table: &'static str,
    by_seq: &'static str,
    above: i64,
}

impl RefRows {
    const FILLED: RefRows = RefRows { table: "event_ref", by_seq: "event_ref_by_seq", above: 0 };
    const WINDOW: RefRows = RefRows { table: "temp.page_ref", by_seq: "page_ref_by_seq", above: 0 };

    fn above(self, above: i64) -> RefRows {
        RefRows { above, ..self }
    }
}

/// How many of a chat's newest seqs an unfilled chat's first page files by
/// id; widened fourfold until the page is full. A turn is tens of events, so
/// this is usually one pass.
const PAGE_REF_WINDOW: i64 = 512;

/// What a backward walk over a chat's ids found: when each of its own
/// messages and calls started, the newest ids a helper's calls own, and the
/// oldest seq it read.
struct RefWalk {
    roots: HashMap<String, i64>,
    child_messages: Vec<String>,
    child_tools: Vec<String>,
    floor: i64,
}

fn event_item_anchor(event: &Event) -> Option<String> {
    let field = |name: &str| event.fields.get(name).and_then(Value::as_str);
    match event.kind {
        EventKind::MessageStarted => Some(format!("message:{}", field("messageId")?)),
        EventKind::ThinkingDelta => Some(format!("thinking:{}", field("messageId")?)),
        EventKind::ToolStarted => Some(format!("tool:{}", field("toolCallId")?)),
        EventKind::Note => Some(format!("note:{}", field("noteId")?)),
        EventKind::AskPermission => Some(format!("ask:{}", field("askId")?)),
        EventKind::QuestionRequested => Some(format!("question:{}", field("requestId")?)),
        EventKind::PlanProposed => Some(format!("plan:{}", field("proposalId")?)),
        EventKind::ProviderMessage => Some(format!(
            "provider_message:provider-message-{}",
            event.fields.get("seq")?.as_i64()?
        )),
        EventKind::Notice => Some(format!("notice-{}", event.fields.get("seq")?.as_i64()?))
            .map(|id| format!("notice:{id}")),
        _ => None,
    }
}

fn item_visible(item: &Value) -> bool {
    !(item["kind"] == "note" && item["rank"] == "detail")
}

/// The main conversation's page budget counts only rows the main transcript
/// can draw. Helper-owned words and commands remain available to the helper
/// panel, but a long child run cannot displace the parent conversation.
fn item_counts_toward_page(item: &Value) -> bool {
    if !item_visible(item) {
        return false;
    }
    let nested = matches!(item["kind"].as_str(), Some("tool" | "message" | "thinking"))
        && item["parentId"].as_str().is_some();
    !nested || (item["kind"] == "tool" && item["status"] == "failed")
}

/// Keep one fixed main-conversation page plus one fixed helper tail. The
/// latter preserves the existing subagent panel without allowing its private
/// transcript to make the main conversation blank or unbounded.
fn bounded_page_items(items: &[Value], limit: usize) -> Vec<Value> {
    let primary = items
        .iter()
        .enumerate()
        .filter(|(_, item)| item_counts_toward_page(item))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let nested = items
        .iter()
        .enumerate()
        .filter(|(_, item)| item_visible(item) && !item_counts_toward_page(item))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let mut selected = primary
        .into_iter()
        .rev()
        .take(limit)
        .chain(nested.into_iter().rev().take(limit))
        .collect::<Vec<_>>();
    selected.sort_unstable();
    selected.dedup();
    selected
        .into_iter()
        .map(|index| items[index].clone())
        .collect()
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
        // A picture a call answered with names the call, not a message, and
        // the row it has to reach is that call's. Asking for `message:` with
        // nothing after the colon loaded no row at all, so the picture had
        // nowhere to land even once the fold knew where to put it (bw-343e.1).
        EventKind::Image if !field("toolCallId").is_empty() => {
            vec![format!("tool:{}", field("toolCallId"))]
        }
        EventKind::Image
        | EventKind::ImageCompare
        | EventKind::Widget
        | EventKind::TextDelta
        | EventKind::MessageRetracted => vec![format!("message:{}", field("messageId"))],
        EventKind::ThinkingDelta => vec![format!("thinking:{}", field("messageId"))],
        EventKind::MessageCompleted => vec![
            format!("message:{}", field("messageId")),
            format!("thinking:{}", field("messageId")),
        ],
        EventKind::ToolStarted
        | EventKind::ToolCompleted
        | EventKind::ToolProgress
        | EventKind::Diff => vec![format!("tool:{}", field("toolCallId"))],
        EventKind::AgentFinished => agents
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
        brand: row.get("brand")?,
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
/// `content`), each progress report again, and the picture itself is already
/// its own `image` event. One PDF read of twenty pages stored 5 MB per event;
/// the manager's record reached 11 GB, and reading it filled the page cache
/// the service is limited by (bw-xeeqg.14). Nothing reads these runs back —
/// the transcript shows the `image` event — so they are kept as a note.
const BASE64_KEPT: usize = 4096;

fn carries_pictures(kind: EventKind) -> bool {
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

/// The upkeep job that runs `scrub_stored_base64` until nothing is left.
pub fn scrub_job(path: std::path::PathBuf) -> crate::upkeep::Job {
    crate::upkeep::Job::new("stored pictures", Duration::from_secs(24 * 3600), move |_| {
        match scrub_stored_base64(&path, 200) {
            Ok(Some(_)) => crate::upkeep::Turn::More,
            Ok(None) => crate::upkeep::Turn::Done,
            Err(error) => {
                tracing::warn!(%error, "stored pictures not cleaned; trying again later");
                crate::upkeep::Turn::Done
            }
        }
    })
}

/// The chats that stored an event after the one numbered `seen`, and the
/// number of the newest event now, for an index that follows the chat
/// database from another file and keeps the number it got to.
///
/// Events are only ever added at the end of the table, so the chats of the
/// rows past `seen` are all that said anything since. `None` for the chats
/// means every one of them: nothing has been seen yet, or the table ends
/// before `seen`, so its newest events were removed and their numbers will be
/// given out again.
pub fn chats_with_events_after(
    chats: &Connection,
    seen: Option<i64>,
) -> rusqlite::Result<(Option<std::collections::HashSet<String>>, i64)> {
    let newest: i64 = chats.query_row("SELECT COALESCE(MAX(rowid), 0) FROM event", [], |row| row.get(0))?;
    let spoke = match seen {
        Some(seen) if newest >= seen => Some(
            chats
                .prepare_cached("SELECT DISTINCT session_id FROM event WHERE rowid>?1")?
                .query_map([seen], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?,
        ),
        _ => None,
    };
    Ok((spoke, newest))
}

/// Clean tool events stored before `scrub_base64` ran on append, a few at a
/// time, so the record stops being read in full for pictures nobody shows.
///
/// Walks the `event_by_type` index by key, so each batch reads only the rows
/// it looks at; `octet_length` is read from the record header without
/// loading the text. Where it got to is kept, so a restart carries on.
/// Returns how many rows were rewritten; `None` once there is nothing left.
pub fn scrub_stored_base64(path: &Path, batch: usize) -> rusqlite::Result<Option<usize>> {
    let connection = Connection::open(path)?;
    connection.busy_timeout(Duration::from_secs(10))?;
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS event_scrub (
           type TEXT PRIMARY KEY, session_id TEXT NOT NULL, seq INTEGER NOT NULL, done INTEGER NOT NULL DEFAULT 0
         );",
    )?;
    for kind in ["tool.started", "tool.progress", "tool.completed"] {
        let (session, seq, done) = connection
            .query_row(
                "SELECT session_id, seq, done FROM event_scrub WHERE type = ?1",
                [kind],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?)),
            )
            .optional()?
            .unwrap_or_default();
        if done == 1 {
            continue;
        }
        let rows: Vec<(String, i64, i64)> = connection
            .prepare(
                "SELECT session_id, seq, octet_length(json) FROM event INDEXED BY event_by_type
                  WHERE type = ?1 AND (session_id, seq) > (?2, ?3)
                  ORDER BY session_id, seq LIMIT ?4",
            )?
            .query_map(params![kind, session, seq, batch as i64], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let Some((last_session, last_seq, _)) = rows.last().cloned() else {
            connection.execute(
                "INSERT INTO event_scrub (type, session_id, seq, done) VALUES (?1, '', 0, 1)
                 ON CONFLICT(type) DO UPDATE SET done = 1",
                [kind],
            )?;
            continue;
        };
        let transaction = connection.unchecked_transaction()?;
        let mut rewritten = 0;
        let mut touched = std::collections::HashSet::new();
        for (session_id, seq, size) in rows {
            if (size as usize) <= BASE64_KEPT {
                continue;
            }
            let json: String = transaction.query_row(
                "SELECT json FROM event WHERE session_id = ?1 AND seq = ?2",
                params![session_id, seq],
                |row| row.get(0),
            )?;
            let Ok(mut value) = serde_json::from_str::<Value>(&json) else {
                continue;
            };
            if scrub_base64(&mut value) > 0 {
                transaction.execute(
                    "UPDATE event SET json = ?3 WHERE session_id = ?1 AND seq = ?2",
                    params![session_id, seq, value.to_string()],
                )?;
                touched.insert(session_id.clone());
                rewritten += 1;
            }
        }
        transaction.execute(
            "INSERT INTO event_scrub (type, session_id, seq) VALUES (?1, ?2, ?3)
             ON CONFLICT(type) DO UPDATE SET session_id = ?2, seq = ?3",
            params![kind, last_session, last_seq],
        )?;
        upkeep::note_rewrites(&transaction, &touched)?;
        transaction.commit()?;
        return Ok(Some(rewritten));
    }
    Ok(None)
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

fn held_row(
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
        "heldAt": at,
        "pushed": pushed,
    });
    // Where a line Atelier sent on its own came from (`tell_chat`); absent
    // for what the owner wrote.
    if let Some(from) = from {
        row["from"] = from;
    }
    row
}

fn json_error(error: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(error))
}

fn migrate(connection: &mut Connection) -> rusqlite::Result<()> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    transaction
        .execute_batch("CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL);")?;
    let held = transaction
        .query_row("SELECT version FROM schema_version", [], |row| {
            row.get::<_, i64>(0)
        })
        .optional()?;
    let mut version = held.unwrap_or(0).max(0) as usize;
    if held.is_none() {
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
    if version > from {
        transaction.execute_batch("DELETE FROM view_event;")?;
    }
    transaction.execute("UPDATE schema_version SET version = ?1", [version as i64])?;
    transaction.commit()
}

fn reconcile_capabilities(transaction: &Transaction<'_>) -> rusqlite::Result<()> {
    // The event table's own key is (session_id, seq), so this index was an
    // exact copy of it: every append wrote it twice and it held a second
    // copy of the key on disk. It is dropped here, not in the numbered list,
    // because that list is replayed from whatever version a database is at
    // (bw-xeeqg.7).
    transaction.execute_batch("DROP INDEX IF EXISTS event_by_session;")?;
    // A chat is found by the provider's own id without knowing its brand,
    // and both keys that hold that id begin with the brand, so the lookup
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
               ALTER TABLE session ADD COLUMN said_since TEXT;
               UPDATE session SET said_state_seq =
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

    // Which account the chat runs on. Added here rather than in the numbered
    // list because this runs on every open and the list is replayed from
    // whatever version a database is at, where a second ADD COLUMN fails.
    if !columns(transaction, "session")?
        .iter()
        .any(|name| name == "profile")
    {
        transaction.execute_batch("ALTER TABLE session ADD COLUMN profile TEXT;")?;
    }
    // Whether the owner named the chat by hand, so a project's name template
    // can leave that name alone without reading the chat's events on every
    // list. Filled once from the same events `explicit_title` reads.
    if !columns(transaction, "session")?
        .iter()
        .any(|name| name == "named_by_owner")
    {
        transaction.execute_batch(
            r#"ALTER TABLE session ADD COLUMN named_by_owner INTEGER NOT NULL DEFAULT 0;
               UPDATE session SET named_by_owner = 1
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
    // Whether the app approves the chat's tool requests. It used to be a
    // permission mode of its own, `atelierAuto`, which could not be on while
    // the chat was in plan mode. A chat that was in it keeps approving, in
    // the asking mode the provider was actually left in.
    if !columns(transaction, "session")?
        .iter()
        .any(|name| name == "auto_approve")
    {
        transaction.execute_batch(
            r#"ALTER TABLE session ADD COLUMN auto_approve INTEGER NOT NULL DEFAULT 0;
               UPDATE session
               SET auto_approve = 1,
                   permission_mode = CASE brand WHEN 'claude' THEN 'default' ELSE 'on-request' END
               WHERE permission_mode = 'atelierAuto';"#,
        )?;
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
      Which events belong to which message, call and helper, by id. The first
      page of a chat and the pruning of old progress both pick events by those
      ids, and the ids live inside each event's JSON: finding them meant
      reading every tool result, progress report and picture the chat ever
      stored. On the owner's busiest chat that was a gigabyte on every page
      and a quarter of one on every progress update, on the one thread every
      send and stop waits behind (bw-0xeav.1). A chat's rows are filled once,
      the first time they are needed, and `event_ref_filled` says so.

      `event_ref_ready` was the same mark from before the `p:` ids a helper's
      call files its events under (bw-xeeqg.2). Dropping it has every chat
      filled once more, which adds those ids beside the ones it has.
    */
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS event_ref (
           session_id TEXT NOT NULL,
           ref TEXT NOT NULL,
           seq INTEGER NOT NULL,
           type TEXT NOT NULL,
           PRIMARY KEY (session_id, ref, seq)
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS event_ref_filled (session_id TEXT PRIMARY KEY);
         -- Lets a chat's first page walk its newest ids back and stop
         -- (bw-yg67a.1).
         CREATE INDEX IF NOT EXISTS event_ref_by_seq ON event_ref(session_id, seq, type);
         DROP TABLE IF EXISTS event_ref_ready;",
    )?;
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
        "CREATE TABLE IF NOT EXISTS held_message (
           id TEXT PRIMARY KEY,
           session_id TEXT NOT NULL,
           position INTEGER NOT NULL,
           text TEXT NOT NULL,
           images TEXT NOT NULL,
           parts TEXT,
           held_at TEXT NOT NULL,
           sending INTEGER NOT NULL DEFAULT 0
         );
         CREATE INDEX IF NOT EXISTS held_message_in_order
           ON held_message(session_id, position);",
    )?;
    // Whether the reader sent it now: the turn is being ended for it, so it is
    // drawn as sent rather than as waiting (`put_first`).
    if !columns(transaction, "held_message")?
        .iter()
        .any(|name| name == "pushed")
    {
        transaction
            .execute_batch("ALTER TABLE held_message ADD COLUMN pushed INTEGER NOT NULL DEFAULT 0;")?;
    }
    // Where a line Atelier sent on its own came from, kept while it waits so
    // it is still drawn as an automated message once sent.
    if !columns(transaction, "held_message")?
        .iter()
        .any(|name| name == "origin")
    {
        transaction.execute_batch("ALTER TABLE held_message ADD COLUMN origin TEXT;")?;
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
           brand TEXT NOT NULL,
           profile TEXT NOT NULL,
           project_id TEXT NOT NULL,
           project_path TEXT NOT NULL,
           at TEXT NOT NULL,
           json TEXT NOT NULL,
           PRIMARY KEY (brand, profile, project_id, project_path)
         );",
    )?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_handoff (
           session_id TEXT PRIMARY KEY,
           context TEXT NOT NULL
         );",
    )?;
    /*
      What has already been said about a chat, and to whom.

      Two different questions, which the app used to answer from three private
      copies that could not agree: the tray kept one in the browser, the page
      kept another in the tab, and the push watcher kept a third in memory that
      died with the process (bw-altj). One row per chat, here, beside the chat.

      `read_state` is the state the owner last READ the chat in — what the tray
      compares against, so a chat cleared while it wanted permission comes back
      the moment it wants something else. `announced_state` is the state last
      PUSHED to a device. They are deliberately apart: announcing something is
      not the owner having read it, and a push that emptied the tray would take
      the row away before he ever looked.
    */
    // Chats the owner moved to another folder of their project. The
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
    // cannot say when it appeared leaves the owner unable to tell a chat that
    // stopped a minute ago from one that stopped last night, and nothing
    // anywhere was writing that time down.
    let notice_columns = columns(transaction, "session_notice")?;
    for column in ["since", "since_state"] {
        if !notice_columns.iter().any(|name| name == column) {
            transaction
                .execute_batch(&format!("ALTER TABLE session_notice ADD COLUMN {column} TEXT;"))?;
        }
    }

    let event_columns = columns(transaction, "event")?;
    for column in ["provider", "provider_thread_id", "provider_event_id"] {
        if !event_columns.iter().any(|name| name == column) {
            transaction.execute_batch(&format!("ALTER TABLE event ADD COLUMN {column} TEXT;"))?;
        }
    }
    transaction.execute_batch(
        r#"CREATE UNIQUE INDEX IF NOT EXISTS event_by_provider_identity
             ON event(session_id, provider, provider_thread_id, provider_event_id)
             WHERE provider_event_id IS NOT NULL;
           CREATE INDEX IF NOT EXISTS event_by_type
             ON event(type, session_id, seq);
           CREATE TABLE IF NOT EXISTS transcript_item (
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
    // Whether an item is a helper's row: a tool call, message or thought
    // inside a helper, other than a failed call. A page takes the chat's own
    // items and the helpers' rows by separate counts, each off this index,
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
    // The chat's live helpers and how many have finished, kept on its
    // projection row as its helpers change, so an open reads them with the
    // row rather than every helper the chat ever ran. Rows from before are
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

    // Tasks (docs/tasks.md): the app's own record of work, keyed by project
    // and number, with one event row per change.
    super::tasks::ensure_schema(transaction)?;
    super::grids::ensure_schema(transaction)?;
    // What the owner has read and a device been told of what waits on him
    // besides a chat's own question (`waiting.rs`).
    super::waiting::ensure_schema(transaction)?;
    // Each item's way through a workflow (`workflows.rs`).
    super::workflows::ensure_schema(transaction)?;
    // Topic ledgers and watchers (`ledger.rs`).
    super::ledger::ensure_schema(transaction)?;

    one_row_per_external_chat(transaction)
}

/**
 * One row per chat another program is holding, enforced by the database.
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
 * again from the provider on the next open; what they hold of the reader's own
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
    // much of the chat each one actually read, so the row the reader has been
    // looking at is the one that stays.
    let mut statement = transaction.prepare(
        r#"SELECT brand, external_id, id,
                  (SELECT COUNT(*) FROM event WHERE event.session_id = session.id) AS depth
             FROM session
            WHERE external_id IS NOT NULL
              AND EXISTS (SELECT 1 FROM session AS peer
                           WHERE peer.brand = session.brand
                             AND peer.external_id = session.external_id
                             AND peer.id <> session.id)
            ORDER BY brand, external_id, depth DESC,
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
        // The reader's own work first, so nothing of theirs is deleted with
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
        ] {
            transaction.execute(
                &format!("DELETE FROM {table} WHERE session_id = ?1"),
                [id.as_str()],
            )?;
        }
        transaction.execute("DELETE FROM session WHERE id = ?1", [id.as_str()])?;
    }

    transaction.execute_batch(
        "CREATE UNIQUE INDEX session_by_external ON session(brand, external_id)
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
            | "held_message"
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
    fn tool_events_keep_no_base64_pictures_and_old_rows_are_cleaned() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        store
            .create_session(&session("chat", "claude", None, "2026-09-27T00:00:00Z"))
            .unwrap();
        let picture = "/9j/".to_string() + &"A".repeat(200_000);
        let data_url = format!("data:image/png;base64,{picture}");
        let completed = |seq: i64| -> Event {
            serde_json::from_value(json!({
                "type":"tool.completed", "sessionId":"chat", "seq":seq, "at":"now",
                "toolCallId":format!("call-{seq}"), "ok":true, "output":"read 1 page",
                "acp":{"rawOutput":[{"type":"image","source":{"type":"base64","data":picture}}],
                       "content":[{"content":{"type":"image","data":picture}}]}
            }))
            .unwrap()
        };
        let image: Event = serde_json::from_value(json!({
            "type":"image", "sessionId":"chat", "seq":2, "at":"now", "image":{"dataUrl":data_url}
        }))
        .unwrap();
        assert!(store.append_event(&completed(1)).unwrap());
        assert!(store.append_event(&image).unwrap());
        // As a build before this one stored it.
        store
            .connection
            .execute(
                "INSERT INTO event (session_id, seq, at, type, json) VALUES ('chat', 3, 'now', 'tool.completed', ?1)",
                [serde_json::to_string(&completed(3)).unwrap()],
            )
            .unwrap();
        let stored = |seq: i64| -> String {
            store
                .connection
                .query_row("SELECT json FROM event WHERE session_id='chat' AND seq=?1", [seq], |row| row.get(0))
                .unwrap()
        };

        let fresh: Value = serde_json::from_str(&stored(1)).unwrap();
        assert!(stored(1).len() < 1_000, "{} bytes stored", stored(1).len());
        assert_eq!(fresh["acp"]["rawOutput"][0]["source"]["data"], "[200004 bytes of base64 not stored]");
        assert_eq!(fresh["output"], "read 1 page");
        assert!(stored(2).len() > 200_000, "the picture itself is kept");
        assert!(stored(3).len() > 400_000);

        let mut rounds = 0;
        while scrub_stored_base64(&path, 1).unwrap().is_some() {
            rounds += 1;
            assert!(rounds < 20, "the pass never finishes");
        }
        assert!(stored(3).len() < 1_000, "{} bytes left", stored(3).len());
        assert!(stored(2).len() > 200_000);
        // Finished passes are remembered, so a restart reads nothing again.
        assert_eq!(scrub_stored_base64(&path, 1).unwrap(), None);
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
    /// reading would take the row out of the tray before the owner ever looked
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
    /// exactly alike, and nothing anywhere held the difference (bw-zvgc). The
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

    /// A chat that is gone has nothing left to say.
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

    fn session(id: &str, brand: &str, external_id: Option<&str>, at: &str) -> Session {
        Session {
            id: id.to_string(),
            brand: brand.to_string(),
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
        for (id, brand) in [("claude-auto", "claude"), ("codex-auto", "codex"), ("plain", "claude")] {
            store
                .create_session(&session(id, brand, None, "2026-09-11T00:00:00Z"))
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

    /// A name the owner typed is known to be theirs without reading the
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
        for (id, source) in [("renamed", "user"), ("titled", "agent")] {
            store
                .connection
                .execute(
                    "INSERT INTO event (session_id, seq, at, type, json) VALUES (?1, 1, '2026-09-11T00:00:00Z', 'session.pinned', ?2)",
                    params![id, pinned(id, source)],
                )
                .unwrap();
        }
        store
            .connection
            .execute_batch("ALTER TABLE session DROP COLUMN named_by_owner;")
            .unwrap();
        drop(store);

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
                brand: "claude".to_string(),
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
                "UPDATE session SET imported_recipe=?1 WHERE id='external'",
                [IMPORT_RECIPE - 1],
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
    fn import_generations_advance_only_the_provider_whose_normalizer_changed() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for row in [
            session("claude-chat", "claude", Some("c"), "now"),
            session("codex-chat", "codex", Some("x"), "now"),
        ] {
            store.create_session(&row).unwrap();
            store.mark_imported(&row.id).unwrap();
        }
        assert_eq!(
            store.imported_by("claude-chat").unwrap(),
            Some(CLAUDE_IMPORT_RECIPE)
        );
        assert_eq!(
            store.imported_by("codex-chat").unwrap(),
            Some(IMPORT_RECIPE)
        );
    }

    #[test]
    fn workbench_core_keeps_only_latest_durable_progress_per_operation() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for value in [
            json!({"type":"tool.progress","sessionId":"s","seq":1,"at":"now","toolCallId":"a","seconds":1,"summary":"one"}),
            json!({"type":"tool.progress","sessionId":"s","seq":2,"at":"now","toolCallId":"b","seconds":1,"summary":"other"}),
            json!({"type":"agent.progress","sessionId":"s","seq":3,"at":"now","agentId":"helper","seconds":1}),
            json!({"type":"thinking.progress","sessionId":"s","seq":4,"at":"now","tokens":10}),
            json!({"type":"tool.progress","sessionId":"s","seq":5,"at":"now","toolCallId":"a","seconds":2,"summary":"two"}),
            json!({"type":"agent.progress","sessionId":"s","seq":6,"at":"now","agentId":"helper","seconds":2}),
            json!({"type":"thinking.progress","sessionId":"s","seq":7,"at":"now","tokens":20}),
        ] {
            assert!(store
                .append_event(&serde_json::from_value(value).unwrap())
                .unwrap());
        }
        let events = store.events_since("s", 0).unwrap();
        assert_eq!(events.len(), 4);
        assert!(events
            .iter()
            .any(|event| event.kind == EventKind::ToolProgress
                && event.fields["toolCallId"] == "a"
                && event.fields["summary"] == "two"));
        assert!(events.iter().any(
            |event| event.kind == EventKind::ToolProgress && event.fields["toolCallId"] == "b"
        ));
        assert!(events
            .iter()
            .any(|event| event.kind == EventKind::AgentProgress && event.fields["seconds"] == 2));
        assert!(
            events
                .iter()
                .any(|event| event.kind == EventKind::ThinkingProgress
                    && event.fields["tokens"] == 20)
        );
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
        assert!(store.append_event(&menu).unwrap());
        drop(store);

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
        assert!(store.append_event(&rename).unwrap());
        store.update_session("chat", SessionPatch {
            title: Some(Some("Generated title".into())), ..SessionPatch::default()
        }, None).unwrap();
        drop(store);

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
     * one project on the owner's machine are held in aspen, in keystone, in
     * /tmp and in the home folder. Reading the folder off the row is what
     * corrects them, so the switch for the agents' own chats — which shows
     * every row for diagnosis — does not bring them back either (bw-t9no.2).
     */
    #[test]
    fn restore_sessions_drop_a_chat_filed_under_a_project_it_is_not_held_in() {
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
    /// project's, so a saved chat held there stays on its list (bw-ggbj.1).
    #[test]
    fn restore_sessions_keep_a_chat_held_in_a_worktree_outside_the_project_folder() {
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
     * before there was any such rule filled the list forever: Corsetta's held
     * 125 review and harness chats against 63 of his own (bw-p61.17).
     */
    #[test]
    fn restore_sessions_hide_a_saved_chat_an_agent_started() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for id in ["his-own", "the-agents-own", "not-yet-read"] {
            let mut row = session(id, "claude", None, "2026-08-20T00:00:00Z");
            row.origin = "terminal".into();
            store.create_session(&row).unwrap();
        }
        store.mark_begun_by("his-own", "person").unwrap();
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
                "his-own".to_string(),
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
    /// it, so the chat the person had just asked for was never seen again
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
            store.last_model_for_brand("local").unwrap().as_deref(),
            Some("ollama::qwen")
        );
        assert_eq!(store.last_model_for_brand("goose").unwrap(), None);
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
                brand: "claude".to_string(),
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
                brand: "codex".to_string(),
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
                    brand: "claude".to_string(),
                    usd: 0.25,
                    tokens: 0,
                },
                Spend {
                    day: "2026-08-20".to_string(),
                    project_id: "project-1".to_string(),
                    brand: "codex".to_string(),
                    usd: 0.0,
                    tokens: 30,
                },
            ]
        );

        store.retract_message("chat-1", "answer-1").unwrap();
        assert!(store.search("kept", 100).unwrap().is_empty());
    }

    #[test]
    fn legacy_event_json_gets_its_durable_sql_sequence_back() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        store.connection().execute(
            "INSERT INTO event (session_id, seq, at, type, json) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                "legacy-chat",
                41_i64,
                "2026-08-20T00:00:00.000Z",
                "notice",
                r#"{"type":"notice","sessionId":"legacy-chat","at":"2026-08-20T00:00:00.000Z","text":"kept"}"#,
            ],
        ).unwrap();

        let events = store.events_since("legacy-chat", 0).unwrap();
        assert_eq!(events[0].fields["seq"], 41);
        assert_eq!(fold_all(&events).view["lastSeq"], 41);
    }

    #[test]
    fn legacy_report_event_does_not_abort_replay() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        store.connection().execute(
            "INSERT INTO event (session_id, seq, at, type, json) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                "legacy-chat",
                42_i64,
                "2026-08-20T00:00:00.000Z",
                "report.available",
                r#"{"type":"report.available","sessionId":"legacy-chat","project":"keystone","slug":"review"}"#,
            ],
        ).unwrap();

        let events = store.events_since("legacy-chat", 0).unwrap();
        assert_eq!(
            events[0].kind,
            crate::workbench::protocol::EventKind::ReportAvailable
        );
        assert_eq!(fold_all(&events).view["lastSeq"], 42);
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
        store.ensure_transcript_projection("session-1").unwrap();

        let newest = store.transcript_items("session-1", None, 3).unwrap();
        // The watermark is the newest event stored, whether or not it drew a
        // row: the two the queue writes draw none (bw-r54j.1).
        assert_eq!(newest.newest_seq, 39);
        assert!(
            newest.items.len() <= 6,
            "one primary page plus one helper tail"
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
        store.ensure_transcript_projection("chat").unwrap();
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

    #[test]
    fn workbench_core_cold_history_pages_without_materialising_every_item() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for seq in 1..=50 {
            let event: Event = serde_json::from_value(json!({
                "type":"notice","sessionId":"cold","seq":seq,"at":"now","text":format!("row {seq}")
            }))
            .unwrap();
            assert!(store.append_event(&event).unwrap());
        }
        // A chat from before items were kept as they are written has none.
        store
            .connection()
            .execute_batch(
                "DELETE FROM transcript_item WHERE session_id='cold';
                 DELETE FROM transcript_projection WHERE session_id='cold';",
            )
            .unwrap();

        let newest = store.transcript_items("cold", None, 40).unwrap();
        assert_eq!(newest.items.len(), 40);
        assert_eq!(newest.items[0]["text"], "row 11");
        assert!(newest.cursor.is_some_and(|cursor| cursor < 0));
        assert!(newest.has_older);
        assert_eq!(
            store
                .connection()
                .query_row(
                    "SELECT COUNT(*) FROM transcript_item WHERE session_id='cold'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap(),
            0
        );

        let older = store.transcript_items("cold", newest.cursor, 40).unwrap();
        assert_eq!(older.items.len(), 10);
        assert_eq!(older.items[0]["text"], "row 1");
        assert!(!older.has_older);
    }

    /// Opening a chat reads the events of the rows it shows and no others.
    ///
    /// The first page picked its events by the ids inside each event's JSON,
    /// so it read every tool result, progress report and picture the chat had
    /// ever stored: a gigabyte on the owner's busiest chat, on the one thread
    /// every send and stop waits behind. An old call's result is stored here
    /// as text that is not JSON at all, so a page that so much as looks inside
    /// it fails. A chat stored before the id rows existed gets them filled
    /// the first time, and the page and the pruning of progress come out the
    /// same (bw-0xeav.1).
    /// A helper's call files its events under the call as their parent, so a
    /// page tells the chat's own rows from the helper's without reading any
    /// event's JSON. A chat an older build filed has no such ids: its old mark
    /// is dropped when the store opens, and the chat is filled once more
    /// (bw-xeeqg.2).
    #[test]
    fn a_helpers_rows_are_told_apart_by_their_parent_id() {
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

        let parents = |store: &Store| -> Vec<(String, i64)> {
            store
                .connection()
                .prepare("SELECT ref, seq FROM event_ref WHERE ref LIKE 'p:%' ORDER BY seq")
                .unwrap()
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        assert_eq!(
            parents(&store),
            vec![("p:task".to_string(), 2), ("p:task".to_string(), 3)],
            "the helper's call and message are filed under the call that owns them"
        );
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

        // The same chat as an older build left it: filled, but with no
        // parent ids, under the older mark.
        store
            .connection()
            .execute_batch(
                "DELETE FROM event_ref WHERE ref LIKE 'p:%';
                 DELETE FROM event_ref_filled;
                 CREATE TABLE event_ref_ready (session_id TEXT PRIMARY KEY);
                 INSERT INTO event_ref_ready VALUES ('chat');",
            )
            .unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert!(
            !store
                .connection()
                .prepare("SELECT 1 FROM sqlite_master WHERE name='event_ref_ready'")
                .unwrap()
                .exists([])
                .unwrap(),
            "the older mark is gone, so the chat is filled again"
        );
        assert_eq!(store.transcript_items("chat", None, 20).unwrap().items, page.items);
        assert_eq!(parents(&store).len(), 0, "opening the chat does not fill it");
        assert_eq!(store.backfill_event_refs(10).unwrap(), 1);
        assert_eq!(parents(&store).len(), 2, "filling again adds the parent ids");
        assert_eq!(store.transcript_items("chat", None, 20).unwrap().items, page.items);
    }

    #[test]
    fn opening_a_chat_reads_only_the_events_of_the_rows_it_shows() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let append = |value: serde_json::Value| {
            assert!(store
                .append_event(&serde_json::from_value(value).unwrap())
                .unwrap());
        };
        append(json!({"type":"tool.started","sessionId":"chat","seq":1,"at":"now","toolCallId":"old","name":"Read"}));
        append(json!({"type":"tool.completed","sessionId":"chat","seq":2,"at":"now","toolCallId":"old","status":"completed"}));
        for seq in 3..=42 {
            append(json!({"type":"notice","sessionId":"chat","seq":seq,"at":"now","text":format!("row {seq}")}));
        }
        append(json!({"type":"message.started","sessionId":"chat","seq":43,"at":"now","messageId":"m","role":"assistant"}));
        append(json!({"type":"text.delta","sessionId":"chat","seq":44,"at":"now","messageId":"m","text":"hello"}));
        append(json!({"type":"tool.started","sessionId":"chat","seq":45,"at":"now","toolCallId":"new","name":"Bash"}));
        append(json!({"type":"tool.progress","sessionId":"chat","seq":46,"at":"now","toolCallId":"new","output":"one"}));
        append(json!({"type":"tool.progress","sessionId":"chat","seq":47,"at":"now","toolCallId":"new","output":"two"}));

        // Only the newest progress report of a call is kept.
        let progress = |store: &Store| -> Vec<i64> {
            let mut statement = store
                .connection()
                .prepare("SELECT seq FROM event WHERE session_id='chat' AND type='tool.progress' ORDER BY seq")
                .unwrap();
            statement
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        assert_eq!(progress(&store), vec![47]);
        let page = store.transcript_items("chat", None, 20).unwrap();

        // The same chat as an older build stored it: no id rows yet.
        store
            .connection()
            .execute_batch("DELETE FROM event_ref; DELETE FROM event_ref_filled;")
            .unwrap();
        assert_eq!(store.transcript_items("chat", None, 20).unwrap().items, page.items);
        // Reading the page filled nothing; the background fill does, and
        // pruning by id resumes.
        assert_eq!(store.backfill_event_refs(10).unwrap(), 1);
        assert_eq!(store.transcript_items("chat", None, 20).unwrap().items, page.items);
        append(json!({"type":"tool.progress","sessionId":"chat","seq":48,"at":"now","toolCallId":"new","output":"three"}));
        assert_eq!(progress(&store), vec![48]);

        // The old call's result, far above the page, cannot be read at all.
        store
            .connection()
            .execute("UPDATE event SET json='not json' WHERE session_id='chat' AND seq=2", [])
            .unwrap();
        let page = store.transcript_items("chat", None, 20).unwrap();
        let tools: Vec<&str> = page
            .items
            .iter()
            .filter(|item| item["kind"] == "tool")
            .filter_map(|item| item["id"].as_str())
            .collect();
        assert_eq!(tools, vec!["new"]);
        assert!(page.items.iter().any(|item| item["kind"] == "message"));
        append(json!({"type":"tool.progress","sessionId":"chat","seq":49,"at":"now","toolCallId":"new","output":"four"}));
        assert_eq!(progress(&store), vec![49]);
    }

    /// A reader answers a page asked for with a cursor an older build gave.
    ///
    /// That page catches up the chat's stored projection first, which writes;
    /// readers refuse writes, so it would fail with a read-only error where
    /// the writer used to serve it (bw-0xeav.3).
    #[test]
    fn a_reader_serves_an_older_builds_cursor_whose_projection_is_behind() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        let notice = |seq: i64| -> Event {
            serde_json::from_value(json!({
                "type":"notice","sessionId":"chat","seq":seq,"at":"now","text":format!("row {seq}")
            }))
            .unwrap()
        };
        for seq in 1..=3 {
            assert!(store.append_event(&notice(seq)).unwrap());
        }
        store.ensure_transcript_projection("chat").unwrap();
        assert!(store.append_event(&notice(4)).unwrap());

        let reader = Store::open_reader(&path).unwrap();
        let page = reader.transcript_items("chat", Some(i64::MAX), 40).unwrap();
        assert_eq!(page.items.len(), 4);
        assert_eq!(page.newest_seq, 4);
        // And it is still a reader afterwards.
        assert!(reader
            .connection()
            .execute("DELETE FROM event WHERE session_id='chat'", [])
            .is_err());
    }

    /// Reopening a chat still shows the picture an agent read.
    ///
    /// The manager's report: "images dont show when we reload a chat (the
    /// images that usually show when agent reads an image)". The read goes
    /// through the stored rows, not through the browser's own fold, and the
    /// picture rides an event that names the CALL rather than a message. This
    /// is the whole road -- record the events, then read the page back the way
    /// a reopened chat does (bw-343e.1).
    #[test]
    fn a_picture_an_agent_read_is_still_there_when_the_chat_is_reopened() {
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
        let picture = json!({
            "mime":"image/png",
            "dataUrl":"data:image/png;base64,iVBORw0KGgo=",
            "alt":"Tool image"
        });
        append(json!({"type":"tool.started","toolCallId":"read","name":"Read","title":"Read shot.png"}));
        append(json!({"type":"image","messageId":null,"toolCallId":"read","image":picture}));
        append(json!({"type":"tool.completed","toolCallId":"read","ok":true}));

        let page = store.transcript_items("looked", None, 40).unwrap();
        let call = page
            .items
            .iter()
            .find(|item| item["kind"] == "tool" && item["id"] == "read")
            .expect("the call is on the page");
        assert_eq!(
            call["images"],
            json!([picture]),
            "the picture is read back onto the call that answered with it: {call:?}"
        );

        // The other road into the same chat: the folded rows the store keeps as
        // a cache. Paging back through an open chat is served from there, and
        // it dropped the picture for its own separate reason.
        store.ensure_transcript_projection("looked").unwrap();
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
            json!([picture]),
            "the folded row keeps the picture too: {folded:?}"
        );
    }

    /// Rows an older fold left are rebuilt rather than caught up.
    ///
    /// The manager's chats were all folded by the build that dropped the
    /// picture, and their rows are what a reopened chat is drawn from. Nothing
    /// new arrives in a finished chat, so a cache that is merely brought up to
    /// date stays wrong forever; the fold's own version is what tells this
    /// build not to trust them (bw-343e.1).
    #[test]
    fn rows_left_by_an_older_fold_are_built_again_rather_than_trusted() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        let event: Event = serde_json::from_value(json!({
            "type":"tool.started","sessionId":"aged","seq":1,"at":"now",
            "toolCallId":"read","name":"Read","title":"Read shot.png"
        }))
        .unwrap();
        assert!(store.append_event(&event).unwrap());
        store.ensure_transcript_projection("aged").unwrap();

        // What the older build left: rows it folded, marked with its own fold.
        store
            .connection
            .execute(
                "UPDATE transcript_projection SET fold_version=0 WHERE session_id='aged'",
                [],
            )
            .unwrap();
        store
            .connection
            .execute(
                r#"UPDATE transcript_item SET json='{"kind":"tool","id":"read","stale":true}'
                     WHERE session_id='aged'"#,
                [],
            )
            .unwrap();

        store.ensure_transcript_projection("aged").unwrap();
        let json: String = store
            .connection
            .query_row(
                "SELECT json FROM transcript_item WHERE session_id='aged'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let row: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(row["stale"], Value::Null, "the older row was not kept: {row}");
        assert_eq!(row["title"], "Read shot.png", "it was folded again: {row}");
        let fold: i64 = store
            .connection
            .query_row(
                "SELECT fold_version FROM transcript_projection WHERE session_id='aged'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            fold, TRANSCRIPT_FOLD_VERSION,
            "the rebuild is paid for once, not on every open"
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
                append(json!({"type":"agent.started","agentId":format!("helper-{turn}"),"toolCallId":call}));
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
    fn helper_history_cannot_consume_the_parent_transcript_page() {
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
        assert_eq!(child.len(), 40, "the helper panel tail stays bounded too");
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
    fn helper_history_pages_on_its_own_cursor() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let mut seq = 0;
        let mut append = |body: Value| {
            seq += 1;
            let mut object = body.as_object().unwrap().clone();
            object.insert("sessionId".into(), json!("helper-pages"));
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
            .agent_transcript_items("helper-pages", "spawn", None, 40)
            .unwrap();
        assert_eq!(newest.items.len(), 40);
        assert_eq!(newest.items.first().unwrap()["text"], "child 45");
        assert_eq!(newest.items.last().unwrap()["text"], "child 84");
        assert!(newest.has_older);

        let middle = store
            .agent_transcript_items("helper-pages", "spawn", newest.cursor, 40)
            .unwrap();
        assert_eq!(middle.items.len(), 40);
        assert_eq!(middle.items.first().unwrap()["text"], "child 5");
        assert_eq!(middle.items.last().unwrap()["text"], "child 44");
        assert!(middle.has_older);

        let oldest = store
            .agent_transcript_items("helper-pages", "spawn", middle.cursor, 40)
            .unwrap();
        assert_eq!(oldest.items.len(), 5);
        assert_eq!(oldest.items.first().unwrap()["text"], "child 0");
        assert_eq!(oldest.items.last().unwrap()["text"], "child 4");
        assert!(!oldest.has_older);
    }

    #[test]
    fn cold_helper_tail_keeps_an_items_complete_early_events() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let mut seq = 0;
        let mut append = |body: Value| {
            seq += 1;
            let mut object = body.as_object().unwrap().clone();
            object.insert("sessionId".into(), json!("complete-helper"));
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

        let newest = store.transcript_items("complete-helper", None, 40).unwrap();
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
        // A helper's words are not the chat's turn.
        append(sign_in("active"));
        append(json!({"type":"message.started","messageId":"helper","role":"assistant","parentToolCallId":"t"}));
        assert_eq!(store.current_notices("chat").unwrap().len(), 1);
    }

    /// A chat counts as held by its usage limit while its newest limit notice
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
            append(json!({"type":"agent.started","agentId":format!("a{id}"),"kind":"helper","what":"Inspect"}));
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
        append(json!({"type":"agent.started","agentId":"new","kind":"helper","what":"New"}));
        append(json!({"type":"agent.finished","agentId":"new","state":"failed","result":"Failure report"}));
        let next = store.finished_agents("chat", Some(cursor), 40).unwrap();
        assert_eq!(next["agents"].as_array().unwrap().len(), 3);
        assert_eq!(next["agents"][0]["id"], "a40");
        assert_eq!(next["agents"][2]["result"], "Failure report");
        assert_eq!(next["hasMore"], false);
        assert!(next["cursor"].is_null());
        append(json!({"type":"transcript.reset"}));
        append(json!({"type":"agent.started","agentId":"a0","kind":"helper","what":"New generation"}));
        let (active, finished) = store.snapshot_agents("chat").unwrap();
        assert_eq!(finished, 0);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0]["what"], "New generation");
        assert!(active[0]["result"].is_null());
        assert!(store.finished_agents("chat", Some(cursor), 40).unwrap()["agents"].as_array().unwrap().is_empty());
    }

    #[test]
    fn helpers_are_folded_again_only_when_their_rows_change() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let append = |store: &Store, value: Value| {
            assert!(store
                .append_event(&serde_json::from_value(value).unwrap())
                .unwrap());
        };
        append(&store, json!({"type":"agent.started","sessionId":"chat","seq":1,"at":"2026-09-23T00:00:00Z","agentId":"a","toolCallId":"t","kind":"helper","what":"Inspect","agentType":null,"model":null}));
        assert_eq!(store.projected_agents("chat").unwrap()[0]["state"], "running");

        // Rows that are not the helpers' own leave the fold standing: the
        // sweep's question is answered without reading a helper row again.
        store
            .connection()
            .execute("UPDATE event SET json=json_set(json,'$.what','Changed underneath') WHERE seq=1", [])
            .unwrap();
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

    #[test]
    fn workbench_core_first_paint_never_catches_up_a_stale_projection() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        for seq in 1..=60 {
            let event: Event = serde_json::from_value(json!({
                "type":"notice","sessionId":"stale","seq":seq,"at":"now",
                "text":format!("row {seq}")
            }))
            .unwrap();
            assert!(store.append_event(&event).unwrap());
        }
        // Items an older build left a full history behind.
        store
            .connection()
            .execute_batch(
                "DELETE FROM transcript_item WHERE session_id='stale';
                 UPDATE transcript_projection SET projected_seq=1, reset_seq=0 WHERE session_id='stale';",
            )
            .unwrap();
        for value in [
            json!({"type":"agent.started","sessionId":"stale","seq":61,"at":"2026-08-31T00:00:00Z","agentId":"a","toolCallId":"t","kind":"helper","what":"Inspect","agentType":null,"model":null}),
            json!({"type":"agent.progress","sessionId":"stale","seq":62,"at":"now","agentId":"a","seconds":1,"tokens":2,"calls":3}),
            json!({"type":"agent.progress","sessionId":"stale","seq":63,"at":"now","agentId":"a","seconds":4,"tokens":5,"calls":6}),
        ] {
            assert!(store
                .append_event(&serde_json::from_value(value).unwrap())
                .unwrap());
        }

        let page = store.transcript_items("stale", None, 40).unwrap();
        assert_eq!(page.items.len(), 40);
        assert_eq!(page.items[0]["text"], "row 21");
        assert!(page.cursor.is_some_and(|cursor| cursor < 0));
        let agents = store.projected_agents("stale").unwrap();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0]["seconds"], 4);
        assert_eq!(
            store
                .connection()
                .query_row(
                    "SELECT projected_seq FROM transcript_projection WHERE session_id='stale'",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap(),
            1,
            "opening a chat caught up its stale full-history cache"
        );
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

    fn snapshot(connection: &Connection) -> Vec<(String, i64, String)> {
        [
            ("session", "SELECT title FROM session WHERE id = 'old-chat'"),
            (
                "event",
                "SELECT json FROM event WHERE session_id = 'old-chat'",
            ),
            (
                "message",
                "SELECT text FROM message WHERE session_id = 'old-chat'",
            ),
            (
                "bead_link",
                "SELECT bead_id FROM bead_link WHERE session_id = 'old-chat'",
            ),
            (
                "transcript_item",
                "SELECT json FROM transcript_item WHERE session_id = 'old-chat'",
            ),
            (
                "transcript_projection",
                "SELECT projected_seq FROM transcript_projection WHERE session_id = 'old-chat'",
            ),
            (
                "transcript_agent",
                "SELECT json FROM transcript_agent WHERE session_id = 'old-chat'",
            ),
        ]
        .into_iter()
        .map(|(table, sql)| {
            let value = if table == "transcript_projection" {
                connection
                    .query_row(sql, [], |row| row.get::<_, i64>(0))
                    .unwrap()
                    .to_string()
            } else {
                text(connection, sql)
            };
            (table.to_string(), count(connection, table), value)
        })
        .collect()
    }

    #[test]
    fn workbench_database_contract_preserves_a_copied_old_database_twice() {
        let source = tempfile::tempdir().unwrap();
        let source_path = source.path().join("old-workbench.db");
        let fixture = Connection::open(&source_path).unwrap();
        fixture
            .execute_batch(include_str!("../../tests/fixtures/workbench-legacy.sql"))
            .unwrap();
        let before = snapshot(&fixture);
        drop(fixture);

        let destination = tempfile::tempdir().unwrap();
        let copied = destination.path().join("workbench.db");
        std::fs::copy(&source_path, &copied).unwrap();

        {
            let store = Store::open(&copied).unwrap();
            assert_eq!(snapshot(store.connection()), before);
            let session_columns = columns_for_test(store.connection(), "session");
            assert!(session_columns.contains(&"collaboration_mode".to_string()));
            let event_columns = columns_for_test(store.connection(), "event");
            for expected in ["provider", "provider_thread_id", "provider_event_id"] {
                assert!(event_columns.contains(&expected.to_string()));
            }
        }
        {
            let reopened = Store::open(&copied).unwrap();
            assert_eq!(snapshot(reopened.connection()), before);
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
            "event",
            "bead_link",
            "message",
            "turn",
            "summary_run",
            "transcript_item",
            "transcript_projection",
            "transcript_agent",
            "session_notice",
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
    }

    /**
     * Four rows for one terminal chat, collapsed onto the one that read most
     * of it — and made impossible afterwards (bw-t26l.20).
     *
     * The duplicates are written the way the race wrote them, with the index
     * out of the way, because that is the state every install that ran the old
     * code is in. What is asserted is what the reader loses and keeps: one row
     * in the sidebar, the fullest transcript of the four, and their own card
     * link and billed turn carried over from a row that is gone.
     */
    #[test]
    fn workbench_store_keeps_one_row_per_chat_another_program_holds() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        store.connection().execute_batch(
            r#"DROP INDEX session_by_external;
               INSERT INTO session (id,brand,external_id,project_id,project_path,cwd,
                                    permission_mode,title,state,origin,created_at,last_active_at)
                 VALUES ('thin','claude','term-1','p','/p','/p','default','App performance issues',
                         'dormant','terminal','2026-09-03T11:03:05.801Z','2026-09-03T11:03:05.801Z'),
                        ('empty','claude','term-1','p','/p','/p','default','App performance issues',
                         'dormant','terminal','2026-09-03T11:03:05.801Z','2026-09-03T11:03:05.801Z'),
                        ('full','claude','term-1','p','/p','/p','default','App performance issues',
                         'dormant','terminal','2026-09-03T11:03:05.801Z','2026-09-03T11:03:05.801Z'),
                        ('alone','codex','term-2','p','/p','/p','on-request','Something else',
                         'dormant','terminal','2026-09-03T11:03:05.801Z','2026-09-03T11:03:05.801Z');
               INSERT INTO event (session_id,seq,at,type,json)
                 VALUES ('thin',1,'2026-09-03T11:03:06.000Z','message.started','{}'),
                        ('full',1,'2026-09-03T11:03:06.000Z','message.started','{}'),
                        ('full',2,'2026-09-03T11:03:07.000Z','message.started','{}'),
                        ('alone',1,'2026-09-03T11:03:06.000Z','message.started','{}');
               INSERT INTO bead_link (session_id,bead_id,via,first_seen_at)
                 VALUES ('thin','bw-1','said','2026-09-03T11:03:06.000Z');
               INSERT INTO turn (session_id,project_id,brand,day,at,usd,input,output,total)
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
    /// whole message history each time; on the owner's heaviest chat that was
    /// fifteen seconds with the single database thread held shut (bw-oion.1).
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
            // What the person said is not a turn of the agent's.
            message(5, "message.started", "m3", "user"),
            message(6, "message.completed", "m3", "user"),
            // A completion whose start never arrived is not counted either.
            message(7, "message.completed", "m4", "assistant"),
        ] {
            assert!(store.append_event(&event).unwrap());
        }

        assert_eq!(store.token_stats("chat").unwrap().turns, 2);

        // And it is found through the type index rather than by rereading the
        // chat once per completion.
        let plan: Vec<String> = store
            .connection
            .prepare(
                "EXPLAIN QUERY PLAN SELECT COUNT(*) FROM event c WHERE c.session_id=?1 \
                 AND c.type='message.completed' AND json_extract(c.json,'$.messageId') IN ( \
                   SELECT json_extract(json,'$.messageId') FROM event WHERE session_id=?1 \
                     AND type='message.started' AND json_extract(json,'$.role')='assistant')",
            )
            .unwrap()
            .query_map(["chat"], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(
            plan.iter().all(|step| !step.contains("CORRELATED")),
            "the started messages are read once, not once per completion: {plan:?}"
        );
        assert!(
            plan.iter().any(|step| step.contains("event_by_type")),
            "both halves are found through the type index: {plan:?}"
        );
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

        let plan: Vec<String> = store
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {VIEW_EVENTS_SQL}"))
            .unwrap()
            .query_map(["chat"], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(
            plan.iter()
                .filter(|step| step.contains("SEARCH event ") && !step.contains("event_by_type"))
                .all(|step| step.contains("seq=?")),
            "the chat's rows are fetched by seq, not visited one by one: {plan:?}"
        );
    }

    /// Which helpers a chat ran, and which are still open, is read off the
    /// type index before a chat's first page is sent. Walking the chat to test
    /// each row's type took 5 to 40 s on long chats from a cold disk.
    #[test]
    fn workbench_core_a_chats_helpers_are_read_from_their_own_rows() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let plan: Vec<String> = store
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {AGENT_STATES_SQL}"))
            .unwrap()
            .query_map(["chat"], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(
            plan.iter()
                .filter(|step| step.contains("event"))
                .all(|step| step.contains("event_by_type") || !step.contains("SEARCH event ")),
            "the helpers' rows come off the type index: {plan:?}"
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
        drop(Store::open(&path).unwrap());
        // A database made before the drop still has the copy; opening it drops it.
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE INDEX event_by_session ON event(session_id, seq);")
            .unwrap();
        let store = Store::open(&path).unwrap();
        let reader = Store::open_reader(&path).unwrap();
        let copies: i64 = store
            .connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name='event_by_session'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(copies, 0);
        let plan: String = store
            .connection
            .prepare("EXPLAIN QUERY PLAN SELECT json FROM event WHERE session_id=?1 ORDER BY seq DESC LIMIT 5")
            .unwrap()
            .query_map(["chat"], |row| row.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(plan.contains("USING PRIMARY KEY") || plan.contains("sqlite_autoindex_event_1"), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
        for connection in [&store.connection, &reader.connection] {
            let pages: i64 = connection.query_row("PRAGMA cache_size", [], |row| row.get(0)).unwrap();
            assert_eq!(pages, -65536);
        }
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
            event(5, "tool.completed", json!({"toolCallId": "t1", "output": written})),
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
            vec![("t1".to_string(), written.to_string())]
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
        assert_eq!(store.ensure_transcript_projection("chat").unwrap(), 9);

        for (name, sql, arguments) in [
            ("background outputs", BACKGROUND_OUTPUTS_SQL, 2),
            ("unfinished tools", UNFINISHED_TOOLS_SQL, 1),
            ("tool details", TOOL_DETAILS_SQL, 2),
            ("projection head", PROJECTION_HEAD_SQL, 1),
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
    /// kept (166,534 rows and 620 MB every five seconds on the owner's 6.1 GB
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
            for (seq, state) in [(1, "dormant"), (2, "streaming")] {
                let event: Event = serde_json::from_value(json!({
                    "type":"session.state", "sessionId":"working", "seq":seq,
                    "at":"2026-08-20T00:00:01Z", "state":state, "label":""
                }))
                .unwrap();
                assert!(store.append_event(&event).unwrap());
            }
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

    /// Every chat an older build stored without id rows is filled by the
    /// background job, a few chats at a time, and ends with exactly the rows
    /// the per-chat fill gives it. Until now only opening a chat filled it,
    /// which on a 2 GB chat made the first open take 15 seconds.
    #[test]
    fn a_background_job_fills_the_id_rows_of_every_chat_an_older_build_left() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let chats = ["one", "two", "three", "four", "five"];
        for (index, chat) in chats.iter().enumerate() {
            store
                .create_session(&session(chat, "claude", None, "2026-11-18T00:00:00Z"))
                .unwrap();
            let mut seq = 0;
            let mut append = |body: Value| {
                seq += 1;
                let mut object = body.as_object().unwrap().clone();
                object.insert("sessionId".into(), json!(chat));
                object.insert("seq".into(), json!(seq));
                object.insert("at".into(), json!("now"));
                assert!(store
                    .append_event(&serde_json::from_value(Value::Object(object)).unwrap())
                    .unwrap());
            };
            for turn in 0..=index {
                let message = format!("m-{turn}");
                let call = format!("t-{turn}");
                append(json!({"type":"message.started","messageId":message,"role":"assistant"}));
                append(json!({"type":"text.delta","messageId":message,"text":"hi"}));
                append(json!({"type":"message.completed","messageId":message}));
                append(json!({"type":"tool.started","toolCallId":call,"name":"Agent"}));
                append(json!({"type":"agent.started","agentId":format!("a-{turn}"),"toolCallId":call}));
                append(json!({"type":"message.started","messageId":format!("c-{turn}"),"role":"assistant","parentToolCallId":call}));
                append(json!({"type":"tool.completed","toolCallId":call,"output":"done"}));
            }
        }
        let rows = |store: &Store| -> Vec<(String, String, i64, String)> {
            store
                .connection()
                .prepare("SELECT session_id, ref, seq, type FROM event_ref ORDER BY 1,2,3")
                .unwrap()
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let filled = |store: &Store| -> i64 {
            store
                .connection()
                .query_row(
                    "SELECT COUNT(*) FROM (SELECT DISTINCT session_id FROM event) e
                       JOIN event_ref_filled f ON f.session_id = e.session_id",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        };
        // What the per-chat fill gives every chat.
        store.connection().execute_batch("DELETE FROM event_ref; DELETE FROM event_ref_filled;").unwrap();
        for chat in chats {
            store.ensure_event_refs(chat).unwrap();
        }
        let expected = rows(&store);
        assert!(!expected.is_empty());
        assert_eq!(filled(&store), chats.len() as i64);

        // As an older build left them.
        store.connection().execute_batch("DELETE FROM event_ref; DELETE FROM event_ref_filled;").unwrap();
        let first = store.backfill_event_refs(1).unwrap();
        assert_eq!(first, 1, "one batch of one chat filled {first} chats");
        assert_eq!(filled(&store), 1, "one batch of one chat left another count filled");
        let mut batches = 1;
        while store.backfill_event_refs(2).unwrap() > 0 {
            batches += 1;
            assert!(batches <= chats.len(), "the background fill never finished");
        }
        assert_eq!(filled(&store), chats.len() as i64, "a chat was left unfilled");
        assert_eq!(rows(&store), expected, "the background fill made other id rows");
        assert_eq!(store.backfill_event_refs(10).unwrap(), 0, "nothing was left to fill");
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

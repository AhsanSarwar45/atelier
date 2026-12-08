//! Watchers (docs/designs/ledgers-and-watchers.md): side agents that read a
//! chat's new activity and keep its ledger, or warn it and its orchestrator
//! when it repeats settled work or drifts from what it was asked to do.
//!
//! One engine per app follows every chat's events. It keeps a short record
//! of each chat's recent words and tool calls and, for each watcher, how
//! much of it the watcher has read. A watcher runs at a turn's end, when a
//! compaction starts, every `intervalSeconds` and after `toolCalls` tool
//! calls, but only when the chat said something since its last run, and no
//! sooner than `cooldownSeconds` after its last run on that chat. A turn that
//! answers a watcher's own message does not run it again. Run now runs it
//! regardless. The engine also tells a chat its ledger again
//! when a compaction ends, and marks work a stopped chat left in progress
//! as abandoned.
//!
//! Each watcher runs in a side chat of its own, started on the watched chat's
//! account, model and effort unless the user picked others (`runsOn`). A
//! run is a turn of that chat: the check goes in as its prompt and its reply
//! is read back. The chat can be opened and stopped like any other, is never
//! a worker, and is never watched itself.
//!
//! Where a note goes (docs/designs/watchers-and-topics.md §5). An urgent
//! concern interrupts the chat's turn. Every other note is sent as a
//! message, which a chat in a turn reads after its current tool call: a
//! worker's goes to its orchestrator, which decides what the worker should
//! hear, and every other chat's goes to the chat itself. When a worker stops, the
//! engine holds its report at a report gate until the guards checking that
//! stop answer, at most `reportWaitSeconds`, and the report carries their
//! notes. A worker that ends waiting on its own run with nothing new in the
//! ledger sends no report.

use super::ledger::{block, presented, read, reply_json, sections, tell_ledger, write};
use super::tell::{from, tell_chat, When};
use super::{ApiError, WorkbenchState};
use crate::workbench::ledger::{self, now};
use crate::workbench::protocol::{Command, CommandKind, EventKind};
use crate::workbench::status::{continues, is_mid_turn};
use crate::workbench::store::Session;
use axum::{extract::State, Json};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

// --- Presets -----------------------------------------------------------------------

const SCRIBE: &str = "You are the scribe of the topic ledger of a chat and its workers. Read each chat's new activity and record each thing it tried, measured, decided, researched or ruled out that the ledger does not already hold, as entries with every field their type requires. Give each entry the chat it came from, by the name shown, and one of that chat's topics. Copy facts the chat stated; never invent a number, a source or an explanation. A tried entry the chat discarded keeps the technical explanation the chat gave for why the outcome differed from what it expected; when it gave none, leave explanation empty. Work the chat is still doing is an in-progress entry. When the activity shows that an entry already in the ledger rests on wrong evidence, such as numbers from the wrong build, list it under doubts with the reason. Do not warn.";
const REDUNDANCY: &str = "You are the redundancy guard. Warn when the chat's new activity repeats an approach the ledger already holds as tried, ruled out or decided, or redoes a measurement or research the ledger already has. Cite the entry by its number and say in one or two sentences what it found. Retrying an unexplained attempt to find out why it failed is not a repeat. Do not record entries.";
const DRIFT: &str = "You are the drift guard. Warn when the chat's new activity works against what it was asked to do: work outside the request, against a limit it was given, or on something it was told to leave alone. Quote the words of the request it conflicts with exactly in `asked`. A later request replaces an earlier one it contradicts. Do not record entries, and say nothing when the work fits what was asked.";

const PERFORMANCE: &str = "You are the performance guard. Read the chat's new activity for what its work costs: a frame time, a pass or system's milliseconds, memory, load time, a request's latency, a build's length. Judge each number against what the work is part of, as an experienced engineer would at a glance: the frame or request budget it shares, and how much of that a part of this size should take. Grass, one effect among many in a scene, taking 50 ms of a 16.6 ms frame is far over; it should cost a few milliseconds at most. Raise a concern when a number is out of proportion to its share, when it got worse and the chat did not remark on it, or when the chat calls a cost fine that is not. Quote the number or words in `quote` exactly as they appear, and say what a reasonable cost would be and why. When the chat has not measured work whose cost matters, ask it to. Say nothing when the costs are reasonable or the chat already knows and is dealing with them. Do not record entries.";

const VERIFICATION: &str = "You are the verification guard. Raise a concern when the chat states a result its evidence does not support: a measurement or test taken from a build that does not hold the change (a patch that did not apply, the wrong folder, a stale binary), a comparison against the wrong baseline, old or more flattering numbers quoted as current, a method that picks which runs count after seeing them, or a report that says something the code or output it shows does not. Quote the chat's words or output in `quote` exactly, and say in one or two sentences what is wrong and what would settle it. Mark a concern `urgent` only when work now under way will be wasted unless the chat stops, such as a long run on a broken build; the rest reach the chat after its current tool call. Speak only about this chat's own work. Say nothing about a point the ledger already settles or one a guard already raised, and nothing when the evidence holds. Do not record entries.";

/// What a watcher may send back. A preset's `returns` lists the kinds its
/// job covers; one that does not say returns every kind.
pub(super) const KINDS: [&str; 5] = ["entries", "warnings", "drift", "concerns", "asks"];

/// The shortest time between two runs of a watcher on one chat, for a
/// preset that does not say.
pub(super) const COOLDOWN: u64 = 180;

/// The reply shape a watcher is asked for, containing only the kinds it returns.
fn reply_shape(returns: &[String]) -> String {
    let field = |kind: &str| match kind {
        "entries" => r#""entries": [ENTRY]"#,
        "warnings" => r#""warnings": [{"entry": N, "topic": "slug", "text": "..."}]"#,
        "drift" => r#""drift": [{"asked": "the words of the request", "text": "..."}]"#,
        "concerns" => r#""concerns": [{"quote": "the chat's words or output it is about", "text": "...", "urgent": false}]"#,
        _ => r#""asks": ["a question for the chat"]"#,
    };
    let fields: Vec<&str> = KINDS.iter().filter(|kind| returns.iter().any(|r| r == *kind)).map(|kind| field(kind)).collect();
    let mut fields = fields;
    if returns.iter().any(|r| ["warnings", "drift", "concerns"].contains(&r.as_str())) {
        fields.push(r#""checked": [{"claim": "what you checked", "fact": "the build, baseline, value or evidence you saw"}]"#);
    }
    let mut shape = format!("Reply with JSON only, in this shape:\n{{{}}}\nLeave a list empty when you have nothing for it.", fields.join(", "));
    if returns.iter().any(|r| r == "entries") {
        shape.push_str(&format!(" {}", entry_types()));
    }
    shape
}

/// What ENTRY may be, from the ledger's own field list, so the scribe is
/// asked for exactly the fields the ledger takes.
fn entry_types() -> String {
    let mut text = String::from("ENTRY is an object with a \"type\" and that type's fields, no others:\n");
    for kind in ledger::TYPES {
        text.push_str(&ledger::fields_text(kind));
    }
    text
}

fn preset(id: &str, name: &str, kind: &str, prompt: &str, cooldown: u64, returns: &[&str]) -> Value {
    json!({"id": id, "name": name, "kind": kind, "prompt": prompt, "scope": "tree", "triggers": {"cooldownSeconds": cooldown},
           "returns": returns, "output": "notice", "builtIn": true})
}

/// The presets every chat is offered. Their kind decides when they run.
pub fn built_in() -> Vec<Value> {
    vec![
        preset("scribe", "Scribe", "scribe", SCRIBE, 300, &["entries", "asks"]),
        preset("redundancy", "Redundancy guard", "guard", REDUNDANCY, 120, &["warnings"]),
        preset("drift", "Drift guard", "guard", DRIFT, 300, &["drift"]),
        preset("performance", "Performance guard", "guard", PERFORMANCE, 300, &["concerns", "asks"]),
        preset("verification", "Verification guard", "guard", VERIFICATION, 120, &["concerns"]),
    ]
}

/// A watcher's kind: the one it names, or for one saved before kinds, a
/// guard when it sends notes and the Scribe when it only keeps the ledger.
pub(super) fn kind_of(config: &Value) -> &'static str {
    match config["kind"].as_str() {
        Some("scribe") => "scribe",
        Some("guard") => "guard",
        _ => {
            let notes = match config["returns"].as_array() {
                Some(kinds) => kinds.iter().any(|k| k.as_str().is_some_and(|k| ["warnings", "drift", "concerns"].contains(&k))),
                None => true,
            };
            if notes { "guard" } else { "scribe" }
        }
    }
}

/// How often the Scribe reads the tree, when something in it is new.
const SCRIBE_EVERY: u64 = 600;
/// A guard that warns about repeats also checks after this many tool calls,
/// to catch a repeat while it is under way, before it costs a whole turn.
const REPEAT_TOOL_CALLS: u64 = 30;

/// `from` for a line a watcher sends into a chat, naming the watcher, so a
/// turn that only answers it does not run the watcher again.
fn sent_by(watcher: &Watcher, label: impl Into<String>) -> Value {
    let mut from = from("watcher", label);
    from["watcher"] = json!({"session": watcher.session, "id": watcher.id});
    from
}

/// Triggers a built-in shipped with before its current ones, by preset id,
/// without the cooldown, which came later. A watcher still on one of these
/// never chose them: it is moved to the current built-in.
fn earlier_triggers(id: &str) -> Vec<Value> {
    match id {
        // The scribe ran every 30 tool calls (fb760eda until ab256d5d).
        "scribe" => vec![json!({"events": ["turn-end", "compaction", "worker-report"], "intervalSeconds": 600, "toolCalls": 30})],
        _ => Vec::new(),
    }
}

/// Whether `triggers` are one of `id`'s earlier built-in defaults: the same
/// events, interval and tool calls, and no cooldown or the one a fill gave it.
fn on_earlier_default(id: &str, triggers: &Value, current: &Value) -> bool {
    let cooldown = triggers.get("cooldownSeconds");
    if cooldown.is_some_and(|c| *c != current["cooldownSeconds"]) {
        return false;
    }
    earlier_triggers(id).iter().any(|earlier| {
        ["events", "intervalSeconds", "toolCalls"].iter().all(|key| triggers.get(*key) == earlier.get(*key))
            && triggers.as_object().is_some_and(|t| t.keys().all(|k| earlier.get(k).is_some() || k == "cooldownSeconds"))
    })
}

/// Watchers and presets saved before `returns` and `cooldownSeconds` existed
/// get them once: a copy of a built-in gets the built-in's, any other every
/// kind and the default cooldown. After this every one carries its own. A
/// watcher made from a built-in and still on an earlier default of it is
/// moved to the current one (docs/designs/watchers-and-topics.md §8); one
/// whose triggers the user changed keeps them.
async fn fill_settings(state: &WorkbenchState) {
    match write(state, fill_rows).await {
        Ok(0) => {}
        Ok(count) => tracing::info!(count, "watchers and presets given their reply kinds and cooldown"),
        Err(error) => tracing::warn!(error = error.message, "watchers and presets could not be given their reply kinds and cooldown"),
    }
}

/// `fill_settings` on the database: how many rows it filled.
fn fill_rows(db: &rusqlite::Connection) -> Result<usize, String> {
    let fill = |value: &mut Value, id: &str, watcher: bool| -> bool {
        let known = built_in().into_iter().find(|b| b["id"] == id);
        let mut changed = false;
        if let Some(current) = known.as_ref().filter(|_| watcher && value["builtIn"] == true) {
            if on_earlier_default(id, &value["triggers"], &current["triggers"]) {
                value["triggers"] = current["triggers"].clone();
                changed = true;
            }
        }
        if value.get("returns").is_none() {
            value["returns"] = known.as_ref().map_or_else(|| json!(KINDS), |b| b["returns"].clone());
            changed = true;
        }
        if value["triggers"].is_object() && value["triggers"].get("cooldownSeconds").is_none() {
            value["triggers"]["cooldownSeconds"] = known.as_ref().map_or_else(|| json!(COOLDOWN), |b| b["triggers"]["cooldownSeconds"].clone());
            changed = true;
        }
        changed
    };
    let mut count = 0;
    for (table, key, column) in [("watcher", "session", "config"), ("watcher_preset", "scope_key", "preset")] {
        let rows: Vec<(String, String, String)> = {
            let mut statement = db.prepare(&format!("SELECT {key}, id, {column} FROM {table}")).map_err(|e| e.to_string())?;
            let found = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).map_err(|e| e.to_string())?;
            found.collect::<Result<_, _>>().map_err(|e| e.to_string())?
        };
        for (owner, id, text) in rows {
            let Ok(mut value) = serde_json::from_str::<Value>(&text) else { continue };
            if !value.is_object() || !fill(&mut value, &id, table == "watcher") {
                continue;
            }
            db.execute(&format!("UPDATE {table} SET {column} = ?1 WHERE {key} = ?2 AND id = ?3"), rusqlite::params![value.to_string(), owner, id])
                .map_err(|e| e.to_string())?;
            count += 1;
        }
    }
    Ok(count)
}

async fn presets(state: &WorkbenchState, project: &str) -> Result<Vec<Value>, ApiError> {
    super::watcher_presets::effective(state, Some(project)).await
}

// --- The engine's handle ----------------------------------------------------------------

pub(super) enum Message {
    /// The watchers changed; read them again.
    Reload,
    /// Run a watcher now on its chat.
    Run { session: String, watcher: String },
}

/// What the routes share with the engine.
#[derive(Clone)]
pub(crate) struct Handle {
    sender: mpsc::UnboundedSender<Message>,
    receiver: Arc<Mutex<Option<mpsc::UnboundedReceiver<Message>>>>,
    /// Watchers running now, as (owner chat, watcher), with the chat each
    /// reads, why it runs and since when.
    checking: Arc<Mutex<HashMap<(String, String), Value>>>,
    /// Runs the user stopped, as (owner chat, watcher).
    stopping: Arc<Mutex<HashSet<(String, String)>>>,
    /// Workers' reports held for their guards, and the guards that missed one.
    gates: Arc<Mutex<Gates>>,
}

/// A worker's report held until the guards checking its stop answer.
struct Gate {
    /// When the gate opened: a run that started before it checked older work.
    opened: Instant,
    /// What the worker's turn ended in.
    ended_in: String,
    /// The guards it waits for, as (owner chat, watcher), with their names.
    pending: HashMap<(String, String), String>,
    notes: Vec<String>,
    failed: Vec<String>,
    notify: Arc<tokio::sync::Notify>,
}

#[derive(Default)]
struct Gates {
    /// By worker.
    open: HashMap<String, Gate>,
    /// Guards, as (owner chat, watcher, worker), still checking a stop whose
    /// report went without them, with when that gate opened: their notes
    /// follow as a message of their own.
    late: HashMap<(String, String, String), Instant>,
}

/// How long a worker's report waits for its guards unless a guard sets
/// `reportWaitSeconds`.
pub(super) const REPORT_WAIT: u64 = 180;

impl Handle {
    pub(crate) fn new() -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        Handle {
            sender,
            receiver: Arc::new(Mutex::new(Some(receiver))),
            checking: Arc::default(),
            stopping: Arc::default(),
            gates: Arc::default(),
        }
    }

    fn send(&self, message: Message) {
        let _ = self.sender.send(message);
    }
}

// --- HTTP ----------------------------------------------------------------------------

fn field<'a>(ask: &'a Value, key: &str) -> Option<&'a str> {
    ask.get(key).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty())
}

async fn chat(state: &WorkbenchState, id: &str) -> Result<Session, ApiError> {
    state.database().get_session(id.to_string()).await?
        .ok_or_else(|| ApiError::from(format!("@chat:{id}: chat not found.")))
}

pub(super) async fn act(State(state): State<WorkbenchState>, Json(ask): Json<Value>) -> Result<Json<Value>, ApiError> {
    let action = field(&ask, "action").ok_or_else(|| ApiError::from("action is required".to_string()))?.to_string();
    // Settings edits presets without a chat: for `projectId`, or for every project.
    if matches!(action.as_str(), "presets" | "preset.save" | "preset.delete") && field(&ask, "session").is_none() {
        return Ok(Json(super::watcher_presets::act(&state, field(&ask, "projectId"), &action, &ask).await?));
    }
    let session = chat(&state, field(&ask, "session").ok_or_else(|| ApiError::from("session is required".to_string()))?).await?;
    let watcher = || field(&ask, "watcher").map(str::to_string).ok_or_else(|| ApiError::from("watcher is required".to_string()));
    match action.as_str() {
        "list" => Ok(Json(json!({"watchers": list(&state, &session).await?}))),
        "presets" | "preset.save" | "preset.delete" => {
            Ok(Json(super::watcher_presets::act(&state, Some(&session.project_id), &action, &ask).await?))
        }
        "add" => {
            let wanted = field(&ask, "preset").ok_or_else(|| ApiError::from("preset is required".to_string()))?;
            let all = presets(&state, &session.project_id).await?;
            let mut config = all.into_iter().find(|p| p["id"] == wanted).ok_or_else(|| {
                ApiError::from(format!("{wanted} is not a preset; use scribe, redundancy, drift, performance, verification or a project preset"))
            })?;
            if let Some(fields) = config.as_object_mut() {
                fields.remove("savedIn");
                fields.remove("replaces");
            }
            // It runs on the chat's own account and model until the user picks others.
            config["runsOn"] = runs_on_of(&session);
            if let Some(triggers) = ask.get("triggers").filter(|t| t.is_object()) {
                for (key, value) in triggers.as_object().unwrap() {
                    config["triggers"][key] = value.clone();
                }
            }
            let (id, owner) = (wanted.to_string(), session.id.clone());
            write(&state, move |db| {
                db.execute(
                    "INSERT INTO watcher (session, id, config, paused, created_at) VALUES (?1, ?2, ?3, 0, ?4)
                     ON CONFLICT(session, id) DO UPDATE SET paused = 0,
                       config = json_set(excluded.config, '$.chat', json_extract(watcher.config, '$.chat'), '$.runsOn', json(COALESCE(json_extract(watcher.config, '$.runsOn'), json_extract(excluded.config, '$.runsOn'))))",
                    rusqlite::params![owner, id, config.to_string(), now()],
                ).map_err(|e| e.to_string())
            }).await?;
            state.watchers.send(Message::Reload);
            Ok(Json(json!({"ok": true, "watcher": wanted})))
        }
        "remove" | "pause" | "resume" => {
            let (id, owner, what) = (watcher()?, session.id.clone(), action.clone());
            let side = if what == "remove" { side_of(&state, &session.id, &id).await } else { None };
            let changed = write(&state, move |db| {
                let sql = match what.as_str() {
                    "remove" => "DELETE FROM watcher WHERE session = ?1 AND id = ?2",
                    "pause" => "UPDATE watcher SET paused = 1 WHERE session = ?1 AND id = ?2",
                    _ => "UPDATE watcher SET paused = 0, config = json_remove(config, '$.pausedReason') WHERE session = ?1 AND id = ?2",
                };
                let changed = db.execute(sql, rusqlite::params![owner, id]).map_err(|e| e.to_string())?;
                // A removed watcher forgets what it checked; added again, it starts fresh.
                if what == "remove" && changed > 0 {
                    db.execute("DELETE FROM watcher_fact WHERE session = ?1 AND watcher = ?2", rusqlite::params![owner, id])
                        .map_err(|e| e.to_string())?;
                }
                Ok(changed)
            }).await?;
            if changed == 0 {
                return Err(format!("{} is not a watcher of this chat", watcher()?).into());
            }
            state.watchers.send(Message::Reload);
            if let Some(side) = side {
                discard(&state, &side).await;
            }
            Ok(Json(json!({"ok": true})))
        }
        "configure" => {
            let id = watcher()?;
            let wanted = ask.get("runsOn").filter(|v| v.is_object()).ok_or_else(|| ApiError::from("runsOn is required".to_string()))?;
            let provider = field(wanted, "provider").ok_or_else(|| ApiError::from("runsOn.provider is required".to_string()))?;
            let mut runs_on = json!({"provider": provider});
            for key in ["profileId", "model", "effort"] {
                runs_on[key] = json!(field(wanted, key));
            }
            let side = side_of(&state, &session.id, &id).await;
            let (owner, key) = (session.id.clone(), id.clone());
            let changed = write(&state, move |db| {
                db.execute(
                    "UPDATE watcher SET config = json_set(json_remove(config, '$.chat'), '$.runsOn', json(?3)) WHERE session = ?1 AND id = ?2",
                    rusqlite::params![owner, key, runs_on.to_string()],
                ).map_err(|e| e.to_string())
            }).await?;
            if changed == 0 {
                return Err(format!("{id} is not a watcher of this chat").into());
            }
            // A provider reads its account when it starts: the next run starts a new chat.
            if let Some(side) = side {
                discard(&state, &side).await;
            }
            state.watchers.send(Message::Reload);
            Ok(Json(json!({"ok": true})))
        }
        "stop" => {
            let id = watcher()?;
            let key = (session.id.clone(), id.clone());
            if !state.watchers.checking.lock().unwrap().contains_key(&key) {
                return Ok(Json(json!({"ok": true, "running": false})));
            }
            state.watchers.stopping.lock().unwrap().insert(key);
            Ok(Json(json!({"ok": true})))
        }
        "run" => {
            let id = watcher()?;
            if !configs(&state).await.iter().any(|w| w.session == session.id && w.id == id) {
                return Err(format!("{id} is not a watcher of this chat").into());
            }
            state.watchers.send(Message::Run { session: session.id.clone(), watcher: id });
            Ok(Json(json!({"ok": true})))
        }
        "notes" => {
            let owner = session.id.clone();
            let notes = read(&state, move |db| ledger::all_notes(db, &owner)).await?;
            Ok(Json(json!({"notes": notes})))
        }
        "dismiss" => {
            let note = ask["note"].as_i64().or_else(|| field(&ask, "note").and_then(|n| n.trim_start_matches('#').parse().ok()))
                .ok_or_else(|| ApiError::from("note is required: the note's id".to_string()))?;
            let reason = field(&ask, "reason").ok_or_else(|| ApiError::from("reason is required: why the note is wrong or not needed".to_string()))?.to_string();
            let owner = session.id.clone();
            let changed = write(&state, move |db| ledger::dismiss_note(db, &owner, note, &reason)).await?;
            if !changed {
                return Err(format!("#{note} is not a watcher note of this chat").into());
            }
            Ok(Json(json!({"ok": true, "note": note})))
        }
        "runs" => {
            let (id, owner) = (watcher()?, session.id.clone());
            let runs = read(&state, move |db| runs_of(db, &owner, &id, 50)).await?;
            Ok(Json(json!({"runs": runs})))
        }
        other => Err(format!("{other} is not a watcher action; use list, presets, add, remove, pause, resume, run, stop, configure, runs, notes, dismiss, preset.save or preset.delete").into()),
    }
}

/// The account, model and effort of chat `session`, for a watcher of it to run on.
fn runs_on_of(session: &Session) -> Value {
    json!({"provider": session.provider, "profileId": session.profile, "model": session.model, "effort": session.effort})
}

/// The side chat watcher `id` of chat `owner` runs in, when it has one.
async fn side_of(state: &WorkbenchState, owner: &str, id: &str) -> Option<String> {
    let (owner, id) = (owner.to_string(), id.to_string());
    read(state, move |db| {
        Ok(db.query_row(
            "SELECT json_extract(config, '$.chat') FROM watcher WHERE session = ?1 AND id = ?2",
            rusqlite::params![owner, id], |row| row.get::<_, Option<String>>(0),
        ).ok().flatten())
    }).await.ok().flatten()
}

/// Close a watcher's side chat if it runs, then delete it as the user's own delete does.
async fn discard(state: &WorkbenchState, id: &str) {
    let named = || serde_json::Map::from_iter([("sessionId".into(), json!(id))]);
    if state.registry.has_driver(id).await {
        if let Err(error) = state.registry.execute(&Command { kind: CommandKind::SessionClose, fields: named() }).await {
            tracing::warn!(chat = id, %error, "a watcher's chat could not be closed");
        }
    }
    if let Err(error) = state.registry.execute(&Command { kind: CommandKind::SessionDelete, fields: named() }).await {
        tracing::warn!(chat = id, %error, "a watcher's chat could not be deleted; removing the app's copy");
        if let Err(error) = state.database().delete_session(id.to_string()).await {
            tracing::warn!(chat = id, %error, "a watcher's chat could not be removed");
        }
    }
    state.publish_external_sessions().await;
}

fn runs_of(db: &rusqlite::Connection, session: &str, watcher: &str, most: usize) -> Result<Vec<Value>, String> {
    let mut statement = db.prepare(
        "SELECT at, trigger, chat, status, result FROM watcher_run WHERE session = ?1 AND watcher = ?2 ORDER BY seq DESC LIMIT ?3",
    ).map_err(|e| e.to_string())?;
    let rows = statement.query_map(rusqlite::params![session, watcher, most as i64], |row| {
        let result: String = row.get(4)?;
        let mut run: Value = serde_json::from_str(&result).unwrap_or(json!({}));
        run["at"] = json!(row.get::<_, String>(0)?);
        run["trigger"] = json!(row.get::<_, String>(1)?);
        run["chat"] = json!(row.get::<_, String>(2)?);
        run["status"] = json!(row.get::<_, String>(3)?);
        Ok(run)
    }).map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Below this share of its week's notes acted on, a watcher is marked rarely useful.
const RARELY_USEFUL: f64 = 0.2;
/// A watcher needs this many notes in the week before it can be marked: one
/// dismissed note says little about how useful the watcher is.
const RARELY_USEFUL_SAMPLE: i64 = 2;

/// Chat `session`'s watchers as the Watchers section shows them.
async fn list(state: &WorkbenchState, chat: &Session) -> Result<Vec<Value>, ApiError> {
    let session = chat.id.as_str();
    let owner = session.to_string();
    let rows = read(state, move |db| {
        let mut statement = db.prepare("SELECT id, config, paused FROM watcher WHERE session = ?1 ORDER BY created_at, id").map_err(|e| e.to_string())?;
        let found = statement.query_map(rusqlite::params![owner], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, bool>(2)?))
        }).map_err(|e| e.to_string())?;
        let found: Vec<(String, String, bool)> = found.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
        let mut listed = Vec::new();
        for (id, config, paused) in found {
            let (runs, entries): (i64, i64) = db.query_row(
                "SELECT COUNT(*), COALESCE(SUM(json_array_length(json_extract(result, '$.entries'))), 0)
                 FROM watcher_run WHERE session = ?1 AND watcher = ?2",
                rusqlite::params![owner, id], |row| Ok((row.get(0)?, row.get(1)?)),
            ).unwrap_or((0, 0));
            let last: Option<(String, String, Option<String>)> = db.query_row(
                "SELECT at, status, json_extract(result, '$.error') FROM watcher_run WHERE session = ?1 AND watcher = ?2 ORDER BY seq DESC LIMIT 1",
                rusqlite::params![owner, id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            ).ok();
            let warnings: i64 = db.query_row(
                "SELECT COALESCE(SUM(COALESCE(json_array_length(json_extract(result, '$.warnings')), 0) + COALESCE(json_array_length(json_extract(result, '$.drift')), 0)
                   + COALESCE(json_array_length(json_extract(result, '$.concerns')), 0)), 0)
                 FROM watcher_run WHERE session = ?1 AND watcher = ?2",
                rusqlite::params![owner, id], |row| row.get(0),
            ).unwrap_or(0);
            // The week's runs, cost and notes, and how many of those notes
            // were acted on: a watcher that is rarely useful shows it.
            let week = (chrono::Utc::now() - chrono::Duration::days(7)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let (week_runs, cost): (i64, f64) = db.query_row(
                "SELECT COUNT(*), COALESCE(SUM(cost), 0) FROM watcher_run WHERE session = ?1 AND watcher = ?2 AND at >= ?3",
                rusqlite::params![owner, id, week], |row| Ok((row.get(0)?, row.get(1)?)),
            ).unwrap_or((0, 0.0));
            // The outcome judge's calls on its notes count in its cost.
            let (notes, acted, judged) = ledger::note_stats(db, &format!("{owner}/{id}"), &week).unwrap_or((0, 0, 0.0));
            let stats = json!({"runs": week_runs, "cost": cost + judged, "notes": notes, "acted": acted});
            let rarely = notes >= RARELY_USEFUL_SAMPLE && (acted as f64) < RARELY_USEFUL * notes as f64;
            let mut config = serde_json::from_str::<Value>(&config).unwrap_or_default();
            config["$stats"] = stats;
            config["$rarely"] = json!(rarely);
            listed.push((id, config, paused, last, warnings, runs, entries));
        }
        Ok(listed)
    }).await?;
    let checking = state.watchers.checking.lock().unwrap().clone();
    let names: HashMap<String, String> = if checking.keys().any(|(owner, _)| owner == session) {
        state.database().list_sessions(None).await.unwrap_or_default().iter()
            .map(|chat| (chat.id.clone(), crate::workbench::chat_name::name_session(chat)))
            .collect()
    } else {
        HashMap::new()
    };
    Ok(rows.into_iter().map(|(id, config, paused, last, warnings, runs, entries)| {
        let current = checking.get(&(session.to_string(), id.clone())).map(|now| {
            let mut now = now.clone();
            now["chatName"] = json!(now["chat"].as_str().and_then(|chat| names.get(chat)));
            now
        });
        let status = if current.is_some() {
            "checking"
        } else {
            match last.as_ref().map(|(_, status, _)| status.as_str()) {
                Some("warned") => "warned",
                Some("error" | "unavailable") => "error",
                _ => "idle",
            }
        };
        // Why its account could not run the last run, until one runs.
        let unavailable = last.as_ref().filter(|(_, status, _)| status == "unavailable").and_then(|(_, _, error)| error.clone());
        let runs_on = if config["runsOn"].is_object() { config["runsOn"].clone() } else { runs_on_of(chat) };
        json!({
            "id": id, "name": config["name"], "status": status, "lastRun": last.map(|(at, _, _)| at), "unavailable": unavailable,
            "warnings": warnings, "paused": paused, "pausedReason": config["pausedReason"], "stats": config["$stats"], "rarelyUseful": config["$rarely"], "kind": kind_of(&config), "triggers": config["triggers"], "scope": config["scope"],
            "runs": runs, "entries": entries, "provider": runs_on["provider"],
            "profile": runs_on["profileId"], "model": runs_on["model"], "effort": runs_on["effort"],
            "current": current,
        })
    }).collect())
}

// --- The engine --------------------------------------------------------------------------

#[derive(Clone)]
struct Watcher {
    session: String,
    id: String,
    name: String,
    prompt: String,
    tree: bool,
    events: Vec<String>,
    interval: u64,
    tool_calls: u64,
    /// The shortest time between two runs on one chat.
    cooldown: Duration,
    paused: bool,
    /// The kinds of reply it may send back; any other kind is ignored.
    returns: Vec<String>,
    /// Whether it is a guard: it warns or raises concerns, and a worker's
    /// report waits for it.
    guard: bool,
    /// How long a worker's report waits for it.
    report_wait: Duration,
    /// The account, model and effort it runs on; null for the watched chat's.
    runs_on: Value,
    /// Whether it is the Scribe: one run reads every chat of its tree.
    scribe: bool,
}

async fn configs(state: &WorkbenchState) -> Vec<Watcher> {
    let rows = read(state, |db| {
        let mut statement = db.prepare("SELECT session, id, config, paused FROM watcher").map_err(|e| e.to_string())?;
        let found = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, bool>(3)?))
        }).map_err(|e| e.to_string())?;
        found.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }).await.unwrap_or_default();
    rows.into_iter().map(|(session, id, config, paused)| {
        let config: Value = serde_json::from_str(&config).unwrap_or_default();
        let triggers = &config["triggers"];
        let scribe = kind_of(&config) == "scribe";
        let guard = !scribe;
        let returns: Vec<String> = match config["returns"].as_array() {
            Some(kinds) => kinds.iter().filter_map(Value::as_str).filter(|k| KINDS.contains(k)).map(str::to_string).collect(),
            None => KINDS.iter().map(|kind| kind.to_string()).collect(),
        };
        // A guard checks the work; entries are the Scribe's.
        let returns: Vec<String> = returns.into_iter().filter(|kind| scribe || kind != "entries").collect();
        // The kind decides when it runs (docs/designs/watchers-and-topics.md §4).
        let (events, interval, tool_calls) = if scribe {
            (vec!["compaction".to_string(), "stopped".to_string()], SCRIBE_EVERY, 0)
        } else {
            let repeats = returns.iter().any(|kind| kind == "warnings");
            (vec!["turn-end".to_string(), "worker-report".to_string()], 0, if repeats { REPEAT_TOOL_CALLS } else { 0 })
        };
        Watcher {
            session,
            name: config["name"].as_str().unwrap_or(&id).to_string(),
            id,
            prompt: config["prompt"].as_str().unwrap_or("").to_string(),
            tree: config["scope"] != "chat",
            events,
            interval,
            tool_calls,
            cooldown: Duration::from_secs(triggers["cooldownSeconds"].as_u64().unwrap_or(COOLDOWN)),
            paused,
            returns,
            guard,
            report_wait: Duration::from_secs(triggers["reportWaitSeconds"].as_u64().unwrap_or(REPORT_WAIT)),
            runs_on: config["runsOn"].clone(),
            scribe,
        }
    }).collect()
}

/// How much of a chat's recent activity the engine keeps.
const KEEP_ITEMS: usize = 200;
/// How much of one tool's output is kept: its end, where results print.
const OUTPUT_MOST: usize = 600;
/// How much activity one run reads.
const READ_MOST: usize = 12_000;

struct Item {
    message: Option<String>,
    text: String,
    /// The chat's `version` when this item last changed.
    changed: u64,
}

#[derive(Default)]
struct Activity {
    items: Vec<Item>,
    /// Goes up with every word or tool call.
    version: u64,
    tools: u64,
}

impl Activity {
    fn said(&mut self, message: &str, text: &str) {
        self.version += 1;
        let version = self.version;
        match self.items.iter_mut().rev().find(|item| item.message.as_deref() == Some(message)) {
            Some(item) => {
                item.text.push_str(text);
                item.changed = version;
            }
            None => self.items.push(Item { message: Some(message.to_string()), text: text.to_string(), changed: version }),
        }
        self.trim();
    }

    fn tool(&mut self, line: String) {
        self.version += 1;
        self.tools += 1;
        self.items.push(Item { message: None, text: line, changed: self.version });
        self.trim();
    }

    /// A tool's output: read, but not counted as a tool call.
    fn printed(&mut self, line: String) {
        self.version += 1;
        self.items.push(Item { message: None, text: line, changed: self.version });
        self.trim();
    }

    fn trim(&mut self) {
        if self.items.len() > KEEP_ITEMS {
            self.items.drain(..self.items.len() - KEEP_ITEMS);
        }
    }

    /// What changed after `version`, the most recent `READ_MOST` characters.
    fn since(&self, version: u64) -> String {
        let text: Vec<&str> = self.items.iter().filter(|item| item.changed > version).map(|item| item.text.as_str()).collect();
        let text = text.join("\n");
        let count = text.chars().count();
        text.chars().skip(count.saturating_sub(READ_MOST)).collect()
    }
}

/// Whether `watcher` ran on this chat less than its cooldown ago.
fn cooling(watcher: &Watcher, cursor: &Cursor) -> bool {
    cursor.ran.is_some_and(|ran| ran.elapsed() < watcher.cooldown)
}

/// What a watcher has read of one chat.
struct Cursor {
    version: u64,
    tools: u64,
    last: Instant,
    /// When it last ran here, for its cooldown.
    ran: Option<Instant>,
    running: bool,
    /// An event that came while it ran or cooled down: it runs once both end.
    waiting: Option<String>,
}

struct Engine {
    state: WorkbenchState,
    watchers: Vec<Watcher>,
    activity: HashMap<String, Activity>,
    parents: HashMap<String, Option<String>>,
    /// Watchers' own chats, which no watcher reads.
    sides: HashSet<String>,
    states: HashMap<String, String>,
    cursors: HashMap<(String, String, String), Cursor>,
    /// The watcher, as `(session, id)`, whose line started a chat's latest
    /// prompt: the turn that answers it does not run that watcher again.
    prompted_by: HashMap<String, (String, String)>,
    /// Lines watchers sent into a chat: not the chat's own activity.
    from_watchers: HashMap<String, HashSet<String>>,
    /// When each worker's stop was last reported (or held at a gate), for
    /// whether a stop while waiting on its own run has news.
    reported: HashMap<String, String>,
    /// Where each chat's activity stood when its running turn began: what
    /// the turn did, for the outcome judge.
    turn_began: HashMap<String, u64>,
    finished: mpsc::UnboundedSender<(String, String, String)>,
}

/// Start the engine for this app.
pub(super) fn start(state: WorkbenchState) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else { return };
    let Some(mut messages) = state.watchers.receiver.lock().unwrap().take() else { return };
    let mut updates = state.database().subscribe_all();
    handle.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let (finished, mut done) = mpsc::unbounded_channel();
        fill_settings(&state).await;
        let mut engine = Engine {
            watchers: configs(&state).await,
            state,
            activity: HashMap::new(),
            parents: HashMap::new(),
            sides: HashSet::new(),
            states: HashMap::new(),
            turn_began: HashMap::new(),
            cursors: HashMap::new(),
            prompted_by: HashMap::new(),
            from_watchers: HashMap::new(),
            reported: HashMap::new(),
            finished,
        };
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        loop {
            tokio::select! {
                update = updates.recv() => match update {
                    Ok(update) => engine.follow(&update.session_id, &update.event).await,
                    Err(RecvError::Lagged(missed)) => tracing::warn!("watchers fell {missed} events behind"),
                    Err(RecvError::Closed) => break,
                },
                message = messages.recv() => match message {
                    Some(Message::Reload) => engine.watchers = configs(&engine.state).await,
                    Some(Message::Run { session, watcher }) => {
                        engine.watchers = configs(&engine.state).await;
                        engine.run_now(&session, &watcher);
                    }
                    None => break,
                },
                Some(key) = done.recv() => {
                    if let Some(cursor) = engine.cursors.get_mut(&key) {
                        cursor.running = false;
                    }
                }
                _ = tick.tick() => engine.tick(),
            }
        }
    });
}

impl Engine {
    async fn parent(&mut self, chat: &str) -> Option<String> {
        if let Some(known) = self.parents.get(chat) {
            return known.clone();
        }
        let session = self.state.database().get_session(chat.to_string()).await.ok().flatten();
        if session.as_ref().is_some_and(Session::is_watcher_chat) {
            self.sides.insert(chat.to_string());
        }
        let parent = session.and_then(|s| s.parent_session_id);
        self.parents.insert(chat.to_string(), parent.clone());
        parent
    }

    /// The watchers that read chat `chat`, with `parent` its orchestrator.
    fn covering(&self, chat: &str, parent: Option<&str>) -> Vec<Watcher> {
        self.watchers.iter()
            .filter(|w| !w.paused && (w.session == chat || (w.tree && Some(w.session.as_str()) == parent)))
            .cloned()
            .collect()
    }

    async fn follow(&mut self, chat: &str, event: &crate::workbench::protocol::Event) {
        let fields = &event.fields;
        let text = |key: &str| fields.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        if !matches!(event.kind, EventKind::MessageStarted | EventKind::TextDelta | EventKind::ToolStarted | EventKind::ToolCompleted | EventKind::SessionState) {
            return;
        }
        // The chat acted, so it has read the lines Atelier gave it: a tool
        // call, or a turn that ended ready for the next (not one the provider
        // refused, as at a usage limit, which ends in another state).
        let acted = event.kind == EventKind::ToolStarted
            || (event.kind == EventKind::SessionState
                && text("state") == "idle"
                && self.states.get(chat).is_some_and(|before| is_mid_turn(before)));
        if acted {
            self.state.unanswered().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).answered(chat);
        }
        // Known before the tick asks which watchers cover the chat.
        self.parent(chat).await;
        if self.sides.contains(chat) {
            return;
        }
        match event.kind {
            EventKind::MessageStarted if text("role") == "user" => {
                let watcher = fields.get("from").filter(|from| from["kind"] == "watcher").map(|from| &from["watcher"]);
                match watcher.and_then(|w| Some((w["session"].as_str()?.to_string(), w["id"].as_str()?.to_string()))) {
                    Some(key) => {
                        self.prompted_by.insert(chat.to_string(), key);
                        self.from_watchers.entry(chat.to_string()).or_default().insert(text("messageId"));
                    }
                    // The user or anyone else spoke after it: the turn is theirs too.
                    None => {
                        self.prompted_by.remove(chat);
                    }
                }
            }
            EventKind::TextDelta => {
                let message = text("messageId");
                if self.from_watchers.get(chat).is_some_and(|sent| sent.contains(&message)) {
                    return;
                }
                self.activity.entry(chat.to_string()).or_default().said(&message, &text("text"));
            }
            EventKind::ToolStarted => {
                let input = fields.get("input").map(Value::to_string).unwrap_or_default();
                let input: String = input.chars().take(300).collect();
                let title = if text("title").is_empty() { text("name") } else { text("title") };
                self.activity.entry(chat.to_string()).or_default().tool(format!("[tool] {title}: {input}"));
            }
            EventKind::ToolCompleted => {
                // The command's output: a bench's numbers are often only there.
                let output = match fields.get("output") {
                    Some(Value::String(output)) => output.clone(),
                    Some(Value::Null) | None => return,
                    Some(output) => output.to_string(),
                };
                let output = output.trim();
                if output.is_empty() {
                    return;
                }
                let count = output.chars().count();
                let tail: String = output.chars().skip(count.saturating_sub(OUTPUT_MOST)).collect();
                self.activity.entry(chat.to_string()).or_default().printed(format!("[output] {tail}"));
            }
            EventKind::SessionState => {
                let now = text("state");
                let before = self.states.insert(chat.to_string(), now.clone());
                let parent = self.parent(chat).await;
                if is_mid_turn(&now) && !before.as_deref().is_some_and(is_mid_turn) {
                    let version = self.activity.get(chat).map_or(0, |a| a.version);
                    self.turn_began.insert(chat.to_string(), version);
                }
                // Only a turn that goes on after its compaction is told; one
                // the user stopped (or that ended) is not started again.
                if before.as_deref() == Some("compacting") && is_mid_turn(&now) {
                    let state = self.state.clone();
                    let id = chat.to_string();
                    tokio::spawn(async move { tell_ledger(&state, &id, true).await });
                }
                if now == "compacting" && before.as_deref() != Some("compacting") {
                    self.fire(chat, parent.as_deref(), &["compaction"], "compaction");
                }
                if matches!(now.as_str(), "stopped" | "errored") {
                    let id = chat.to_string();
                    let _ = write(&self.state, move |db| ledger::abandon(db, &id)).await;
                }
                // A chat that stops for good loses what it remembers: the Scribe reads it now.
                if now == "stopped" && before.as_deref() != Some("stopped") {
                    self.fire(chat, parent.as_deref(), &["stopped"], "stopped");
                }
                let ended = before.as_deref().is_some_and(is_mid_turn)
                    && ["idle", "waiting_for_agents", "errored", "stopped"].contains(&now.as_str());
                if ended && !continues(event) {
                    // The turn answered the notes that went in with its message.
                    let did = self.turn_began.remove(chat)
                        .and_then(|began| self.activity.get(chat).map(|a| a.since(began)))
                        .unwrap_or_default();
                    answered(&self.state, chat, &did).await;
                    let answering = self.prompted_by.contains_key(chat);
                    let fired = Instant::now();
                    let guards = self.fire(chat, parent.as_deref(), &["turn-end", "worker-report"], "turn-end");
                    self.prompted_by.remove(chat);
                    self.from_watchers.remove(chat);
                    // A worker's turn that answered a watcher is not reported.
                    if parent.is_some() && !answering {
                        self.stopped(chat, &now, guards, fired).await;
                    }
                }
            }
            _ => {}
        }
    }

    /// Run each watcher of `chat` listening for one of `events`, when the
    /// chat said something since it last ran. One running or cooling down
    /// runs once it is free; one whose own line started the turn does not.
    /// Says which guards will check what the chat said: the ones launched
    /// now and the ones that run once their current run ends.
    fn fire(&mut self, chat: &str, parent: Option<&str>, events: &[&str], trigger: &str) -> Vec<Watcher> {
        let version = self.activity.get(chat).map_or(0, |a| a.version);
        let answering = self.prompted_by.get(chat).cloned();
        let mut checking = Vec::new();
        for watcher in self.covering(chat, parent) {
            let listens = watcher.events.iter().any(|e| {
                // A worker's report is its turn's end, heard by its orchestrator's watcher.
                events.contains(&e.as_str()) && (e != "worker-report" || watcher.session != chat)
            });
            if !listens || answering.as_ref().is_some_and(|(session, id)| *session == watcher.session && *id == watcher.id) {
                continue;
            }
            if watcher.scribe {
                self.launch_scribe(&watcher, trigger);
                continue;
            }
            let cursor = self.cursor(&watcher, chat);
            if version <= cursor.version {
                continue;
            }
            if cursor.running || cooling(&watcher, cursor) {
                if !cooling(&watcher, cursor) && watcher.guard {
                    checking.push(watcher.clone());
                }
                cursor.waiting.get_or_insert_with(|| trigger.to_string());
            } else {
                self.launch(&watcher, chat, trigger);
                if watcher.guard {
                    checking.push(watcher);
                }
            }
        }
        checking
    }

    /// Worker `worker`'s turn ended in `ended_in`, with `guards` checking it.
    /// An error or a stop is reported at once, and the guards' notes follow.
    /// A finish is held at a report gate for the guards. A worker waiting on
    /// its own run is reported only when it recorded something since its
    /// last report. A gate still open for an earlier stop is reported first.
    /// `fired` is when the guards were started: a run that began before it
    /// checked older work.
    async fn stopped(&mut self, worker: &str, ended_in: &str, guards: Vec<Watcher>, fired: Instant) {
        if ended_in == "waiting_for_agents" {
            let (chat, since) = (worker.to_string(), self.reported.get(worker).cloned().unwrap_or_default());
            let news = read(&self.state, move |db| ledger::entries_since(db, &chat, &since)).await.unwrap_or(0);
            if news == 0 {
                return;
            }
        }
        self.reported.insert(worker.to_string(), now());
        let earlier = self.state.watchers.gates.lock().unwrap().open.remove(worker);
        if let Some(gate) = earlier {
            let (state, worker, ended_in) = (self.state.clone(), worker.to_string(), gate.ended_in.clone());
            let checked = close(&state, &worker, gate);
            tokio::spawn(async move { super::workers::report(&state, &worker, &ended_in, checked).await });
        }
        let mut guards = guards;
        guards.sort_by(|a, b| (&a.session, &a.id).cmp(&(&b.session, &b.id)));
        guards.dedup_by(|a, b| a.session == b.session && a.id == b.id);
        let (state, worker, ended_in) = (self.state.clone(), worker.to_string(), ended_in.to_string());
        if guards.is_empty() || ended_in != "idle" && ended_in != "waiting_for_agents" {
            // Reported now; a guard still checking sends its notes after.
            let opened = fired;
            {
                let mut gates = state.watchers.gates.lock().unwrap();
                for guard in &guards {
                    gates.late.insert((guard.session.clone(), guard.id.clone(), worker.clone()), opened);
                }
            }
            let checked = super::workers::Checked { running: guards.iter().map(|g| g.name.clone()).collect(), ..Default::default() };
            tokio::spawn(async move { super::workers::report(&state, &worker, &ended_in, checked).await });
            return;
        }
        let wait = guards.iter().map(|g| g.report_wait).max().unwrap_or_default();
        let notify = Arc::new(tokio::sync::Notify::new());
        let opened = fired;
        let gate = Gate {
            opened,
            ended_in: ended_in.clone(),
            pending: guards.iter().map(|g| ((g.session.clone(), g.id.clone()), g.name.clone())).collect(),
            notes: Vec::new(),
            failed: Vec::new(),
            notify: notify.clone(),
        };
        state.watchers.gates.lock().unwrap().open.insert(worker.clone(), gate);
        tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + wait;
            loop {
                let waiting = {
                    let gates = state.watchers.gates.lock().unwrap();
                    match gates.open.get(&worker) {
                        // Reported already, with a later stop.
                        Some(gate) if gate.opened != opened => return,
                        None => return,
                        Some(gate) => !gate.pending.is_empty(),
                    }
                };
                if !waiting || tokio::time::timeout_at(deadline, notify.notified()).await.is_err() {
                    break;
                }
            }
            let gate = {
                let mut gates = state.watchers.gates.lock().unwrap();
                match gates.open.get(&worker) {
                    Some(gate) if gate.opened == opened => gates.open.remove(&worker),
                    _ => None,
                }
            };
            let Some(gate) = gate else { return };
            let checked = close(&state, &worker, gate);
            super::workers::report(&state, &worker, &ended_in, checked).await;
        });
    }

    fn cursor(&mut self, watcher: &Watcher, chat: &str) -> &mut Cursor {
        self.cursors.entry((watcher.session.clone(), watcher.id.clone(), chat.to_string()))
            .or_insert_with(|| Cursor { version: 0, tools: 0, last: Instant::now(), ran: None, running: false, waiting: None })
    }

    fn tick(&mut self) {
        let chats: Vec<String> = self.activity.keys().cloned().collect();
        for chat in chats {
            let parent = self.parents.get(&chat).cloned().flatten();
            let (version, tools) = self.activity.get(&chat).map_or((0, 0), |a| (a.version, a.tools));
            for watcher in self.covering(&chat, parent.as_deref()).into_iter().filter(|w| !w.scribe) {
                let cursor = self.cursor(&watcher, &chat);
                if cursor.running || cooling(&watcher, cursor) {
                    continue;
                }
                if version <= cursor.version {
                    cursor.waiting = None;
                    continue;
                }
                if let Some(trigger) = cursor.waiting.take() {
                    self.launch(&watcher, &chat, &trigger);
                } else if watcher.tool_calls > 0 && tools.saturating_sub(cursor.tools) >= watcher.tool_calls {
                    self.launch(&watcher, &chat, "tool-calls");
                } else if watcher.interval > 0 && cursor.last.elapsed() >= Duration::from_secs(watcher.interval) {
                    self.launch(&watcher, &chat, "interval");
                }
            }
        }
        // The Scribe reads its whole tree on its own timer.
        let scribes: Vec<Watcher> = self.watchers.iter().filter(|w| w.scribe && !w.paused).cloned().collect();
        for watcher in scribes {
            let owner = watcher.session.clone();
            let new = self.has_new(&watcher);
            let cursor = self.cursor(&watcher, &owner);
            if cursor.running || cooling(&watcher, cursor) {
                continue;
            }
            if let Some(trigger) = cursor.waiting.take() {
                self.launch_scribe(&watcher, &trigger);
            } else if new && cursor.last.elapsed() >= Duration::from_secs(watcher.interval) {
                self.launch_scribe(&watcher, "interval");
            }
        }
    }

    /// The chats watcher `watcher` reads: its own and, for a tree, its workers.
    fn tree_of(&self, watcher: &Watcher) -> Vec<String> {
        let mut chats = vec![watcher.session.clone()];
        if watcher.tree {
            chats.extend(self.parents.iter()
                .filter(|(chat, parent)| parent.as_deref() == Some(watcher.session.as_str()) && !self.sides.contains(*chat))
                .map(|(chat, _)| chat.clone()));
        }
        chats.sort();
        chats.dedup();
        chats
    }

    /// Whether a chat of `watcher`'s tree did something it has not read.
    fn has_new(&self, watcher: &Watcher) -> bool {
        self.tree_of(watcher).iter().any(|chat| {
            let seen = self.cursors.get(&(watcher.session.clone(), watcher.id.clone(), chat.clone())).map_or(0, |c| c.version);
            self.activity.get(chat).is_some_and(|a| a.version > seen)
        })
    }

    /// One Scribe run over every chat of its tree that did something new.
    /// One already running, or cooling down, runs once it is free.
    fn launch_scribe(&mut self, watcher: &Watcher, trigger: &str) {
        let owner = watcher.session.clone();
        {
            let cursor = self.cursor(watcher, &owner);
            if cursor.running || (trigger != "manual" && cooling(watcher, cursor)) {
                cursor.waiting.get_or_insert_with(|| trigger.to_string());
                return;
            }
        }
        let tree = self.tree_of(watcher);
        let mut reads = Vec::new();
        for chat in &tree {
            let seen = self.cursors.get(&(watcher.session.clone(), watcher.id.clone(), chat.clone())).map_or(0, |c| c.version);
            let Some((version, tools, said)) = self.activity.get(chat).map(|a| (a.version, a.tools, a.since(seen))) else { continue };
            if version > seen && !said.trim().is_empty() {
                reads.push((chat.clone(), said));
            }
            let cursor = self.cursor(watcher, chat);
            cursor.version = version;
            cursor.tools = tools;
        }
        if reads.is_empty() && trigger != "manual" {
            return;
        }
        let cursor = self.cursor(watcher, &owner);
        cursor.last = Instant::now();
        cursor.ran = Some(cursor.last);
        cursor.running = true;
        cursor.waiting = None;
        let started = cursor.last;
        self.spawn_run(watcher, &owner, trigger, reads, tree, started);
    }

    fn run_now(&mut self, session: &str, id: &str) {
        let Some(watcher) = self.watchers.iter().find(|w| w.session == session && w.id == id).cloned() else { return };
        if watcher.scribe {
            self.launch_scribe(&watcher, "manual");
            return;
        }
        // The chat itself and, for a tree, the worker that spoke last.
        let mut chat = session.to_string();
        if watcher.tree {
            if let Some((worker, _)) = self.activity.iter()
                .filter(|(c, _)| self.parents.get(*c).cloned().flatten().as_deref() == Some(session))
                .max_by_key(|(_, a)| a.version)
            {
                if self.activity.get(session).is_none_or(|own| own.version == 0) {
                    chat = worker.clone();
                }
            }
        }
        if self.cursor(&watcher, &chat).running {
            return;
        }
        self.launch(&watcher, &chat, "manual");
    }

    fn launch(&mut self, watcher: &Watcher, chat: &str, trigger: &str) {
        let (version, tools, said) = self.activity.get(chat).map_or((0, 0, String::new()), |a| {
            let cursor = self.cursors.get(&(watcher.session.clone(), watcher.id.clone(), chat.to_string()));
            (a.version, a.tools, a.since(cursor.map_or(0, |c| c.version)))
        });
        let cursor = self.cursor(watcher, chat);
        cursor.version = version;
        cursor.tools = tools;
        cursor.last = Instant::now();
        cursor.ran = Some(cursor.last);
        cursor.running = true;
        cursor.waiting = None;
        let started = cursor.last;
        self.spawn_run(watcher, chat, trigger, vec![(chat.to_string(), said)], Vec::new(), started);
    }

    /// Run `watcher` on `chat`, reading `reads` (each chat with its new
    /// activity); the Scribe also asks the chats of `tree` its questions.
    fn spawn_run(&mut self, watcher: &Watcher, chat: &str, trigger: &str, reads: Vec<(String, String)>, tree: Vec<String>, started: Instant) {
        let key = (watcher.session.clone(), watcher.id.clone(), chat.to_string());
        let (state, watcher, chat, trigger, finished) =
            (self.state.clone(), watcher.clone(), chat.to_string(), trigger.to_string(), self.finished.clone());
        tokio::spawn(async move {
            let checking = (watcher.session.clone(), watcher.id.clone());
            state.watchers.checking.lock().unwrap()
                .insert(checking.clone(), json!({"chat": chat, "trigger": trigger, "since": now()}));
            run(&state, &watcher, &chat, &trigger, &reads, &tree, started).await;
            state.watchers.checking.lock().unwrap().remove(&checking);
            let _ = finished.send(key);
        });
    }
}

/// Chat `chat` ended a turn that did `did` (its words, tool calls and their
/// output): the notes sent to it with no answer yet take its reply as their
/// answer, and the outcome judge reads from what the turn did whether it
/// acted on them.
async fn answered(state: &WorkbenchState, chat: &str, did: &str) {
    let Ok(Some(reply)) = state.database().last_reply(chat.to_string()).await else { return };
    let reply: String = reply.trim().chars().take(REPLY_MOST).collect();
    if reply.is_empty() {
        return;
    }
    let (id, kept) = (chat.to_string(), reply.clone());
    match write(state, move |db| ledger::answer_notes(db, &id, &kept)).await {
        Ok(notes) if !notes.is_empty() => judge(state, chat, if did.trim().is_empty() { &reply } else { did }, notes).await,
        Ok(_) => {}
        Err(error) => tracing::warn!(chat, error = error.message, "a chat's answer to its notes could not be kept"),
    }
}

/// Read whether chat `chat`'s turn, which did `turn`, acted on each of
/// `notes` (id, text), with one model call; those it acted on are marked so.
async fn judge(state: &WorkbenchState, chat: &str, turn: &str, notes: Vec<(i64, String)>) {
    let listed: Vec<String> = notes.iter().enumerate().map(|(n, (_, text))| format!("{}. {text}", n + 1)).collect();
    // The turn first, then the notes it may have acted on.
    let prompt = format!(
        "What a chat did in one turn: its words, the tool calls it made and their output:\n{turn}\n\n---\n\nNotes the chat was given before that turn:\n{}\n\nWhich notes did the turn act on: it changed course, asked for a check, fixed or re-ran something, or told someone to, because of the note? Agreeing in words only does not count, nor does explaining why the note is wrong. Reply with JSON only: {{\"acted\": [the numbers of the notes acted on]}}",
        listed.join("\n")
    );
    let answer = match super::ledger::ask_model_costed(state, &prompt).await {
        Ok((answer, cost)) => {
            let ids: Vec<i64> = notes.iter().map(|(id, _)| *id).collect();
            if let Err(error) = write(state, move |db| ledger::judged_notes(db, &ids, cost)).await {
                tracing::warn!(chat, error = error.message, "the outcome judge's cost could not be kept");
            }
            answer
        }
        Err(error) => {
            tracing::warn!(chat, error, "whether a chat acted on its notes could not be read");
            return;
        }
    };
    let Some(answer) = reply_json(&answer) else { return };
    let acted: Vec<i64> = answer["acted"].as_array().into_iter().flatten()
        .filter_map(Value::as_u64)
        .filter_map(|n| notes.get((n as usize).checked_sub(1)?).map(|(id, _)| *id))
        .collect();
    if !acted.is_empty() {
        if let Err(error) = write(state, move |db| ledger::acted_notes(db, &acted)).await {
            tracing::warn!(chat, error = error.message, "a note's outcome could not be kept");
        }
    }
}

/// Close worker `worker`'s report gate: what its guards found, for the
/// report. A guard still checking is marked late, so its notes follow.
fn close(state: &WorkbenchState, worker: &str, gate: Gate) -> super::workers::Checked {
    let mut gates = state.watchers.gates.lock().unwrap();
    let mut running: Vec<String> = Vec::new();
    for ((session, id), name) in gate.pending {
        gates.late.insert((session, id, worker.to_string()), gate.opened);
        running.push(name);
    }
    running.sort();
    super::workers::Checked { notes: gate.notes, running, failed: gate.failed }
}

/// A run of `watcher` on `chat` that began at `started` ended, failed or
/// not: a report gate stops waiting for it, and it is no longer late.
fn finished_check(state: &WorkbenchState, watcher: &Watcher, chat: &str, started: Instant, failed: bool) {
    let key = (watcher.session.clone(), watcher.id.clone());
    let mut gates = state.watchers.gates.lock().unwrap();
    if let Some(gate) = gates.open.get_mut(chat).filter(|gate| started >= gate.opened) {
        if gate.pending.remove(&key).is_some() {
            if failed {
                gate.failed.push(watcher.id.clone());
            }
            gate.notify.notify_one();
        }
    }
    let late = (key.0, key.1, chat.to_string());
    if gates.late.get(&late).is_some_and(|opened| started >= *opened) {
        gates.late.remove(&late);
    }
}

/// Notes that need no interrupt. Each is kept (`ledger::sent_note`) so its
/// answer and outcome can be read, then sent as a message: a busy chat reads
/// it after its current tool call. A worker's go to its orchestrator, into
/// the report held for them when one is open. A note the chat dismissed is
/// not raised again on the same evidence.
async fn hold(state: &WorkbenchState, watcher: &Watcher, session: &Session, name: &str, started: Instant, notes: Vec<(String, String, Option<String>)>) {
    let chat = session.id.clone();
    let key = (watcher.session.clone(), watcher.id.clone());
    let who = format!("{}/{}", watcher.session, watcher.id);
    let mut fresh = Vec::new();
    for (k, text, quote) in notes {
        let k = format!("{who}:{k}");
        let (about, kk, q) = (chat.clone(), k.clone(), quote.clone());
        let dismissed = read(state, move |db| ledger::dismissed_before(db, &about, &kk, q.as_deref())).await.unwrap_or(false);
        if !dismissed {
            fresh.push((k, text, quote));
        }
    }
    let orchestrator = session.parent_session_id.clone().filter(|_| session.is_worker());
    let to = orchestrator.clone().unwrap_or_else(|| chat.clone());
    if orchestrator.is_some() {
        fresh = fresh.into_iter().map(|(k, text, quote)| (k, format!("Worker \"{name}\": {text}"), quote)).collect();
    }
    // The same note is sent once: one already sent under the same key is skipped.
    let mut new = Vec::new();
    for (k, text, quote) in fresh {
        let note = ledger::Note { chat: to.clone(), about: chat.clone(), key: k, text: text.clone(), watcher: who.clone(), quote };
        match write(state, move |db| ledger::sent_note(db, &note)).await {
            Ok(true) => new.push(text),
            Ok(false) => {}
            Err(error) => tracing::warn!(chat, error = error.message, "a watcher's note could not be kept"),
        }
    }
    if new.is_empty() {
        return;
    }
    if orchestrator.is_some() {
        let mut gates = state.watchers.gates.lock().unwrap();
        if let Some(gate) = gates.open.get_mut(&chat).filter(|gate| started >= gate.opened && gate.pending.contains_key(&key)) {
            gate.notes.extend(new);
            return;
        }
    }
    let line = match orchestrator {
        Some(_) => format!("Worker \"{name}\": {} notes", watcher.name),
        None => format!("{} notes", watcher.name),
    };
    let details = format!("- {}", new.join("\n- "));
    tell_chat(state, &to, format!("{line}\n\n{}", block(&details)), sent_by(watcher, line), When::AfterToolCall).await;
}

// --- One run ---------------------------------------------------------------------------------

/// How many failed runs in a row pause a watcher.
const FAILS_MOST: i64 = 3;

async fn run(state: &WorkbenchState, watcher: &Watcher, chat: &str, trigger: &str, reads: &[(String, String)], tree: &[String], started: Instant) {
    let project = match state.database().get_session(watcher.session.clone()).await {
        Ok(Some(owner)) => owner.project_id,
        _ => String::new(),
    };
    let mut result = json!({"warnings": [], "drift": [], "concerns": [], "entries": [], "asks": [], "refused": [], "doubts": []});
    let checked = if watcher.scribe {
        scribe(state, watcher, reads, tree, &mut result).await
    } else {
        let said = reads.first().map_or("", |(_, said)| said.as_str());
        check(state, watcher, chat, said, started, &mut result).await
    };
    let status = match checked {
        Ok(false) => "stopped",
        Ok(true) if ["warnings", "drift", "concerns"].iter().any(|kind| result[*kind].as_array().is_some_and(|list| !list.is_empty())) => "warned",
        Ok(true) => "quiet",
        Err(error) => {
            tracing::warn!(chat, watcher = watcher.id, error, "a watcher run failed");
            result["error"] = json!(error);
            // An account that cannot run the call is not the watcher failing:
            // it is not counted toward a pause, and the next run tries again.
            if ledger::account_failure(&error) { "unavailable" } else { "error" }
        }
    };
    finished_check(state, watcher, chat, started, status == "error" || status == "unavailable");
    let cost = result["cost"].as_f64().unwrap_or(0.0);
    let (session, id, chat, trigger) = (watcher.session.clone(), watcher.id.clone(), chat.to_string(), trigger.to_string());
    let error = result["error"].as_str().unwrap_or("").to_string();
    let stored = write(state, move |db| {
        db.execute(
            "INSERT INTO watcher_run (session, watcher, chat, at, trigger, status, result, project, cost) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params![session, id, chat, now(), trigger, status, result.to_string(), project, cost],
        ).map_err(|e| e.to_string())?;
        if status != "error" {
            return Ok(false);
        }
        // Failing every time, it would only spend: it pauses and says why.
        let failed: i64 = db.query_row(
            "SELECT COUNT(*) FROM (SELECT status FROM watcher_run WHERE session = ?1 AND watcher = ?2 ORDER BY seq DESC LIMIT ?3) WHERE status = 'error'",
            rusqlite::params![session, id, FAILS_MOST], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        if failed < FAILS_MOST {
            return Ok(false);
        }
        let reason = format!("Paused after {FAILS_MOST} failed runs in a row: {error}");
        db.execute(
            "UPDATE watcher SET paused = 1, config = json_set(config, '$.pausedReason', ?3) WHERE session = ?1 AND id = ?2",
            rusqlite::params![session, id, reason],
        ).map_err(|e| e.to_string())?;
        Ok(true)
    }).await;
    match stored {
        Ok(true) => state.watchers.send(Message::Reload),
        Ok(false) => {}
        Err(error) => tracing::warn!(error = error.message, "a watcher run could not be recorded"),
    }
}

/// How much of what a chat was asked a run reads.
const ASKED_MOST: usize = 8000;

/// What a chat was asked to do, as a watcher reads it: its open tasks, its
/// first request, and as many of the latest as fit in `ASKED_MOST`.
fn asked_lines(tasks: &[String], asks: &[String]) -> String {
    let clip = |text: &str, most: usize| -> String {
        if text.chars().count() <= most { text.to_string() } else { format!("{}…", text.chars().take(most).collect::<String>()) }
    };
    let mut lines: Vec<String> = tasks.to_vec();
    if let Some((first, rest)) = asks.split_first() {
        lines.push(format!("First request:\n{}", clip(first, ASKED_MOST / 4)));
        let mut room = ASKED_MOST.saturating_sub(lines.iter().map(String::len).sum());
        let mut latest = Vec::new();
        for ask in rest.iter().rev() {
            let ask = clip(ask, ASKED_MOST / 4);
            if ask.len() > room {
                break;
            }
            room -= ask.len();
            latest.push(ask);
        }
        if latest.len() < rest.len() {
            lines.push(format!("({} earlier requests left out)", rest.len() - latest.len()));
        }
        lines.extend(latest.into_iter().rev().map(|ask| format!("Then:\n{ask}")));
    }
    if lines.is_empty() { "(nothing yet)".into() } else { lines.join("\n\n") }
}

/// How long one run's model call may take before it counts as failed.
const CALL_MOST: Duration = Duration::from_secs(10 * 60);

/// Ask the watcher's model `prompt` in one call, on the account and model it
/// runs on: its reply and cost, or `None` when the user stopped the run.
async fn ask(state: &WorkbenchState, watcher: &Watcher, owner: &Session, prompt: &str) -> Result<Option<(String, f64)>, String> {
    let runs_on = if watcher.runs_on.is_object() { watcher.runs_on.clone() } else { runs_on_of(owner) };
    let text = |key: &str| runs_on[key].as_str().filter(|v| !v.is_empty()).map(str::to_string);
    let settings = crate::routes::commit_message::CommitMessageSettings {
        provider: text("provider").or_else(|| Some(owner.provider.clone())),
        profile: text("profileId"),
        model: text("model"),
        effort: text("effort"),
    };
    let key = (watcher.session.clone(), watcher.id.clone());
    let call = crate::routes::commit_message::ask_once(&settings, prompt, CALL_MOST);
    tokio::pin!(call);
    loop {
        tokio::select! {
            answer = &mut call => {
                return answer.map(|a| Some((a.text, a.cost))).map_err(|why| why.said().to_string());
            }
            _ = tokio::time::sleep(Duration::from_millis(200)) => {
                // Dropping the call stops the model's process.
                if state.watchers.stopping.lock().unwrap().remove(&key) {
                    return Ok(None);
                }
            }
        }
    }
}

/// How many facts and notes of its own memory a run is told.
const FACTS_MOST: usize = 60;
const THREADS_MOST: usize = 12;
/// How much of a chat's answer to a note is kept with it.
pub(super) const REPLY_MOST: usize = 1500;

/// What watcher `watcher` remembers of chat `chat`: the facts its earlier
/// runs checked, and each note it raised with what became of it.
async fn memory(state: &WorkbenchState, watcher: &Watcher, chat: &str) -> Result<String, String> {
    let (session, id, about) = (watcher.session.clone(), watcher.id.clone(), chat.to_string());
    let (facts, threads, others) = read(state, move |db| {
        let facts = ledger::facts(db, &session, &id, &about, FACTS_MOST)?;
        let threads = ledger::note_threads(db, &format!("{session}/{id}"), &about, THREADS_MOST)?;
        let others = ledger::others_notes(db, &format!("{session}/{id}"), &about, THREADS_MOST)?;
        Ok((facts, threads, others))
    }).await.map_err(|e| e.message)?;
    let mut text = String::from("What your earlier runs on this chat checked:\n");
    if facts.is_empty() {
        text.push_str("(nothing yet)\n");
    }
    for (claim, fact) in &facts {
        text.push_str(&format!("- {claim}: {fact}\n"));
    }
    text.push_str("\nNotes you raised before on this chat:\n");
    if threads.is_empty() {
        text.push_str("(none)\n");
    }
    note_lines(&mut text, &threads);
    text.push_str("\nNotes the other guards raised on this chat:\n");
    if others.is_empty() {
        text.push_str("(none)\n");
    }
    note_lines(&mut text, &others);
    text.push_str("\nDo not raise again a note the chat dismissed or answered unless the activity shows new evidence, and do not raise a point a note above already makes. A result that contradicts a fact above is worth a concern.");
    Ok(text)
}

/// `notes` as lines of `text`, each with its outcome and the chat's answer.
fn note_lines(text: &mut String, notes: &[Value]) {
    for note in notes {
        let outcome = match note["outcome"].as_str() {
            Some(outcome) => outcome.to_string(),
            None if note["sent"] == true => "sent".to_string(),
            None => "waiting".to_string(),
        };
        text.push_str(&format!("- #{} ({outcome}) {}\n", note["id"], note["text"].as_str().unwrap_or("")));
        if let Some(reason) = note["reason"].as_str() {
            text.push_str(&format!("  Dismissed because: {reason}\n"));
        }
        if let Some(reply) = note["reply"].as_str() {
            text.push_str(&format!("  The chat answered: \"{reply}\"\n"));
        }
    }
}

/// The ledger as a watcher reads it: each entry in one short line, so the
/// prompt stays small and the same between runs.
fn short_ledger(found: &[(ledger::Topic, Vec<Value>)]) -> String {
    let lines: Vec<String> = found.iter()
        .flat_map(|(topic, entries)| entries.iter().map(move |entry| format!("[{}] {}", topic.slug, ledger::watcher_line(entry))))
        .collect();
    format!(
        "Ledger (topics: {}):\n{}",
        found.iter().map(|(t, _)| t.slug.as_str()).collect::<Vec<_>>().join(", "),
        if lines.is_empty() { "(empty)".to_string() } else { lines.join("\n") },
    )
}

/// The entries `activity` cites by number (`#12`), with every field.
fn cited_entries(found: &[(ledger::Topic, Vec<Value>)], activity: &str) -> String {
    let cited: std::collections::HashSet<i64> = activity.split('#').skip(1)
        .filter_map(|rest| rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
        .collect();
    let lines: Vec<String> = found.iter()
        .flat_map(|(topic, entries)| entries.iter()
            .filter(|entry| entry["id"].as_i64().is_some_and(|id| cited.contains(&id)))
            .map(move |entry| format!("[{}] {}", topic.slug, ledger::summary_line(entry))))
        .collect();
    format!("Entries the activity cites, in full:\n{}", if lines.is_empty() { "(none)".to_string() } else { lines.join("\n") })
}

/// One run; `false` when the user stopped it.
async fn check(state: &WorkbenchState, watcher: &Watcher, chat: &str, said: &str, started: Instant, result: &mut Value) -> Result<bool, String> {
    let session = state.database().get_session(chat.to_string()).await?.ok_or_else(|| format!("{chat} has been removed"))?;
    let found = sections(state, &session).await.map_err(|e| e.message)?;
    let asks = state.database().asks(session.id.clone()).await?;
    let id = session.id.clone();
    let tasks = state.database().read_tasks(move |store| crate::workbench::tasks::open_asks(store.connection(), &id)).await?;
    let name = crate::workbench::chat_name::name_session(&session);
    let remembered = if watcher.guard { format!("\n\n{}", memory(state, watcher, chat).await?) } else { String::new() };
    let said = if said.trim().is_empty() { "(nothing new)" } else { said };
    // The ledger comes first and then the activity: every watcher of the
    // chat shares the ledger as a prefix, the guards checking one stop share
    // the activity too, and the provider's prompt cache reads them once.
    let prompt = format!(
        "{}\n\n---\n\nThe chat \"{name}\"'s new activity:\n{said}\n\n{}\n\n---\n\n{}\n\n{}\n\nWhat the chat was asked to do:\n{}{remembered}\n",
        short_ledger(&found),
        cited_entries(&found, said),
        watcher.prompt,
        reply_shape(&watcher.returns),
        asked_lines(&tasks, &asks),
    );
    result["prompt"] = json!(prompt);
    let Some((reply, cost)) = ask(state, watcher, &session, &prompt).await? else { return Ok(false) };
    result["cost"] = json!(cost);
    let mut reply = reply_json(&reply).ok_or_else(|| "the watcher's reply was not JSON".to_string())?;
    // What it checked joins its coverage log of this chat.
    let checked: Vec<(String, String)> = reply["checked"].as_array().into_iter().flatten()
        .filter_map(|c| Some((c["claim"].as_str()?.trim().to_string(), c["fact"].as_str()?.trim().to_string())))
        .filter(|(claim, fact)| !claim.is_empty() && !fact.is_empty())
        .collect();
    if watcher.guard && !checked.is_empty() {
        let (owner, id, about) = (watcher.session.clone(), watcher.id.clone(), chat.to_string());
        write(state, move |db| ledger::keep_facts(db, &owner, &id, &about, &checked)).await.map_err(|e| e.message)?;
    }
    // A kind the watcher does not return is dropped, whatever it wrote.
    for kind in KINDS {
        if !watcher.returns.iter().any(|r| r == kind) {
            reply[kind] = json!([]);
        }
    }
    let orchestrator = session.parent_session_id.clone();
    let label = watcher.name.clone();

    // Each note with the key that tells a repeat of it from a new one.
    let mut keyed: Vec<(String, String, Option<String>)> = Vec::new();
    // Warnings cite an entry; a chat mid-turn is interrupted.
    let mut warned = Vec::new();
    for warning in reply["warnings"].as_array().into_iter().flatten() {
        let Some(entry) = warning["entry"].as_i64() else { continue };
        let slug = warning["topic"].as_str()
            .filter(|slug| found.iter().any(|(t, _)| t.slug == *slug))
            .map(str::to_string)
            .or_else(|| found.iter().find(|(_, es)| es.iter().any(|e| e["id"] == json!(entry))).map(|(t, _)| t.slug.clone()));
        let Some(slug) = slug else { continue };
        let text = warning["text"].as_str().unwrap_or("").trim().to_string();
        warned.push(format!("#{entry} ({slug}): {text}"));
        keyed.push((format!("repeat:{slug}#{entry}"), format!("{label}: repeats #{entry} ({slug}): {text}"), None));
        result["warnings"].as_array_mut().unwrap().push(json!({"entry": entry, "topic": slug, "text": text}));
    }
    let mut drifted = Vec::new();
    for drift in reply["drift"].as_array().into_iter().flatten() {
        let line = drift["asked"].as_str().unwrap_or("").trim().to_string();
        let text = drift["text"].as_str().unwrap_or("").trim().to_string();
        drifted.push(format!("You were asked: \"{line}\". {text}"));
        keyed.push((format!("drift:{line}"), format!("{label}: drift from \"{line}\": {text}"), Some(line.clone())));
        result["drift"].as_array_mut().unwrap().push(json!({"asked": line, "text": text}));
    }
    let mut concerned = Vec::new();
    let mut urgent = false;
    for concern in reply["concerns"].as_array().into_iter().flatten() {
        let quote = concern["quote"].as_str().unwrap_or("").trim().to_string();
        let text = concern["text"].as_str().unwrap_or("").trim().to_string();
        if text.is_empty() {
            continue;
        }
        urgent |= concern["urgent"] == true;
        let said = if quote.is_empty() { text.clone() } else { format!("\"{quote}\": {text}") };
        keyed.push((
            format!("concern:{}", if quote.is_empty() { &text } else { &quote }),
            format!("{label}: {said}"),
            Some(quote.clone()).filter(|q| !q.is_empty()),
        ));
        concerned.push(said);
        result["concerns"].as_array_mut().unwrap().push(json!({"quote": quote, "text": text}));
    }
    // An urgent concern interrupts the turn. A repeat or drift while the chat
    // is in a turn goes in after its current tool call, with the concerns.
    // Everything else is sent as notes (`hold`).
    let mid_turn = state.registry.mid_turn(chat).await.unwrap_or(false);
    let now_needed = urgent || (mid_turn && (!warned.is_empty() || !drifted.is_empty()));
    let asks: Vec<String> = reply["asks"].as_array().into_iter().flatten().filter_map(Value::as_str)
        .map(str::trim).filter(|a| !a.is_empty()).map(str::to_string).collect();
    if watcher.guard {
        // A guard's questions wait like its other notes.
        keyed.extend(asks.iter().map(|ask| (format!("ask:{ask}"), format!("{label} asks: {ask}"), None)));
    }
    if !now_needed {
        hold(state, watcher, &session, &name, started, keyed).await;
    } else if !warned.is_empty() || !drifted.is_empty() || !concerned.is_empty() {
        let mut body = Vec::new();
        if !warned.is_empty() {
            body.push(format!("This repeats work the ledger already holds:\n{}", warned.join("\n")));
        }
        if !drifted.is_empty() {
            body.push(format!("This works against what you were asked to do:\n{}", drifted.join("\n")));
        }
        if !concerned.is_empty() {
            body.push(concerned.join("\n"));
        }
        body.push("Stop and reconsider. If you are sure, say why in the ledger (`atelier tool ledger contest` with evidence, or a `decided` entry) before going on.".into());
        let cited: Vec<String> = result["warnings"].as_array().unwrap().iter().map(|w| format!("#{}", w["entry"])).collect();
        let what = if !cited.is_empty() {
            format!("repeats {}", cited.join(", "))
        } else if !drifted.is_empty() {
            "drift".to_string()
        } else {
            "check this".to_string()
        };
        let line = format!("{label}: {what}");
        let message = format!("{line}\n\n{}", block(&body.join("\n\n")));
        let when = if urgent { When::Urgent } else { When::AfterToolCall };
        tell_chat(state, chat, message, sent_by(watcher, line.clone()), when).await;
        if let Some(orchestrator) = orchestrator.as_ref().filter(|_| session.is_worker()) {
            let all: Vec<&str> = warned.iter().chain(&drifted).chain(&concerned).map(String::as_str).collect();
            let details = format!("Worker \"{name}\" ({chat}) was told by {label}:\n{}", all.join("\n"));
            let line = format!("Worker \"{name}\": {label}: {what}");
            tell_chat(state, orchestrator, format!("{line}\n\n{}", block(details.trim())), sent_by(watcher, line), When::AfterToolCall).await;
        }
    }
    let asks_now = if !watcher.guard || now_needed { asks } else { Vec::new() };
    for ask in asks_now {
        tell_chat(state, chat, format!("{label} asks\n\n{}", block(&ask)), sent_by(watcher, format!("{label} asks")), When::AfterToolCall).await;
    }
    Ok(true)
}

/// The Scribe's reply shape: entries, each with its chat and topic, and the
/// entries whose evidence it doubts.
fn scribe_shape() -> String {
    format!(
        "Reply with JSON only, in this shape:\n{{\"entries\": [ENTRY], \"doubts\": [{{\"topic\": \"slug\", \"entry\": N, \"reason\": \"why its evidence is wrong\"}}]}}\nLeave a list empty when you have nothing for it. Each ENTRY also has \"chat\": the name of the chat it came from, and \"topic\": one of that chat's topics. {}",
        entry_types()
    )
}

/// One Scribe run over `reads`, each chat of the tree with its new activity:
/// it records entries under the chat and topic each names, marks the
/// entries it doubts for review, and asks each chat of `tree` that is not
/// mid-turn one question about its attempts recorded without a reason.
async fn scribe(state: &WorkbenchState, watcher: &Watcher, reads: &[(String, String)], tree: &[String], result: &mut Value) -> Result<bool, String> {
    let owner = state.database().get_session(watcher.session.clone()).await?.ok_or_else(|| format!("{} has been removed", watcher.session))?;
    // Each chat read: its id, name and topics with their entries.
    let mut chats = Vec::new();
    // The folder each chat works in, where its entries are judged.
    let mut folders = std::collections::HashMap::new();
    for (chat, said) in reads {
        let Some(session) = state.database().get_session(chat.clone()).await? else { continue };
        folders.insert(chat.clone(), session.cwd.clone());
        let found = sections(state, &session).await.map_err(|e| e.message)?;
        chats.push((chat.clone(), crate::workbench::chat_name::name_session(&session), found, said.clone()));
    }
    let mut topics: Vec<(ledger::Topic, Vec<Value>)> = Vec::new();
    for (_, _, found, _) in &chats {
        for (topic, entries) in found {
            if !topics.iter().any(|(t, _)| t.slug == topic.slug) {
                topics.push((topic.clone(), entries.clone()));
            }
        }
    }
    if !chats.is_empty() {
        let activity: Vec<String> = chats.iter()
            .map(|(_, name, _, said)| format!("The chat \"{name}\"'s new activity:\n{said}"))
            .collect();
        let each: Vec<String> = chats.iter()
            .map(|(_, name, found, _)| format!("- \"{name}\": {}", found.iter().map(|(t, _)| t.slug.as_str()).collect::<Vec<_>>().join(", ")))
            .collect();
        let activity = activity.join("\n\n");
        // The same order as a guard's prompt: the ledger, then the activity.
        let prompt = format!(
            "{}\n\n---\n\n{activity}\n\n{}\n\n---\n\n{}\n\n{}\n\nEach chat's topics:\n{}\n",
            short_ledger(&topics),
            cited_entries(&topics, &activity),
            watcher.prompt,
            scribe_shape(),
            each.join("\n"),
        );
        result["prompt"] = json!(prompt);
        let Some((reply, cost)) = ask(state, watcher, &owner, &prompt).await? else { return Ok(false) };
        result["cost"] = json!(cost);
        let reply = reply_json(&reply).ok_or_else(|| "the watcher's reply was not JSON".to_string())?;
        for mut entry in reply["entries"].as_array().cloned().unwrap_or_default() {
            let named = entry.as_object_mut().and_then(|fields| fields.remove("chat")).and_then(|c| c.as_str().map(str::to_string));
            let wanted = entry.as_object_mut().and_then(|fields| fields.remove("topic")).and_then(|t| t.as_str().map(str::to_string));
            // The chat it names, or the one chat read.
            let from = chats.iter().find(|(id, name, _, _)| named.as_deref().is_some_and(|n| n == name || n == id))
                .or_else(|| (chats.len() == 1).then(|| &chats[0]));
            let Some((chat, name, found, _)) = from else {
                result["refused"].as_array_mut().unwrap().push(json!(format!("an entry names no chat of this tree: {}", named.unwrap_or_default())));
                continue;
            };
            let topic = match wanted.as_deref() {
                Some(slug) => found.iter().find(|(t, _)| t.slug == slug).map(|(t, _)| t.clone()),
                None => found.first().map(|(t, _)| t.clone()),
            };
            let Some(topic) = topic else {
                let slug = wanted.unwrap_or_else(|| "(none)".into());
                result["refused"].as_array_mut().unwrap()
                    .push(json!(format!("{slug} is not a topic of \"{name}\"; the entry was not recorded")));
                continue;
            };
            let made_in = folders.get(chat).filter(|cwd| !cwd.is_empty()).cloned().unwrap_or_else(|| topic.path.clone());
            let folder = std::path::PathBuf::from(&made_in);
            entry = tokio::task::spawn_blocking(move || { ledger::resolve_commits(&folder, &mut entry); entry }).await.map_err(|e| e.to_string())?;
            let (kept, by) = (topic.clone(), chat.clone());
            match write(state, move |db| ledger::add(db, &kept, Some(&by), &made_in, entry)).await {
                Ok(row) => {
                    let number = row.number;
                    let shown = presented(topic.clone(), vec![row]).await.pop().unwrap_or_default();
                    result["entries"].as_array_mut().unwrap().push(json!({"topic": topic.slug, "id": shown["id"], "chat": chat}));
                    if shown["status"] == "unexplained" {
                        let kept = topic.clone();
                        write(state, move |db| ledger::ask_later(db, &kept, number)).await.map_err(|e| e.message)?;
                    }
                }
                Err(error) => {
                    tracing::warn!(chat, error = error.message, "the scribe's entry was refused");
                    result["refused"].as_array_mut().unwrap().push(json!(error.message));
                }
            }
        }
        // A doubt marks the entry; nobody is messaged (§5).
        for doubt in reply["doubts"].as_array().into_iter().flatten() {
            let (Some(slug), Some(number)) = (doubt["topic"].as_str(), doubt["entry"].as_i64()) else { continue };
            let reason = doubt["reason"].as_str().unwrap_or("").trim().to_string();
            let Some((topic, _)) = topics.iter().find(|(t, _)| t.slug == slug).cloned() else { continue };
            if reason.is_empty() {
                continue;
            }
            let why = reason.clone();
            if write(state, move |db| ledger::doubt(db, &topic, number, &why)).await.map_err(|e| e.message)? {
                result["doubts"].as_array_mut().unwrap().push(json!({"topic": slug, "entry": number, "reason": reason}));
            }
        }
    }
    // One question per chat, only once its attempt is over, never twice.
    let mut asked: Vec<&String> = tree.iter().collect();
    for (chat, _, _, _) in &chats {
        if !asked.contains(&chat) {
            asked.push(chat);
        }
    }
    for chat in asked {
        if state.registry.mid_turn(chat).await.unwrap_or(false) {
            continue;
        }
        let id = chat.clone();
        let attempts = write(state, move |db| ledger::take_unexplained(db, &id)).await.map_err(|e| e.message)?;
        if attempts.is_empty() {
            continue;
        }
        let numbers: Vec<String> = attempts.iter().map(|(_, n, _)| format!("#{n}")).collect();
        let named = match numbers.as_slice() {
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
            [] => String::new(),
        };
        let line = format!("Ledger: why did {named} fail?");
        let mut body: Vec<String> = attempts.iter()
            .map(|(slug, n, title)| format!("#{n} in {slug}, \"{title}\", was dropped without a reason. Record why with: atelier tool ledger explain {slug} {n}"))
            .collect();
        body.push("Why did each outcome differ from what you expected? Find the technical cause with evidence (a profile, a measurement, a log), then record it.".into());
        result["asks"].as_array_mut().unwrap().push(json!({"chat": chat, "entries": numbers}));
        tell_chat(state, chat, format!("{line}\n\n{}", block(&body.join("\n"))), sent_by(watcher, line.clone()), When::AfterToolCall).await;
    }
    Ok(true)
}

#[cfg(test)]
mod fill_tests {
    use super::*;

    #[test]
    fn watchers_and_presets_saved_before_reply_kinds_and_cooldown_get_them_once() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        ledger::ensure_schema(&db).unwrap();
        let old = |events: &str| json!({"name": "x", "prompt": "p", "triggers": {"events": [events], "intervalSeconds": 600, "toolCalls": 30}}).to_string();
        db.execute("INSERT INTO watcher (session, id, config, created_at) VALUES ('a', 'scribe', ?1, 'now')", [old("turn-end")]).unwrap();
        db.execute("INSERT INTO watcher (session, id, config, created_at) VALUES ('a', 'api-guard', ?1, 'now')", [old("turn-end")]).unwrap();
        db.execute("INSERT INTO watcher_preset (scope_key, id, preset) VALUES ('install', 'scribe', ?1)", [old("compaction")]).unwrap();
        let kept = json!({"name": "y", "prompt": "p", "returns": ["drift"], "triggers": {"events": [], "cooldownSeconds": 60}}).to_string();
        db.execute("INSERT INTO watcher (session, id, config, created_at) VALUES ('a', 'mine', ?1, 'now')", [kept.clone()]).unwrap();

        assert_eq!(fill_rows(&db).unwrap(), 3);
        let config = |table: &str, column: &str, id: &str| -> Value {
            let text: String = db.query_row(&format!("SELECT {column} FROM {table} WHERE id = ?1"), [id], |row| row.get(0)).unwrap();
            serde_json::from_str(&text).unwrap()
        };
        let scribe = config("watcher", "config", "scribe");
        assert_eq!(scribe["returns"], json!(["entries", "asks"]));
        assert_eq!(scribe["triggers"]["cooldownSeconds"], 300);
        assert_eq!(scribe["triggers"]["toolCalls"], 30, "the user's own triggers changed");
        let custom = config("watcher", "config", "api-guard");
        assert_eq!(custom["returns"], json!(KINDS));
        assert_eq!(custom["triggers"]["cooldownSeconds"], COOLDOWN);
        assert_eq!(config("watcher_preset", "preset", "scribe")["returns"], json!(["entries", "asks"]));
        assert_eq!(config("watcher", "config", "mine").to_string(), kept, "a watcher that had both was changed");
        assert_eq!(fill_rows(&db).unwrap(), 0, "a second fill changed rows again");
    }

    /// The scribe's triggers as first built in: every event, every ten
    /// minutes and every 30 tool calls (fb760eda), given a cooldown later.
    fn first_scribe() -> Value {
        json!({"events": ["turn-end", "compaction", "worker-report"], "intervalSeconds": 600, "toolCalls": 30, "cooldownSeconds": 300})
    }

    #[test]
    fn a_built_in_watcher_left_on_an_old_default_is_reset_and_an_edited_one_is_kept() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        ledger::ensure_schema(&db).unwrap();
        let scribe = built_in().into_iter().find(|b| b["id"] == "scribe").unwrap();
        let mut old = scribe.clone();
        old["triggers"] = first_scribe();
        db.execute("INSERT INTO watcher (session, id, config, created_at) VALUES ('a', 'scribe', ?1, 'now')", [old.to_string()]).unwrap();
        let mut edited = scribe.clone();
        edited["triggers"] = first_scribe();
        edited["triggers"]["toolCalls"] = json!(12);
        db.execute("INSERT INTO watcher (session, id, config, created_at) VALUES ('b', 'scribe', ?1, 'now')", [edited.to_string()]).unwrap();

        fill_rows(&db).unwrap();
        let config = |session: &str| -> Value {
            let text: String = db.query_row("SELECT config FROM watcher WHERE session = ?1 AND id = 'scribe'", [session], |row| row.get(0)).unwrap();
            serde_json::from_str(&text).unwrap()
        };
        assert_eq!(config("a")["triggers"], scribe["triggers"], "a scribe left on its first default kept the old triggers");
        assert_eq!(config("b")["triggers"]["toolCalls"], 12, "a scribe the user edited was reset");
    }
}

//! Chats working as a team (docs/designs/team-chats.md).
//!
//! - `send`: any chat messages any other chat, in any project, through
//!   `tell_chat`, the path worker messages and reports take.
//! - `who`: the other chats of the caller's project that are active, with
//!   the files each edited recently.
//! - `reload`: reload guidance and tools for the calling chat.
//! - Edit notes: when a chat edits a file another active chat of its project
//!   edited recently, both are told. A note never interrupts a turn and never
//!   wakes a chat: it is steered into a running turn, or queued for the chat's
//!   next message (`WorkbenchRegistry::note`).
//!
//! The edit index lives in memory only, bounded by time and size, and is fed
//! by the event stream `workers::watch` already reads, so it costs no
//! subscriber, no table and no write. A finished edit costs one session read;
//! a note costs one more for each chat it might go to.

use super::tell::{asking, from, tell_chat, Delivery, When};
use super::{ApiError, WorkbenchState};
use crate::workbench::actor::StoreUpdate;
use crate::workbench::metadata::{added_by_atelier, CHAT_MESSAGE};
use crate::workbench::protocol::{Command, CommandKind, EventKind};
use crate::workbench::store::Session;
use axum::{extract::State, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// How long an edit counts as recent, for notes and for `who`.
const RECENT: Duration = Duration::from_secs(30 * 60);
/// How long a chat counts as active after its last turn, for `who` and the
/// note that a chat started editing in a folder.
const ACTIVE: Duration = Duration::from_secs(2 * 60 * 60);
/// How many messages one chat may send one other chat in `FLOOD_WINDOW`.
const FLOOD_LIMIT: usize = 10;
const FLOOD_WINDOW: Duration = Duration::from_secs(10 * 60);
/// The most edits kept per chat, and tool calls waiting for their result.
const EDITS_PER_CHAT: usize = 50;
const PENDING_CALLS: usize = 256;
/// The most files `who` lists for one chat.
const WHO_FILES: usize = 20;
/// An edit reported longer ago than this is history being replayed, not news.
const NEWS: Duration = Duration::from_secs(5 * 60);

#[derive(Deserialize)]
pub(super) struct Ask {
    action: String,
    /// The chat asking.
    session: String,
    to: Option<String>,
    text: Option<String>,
    /// Interrupt a busy chat instead of waiting for its turn to end.
    #[serde(default)]
    urgent: bool,
    /// Wait for the end of a busy chat's turn instead of going in after its
    /// current tool call.
    #[serde(default)]
    queue: bool,
    /// The message this one answers.
    #[serde(rename = "replyTo")]
    reply_to: Option<String>,
    /// `who`: every chat of the project, not only the active ones.
    #[serde(default)]
    all: bool,
}

pub(super) async fn act(State(state): State<WorkbenchState>, Json(ask): Json<Ask>) -> Result<Json<Value>, ApiError> {
    let caller = chat(&state, &ask.session).await?;
    match ask.action.as_str() {
        "send" => send(&state, &caller, &ask).await,
        "who" => who(&state, &caller, ask.all).await,
        "reload" => {
            if ask.to.is_some() {
                return Err("An agent can reload only its own chat.".to_owned().into());
            }
            let command = Command {
                kind: CommandKind::SessionReload,
                fields: serde_json::Map::from_iter([("sessionId".into(), json!(caller.id))]),
            };
            Ok(Json(state.registry().execute(&command).await?))
        }
        other => Err(format!("Unknown chat action {other}. Use send, who or reload.").into()),
    }
}

async fn chat(state: &WorkbenchState, id: &str) -> Result<Session, ApiError> {
    state
        .database()
        .get_session(id.to_string())
        .await?
        .ok_or_else(|| ApiError::from(format!("@chat:{id}: chat not found.")))
}

/// What the chats of this process did together, kept in memory.
#[derive(Default)]
pub(crate) struct Board {
    /// Recent finished edits by project and path relative to the editing
    /// chat's folder.
    edits: HashMap<(String, String), Vec<Edit>>,
    /// Each chat's recent edits, newest last, for `who`.
    by_chat: HashMap<String, VecDeque<(String, Instant)>>,
    /// Edit tool calls started and not yet finished: their absolute paths.
    pending: HashMap<(String, String), Vec<String>>,
    /// When a pair of chats was last told about a file (pair sorted).
    noted: HashMap<(String, String, String), Instant>,
    /// When each chat started editing in each folder.
    started: HashMap<(String, String), Instant>,
    /// When each chat last messaged each other chat.
    sent: HashMap<(String, String), VecDeque<Instant>>,
    /// Records since the last sweep of old entries.
    since_sweep: usize,
}

#[derive(Clone)]
struct Edit {
    session: String,
    title: String,
    cwd: String,
    at: Instant,
}

impl Board {
    /// Drop what is too old to matter, every so many records, so the board
    /// stays as small as the work going on.
    fn sweep(&mut self, now: Instant) {
        self.since_sweep += 1;
        if self.since_sweep < 64 {
            return;
        }
        self.since_sweep = 0;
        let fresh = |at: &Instant| now.duration_since(*at) < RECENT;
        self.edits.retain(|_, edits| {
            edits.retain(|edit| fresh(&edit.at));
            !edits.is_empty()
        });
        self.by_chat.retain(|_, edits| {
            edits.retain(|(_, at)| fresh(at));
            !edits.is_empty()
        });
        self.noted.retain(|_, at| now.duration_since(*at) < ACTIVE * 3);
        self.started.retain(|_, at| now.duration_since(*at) < ACTIVE);
        self.sent.retain(|_, times| {
            times.retain(|at| now.duration_since(*at) < FLOOD_WINDOW);
            !times.is_empty()
        });
    }

    /// Whether `from` may send `to` another message now; counts it if so.
    fn may_send(&mut self, from: &str, to: &str) -> bool {
        let now = Instant::now();
        let times = self.sent.entry((from.to_string(), to.to_string())).or_default();
        while times.front().is_some_and(|at| now.duration_since(*at) >= FLOOD_WINDOW) {
            times.pop_front();
        }
        if times.len() >= FLOOD_LIMIT {
            return false;
        }
        times.push_back(now);
        true
    }

    /// The files chat `id` edited recently, newest first, without repeats.
    fn files_of(&self, id: &str) -> Vec<String> {
        let now = Instant::now();
        let mut files: Vec<String> = Vec::new();
        for (path, at) in self.by_chat.get(id).into_iter().flatten().rev() {
            if now.duration_since(*at) >= RECENT || files.len() >= WHO_FILES {
                break;
            }
            if !files.contains(path) {
                files.push(path.clone());
            }
        }
        files
    }
}

// ---- Messages ----

async fn send(state: &WorkbenchState, sender: &Session, ask: &Ask) -> Result<Json<Value>, ApiError> {
    let to = ask.to.as_deref().map(str::trim).filter(|to| !to.is_empty());
    let to = to.ok_or_else(|| ApiError::from("name the chat to message".to_string()))?;
    let text = ask.text.as_deref().map(str::trim).filter(|text| !text.is_empty());
    let text = text.ok_or_else(|| ApiError::from("the message is empty".to_string()))?;
    if to == sender.id {
        return Err("a chat cannot message itself".to_string().into());
    }
    let target = chat(state, to).await?;
    if !state.team().lock().unwrap().may_send(&sender.id, &target.id) {
        return Err(format!(
            "too many messages to {} in the last {} minutes; wait for its answer",
            target.id,
            FLOOD_WINDOW.as_secs() / 60
        )
        .into());
    }
    let name = crate::workbench::chat_name::name_session(sender);
    let id = format!("m-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let label = match ask.reply_to {
        Some(_) => format!("Reply from chat \"{name}\""),
        None => format!("Message from chat \"{name}\""),
    };
    let replying = ask.reply_to.as_deref().map(|asked| format!(", replying to {asked}")).unwrap_or_default();
    let block = added_by_atelier(
        CHAT_MESSAGE,
        &format!(
            "From chat \"{name}\" ({}), message {id}{replying}:\n\n{text}\n\nReply with: atelier tool chat send {} --reply-to {id}",
            sender.id, sender.id
        ),
    );
    // A busy chat reads the message after its current tool call, unless the
    // sender says it is urgent (interrupt) or asks to queue it (turn end).
    let when = When::chosen(ask.urgent, ask.queue)?;
    let delivery = tell_chat(state, &target.id, format!("{label}\n\n{block}"), asking("chat", label), when).await;
    state.publish_external_sessions().await;
    Ok(Json(match delivery {
        Delivery::Sent => json!({"ok": true, "to": target.id, "messageId": id, "delivery": "sent"}),
        Delivery::AfterToolCall => json!({
            "ok": true, "to": target.id, "messageId": id, "delivery": "afterToolCall",
            "note": "It is in a turn; it reads your message after its current tool call.",
        }),
        Delivery::Interrupted => json!({
            "ok": true, "to": target.id, "messageId": id, "delivery": "interrupted",
            "note": "Its turn was interrupted; it reads your message next.",
        }),
        Delivery::Queued(queued) => json!({
            "ok": true, "to": target.id, "messageId": id, "delivery": "queued", "queuedId": queued,
            "note": "It is in a turn or waits for the user; it reads your message after that.",
        }),
        Delivery::Stopped(queued, level) => json!({
            "ok": true, "to": target.id, "messageId": id, "delivery": "stopped", "queuedId": queued,
            "note": format!("Its account reached its usage stop level of {level}%; it reads your message once the stop lifts."),
        }),
        Delivery::Unanswered => json!({
            "ok": true, "to": target.id, "delivery": "unanswered",
            "note": "Not sent again: it has the same message and has not answered it yet.",
        }),
    }))
}

// ---- Who ----

/// Whether a chat has stopped being part of the team for now: stopped by
/// the user, or failed.
fn gone(session: &Session) -> bool {
    matches!(session.state.as_str(), "stopped" | "errored")
}

fn recently_active(session: &Session) -> bool {
    if crate::workbench::status::is_mid_turn(&session.state) {
        return true;
    }
    chrono::DateTime::parse_from_rfc3339(&session.last_active_at).is_ok_and(|at| {
        chrono::Utc::now().signed_duration_since(at).to_std().is_ok_and(|since| since < ACTIVE)
    })
}

async fn who(state: &WorkbenchState, caller: &Session, all: bool) -> Result<Json<Value>, ApiError> {
    let sessions = state.database().list_sessions(Some(caller.project_id.clone())).await?;
    let board = state.team().lock().unwrap();
    let chats: Vec<Value> = sessions
        .iter()
        .filter(|session| session.id != caller.id && !session.is_watcher_chat())
        .filter(|session| all || (!gone(session) && recently_active(session)))
        .map(|session| {
            json!({
                "id": session.id,
                "title": crate::workbench::chat_name::name_session(session),
                "state": session.state,
                "provider": session.provider,
                "cwd": session.cwd,
                "sameFolder": session.cwd == caller.cwd,
                "worker": session.is_worker(),
                "parent": session.parent_session_id,
                "lastActiveAt": session.last_active_at,
                "files": board.files_of(&session.id),
            })
        })
        .collect();
    Ok(Json(json!({"you": {"id": caller.id, "cwd": caller.cwd}, "chats": chats})))
}

// ---- Edit notes ----

/// Read one event for the edit index. Called for every event the server
/// stores, so everything but a finished edit returns at once.
pub(super) fn observe(state: &WorkbenchState, update: &StoreUpdate) {
    if update.batch_from.is_some() {
        return;
    }
    let fields = &update.event.fields;
    match update.event.kind {
        EventKind::ToolStarted => {
            let kind = fields.get("acpKind").and_then(Value::as_str).unwrap_or_default();
            if !matches!(kind, "edit" | "delete" | "move") {
                return;
            }
            let Some(call) = fields.get("toolCallId").and_then(Value::as_str) else { return };
            let mut paths: Vec<String> = fields
                .get("locations")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|location| location["path"].as_str().map(str::to_string))
                .collect();
            if paths.is_empty() {
                let input = fields.get("input");
                let path = input.and_then(|input| input["file_path"].as_str().or_else(|| input["path"].as_str()));
                paths.extend(path.map(str::to_string));
            }
            if paths.is_empty() {
                return;
            }
            let mut board = state.team().lock().unwrap();
            if board.pending.len() >= PENDING_CALLS {
                // Calls whose result never came: start over rather than grow.
                board.pending.clear();
            }
            board.pending.insert((update.session_id.clone(), call.to_string()), paths);
        }
        EventKind::ToolCompleted => {
            let Some(call) = fields.get("toolCallId").and_then(Value::as_str) else { return };
            let key = (update.session_id.clone(), call.to_string());
            let Some(paths) = state.team().lock().unwrap().pending.remove(&key) else { return };
            if fields.get("ok").and_then(Value::as_bool) != Some(true) || !is_news(fields) {
                return;
            }
            let state = state.clone();
            let session = update.session_id.clone();
            tokio::spawn(async move { edited(&state, &session, paths).await });
        }
        _ => {}
    }
}

fn is_news(fields: &serde_json::Map<String, Value>) -> bool {
    let Some(at) = fields.get("at").and_then(Value::as_str) else { return true };
    chrono::DateTime::parse_from_rfc3339(at).map_or(true, |at| {
        chrono::Utc::now().signed_duration_since(at).to_std().map_or(true, |since| since < NEWS)
    })
}

/// A note for one chat, and what it is about.
struct Note {
    to: String,
    text: String,
    label: String,
}

/// Chat `id` finished editing `paths`: record it, and tell the chats it
/// overlaps with.
async fn edited(state: &WorkbenchState, id: &str, paths: Vec<String>) {
    let Ok(Some(editor)) = state.database().get_session(id.to_string()).await else { return };
    if editor.is_watcher_chat() {
        return;
    }
    let title = crate::workbench::chat_name::name_session(&editor);
    let now = Instant::now();
    let mut notes = Vec::new();
    let first_here;
    {
        let mut board = state.team().lock().unwrap();
        board.sweep(now);
        let started = (editor.id.clone(), editor.cwd.clone());
        first_here = board.started.get(&started).is_none_or(|at| now.duration_since(*at) >= ACTIVE);
        board.started.insert(started, now);
        for path in &paths {
            let relative = relative(&editor.cwd, path);
            let key = (editor.project_id.clone(), relative.clone());
            let others: Vec<Edit> = {
                let edits = board.edits.entry(key).or_default();
                edits.retain(|edit| now.duration_since(edit.at) < RECENT);
                let others = latest_by_chat(edits, &editor.id);
                edits.retain(|edit| edit.session != editor.id);
                edits.push(Edit { session: editor.id.clone(), title: title.clone(), cwd: editor.cwd.clone(), at: now });
                others
            };
            let mine = board.by_chat.entry(editor.id.clone()).or_default();
            mine.push_back((relative.clone(), now));
            while mine.len() > EDITS_PER_CHAT {
                mine.pop_front();
            }
            for other in others {
                let pair = pair_key(&editor.id, &other.session, &relative);
                let same_folder = other.cwd == editor.cwd;
                let due = match board.noted.get(&pair) {
                    None => true,
                    // Across worktrees: once per file for the pair.
                    Some(_) if !same_folder => false,
                    // In one folder: again once the other chat edited it
                    // since they were last told, so the edits interleave.
                    Some(told) => other.at > *told,
                };
                if !due {
                    continue;
                }
                board.noted.insert(pair, now);
                notes.push((other.session.clone(), edit_notes(&editor, &title, &other, &relative, now, same_folder)));
            }
        }
    }
    let mut told = Vec::new();
    for (other, pair) in notes {
        // A chat that stopped is neither told nor told about.
        let Ok(Some(session)) = state.database().get_session(other.clone()).await else { continue };
        if gone(&session) {
            continue;
        }
        for note in pair {
            state.registry.note(&note.to, note.text, from("team", note.label)).await;
        }
        told.push(other);
    }
    if first_here {
        started_here(state, &editor, &title, &told).await;
    }
}

/// The latest edit of each chat but `except`.
fn latest_by_chat(edits: &[Edit], except: &str) -> Vec<Edit> {
    let mut latest: Vec<Edit> = Vec::new();
    for edit in edits.iter().filter(|edit| edit.session != except) {
        match latest.iter_mut().find(|known| known.session == edit.session) {
            Some(known) if known.at < edit.at => *known = edit.clone(),
            Some(_) => {}
            None => latest.push(edit.clone()),
        }
    }
    latest
}

fn pair_key(a: &str, b: &str, path: &str) -> (String, String, String) {
    let (first, second) = if a < b { (a, b) } else { (b, a) };
    (first.to_string(), second.to_string(), path.to_string())
}

/// `path` relative to the folder `cwd`, or as it is when outside it.
fn relative(cwd: &str, path: &str) -> String {
    std::path::Path::new(path)
        .strip_prefix(cwd)
        .map(|rest| rest.display().to_string())
        .unwrap_or_else(|_| path.to_string())
}

fn ago(since: Duration) -> String {
    match since.as_secs() / 60 {
        0 => "just now".to_string(),
        1 => "1 min ago".to_string(),
        minutes => format!("{minutes} min ago"),
    }
}

fn worktree_name(cwd: &str) -> String {
    std::path::Path::new(cwd)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| cwd.to_string())
}

/// The two notes one overlap gives: to the chat that edited the file before,
/// and to the chat that just did.
fn edit_notes(editor: &Session, title: &str, other: &Edit, path: &str, now: Instant, same_folder: bool) -> [Note; 2] {
    let (id, them) = (&editor.id, &other.session);
    let their_title = &other.title;
    if same_folder {
        return [
            Note {
                to: them.clone(),
                label: format!("{path} edited by \"{title}\""),
                text: format!(
                    "`{path}`, which you edited, was just edited by chat \"{title}\" ({id}). Read it again before you edit it. If your work depends on it, tell them: atelier tool chat send {id}"
                ),
            },
            Note {
                to: id.clone(),
                label: format!("{path} also edited by \"{their_title}\""),
                text: format!(
                    "`{path}` was edited {} by chat \"{their_title}\" ({them}), which is still active. Make sure your change fits theirs; to agree on it: atelier tool chat send {them}",
                    ago(now.duration_since(other.at))
                ),
            },
        ];
    }
    let note = |to: &str, name: &str, chat: &str, cwd: &str| Note {
        to: to.to_string(),
        label: format!("{path} also changed in \"{name}\""),
        text: format!(
            "Possible merge conflict: `{path}` is also changed by chat \"{name}\" ({chat}) in `{}`. If you change what it offers others, such as a signature, a schema or a config key, tell them: atelier tool chat send {chat}",
            worktree_name(cwd)
        ),
    };
    [note(them, title, id, &editor.cwd), note(id, their_title, them, &other.cwd)]
}

/// The first edit of a chat in a folder: the other active chats there are
/// told, with their next message, that it works there now.
async fn started_here(state: &WorkbenchState, editor: &Session, title: &str, told: &[String]) {
    let Ok(sessions) = state.database().list_sessions(Some(editor.project_id.clone())).await else { return };
    let text = format!(
        "Chat \"{title}\" ({}) started editing files in this folder. See who is working here and what they edit: atelier tool chat who",
        editor.id
    );
    for session in sessions.iter().filter(|session| {
        session.id != editor.id
            && session.cwd == editor.cwd
            && !session.is_watcher_chat()
            && !gone(session)
            && recently_active(session)
            && !told.contains(&session.id)
    }) {
        state.registry.hold_note(&session.id, text.clone());
    }
}

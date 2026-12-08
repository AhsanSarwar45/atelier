//! Topic ledgers over HTTP (docs/designs/ledgers-and-watchers.md).
//!
//! `atelier tool ledger` (an agent, naming its chat) and the chat's Ledger
//! view (actor `owner`) both post to `/ledger`. Git work — resolving a
//! commit, telling whether an entry's files changed — runs here, outside
//! the database writer. The dispatch guard the worker route calls, and the
//! ledger summary a chat is told, live here too.

use super::tell::{from, take_back, tell_chat, When};
use super::{ApiError, WorkbenchState};
use crate::workbench::ledger::{self, Row, Topic};
use crate::workbench::store::Session;
use axum::{extract::State, http::StatusCode, Json};
use rusqlite::Connection;
use serde_json::{json, Value};

fn failed(message: String) -> ApiError {
    ApiError { status: StatusCode::INTERNAL_SERVER_ERROR, message }
}

pub(super) async fn write<T: Send + 'static>(
    state: &WorkbenchState,
    work: impl FnOnce(&Connection) -> Result<T, String> + Send + 'static,
) -> Result<T, ApiError> {
    state.database().write_tasks(move |store| work(store.connection())).await.map_err(failed)?.map_err(ApiError::from)
}

pub(super) async fn read<T: Send + 'static>(
    state: &WorkbenchState,
    work: impl FnOnce(&Connection) -> Result<T, String> + Send + 'static,
) -> Result<T, ApiError> {
    state.database().read_tasks(move |store| Ok(work(store.connection()))).await.map_err(failed)?.map_err(ApiError::from)
}

/// A topic's entries as readers see them; runs git off the async threads.
pub(super) async fn presented(topic: Topic, rows: Vec<Row>) -> Vec<Value> {
    tokio::task::spawn_blocking(move || ledger::present(&topic, rows)).await.unwrap_or_default()
}

fn field<'a>(ask: &'a Value, key: &str) -> Option<&'a str> {
    ask.get(key).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty())
}

fn needed<'a>(ask: &'a Value, key: &str) -> Result<&'a str, ApiError> {
    field(ask, key).ok_or_else(|| ApiError::from(format!("{key} is required")))
}

/// An entry's number, given as `3` or `#3`.
fn number(ask: &Value) -> Result<i64, ApiError> {
    let given = &ask["entry"];
    given.as_i64()
        .or_else(|| given.as_str().and_then(|text| text.trim().trim_start_matches('#').parse().ok()))
        .ok_or_else(|| ApiError::from("entry is required: the entry's number, such as 3".to_string()))
}

async fn chat(state: &WorkbenchState, id: &str) -> Result<Session, ApiError> {
    state.database().get_session(id.to_string()).await?
        .ok_or_else(|| ApiError::from(format!("@chat:{id}: chat not found.")))
}

/// The project a request is about, and its folder.
struct Place {
    project: String,
    folder: String,
    session: Option<Session>,
}

async fn place(state: &WorkbenchState, ask: &Value) -> Result<Place, ApiError> {
    if let Some(id) = field(ask, "session") {
        let session = chat(state, id).await?;
        return Ok(Place { project: session.project_id.clone(), folder: session.project_path.clone(), session: Some(session) });
    }
    let project = match field(ask, "project") {
        Some(project) => project.to_string(),
        None => {
            let slug = needed(ask, "topic")?.to_string();
            read(state, move |db| ledger::project_of_topic(db, &slug)).await?
        }
    };
    let folder = super::tasks::project_folder(state, &project).unwrap_or_default();
    Ok(Place { project, folder, session: None })
}

async fn topic_of(state: &WorkbenchState, place: &Place, slug: &str) -> Result<Topic, ApiError> {
    let (project, slug) = (place.project.clone(), slug.to_string());
    read(state, move |db| ledger::topic(db, &project, &slug)).await
}

async fn entries_of(state: &WorkbenchState, topic: &Topic) -> Result<Vec<Value>, ApiError> {
    let asked = topic.clone();
    let rows = read(state, move |db| ledger::rows(db, &asked)).await?;
    Ok(presented(topic.clone(), rows).await)
}

/// Each entry with the name of the chat it came from.
async fn with_chat_titles(state: &WorkbenchState, project: &str, mut entries: Vec<Value>) -> Vec<Value> {
    let sessions = state.database().list_sessions(Some(project.to_string())).await.unwrap_or_default();
    for entry in &mut entries {
        let title = entry["chat"].as_str()
            .and_then(|id| sessions.iter().find(|session| session.id == id))
            .map(crate::workbench::chat_name::name_session);
        entry["chatTitle"] = json!(title);
    }
    entries
}

/// Every topic chat `session` sees (its own and its orchestrator's), with
/// their entries.
pub(super) async fn sections(state: &WorkbenchState, session: &Session) -> Result<Vec<(Topic, Vec<Value>)>, ApiError> {
    let (id, parent) = (session.id.clone(), session.parent_session_id.clone());
    let loaded = read(state, move |db| {
        ledger::attached(db, &id, parent.as_deref())?
            .into_iter()
            .map(|topic| ledger::rows(db, &topic).map(|rows| (topic, rows)))
            .collect::<Result<Vec<_>, String>>()
    }).await?;
    let mut found = Vec::new();
    for (topic, rows) in loaded {
        let entries = presented(topic.clone(), rows).await;
        found.push((topic, entries));
    }
    Ok(found)
}

/// What chat `session` is told about its ledger; empty when it has none.
pub(super) async fn context_for(state: &WorkbenchState, session: &Session) -> String {
    match sections(state, session).await {
        Ok(found) => ledger::context(&found),
        Err(error) => {
            tracing::warn!(chat = session.id, error = error.message, "a chat's ledger could not be loaded");
            String::new()
        }
    }
}

/// The ledger as a block Atelier adds to a message.
pub(super) fn block(context: &str) -> String {
    crate::workbench::metadata::added_by_atelier(crate::workbench::metadata::LEDGER, context)
}

/// Tell chat `id` what its ledger holds, when it holds anything. It goes in
/// now, into a running turn, since the chat needs it before it goes on (it
/// has just attached, or a compaction may have dropped it); a summary still
/// waiting from before is taken back, as this one is newer. With
/// `running_only` it goes only into a running turn and never starts one, so
/// a chat the user stopped stays stopped.
pub(super) async fn tell_ledger(state: &WorkbenchState, id: &str, running_only: bool) {
    let running = || async { state.registry.mid_turn(id).await.unwrap_or(false) };
    if running_only && !running().await {
        return;
    }
    let Ok(Some(session)) = state.database().get_session(id.to_string()).await else { return };
    let found = match sections(state, &session).await {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!(chat = id, error = error.message, "a chat's ledger could not be loaded");
            return;
        }
    };
    let context = ledger::context(&found);
    if context.is_empty() {
        return;
    }
    let line = ledger_line(&found);
    take_back(state, id, |queued| queued["from"]["kind"] == "ledger").await;
    // The turn may have been stopped while the ledger was read.
    if running_only && !running().await {
        return;
    }
    let text = format!("{line}

{}

Continue with what you were doing.", block(&context));
    // One line whatever its entry count: a summary the chat has not answered
    // is not sent again.
    let mut sender = from("ledger", line);
    sender["key"] = serde_json::json!("ledger");
    tell_chat(state, id, text, sender, When::AfterToolCall).await;
}

/// The one line a ledger summary is shown as: each topic and how many
/// entries it holds.
fn ledger_line(found: &[(Topic, Vec<Value>)]) -> String {
    let topics: Vec<String> = found
        .iter()
        .map(|(topic, entries)| match entries.len() {
            1 => format!("{}, 1 entry", topic.slug),
            n => format!("{}, {n} entries", topic.slug),
        })
        .collect();
    format!("Ledger summary: {}", topics.join("; "))
}

/// Run the user's background model once on `prompt`.
pub(super) async fn ask_model(state: &WorkbenchState, prompt: &str) -> Result<String, String> {
    ask_model_costed(state, prompt).await.map(|(text, _)| text)
}

/// `ask_model`, with what the call cost in dollars.
pub(super) async fn ask_model_costed(state: &WorkbenchState, prompt: &str) -> Result<(String, f64), String> {
    let settings = match state.projects() {
        Some(projects) => crate::routes::commit_message::commit_message_settings(projects)?,
        None => Default::default(),
    };
    crate::routes::commit_message::ask_once(&settings, prompt, std::time::Duration::from_secs(120)).await
        .map(|answer| (answer.text, answer.cost))
        .map_err(|why| why.said().to_string())
}

/// The JSON object in a model's reply, around whatever it wrote besides.
pub(super) fn reply_json(reply: &str) -> Option<Value> {
    let start = reply.find('{')?;
    let end = reply.rfind('}')?;
    serde_json::from_str(reply.get(start..=end)?).ok()
}

pub(super) async fn act(State(state): State<WorkbenchState>, Json(ask): Json<Value>) -> Result<Json<Value>, ApiError> {
    let action = needed(&ask, "action")?.to_string();
    let owner = field(&ask, "actor") == Some("owner");
    let place = place(&state, &ask).await?;
    let by = place.session.as_ref().map(|session| session.id.clone()).unwrap_or_else(|| "owner".into());
    let session_id = || place.session.as_ref().map(|session| session.id.clone()).ok_or_else(|| ApiError::from("session is required".to_string()));
    match action.as_str() {
        "topic.create" => {
            let (project, folder) = (place.project.clone(), place.folder.clone());
            let slug = needed(&ask, "slug").or_else(|_| needed(&ask, "topic"))?.to_string();
            let name = needed(&ask, "name")?.to_string();
            let summary = field(&ask, "summary").unwrap_or("").to_string();
            let made = slug.clone();
            write(&state, move |db| ledger::create_topic(db, &project, &made, &name, &summary, &folder)).await?;
            let topic = topic_of(&state, &place, &slug).await?;
            Ok(Json(json!({"topic": {"slug": topic.slug, "name": topic.name, "summary": topic.summary}})))
        }
        "topic.list" => {
            let project = place.project.clone();
            let swept = project.clone();
            write(&state, move |db| ledger::remove_unused(db, &swept)).await?;
            let topics = read(&state, move |db| {
                ledger::topics(db, &project)?.into_iter().map(|t| {
                    let (entries, chats) = ledger::topic_counts(db, &t.project, &t.slug)?;
                    Ok(json!({"slug": t.slug, "name": t.name, "summary": t.summary, "entries": entries, "chats": chats}))
                }).collect::<Result<Vec<Value>, String>>()
            }).await?;
            Ok(Json(json!({"topics": topics})))
        }
        "topic.update" | "topic.merge" | "topic.delete" if !owner => {
            Err("only the user renames, merges or deletes a topic, in the project's settings".to_string().into())
        }
        "topic.update" => {
            let project = place.project.clone();
            let slug = needed(&ask, "topic")?.to_string();
            let new_slug = field(&ask, "slug").unwrap_or(&slug).to_string();
            let name = needed(&ask, "name")?.to_string();
            let summary = field(&ask, "summary").unwrap_or("").to_string();
            let made = new_slug.clone();
            write(&state, move |db| ledger::update_topic(db, &project, &slug, &made, &name, &summary)).await?;
            let topic = topic_of(&state, &place, &new_slug).await?;
            Ok(Json(json!({"topic": {"slug": topic.slug, "name": topic.name, "summary": topic.summary}})))
        }
        "topic.merge" => {
            let project = place.project.clone();
            let (from, into) = (needed(&ask, "topic")?.to_string(), needed(&ask, "into")?.to_string());
            let moved = write(&state, move |db| ledger::merge_topic(db, &project, &from, &into)).await?;
            Ok(Json(json!({"ok": true, "moved": moved})))
        }
        "topic.delete" => {
            let project = place.project.clone();
            let slug = needed(&ask, "topic")?.to_string();
            write(&state, move |db| ledger::delete_topic(db, &project, &slug)).await?;
            Ok(Json(json!({"ok": true})))
        }
        "attach" => {
            let id = session_id()?;
            let (project, slug) = (place.project.clone(), needed(&ask, "topic")?.to_string());
            let asked = id.clone();
            let added = write(&state, move |db| ledger::attach(db, &asked, &project, &slug)).await?;
            if added {
                let telling = state.clone();
                tokio::spawn(async move { tell_ledger(&telling, &id, false).await });
            }
            Ok(Json(json!({"ok": true, "attached": added})))
        }
        "detach" => {
            let id = session_id()?;
            let slug = needed(&ask, "topic")?.to_string();
            write(&state, move |db| ledger::detach(db, &id, &slug)).await?;
            Ok(Json(json!({"ok": true})))
        }
        "add" => {
            let topic = topic_of(&state, &place, needed(&ask, "topic")?).await?;
            let mut entry = ask.get("entry").cloned().filter(Value::is_object)
                .ok_or_else(|| ApiError::from("entry is required: a JSON object with the entry's type and fields".to_string()))?;
            // The entry keeps the folder it was made in: the chat's worktree.
            let made_in = place.session.as_ref().map(|s| s.cwd.clone()).filter(|cwd| !cwd.is_empty()).unwrap_or_else(|| topic.path.clone());
            let folder = std::path::PathBuf::from(&made_in);
            entry = tokio::task::spawn_blocking(move || { ledger::resolve_commits(&folder, &mut entry); entry }).await.map_err(|e| failed(e.to_string()))?;
            let (kept, chat) = (topic.clone(), place.session.as_ref().map(|s| s.id.clone()));
            let row = write(&state, move |db| ledger::add(db, &kept, chat.as_deref(), &made_in, entry)).await?;
            let entry = presented(topic, vec![row]).await.pop().unwrap_or(Value::Null);
            Ok(Json(json!({"entry": entry})))
        }
        "list" | "search" => {
            let topic = topic_of(&state, &place, needed(&ask, "topic")?).await?;
            let mut entries = entries_of(&state, &topic).await?;
            if action == "search" || field(&ask, "type").is_some() {
                entries = ledger::search(entries, field(&ask, "query").unwrap_or(""), field(&ask, "type"));
            }
            Ok(Json(json!({"entries": with_chat_titles(&state, &place.project, entries).await})))
        }
        "contest" | "reopen" => {
            if action == "reopen" && !owner {
                return Err("only the user reopens an entry; an agent contests it with evidence".to_string().into());
            }
            let topic = topic_of(&state, &place, needed(&ask, "topic")?).await?;
            let entry = number(&ask)?;
            let reason = field(&ask, "reason").unwrap_or("").to_string();
            let evidence = field(&ask, "evidence").unwrap_or("").to_string();
            let kept = topic.clone();
            let row = write(&state, move |db| ledger::contest(db, &kept, entry, &by, owner, &reason, &evidence)).await?;
            Ok(Json(json!({"entry": presented(topic, vec![row]).await.pop()})))
        }
        "explain" => {
            let topic = topic_of(&state, &place, needed(&ask, "topic")?).await?;
            let entry = number(&ask)?;
            let explanation = field(&ask, "explanation").unwrap_or("").to_string();
            let evidence = field(&ask, "evidence").unwrap_or("").to_string();
            let kept = topic.clone();
            let row = write(&state, move |db| ledger::explain(db, &kept, entry, &by, &explanation, &evidence)).await?;
            Ok(Json(json!({"entry": presented(topic, vec![row]).await.pop()})))
        }
        "finish" => {
            let topic = topic_of(&state, &place, needed(&ask, "topic")?).await?;
            let entry = number(&ask)?;
            let mut outcome = ask.get("outcome").cloned().filter(Value::is_object)
                .ok_or_else(|| ApiError::from("outcome is required: the resulting \"tried\" entry".to_string()))?;
            let folder = std::path::PathBuf::from(&topic.path);
            outcome = tokio::task::spawn_blocking(move || { ledger::resolve_commits(&folder, &mut outcome); outcome }).await.map_err(|e| failed(e.to_string()))?;
            let kept = topic.clone();
            let row = write(&state, move |db| ledger::finish(db, &kept, entry, &by, outcome)).await?;
            Ok(Json(json!({"entry": presented(topic, vec![row]).await.pop()})))
        }
        "context" => {
            let session = place.session.clone().ok_or_else(|| ApiError::from("session is required".to_string()))?;
            let found = sections(&state, &session).await?;
            let topics: Vec<Value> = found.iter().map(|(t, _)| json!({"slug": t.slug, "name": t.name, "summary": t.summary})).collect();
            Ok(Json(json!({"text": ledger::context_full(&found), "topics": topics})))
        }
        "suggest" => {
            let session = place.session.clone().ok_or_else(|| ApiError::from("session is required".to_string()))?;
            let text = field(&ask, "text").unwrap_or("").to_string();
            let topics = suggestions(&state, &session, text).await?;
            Ok(Json(json!({"topics": topics})))
        }
        "topics" => {
            // The chat's topics alone, for its header; no entries are read.
            let session = place.session.clone().ok_or_else(|| ApiError::from("session is required".to_string()))?;
            let (id, parent) = (session.id.clone(), session.parent_session_id.clone());
            let found = read(&state, move |db| ledger::attached(db, &id, parent.as_deref())).await?;
            let topics: Vec<Value> = found.iter().map(|t| json!({"slug": t.slug, "name": t.name, "summary": t.summary})).collect();
            Ok(Json(json!({"topics": topics})))
        }
        "view" => view(&state, &place).await,
        other => Err(format!(
            "{other} is not a ledger action; use topic.create, topic.list, topic.update, topic.merge, topic.delete, attach, detach, add, list, search, contest, reopen, explain, finish, context, suggest, topics or view"
        ).into()),
    }
}

/// Topics of the chat's project it is not attached to that `text` is about.
async fn suggestions(state: &WorkbenchState, session: &Session, text: String) -> Result<Vec<Value>, ApiError> {
    let (id, parent, project) = (session.id.clone(), session.parent_session_id.clone(), session.project_id.clone());
    let found = read(state, move |db| {
        let mine: Vec<String> = ledger::attached(db, &id, parent.as_deref())?.into_iter().map(|t| t.slug).collect();
        ledger::related(db, &project, &text, &mine)
    }).await?;
    Ok(found.into_iter().map(|t| json!({"slug": t.slug, "name": t.name, "summary": t.summary})).collect())
}

/// The chat's Ledger view: its topics, every entry, and topics it may want.
async fn view(state: &WorkbenchState, place: &Place) -> Result<Json<Value>, ApiError> {
    let session = place.session.clone().ok_or_else(|| ApiError::from("session is required".to_string()))?;
    let found = sections(state, &session).await?;
    let topics: Vec<Value> = found.iter().map(|(t, _)| json!({"slug": t.slug, "name": t.name, "summary": t.summary})).collect();
    let mut entries: Vec<Value> = found.into_iter().flat_map(|(_, entries)| entries).collect();
    entries.sort_by(|a, b| b["createdAt"].as_str().cmp(&a["createdAt"].as_str()));
    let entries = with_chat_titles(state, &place.project, entries).await;
    let opening: String = state.database().chat_text(session.id.clone()).await.unwrap_or_default().chars().take(2000).collect();
    let about = format!("{} {opening}", crate::workbench::chat_name::name_session(&session));
    let suggestions = suggestions(state, &session, about).await?;
    Ok(Json(json!({"topics": topics, "entries": entries, "suggestions": suggestions})))
}

// --- The dispatch guard ----------------------------------------------------------

const GUARD_PROMPT: &str = "You check a brief an orchestrator is about to give a worker against the work's ledger: what was already tried, measured, decided, researched and ruled out. Warn only when the brief repeats or contradicts a specific entry; cite it by its number and topic, and say in one or two sentences what the entry found. Reply with JSON only, in this shape: {\"warnings\":[{\"entry\":3,\"topic\":\"slug\",\"text\":\"...\"}]}. Reply {\"warnings\":[]} when nothing repeats.";

/// What the guard found for a brief: a note to add to it, when any.
pub(super) struct Checked {
    pub note: Option<String>,
}

/// Check a brief from `orchestrator` against its ledger before it goes to a
/// worker. A brief repeating a settled entry is refused unless `despite`
/// gives the entry and a reason, which the entry's history keeps. A brief
/// retrying an unexplained or weak attempt goes, with a note to find out why.
pub(super) async fn guard(state: &WorkbenchState, orchestrator: &Session, brief: &str, despite: Option<&Value>) -> Result<Checked, ApiError> {
    let found = sections(state, orchestrator).await?;
    if found.iter().all(|(_, entries)| entries.is_empty()) {
        return Ok(Checked { note: None });
    }
    let lookup = |topic: Option<&str>, entry: i64| {
        found.iter()
            .filter(|(t, _)| topic.is_none_or(|slug| t.slug == slug))
            .find_map(|(t, entries)| entries.iter().find(|e| e["id"] == json!(entry)).map(|e| (t.clone(), e.clone())))
    };
    let mut excused = None;
    if let Some(despite) = despite.filter(|value| !value.is_null()) {
        let entry = number(despite)?;
        let reason = field(despite, "reason").unwrap_or("").to_string();
        let (topic, _) = lookup(field(despite, "topic"), entry)
            .ok_or_else(|| ApiError::from(format!("#{entry} is not an entry of this chat's ledger")))?;
        let by = orchestrator.id.clone();
        let kept = topic.clone();
        write(state, move |db| ledger::repeat_despite(db, &kept, entry, &by, &reason)).await?;
        excused = Some((topic.slug, entry));
    }
    let lines: Vec<String> = found.iter()
        .flat_map(|(topic, entries)| entries.iter().map(move |entry| format!("[{}] {}", topic.slug, ledger::summary_line(entry))))
        .collect();
    let prompt = format!("{GUARD_PROMPT}\n\nLedger:\n{}\n\nBrief:\n{brief}\n", lines.join("\n"));
    let reply = match ask_model(state, &prompt).await {
        Ok(reply) => reply,
        Err(error) => {
            tracing::warn!(chat = orchestrator.id, error, "the dispatch guard could not run");
            return Ok(Checked { note: None });
        }
    };
    let warnings = reply_json(&reply).and_then(|reply| reply["warnings"].as_array().cloned()).unwrap_or_default();
    let mut notes = Vec::new();
    for warning in warnings {
        let Some(entry) = warning["entry"].as_i64() else { continue };
        let Some((topic, cited)) = lookup(warning["topic"].as_str(), entry) else { continue };
        if excused.as_ref().is_some_and(|(slug, number)| *slug == topic.slug && *number == entry) {
            continue;
        }
        let text = warning["text"].as_str().unwrap_or("").trim();
        let status = cited["status"].as_str().unwrap_or("");
        match status {
            "settled" => {
                return Err(ApiError {
                    status: StatusCode::CONFLICT,
                    message: format!(
                        "Couldn't send: this repeats #{entry} in {} ({}), which is settled. {text}\nTo retry it anyway, give a reason: add --despite {entry} --reason \"WHY\".",
                        topic.slug, cited["title"].as_str().unwrap_or("")
                    ),
                });
            }
            "unexplained" | "weak" => notes.push(format!(
                "#{entry} in {} was tried before and the cause of the result was never recorded. {text} Find the cause before trying it again, and record the cause in the ledger.",
                topic.slug
            )),
            _ => notes.push(format!("#{entry} in {} ({status}): {text}", topic.slug)),
        }
    }
    Ok(Checked { note: (!notes.is_empty()).then(|| notes.join("\n")) })
}

// --- The topic picker ---------------------------------------------------------------
//
// Every chat has a topic from its first message (docs/designs/watchers-and-topics.md,
// section 9). A rule in a skill is advice; the picker runs on the server, for
// every provider, before the chat's first turn.

const PICKER_PROMPT: &str = "You file a chat under the areas of work its project keeps a ledger for. A topic is an area, such as \"Tile lookup speed\" or \"Upload reliability\", never a task such as \"fix bug 12\". Pick the existing topics the chat's message is about. Make a new topic only when none fits, named for the area, not the task. Reply with JSON only, in one of these shapes:\n{\"topics\": [\"slug\"]}\n{\"new\": {\"slug\": \"lower-case-words\", \"name\": \"Short area name\", \"summary\": \"One sentence on what the area covers\"}}";

/// How long the picker may take before the chat starts without it.
const PICKER_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// The topic a chat is filed under when the picker fails and nothing in the
/// project is close to its message.
const FALLBACK: (&str, &str, &str) = ("general", "General", "Work not yet filed under an area; attach the chat to a better topic when one fits");

/// Chats that get no topic: terminals and watcher runs have no prompt of their own.
fn exempt(session: &Session) -> bool {
    matches!(session.origin.as_str(), "terminal" | "watcher")
}

/// Give chat `session` a topic before it works on `message`. With `adding`
/// (a worker starting on its brief) the picker runs even when the chat has
/// topics, and may add to them; otherwise it runs only when the chat has
/// none, as on its first message or after its last topic was deleted. The
/// text to add to the message: the topics it was filed under and what their
/// ledger holds; `None` when nothing changed.
pub(super) async fn give_topic(state: &WorkbenchState, session: &Session, message: &str, adding: bool) -> Option<String> {
    if exempt(session) {
        return None;
    }
    let (id, parent, project) = (session.id.clone(), session.parent_session_id.clone(), session.project_id.clone());
    let had: Vec<String> = read(state, move |db| ledger::attached(db, &id, parent.as_deref()))
        .await.ok()?.into_iter().map(|t| t.slug).collect();
    if !had.is_empty() && !adding {
        return None;
    }
    let swept = project.clone();
    if let Err(error) = write(state, move |db| ledger::remove_unused(db, &swept)).await {
        tracing::warn!(project, error = error.message, "unused topics could not be removed");
    }
    let listed = project.clone();
    let known = read(state, move |db| {
        ledger::topics(db, &listed)?.into_iter().map(|t| {
            let (entries, _) = ledger::topic_counts(db, &t.project, &t.slug)?;
            Ok((t, entries))
        }).collect::<Result<Vec<_>, String>>()
    }).await.ok()?;
    let lines: Vec<String> = known.iter()
        .map(|(t, entries)| format!("- {}: {} ({entries} entries). {}", t.slug, t.name, t.summary))
        .collect();
    let opening: String = message.chars().take(4000).collect();
    let prompt = format!(
        "The chat's message:\n{opening}\n\nThe chat works in {}.\n\nThe project's topics:\n{}\n\n{PICKER_PROMPT}",
        session.cwd,
        if lines.is_empty() { "(none yet)".to_string() } else { lines.join("\n") },
    );
    let picked = pick(state, &prompt).await;
    let (id, project, folder, text) = (session.id.clone(), session.project_id.clone(), session.project_path.clone(), message.to_string());
    let attached = write(state, move |db| file_under(db, &id, &project, &folder, picked, &text, &had)).await;
    match attached {
        Ok(added) if !added.is_empty() => {}
        Ok(_) => return None,
        Err(error) => {
            tracing::warn!(chat = session.id, error = error.message, "a chat could not be given a topic");
            return None;
        }
    }
    let found = sections(state, session).await.ok()?;
    let names: Vec<String> = found.iter().map(|(t, _)| format!("{} ({})", t.slug, t.name)).collect();
    let mut said = format!(
        "This chat is filed under the ledger topics: {}. To file it under another as well: atelier tool ledger attach SLUG",
        names.join(", ")
    );
    let context = ledger::context(&found);
    if !context.is_empty() {
        said.push_str(&format!("\n\n{context}"));
    }
    Some(block(&said))
}

/// The picker's reply: existing slugs, or a new topic.
enum Picked {
    Existing(Vec<String>),
    New { slug: String, name: String, summary: String },
    Failed,
}

async fn pick(state: &WorkbenchState, prompt: &str) -> Picked {
    let settings = match state.projects() {
        Some(projects) => match crate::routes::commit_message::commit_message_settings(projects) {
            Ok(settings) => settings,
            Err(_) => return Picked::Failed,
        },
        None => Default::default(),
    };
    let Ok(answer) = crate::routes::commit_message::ask_once(&settings, prompt, PICKER_LIMIT).await else { return Picked::Failed };
    let Some(reply) = reply_json(&answer.text) else { return Picked::Failed };
    let text = |value: &Value, key: &str| value[key].as_str().map(str::trim).unwrap_or("").to_string();
    if let Some(slugs) = reply["topics"].as_array().filter(|slugs| !slugs.is_empty()) {
        return Picked::Existing(slugs.iter().filter_map(Value::as_str).map(str::to_string).collect());
    }
    let new = &reply["new"];
    if new.is_object() && !text(new, "slug").is_empty() && !text(new, "name").is_empty() {
        return Picked::New { slug: text(new, "slug"), name: text(new, "name"), summary: text(new, "summary") };
    }
    Picked::Failed
}

/// Attach chat `id` to what the picker chose; when it failed or chose
/// nothing usable, to the project's topic closest to `message`, or to the
/// general topic. The slugs newly attached.
fn file_under(db: &Connection, id: &str, project: &str, folder: &str, picked: Picked, message: &str, had: &[String]) -> Result<Vec<String>, String> {
    let mut wanted: Vec<String> = match picked {
        Picked::Existing(slugs) => slugs.into_iter().filter(|slug| ledger::topic(db, project, slug).is_ok()).collect(),
        Picked::New { slug, name, summary } => match ledger::close_topic(db, project, &slug, &name)? {
            // A new topic close to one the project has is that one.
            Some(close) => vec![close.slug],
            None => match ledger::create_topic(db, project, &slug, &name, &summary, folder) {
                Ok(()) => vec![slug],
                Err(_) if ledger::topic(db, project, &slug).is_ok() => vec![slug],
                Err(_) => Vec::new(),
            },
        },
        Picked::Failed => Vec::new(),
    };
    if wanted.is_empty() && had.is_empty() {
        wanted = ledger::related(db, project, message, &[])?.into_iter().take(1).map(|t| t.slug).collect();
    }
    if wanted.is_empty() && had.is_empty() {
        let (slug, name, summary) = FALLBACK;
        let close = ledger::close_topic(db, project, slug, name)?.map(|t| t.slug);
        match close {
            Some(close) => wanted.push(close),
            None => {
                if ledger::topic(db, project, slug).is_err() {
                    ledger::create_topic(db, project, slug, name, summary, folder)?;
                }
                wanted.push(slug.to_string());
            }
        }
    }
    let mut added = Vec::new();
    for slug in wanted {
        if ledger::attach(db, id, project, &slug)? {
            added.push(slug);
        }
    }
    Ok(added)
}

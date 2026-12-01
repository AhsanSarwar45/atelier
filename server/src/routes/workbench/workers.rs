//! Worker chats: an orchestrator chat starts and steers ordinary chats on
//! the provider, account and model the owner chose for it
//! (docs/designs/orchestrator-workers.md). `atelier tool worker` is the
//! agent's way in; the calling chat is named in every request.

use super::tell::{tell_chat, Delivery};
use super::{ApiError, WorkbenchState};
use crate::workbench::protocol::{Command, CommandKind};
use crate::workbench::status::is_mid_turn;
use crate::workbench::store::Session;
use axum::{extract::State, Json};
use serde::Deserialize;
use serde_json::{json, Value};

/// How much of a worker's chat `read` returns without `all`.
const READ_TAIL: usize = 6000;

#[derive(Deserialize)]
pub(super) struct Ask {
    action: String,
    /// The orchestrator chat asking.
    session: String,
    worker: Option<String>,
    title: Option<String>,
    text: Option<String>,
    #[serde(default)]
    all: bool,
    /// Let the message wait for the end of the worker's turn instead of
    /// interrupting it. Without it a busy worker is interrupted.
    #[serde(default)]
    queue: bool,
    /// A queued message `cancel` takes back; all of this chat's when absent.
    message: Option<String>,
    /// Send a brief that repeats a settled ledger entry anyway:
    /// `{"entry": N, "reason": "..."}`, kept in the entry's history.
    despite: Option<Value>,
}

pub(super) async fn act(State(state): State<WorkbenchState>, Json(ask): Json<Ask>) -> Result<Json<Value>, ApiError> {
    let orchestrator = chat(&state, &ask.session).await?;
    match ask.action.as_str() {
        "start" => start(&state, &orchestrator, &ask).await,
        "send" => send(&state, &orchestrator, &ask).await,
        "list" => list(&state, &orchestrator).await,
        "read" => read(&state, &orchestrator, &ask).await,
        "stop" => stop(&state, &orchestrator, &ask).await,
        "cancel" => cancel(&state, &orchestrator, &ask).await,
        other => Err(format!("{other} is not a worker action; use start, send, list, read, stop or cancel").into()),
    }
}

async fn chat(state: &WorkbenchState, id: &str) -> Result<Session, ApiError> {
    state
        .database()
        .get_session(id.to_string())
        .await?
        .ok_or_else(|| ApiError::from(format!("{id} is not a chat Atelier knows")))
}

/// Chat `id` when it is one of `orchestrator`'s workers.
async fn own_worker(state: &WorkbenchState, orchestrator: &Session, id: Option<&str>) -> Result<Session, ApiError> {
    let id = id.ok_or_else(|| ApiError::from("name the worker's chat ID".to_string()))?;
    let worker = chat(state, id).await?;
    if !worker.is_worker() || worker.parent_session_id.as_deref() != Some(orchestrator.id.as_str()) {
        return Err(format!("{id} is not your worker").into());
    }
    Ok(worker)
}

/// Every worker of every orchestrator in the project.
async fn all_workers(state: &WorkbenchState, project: &str) -> Result<Vec<Session>, ApiError> {
    let sessions = state.database().list_sessions(Some(project.to_string())).await?;
    Ok(sessions.into_iter().filter(Session::is_worker).collect())
}

fn words<'a>(value: &'a Option<String>, what: &str) -> Result<&'a str, ApiError> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| ApiError::from(format!("give the worker a {what}")))
}

async fn start(state: &WorkbenchState, orchestrator: &Session, ask: &Ask) -> Result<Json<Value>, ApiError> {
    let choice = orchestrator.workers.clone().ok_or_else(|| {
        ApiError::from("this chat has no workers; the owner turns them on with Workers in the chat bar".to_string())
    })?;
    let title = words(&ask.title, "title")?;
    let brief = words(&ask.text, "brief")?;
    // The brief is checked against the ledger before anything starts, and the
    // worker gets what the ledger holds with it.
    let checked = super::ledger::guard(state, orchestrator, brief, ask.despite.as_ref()).await?;
    let mut brief = brief.to_string();
    if let Some(note) = &checked.note {
        brief.push_str(&format!("\n\nFrom the ledger: {note}"));
    }
    let context = super::ledger::context_for(state, orchestrator).await;
    if !context.is_empty() {
        brief.push_str(&format!("\n\n{}", super::ledger::block(&context)));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let mut fields = serde_json::Map::from_iter([
        ("sessionId".into(), json!(id)),
        ("projectId".into(), json!(orchestrator.project_id)),
        ("projectPath".into(), json!(orchestrator.project_path)),
        ("brand".into(), json!(choice.brand)),
        ("title".into(), json!(title)),
        ("parentSessionId".into(), json!(orchestrator.id)),
    ]);
    if orchestrator.cwd != orchestrator.project_path {
        fields.insert("cwd".into(), json!(orchestrator.cwd));
    }
    for (key, value) in [("profileId", &choice.profile_id), ("model", &choice.model), ("effort", &choice.effort)] {
        if let Some(value) = value {
            fields.insert(key.into(), json!(value));
        }
    }
    let reply = state
        .registry
        .execute(&Command { kind: CommandKind::SessionStart, fields })
        .await
        .map_err(|error| ApiError::from(format!("the worker could not be started: {error}")))?;
    state.publish_holds().await;
    if reply["id"].as_str() != Some(id.as_str()) {
        return Err(format!("the worker came back without its id: {reply}").into());
    }
    // The title is pinned, so the name the provider makes from the brief
    // does not replace the one the orchestrator reports it by.
    let fields = serde_json::Map::from_iter([("sessionId".into(), json!(id)), ("title".into(), json!(title))]);
    if let Err(error) = state.registry.execute(&Command { kind: CommandKind::SessionRename, fields }).await {
        tracing::warn!(chat = id, %error, "a worker could not be named");
    }
    tell_chat(state, &id, brief, super::tell::from("worker", "Brief from the main chat")).await;
    Ok(Json(match checked.note {
        Some(note) => json!({"workerId": id, "note": note}),
        None => json!({"workerId": id}),
    }))
}

/// Where a message the orchestrator sends its worker came from.
fn from_the_orchestrator() -> Value {
    super::tell::from("worker", "Message from the main chat")
}

async fn send(state: &WorkbenchState, orchestrator: &Session, ask: &Ask) -> Result<Json<Value>, ApiError> {
    let worker = own_worker(state, orchestrator, ask.worker.as_deref()).await?;
    let text = words(&ask.text, "message")?;
    let checked = super::ledger::guard(state, orchestrator, text, ask.despite.as_ref()).await?;
    let text = &match &checked.note {
        Some(note) => format!("{text}\n\nFrom the ledger: {note}"),
        None => text.to_string(),
    };
    let busy = state.registry.mid_turn(&worker.id).await.unwrap_or(false);
    if busy && !ask.queue {
        // A send into a turn is held and pushed through at once, as the
        // owner's Send now is: the turn is interrupted and the message goes next.
        let fields = serde_json::Map::from_iter([
            ("sessionId".into(), json!(worker.id)),
            ("text".into(), json!(text)),
            ("images".into(), json!([])),
            ("from".into(), from_the_orchestrator()),
        ]);
        match state.registry.execute(&Command { kind: CommandKind::PromptSend, fields }).await {
            Ok(_) => {
                state.publish_holds().await;
                return Ok(Json(json!({
                    "ok": true, "workerId": worker.id, "delivery": "interrupted",
                    "note": "The worker's turn was interrupted; it reads your message next.",
                })));
            }
            Err(error) => tracing::warn!(chat = worker.id, %error, "a worker could not be interrupted"),
        }
    }
    let delivery = tell_chat(state, &worker.id, text.to_string(), from_the_orchestrator()).await;
    state.publish_holds().await;
    Ok(Json(match delivery {
        Delivery::Sent => json!({"ok": true, "workerId": worker.id, "delivery": "sent"}),
        Delivery::Queued(message) => json!({
            "ok": true, "workerId": worker.id, "delivery": "queued", "messageId": message,
            "note": format!(
                "The message waits until the worker's turn ends. To take it back: atelier tool worker cancel {} {}",
                worker.id,
                message.as_deref().unwrap_or("")
            ).trim_end().to_string(),
        }),
    }))
}

/// Take back messages this orchestrator queued for its worker: the one named,
/// or all of them. The owner's own queued messages are never touched.
async fn cancel(state: &WorkbenchState, orchestrator: &Session, ask: &Ask) -> Result<Json<Value>, ApiError> {
    let worker = own_worker(state, orchestrator, ask.worker.as_deref()).await?;
    let queued = state.database().held_messages(worker.id.clone()).await?;
    let mine: Vec<String> = queued
        .iter()
        .filter(|held| held["from"] == from_the_orchestrator())
        .filter_map(|held| held["id"].as_str().map(str::to_string))
        .filter(|id| ask.message.as_deref().is_none_or(|wanted| wanted == id))
        .collect();
    if let Some(wanted) = ask.message.as_deref().filter(|_| mine.is_empty()) {
        return Err(format!("{wanted} is not a message you queued for this worker, or it was already sent").into());
    }
    let mut cancelled = 0;
    for id in mine {
        let fields = serde_json::Map::from_iter([("sessionId".into(), json!(worker.id)), ("heldId".into(), json!(id))]);
        // One already on its way is not the orchestrator's to take back.
        if state.registry.execute(&Command { kind: CommandKind::PromptDrop, fields }).await.is_ok() {
            cancelled += 1;
        }
    }
    state.publish_holds().await;
    Ok(Json(json!({"ok": true, "workerId": worker.id, "cancelled": cancelled})))
}

async fn list(state: &WorkbenchState, orchestrator: &Session) -> Result<Json<Value>, ApiError> {
    let workers: Vec<Value> = all_workers(state, &orchestrator.project_id)
        .await?
        .into_iter()
        .filter(|worker| worker.parent_session_id.as_deref() == Some(orchestrator.id.as_str()))
        .map(|worker| {
            json!({
                "id": worker.id,
                "title": crate::workbench::chat_name::name_session(&worker),
                "state": worker.state,
                "brand": worker.brand,
                "lastActiveAt": worker.last_active_at,
            })
        })
        .collect();
    Ok(Json(json!({"workers": workers})))
}

async fn read(state: &WorkbenchState, orchestrator: &Session, ask: &Ask) -> Result<Json<Value>, ApiError> {
    let worker = own_worker(state, orchestrator, ask.worker.as_deref()).await?;
    let text = state.database().chat_text(worker.id.clone()).await?;
    let text = if ask.all || text.chars().count() <= READ_TAIL {
        text
    } else {
        let tail: String = text.chars().rev().take(READ_TAIL).collect::<Vec<_>>().into_iter().rev().collect();
        format!("… (earlier messages left out; read with --all for the whole chat)\n{tail}")
    };
    let name = crate::workbench::chat_name::name_session(&worker);
    Ok(Json(json!({
        "text": format!(
            "Worker {} — \"{name}\" ({}), {}\n\n{}\n",
            worker.id,
            worker.brand,
            worker.state,
            if text.is_empty() { "(no messages yet)" } else { &text }
        )
    })))
}

async fn stop(state: &WorkbenchState, orchestrator: &Session, ask: &Ask) -> Result<Json<Value>, ApiError> {
    let worker = own_worker(state, orchestrator, ask.worker.as_deref()).await?;
    let fields = serde_json::Map::from_iter([("sessionId".into(), json!(worker.id))]);
    state
        .registry
        .execute(&Command { kind: CommandKind::SessionStop, fields })
        .await
        .map_err(|error| ApiError::from(format!("the worker could not be stopped: {error}")))?;
    Ok(Json(json!({"ok": true, "workerId": worker.id})))
}

/// How much of a worker's chat its report carries.
const REPORT_TAIL: usize = 4000;

/// Tell each orchestrator when one of its workers' turns ends, and when one
/// stops to wait for an answer: a short line the owner sees, with the
/// worker's last words in a block for the agent. It goes through `tell_chat`,
/// so an orchestrator between turns is woken by it and one in a turn gets it
/// when that turn ends.
///
/// A turn cut short for a message waiting to go next, as an interrupting
/// `send` does, is not reported: the worker has not finished, and the turn
/// that reads the message is reported when it ends.
pub(super) fn watch(state: WorkbenchState) {
    use crate::workbench::protocol::EventKind;
    let Ok(handle) = tokio::runtime::Handle::try_current() else { return };
    let mut updates = state.database().subscribe_all();
    handle.spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let mut last = std::collections::HashMap::<String, String>::new();
        // What each chat last asked, for the report that it is waiting.
        let mut asked = std::collections::HashMap::<String, String>::new();
        loop {
            let update = match updates.recv().await {
                Ok(update) => update,
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!("worker reports fell {missed} events behind");
                    continue;
                }
                Err(RecvError::Closed) => break,
            };
            let fields = &update.event.fields;
            let question = match update.event.kind {
                EventKind::AskPermission => Some(format!(
                    "Permission to use: {}",
                    fields.get("title").and_then(Value::as_str).unwrap_or("a tool")
                )),
                EventKind::QuestionRequested => Some(format!(
                    "An answer to: {}",
                    fields
                        .get("questions")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|question| question["prompt"].as_str())
                        .collect::<Vec<_>>()
                        .join(" / ")
                )),
                EventKind::PlanProposed => Some("Approval of its plan".to_string()),
                _ => None,
            };
            if let Some(question) = question {
                asked.insert(update.session_id.clone(), question);
                continue;
            }
            if update.event.kind != EventKind::SessionState {
                continue;
            }
            let Some(now) = fields.get("state").and_then(Value::as_str) else { continue };
            let before = last.insert(update.session_id.clone(), now.to_string());
            let reporting = state.clone();
            let worker = update.session_id.clone();
            if now == "waiting_permission" && before.as_deref() != Some("waiting_permission") {
                let question = asked.remove(&worker);
                tokio::spawn(async move { report_waiting(&reporting, &worker, question).await });
                continue;
            }
            let ended = before.as_deref().is_some_and(is_mid_turn)
                && ["idle", "waiting_for_agents", "errored", "stopped"].contains(&now);
            if !ended {
                continue;
            }
            asked.remove(&worker);
            if crate::workbench::status::continues(&update.event) {
                continue;
            }
            let now = now.to_string();
            tokio::spawn(async move { report(&reporting, &worker, &now).await });
        }
    });
}

/// The worker's chat and its orchestrator, when `worker` is one.
async fn worker_and_orchestrator(state: &WorkbenchState, worker: &str) -> Option<(Session, String)> {
    let session = state.database().get_session(worker.to_string()).await.ok()??;
    if !session.is_worker() {
        return None;
    }
    let orchestrator = session.parent_session_id.clone()?;
    Some((session, orchestrator))
}

/// The last `REPORT_TAIL` characters of a worker's chat.
async fn latest_words(state: &WorkbenchState, worker: &str) -> String {
    let text = state.database().chat_text(worker.to_string()).await.unwrap_or_default();
    let count = text.chars().count();
    let tail: String = text.chars().skip(count.saturating_sub(REPORT_TAIL)).collect();
    if tail.is_empty() { "(no messages yet)".to_string() } else { tail }
}

async fn report_waiting(state: &WorkbenchState, worker: &str, question: Option<String>) {
    let Some((session, orchestrator)) = worker_and_orchestrator(state, worker).await else { return };
    let name = crate::workbench::chat_name::name_session(&session);
    let line = format!("Worker \"{name}\" is waiting for an answer");
    let details = format!(
        "Worker chat: {worker}\nIt asks for: {}\n\nOnly the owner can answer it, in the worker's chat. To change course instead, send the worker a message (it interrupts the wait), or stop it with: atelier tool worker stop {worker}\n\nIts latest messages:\n{}",
        question.as_deref().unwrap_or("an answer"),
        latest_words(state, worker).await
    );
    let block = crate::workbench::metadata::added_by_atelier(crate::workbench::metadata::WORKER_REPORT, &details);
    tell_chat(state, &orchestrator, format!("{line}\n\n{block}"), super::tell::from("worker", line)).await;
}

async fn report(state: &WorkbenchState, worker: &str, ended_in: &str) {
    let Some((session, orchestrator)) = worker_and_orchestrator(state, worker).await else { return };
    let name = crate::workbench::chat_name::name_session(&session);
    let line = match ended_in {
        "errored" => format!("Worker \"{name}\" stopped with an error"),
        "stopped" => format!("Worker \"{name}\" was stopped"),
        _ => format!("Worker \"{name}\" finished"),
    };
    let details = format!(
        "Worker chat: {worker}\nEnded in: {ended_in}\n\nIts latest messages:\n{}\n\nRead the whole chat with: atelier tool worker read {worker} --all",
        latest_words(state, worker).await
    );
    let block = crate::workbench::metadata::added_by_atelier(crate::workbench::metadata::WORKER_REPORT, &details);
    tell_chat(state, &orchestrator, format!("{line}\n\n{block}"), super::tell::from("worker", line)).await;
}

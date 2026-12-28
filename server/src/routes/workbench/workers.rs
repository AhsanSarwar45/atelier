//! Worker chats: an orchestrator chat starts and steers ordinary chats on
//! the provider, account and model the user chose for it
//! (docs/designs/orchestrator-workers.md). `atelier tool worker` is the
//! agent's way in; the calling chat is named in every request.

use super::tell::{take_back, tell_chat, Delivery, When};
use super::{ApiError, WorkbenchState};
use crate::workbench::protocol::{Command, CommandKind};
use crate::workbench::status::{is_mid_turn, named};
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
    /// Interrupt a busy worker's turn now.
    #[serde(default)]
    urgent: bool,
    /// Let the message wait for the end of the worker's turn. Without either
    /// flag a busy worker reads it after its current tool call.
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
        .ok_or_else(|| ApiError::from(format!("@chat:{id}: chat not found.")))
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
        ApiError::from("this chat has no workers; the user enables them with Workers in the chat bar".to_string())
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
    let id = uuid::Uuid::new_v4().to_string();
    let mut fields = serde_json::Map::from_iter([
        ("sessionId".into(), json!(id)),
        ("projectId".into(), json!(orchestrator.project_id)),
        ("projectPath".into(), json!(orchestrator.project_path)),
        ("provider".into(), json!(choice.provider)),
        ("title".into(), json!(title)),
        ("parentSessionId".into(), json!(orchestrator.id)),
        ("from".into(), super::tell::from("worker", "Started by the main chat")),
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
    state.publish_external_sessions().await;
    if reply["id"].as_str() != Some(id.as_str()) {
        return Err(format!("the worker came back without its id: {reply}").into());
    }
    // The title is pinned, so the name the provider makes from the brief
    // does not replace the one the orchestrator reports it by.
    let fields = serde_json::Map::from_iter([("sessionId".into(), json!(id)), ("title".into(), json!(title))]);
    if let Err(error) = state.registry.execute(&Command { kind: CommandKind::SessionRename, fields }).await {
        tracing::warn!(chat = id, %error, "a worker could not be named");
    }
    // The worker keeps a copy of its orchestrator's topics, plus any the
    // picker adds for the brief, and gets what their ledger holds with it.
    let (from, to) = (orchestrator.id.clone(), id.clone());
    if let Err(error) = super::ledger::write(state, move |db| crate::workbench::ledger::copy_topics(db, &from, &to)).await {
        tracing::warn!(chat = id, error = error.message, "a worker could not be given its orchestrator's topics");
    }
    if let Some(worker) = state.database().get_session(id.clone()).await? {
        let added = super::ledger::give_topic(state, &worker, &brief, true).await;
        let context = super::ledger::context_for(state, &worker).await;
        match (added, context.is_empty()) {
            (Some(added), _) => brief.push_str(&format!("\n\n{added}")),
            (None, false) => brief.push_str(&format!("\n\n{}", super::ledger::block(&context))),
            (None, true) => {}
        }
    }
    tell_chat(state, &id, brief, super::tell::asking("worker", "Brief from the main chat"), When::AfterToolCall).await;
    Ok(Json(match checked.note {
        Some(note) => json!({"workerId": id, "note": note}),
        None => json!({"workerId": id}),
    }))
}

/// Where a message the orchestrator sends its worker came from.
fn from_the_orchestrator() -> Value {
    super::tell::asking("worker", "Message from the main chat")
}

async fn send(state: &WorkbenchState, orchestrator: &Session, ask: &Ask) -> Result<Json<Value>, ApiError> {
    let worker = own_worker(state, orchestrator, ask.worker.as_deref()).await?;
    let text = words(&ask.text, "message")?;
    let checked = super::ledger::guard(state, orchestrator, text, ask.despite.as_ref()).await?;
    let text = &match &checked.note {
        Some(note) => format!("{text}\n\nFrom the ledger: {note}"),
        None => text.to_string(),
    };
    let when = When::chosen(ask.urgent, ask.queue)?;
    let delivery = tell_chat(state, &worker.id, text.to_string(), from_the_orchestrator(), when).await;
    state.publish_external_sessions().await;
    Ok(Json(match delivery {
        Delivery::Sent => json!({"ok": true, "workerId": worker.id, "delivery": "sent"}),
        Delivery::AfterToolCall => json!({
            "ok": true, "workerId": worker.id, "delivery": "afterToolCall",
            "note": "The worker reads your message after its current tool call.",
        }),
        Delivery::Interrupted => json!({
            "ok": true, "workerId": worker.id, "delivery": "interrupted",
            "note": "The worker's turn was interrupted; it reads your message next.",
        }),
        Delivery::Queued(message) => json!({
            "ok": true, "workerId": worker.id, "delivery": "queued", "messageId": message,
            "note": format!(
                "The message waits until the worker's turn ends. To cancel it: atelier tool worker cancel {} {}",
                worker.id,
                message.as_deref().unwrap_or("")
            ).trim_end().to_string(),
        }),
        Delivery::Stopped(message, level) => json!({
            "ok": true, "workerId": worker.id, "delivery": "stopped", "messageId": message,
            "note": format!("The worker's account reached its usage stop level of {level}%; it reads your message once the stop lifts."),
        }),
        Delivery::Unanswered => json!({
            "ok": true, "workerId": worker.id, "delivery": "unanswered",
            "note": "Not sent again: it has the same message and has not answered it yet.",
        }),
    }))
}

/// Cancel messages this orchestrator queued for its worker: the one named,
/// or all of them. The user's own queued messages are never touched.
async fn cancel(state: &WorkbenchState, orchestrator: &Session, ask: &Ask) -> Result<Json<Value>, ApiError> {
    let worker = own_worker(state, orchestrator, ask.worker.as_deref()).await?;
    let ours = |message: &Value| {
        message["from"] == from_the_orchestrator() && ask.message.as_deref().is_none_or(|wanted| message["id"] == wanted)
    };
    let queued = state.database().queued_messages(worker.id.clone()).await?;
    if let Some(wanted) = ask.message.as_deref().filter(|_| !queued.iter().any(ours)) {
        return Err(format!("{wanted} is not a message you queued for this worker, or it was already sent").into());
    }
    // One already on its way is not the orchestrator's to cancel.
    let cancelled = take_back(state, &worker.id, ours).await;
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
                "provider": worker.provider,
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
            worker.provider,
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

/// Tell each orchestrator when one of its workers stops to wait for an
/// answer: a short line the user sees, with the question in a block for the
/// agent. It goes through `tell_chat`, so an orchestrator between turns is
/// woken by it and one in a turn gets it when that turn ends.
///
/// The end of a worker's turn is reported by the watchers engine
/// (`watchers.rs`) through `report`: it holds the report at a report gate
/// while the guards check the stop, and sends none for a worker waiting on
/// its own run with nothing new in the ledger. A turn truncated for a
/// message waiting to go next, as an interrupting `send` does, is not
/// reported: the worker has not finished, and the turn that reads the
/// message is reported when it ends.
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
            // The team's edit index reads the same events (team.rs).
            super::team::observe(&state, &update);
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
                let to_do = named(fields.get("label").and_then(Value::as_str).unwrap_or_default()).map(str::to_string);
                tokio::spawn(async move { report_waiting(&reporting, &worker, question, to_do).await });
                continue;
            }
            // A turn's end is reported by the watchers' report gate
            // (watchers.rs), which holds it while the guards check it.
            let ended = before.as_deref().is_some_and(is_mid_turn)
                && ["idle", "waiting_for_agents", "errored", "stopped"].contains(&now);
            if ended {
                asked.remove(&worker);
            }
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

/// Tell the main chat that a worker waits: for the answer to a `question`, or
/// for something else the user has `to_do`.
async fn report_waiting(state: &WorkbenchState, worker: &str, question: Option<String>, to_do: Option<String>) {
    let Some((session, orchestrator)) = worker_and_orchestrator(state, worker).await else { return };
    let name = crate::workbench::chat_name::name_session(&session);
    let (line, only_the_user) = match (question, to_do) {
        (None, Some(to_do)) => {
            (format!("Worker \"{name}\" is waiting for the user: {to_do}"), "Only the user can do that, in the worker's chat.".to_string())
        }
        (question, _) => {
            let question = question.as_deref().unwrap_or("an answer");
            (
                format!("Worker \"{name}\" is waiting for an answer"),
                format!("It asks for: {question}\n\nOnly the user can answer it, in the worker's chat."),
            )
        }
    };
    let instead = if state.registry.has_agent(worker).await.unwrap_or(true) {
        "To change course instead, send the worker a message (it interrupts the wait), or stop it with:"
    } else {
        "Its agent starts after that, and then reads what you send it meanwhile. To stop it instead:"
    };
    let details = format!(
        "Worker chat: {worker}\n{only_the_user} {instead} atelier tool worker stop {worker}\n\nIts latest messages:\n{}",
        latest_words(state, worker).await
    );
    let block = crate::workbench::metadata::added_by_atelier(crate::workbench::metadata::WORKER_REPORT, &details);
    tell_chat(state, &orchestrator, format!("{line}\n\n{block}"), super::tell::from("worker", line), When::AfterToolCall).await;
}

/// What the watchers found when a worker stopped: the notes of the guards
/// that checked the stop in time, and the guards still checking or that failed.
#[derive(Default)]
pub(super) struct Checked {
    pub notes: Vec<String>,
    pub running: Vec<String>,
    pub failed: Vec<String>,
}

/// Tell `worker`'s orchestrator that its turn ended in `ended_in`, with what
/// the guards found (`checked`).
pub(super) async fn report(state: &WorkbenchState, worker: &str, ended_in: &str, checked: Checked) {
    let Some((session, orchestrator)) = worker_and_orchestrator(state, worker).await else { return };
    let name = crate::workbench::chat_name::name_session(&session);
    let line = match ended_in {
        "errored" => format!("Worker \"{name}\" stopped with an error"),
        "stopped" => format!("Worker \"{name}\" was stopped"),
        // Its turn ended to wait for its own background job, which wakes
        // it again: it has not finished.
        "waiting_for_agents" => format!("Worker \"{name}\" is waiting on a background job"),
        _ => format!("Worker \"{name}\" finished"),
    };
    let waiting = if ended_in == "waiting_for_agents" {
        "\nIt is still working and goes on by itself when the job ends. It is reported because it recorded ledger entries since its last report.\n"
    } else {
        ""
    };
    let mut found = String::new();
    if !checked.notes.is_empty() {
        found.push_str(&format!(
            "\n\nWatcher notes on this stop. The worker has not seen them; decide what it should hear:\n\n{}",
            checked.notes.join("\n\n---\n\n")
        ));
    }
    if !checked.running.is_empty() {
        found.push_str(&format!("\n\nChecks still running: {}. A note they raise follows on its own.", checked.running.join(", ")));
    }
    if !checked.failed.is_empty() {
        found.push_str(&format!("\n\nChecks failed: {}.", checked.failed.join(", ")));
    }
    // Entries of this worker the Scribe doubts go with its next report.
    let chat = worker.to_string();
    let reviews = super::ledger::write(state, move |db| crate::workbench::ledger::take_reviews(db, &chat)).await.unwrap_or_default();
    if !reviews.is_empty() {
        found.push_str(&format!("\n\nLedger entries that need review:\n- {}", reviews.join("\n- ")));
    }
    let details = format!(
        "Worker chat: {worker}\nEnded in: {ended_in}\n{waiting}\nIts latest messages:\n{}\n\nRead the whole chat with: atelier tool worker read {worker} --all{found}",
        latest_words(state, worker).await
    );
    let block = crate::workbench::metadata::added_by_atelier(crate::workbench::metadata::WORKER_REPORT, &details);
    tell_chat(state, &orchestrator, format!("{line}\n\n{block}"), super::tell::from("worker", line), When::AfterToolCall).await;
}

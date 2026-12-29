//! One provider-neutral owner for native workbench services and live drivers.

mod plans;
mod questions;
pub(crate) use questions::is_from_the_user;
mod reload;
use reload::{ReloadReason, ReloadState};

use super::actor::ChatDb;
use super::agent_files::{self, AgentFiles};
use super::browser::{self, BrowserCapture, BrowserRecipe};
use super::extensions::{self, Change};
use super::external::{self, ExternalSession};
use super::mcp_catalogue;
use super::mcp_servers;
use super::media;
use super::model_rows;
use super::profiles::Profiles;
use super::protocol::{Command, CommandKind, Event};
use super::provider_settings;
use super::screen_check::{self, StoredCapture, StoredComparison};
use crate::provider_cli::capabilities::Steer;
use crate::provider_cli::plugins::Origin;
use crate::provider_cli::{self, Account, CliAdapter, ProviderId, Site, Standing};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, RwLock};

/// One process-level ownership reading, classified at the registry boundary.
///
/// Callers must never interpret raw provider markers themselves: a marker
/// written by a provider this process started is ours even after its driver
/// channel has failed. Keeping that distinction in the type makes it
/// impossible for a command guard and the browser to disagree about who owns
/// a conversation.
#[derive(Default)]
pub struct ProviderOwnership {
    pub ours: Vec<ExternalSession>,
    pub external: Vec<ExternalSession>,
}

pub type DriverFuture<'a> = Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>>;
pub type LaunchFuture<'a> =
    Pin<Box<dyn Future<Output = Result<LaunchedSession, String>> + Send + 'a>>;

/// A live provider behind the browser's existing command vocabulary.
pub trait ProviderDriver: Send {
    fn provider(&self) -> &'static str;
    /// Whether there is an agent to reload. One that has not started reads
    /// everything when it does.
    fn has_agent(&self) -> bool {
        true
    }
    /// Ask an active agent to yield without cancelling a tool or answering a question.
    fn prepare_reload(&self) {}
    fn reconciler(&self) -> Option<super::status::Reconciler> {
        None
    }
    fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a>;
    fn next<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async {
            std::future::pending::<()>().await;
            unreachable!()
        })
    }
    fn window_now<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async { Err("This chat's provider cannot say what is in its window.".into()) })
    }
    /// Stop this process without ending the remote conversation it had open.
    fn retire<'a>(&'a mut self) -> DriverFuture<'a> {
        self.close()
    }
    fn close<'a>(&'a mut self) -> DriverFuture<'a>;
}

pub struct LaunchedSession {
    pub session_id: String,
    pub reply: Value,
    pub driver: Option<Box<dyn ProviderDriver>>,
}

/// Starts or opens a provider transactionally. It must return only after the
/// provider initialized and its database row exists. A failure must leave no
/// unexplained `starting` row: factories may roll it back or persist a durable,
/// readable error row, but never strand it between those states.
pub trait SessionFactory: Send + Sync {
    fn launch<'a>(&'a self, database: ChatDb, command: &'a Command) -> LaunchFuture<'a>;

    /// Make a new chat's row without starting its provider, for an account
    /// stopped at its stop level. Answers no driver.
    fn create_held<'a>(&'a self, _: ChatDb, _: &'a Command) -> LaunchFuture<'a> {
        Box::pin(async { Err("this build cannot make a chat without its agent".to_string()) })
    }
}

/// Test seam for a build deliberately constructed without provider process
/// supervision. Production uses `NativeProviderFactory`.
pub struct UnavailableFactory;

impl SessionFactory for UnavailableFactory {
    fn launch<'a>(&'a self, _: ChatDb, _: &'a Command) -> LaunchFuture<'a> {
        Box::pin(async {
            Err("native provider supervision is not ready in this build".to_string())
        })
    }
}

#[derive(Clone)]
pub struct RegistryPaths {
    pub home: PathBuf,
    /// The folder each provider's own program uses, for the system account.
    pub system: provider_cli::SystemFolders,
    /// Where created account profiles live.
    pub profiles: PathBuf,
    pub media: PathBuf,
}

enum DriverRequest {
    Reload(reload::Reload, oneshot::Sender<Result<Value, String>>),
    Settled,
    Command(Command, oneshot::Sender<Result<Value, String>>),
    WindowNow(oneshot::Sender<Result<Value, String>>),
    HasAgent(oneshot::Sender<bool>),
    Close(Command, oneshot::Sender<Result<Value, String>>),
    Retire(oneshot::Sender<Result<Value, String>>),
}

#[derive(Clone)]
struct Driver {
    requests: mpsc::UnboundedSender<DriverRequest>,
    reconcile: Option<super::status::Reconciler>,
    reload: ReloadState,
    provider: &'static str,
    /// The provider CLI build the agent was started on.
    build: Option<String>,
}
impl std::ops::Deref for Driver {
    type Target = mpsc::UnboundedSender<DriverRequest>;
    fn deref(&self) -> &Self::Target {
        &self.requests
    }
}

/// The shortest time between two event-driven reconciles of one chat.
const RECONCILE_GAP: Duration = Duration::from_millis(500);

/// Kinds that only add to what is already on screen while a turn runs.
fn streams_only(kind: super::protocol::EventKind) -> bool {
    use super::protocol::EventKind::*;
    matches!(
        kind,
        TextDelta | ThinkingDelta | ThinkingProgress | ToolProgress | AgentProgress
    )
}

/// Holds each chat to one event-driven reconcile per [`RECONCILE_GAP`]. An
/// event inside the gap is not dropped: the chat is reconciled once the gap
/// has passed, so the last change of a burst is always read (bw-xeeqg.10).
#[derive(Default)]
struct ReconcilePace {
    last: HashMap<String, std::time::Instant>,
    waiting: std::collections::HashSet<String>,
}

impl ReconcilePace {
    fn waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// The chats to reconcile now that an event for `id` has arrived.
    fn arrived(&mut self, id: String, now: std::time::Instant) -> Vec<String> {
        match self.last.get(&id) {
            Some(at) if now.duration_since(*at) < RECONCILE_GAP => {
                self.waiting.insert(id);
                Vec::new()
            }
            _ => {
                self.waiting.remove(&id);
                self.last.insert(id.clone(), now);
                vec![id]
            }
        }
    }

    /// The waiting chats whose gap has passed.
    fn due(&mut self, now: std::time::Instant) -> Vec<String> {
        let due: Vec<String> = self
            .waiting
            .iter()
            .filter(|id| {
                self.last
                    .get(*id)
                    .is_none_or(|at| now.duration_since(*at) >= RECONCILE_GAP)
            })
            .cloned()
            .collect();
        for id in &due {
            self.waiting.remove(id);
            self.last.insert(id.clone(), now);
        }
        // Chats quiet for a while need no entry; the next event is on time.
        self.last
            .retain(|_, at| now.duration_since(*at) < RECONCILE_GAP * 4);
        due
    }
}

async fn reconcile_session(
    database: &ChatDb,
    drivers: &RwLock<HashMap<String, Driver>>,
    launching: &std::sync::atomic::AtomicUsize,
    session_id: &str,
) -> Result<Value, String> {
    // The probe is taken out and the table lock released before it runs.
    // Locked across the probe's database calls, the read side kept a launch, close or
    // exit waiting for the write side, and the lock is fair, so every other
    // command's own look at the table queued behind that writer: one busy
    // database stopped Stop in every chat. A retired probe still cannot write
    // over a newly attached turn, since a status is written only if no newer
    // state landed after it read the chat (bw-cnlk9.1).
    let probe = drivers
        .read()
        .await
        .get(session_id)
        .filter(|driver| !driver.is_closed())
        .map(|driver| driver.reconcile.clone());
    if let Some(probe) = probe {
        return match probe {
            Some(reconcile) => reconcile().await,
            // Only test drivers lack an actual runtime probe.
            None => Ok(Value::Null),
        };
    }
    if launching.load(std::sync::atomic::Ordering::Acquire) != 0
        && database
            .get_session(session_id.to_string())
            .await?
            // Its agent starts, or waits for the user first.
            .is_some_and(|session| matches!(session.state.as_str(), "starting" | "waiting_permission"))
        {
            return Ok(Value::Null);
        }
    super::status::reconcile(database, session_id, None).await
}

/// A queued message the user sends now, whenever they wrote it: it passes over
/// every question the chat has asked by now (`questions::moved_on`).
fn sent_now(mut queued: Value) -> Value {
    queued["writtenAt"] = json!(chrono::Utc::now().timestamp_millis());
    queued
}

/// The command one queued message becomes when it is finally sent.
fn queued_as_prompt(session_id: &str, queued: &Value) -> Result<Command, String> {
    let mut fields = serde_json::Map::new();
    fields.insert("sessionId".into(), json!(session_id));
    fields.insert("text".into(), queued["text"].clone());
    fields.insert("images".into(), queued["images"].clone());
    // The queued row's id becomes the recorded message's id, so the message
    // keeps one id from the composer to the transcript.
    fields.insert("messageId".into(), queued["id"].clone());
    if queued["parts"].is_array() {
        fields.insert("parts".into(), queued["parts"].clone());
    }
    if queued["from"].is_object() {
        fields.insert("from".into(), queued["from"].clone());
    }
    let queued_at = || chrono::DateTime::parse_from_rfc3339(queued["queuedAt"].as_str()?).ok();
    if let Some(written_at) = queued["writtenAt"].as_i64().or_else(|| Some(queued_at()?.timestamp_millis())) {
        fields.insert("writtenAt".into(), json!(written_at));
    }
    serde_json::from_value(Value::Object({
        let mut map = fields;
        map.insert("type".into(), json!("prompt.send"));
        map
    }))
    .map_err(|error| error.to_string())
}

/**
 * The name a user message goes by from the moment it is written.
 *
 * The composer names the line it sends, so the row it draws, the row the queue
 * holds and the row the transcript records are one message under one id, and
 * the screen matches them by that id rather than by guessing. A command without
 * a usable name gets a fresh one.
 */
pub(super) fn message_id(command: &Command) -> String {
    command
        .at("messageId")
        .as_str()
        .filter(|id| {
            (8..=64).contains(&id.len())
                && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        })
        .map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_string)
}

/// Note that a message is waiting; `first` when it now leads the queue.
pub(super) async fn note_queued(
    database: &ChatDb,
    session_id: &str,
    queued: &Value,
    first: bool,
) -> Result<(), String> {
    let event = serde_json::from_value(json!({
        "type":"prompt.queued", "sessionId":session_id, "seq":0,
        "at":chrono::Utc::now().to_rfc3339(), "message":queued, "first":first
    }))
    .map_err(|error| error.to_string())?;
    database.append(event).await.map(|_| ())
}

/// Leave a message from Atelier or another chat in a chat's queue, to go when
/// the chat can take it.
pub(super) async fn leave_queued(database: &ChatDb, session_id: &str, text: &str, from: Value) -> Result<(), String> {
    let message = Command {
        kind: CommandKind::PromptQueue,
        fields: serde_json::Map::from_iter([
            ("sessionId".into(), json!(session_id)),
            ("text".into(), json!(text)),
            ("from".into(), from),
        ]),
    };
    let queued = WorkbenchRegistry::queue_prompt(database, &message).await?;
    note_queued(database, session_id, &queued, false).await
}

/// Record that a queued message has left the queue, sent or dropped.
async fn note_released(
    database: &ChatDb,
    session_id: &str,
    queued_id: &str,
    reason: &str,
) -> Result<(), String> {
    let event = serde_json::from_value(json!({
        "type":"prompt.released", "sessionId":session_id, "seq":0,
        "at":chrono::Utc::now().to_rfc3339(), "queuedId":queued_id, "reason":reason
    }))
    .map_err(|error| error.to_string())?;
    database.append(event).await.map(|_| ())
}

/**
 * Send a queued message, and put it back in the queue if the send is refused.
 *
 * The user wrote this message and chose to queue it. When the provider does not
 * accept it (a steering call the provider does not answer, or a driver that died
 * between the claim and the send), the message must stay where it was, still
 * queued and still sendable, rather than being lost (bw-r54j.3).
 */
async fn send_queued(
    database: &ChatDb,
    drivers: &RwLock<HashMap<String, Driver>>,
    session_id: &str,
    queued: &Value,
) -> Result<Value, String> {
    send_lines(database, drivers, session_id, std::slice::from_ref(queued)).await
}

/// Whether a queued line is one Atelier or another chat left waiting (it
/// carries `from`), with nothing attached: such lines may go together.
fn sent_on_its_own(queued: &Value) -> bool {
    queued["from"].is_object()
        && queued["images"].as_array().is_none_or(|images| images.is_empty())
        && !queued["parts"].is_array()
}

/**
 * Several queued lines as the one message they go as: their texts one after
 * another, under the first line's id, and a `from` that names them all, as
 * `6 messages: Message from chat "a" (×5), Worker "b" finished`. One line is
 * itself.
 */
fn combined(lines: &[Value]) -> Value {
    let Some(first) = lines.first() else {
        return Value::Null;
    };
    if lines.len() == 1 {
        return first.clone();
    }
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for line in lines {
        let label = line["from"]["label"].as_str().unwrap_or("Message");
        match counts.iter_mut().find(|(seen, _)| *seen == label) {
            Some((_, count)) => *count += 1,
            None => counts.push((label, 1)),
        }
    }
    let named: Vec<String> = counts
        .iter()
        .map(|(label, count)| if *count > 1 { format!("{label} (×{count})") } else { label.to_string() })
        .collect();
    let kind = &first["from"]["kind"];
    let mut from = json!({
        "kind": if lines.iter().all(|line| &line["from"]["kind"] == kind) { kind.clone() } else { json!("message") },
        "label": format!("{} messages: {}", lines.len(), named.join(", ")),
    });
    if lines.iter().any(|line| line["from"]["asks"] == true) {
        from["asks"] = json!(true);
    }
    // Watcher notes keep which watchers sent them, each once, in order: the
    // chat's filter sorts a message under the watcher that sent it.
    let mut watchers: Vec<Value> = Vec::new();
    for line in lines {
        let sent = &line["from"]["watcher"];
        if sent.is_object() && !watchers.contains(sent) {
            watchers.push(sent.clone());
        }
    }
    if let Some(first_watcher) = watchers.first() {
        from["watcher"] = first_watcher.clone();
        if watchers.len() > 1 {
            from["watchers"] = json!(watchers);
        }
    }
    let text: Vec<&str> = lines.iter().filter_map(|line| line["text"].as_str()).collect();
    let mut message = first.clone();
    message["text"] = json!(text.join("\n\n"));
    message["from"] = from;
    message
}

/**
 * Send queued lines as one message, and put every one back in the queue if
 * the send is refused.
 *
 * The user wrote these lines, or chose to queue them. When the provider does
 * not accept them (a steering call the provider does not answer, or a driver
 * that died between the claim and the send), they must stay where they were,
 * still queued and still sendable, rather than being lost (bw-r54j.3).
 */
async fn send_lines(
    database: &ChatDb,
    drivers: &RwLock<HashMap<String, Driver>>,
    session_id: &str,
    lines: &[Value],
) -> Result<Value, String> {
    let prompt = queued_as_prompt(session_id, &combined(lines))?;
    let result = {
        let live = drivers.read().await;
        let driver = live
            .get(session_id)
            .filter(|driver| !driver.is_closed())
            .cloned();
        drop(live);
        match driver {
            Some(driver) => {
                let (reply, answer) = oneshot::channel();
                match driver.send(DriverRequest::Command(prompt, reply)) {
                    Ok(()) => answer
                        .await
                        .map_err(|_| "the agent stopped before taking the message".to_string())
                        .and_then(|result| result),
                    Err(_) => Err("the agent is no longer attached to this chat".to_string()),
                }
            }
            None => Err("this chat has no agent attached to send to".to_string()),
        }
    };
    match result {
        Ok(value) => {
            for queued in lines {
                let queued_id = queued["id"].as_str().unwrap_or_default().to_string();
                database.forget_queued(queued_id.clone()).await?;
                note_released(database, session_id, &queued_id, "sent").await?;
            }
            Ok(value)
        }
        Err(error) => {
            for queued in lines {
                database.release_queued(queued["id"].as_str().unwrap_or_default().to_string()).await?;
                // A pushed line was drawn as sent. It is waiting again, and the
                // screen is told so.
                if queued["pushed"] == json!(true) {
                    let mut waiting = queued.clone();
                    waiting["pushed"] = json!(false);
                    note_queued(database, session_id, &waiting, false).await?;
                }
            }
            Err(error)
        }
    }
}

/**
 * Send the oldest queued message as soon as the chat has nothing in flight.
 *
 * Called after every reconciliation of an attached chat, which is what makes
 * this provider-neutral: the queue drains on the settled status every provider
 * already reports, not on any one adapter's idea of a finished turn. One
 * message per settle, in the order they were queued.
 */
async fn drain_queue(
    database: &ChatDb,
    drivers: &RwLock<HashMap<String, Driver>>,
    session_id: &str,
) {
    let Ok(Some(session)) = database.get_session(session_id.to_string()).await else {
        return;
    };
    let Some(driver) = drivers.read().await.get(session_id).filter(|d| !d.is_closed()).cloned()
    else { return };
    if driver.reload != ReloadState::Ready && session.state != "waiting_for_agents" {
        // Postponed, it first asks for the state of the keyring, which can take
        // seconds. What is queued does not wait for that.
        let postponed = driver.reload == ReloadState::Postponed;
        let queue_first = postponed && session.state == "idle" && database.queued_messages(session_id.to_string()).await.is_ok_and(|queued| !queued.is_empty());
        if !super::status::is_active(&session.state) && !queue_first {
            let _ = driver.send(DriverRequest::Settled);
        }
        if !postponed {
            return;
        }
    }
    // Only a finished turn drains the queue. A chat that stopped, failed or
    // went to sleep did not finish its turn, and sending the user's next
    // message into it would defeat the point of queueing. Those messages stay
    // queued until the user sends them manually.
    //
    // A chat waiting on a background task it started has finished its turn: that state
    // is only ever reached once the reply is over (status::resolve). It is
    // waiting on its own background work, which the queued message does not
    // depend on, so the queue drains here too. Keeping the message queued past
    // the end of the reply left it waiting on unrelated work (bw-ekpt.2).
    if session.state != "idle" && session.state != "waiting_for_agents" {
        return;
    }
    let Ok(Some(queued)) = database.take_queued(session_id.to_string(), None).await else {
        return;
    };
    // Lines Atelier and other chats left waiting next to each other go as one
    // message: six messages from a busy worker cost the chat one turn, not
    // six. The user's own lines are never merged.
    let mut lines = vec![queued];
    if sent_on_its_own(&lines[0]) {
        let waiting = database.queued_messages(session_id.to_string()).await.unwrap_or_default();
        let head = lines[0]["id"].clone();
        let after = waiting.into_iter().skip_while(|row| row["id"] != head).skip(1);
        for row in after.take_while(sent_on_its_own) {
            match database.take_queued(session_id.to_string(), row["id"].as_str().map(str::to_string)).await {
                Ok(Some(taken)) => lines.push(taken),
                _ => break,
            }
        }
    }
    if let Err(error) = send_lines(database, drivers, session_id, &lines).await {
        if let Ok(event) = serde_json::from_value(json!({
            "type":"error", "sessionId":session_id, "seq":0,
            "at":chrono::Utc::now().to_rfc3339(), "fatal":false,
            "message":format!("The queued message couldn't be sent and is still queued: {error}")
        })) {
            let _ = database.append(event).await;
        }
    }
}

/// Why a command to a chat's agent was not done.
enum Unanswered {
    /// The chat has no agent, or the agent ended before it read the command.
    Unread(String),
    Refused(String),
}

impl From<String> for Unanswered {
    fn from(why: String) -> Self {
        Self::Refused(why)
    }
}

struct LaunchGuard(Arc<std::sync::atomic::AtomicUsize>);
impl Drop for LaunchGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

async fn supervise_driver(
    database: ChatDb,
    session_id: String,
    mut driver: Box<dyn ProviderDriver>,
    mut requests: mpsc::UnboundedReceiver<DriverRequest>,
    queued: QueuedNotes,
) {
    let mut pending: Option<reload::Reload> = None;
    loop {
        match requests.try_recv() {
            Ok(request @ (DriverRequest::Reload(..) | DriverRequest::Settled)) => {
                let (reload, reply) = match request {
                    DriverRequest::Reload(reload, reply) => (reload, Some(reply)),
                    _ => match pending.take() {
                        Some(reload) => (reload, None),
                        None => continue,
                    },
                };
                let result = reload.apply(&database, &session_id, &mut driver, &mut pending).await;
                if let Err(reason) = &result {
                    requests.close();
                    if let Ok(event) = serde_json::from_value(json!({
                        "type":"error", "sessionId":session_id, "seq":0,
                        "at":chrono::Utc::now().to_rfc3339(), "fatal":false,
                        "message":format!("Could not reload agent. {reason}")
                    })) {
                        let _ = database.append(event).await;
                    }
                }
                let failed = result.is_err();
                if let Some(reply) = reply { let _ = reply.send(result); }
                if failed { return; }
                continue;
            }
            Ok(DriverRequest::Command(command, reply)) if command.kind == CommandKind::SessionStop => {
                // Only Stop cancels a reload. An interrupt can be a new message
                // that needs the new tools when the current turn ends.
                pending = None;
                // Stop must not wait on the agent it stops. Past the limit the
                // driver is closed as far as it will close and dropped here, so
                // nothing keeps draining it, and the registry ends the process.
                let Ok(result) = tokio::time::timeout(STOP_WAIT, driver.command(&command)).await else {
                    requests.close();
                    let _ = tokio::time::timeout(Duration::from_secs(1), driver.close()).await;
                    let _ = reply.send(Ok(json!({"ok":true,"detached":true,"unanswered":true})));
                    return;
                };
                let detached = result
                    .as_ref()
                    .ok()
                    .is_some_and(|value| value["detached"] == true);
                if detached {
                    requests.close();
                }
                let _ = reply.send(result);
                if detached {
                    return;
                }
                continue;
            }
            Ok(DriverRequest::Command(command, reply)) => {
                // Every prompt a chat's agent gets passes here, whichever
                // way it was sent, so queued notes go with the next one.
                let (command, notes) = with_queued_notes(&queued, &session_id, command);
                let moving_on = command.kind == CommandKind::PromptSend && questions::is_users_own(command.at("from"));
                let written_at = questions::written_at(&command);
                let result = driver.command(&command).await;
                let says = |word| result.as_ref().is_ok_and(|value| value[word] == true);
                let (unread, detached) = (says("unread"), says("detached"));
                if result.is_err() || unread {
                    queue_again(&queued, &session_id, notes);
                } else if moving_on {
                    questions::moved_on(&database, &session_id, written_at).await;
                }
                if unread {
                    // Dropping the reply is how its sender is told
                    // (`Unanswered::Unread`).
                    requests.close();
                    return;
                }
                if detached {
                    // Close before acknowledging Stop. An immediate next prompt
                    // must resume, rather than queue onto this retired driver.
                    requests.close();
                }
                let _ = reply.send(result);
                if detached {
                    return;
                }
                continue;
            }
            Ok(DriverRequest::HasAgent(reply)) => {
                let _ = reply.send(driver.has_agent());
                continue;
            }
            Ok(DriverRequest::WindowNow(reply)) => {
                let _ = reply.send(driver.window_now().await);
                continue;
            }
            Ok(DriverRequest::Close(command, reply)) => {
                // Close, like Stop, must not wait on the agent it releases. A
                // busy agent answered so late that the browser gave up and the
                // chat stayed open (bw-lid06). Past the limit the driver is
                // dropped here and the registry ends the process.
                let closing = async {
                    let result = driver.command(&command).await;
                    (result, driver.close().await)
                };
                let Ok((result, closed)) = tokio::time::timeout(CLOSE_WAIT, closing).await else {
                    let _ = reply.send(Ok(json!({"ok":true,"unanswered":true})));
                    return;
                };
                if let Err(error) = closed {
                    // Closing means Atelier has already detached this driver.
                    // A provider teardown failure is important conversation
                    // evidence, but cannot turn that completed detach into a
                    // refusal or leave the browser believing it is still live.
                    if let Ok(event) = serde_json::from_value(json!({
                        "type":"error", "sessionId":session_id, "seq":0,
                        "at":chrono::Utc::now().to_rfc3339(), "fatal":false,
                        "message":format!("the agent did not shut down cleanly: {error}")
                    })) {
                        let _ = database.append(event).await;
                    }
                }
                let _ = reply.send(result);
                return;
            }
            Ok(DriverRequest::Retire(reply)) => {
                let result = driver.retire().await;
                let _ = reply.send(result);
                return;
            }
            Err(mpsc::error::TryRecvError::Disconnected) => {
                let _ = driver.close().await;
                return;
            }
            Err(mpsc::error::TryRecvError::Empty) => {}
        }

        match tokio::time::timeout(Duration::from_millis(50), driver.next()).await {
            Ok(Ok(said)) if said["detached"] == true => {
                requests.close();
                return;
            }
            Ok(Ok(_)) => {}
            // A closed provider stream is terminal for this process handle.
            // Retire it; the registry's lazy prompt path will attach one fresh
            // run to the durable conversation. Keeping a dead handle around
            // makes later prompts claim to be Thinking with nobody reading.
            Ok(Err(error)) => {
                let cleanup =
                    tokio::time::timeout(Duration::from_millis(250), driver.close()).await;
                let cleanup = match cleanup {
                    Ok(Ok(_)) => "cleanup completed".to_string(),
                    Ok(Err(why)) => format!("cleanup failed: {why}"),
                    Err(_) => "cleanup timed out after 250ms".to_string(),
                };
                if let Ok(event) = serde_json::from_value(json!({
                    "type":"error", "sessionId":session_id, "seq":0,
                    "at":chrono::Utc::now().to_rfc3339(), "fatal":false,
                    "message":format!("Provider stream closed: {error}; {cleanup}")
                })) {
                    let _ = database.append(event).await;
                }
                return;
            }
            Err(_) => {}
        }
    }
}

/// How long Stop waits for a live chat's agent to answer before letting it go.
const STOP_WAIT: Duration = Duration::from_secs(5);

/// How long Close waits for a live chat's agent to release before ending it.
const CLOSE_WAIT: Duration = STOP_WAIT;

/// Cloning shares everything: a clone is another handle on the same chats,
/// which is what lets work that outlives one command, such as a move that
/// waits for a turn to end, continue with the registry.
#[derive(Clone)]
pub struct WorkbenchRegistry {
    database: ChatDb,
    factory: Arc<dyn SessionFactory>,
    drivers: Arc<RwLock<HashMap<String, Driver>>>,
    launching: Arc<std::sync::atomic::AtomicUsize>,
    paths: RegistryPaths,
    profiles: Profiles,
    /// The app's own settings, where the defaults that are Atelier's and not
    /// a provider's are kept (`routes::new_chat`). `None` in tests that start
    /// no chat on them.
    settings: Option<Arc<crate::db::Database>>,
    /// The sign-ins in flight, which belong to the process and not to a
    /// connection: a person who reloads the page mid-sign-in should find the
    /// same code waiting, not a new one (signin.rs).
    signins: Arc<super::signin::SignIns>,
    /// How many drivers of this process each chat has, from the launch until
    /// its stretch has been handed back — longer than the drivers map holds
    /// one, which releases before the process is closed and done writing.
    supervising: Supervising,
    /// The provider processes already known to be this server's own, by pid
    /// and start time. Ownership is read off a process while it runs, but a
    /// process being killed loses what it is read from — its environment and
    /// its group leader go first — while its marker still names the chat. Once
    /// ours, a process stays ours until it has been removed, so a chat being stopped is
    /// never drawn as another program's on the way down.
    owned: Arc<std::sync::Mutex<std::collections::HashSet<(u32, Option<String>)>>>,
    /// Notes about the other chats of a project queued for each chat between
    /// turns, sent with its next message (`note`, docs/designs/team-chats.md).
    queued: QueuedNotes,
    /// The answers on their way to a chat (`answer_question`).
    answering: questions::Answering,
}

/// What each chat is told with its next message.
type QueuedNotes = Arc<std::sync::Mutex<HashMap<String, Queued>>>;

#[derive(Default)]
struct Queued {
    /// About the other chats of its project, oldest first.
    notes: Vec<String>,
    /// What the ledger filed the chat under, from a message that had to wait.
    filing: Option<Value>,
}

/// The most notes queued for one chat; older ones give way.
const QUEUED_NOTES: usize = 8;

/// `command` with what is queued for its chat, when it is a prompt and there
/// is any: the notes go with it as `teamNotes`, for the driver to add as a block.
fn with_queued_notes(queued: &QueuedNotes, session_id: &str, command: Command) -> (Command, Queued) {
    if command.kind != CommandKind::PromptSend {
        return (command, Queued::default());
    }
    let Some(waiting) = queued.lock().unwrap().remove(session_id) else {
        return (command, Queued::default());
    };
    let mut command = command;
    if !waiting.notes.is_empty() {
        command.fields.insert("teamNotes".into(), json!(waiting.notes));
    }
    if let Some(filing) = &waiting.filing {
        command.fields.entry("ledgerFiling").or_insert_with(|| filing.clone());
    }
    (command, waiting)
}

/// Queue what a refused message took with it again, in front of what was
/// queued since.
fn queue_again(queued: &QueuedNotes, session_id: &str, taken: Queued) {
    if taken.notes.is_empty() && taken.filing.is_none() {
        return;
    }
    let mut queued = queued.lock().unwrap();
    let waiting = queued.entry(session_id.to_string()).or_default();
    let newer = std::mem::replace(&mut waiting.notes, taken.notes);
    waiting.notes.extend(newer);
    let over = waiting.notes.len().saturating_sub(QUEUED_NOTES);
    waiting.notes.drain(..over);
    waiting.filing = waiting.filing.take().or(taken.filing);
}

type Supervising = Arc<tokio::sync::Mutex<HashMap<String, usize>>>;

/// Count one more driver of a chat, and mark the chat as driven where a crash
/// cannot lose the mark.
async fn begin_supervising(
    supervising: &Supervising,
    database: &ChatDb,
    accounts: &Profiles,
    session_id: &str,
) {
    let mut counts = supervising.lock().await;
    let count = counts.entry(session_id.to_string()).or_default();
    *count += 1;
    if *count == 1 {
        let from = super::handback::stretch_start(database, session_id, accounts).await;
        let _ = database.begin_driving(session_id.to_string(), from).await;
    }
}

/// One driver of a chat has been removed and its process closed. The last one hands the
/// driven stretch back before the chat counts as undriven, so a follower never
/// sees it undriven with the stretch still ahead of its cursor.
async fn end_supervising(
    supervising: &Supervising,
    database: &ChatDb,
    accounts: &Profiles,
    session_id: &str,
) {
    let last = supervising.lock().await.get(session_id).copied() == Some(1);
    if last {
        super::handback::hand_back(database, session_id, accounts).await;
    }
    let mut counts = supervising.lock().await;
    let left = counts.get(session_id).copied().unwrap_or(1).saturating_sub(1);
    if left == 0 {
        counts.remove(session_id);
        let _ = database.end_driving(session_id.to_string()).await;
    } else {
        counts.insert(session_id.to_string(), left);
    }
}

impl WorkbenchRegistry {
    pub fn new(database: ChatDb, paths: RegistryPaths, factory: Arc<dyn SessionFactory>) -> Self {
        let profiles = Profiles::new(paths.profiles.clone(), paths.system.clone());
        let drivers = Arc::new(RwLock::new(HashMap::<String, Driver>::new()));
        let launching = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let live = Arc::downgrade(&drivers);
            let starts = launching.clone();
            let db = database.clone();
            let mut events = database.subscribe_all();
            handle.spawn(async move {
                let mut sweep = tokio::time::interval(Duration::from_secs(5));
                let mut settle = tokio::time::interval(RECONCILE_GAP);
                settle.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                let mut paced = ReconcilePace::default();
                loop {
                    let changed = tokio::select! {
                        _ = sweep.tick() => None,
                        _ = settle.tick(), if paced.waiting() => Some(paced.due(std::time::Instant::now())),
                        event = events.recv() => match event {
                            // A streamed piece of text or progress cannot change
                            // the chat's state, and one reconcile per piece read
                            // the chat and asked its runtime dozens of times a
                            // second while an answer streamed (bw-xeeqg.10).
                            Ok(event) if event.batch_from.is_none() && streams_only(event.event.kind) => continue,
                            Ok(event) => Some(paced.arrived(event.session_id, std::time::Instant::now())),
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => None,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    };
                    let Some(live) = live.upgrade() else { break };
                    if let Some(ids) = changed {
                        for id in ids {
                            // Initialization may publish events before the handle is
                            // registered. Attached runtimes alone own event refreshes.
                            if live.read().await.contains_key(&id) {
                                let _ = reconcile_session(&db, &live, &starts, &id).await;
                                drain_queue(&db, &live, &id).await;
                            }
                        }
                    } else if let Ok(active) = db.active_session_ids().await {
                        // The chats mid-turn and the ones with a runtime
                        // attached; asking the store for the first by state
                        // rather than loading every chat ever kept every five
                        // seconds (bw-fbzd.5).
                        let mut due: Vec<String> = live.read().await.keys().cloned().collect();
                        for id in active {
                            if !due.contains(&id) {
                                due.push(id);
                            }
                        }
                        for id in due {
                            let _ = reconcile_session(&db, &live, &starts, &id).await;
                            drain_queue(&db, &live, &id).await;
                        }
                    }
                }
            });
        }
        Self {
            database,
            factory,
            drivers,
            launching,
            paths,
            profiles,
            settings: None,
            signins: Arc::default(),
            supervising: Arc::default(),
            owned: Default::default(),
            queued: Default::default(),
            answering: Default::default(),
        }
    }

    pub fn database(&self) -> &ChatDb {
        &self.database
    }

    /// Read the app's own new-chat defaults from `settings`.
    pub fn with_settings(mut self, settings: Arc<crate::db::Database>) -> Self {
        self.settings = Some(settings);
        self
    }

    /// The command a chat starts from, with the app's own new-chat defaults
    /// filled in where it says nothing.
    ///
    /// Every way a chat is started comes through here: the new-chat dialog,
    /// an orchestrator's workers, tasks and workflow runs. A chat that already
    /// exists ignores these fields, so a resume is not changed by them.
    fn with_new_chat_defaults(&self, command: &Command) -> Command {
        let mut starting = command.clone();
        if let Some(settings) = &self.settings {
            starting
                .fields
                .entry("autoApprove")
                .or_insert_with(|| json!(crate::routes::new_chat::auto_approve_default(settings)));
        }
        starting
    }

    /// The provider of a chat that nobody chose one for: the user's default,
    /// or the first that can start on this computer.
    pub async fn default_provider(&self) -> Result<&'static dyn CliAdapter, String> {
        let chosen = self.settings.as_deref().map(crate::routes::new_chat::default_provider).transpose()?.flatten();
        match chosen {
            Some(cli) => Ok(cli),
            None => provider_cli::first_available().await.ok_or_else(|| "No provider is installed.".into()),
        }
    }

    /// The folder one account keeps its files in: the one the server booted
    /// with for the system account, the profile's own otherwise. An account
    /// that has been deleted names a path that is not there, and a read there
    /// answers empty rather than with another account's files.
    pub fn account_dir(&self, provider: &str, profile: Option<&str>) -> PathBuf {
        self.profiles.chat_dir(provider, profile)
    }

    /// The account a program is started on, or why it cannot be used.
    pub fn account(&self, provider: &str, profile: Option<&str>) -> Result<Account, String> {
        self.profiles.account(provider, profile)
    }

    pub fn accounts(&self) -> &Profiles {
        &self.profiles
    }

    /// The provider an account's or a project's settings command names, and
    /// where the command applies.
    fn site(&self, command: &Command) -> Result<(&'static dyn CliAdapter, Site), String> {
        let cli = provider_cli::find(&ProviderId::stored(Self::field(command, "provider")?))?;
        let scope = Self::settings_scope(command)?;
        if matches!(&scope, provider_settings::Scope::Project { path } if !path.is_absolute()) {
            return Err("projectPath must be absolute".into());
        }
        Ok((cli, self.site_of(cli, scope, Self::maybe(command, "profileId"))?))
    }

    fn site_of(&self, cli: &dyn CliAdapter, scope: provider_settings::Scope, profile: Option<&str>) -> Result<Site, String> {
        let provider = cli.about().id;
        Ok(Site {
            scope,
            home: self.paths.home.clone(),
            folder: self.account_dir(provider, profile),
            account: self.account(provider, profile)?,
        })
    }

    /// The answer to every command about MCP servers: the whole list, with the
    /// other accounts' servers filled in. The panel draws whatever it is
    /// handed, so an add or a remove that answered without them would blank
    /// them until the next read (bw-6ecp.2).
    fn mcp_answer(
        &self,
        cli: &dyn CliAdapter,
        site: &Site,
        command: &Command,
        mut listing: mcp_servers::Listing,
    ) -> Result<Value, String> {
        if site.project().is_none() {
            listing.elsewhere = self.mcp_elsewhere(cli, Self::maybe(command, "profileId"), &listing);
        }
        serde_json::to_value(listing).map_err(|e| e.to_string())
    }

    /// The servers this provider's OTHER accounts define, for the panel to name
    /// and offer to copy.
    ///
    /// Only for an account: a project's servers belong to the project and every
    /// account reads the same ones. A server this account already loads is left
    /// out: the point is to show what is missing here.
    fn mcp_elsewhere(&self, cli: &dyn CliAdapter, chosen: Option<&str>, mine: &mcp_servers::Listing) -> Vec<mcp_servers::Elsewhere> {
        let here = chosen.unwrap_or(super::profiles::SYSTEM);
        let mut out = Vec::new();
        for profile in self.profiles.list(cli.about().id).into_iter().filter(|profile| profile.id != here) {
            let scope = provider_settings::Scope::Account { profile_id: Some(profile.id.clone()) };
            let defined = self.site_of(cli, scope, Some(&profile.id)).and_then(|site| mcp_servers::defined(cli, &site));
            out.extend(
                defined
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|server| !mine.servers.iter().any(|own| own.id == server.id))
                    .map(|server| mcp_servers::Elsewhere {
                        account: profile.id.clone(),
                        account_name: profile.name.clone(),
                        server,
                    }),
            );
        }
        out
    }

    /// The files an agent-files command may use: every provider's, for the
    /// account the command names or the one the server booted with.
    fn agent_files<'a>(&'a self, command: &'a Command) -> AgentFiles<'a> {
        let profile = Self::maybe(command, "profileId");
        let readers = provider_cli::all().iter().filter_map(|cli| {
            let provider = cli.about().id;
            Some(agent_files::Reader {
                provider,
                account: cli.accounts().yes().map(|_| self.account_dir(provider, profile)),
                places: cli.agent_files().yes()?.places(),
            })
        });
        AgentFiles { home: &self.paths.home, project: Self::maybe(command, "projectPath").map(Path::new), readers: readers.collect() }
    }

    pub fn media_directory(&self) -> &Path {
        &self.paths.media
    }

    /// Every account this provider can be read on, as an id and its directory.
    pub fn every_account(&self, provider: &str) -> Vec<(String, PathBuf)> {
        self.profiles.everywhere(provider)
    }

    /// Which process has each chat open, partitioned by process provenance.
    ///
    /// A hold is found by reading a provider's own record directory, and each
    /// account keeps its own. Scanning only the directory the server booted
    /// with meant a chat open in a terminal on the work account read as
    /// nobody's (bw-5ihw.8).
    pub fn provider_ownership(&self, proc_root: &Path, now_ms: i64) -> ProviderOwnership {
        let mut ownership = ProviderOwnership::default();
        let mut owned = self.owned.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut present = std::collections::HashSet::new();
        for hold in external::external_sessions(|provider| self.account_directories(provider), proc_root, now_ms) {
            let pids = hold.pids.clone();
            let mut ours = hold.clone();
            let mut outside = hold;
            ours.pids.clear();
            outside.pids.clear();
            for pid in pids {
                let identity = external::process_identity(pid, proc_root);
                present.insert(identity.clone());
                if owned.contains(&identity) || external::owned_by_this_process(pid, proc_root) {
                    owned.insert(identity);
                    ours.pids.insert(pid);
                } else {
                    outside.pids.insert(pid);
                }
            }
            if !ours.pids.is_empty() {
                ownership.ours.push(ours);
            }
            if !outside.pids.is_empty() {
                ownership.external.push(outside);
            }
        }
        owned.retain(|identity| present.contains(identity));
        ownership
    }

    /// Holds outside this Atelier process. This is the only ownership view a
    /// browser or a command refusal may consume.
    pub fn external_sessions(&self, proc_root: &Path, now_ms: i64) -> Vec<ExternalSession> {
        self.provider_ownership(proc_root, now_ms).external
    }

    /// Every directory one provider's accounts live in.
    pub fn account_directories(&self, provider: &str) -> Vec<PathBuf> {
        self.profiles.everywhere(provider).into_iter().map(|(_, directory)| directory).collect()
    }

    pub async fn window_now(&self, session_id: &str) -> Option<Result<Value, String>> {
        let driver = self.drivers.read().await.get(session_id).cloned()?;
        let (reply, receive) = oneshot::channel();
        driver.send(DriverRequest::WindowNow(reply)).ok()?;
        Some(
            receive
                .await
                .unwrap_or_else(|_| Err("provider stopped before replying".into())),
        )
    }

    pub fn present(
        &self,
        args: &[String],
        stdin: &str,
        files: &std::collections::BTreeMap<String, Vec<u8>>,
        media: &Path,
    ) -> Result<String, String> {
        media::present_uploaded(args, stdin, files, media)
    }

    pub async fn capture_browser(
        &self,
        recipe: &BrowserRecipe,
        files: &std::collections::BTreeMap<String, Vec<u8>>,
    ) -> Result<BrowserCapture, String> {
        browser::capture_recipe(recipe, files).await
    }

    pub fn store_capture(
        &self,
        bytes: &[u8],
        label: &str,
        source: &str,
        media: &Path,
    ) -> Result<StoredCapture, String> {
        screen_check::store_static(bytes, label, source, media)
    }

    pub fn compare_captures(
        &self,
        before: &[u8],
        after: &[u8],
        media: &Path,
    ) -> Result<StoredComparison, String> {
        screen_check::compare_and_store(before, after, media)
    }

    /// Whether a driver of this process runs the chat, or has just gone and
    /// its stretch is not handed back yet. The record belongs to the driver
    /// for all of that time.
    pub async fn is_supervising(&self, session_id: &str) -> bool {
        self.supervising.lock().await.contains_key(session_id)
    }

    /// Hand back a chat left marked as driven by a driver that died with an
    /// earlier run of the server. A chat a driver of this process runs is not
    /// touched: its own ending hands it back.
    pub async fn hand_back_if_orphaned(&self, session_id: &str) {
        if self.is_supervising(session_id).await
            || !matches!(self.database.driven_from(session_id.to_string()).await, Ok(Some(_)))
        {
            return;
        }
        super::handback::hand_back(&self.database, session_id, &self.profiles).await;
        let counts = self.supervising.lock().await;
        if !counts.contains_key(session_id) {
            let _ = self.database.end_driving(session_id.to_string()).await;
        }
    }

    /// Hand back every chat whose driver died with the last run of the server.
    pub async fn hand_back_the_orphaned(&self) {
        for session_id in self.database.still_driving().await.unwrap_or_default() {
            self.hand_back_if_orphaned(&session_id).await;
        }
    }

    /// The chats this app is driving right now.
    pub async fn driving(&self) -> Vec<String> {
        self.drivers
            .read()
            .await
            .iter()
            .filter(|(_, driver)| !driver.is_closed())
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub async fn has_driver(&self, session_id: &str) -> bool {
        self.drivers
            .read()
            .await
            .get(session_id)
            .is_some_and(|driver| !driver.is_closed())
    }

    /// A test's stand-in for a live provider: the entry alone is what
    /// `has_driver` reads, and nothing is ever sent down it.
    #[cfg(test)]
    pub(crate) async fn pretend_driver(&self, session_id: &str) {
        let (requests, mut receiver) = mpsc::unbounded_channel();
        tokio::spawn(async move { while receiver.recv().await.is_some() {} });
        self.drivers.write().await.insert(
            session_id.to_string(),
            Driver {
                requests,
                reconcile: None,
                reload: ReloadState::Ready,
                provider: "pretend",
                build: None,
            },
        );
        begin_supervising(&self.supervising, &self.database, &self.profiles, session_id).await;
    }

    /// The stand-in driver going as a real one does: out of the map, then its
    /// process closed, then its stretch handed back.
    #[cfg(test)]
    pub(crate) async fn let_driver_go(&self, session_id: &str) {
        self.drivers.write().await.remove(session_id);
        end_supervising(&self.supervising, &self.database, &self.profiles, session_id).await;
    }

    /// The stand-in driver dying with the server: the mark stays, and nothing
    /// is handed back.
    #[cfg(test)]
    pub(crate) async fn lose_driver(&self, session_id: &str) {
        self.drivers.write().await.remove(session_id);
        self.supervising.lock().await.remove(session_id);
    }

    /// Reading by URL is the same operation as clicking a stored row. It does
    /// not attach a provider, but it heals stale state and starts the durable
    /// history import/follower needed by both entry paths.
    pub async fn looked_at(&self, session_id: &str) {
        let command = Command {
            kind: CommandKind::SessionOpen,
            fields: serde_json::Map::from_iter([("sessionId".into(), json!(session_id))]),
        };
        let _ = self.execute(&command).await;
    }

    async fn launch(&self, command: &Command) -> Result<Value, String> {
        self.launching
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let _launch = LaunchGuard(self.launching.clone());

        // Read first: the chat's provider is known once it is launched, and a
        // CLI replaced while the agent starts must count as newer than it.
        let builds = reload::installed_builds();
        let mut launched = self.factory.launch(self.database.clone(), command).await?;
        let Some(driver) = launched.driver.take() else {
            return Ok(launched.reply);
        };
        let mut drivers = self.drivers.write().await;
        if drivers
            .get(&launched.session_id)
            .is_some_and(|driver| !driver.is_closed())
        {
            drop(drivers);
            let mut driver = driver;
            let _ = driver.close().await;
            return Err(format!("session {} is already open", launched.session_id));
        }
        let (requests, receiver) = mpsc::unbounded_channel();
        let session_id = launched.session_id;
        let build = builds.get(driver.provider()).cloned().flatten();
        let owner = requests.clone();
        drivers.insert(
            session_id.clone(),
            Driver {
                requests,
                reconcile: driver.reconciler(),
                reload: ReloadState::Ready,
                provider: driver.provider(),
                build,
            },
        );
        drop(drivers);
        begin_supervising(&self.supervising, &self.database, &self.profiles, &session_id).await;
        let live = self.drivers.clone();
        let database = self.database.clone();
        let supervising = self.supervising.clone();
        let accounts = self.profiles.clone();
        let queued = self.queued.clone();
        tokio::spawn(async move {
            supervise_driver(database.clone(), session_id.clone(), driver, receiver, queued).await;
            let ours = {
                let mut live = live.write().await;
                let ours = live
                    .get(&session_id)
                    .is_some_and(|current| current.same_channel(&owner));
                if ours {
                    live.remove(&session_id);
                }
                ours
            };
            // Even a dropped completion callback leaves no active status. The
            // table is released first: every command looks in it, and none of
            // them should wait for this chat's database write.
            // A chat another agent already has is that agent's to answer for.
            if ours || !live.read().await.contains_key(&session_id) {
                if let Err(error) = questions::agent_ended(&database, &session_id).await {
                    tracing::warn!(session_id, %error, "what an ended agent left open could not be closed");
                }
            }
            if ours {
                let _ = super::status::reconcile(&database, &session_id, None).await;
            }
            end_supervising(&supervising, &database, &accounts, &session_id).await;
        });
        Ok(launched.reply)
    }

    /// Opening is only a read operation. If this process already owns the
    /// conversation, its driver and durable state are the source of truth;
    /// asking the provider factory to "open" it would incorrectly demote the
    /// live row to dormant and race a second driver against the first one.
    ///
    /// A driver is the usual proof of ownership, but not the only one. A local
    /// chat that has not been told which model to use is created awake and
    /// deliberately driverless — there is nothing to start until the model is
    /// known — and reading it by address is exactly what happens next, because
    /// starting a chat navigates straight to it. Judged on the driver alone
    /// that read demoted the chat to "Asleep" 116ms after it was made, which
    /// then dropped it out of the sidebar, whose live half keeps only what is
    /// awake. The chat the user had just asked for went to sleep on arrival
    /// (bw-u6cl.2).
    ///
    /// Deliberately narrow: only a local chat that is *still awake* and has no
    /// model yet. Once it is dormant this process no longer owns it and the
    /// stale-state healing below is right again — which is what
    /// `reading_by_address_reconciles_a_stale_saved_session` holds.
    /// A new chat on an account stopped at its stop level (`usage_stop`) is
    /// made without its agent: the user can open it and write in it, and it
    /// says why nothing can be sent. Its first message once the stop lifts
    /// starts the agent, as a new provider session, since it never had one.
    /// A brief it was started with waits in its queue. `None` when the chat
    /// is not new or its account may run.
    async fn start_held(&self, command: &Command) -> Result<Option<Value>, String> {
        if command.kind != CommandKind::SessionStart {
            return Ok(None);
        }
        if let Some(id) = Self::maybe(command, "sessionId") {
            if self.database.get_session(id.to_string()).await?.is_some() {
                return Ok(None);
            }
        }
        let stopped = Self::maybe(command, "provider")
            .and_then(|provider| super::usage_stop::stopped_level(provider, Self::maybe(command, "profileId")));
        let Some(level) = stopped else {
            return Ok(None);
        };
        let launched = self
            .factory
            .create_held(self.database.clone(), &self.with_new_chat_defaults(command))
            .await?;
        let session_id = launched.session_id.clone();
        super::usage_stop::tell(self, &session_id, level).await?;
        if let Some(text) = command
            .fields
            .get("brief")
            .and_then(|brief| brief["text"].as_str())
            .filter(|text| !text.trim().is_empty())
        {
            leave_queued(&self.database, &session_id, text, Value::Null).await?;
        }
        Ok(Some(launched.reply))
    }

    async fn already_live_open(&self, command: &Command) -> Result<Option<Value>, String> {
        let mut session = None;
        if let Some(id) = command.fields.get("sessionId").and_then(Value::as_str) {
            session = self.database.get_session(id.to_string()).await?;
        }
        if session.is_none() {
            if let Some(id) = command.fields.get("externalId").and_then(Value::as_str) {
                session = self.database.session_by_external_id(id.to_string()).await?;
            }
        }
        let Some(session) = session else {
            return Ok(None);
        };
        let awaiting_its_model = session.state != "dormant" && model_rows::waits_for_one(&session);
        // Made without its agent on a stopped account (`start_held`): awake
        // for as long as the stop holds, like a chat that waits for its model.
        let held = session.state != "dormant"
            && super::usage_stop::stopped_level(&session.provider, session.profile.as_deref()).is_some();
        if !self.has_driver(&session.id).await && !awaiting_its_model && !held {
            return Ok(None);
        }
        serde_json::to_value(session)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    /// Pass a root access command on to the root helper. The helper checks
    /// every approval's passkey signature itself, so this only relays.
    async fn root_helper(command: &Command) -> Result<Value, String> {
        let op = match command.kind {
            CommandKind::SudoStatus => "status",
            CommandKind::SudoApprove => "approve",
            CommandKind::SudoNarrow => "narrow",
            CommandKind::SudoDeny => "deny",
            CommandKind::SudoRevoke => "revoke",
            CommandKind::SudoUndo => "undo",
            CommandKind::SudoKeys => "keys",
            _ => "enroll",
        }
        .to_string();
        let mut request = Value::Object(command.fields.clone());
        request["op"] = Value::String(op.clone());
        let no_code = op == "enroll" && request.get("code").and_then(Value::as_str).is_none_or(str::is_empty);
        let with_password = op == "approve" && request.get("assertion").is_none_or(Value::is_null);
        let reply = tokio::task::spawn_blocking(move || {
            // Approved on this computer: the user types their password into
            // the password window instead of using a passkey. The window
            // opens in the background; the grant's status says it is open.
            if with_password {
                let id = request["id"].as_str().unwrap_or_default().to_string();
                let challenge = request["challenge"].as_str().ok_or("challenge is required")?.to_string();
                crate::root_grant::password::start(&id, &challenge);
                return crate::root_grant::call(serde_json::json!({ "op": "status", "id": id }));
            }
            // A passkey added in Settings without a code: get one as root,
            // through the system's password window.
            if no_code {
                request["code"] = crate::root_grant::elevate::enroll_code()?.into();
            }
            crate::root_grant::call(request)
        })
            .await
            .map_err(|error| error.to_string())??;
        Ok(match op.as_str() {
            "keys" | "enroll" | "narrow" => reply,
            _ => {
                let mut grant = reply["grant"].clone();
                crate::root_grant::password::annotate(&mut grant);
                grant
            }
        })
    }

    /// Disables root access from Settings, through the system's password window.
    async fn root_disable() -> Result<Value, String> {
        tokio::task::spawn_blocking(crate::root_grant::elevate::disable)
            .await
            .map_err(|error| error.to_string())??;
        Ok(serde_json::json!({}))
    }

    /// Enables root access from Settings: setup runs as root through the
    /// system's password window and hands back the code for the first passkey.
    async fn root_setup() -> Result<Value, String> {
        let code = tokio::task::spawn_blocking(crate::root_grant::elevate::setup)
            .await
            .map_err(|error| error.to_string())??;
        Ok(serde_json::json!({ "code": code }))
    }

    fn field<'a>(command: &'a Command, name: &str) -> Result<&'a str, String> {
        command
            .fields
            .get(name)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("{name} is required"))
    }

    /// A field the caller may leave out. Absent and empty read the same, so a
    /// screen that has nothing to put there can omit it or send "" and get the
    /// same answer either way.
    /// The `scope`, `profileId` and `projectPath` fields as one scope.
    fn settings_scope(command: &Command) -> Result<provider_settings::Scope, String> {
        serde_json::from_value(Value::Object(command.fields.clone())).map_err(|_| {
            "scope must be account, or project with an absolute projectPath".to_string()
        })
    }

    fn maybe<'a>(command: &'a Command, name: &str) -> Option<&'a str> {
        command
            .fields
            .get(name)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
    }

    /// The answer to a sign-in command. Who signed in to an added account is
    /// kept, for a provider that is asked again before every start.
    fn signed_in(
        &self,
        cli: &'static dyn CliAdapter,
        account: &Account,
        progress: super::signin::Progress,
    ) -> Result<Value, String> {
        if let (Account::Added(added), Some(standing @ Standing::SignedIn { .. })) = (account, &progress.standing) {
            if cli.accounts().or_refuse()?.confirm_every_start() {
                self.profiles.keep_person(cli.about().id, &added.id, standing.who())?;
            }
        }
        serde_json::to_value(progress).map_err(|why| why.to_string())
    }

    async fn change_plugins(&self, command: &Command, change: Change<'_>) -> Result<Value, String> {
        let (cli, site) = self.site(command)?;
        extensions::change(cli, &site, change).await
    }

    async fn driver_command(&self, command: &Command) -> Result<Value, String> {
        self.give(command).await.map_err(|unanswered| match unanswered {
            Unanswered::Unread(why) | Unanswered::Refused(why) => why,
        })
    }

    /// Give a command to the driver of its chat.
    async fn give(&self, command: &Command) -> Result<Value, Unanswered> {
        let session_id = Self::field(command, "sessionId")?;
        let closing = command.kind == CommandKind::SessionClose;
        let driver = if closing {
            self.drivers.write().await.remove(session_id)
        } else if command.kind == CommandKind::SessionStop {
            // A replacement may already be starting. Revoke its continuation
            // before waiting for the supervisor to process Stop.
            self.drivers.write().await.get_mut(session_id).map(|driver| {
                driver.reload = ReloadState::Ready;
                driver.clone()
            })
        } else {
            self.drivers.read().await.get(session_id).cloned()
        }
        .ok_or_else(|| Unanswered::Unread(format!("no live session {session_id}")))?;
        let (reply, receive) = oneshot::channel();
        let request = if closing {
            DriverRequest::Close(command.clone(), reply)
        } else {
            DriverRequest::Command(command.clone(), reply)
        };
        driver
            .send(request)
            .map_err(|_| Unanswered::Unread(format!("provider for {session_id} stopped")))?;
        if closing {
            let reply = tokio::time::timeout(CLOSE_WAIT + Duration::from_secs(3), receive).await;
            match reply {
                Ok(Ok(Ok(value))) if value["unanswered"] != true => return Ok(value),
                Ok(Ok(Err(error))) => return Err(error.into()),
                _ => {}
            }
            // Already out of the table, so nothing sends to it again. What it
            // left running is ended now, and the chat sleeps as any closed
            // chat does.
            tracing::warn!(session_id, "the agent did not respond to Close in time; it was ended");
            let _ = self.prepare_unattached(command, false).await;
            self.mark_dormant(session_id).await?;
            return Ok(json!({"ok":true,"unanswered":true}));
        }
        if command.kind != CommandKind::SessionStop {
            return receive
                .await
                .map_err(|_| Unanswered::Unread(format!("provider for {session_id} stopped before replying")))?
                .map_err(Unanswered::Refused);
        }
        // Stop is what a person presses when the chat will not answer, so it
        // must not wait for the chat to answer it. The supervisor gives up on
        // the agent after STOP_WAIT; this wait is only the backstop for a
        // supervisor stuck before it read the request.
        let reply = tokio::time::timeout(STOP_WAIT + Duration::from_secs(3), receive).await;
        match reply {
            Ok(Ok(Ok(value))) if value["unanswered"] != true => return Ok(value),
            Ok(Ok(Err(error))) => return Err(error.into()),
            Ok(Err(_)) => return Err(format!("provider for {session_id} stopped before replying").into()),
            _ => {}
        }
        {
            let mut live = self.drivers.write().await;
            if live
                .get(session_id)
                .is_some_and(|current| current.same_channel(&driver))
            {
                live.remove(session_id);
            }
        }
        tracing::warn!(session_id, "the agent did not respond Stop in time; it was ended");
        // The process this app started for the chat is ended now, not at the
        // next message: it may still be running tools. A process started by
        // another program is left alone.
        let _ = self.prepare_unattached(command, false).await;
        self.mark_stopped(session_id).await?;
        Ok(json!({"ok":true,"detached":true,"unanswered":true}))
    }

    /// Asleep, as a closed chat is.
    async fn mark_dormant(&self, session_id: &str) -> Result<(), String> {
        let session = self
            .database
            .get_session(session_id.to_string())
            .await?
            .ok_or_else(|| format!("no session {session_id}"))?;
        if session.state != "dormant" {
            self.database
                .update_session(
                    session_id.to_string(),
                    crate::workbench::store::SessionPatch {
                        state: Some("dormant".into()),
                        ..Default::default()
                    },
                    None,
                )
                .await?;
            let event: crate::workbench::protocol::Event = serde_json::from_value(json!({
                "type":"session.state","sessionId":session_id,"seq":0,
                "at":chrono::Utc::now().to_rfc3339(),"state":"dormant","label":"Asleep"
            }))
            .map_err(|error| error.to_string())?;
            self.database.append(event).await?;
        }
        Ok(())
    }

    async fn mark_stopped(&self, session_id: &str) -> Result<(), String> {
        let session = self
            .database
            .get_session(session_id.to_string())
            .await?
            .ok_or_else(|| format!("no session {session_id}"))?;
        if session.state != "stopped" {
            self.database
                .append(
                    serde_json::from_value(json!({
                        "type":"session.state", "sessionId":session_id, "seq":0,
                        "at":chrono::Utc::now().to_rfc3339(), "state":"stopped", "label":"Stopped"
                    }))
                    .map_err(|error| error.to_string())?,
                )
                .await?;
        }
        Ok(())
    }

    /// Establish the only state from which a driverless command may proceed.
    ///
    /// A genuine outside owner blocks unless the caller explicitly requested
    /// takeover. A surviving process from one of our retired drivers is not
    /// outside ownership and is reaped before a replacement is launched. Thus
    /// neither a false external refusal nor two Atelier-owned providers can be
    /// produced by a dropped driver stream.
    async fn prepare_unattached(&self, command: &Command, takeover: bool) -> Result<(), String> {
        let session = if let Ok(id) = Self::field(command, "sessionId") {
            self.database.get_session(id.to_string()).await?
        } else if let Ok(id) = Self::field(command, "externalId") {
            self.database.session_by_external_id(id.to_string()).await?
        } else {
            None
        };
        let external_id = session
            .as_ref()
            .and_then(|row| row.external_id.as_deref())
            .or_else(|| command.fields.get("externalId").and_then(Value::as_str));
        let Some(external_id) = external_id else {
            return Ok(());
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        let ownership = self.provider_ownership(Path::new("/proc"), now);
        let outside = ownership
            .external
            .iter()
            .filter(|hold| hold.id.eq_ignore_ascii_case(external_id))
            .flat_map(|hold| hold.pids.iter().copied())
            .collect::<std::collections::BTreeSet<_>>();
        if !outside.is_empty() && !takeover {
            return Err("This chat is open in another app".into());
        }
        let mut pids = ownership
            .ours
            .iter()
            .filter(|hold| hold.id.eq_ignore_ascii_case(external_id))
            .flat_map(|hold| hold.pids.iter().copied())
            .collect::<std::collections::BTreeSet<_>>();
        if takeover {
            pids.extend(outside);
        }
        for pid in &pids {
            if let Err(error) = super::external::terminate_pid(*pid) {
                // It can release between discovery and the signal. Only a PID
                // that still exists turns that harmless race into a refusal.
                if super::external::pid_alive(*pid, Path::new("/proc")) {
                    return Err(format!(
                        "Could not stop the program that has this chat open: {error}"
                    ));
                }
            }
        }
        let until = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        while tokio::time::Instant::now() < until {
            if pids
                .iter()
                .all(|pid| !super::external::pid_alive(*pid, Path::new("/proc")))
            {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        Err(if takeover {
            "Chat is still active elsewhere.".into()
        } else {
            "Atelier's previous provider process is still shutting down.".into()
        })
    }

    /// Set where a chat's workers run, or disable them with null. An idle
    /// agent is released so its next message reconnects with the orchestrator
    /// role (or without it); the conversation is kept. A busy one picks it up
    /// on its next connection.
    /// What a chat's workers could start on: the models and efforts the
    /// chosen provider account offered last, in this chat's project if it has
    /// run there. Empty lists when that account has never run.
    async fn worker_models(&self, command: &Command) -> Result<Value, String> {
        // A chat names its project through its session; a workflow, which has
        // no chat yet, names the project itself.
        let project_path = match Self::maybe(command, "sessionId") {
            Some(session_id) => {
                self.database
                    .get_session(session_id.to_string())
                    .await?
                    .ok_or_else(|| format!("session {session_id} does not exist"))?
                    .project_path
            }
            None => Self::field(command, "projectPath")?.to_string(),
        };
        let provider = Self::field(command, "provider")?;
        let profile = Self::maybe(command, "profileId")
            .filter(|id| *id != super::profiles::SYSTEM)
            .unwrap_or_default();
        let lists = super::provider_models::lists(&self.database, provider, profile, &project_path, None).await;
        let list = |field: &str| match &lists[field] {
            Value::Array(items) => Value::Array(items.clone()),
            _ => json!([]),
        };
        Ok(json!({"models": list("models"), "efforts": list("efforts")}))
    }

    /// The rows of the model list an account offers.
    async fn account_models(&self, command: &Command, provider: &str) -> Vec<Value> {
        let profile = Self::maybe(command, "profileId")
            .filter(|id| *id != super::profiles::SYSTEM)
            .unwrap_or_default();
        super::provider_models::lists(&self.database, provider, profile, "", None).await["models"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    /// An account's saved defaults, with the row of the model list its default
    /// model is on now: the model a new chat runs.
    async fn with_default_model(
        &self,
        command: &Command,
        provider: &str,
        defaults: super::provider_defaults::ProviderDefaults,
    ) -> Result<Value, String> {
        let rows = self.account_models(command, provider).await;
        let default = model_rows::default_model(provider, &rows, defaults.model.as_deref());
        let mut answer = serde_json::to_value(defaults).map_err(|error| error.to_string())?;
        answer["defaultModel"] = default;
        Ok(answer)
    }

    /// Refuse a default effort that the default model lacks, for a provider
    /// that saves the two together.
    async fn check_default_effort(&self, command: &Command, provider: &str, rows: &[Value], saved: Option<&str>, effort: &str) -> Result<(), String> {
        let together = crate::provider_cli::find(&ProviderId::stored(provider))?.defaults().yes().is_some_and(|defaults| defaults.effort_is_of_its_model());
        let default = model_rows::default_model(provider, rows, saved);
        let Some(model) = default["value"].as_str().filter(|_| together) else { return Ok(()) };
        let profile = Self::maybe(command, "profileId").filter(|id| *id != super::profiles::SYSTEM).unwrap_or_default();
        let efforts = super::provider_models::efforts_of(provider, profile, "", model).await;
        let lacks = efforts.as_ref().and_then(Value::as_array).is_some_and(|efforts| !efforts.iter().any(|row| row["value"] == effort));
        if lacks {
            return Err(format!("The default model, {}, does not have this effort.", default["displayName"].as_str().unwrap_or(model)));
        }
        Ok(())
    }

    /// The models and efforts an account offers, for a setting that picks a
    /// default before any chat runs. Read from the provider's CLI; the app
    /// keeps no list of its own (`workbench::provider_models`). With a `model`,
    /// the efforts are the ones of that model.
    async fn provider_models(&self, command: &Command) -> Result<Value, String> {
        let provider = Self::field(command, "provider")?;
        let profile = Self::maybe(command, "profileId")
            .filter(|id| *id != super::profiles::SYSTEM)
            .unwrap_or_default();
        let project_path = Self::maybe(command, "projectPath").unwrap_or_default();
        Ok(super::provider_models::lists(&self.database, provider, profile, project_path, Self::maybe(command, "model")).await)
    }

    async fn set_workers(&self, command: &Command) -> Result<Value, String> {
        let session_id = Self::field(command, "sessionId")?;
        let session = self
            .database
            .get_session(session_id.to_string())
            .await?
            .ok_or_else(|| format!("session {session_id} does not exist"))?;
        let choice = match command.at("workers") {
            Value::Null => Value::Null,
            value => {
                let choice: crate::workbench::store::WorkersChoice = serde_json::from_value(value.clone())
                    .map_err(|error| format!("workers must be a provider and account: {error}"))?;
                serde_json::to_value(choice).map_err(|error| error.to_string())?
            }
        };
        let event: crate::workbench::protocol::Event = serde_json::from_value(json!({
            "type":"session.pinned", "sessionId":session.id, "seq":0,
            "at":chrono::Utc::now().to_rfc3339(), "workers":choice,
            "permissionMode":Value::Null, "model":Value::Null,
            "effort":Value::Null, "collaborationMode":Value::Null
        }))
        .map_err(|error| error.to_string())?;
        self.database.append(event).await?;
        let mid_turn = matches!(
            session.state.as_str(),
            "starting" | "thinking" | "streaming" | "running_tool" | "waiting_for_agents" | "waiting_permission"
        );
        if !mid_turn {
            self.retire_agent(session_id).await;
        }
        Ok(json!({"ok":true}))
    }

    /// Whether this change of mode takes a new start of the agent.
    async fn mode_needs_restart(&self, command: &Command) -> Result<bool, String> {
        let Some(session) = self.database.get_session(Self::field(command, "sessionId")?.to_string()).await? else {
            return Ok(false);
        };
        let modes = provider_cli::find(&ProviderId::stored(&session.provider))?.modes();
        let wanted = Self::field(command, "mode")?;
        Ok(wanted != session.permission_mode && (modes.needs_restart(wanted) || modes.needs_restart(&session.permission_mode)))
    }

    /// Start a chat's agent again on what the chat is now set to: when its
    /// turn ends, or with the next message where no turn is open.
    async fn restart_agent(&self, session_id: &str) -> Result<(), String> {
        let session = self.database.get_session(session_id.to_string()).await?;
        if session.is_some_and(|session| super::status::is_active(&session.state)) {
            let registry = self.clone();
            let id = session_id.to_string();
            tokio::spawn(async move {
                if let Err(error) = registry.reload(&id, ReloadReason::Mode).await {
                    tracing::warn!(%id, %error, "Could not restart an agent in its new mode");
                }
            });
            return Ok(());
        }
        self.retire_agent(session_id).await;
        Ok(())
    }

    /// Close a chat's agent. The next message starts another.
    async fn retire_agent(&self, session_id: &str) {
        let driver = self.drivers.write().await.remove(session_id);
        if let Some(driver) = driver {
            let (reply, receive) = oneshot::channel();
            if driver.send(DriverRequest::Retire(reply)).is_ok() {
                let _ = receive.await;
            }
        }
    }

    pub(super) async fn pin_saved_session(database: &ChatDb, command: &Command) -> Result<Value, String> {
        let session_id = Self::field(command, "sessionId")?;
        let mut session = database
            .get_session(session_id.to_string())
            .await?
            .ok_or_else(|| format!("session {session_id} does not exist"))?;
        match command.kind {
            CommandKind::SessionAutoApprove => {
                let on = command
                    .at("on")
                    .as_bool()
                    .ok_or_else(|| "on must be true or false".to_string())?;
                let event: crate::workbench::protocol::Event = serde_json::from_value(json!({
                    "type":"session.pinned", "sessionId":session.id, "seq":0,
                    "at":chrono::Utc::now().to_rfc3339(), "autoApprove":on,
                    "permissionMode":Value::Null, "model":Value::Null,
                    "effort":Value::Null, "collaborationMode":Value::Null
                }))
                .map_err(|error| error.to_string())?;
                database.append(event).await?;
                return Ok(json!({"ok":true}));
            }
            CommandKind::SessionMode => {
                let mode = Self::field(command, "mode")?;
                let cli = provider_cli::find(&ProviderId::stored(&session.provider))?;
                // What its agent offered last, or before any agent, the modes
                // of its provider.
                let menu = database.offered_menu(session_id.to_string()).await?;
                let offered = menu["permissionModes"].as_array().filter(|modes| !modes.is_empty());
                let known = offered.map_or_else(|| cli.modes().find(mode).is_some(), |modes| modes.iter().any(|offered| offered == mode));
                if !known {
                    return Err(super::acp::client::mode_not_offered(cli, mode));
                }
                session.permission_mode = mode.to_string();
            }
            CommandKind::SessionModel => {
                let model = Self::field(command, "model")?;
                let menu = database.offered_menu(session_id.to_string()).await?;
                let rows = menu["models"].as_array().map(Vec::as_slice).unwrap_or_default();
                let chosen = model_rows::chosen(&session.provider, model);
                if chosen.is_some_and(|model| !rows.iter().any(|row| row["value"] == model || row["resolvedModel"] == model)) {
                    let cli = provider_cli::find(&ProviderId::stored(&session.provider))?;
                    return Err(format!("This chat can't use the model \"{model}\": {} doesn't offer it.", cli.about().spoken));
                }
                session.model = chosen.map(|model| model_rows::exact(&session.provider, rows, model));
            }
            CommandKind::SessionEffort => {
                session.effort = Some(Self::field(command, "effort")?.to_string());
            }
            CommandKind::SessionCollaborationMode => {
                session.collaboration_mode = Some(Self::field(command, "mode")?.to_string());
            }
            CommandKind::SessionConfigOption => {
                let config_id = Self::field(command, "configId")?;
                let value = command
                    .fields
                    .get("value")
                    .filter(|value| value.is_boolean() || value.is_string())
                    .ok_or_else(|| {
                        "a session config value must be a boolean or string".to_string()
                    })?;
                let menu = database.offered_menu(session_id.to_string()).await?;
                let option = menu["configOptions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|option| option["id"] == config_id)
                    .ok_or_else(|| format!("session option {config_id} is not available"))?;
                match option["type"].as_str() {
                    Some("boolean") if value.is_boolean() => {}
                    Some("select")
                        if value.as_str().is_some_and(|selected| {
                            option["options"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .any(|choice| choice["value"] == selected)
                        }) => {}
                    Some("boolean") => {
                        return Err(format!("session option {config_id} requires a boolean"))
                    }
                    Some("select") => {
                        return Err(format!(
                            "session option {config_id} does not offer that value"
                        ))
                    }
                    _ => {
                        return Err(format!(
                            "session option {config_id} has an unsupported type"
                        ))
                    }
                }
                let event: crate::workbench::protocol::Event = serde_json::from_value(json!({
                    "type":"session.pinned", "sessionId":session.id, "seq":0,
                    "at":chrono::Utc::now().to_rfc3339(), "permissionMode":Value::Null,
                    "model":Value::Null, "effort":Value::Null, "collaborationMode":Value::Null,
                    "configOptions":[{"id":config_id,"currentValue":value}]
                }))
                .map_err(|error| error.to_string())?;
                database.append(event).await?;
                return Ok(json!({"ok":true}));
            }
            _ => return Err("command is not a session setting".into()),
        }
        let event: crate::workbench::protocol::Event = serde_json::from_value(json!({
            "type":"session.pinned", "sessionId":session.id, "seq":0,
            "at":chrono::Utc::now().to_rfc3339(),
            "permissionMode":session.permission_mode, "model":session.model,
            "clearModel":command.kind == CommandKind::SessionModel && session.model.is_none(),
            "effort":session.effort, "collaborationMode":session.collaboration_mode
        }))
        .map_err(|error| error.to_string())?;
        database.append(event).await?;
        // Choosing a model makes a chat that needs one usable, and this says
        // so. It said it whatever the chat was doing, so picking a model in the
        // middle of a turn drew that turn as finished — the clock stopped, the
        // row left the working list, and nothing afterwards put it right
        // (bw-xfb4).
        if command.kind == CommandKind::SessionModel
            && session.model.is_some()
            && model_rows::needed_to_start(&session.provider)
            && !matches!(
                session.state.as_str(),
                "thinking"
                    | "streaming"
                    | "running_tool"
                    | "waiting_for_agents"
                    | "waiting_permission"
            )
        {
            let ready: crate::workbench::protocol::Event = serde_json::from_value(json!({
                "type":"session.state", "sessionId":session.id, "seq":0,
                "at":chrono::Utc::now().to_rfc3339(), "state":"idle", "label":"Ready"
            }))
            .map_err(|error| error.to_string())?;
            database.append(ready).await?;
        }
        Ok(json!({"ok":true}))
    }

    /// Close the idle provider processes of every chat on one account, after
    /// that account has been signed in again.
    ///
    /// A provider program reads its login when it starts, and one whose login
    /// expired has given up on it: the chat that said "OAuth session expired"
    /// would say it again on the next message, even with a fresh login on
    /// disk. Retiring keeps the conversation, so the next message attaches a
    /// new process that resumes it on the new login. A chat mid-answer is left
    /// alone; it is not the one that failed.
    pub async fn retire_idle_on_account(&self, provider: &str, profile_id: &str) {
        let chosen = (profile_id != super::profiles::SYSTEM).then(|| profile_id.to_string());
        let mut ids: Vec<String> = self.drivers.read().await.keys().cloned().collect();
        ids.extend(self.database.chats_told_to_sign_in().await.unwrap_or_default());
        ids.sort();
        ids.dedup();
        for session_id in ids {
            let Ok(Some(session)) = self.database.get_session(session_id.clone()).await else {
                continue;
            };
            if session.provider != provider
                || session.profile != chosen
                || matches!(
                    session.state.as_str(),
                    "starting" | "thinking" | "streaming" | "running_tool" | "waiting_for_agents" | "waiting_permission"
                )
            {
                continue;
            }
            let driver = self.drivers.write().await.remove(&session_id);
            if let Some(driver) = driver {
                let (reply, receive) = oneshot::channel();
                if driver.send(DriverRequest::Retire(reply)).is_ok() {
                    let _ = receive.await;
                }
            }
            // Every chat whose transcript still asks to sign in to this
            // account, attached or not: its notice is cleared here, and the
            // chat says what to do now.
            let _ = self.after_signing_in(&session, profile_id).await;
        }
    }

    /// Providers can assign their own condition IDs. Resolve each outstanding
    /// request by its original ID so the transcript and sidebar agree.
    async fn sign_in_resolutions(&self, session_id: &str) -> Result<Vec<Event>, String> {
        self.database.current_notices(session_id.to_string()).await?
            .into_iter()
            .filter(|signal| signal["kind"] == "authentication")
            .map(|signal| serde_json::from_value(json!({
                "type":"provider.message", "sessionId":session_id, "seq":0,
                "at":chrono::Utc::now().to_rfc3339(),
                "signal":{
                    "id":signal["id"], "kind":"authentication", "phase":"resolved",
                    "severity":"info", "scope":signal["scope"]
                }
            })).map_err(|error| error.to_string()))
            .collect()
    }

    async fn after_signing_in(&self, session: &crate::workbench::store::Session, profile_id: &str) -> Result<(), String> {
        let mut events = self.sign_in_resolutions(&session.id).await?;
        if events.is_empty() {
            return Ok(());
        }
        let name = self
            .profiles
            .list(&session.provider)
            .into_iter()
            .find(|profile| profile.id == profile_id)
            .map(|profile| profile.name)
            .unwrap_or_else(|| profile_id.to_string());
        // Theirs to act on, so drawn by default: an aside with no audience is
        // the app talking about itself and starts hidden.
        let notice: crate::workbench::protocol::Event = serde_json::from_value(json!({
            "type":"notice", "sessionId":session.id, "seq":0, "at":chrono::Utc::now().to_rfc3339(),
            "text":format!("Signed in to {name}. Send your message again to continue."),
            "family":"background", "audience":"you"
        }))
        .map_err(|error| error.to_string())?;
        let state: crate::workbench::protocol::Event = serde_json::from_value(json!({
            "type":"session.state", "sessionId":session.id, "seq":0,
            "at":chrono::Utc::now().to_rfc3339(), "state":"idle", "label":"Idle"
        }))
        .map_err(|error| error.to_string())?;
        events.extend([notice, state]);
        self.database.append_many(events).await?;
        Ok(())
    }

    /// Move the next turn to another login, or to another provider, while
    /// keeping this local chat. Provider CLIs choose their account at process
    /// startup, so this cannot be an in-process setting change. A provider is
    /// changed the same way: the old conversation is left, and a new one there
    /// is handed this chat's past.
    async fn switch_profile(&self, command: &Command) -> Result<Value, String> {
        let session_id = Self::field(command, "sessionId")?;
        let profile_id = Self::field(command, "profileId")?;
        let mut session = self
            .database
            .get_session(session_id.to_string())
            .await?
            .ok_or_else(|| format!("no session {session_id}"))?;
        let provider = command
            .fields
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or(&session.provider)
            .to_string();
        let cli = provider_cli::find(&ProviderId::stored(&provider))?;
        cli.accounts().or_refuse()?;
        let profile = self
            .profiles
            .list(&provider)
            .into_iter()
            .find(|profile| profile.id == profile_id)
            .ok_or_else(|| format!("There is no {} account \"{profile_id}\".", cli.about().name))?;
        let chosen = (!profile.system).then(|| profile.id.clone());
        let moving = provider != session.provider;
        if !moving && session.profile == chosen {
            return Ok(json!({"ok":true,"profile":chosen}));
        }
        if matches!(
            session.state.as_str(),
            "starting" | "thinking" | "streaming" | "running_tool" | "waiting_for_agents" | "waiting_permission"
        ) {
            return Err("Wait for the current response to finish before changing accounts.".into());
        }

        let context = self.database.account_handoff(session_id.to_string()).await?;

        // Remove first so a prompt arriving after the reply always takes the
        // lazy attach path. Retiring closes only the process; unlike Chat Close
        // it does not end the conversation or add an Asleep transition.
        // Taken out in its own statement: bound in the `if let`, the table's
        // write lock stayed locked until the provider had retired.
        let retiring = self.drivers.write().await.remove(session_id);
        if let Some(driver) = retiring {
            let (reply, receive) = oneshot::channel();
            driver
                .send(DriverRequest::Retire(reply))
                .map_err(|_| format!("provider for {session_id} stopped"))?;
            receive
                .await
                .map_err(|_| format!("provider for {session_id} stopped before switching"))??;
        }

        if context.is_empty() {
            self.database.clear_account_handoff(session_id.to_string()).await?;
        } else {
            self.database
                .save_account_handoff(session_id.to_string(), context)
                .await?;
        }

        if moving {
            // Model, effort and permissions are the provider's own words, so
            // the chat takes the ones a new chat there would start with.
            let starting = super::provider::new_session(
                &Command {
                    kind: CommandKind::SessionProfile,
                    fields: serde_json::Map::from_iter([
                        ("provider".into(), json!(provider)),
                        ("profileId".into(), json!(profile_id)),
                        ("projectId".into(), json!(session.project_id)),
                        ("projectPath".into(), json!(session.project_path)),
                        ("cwd".into(), json!(session.cwd)),
                    ]),
                },
                session.id.clone(),
                None,
                &self.profiles,
            )?;
            session.provider = starting.provider;
            session.model = starting.model;
            session.permission_mode = starting.permission_mode;
            session.effort = starting.effort;
            session.collaboration_mode = None;
        }
        session.profile = chosen.clone();
        session.external_id = None;
        let notice = if moving {
            format!(
                "Switched to {}. The next message continues this conversation there.",
                super::references::provider_name(&provider)
            )
        } else {
            format!("Account changed to {}. The next message continues this conversation there.", profile.name)
        };
        // Commit the new identity and the end of the old account's requests
        // together. Live readers must see the resolutions first.
        let mut events = self.sign_in_resolutions(session_id).await?;
        events.push(super::provider::started_event(&session, false)?);
        events.push(super::provider::notice_event(session_id, &notice)?);
        events.push(serde_json::from_value(json!({
            "type":"session.state", "sessionId":session_id, "seq":0,
            "at":chrono::Utc::now().to_rfc3339(), "state":"dormant", "label":"Asleep"
        })).map_err(|error| error.to_string())?);
        if moving {
            self.database.move_provider(&session, events).await?;
        } else {
            self.database.append_many(events).await?;
        }
        Ok(json!({"ok":true,"profile":chosen,"moved":moving}))
    }

    /// Move an idle chat to another checkout of its project. The agent is
    /// retired so the next message starts it in the new folder, where its
    /// provider has to find the record of the conversation.
    pub(super) async fn move_chat(&self, session: &crate::workbench::store::Session, target: &Path) -> Result<(), String> {
        let session_id = session.id.as_str();
        if Self::working(&session.state) {
            return Err("Wait for the current response to finish before moving this chat.".into());
        }
        if super::worktrees::canonical(Path::new(&session.cwd)) == target {
            return Ok(());
        }
        let retiring = self.drivers.write().await.remove(session_id);
        if let Some(driver) = retiring {
            let (reply, receive) = oneshot::channel();
            driver
                .send(DriverRequest::Retire(reply))
                .map_err(|_| format!("provider for {session_id} stopped"))?;
            receive
                .await
                .map_err(|_| format!("provider for {session_id} stopped before moving"))??;
        }
        if let (Some(records), Some(external)) = (super::records::of(&session.provider), session.external_id.as_deref()) {
            let account = self.account_dir(&session.provider, session.profile.as_deref());
            records
                .moved(&account, external, Path::new(&session.cwd), target)
                .map_err(|error| format!("could not copy the conversation: {error}"))?;
        }
        self.database.move_session(session_id.to_string(), target.display().to_string()).await?;
        // Says where the chat now works, as a profile switch does: the live
        // list takes the new folder from it, so every open page names it.
        let mut moved = session.clone();
        moved.cwd = target.display().to_string();
        super::provider::append_started(&self.database, &moved, false).await?;
        let name = target.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_else(|| target.display().to_string());
        super::provider::append_notice(&self.database, session_id, &format!("Moved to {name}")).await?;
        if !matches!(session.state.as_str(), "dormant") {
            self.database
                .append(serde_json::from_value(json!({
                    "type":"session.state", "sessionId":session_id, "seq":0,
                    "at":chrono::Utc::now().to_rfc3339(), "state":"dormant", "label":"Asleep"
                })).map_err(|error| error.to_string())?)
                .await?;
        }
        Ok(())
    }

    /// `cwd` as one of the checkouts of `session`'s project, or a refusal.
    async fn worktree_of(&self, session: &crate::workbench::store::Session, cwd: &Path) -> Result<PathBuf, String> {
        let trees = super::worktrees::list(Path::new(&session.project_path)).await?;
        let target = super::worktrees::canonical(cwd);
        if !trees.iter().any(|tree| super::worktrees::canonical(&tree.path) == target) {
            return Err(format!("{} is not a worktree of this chat's project", cwd.display()));
        }
        Ok(target)
    }

    /// Make a worktree of `project` on `branch`, where the project's other
    /// worktrees are, named after the branch unless `name` is given. The branch
    /// is started from the project folder's commit unless it already exists.
    pub async fn make_worktree(&self, project: &Path, branch: &str, name: Option<&str>) -> Result<PathBuf, String> {
        let trees = super::worktrees::list(project).await?;
        let main = trees
            .iter()
            .find(|tree| tree.is_main)
            .map(|tree| super::worktrees::canonical(&tree.path))
            .unwrap_or_else(|| super::worktrees::canonical(project));
        let exists = crate::routes::git_command_blocking(&main)
            .map(|mut git| git.args(["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).output())
            .ok()
            .and_then(Result::ok)
            .is_some_and(|out| out.status.success());
        let request = crate::routes::git::NewTreeRequest {
            path: main.display().to_string(),
            name: name.map(str::trim).filter(|name| !name.is_empty()).unwrap_or(branch).to_string(),
            branch: branch.to_string(),
            create: !exists,
            base: None,
        };
        let made = crate::routes::git::add_tree(&main, &request).await.map_err(|refused| refused.said().to_string())?;
        Ok(super::worktrees::canonical(Path::new(&made.path)))
    }

    /// Move chat `session_id` to `target` once its turn ends, then tell its
    /// agent where it now works, which starts it there.
    fn move_after_turn(&self, session_id: String, target: PathBuf) {
        let registry = self.clone();
        tokio::spawn(async move {
            let mut events = registry.database.subscribe_all();
            let session = loop {
                match registry.database.get_session(session_id.clone()).await {
                    Ok(Some(session)) if Self::working(&session.state) => {}
                    Ok(Some(session)) => break session,
                    _ => return,
                }
                // Any change to the chat can end its turn; a slow poll
                // covers a change missed while the events lagged.
                let _ = tokio::time::timeout(Duration::from_secs(2), async {
                    loop {
                        match events.recv().await {
                            Ok(event) if event.session_id == session_id => break,
                            Ok(_) => continue,
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                tokio::time::sleep(Duration::from_secs(2)).await;
                                break;
                            }
                        }
                    }
                })
                .await;
            };
            if let Err(error) = registry.move_chat(&session, &target).await {
                let _ = super::provider::append_notice(&registry.database, &session_id, &format!("Couldn't move: {error}")).await;
                return;
            }
            let name = target.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
            let text = format!(
                "Moved to {name}. This chat now works in {}. Continue the work there.",
                target.display()
            );
            let tell = Command {
                kind: CommandKind::PromptSend,
                fields: serde_json::Map::from_iter([
                    ("sessionId".into(), json!(session_id)),
                    ("text".into(), json!(text)),
                    ("images".into(), json!([])),
                    ("from".into(), json!({"kind":"app","label":format!("Moved to {name}")})),
                ]),
            };
            if let Err(error) = registry.execute(&tell).await {
                tracing::warn!(chat = %session_id, %error, "couldn't tell a moved chat where it works");
            }
        });
    }

    /// Where an `@task` message sent with `workIn` puts its chat, moved there
    /// before the message is sent: `{new:true}` is a new worktree on
    /// `task/<the words after @task>`, `{path}` one of the project's worktrees.
    async fn move_for_task(&self, command: &Command) -> Result<(), String> {
        let Some(work_in) = command.fields.get("workIn").filter(|value| !value.is_null()) else {
            return Ok(());
        };
        let session_id = Self::field(command, "sessionId")?;
        let session = self.database.get_session(session_id.to_string()).await?.ok_or_else(|| format!("no session {session_id}"))?;
        let target = if work_in["new"] == json!(true) {
            let text = Self::maybe(command, "text").unwrap_or_default();
            let words: Vec<&str> = text.split_whitespace().filter(|word| *word != "@task").collect();
            let slug = super::worktrees::branch_slug(&words.join(" "));
            let branch = if slug.is_empty() { "task/new".to_string() } else { format!("task/{slug}") };
            self.make_worktree(Path::new(&session.project_path), &branch, None).await?
        } else if let Some(path) = work_in["path"].as_str() {
            self.worktree_of(&session, Path::new(path)).await?
        } else {
            return Err("workIn is {new:true} or {path}".into());
        };
        self.move_chat(&session, &target).await
    }

    fn working(state: &str) -> bool {
        matches!(state, "starting" | "thinking" | "streaming" | "running_tool" | "waiting_for_agents" | "waiting_permission")
    }

    /// The chats whose folder is in `tree` and not in a deeper checkout.
    fn chats_in<'a>(
        sessions: &'a [crate::workbench::store::Session],
        tree: &Path,
        trees: &[PathBuf],
    ) -> Vec<&'a crate::workbench::store::Session> {
        sessions
            .iter()
            .filter(|session| {
                let cwd = super::worktrees::canonical(Path::new(&session.cwd));
                cwd.starts_with(tree) && !trees.iter().any(|other| other != tree && other.starts_with(tree) && cwd.starts_with(other))
            })
            .collect()
    }

    /// The project's checkouts with their branch, size if it was measured,
    /// uncommitted changes and chats.
    async fn list_worktrees(&self, project: &Path) -> Result<Value, String> {
        let trees = super::worktrees::list(project).await?;
        let roots: Vec<PathBuf> = trees.iter().map(|tree| super::worktrees::canonical(&tree.path)).collect();
        let sessions = self.database.list_sessions(None).await?;
        let mut listed = Vec::new();
        for (tree, root) in trees.iter().zip(&roots) {
            // A size only once somebody measured it (`worktree.measure`).
            let bytes = super::worktrees::measured(root);
            let dirty = super::worktrees::dirty(root).await;
            let chats: Vec<Value> = Self::chats_in(&sessions, root, &roots)
                .into_iter()
                .map(|session| json!({"sessionId":session.id,"title":session.title,"state":session.state}))
                .collect();
            listed.push(json!({
                "path": root.display().to_string(),
                "name": root.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default(),
                "branch": tree.branch,
                "isMain": tree.is_main,
                "bytes": bytes,
                "dirty": dirty,
                "chats": chats,
            }));
        }
        Ok(json!({"trees": listed}))
    }

    /// Measure one checkout of the project, leaving out the project's other
    /// checkouts that sit inside it.
    async fn measure_worktree(&self, project: &Path, path: &Path) -> Result<Value, String> {
        let trees = super::worktrees::list(project).await?;
        let roots: Vec<PathBuf> = trees.iter().map(|tree| super::worktrees::canonical(&tree.path)).collect();
        let target = super::worktrees::canonical(path);
        if !roots.contains(&target) {
            return Err(format!("{} is not a worktree of this project", path.display()));
        }
        let inside: Vec<PathBuf> = roots.iter().filter(|root| **root != target && root.starts_with(&target)).cloned().collect();
        let bytes = super::worktrees::measure(&target, inside).await;
        Ok(json!({"bytes": bytes}))
    }

    /// Remove a checkout that is not the project's own folder. Its branch is
    /// kept, and its chats move to the project's folder.
    async fn delete_worktree(&self, project: &Path, path: &Path, force: bool) -> Result<Value, String> {
        let trees = super::worktrees::list(project).await?;
        let target = super::worktrees::canonical(path);
        let tree = trees
            .iter()
            .find(|tree| super::worktrees::canonical(&tree.path) == target)
            .ok_or_else(|| format!("{} is not a worktree of this project", path.display()))?;
        if tree.is_main {
            return Err("The project's own folder cannot be deleted.".into());
        }
        let home = trees.iter().find(|tree| tree.is_main).map(|tree| super::worktrees::canonical(&tree.path)).unwrap_or_else(|| super::worktrees::canonical(project));
        let roots: Vec<PathBuf> = trees.iter().map(|tree| super::worktrees::canonical(&tree.path)).collect();
        let sessions = self.database.list_sessions(None).await?;
        let chats = Self::chats_in(&sessions, &target, &roots);
        if chats.iter().any(|chat| Self::working(&chat.state)) {
            return Err("A chat in this worktree is working. Wait for it to finish first.".into());
        }
        if !force && super::worktrees::dirty(&target).await {
            return Err("This worktree has uncommitted changes.".into());
        }
        for chat in &chats {
            self.move_chat(chat, &home).await?;
        }
        super::worktrees::remove(&home, &target, force).await?;
        Ok(json!({"ok":true,"moved":chats.iter().map(|chat| chat.id.clone()).collect::<Vec<_>>()}))
    }

    /// Execute one already-decoded WBP command and return the exact JSON body
    /// the former Node server returned. Unknown discriminators have already been
    /// refused by `protocol::Command` before they can reach this registry.
    /// Every read/interaction uses this same runtime reconciliation entrypoint.
    pub async fn reconcile_status(&self, session_id: &str) -> Result<Value, String> {
        reconcile_session(&self.database, &self.drivers, &self.launching, session_id).await
    }

    pub async fn execute(&self, command: &Command) -> Result<Value, String> {
        Self::able(command)?;
        let id = command.fields.get("sessionId").and_then(Value::as_str);
        if let Some(refused) = self.stopped_at_limit(command, id).await? {
            return Err(refused);
        }
        if let Some(refused) = self.without_its_model(command, id).await? {
            return Err(refused);
        }
        // A move judges the chat as the user saw it: a turn the probe would
        // settle is still not moved out from under its folder.
        if !matches!(command.kind, CommandKind::SessionStop | CommandKind::SessionMove) {
            if let Some(id) = id {
                self.reconcile_status(id).await?;
            }
        }
        if command.kind == CommandKind::PromptSend {
            self.move_for_task(command).await?;
        }
        let result = self.execute_inner(command).await;
        // These change which MCP servers a provider's agents load.
        if matches!(
            command.kind,
            CommandKind::PluginSetEnabled
                | CommandKind::PluginInstall
                | CommandKind::PluginUninstall
                | CommandKind::PluginInstallFromCatalogue
                | CommandKind::MarketplaceRemove
                | CommandKind::McpAdd
                | CommandKind::McpAddFromCatalogue
                | CommandKind::McpRemove
                | CommandKind::McpSetEnabled
        ) {
            let cli = Self::maybe(command, "provider").and_then(|id| provider_cli::find(&ProviderId::stored(id)).ok());
            if let Some(mcp) = cli.and_then(|cli| cli.mcp().yes()) {
                mcp.changed();
            }
            if result.as_ref().is_ok_and(|response| response["ok"] != false) {
                self.reload_tools(command).await;
            }
        }
        // A message pushed into a turn the user then stopped was never read,
        // and the stopped chat will not send it on its own: it goes back to
        // waiting, where it can be sent, edited or dropped.
        if let (CommandKind::SessionStop, Some(id), Ok(_)) = (command.kind, id, &result) {
            for queued in self.database.unpush_queued(id.to_string()).await? {
                note_queued(&self.database, id, &queued, false).await?;
            }
        }
        let result_id = id.or_else(|| result.as_ref().ok().and_then(|value| value["id"].as_str()));
        if let Some(id) = result_id {
            self.reconcile_status(id).await?;
            if command.kind == CommandKind::SessionOpen && result.is_ok() {
                if let Some(session) = self.database.get_session(id.to_string()).await? {
                    return serde_json::to_value(session).map_err(|error| error.to_string());
                }
            }
        }
        result
    }

    /// Refuse a command that names a provider Atelier does not have, whatever
    /// it asks, and one that asks a provider for what it cannot do.
    fn able(command: &Command) -> Result<(), String> {
        let named = |provider: &Value| match provider.as_str().filter(|id| !id.is_empty()) {
            Some(id) => provider_cli::find(&ProviderId::stored(id)).map(Some),
            None => Ok(None),
        };
        named(&command.at("workers")["provider"])?;
        let Some(cli) = named(command.at("provider"))? else {
            return Ok(());
        };
        match command.kind {
            CommandKind::ProfileCreate => cli.accounts().and(|accounts| accounts.several()).or_refuse().map(drop),
            CommandKind::ProfileRename
            | CommandKind::ProfileDelete
            | CommandKind::ProfileSignInStart
            | CommandKind::ProfileSignInRead
            | CommandKind::ProfileSignInPaste
            | CommandKind::ProfileSignInCancel
            | CommandKind::ProviderAuthenticate
            | CommandKind::ProviderLogout => cli.accounts().or_refuse().map(drop),
            CommandKind::ProviderDefaultsRead | CommandKind::ProviderDefaultsWrite => cli.defaults().or_refuse().map(drop),
            CommandKind::ProviderSettingsRead | CommandKind::ProviderSettingsWrite => cli.settings().or_refuse().map(drop),
            CommandKind::McpList
            | CommandKind::McpAdd
            | CommandKind::McpAddFromCatalogue
            | CommandKind::McpRemove
            | CommandKind::McpSetEnabled => cli.mcp().or_refuse().map(drop),
            CommandKind::McpLogin | CommandKind::McpLogout => cli.mcp().and(|mcp| mcp.sign_in()).or_refuse().map(drop),
            CommandKind::ExtensionsList
            | CommandKind::PluginSetEnabled
            | CommandKind::PluginInstall
            | CommandKind::PluginUninstall
            | CommandKind::PluginCatalogue
            | CommandKind::PluginDetail
            | CommandKind::PluginInstallFromCatalogue => cli.plugins().or_refuse().map(drop),
            CommandKind::MarketplaceAdd | CommandKind::MarketplaceRemove => {
                cli.plugins().and(|plugins| plugins.marketplaces()).or_refuse().map(drop)
            }
            _ => Ok(()),
        }
    }

    /// Why a command that would spend an account's usage is refused, when
    /// that account is stopped at its stop level (`usage_stop`). Messages,
    /// resumes and starts of an existing chat are; stopping, closing, reading,
    /// queueing and making a new chat are not.
    async fn stopped_at_limit(&self, command: &Command, id: Option<&str>) -> Result<Option<String>, String> {
        if !matches!(
            command.kind,
            CommandKind::PromptSend | CommandKind::PromptPush | CommandKind::SessionStart | CommandKind::SessionResume | CommandKind::SessionReload
        ) || super::usage_stop::stopped().is_empty()
        {
            return Ok(None);
        }
        let kept = match id {
            Some(id) => self.database.get_session(id.to_string()).await?,
            None => None,
        };
        // A new chat is still made, without its agent (`start_held`).
        if command.kind == CommandKind::SessionStart && kept.is_none() {
            return Ok(None);
        }
        let (provider, profile) = match &kept {
            Some(session) => (Some(session.provider.as_str()), session.profile.as_deref()),
            None => (Self::maybe(command, "provider"), Self::maybe(command, "profileId")),
        };
        Ok(provider.and_then(|provider| super::usage_stop::refusal(provider, profile)))
    }

    /// Why a message to a chat that waits for its model is refused, before
    /// anything is written of it.
    async fn without_its_model(&self, command: &Command, id: Option<&str>) -> Result<Option<String>, String> {
        let (CommandKind::PromptSend | CommandKind::PromptPush, Some(id)) = (command.kind, id) else {
            return Ok(None);
        };
        let Some(session) = self.database.get_session(id.to_string()).await?.filter(model_rows::waits_for_one) else {
            return Ok(None);
        };
        let cli = provider_cli::find(&ProviderId::stored(&session.provider))?;
        Ok(Some(model_rows::none_chosen(&cli.availability().await)))
    }

    async fn execute_inner(&self, command: &Command) -> Result<Value, String> {
        match command.kind {
            CommandKind::SessionReload => self.reload(Self::field(command, "sessionId")?, ReloadReason::User).await,
            // A project is what the user narrows to, never what they need to
            // have: the screen opens on "Personal files only", and a machine
            // with no project registered has nothing else to offer. Requiring
            // one here answered that opening view with a refusal, so the very
            // first look at the screen showed no files at all (bw-03gc.1).
            CommandKind::AgentFilesList => {
                let all = self.agent_files(command);
                Ok(json!({"files":all.list(),"creatable":all.creatable()}))
            }
            CommandKind::AgentFilesRead => {
                let path = Self::field(command, "path")?;
                let (content, truncated) = self.agent_files(command).read(Path::new(path))?;
                Ok(json!({"content":content,"truncated":truncated}))
            }
            CommandKind::AgentFilesWrite => {
                let path = Self::field(command, "path")?;
                let content = command
                    .fields
                    .get("content")
                    .and_then(Value::as_str)
                    .ok_or("content is required")?;
                let size = self.agent_files(command).write(Path::new(path), content)?;
                Ok(json!({"ok":true,"path":path,"size":size}))
            }
            CommandKind::AgentFilesDelete => {
                let path = Self::field(command, "path")?;
                self.agent_files(command).delete(Path::new(path))?;
                Ok(json!({"ok":true,"path":path}))
            }
            CommandKind::ProviderSettingsRead => {
                let provider = Self::field(command, "provider")?;
                let scope = Self::settings_scope(command)?;
                let dir = self.account_dir(provider, Self::maybe(command, "profileId"));
                let settings = provider_cli::find(&ProviderId::stored(provider))?.settings().or_refuse()?;
                serde_json::to_value(provider_settings::read(settings, &scope, &dir)?)
                    .map_err(|e| e.to_string())
            }
            CommandKind::ProviderSettingsWrite => {
                let provider = Self::field(command, "provider")?;
                let scope = Self::settings_scope(command)?;
                let layer = Self::field(command, "layer")?;
                let patch = command
                    .fields
                    .get("patch")
                    .and_then(Value::as_object)
                    .ok_or("patch must be an object of dotted keys")?;
                let dir = self.account_dir(provider, Self::maybe(command, "profileId"));
                let settings = provider_cli::find(&ProviderId::stored(provider))?.settings().or_refuse()?;
                serde_json::to_value(provider_settings::write(settings, &scope, &dir, layer, patch)?)
                    .map_err(|e| e.to_string())
            }
            CommandKind::ExtensionsList => {
                let (cli, site) = self.site(command)?;
                extensions::list(cli, &site).await
            }
            CommandKind::PluginSetEnabled => {
                let on = command.at("enabled").as_bool().ok_or("enabled must be true or false")?;
                self.change_plugins(command, Change::Switch { id: Self::field(command, "id")?, on }).await
            }
            CommandKind::PluginInstall => {
                self.change_plugins(command, Change::Install { id: Self::field(command, "id")? }).await
            }
            CommandKind::PluginUninstall => {
                self.change_plugins(command, Change::Uninstall { id: Self::field(command, "id")? }).await
            }
            CommandKind::PluginCatalogue => {
                let (cli, site) = self.site(command)?;
                extensions::browse(cli, &site).await
            }
            CommandKind::PluginInstallFromCatalogue => {
                let from = Origin {
                    marketplace: Self::maybe(command, "origin").unwrap_or_default(),
                    known: command.at("known").as_bool().unwrap_or(false),
                };
                self.change_plugins(command, Change::InstallOffered { id: Self::field(command, "id")?, from }).await
            }
            CommandKind::MarketplaceAdd => {
                self.change_plugins(command, Change::AddMarketplace { source: Self::field(command, "source")? }).await
            }
            CommandKind::MarketplaceRemove => {
                self.change_plugins(command, Change::RemoveMarketplace { name: Self::field(command, "name")? }).await
            }
            CommandKind::McpDetail => {
                let repository = Self::maybe(command, "repository");
                serde_json::to_value(super::item_detail::mcp_detail(repository).await).map_err(|e| e.to_string())
            }
            CommandKind::PluginDetail => {
                let (cli, site) = self.site(command)?;
                extensions::detail(cli, &site, Self::field(command, "id")?).await
            }
            CommandKind::McpCatalogue => {
                let search = Self::maybe(command, "search");
                let listing = mcp_catalogue::browse(search).await;
                serde_json::to_value(listing).map_err(|e| e.to_string())
            }
            CommandKind::McpAddFromCatalogue => {
                let (cli, site) = self.site(command)?;
                let entry: mcp_catalogue::Entry =
                    serde_json::from_value(command.at("entry").clone())
                        .map_err(|e| format!("entry is not a catalogue entry: {e}"))?;
                let id = Self::maybe(command, "id").unwrap_or(&entry.id);
                let supplied = command.at("env").as_object().cloned().unwrap_or_default();
                let config = mcp_catalogue::config(&entry, &supplied);
                let listing = mcp_servers::add(cli, &site, Self::field(command, "source")?, id, &config)?;
                self.mcp_answer(cli, &site, command, listing)
            }
            CommandKind::SudoStatus
            | CommandKind::SudoApprove
            | CommandKind::SudoNarrow
            | CommandKind::SudoDeny
            | CommandKind::SudoRevoke
            | CommandKind::SudoUndo
            | CommandKind::SudoKeys
            | CommandKind::SudoEnroll => Self::root_helper(command).await,
            CommandKind::SudoSetup => Self::root_setup().await,
            CommandKind::SudoDisable => Self::root_disable().await,
            CommandKind::McpList => {
                let (cli, site) = self.site(command)?;
                self.mcp_answer(cli, &site, command, mcp_servers::list(cli, &site)?)
            }
            CommandKind::McpAdd => {
                let (cli, site) = self.site(command)?;
                let config = command.at("config").as_object().ok_or("config must be an object")?;
                let (source, id) = (Self::field(command, "source")?, Self::field(command, "id")?);
                self.mcp_answer(cli, &site, command, mcp_servers::add(cli, &site, source, id, config)?)
            }
            CommandKind::McpRemove => {
                let (cli, site) = self.site(command)?;
                let (source, id) = (Self::field(command, "source")?, Self::field(command, "id")?);
                self.mcp_answer(cli, &site, command, mcp_servers::remove(cli, &site, source, id)?)
            }
            CommandKind::McpSetEnabled => {
                let (cli, site) = self.site(command)?;
                let (source, id) = (Self::field(command, "source")?, Self::field(command, "id")?);
                let enabled = command.at("enabled").as_bool().ok_or("enabled must be true or false")?;
                self.mcp_answer(cli, &site, command, mcp_servers::set_enabled(cli, &site, source, id, enabled)?)
            }
            CommandKind::McpLogin | CommandKind::McpLogout => {
                let (cli, site) = self.site(command)?;
                let out = command.kind == CommandKind::McpLogout;
                let (started, completed) = mcp_servers::login_tracked(cli, &site, Self::field(command, "id")?, out).await?;
                let registry = self.clone();
                let profile = Self::maybe(command, "profileId").unwrap_or(super::profiles::SYSTEM).to_owned();
                tokio::spawn(async move {
                    if completed.await.is_ok() {
                        if let Some(mcp) = cli.mcp().yes() {
                            mcp.changed();
                        }
                        registry.reload_matching(None, Some(cli.about().id), Some(&profile)).await;
                    }
                });
                serde_json::to_value(started).map_err(|e| e.to_string())
            }
            CommandKind::ProviderDefaultsRead => {
                let provider = Self::field(command, "provider")?;
                let files = self.profiles.default_files(provider, Self::maybe(command, "profileId"));
                self.with_default_model(command, provider, files.read(provider)?).await
            }
            CommandKind::ProviderDefaultsWrite => {
                let provider = Self::field(command, "provider")?;
                let kind = Self::field(command, "kind")?;
                let files = self.profiles.default_files(provider, Self::maybe(command, "profileId"));
                let rows = self.account_models(command, provider).await;
                if command.fields.get("value").is_some_and(Value::is_null) {
                    return self.with_default_model(command, provider, files.clear(provider, kind, &rows)?).await;
                }
                let value = Self::field(command, "value")?;
                // A row can be an alias the provider moves. The star is kept
                // on the model it was put on.
                let exact = if kind == "model" { model_rows::exact(provider, &rows, value) } else { value.to_string() };
                if kind == "effort" {
                    self.check_default_effort(command, provider, &rows, files.read(provider)?.model.as_deref(), value).await?;
                }
                self.with_default_model(command, provider, files.write(provider, kind, &exact, &rows)?).await
            }
            CommandKind::ProviderAuthenticate => {
                let provider = Self::field(command, "provider")?;
                let method = Self::field(command, "methodId")?;
                super::acp::client::authenticate(provider, method).await
            }
            CommandKind::ProviderLogout => {
                let provider = Self::field(command, "provider")?;
                let account = self.account(provider, Self::maybe(command, "profileId"))?;
                super::signin::sign_out(provider_cli::find(&ProviderId::stored(provider))?, &account).await?;
                Ok(json!({"ok":true}))
            }
            CommandKind::ProfilesList => {
                let provider = Self::field(command, "provider")?;
                Ok(json!({"profiles":self.profiles.list(provider)}))
            }
            CommandKind::ProfileCreate => {
                let provider = Self::field(command, "provider")?;
                let name = Self::field(command, "name")?;
                let made = self.profiles.create(provider, name)?;
                Ok(json!({"profile":made,"profiles":self.profiles.list(provider)}))
            }
            CommandKind::ProfileRename => {
                let provider = Self::field(command, "provider")?;
                let id = Self::field(command, "profileId")?;
                let name = Self::field(command, "name")?;
                let renamed = self.profiles.rename(provider, id, name)?;
                Ok(json!({"profile":renamed,"profiles":self.profiles.list(provider)}))
            }
            CommandKind::ProfileDelete => {
                let provider = Self::field(command, "provider")?;
                let id = Self::field(command, "profileId")?;
                self.profiles.delete(provider, id)?;
                Ok(json!({"profiles":self.profiles.list(provider)}))
            }
            CommandKind::ProfilesStanding => {
                let provider = Self::field(command, "provider")?;
                let cli = provider_cli::find(&ProviderId::stored(provider))?;
                let mut standing = serde_json::Map::new();
                for profile in self.profiles.list(provider) {
                    let answer = match self.account(provider, Some(&profile.id)) {
                        Ok(account) => super::signin::standing(cli, &account).await,
                        Err(why) => Standing::Unknown(why),
                    };
                    standing.insert(
                        profile.id,
                        serde_json::to_value(answer).map_err(|why| why.to_string())?,
                    );
                }
                Ok(json!({ "standing": standing }))
            }
            CommandKind::ProfileSignInStart => {
                let provider = Self::field(command, "provider")?;
                let id = Self::field(command, "profileId")?;
                // Through the registry rather than from the id as sent, so a
                // sign-in cannot be aimed at a directory no profile names.
                let account = self.account(provider, Some(id))?;
                let cli = provider_cli::find(&ProviderId::stored(provider))?;
                self.signed_in(cli, &account, self.signins.start(cli, &account).await?)
            }
            CommandKind::ProfileSignInRead => {
                let provider = Self::field(command, "provider")?;
                let id = Self::field(command, "profileId")?;
                let account = self.account(provider, Some(id))?;
                let cli = provider_cli::find(&ProviderId::stored(provider))?;
                self.signed_in(cli, &account, self.signins.read(cli, &account).await?)
            }
            CommandKind::ProfileSignInPaste => {
                let provider = Self::field(command, "provider")?;
                let id = Self::field(command, "profileId")?;
                let code = Self::field(command, "code")?;
                let account = self.account(provider, Some(id))?;
                let cli = provider_cli::find(&ProviderId::stored(provider))?;
                self.signed_in(cli, &account, self.signins.paste(cli, &account, code).await?)
            }
            CommandKind::ProfileSignInCancel => {
                let provider = Self::field(command, "provider")?;
                let id = Self::field(command, "profileId")?;
                let account = self.account(provider, Some(id))?;
                self.signins.cancel(provider_cli::find(&ProviderId::stored(provider))?, &account)?;
                Ok(json!({"ok":true}))
            }
            CommandKind::SessionProfile => self.switch_profile(command).await,
            CommandKind::SessionMove => {
                let session_id = Self::field(command, "sessionId")?;
                let session = self.database.get_session(session_id.to_string()).await?.ok_or_else(|| format!("no session {session_id}"))?;
                let target = match (command.fields.get("newWorktree"), Self::maybe(command, "cwd")) {
                    (Some(new), _) => {
                        let branch = new["branch"].as_str().map(str::trim).filter(|branch| !branch.is_empty())
                            .ok_or_else(|| "newWorktree needs a branch".to_string())?;
                        self.make_worktree(Path::new(&session.project_path), branch, new["name"].as_str()).await?
                    }
                    (None, Some(cwd)) => self.worktree_of(&session, Path::new(cwd)).await?,
                    (None, None) => return Err("say where to move: cwd or newWorktree".into()),
                };
                let when_idle = command.fields.get("whenIdle").and_then(Value::as_bool).unwrap_or(false);
                if when_idle && Self::working(&session.state) {
                    self.move_after_turn(session_id.to_string(), target.clone());
                    return Ok(json!({"ok":true,"pending":true,"cwd":target.display().to_string()}));
                }
                self.move_chat(&session, &target).await?;
                Ok(json!({"ok":true,"cwd":target.display().to_string()}))
            }
            CommandKind::SessionRestoreFolder => {
                let session_id = Self::field(command, "sessionId")?;
                let branch = Self::field(command, "branch")?;
                let session = self.database.get_session(session_id.to_string()).await?.ok_or_else(|| format!("no session {session_id}"))?;
                let folder = Path::new(&session.cwd);
                super::worktrees::recreate(Path::new(&session.project_path), folder, branch).await?;
                let name = folder.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_else(|| session.cwd.clone());
                super::provider::append_notice(&self.database, session_id, &format!("Recreated {name}")).await?;
                Ok(json!({"ok":true,"cwd":session.cwd}))
            }
            CommandKind::WorktreesList => match Self::maybe(command, "projectPath") {
                Some(project) => self.list_worktrees(Path::new(project)).await,
                // By chat: the worktrees of the chat's project.
                None => {
                    let session_id = Self::field(command, "sessionId")?;
                    let session = self.database.get_session(session_id.to_string()).await?.ok_or_else(|| format!("no session {session_id}"))?;
                    self.list_worktrees(Path::new(&session.project_path)).await
                }
            },
            CommandKind::WorktreeMeasure => {
                let project = Path::new(Self::field(command, "projectPath")?);
                let path = Path::new(Self::field(command, "path")?);
                self.measure_worktree(project, path).await
            }
            CommandKind::WorktreeDelete => {
                let project = Path::new(Self::field(command, "projectPath")?);
                let path = Path::new(Self::field(command, "path")?);
                let force = command.fields.get("force").and_then(Value::as_bool).unwrap_or(false);
                self.delete_worktree(project, path, force).await
            }
            CommandKind::SessionRename => {
                let session_id = Self::field(command, "sessionId")?;
                let title = Self::field(command, "title")?.trim();
                if title.is_empty() {
                    return Err("a chat title cannot be empty".into());
                }
                if title.chars().count() > 200 {
                    return Err("a chat title cannot be longer than 200 characters".into());
                }
                self.database
                    .get_session(session_id.to_string())
                    .await?
                    .ok_or_else(|| format!("no session {session_id}"))?;
                self.database
                    .update_session(
                        session_id.to_string(),
                        crate::workbench::store::SessionPatch {
                            title: Some(Some(title.to_string())),
                            named_by_owner: Some(true),
                            ..Default::default()
                        },
                        None,
                    )
                    .await?;
                let event: crate::workbench::protocol::Event = serde_json::from_value(json!({
                    "type":"session.pinned", "sessionId":session_id, "seq":0,
                    "at":chrono::Utc::now().to_rfc3339(), "permissionMode":Value::Null,
                    "model":Value::Null, "effort":Value::Null, "collaborationMode":Value::Null,
                    "title":title, "titleSource":"user"
                }))
                .map_err(|error| error.to_string())?;
                self.database.append(event).await?;
                Ok(json!({"ok":true,"title":title}))
            }
            CommandKind::ProvidersList => Ok(provider_cli::describe::list().await),
            CommandKind::SessionDelete => {
                let session_id = Self::field(command, "sessionId")?;
                if self.has_driver(session_id).await {
                    return Err("close the live session before deleting it".into());
                }
                self.prepare_unattached(command, false).await?;
                let session = self
                    .database
                    .get_session(session_id.to_string())
                    .await?
                    .ok_or_else(|| format!("no session {session_id}"))?;
                super::maintenance::delete(self, &session).await?;
                self.database.delete_session(session_id.to_string()).await?;
                Ok(json!({"ok":true}))
            }
            CommandKind::SessionFork => {
                let session_id = Self::field(command, "sessionId")?;
                let source = self
                    .database
                    .get_session(session_id.to_string())
                    .await?
                    .ok_or_else(|| format!("no session {session_id}"))?;
                let response = super::acp::client::fork_session(&self.database, &source).await?;
                let external_id = response["sessionId"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| "ACP session/fork returned no session id".to_string())?;
                let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                let mut fork = source.clone();
                fork.id = uuid::Uuid::new_v4().to_string();
                fork.external_id = Some(external_id.to_string());
                fork.title = source.title.as_ref().map(|title| format!("{title} (fork)"));
                fork.state = "dormant".into();
                fork.origin = "atelier".into();
                fork.created_at = at.clone();
                fork.last_active_at = at;
                fork.last_spoke_at = None;
                self.database.create_session(fork.clone()).await?;
                // A fork starts with a copy of its parent's topics.
                let (from, to) = (source.id.clone(), fork.id.clone());
                if let Err(error) = self.database
                    .write_tasks(move |store| super::ledger::copy_topics(store.connection(), &from, &to))
                    .await
                    .and_then(|copied| copied)
                {
                    tracing::warn!(chat = fork.id, %error, "a fork could not be given its parent's topics");
                }
                super::provider::append_started(&self.database, &fork, false).await?;
                serde_json::to_value(fork).map_err(|error| error.to_string())
            }
            CommandKind::SessionOpen => {
                if let Some(session) = self.already_live_open(command).await? {
                    return Ok(session);
                }
                self.launch(&self.with_new_chat_defaults(command)).await
            }
            CommandKind::SessionStart | CommandKind::SessionResume => {
                if let Some(session) = self.already_live_open(command).await? {
                    return Ok(session);
                }
                if let Some(held) = self.start_held(command).await? {
                    return Ok(held);
                }
                self.prepare_unattached(command, false).await?;
                self.launch(&self.with_new_chat_defaults(command)).await
            }
            // Queue a message rather than interrupt the turn with it.
            //
            // Nothing here is provider-aware, and that is the point: what the
            // user wrote is kept by the app, and every provider gets it as
            // the ordinary prompt it would have got anyway, once its turn is
            // over (bw-r54j.1).
            CommandKind::PromptQueue => {
                let queued = Self::queue_prompt(&self.database, command).await?;
                note_queued(&self.database, Self::field(command, "sessionId")?, &queued, false).await?;
                Ok(json!({"ok":true,"queued":queued}))
            }
            // Sent now, into a turn: queued, and then sent now like any other
            // queued message (`send_now`).
            CommandKind::PromptSend
                if self.mid_turn(Self::field(command, "sessionId")?).await?
                    || self.starts_with_a_queue(Self::field(command, "sessionId")?).await? =>
            {
                let queued = self.queue_for_the_agent(command).await?;
                let session_id = Self::field(command, "sessionId")?;
                // No turn to interrupt: messages go in the order they were
                // written, once the agent has started.
                if !self.mid_turn(session_id).await? || !self.has_agent(session_id).await? {
                    note_queued(&self.database, session_id, &queued, false).await?;
                    return Ok(json!({"ok":true,"queued":queued}));
                }
                let queued_id = queued["id"].as_str().unwrap_or_default().to_string();
                // Announced once, by `send_now`, already pushed: never drawn
                // as waiting on its way to being sent.
                let queued = match self.send_now(session_id, &queued_id).await {
                    Ok(queued) => queued,
                    Err(error) => {
                    // Refused whole, so the box can have its words back: a
                    // line left waiting as well would be the same words twice.
                    if self
                        .database
                        .drop_queued(session_id.to_string(), queued_id.clone())
                        .await?
                        .is_some()
                    {
                        note_released(&self.database, session_id, &queued_id, "dropped").await?;
                    }
                    return Err(error);
                    }
                };
                Ok(json!({"ok":true,"queued":queued}))
            }
            CommandKind::PromptDrop => {
                let session_id = Self::field(command, "sessionId")?;
                let queued_id = Self::field(command, "queuedId")?;
                let dropped = self
                    .database
                    .drop_queued(session_id.to_string(), queued_id.to_string())
                    .await?;
                if dropped.is_none() {
                    return Err("that message is no longer waiting".into());
                }
                note_released(&self.database, session_id, queued_id, "dropped").await?;
                Ok(json!({"ok":true}))
            }
            // Push a queued message through now, into the running turn.
            //
            // The same path an unqueued message takes: every provider's driver
            // decides for itself whether a turn is open, and steers or prompts
            // accordingly. Nothing here knows which it will be.
            CommandKind::PromptPush => {
                let session_id = Self::field(command, "sessionId")?;
                let queued_id = Self::maybe(command, "queuedId").map(str::to_string);
                // Sent on by Atelier while the user, who may be away, is waited
                // for. Only what the user sends may ask them for something.
                let left = async || Ok(json!({"ok":true,"queued":{"pushed":false}}));
                let by_atelier = !is_from_the_user(command.at("from"));
                if by_atelier && self.has_driver(session_id).await && !self.has_agent(session_id).await? {
                    return left().await;
                }
                if self.mid_turn(session_id).await? {
                    let queued_id = match queued_id {
                        Some(id) => id,
                        None => self
                            .database
                            .queued_messages(session_id.to_string())
                            .await?
                            .first()
                            .and_then(|queued| queued["id"].as_str().map(str::to_string))
                            .ok_or_else(|| "that message is no longer waiting".to_string())?,
                    };
                    let queued = self.send_now(session_id, &queued_id).await?;
                    return Ok(json!({"ok":true,"queued":queued}));
                }
                let queued = self
                    .database
                    .take_queued(session_id.to_string(), queued_id)
                    .await?
                    .map(sent_now)
                    .ok_or_else(|| "that message is no longer waiting".to_string())?;
                // A chat with a queued message can go to sleep in the
                // meantime, and pushing is the user asking for it now: the
                // first prompt wakes its provider here exactly as an unqueued
                // one does.
                if !self.has_driver(session_id).await {
                    let attached = async {
                        self.prepare_unattached(command, command.at("takeover") == &json!(true))
                            .await?;
                        self.launch(command).await
                    }
                    .await;
                    let queued_id = queued["id"].as_str().unwrap_or_default().to_string();
                    let launched = match attached {
                        Ok(launched) => launched,
                        Err(error) => {
                            self.database.release_queued(queued_id).await?;
                            return Err(error);
                        }
                    };
                    // Its agent waits for an answer first, and the message with it.
                    if launched["state"] == "waiting_permission" {
                        self.database.release_queued(queued_id.clone()).await?;
                        if by_atelier {
                            return left().await;
                        }
                        return match self.send_now(session_id, &queued_id).await {
                            Ok(queued) => Ok(json!({"ok":true,"queued":queued})),
                            // The wait has failed already, which the chat says.
                            Err(_) if !self.has_driver(session_id).await => left().await,
                            Err(error) => Err(error),
                        };
                    }
                }
                send_queued(&self.database, &self.drivers, session_id, &queued).await
            }
            CommandKind::SessionStop
                if !self.has_driver(Self::field(command, "sessionId")?).await =>
            {
                self.prepare_unattached(command, false).await?;
                self.mark_stopped(Self::field(command, "sessionId")?).await?;
                Ok(json!({"ok":true,"detached":true}))
            }
            CommandKind::SessionClose
                if !self.has_driver(Self::field(command, "sessionId")?).await =>
            {
                self.prepare_unattached(command, false).await?;
                self.mark_dormant(Self::field(command, "sessionId")?).await?;
                Ok(json!({"ok":true}))
            }
            CommandKind::PromptSend => self.send_prompt(command).await,
            CommandKind::QuestionAnswer => self.answer_question(command).await,
            CommandKind::PlanRespond => self.answer_plan(command).await,
            // Saved by the app whether or not the agent is running; it is not
            // the agent's setting (docs/designs/orchestrator-workers.md).
            CommandKind::SessionWorkers => self.set_workers(command).await,
            CommandKind::WorkersModels => self.worker_models(command).await,
            CommandKind::ProviderModels => self.provider_models(command).await,
            // A window opened before auto-approve became its own setting can
            // still offer the old mode. Pinning it would leave the chat in a
            // mode no provider has and nothing answering (bw-q8ehk.1).
            CommandKind::SessionMode
                if command.at("mode") == &json!(super::answering::ATELIER_AUTO) =>
            {
                Err("Auto-approve is now its own setting. Reload the page to use it.".into())
            }
            CommandKind::SessionMode if self.mode_needs_restart(command).await? => {
                let session_id = Self::field(command, "sessionId")?;
                Self::pin_saved_session(&self.database, command).await?;
                if self.has_driver(session_id).await {
                    self.restart_agent(session_id).await?;
                }
                Ok(json!({"ok":true}))
            }
            CommandKind::SessionMode
            | CommandKind::SessionAutoApprove
            | CommandKind::SessionModel
            | CommandKind::SessionEffort
            | CommandKind::SessionCollaborationMode
            | CommandKind::SessionConfigOption
                if !self.has_driver(Self::field(command, "sessionId")?).await =>
            {
                Self::pin_saved_session(&self.database, command).await
            }
            _ => self.driver_command(command).await,
        }
    }

    /// Give a message to the chat's agent.
    ///
    /// Opening a saved conversation is deliberately read-only. The first
    /// prompt is what wakes (or resumes) its provider, so the driver is
    /// attached here, also when the one before ended without reading it.
    async fn send_prompt(&self, command: &Command) -> Result<Value, String> {
        let session_id = Self::field(command, "sessionId")?;
        if self.has_driver(session_id).await {
            match self.give(command).await {
                Ok(said) => return Ok(said),
                Err(Unanswered::Refused(why)) => return Err(why),
                Err(Unanswered::Unread(_)) => {}
            }
        }
        self.prepare_unattached(command, command.at("takeover") == &json!(true)).await?;
        let launched = self.launch(command).await?;
        // Its agent waits for the user first, and the message with it. When
        // the wait has failed already, the message stays in the queue.
        if launched["state"] == "waiting_permission" {
            let queued = self.queue_for_the_agent(command).await?;
            note_queued(&self.database, session_id, &queued, false).await?;
            return Ok(json!({"ok":true,"queued":queued}));
        }
        self.driver_command(command).await
    }

    /// Queue a message that was sent and not queued by the user. Returns the
    /// queued row; the caller announces it.
    async fn queue_for_the_agent(&self, command: &Command) -> Result<Value, String> {
        let queued = Self::queue_prompt(&self.database, command).await?;
        if let Some(filing) = command.fields.get("ledgerFiling") {
            let session_id = Self::field(command, "sessionId")?;
            self.queued.lock().unwrap().entry(session_id.to_string()).or_default().filing = Some(filing.clone());
        }
        Ok(queued)
    }

    /// Queue what the user wrote, at the back of the queue, until the chat
    /// can take it. Returns the queued row; the caller announces it.
    async fn queue_prompt(database: &ChatDb, command: &Command) -> Result<Value, String> {
        let session_id = Self::field(command, "sessionId")?;
        let text = command.at("text").as_str().unwrap_or_default().to_string();
        let images = match command.at("images") {
            Value::Array(images) => Value::Array(images.clone()),
            _ => json!([]),
        };
        if text.trim().is_empty() && images.as_array().is_some_and(Vec::is_empty) {
            return Err("there is nothing in the message to hold".into());
        }
        let Some(session) = database.get_session(session_id.to_string()).await? else {
            return Err(format!("no session {session_id}"));
        };
        super::usage_stop::hold(&session.provider, session.profile.as_deref(), session_id);
        let parts = match command.at("parts") {
            Value::Array(parts) => Some(Value::Array(parts.clone())),
            _ => None,
        };
        let from = command.fields.get("from").filter(|from| from.is_object()).cloned();
        database
            .queue_message(
                session_id.to_string(),
                message_id(command),
                text,
                images,
                parts,
                from,
                chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            )
            .await
    }

    /// Whether an attached chat is in the middle of a turn a message would
    /// land in (`status::is_mid_turn`).
    pub(crate) async fn mid_turn(&self, session_id: &str) -> Result<bool, String> {
        if !self.has_driver(session_id).await {
            return Ok(false);
        }
        Ok(self
            .database
            .get_session(session_id.to_string())
            .await?
            .is_some_and(|session| super::status::is_mid_turn(&session.state)))
    }

    /// Whether the agent of an attached chat is starting, and messages that
    /// came while it waited for the user go to it first.
    async fn starts_with_a_queue(&self, session_id: &str) -> Result<bool, String> {
        if !self.has_driver(session_id).await {
            return Ok(false);
        }
        let session = self.database.get_session(session_id.to_string()).await?;
        Ok(session.is_some_and(|session| session.state == "starting")
            && !self.database.queued_messages(session_id.to_string()).await?.is_empty())
    }

    /// Whether the agent of a chat has started. One that has not waits for the
    /// user first, which the chat says before its driver is attached.
    pub(crate) async fn has_agent(&self, session_id: &str) -> Result<bool, String> {
        let session = self.database.get_session(session_id.to_string()).await?;
        if session.is_none_or(|session| session.state != "waiting_permission") {
            return Ok(true);
        }
        let Some(driver) = self.drivers.read().await.get(session_id).cloned() else {
            return Ok(false);
        };
        let (reply, answer) = oneshot::channel();
        let _ = driver.send(DriverRequest::HasAgent(reply));
        match answer.await {
            Ok(has_agent) => Ok(has_agent),
            // It has ended meanwhile, if it is not there any more.
            Err(_) => Ok(self.has_driver(session_id).await),
        }
    }

    /// Hold a note for chat `session_id` until its next message. The same
    /// note is queued once; past `QUEUED_NOTES` the oldest give way.
    pub(crate) fn hold_note(&self, session_id: &str, text: String) {
        let mut queued = self.queued.lock().unwrap();
        let notes = &mut queued.entry(session_id.to_string()).or_default().notes;
        if notes.contains(&text) {
            return;
        }
        notes.push(text);
        let over = notes.len().saturating_sub(QUEUED_NOTES);
        notes.drain(..over);
    }

    /// Tell a chat something it should know soon but that is not worth a turn
    /// of its own: steered into its running turn, which goes on, or queued for
    /// its next message when it is between turns. Never interrupts, never
    /// wakes. True when it went into a running turn.
    pub(crate) async fn note(&self, session_id: &str, text: String, from: Value) -> bool {
        if self.mid_turn(session_id).await.unwrap_or(false) {
            let command = Command {
                kind: CommandKind::PromptSend,
                fields: serde_json::Map::from_iter([
                    ("sessionId".into(), json!(session_id)),
                    ("text".into(), json!(text)),
                    ("images".into(), json!([])),
                    ("from".into(), from),
                ]),
            };
            if self.steer(&command).await {
                return true;
            }
        }
        self.hold_note(session_id, text);
        false
    }

    /// Steer a `PromptSend` into the turn its chat is in: the provider reads
    /// it after the running tool call, and the turn goes on. It does not end
    /// the turn as `send_now` does. False when the driver refused it.
    pub(crate) async fn steer(&self, command: &Command) -> bool {
        match self.driver_command(command).await {
            Ok(_) => true,
            Err(error) => {
                tracing::debug!(%error, "a message could not be steered into the turn");
                false
            }
        }
    }

    /**
     * Send a queued message now, into a chat in the middle of a turn.
     *
     * Nothing is handed to an agent that would only queue it behind what it
     * is running, to be read once a five-minute command has finished — and a
     * queue inside the provider dies with the provider: Stop ends the process,
     * and the line the user was shown as sent was never read (bw-fhyi).
     *
     * So the message stays in the app's queue, first, and the turn is ended
     * with the protocol's own cancel, which stops what is running and keeps
     * the agent. The turn's end sends it as the next ordinary prompt, through
     * `drain_queue`: the path every queued message takes, on every provider.
     */
    async fn send_now(&self, session_id: &str, queued_id: &str) -> Result<Value, String> {
        let queued = self
            .database
            .put_first(session_id.to_string(), queued_id.to_string())
            .await?
            .ok_or_else(|| "that message is no longer waiting".to_string())?;
        note_queued(&self.database, session_id, &queued, true).await?;
        if self.send_into_the_turn(session_id, queued_id).await {
            return Ok(queued);
        }
        let interrupt = Command {
            kind: CommandKind::SessionInterrupt,
            fields: serde_json::Map::from_iter([("sessionId".into(), json!(session_id))]),
        };
        if let Err(error) = self.driver_command(&interrupt).await {
            // The turn goes on, so the line is waiting, not sent.
            self.database.release_queued(queued_id.to_string()).await?;
            let mut waiting = queued;
            waiting["pushed"] = json!(false);
            note_queued(&self.database, session_id, &waiting, false).await?;
            return Err(error);
        }
        // Closed now rather than once the turn has ended and the message goes,
        // so the card does not wait for an answer the user chose not to give.
        if questions::is_users_own(&queued["from"]) {
            questions::moved_on(&self.database, session_id, chrono::Utc::now().timestamp_millis()).await;
        }
        Ok(queued)
    }

    /**
     * Send a queued message into a turn without ending it.
     *
     * An agent that takes a second prompt leaves what it was doing for it at
     * once, so it is given the message as it is.
     *
     * With another agent, the cancel `send_now` ends a turn with can also end
     * every subagent the chat started, so a user who only wanted to redirect
     * the main agent lost all of its subagents' work. With subagents open, the
     * main agent's running tools are stopped instead, and the message is
     * steered into the turn it is still in, where it is read next (bw-pnhyd.1).
     *
     * False, with the message still waiting, when there are no subagents to keep
     * or the provider has no such stop: the caller then ends the turn as
     * before.
     */
    async fn send_into_the_turn(&self, session_id: &str, queued_id: &str) -> bool {
        // A question the agent is waiting on is only cleared by the cancel; a
        // message steered past it would wait for the answer.
        let Ok(Some(session)) = self.database.get_session(session_id.to_string()).await else {
            return false;
        };
        if session.state == "waiting_permission" {
            return false;
        }
        let steer = provider_cli::find(&ProviderId::stored(&session.provider)).ok().and_then(|cli| cli.controls().steer.yes());
        if !matches!(steer, Some(Steer::SecondPrompt)) && !self.stop_the_main_agent(&session).await {
            return false;
        }
        let Ok(Some(queued)) = self
            .database
            .take_queued(session_id.to_string(), Some(queued_id.to_string()))
            .await
        else {
            return false;
        };
        if send_queued(&self.database, &self.drivers, session_id, &sent_now(queued)).await.is_ok() {
            return true;
        }
        // A refused send puts the message back as waiting. It is still the one
        // being sent now, by the cancel the caller falls back to.
        if let Ok(Some(again)) = self
            .database
            .put_first(session_id.to_string(), queued_id.to_string())
            .await
        {
            let _ = note_queued(&self.database, session_id, &again, true).await;
        }
        false
    }

    /// Stop the tools the main agent runs and keep its subagents. False when
    /// it has none, or when something it runs goes on.
    async fn stop_the_main_agent(&self, session: &crate::workbench::store::Session) -> bool {
        let subagents = self.database.open_agents(session.id.clone()).await.is_ok_and(|open| !open.is_empty());
        if !subagents {
            return false;
        }
        let stop = Command {
            kind: CommandKind::SessionStopMain,
            fields: serde_json::Map::from_iter([("sessionId".into(), json!(session.id))]),
        };
        let Ok(stopped) = self.driver_command(&stop).await else {
            return false;
        };
        // A tool that cannot be sent to the background is still running, and
        // the message would wait behind it: only the cancel ends that.
        let moved = stopped["stopped"].as_u64().unwrap_or(0) + stopped["kept"].as_u64().unwrap_or(0);
        session.state != "running_tool" || moved > 0
    }

    /// Put a deleted project's chats to sleep, and forget what was said about
    /// them.
    ///
    /// The chats themselves stay: the button that deletes a project says it
    /// takes the project off the list and leaves its cards and files alone, and
    /// a transcript is the user's work rather than the list's. What must not
    /// stay is the rest of it. A chat in a project nothing can name is a chat
    /// nothing can open, so one still running is running where nobody can reach
    /// it and still streaming state at every screen; and a row recording who
    /// has heard what about a chat nothing will ever announce again is dead
    /// weight that only grows (bw-altj).
    ///
    /// Closing is the ordinary close, the same one the chat's own button sends,
    /// so a live one is shut down through its driver and a saved one merely
    /// goes to sleep. A chat that refuses to close is logged and passed over:
    /// the user asked for the project to go, and one stuck agent may not stand
    /// in the way of the rest.
    pub async fn retire_project(&self, project_id: &str) -> Result<usize, String> {
        let sessions = self
            .database
            .list_sessions(Some(project_id.to_string()))
            .await?;
        let mut retired = 0usize;
        for session in &sessions {
            let command = Command {
                kind: CommandKind::SessionClose,
                fields: serde_json::Map::from_iter([(
                    "sessionId".into(),
                    json!(session.id.clone()),
                )]),
            };
            match self.execute(&command).await {
                Ok(_) => retired += 1,
                Err(why) => tracing::warn!(
                    "a chat in a deleted project would not close ({}): {why}",
                    session.id
                ),
            }
        }
        self.database
            .forget_notices_for_project(project_id.to_string())
            .await?;
        Ok(retired)
    }

    pub async fn shutdown(&self) {
        let drivers = std::mem::take(&mut *self.drivers.write().await);
        for (session_id, driver) in drivers {
            let (reply, receive) = oneshot::channel();
            let command = Command {
                kind: CommandKind::SessionClose,
                fields: serde_json::Map::from_iter([("sessionId".into(), json!(session_id))]),
            };
            let _ = driver.send(DriverRequest::Close(command, reply));
            let _ = receive.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::protocol::Event;
    use serde_json::Map;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn what_the_ledger_filed_a_waiting_message_under_goes_with_it() {
        let queued = QueuedNotes::default();
        queued.lock().unwrap().entry("chat".into()).or_default().filing = Some(json!("coffee"));
        let message = || command(CommandKind::PromptSend, json!({"sessionId": "chat", "text": "Hello"}));
        let (sent, taken) = with_queued_notes(&queued, "chat", message());
        assert_eq!((sent.at("ledgerFiling"), sent.at("teamNotes")), (&json!("coffee"), &Value::Null));
        queue_again(&queued, "chat", taken);
        assert_eq!(with_queued_notes(&queued, "chat", message()).0.at("ledgerFiling"), "coffee", "it was refused, so it goes with the next");
        assert_eq!(with_queued_notes(&queued, "chat", message()).0.at("ledgerFiling"), &Value::Null);
    }

    #[test]
    fn streamed_text_does_not_reconcile_and_a_burst_reconciles_once_per_gap() {
        use super::super::protocol::EventKind;
        for kind in [
            EventKind::TextDelta,
            EventKind::ThinkingDelta,
            EventKind::ThinkingProgress,
            EventKind::ToolProgress,
            EventKind::AgentProgress,
        ] {
            assert!(streams_only(kind), "{kind:?} should not reconcile");
        }
        for kind in [
            EventKind::SessionState,
            EventKind::MessageCompleted,
            EventKind::PromptQueued,
            EventKind::AskPermission,
            EventKind::SessionEnded,
        ] {
            assert!(!streams_only(kind), "{kind:?} can change state");
        }

        let start = std::time::Instant::now();
        let mut pace = ReconcilePace::default();
        assert_eq!(pace.arrived("a".into(), start), vec!["a".to_string()]);
        // Forty events in the next 400 ms run nothing yet, but are not lost.
        for step in 1..=40 {
            let at = start + Duration::from_millis(step * 10);
            assert!(pace.arrived("a".into(), at).is_empty());
        }
        assert!(pace.waiting());
        // Another chat keeps its own gap.
        assert_eq!(
            pace.arrived("b".into(), start + Duration::from_millis(100)),
            vec!["b".to_string()]
        );
        assert!(pace.due(start + Duration::from_millis(450)).is_empty());
        assert_eq!(
            pace.due(start + Duration::from_millis(500)),
            vec!["a".to_string()]
        );
        assert!(!pace.waiting());
        // A quiet chat is reconciled at once on its next event.
        assert_eq!(
            pace.arrived("a".into(), start + Duration::from_secs(2)),
            vec!["a".to_string()]
        );
    }

    struct FakeDriver {
        calls: Arc<AtomicUsize>,
    }
    impl ProviderDriver for FakeDriver {
        fn provider(&self) -> &'static str {
            "claude"
        }
        fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                Ok(match command.kind {
                    CommandKind::PromptSend => json!({"ok":true,"messageId":"message-1"}),
                    _ => json!({"ok":true}),
                })
            })
        }
        fn close<'a>(&'a mut self) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"ok":true})) })
        }
    }

    struct FakeFactory {
        calls: Arc<AtomicUsize>,
    }
    impl SessionFactory for FakeFactory {
        fn launch<'a>(&'a self, _: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
            let calls = self.calls.clone();
            Box::pin(async move {
                let provider = command.at("provider").as_str().unwrap_or("claude");
                if provider == "broken" {
                    return Err("provider did not initialize".into());
                }
                Ok(LaunchedSession {
                    session_id: "session-1".into(),
                    reply: json!({"id":"session-1","provider":provider}),
                    driver: Some(Box::new(FakeDriver { calls })),
                })
            })
        }
    }

    fn command(kind: CommandKind, fields: Value) -> Command {
        Command {
            kind,
            fields: fields.as_object().cloned().unwrap_or_else(Map::new),
        }
    }

    /// A driver that takes nothing, for the turn a provider will not accept.
    struct RefusingDriver;
    impl ProviderDriver for RefusingDriver {
        fn provider(&self) -> &'static str {
            "claude"
        }
        fn command<'a>(&'a mut self, _: &'a Command) -> DriverFuture<'a> {
            Box::pin(async { Err("this agent does not take steering".to_string()) })
        }
        fn close<'a>(&'a mut self) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"ok":true})) })
        }
    }

    struct OneDriverFactory {
        driver: std::sync::Mutex<Option<Box<dyn ProviderDriver>>>,
    }
    impl SessionFactory for OneDriverFactory {
        fn launch<'a>(&'a self, _: ChatDb, _: &'a Command) -> LaunchFuture<'a> {
            let driver = self.driver.lock().unwrap().take();
            Box::pin(async move {
                Ok(LaunchedSession {
                    session_id: "session-1".into(),
                    reply: json!({"id":"session-1","provider":"claude"}),
                    driver,
                })
            })
        }
    }

    /// An agent that ends as the first message comes, before it reads it.
    struct EndedDriver;
    impl ProviderDriver for EndedDriver {
        fn provider(&self) -> &'static str {
            "claude"
        }
        fn command<'a>(&'a mut self, _: &'a Command) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"detached":true, "unread":true})) })
        }
        fn close<'a>(&'a mut self) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"ok":true})) })
        }
    }

    /// Hands out these drivers, one for each launch.
    struct DriversFactory(std::sync::Mutex<Vec<Box<dyn ProviderDriver>>>);
    impl SessionFactory for DriversFactory {
        fn launch<'a>(&'a self, _: ChatDb, _: &'a Command) -> LaunchFuture<'a> {
            let mut left = self.0.lock().unwrap();
            let driver = (!left.is_empty()).then(|| left.remove(0));
            Box::pin(async move {
                let driver = driver.ok_or("not launched")?;
                Ok(LaunchedSession {
                    session_id: "session-1".into(),
                    reply: json!({"id":"session-1","provider":"claude"}),
                    driver: Some(driver),
                })
            })
        }
    }

    /// The user's message, and what Atelier had for the agent with it, go to
    /// the next agent. One more is started, and not one after the other until
    /// one reads them.
    #[tokio::test]
    async fn a_message_the_agent_ended_before_reading_goes_to_the_next_agent() {
        for (next, reads) in [(Box::new(NotedDriver) as Box<dyn ProviderDriver>, true), (Box::new(EndedDriver), false)] {
            let root = tempfile::tempdir().unwrap();
            let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
            let drivers = DriversFactory(std::sync::Mutex::new(vec![Box::new(EndedDriver), next, Box::new(NotedDriver)]));
            let registry = WorkbenchRegistry::new(database.clone(), paths(root.path()), Arc::new(drivers));
            database.create_session(a_chat("idle")).await.unwrap();
            registry.execute(&command(CommandKind::SessionStart, json!({"sessionId":"session-1","provider":"claude"}))).await.unwrap();
            say_state(&database, "idle").await;
            registry.hold_note("session-1", "a note".into());
            let sent = registry.execute(&command(CommandKind::PromptSend, json!({"sessionId":"session-1","text":"hello"}))).await;
            assert_eq!(sent.as_ref().ok().map(|sent| sent["notes"].clone()), reads.then(|| json!(["a note"])), "{sent:?}");
            let kept = registry.queued.lock().unwrap().get("session-1").map(|queued| queued.notes.clone()).unwrap_or_default();
            assert_eq!(kept.is_empty(), reads, "{kept:?}");
        }
    }

    /// Says which notes came with a message.
    struct NotedDriver;
    impl ProviderDriver for NotedDriver {
        fn provider(&self) -> &'static str {
            "claude"
        }
        fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"ok":true, "notes":command.at("teamNotes")})) })
        }
        fn close<'a>(&'a mut self) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"ok":true})) })
        }
    }

    /// Remembers every command a chat was launched from, and launches nothing.
    struct LaunchedFrom {
        commands: Arc<std::sync::Mutex<Vec<Command>>>,
    }
    impl SessionFactory for LaunchedFrom {
        fn launch<'a>(&'a self, _: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
            self.commands.lock().unwrap().push(command.clone());
            Box::pin(async { Err("not launched".to_string()) })
        }
    }

    /// Every chat start carries the app's own auto-approve default, which is
    /// one setting, not a file in some provider's account folder. A start
    /// that says what it wants keeps it.
    #[tokio::test]
    async fn a_new_chat_starts_on_the_apps_auto_approve_default() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let settings = Arc::new(crate::db::Database::new_in_memory().unwrap());
        let commands = Arc::new(std::sync::Mutex::new(Vec::new()));
        let registry = WorkbenchRegistry::new(
            database,
            paths(root.path()),
            Arc::new(LaunchedFrom { commands: commands.clone() }),
        )
        .with_settings(settings.clone());
        let start = |fields: Value| command(CommandKind::SessionStart, fields);

        settings.set_setting("workbench.new-chat.auto-approve", Some("on")).unwrap();
        let _ = registry.execute(&start(json!({"provider":"claude","profileId":"work"}))).await;
        let _ = registry.execute(&start(json!({"provider":"codex"}))).await;
        let _ = registry.execute(&start(json!({"provider":"claude","autoApprove":false}))).await;
        settings.set_setting("workbench.new-chat.auto-approve", Some("off")).unwrap();
        let _ = registry.execute(&start(json!({"provider":"claude"}))).await;

        let seen: Vec<Value> = commands.lock().unwrap().iter().map(|c| c.at("autoApprove").clone()).collect();
        assert_eq!(seen, vec![json!(true), json!(true), json!(false), json!(false)]);
    }

    fn a_chat(state: &str) -> crate::workbench::store::Session {
        crate::workbench::store::Session {
            id: "session-1".into(),
            provider: "claude".into(),
            external_id: None,
            project_id: "project".into(),
            project_path: "/project".into(),
            cwd: "/project".into(),
            model: None,
            permission_mode: "default".into(),
            effort: None,
            collaboration_mode: None,
            profile: None,
            title: Some("Working".into()),
            state: state.into(),
            origin: "app".into(),
            created_at: "2026-09-19T00:00:00Z".into(),
            last_active_at: "2026-09-19T00:00:00Z".into(),
            last_spoke_at: None,
            begun_by: Some("person".into()),
            named_by_owner: false,
            auto_approve: false,
            parent_session_id: None,
            workers: None,
        }
    }

    fn paths(root: &Path) -> RegistryPaths {
        RegistryPaths {
            home: root.join("home"),
            system: std::collections::BTreeMap::from([("claude", root.join("claude")), ("codex", root.join("codex"))]),
            profiles: root.join("profiles"),
            media: root.join("media"),
        }
    }

    /// A driver that writes down every message it was handed, in order.
    struct RecordingDriver {
        sent: Arc<std::sync::Mutex<Vec<String>>>,
    }
    impl ProviderDriver for RecordingDriver {
        fn provider(&self) -> &'static str {
            "claude"
        }
        fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
            if command.kind == CommandKind::PromptSend {
                self.sent
                    .lock()
                    .unwrap()
                    .push(command.at("text").as_str().unwrap_or_default().to_string());
            }
            Box::pin(async { Ok(json!({"ok":true,"messageId":"message-1"})) })
        }
        fn close<'a>(&'a mut self) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"ok":true})) })
        }
    }

    /// A driver whose status probe waits until it is released and whose Stop is
    /// never answered: a provider stuck behind a busy database.
    struct StuckDriver {
        probe: Arc<tokio::sync::Notify>,
        closed: Arc<std::sync::atomic::AtomicBool>,
    }
    impl ProviderDriver for StuckDriver {
        fn provider(&self) -> &'static str {
            "claude"
        }
        fn reconciler(&self) -> Option<super::super::status::Reconciler> {
            let probe = self.probe.clone();
            Some(Arc::new(move || {
                let probe = probe.clone();
                Box::pin(async move {
                    probe.notified().await;
                    Ok(Value::Null)
                })
            }))
        }
        fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
            let stuck = matches!(command.kind, CommandKind::SessionStop | CommandKind::SessionClose);
            Box::pin(async move {
                if stuck {
                    std::future::pending::<()>().await;
                }
                Ok(json!({"ok":true}))
            })
        }
        fn close<'a>(&'a mut self) -> DriverFuture<'a> {
            self.closed.store(true, Ordering::SeqCst);
            Box::pin(async { Ok(json!({"ok":true})) })
        }
    }

    /// A driver that counts how often the registry asks for its status.
    struct CountingDriver {
        probes: Arc<AtomicUsize>,
    }
    impl ProviderDriver for CountingDriver {
        fn provider(&self) -> &'static str {
            "claude"
        }
        fn reconciler(&self) -> Option<super::super::status::Reconciler> {
            let probes = self.probes.clone();
            Some(Arc::new(move || {
                probes.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { Ok(Value::Null) })
            }))
        }
        fn command<'a>(&'a mut self, _: &'a Command) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"ok":true})) })
        }
        fn close<'a>(&'a mut self) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"ok":true})) })
        }
    }

    /// bw-xeeqg.10: an answer streamed as many pieces asks the agent for its
    /// status not once per piece, and a burst of state changes asks at most
    /// once per gap and still once after the last of them.
    #[tokio::test]
    async fn a_streamed_answer_does_not_ask_the_agent_for_its_status_per_piece() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let probes = Arc::new(AtomicUsize::new(0));
        let registry = WorkbenchRegistry::new(
            database.clone(),
            paths(root.path()),
            Arc::new(OneDriverFactory {
                driver: std::sync::Mutex::new(Some(Box::new(CountingDriver { probes: probes.clone() }))),
            }),
        );
        database.create_session(a_chat("thinking")).await.unwrap();
        registry
            .execute(&command(CommandKind::SessionStart, json!({"sessionId":"session-1","provider":"claude"})))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(700)).await;
        probes.store(0, Ordering::SeqCst);

        for piece in 0..60 {
            database
                .append(
                    serde_json::from_value(json!({
                        "type":"text.delta","sessionId":"session-1","seq":0,
                        "at":"2026-09-19T00:00:02Z","messageId":"m1","text":format!("word {piece} ")
                    }))
                    .unwrap(),
                )
                .await
                .unwrap();
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert_eq!(probes.load(Ordering::SeqCst), 0, "streamed text asks nothing");

        for _ in 0..10 {
            say_state(&database, "thinking").await;
        }
        tokio::time::sleep(Duration::from_millis(1200)).await;
        let asked = probes.load(Ordering::SeqCst);
        assert!((1..=2).contains(&asked), "ten state changes asked {asked} times");
        registry.shutdown().await;
    }

    async fn stuck_chat(
        root: &Path,
    ) -> (ChatDb, Arc<WorkbenchRegistry>, Arc<tokio::sync::Notify>, Arc<std::sync::atomic::AtomicBool>) {
        let database = ChatDb::open(&root.join("workbench.db")).unwrap();
        let probe = Arc::new(tokio::sync::Notify::new());
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let registry = Arc::new(WorkbenchRegistry::new(
            database.clone(),
            paths(root),
            Arc::new(OneDriverFactory {
                driver: std::sync::Mutex::new(Some(Box::new(StuckDriver { probe: probe.clone(), closed: closed.clone() }))),
            }),
        ));
        database.create_session(a_chat("idle")).await.unwrap();
        registry
            .launch(&command(CommandKind::SessionStart, json!({"sessionId":"session-1","provider":"claude"})))
            .await
            .unwrap();
        (database, registry, probe, closed)
    }

    /// The chat says that it waits before its driver is attached.
    #[tokio::test]
    async fn a_chat_that_waits_for_the_user_is_not_put_to_sleep_while_it_starts() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        database.create_session(a_chat("waiting_permission")).await.unwrap();
        let drivers = RwLock::new(HashMap::new());
        let state = async |launching: usize| {
            reconcile_session(&database, &drivers, &launching.into(), "session-1").await.unwrap();
            database.get_session("session-1".into()).await.unwrap().unwrap().state
        };
        assert_eq!(state(1).await, "waiting_permission");
        assert_eq!(state(0).await, "dormant", "nothing starts it any more");
    }

    /// To try the reload again takes a look at the keyring, which can take seconds.
    #[tokio::test]
    async fn a_queued_message_does_not_wait_for_a_postponed_reload() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        database.create_session(a_chat("idle")).await.unwrap();
        leave_queued(&database, "session-1", "hello", Value::Null).await.unwrap();
        let (requests, mut asked) = mpsc::unbounded_channel();
        let driver = Driver { requests, reconcile: None, reload: ReloadState::Postponed, provider: "pretend", build: None };
        let drivers = RwLock::new(HashMap::from([("session-1".to_string(), driver)]));
        let agent = async {
            match asked.recv().await {
                Some(DriverRequest::Command(command, reply)) => {
                    let _ = reply.send(Ok(json!({"ok":true})));
                    command.at("text").clone()
                }
                _ => panic!("the reload came first"),
            }
        };
        let ((), sent) = tokio::join!(drain_queue(&database, &drivers, "session-1"), agent);
        assert_eq!(sent, "hello");
        drain_queue(&database, &drivers, "session-1").await;
        assert!(matches!(asked.try_recv(), Ok(DriverRequest::Settled)), "the reload is tried once nothing is queued");
    }

    #[tokio::test]
    async fn a_slow_status_probe_does_not_hold_up_every_other_command() {
        let root = tempfile::tempdir().unwrap();
        let (_database, registry, probe, _) = stuck_chat(root.path()).await;

        // A command's status check is waiting on the database...
        let checking = {
            let registry = registry.clone();
            tokio::spawn(async move { registry.reconcile_status("session-1").await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        // ...when a launch, close or exit asks for the table to change it.
        let changing = {
            let drivers = registry.drivers.clone();
            tokio::spawn(async move {
                drivers.write().await;
            })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;

        // Stop's first question is whether the chat has a live agent.
        let answered = tokio::time::timeout(Duration::from_secs(1), registry.has_driver("session-1")).await;
        probe.notify_waiters();
        assert!(answered.is_ok(), "the table stayed locked while a status check waited on the database");
        tokio::time::timeout(Duration::from_secs(1), changing).await.unwrap().unwrap();
        checking.await.unwrap().unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn stop_stops_a_chat_whose_agent_never_answers_it() {
        let root = tempfile::tempdir().unwrap();
        let (database, registry, probe, closed) = stuck_chat(root.path()).await;
        // The probe answers at once here; only Stop is stuck.
        let answering = {
            let probe = probe.clone();
            tokio::spawn(async move {
                loop {
                    probe.notify_waiters();
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
        };

        // The agent never answers, so Stop returning at all is the proof.
        // Paused time runs ahead while the database works on its own thread,
        // so how long it took is not measured.
        let reply = tokio::time::timeout(
            STOP_WAIT * 4,
            registry.execute(&command(CommandKind::SessionStop, json!({"sessionId":"session-1"}))),
        )
        .await
        .expect("Stop waited for an agent that never answers")
        .unwrap();
        answering.abort();

        assert_eq!(reply["detached"], json!(true));
        assert!(!registry.has_driver("session-1").await, "the next message starts a fresh agent");
        let session = database.get_session("session-1".into()).await.unwrap().unwrap();
        assert_eq!(session.state, "stopped");
        assert!(closed.load(Ordering::SeqCst), "the agent that did not respond was closed, not left running");
        for _ in 0..100 {
            if registry.supervising.lock().await.get("session-1").copied().unwrap_or(0) == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the chat's driver was never handed back");
    }

    #[tokio::test(start_paused = true)]
    async fn close_closes_a_chat_whose_agent_never_answers_it() {
        let root = tempfile::tempdir().unwrap();
        let (database, registry, probe, _) = stuck_chat(root.path()).await;
        let answering = {
            let probe = probe.clone();
            tokio::spawn(async move {
                loop {
                    probe.notify_waiters();
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
        };

        // A busy agent that never releases: Close returning at all is the proof.
        let reply = tokio::time::timeout(
            CLOSE_WAIT * 4,
            registry.execute(&command(CommandKind::SessionClose, json!({"sessionId":"session-1"}))),
        )
        .await
        .expect("Close waited for an agent that never answers")
        .unwrap();
        answering.abort();

        assert_eq!(reply["ok"], json!(true));
        assert!(!registry.has_driver("session-1").await, "the closed chat still had an agent");
        let session = database.get_session("session-1".into()).await.unwrap().unwrap();
        assert_eq!(session.state, "dormant");
    }

    async fn say_state(database: &ChatDb, state: &str) {
        database
            .append(
                serde_json::from_value(json!({
                    "type":"session.state","sessionId":"session-1","seq":0,
                    "at":"2026-09-19T00:00:02Z","state":state,"label":state
                }))
                .unwrap(),
            )
            .await
            .unwrap();
    }

    /// Wait for the queue to empty, or give up so the test fails on the
    /// assertion that follows rather than on a timeout.
    async fn until_nothing_waits(database: &ChatDb) {
        for _ in 0..100 {
            if database
                .queued_messages("session-1".into())
                .await
                .unwrap()
                .is_empty()
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// bw-r54j.1, bw-r54j.2: a message written into a working chat waits, is
    /// still waiting after the server is restarted, and goes out by itself —
    /// once each, oldest first — as soon as the chat says it has settled.
    #[tokio::test]
    async fn a_held_message_outlives_a_restart_and_sends_itself_when_the_turn_ends() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("workbench.db");
        let database = ChatDb::open(&file).unwrap();
        let registry = WorkbenchRegistry::new(
            database.clone(),
            paths(root.path()),
            Arc::new(FakeFactory { calls: Arc::new(AtomicUsize::new(0)) }),
        );
        database.create_session(a_chat("thinking")).await.unwrap();
        registry
            .execute(&command(CommandKind::SessionStart, json!({"sessionId":"session-1","provider":"claude"})))
            .await
            .unwrap();
        say_state(&database, "thinking").await;

        for text in ["first thing", "second thing"] {
            registry
                .execute(&command(CommandKind::PromptQueue, json!({"sessionId":"session-1","text":text})))
                .await
                .unwrap();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let waiting = database.queued_messages("session-1".into()).await.unwrap();
        assert_eq!(waiting.len(), 2, "a working chat is not interrupted: {waiting:?}");
        assert_eq!(waiting[0]["text"], json!("first thing"));

        // The user's own words, kept where a restart cannot lose them. A real
        // restart ends every task of the old server; stop its agents so none of
        // its work is still running against the reopened file.
        registry.shutdown().await;
        drop(registry);
        drop(database);
        let database = ChatDb::open(&file).unwrap();
        assert_eq!(
            database.queued_messages("session-1".into()).await.unwrap().len(),
            2,
            "a restarted server still holds what was written"
        );

        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let registry = WorkbenchRegistry::new(
            database.clone(),
            paths(root.path()),
            Arc::new(OneDriverFactory {
                driver: std::sync::Mutex::new(Some(Box::new(RecordingDriver { sent: sent.clone() }))),
            }),
        );
        registry
            .execute(&command(CommandKind::SessionStart, json!({"sessionId":"session-1","provider":"claude"})))
            .await
            .unwrap();
        say_state(&database, "thinking").await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(sent.lock().unwrap().is_empty(), "still working, still waiting");

        say_state(&database, "idle").await;
        until_nothing_waits(&database).await;
        assert_eq!(
            *sent.lock().unwrap(),
            vec!["first thing".to_string(), "second thing".to_string()],
            "each message sent once, oldest first, with nobody clicking anything"
        );
        let events = database.events_since("session-1".into(), 0).await.unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == super::super::protocol::EventKind::PromptReleased
                    && event.fields.get("reason") == Some(&json!("sent")))
                .count(),
            2,
            "the queue says both messages left it"
        );
    }

    /// bw-ekpt.2: the queue drains when the reply ends, not when the last
    /// background task the reply started ends.
    ///
    /// `waiting_for_agents` is only ever reached once the reply is over, so a
    /// message waiting behind that reply has nothing left to wait for. A chat
    /// that lost its turn is the other way round, and still keeps what was
    /// written until the user sends it manually.
    #[tokio::test]
    async fn a_waiting_message_goes_out_while_a_background_task_is_still_running() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let registry = WorkbenchRegistry::new(
            database.clone(),
            paths(root.path()),
            Arc::new(OneDriverFactory {
                driver: std::sync::Mutex::new(Some(Box::new(RecordingDriver { sent: sent.clone() }))),
            }),
        );
        database.create_session(a_chat("thinking")).await.unwrap();
        registry
            .execute(&command(CommandKind::SessionStart, json!({"sessionId":"session-1","provider":"claude"})))
            .await
            .unwrap();
        say_state(&database, "thinking").await;
        registry
            .execute(&command(CommandKind::PromptQueue, json!({"sessionId":"session-1","text":"one more thing"})))
            .await
            .unwrap();

        // Lost its turn: what was written stays where it is.
        say_state(&database, "stopped").await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            sent.lock().unwrap().is_empty(),
            "a chat that lost its turn does not have the user's next message pushed into it"
        );

        say_state(&database, "waiting_for_agents").await;
        until_nothing_waits(&database).await;
        assert_eq!(
            *sent.lock().unwrap(),
            vec!["one more thing".to_string()],
            "the reply is over, so the message goes, though a task it started is still running"
        );
    }

    /// A driver that writes down every command it was handed, by kind and text.
    struct KindsDriver {
        seen: Arc<std::sync::Mutex<Vec<String>>>,
        /// A kind this driver answers with a refusal, as a provider without it does.
        refuses: Option<&'static str>,
        /// How many of the main agent's tools a main stop says it moved.
        moves: u64,
    }
    impl ProviderDriver for KindsDriver {
        fn provider(&self) -> &'static str {
            "claude"
        }
        fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
            let text = command.at("text").as_str().unwrap_or_default();
            self.seen.lock().unwrap().push(
                format!("{} {text}", json!(command.kind).as_str().unwrap_or_default())
                    .trim_end()
                    .to_string(),
            );
            let refused = self.refuses == json!(command.kind).as_str();
            let answer = if command.kind == CommandKind::SessionStopMain {
                json!({"ok":true,"stopped":self.moves,"kept":0})
            } else {
                json!({"ok":true,"messageId":"message-1"})
            };
            Box::pin(async move {
                if refused {
                    return Err("Method not found".to_string());
                }
                Ok(answer)
            })
        }
        fn close<'a>(&'a mut self) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"ok":true})) })
        }
    }

    async fn kinds_registry(
        root: &std::path::Path,
        state: &str,
    ) -> (WorkbenchRegistry, ChatDb, Arc<std::sync::Mutex<Vec<String>>>) {
        refusing_kinds_registry(root, state, None, 1).await
    }

    async fn refusing_kinds_registry(
        root: &std::path::Path,
        state: &str,
        refuses: Option<&'static str>,
        moves: u64,
    ) -> (WorkbenchRegistry, ChatDb, Arc<std::sync::Mutex<Vec<String>>>) {
        let database = ChatDb::open(&root.join("workbench.db")).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let registry = WorkbenchRegistry::new(
            database.clone(),
            paths(root),
            Arc::new(OneDriverFactory {
                driver: std::sync::Mutex::new(Some(Box::new(KindsDriver { seen: seen.clone(), refuses, moves }))),
            }),
        );
        database.create_session(a_chat(state)).await.unwrap();
        registry
            .execute(&command(CommandKind::SessionStart, json!({"sessionId":"session-1","provider":"claude"})))
            .await
            .unwrap();
        say_state(&database, state).await;
        seen.lock().unwrap().clear();
        (registry, database, seen)
    }

    fn waiting_texts(queued: &[Value]) -> Vec<&str> {
        queued
            .iter().map(|queued| queued["text"].as_str().unwrap()).collect()
    }

    /// A question asked `ago` milliseconds before now.
    async fn asks_a_question(database: &ChatDb, id: &str, ago: i64) {
        let at = chrono::Utc::now() - chrono::Duration::milliseconds(ago);
        let asked = json!({"type":"question.requested","sessionId":"session-1","seq":0,"at":at.to_rfc3339(),
            "requestId":id,"blocking":true,"questions":[{"id":"db","header":"Database","prompt":"Which?","selection":"single","options":[]}]});
        database.append(serde_json::from_value(asked).unwrap()).await.unwrap();
    }

    async fn open_question_ids(database: &ChatDb) -> Vec<String> {
        let open = database.open_questions("session-1".into()).await.unwrap();
        open.iter().map(|card| card["id"].as_str().unwrap().to_string()).collect()
    }

    /// A message that waited in the queue answers nothing the chat asked while
    /// it waited: the user had not seen that question when they wrote it.
    #[tokio::test]
    async fn a_queued_message_closes_only_the_questions_asked_before_it() {
        let root = tempfile::tempdir().unwrap();
        let (registry, database, seen) = kinds_registry(root.path(), "streaming").await;
        asks_a_question(&database, "before", 1_000).await;
        registry
            .execute(&command(CommandKind::PromptQueue, json!({"sessionId":"session-1","text":"and then this"})))
            .await
            .unwrap();
        asks_a_question(&database, "after", -1_000).await;
        say_state(&database, "idle").await;
        until_nothing_waits(&database).await;
        for _ in 0..100 {
            if open_question_ids(&database).await.len() < 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(*seen.lock().unwrap(), ["prompt.send and then this"]);
        assert_eq!(open_question_ids(&database).await, ["after"]);
    }

    /// Sending a queued message now is the user passing over every question
    /// they can see, whenever they wrote it. The chat is between turns or the
    /// message goes past its subagents, so nothing but the send says so.
    #[tokio::test]
    async fn a_queued_message_sent_now_closes_every_question_asked_by_now() {
        let root = tempfile::tempdir().unwrap();
        for state in ["idle", "streaming"] {
            let root = root.path().join(state);
            std::fs::create_dir_all(&root).unwrap();
            let (registry, database, _) = kinds_registry(&root, "streaming").await;
            registry
                .execute(&command(CommandKind::PromptQueue, json!({"sessionId":"session-1","text":"and then this"})))
                .await
                .unwrap();
            let waiting = database.queued_messages("session-1".into()).await.unwrap();
            tokio::time::sleep(Duration::from_millis(30)).await;
            asks_a_question(&database, "after", 10).await;
            if state == "idle" {
                // Stopped rather than finished, so the queue is not drained.
                say_state(&database, "stopped").await;
            }
            registry
                .execute(&command(CommandKind::PromptPush, json!({"sessionId":"session-1","queuedId":waiting[0]["id"]})))
                .await
                .unwrap();
            for _ in 0..100 {
                if open_question_ids(&database).await.is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert!(open_question_ids(&database).await.is_empty(), "a message sent now left a question open ({state})");
        }
    }

    /// bw-fhyi: a message sent into a turn is never handed to the busy agent,
    /// where it would wait behind the running command and die with the
    /// process. The app keeps it first in the queue, ends the turn, and the turn's
    /// end sends it before anything that waited longer.
    #[tokio::test]
    async fn a_message_sent_into_a_turn_waits_first_and_ends_the_turn() {
        let root = tempfile::tempdir().unwrap();
        let (registry, database, seen) = kinds_registry(root.path(), "running_tool").await;
        registry
            .execute(&command(CommandKind::PromptQueue, json!({"sessionId":"session-1","text":"when you are done"})))
            .await
            .unwrap();

        let answer = registry
            .execute(&command(CommandKind::PromptSend, json!({"sessionId":"session-1","text":"stop and read this"})))
            .await
            .unwrap();
        assert_eq!(answer["queued"]["text"], json!("stop and read this"), "the answer says it is waiting");
        assert_eq!(
            *seen.lock().unwrap(),
            vec!["session.interrupt".to_string()],
            "the turn is ended, and nothing is handed to the agent while it runs"
        );
        let waiting = database.queued_messages("session-1".into()).await.unwrap();
        assert_eq!(waiting_texts(&waiting), vec!["stop and read this", "when you are done"]);

        // The interrupted turn settles as Ready, and its end sends the message.
        say_state(&database, "idle").await;
        for _ in 0..100 {
            if seen.lock().unwrap().len() > 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(seen.lock().unwrap()[1], "prompt.send stop and read this");
    }

    /// Queue three messages from another chat, a worker's report and the
    /// user's own line, in that order, for chat session-1.
    async fn queue_lines_from_chats(registry: &WorkbenchRegistry) {
        let chat = json!({"kind":"chat","label":"Message from chat \"Corsetta\""});
        let worker = json!({"kind":"worker","label":"Worker \"tiles\" finished"});
        for (text, from) in [("chat says 1", &chat), ("chat says 2", &chat), ("chat says 3", &chat), ("tiles report", &worker)] {
            registry
                .execute(&command(CommandKind::PromptQueue, json!({"sessionId":"session-1","text":text,"from":from})))
                .await
                .unwrap();
        }
        registry
            .execute(&command(CommandKind::PromptQueue, json!({"sessionId":"session-1","text":"my own line"})))
            .await
            .unwrap();
    }

    /// Lines other chats and Atelier left waiting go as one message when the
    /// turn ends: four of them cost the chat one turn, not four. The user's
    /// own line after them is never merged and goes on its own.
    #[tokio::test]
    async fn lines_from_other_chats_waiting_together_go_as_one_message() {
        let root = tempfile::tempdir().unwrap();
        let (registry, database, seen) = kinds_registry(root.path(), "running_tool").await;
        queue_lines_from_chats(&registry).await;
        say_state(&database, "idle").await;
        for _ in 0..100 {
            if !seen.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let sent = seen.lock().unwrap().first().cloned().unwrap_or_default();
        for line in ["chat says 1", "chat says 2", "chat says 3", "tiles report"] {
            assert!(sent.contains(line), "the waiting lines did not go as one message: {line:?} is missing from {sent:?}");
        }
        assert!(!sent.contains("my own line"), "the user's own line was merged: {sent:?}");
        // The sent lines leave the queue once the agent has taken them.
        let mut waiting = Vec::new();
        for _ in 0..100 {
            waiting = database.queued_messages("session-1".into()).await.unwrap();
            if waiting.len() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(waiting_texts(&waiting), vec!["my own line"]);
    }

    /// When the combined message is refused, every line in it waits again,
    /// in its place.
    #[tokio::test]
    async fn lines_sent_together_and_refused_all_wait_again() {
        let root = tempfile::tempdir().unwrap();
        let (registry, database, seen) = refusing_kinds_registry(root.path(), "running_tool", Some("prompt.send"), 1).await;
        queue_lines_from_chats(&registry).await;
        say_state(&database, "idle").await;
        for _ in 0..100 {
            if !seen.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let sent = seen.lock().unwrap().first().cloned().unwrap_or_default();
        assert!(sent.contains("tiles report"), "the waiting lines did not go as one message: {sent:?}");
        let waiting = database.queued_messages("session-1".into()).await.unwrap();
        assert_eq!(
            waiting_texts(&waiting),
            vec!["chat says 1", "chat says 2", "chat says 3", "tiles report", "my own line"],
            "a refused combined message lost lines"
        );
    }

    /// A line sent into a turn is announced once, already pushed and under the
    /// composer's own id, so it is never drawn as waiting on its way to being
    /// sent. Stopping the turn instead puts it back to waiting.
    #[tokio::test]
    async fn a_line_sent_into_a_turn_keeps_its_name_and_is_announced_once_as_sent() {
        let root = tempfile::tempdir().unwrap();
        let (registry, database, _) = kinds_registry(root.path(), "running_tool").await;
        let answer = registry
            .execute(&command(
                CommandKind::PromptSend,
                json!({"sessionId":"session-1","messageId":"line-0001","text":"stop and read this"}),
            ))
            .await
            .unwrap();
        assert_eq!(answer["queued"]["id"], json!("line-0001"));
        assert_eq!(answer["queued"]["pushed"], json!(true));
        let announced = |events: Vec<Event>| {
            events
                .into_iter()
                .map(|event| serde_json::to_value(event).unwrap())
                .filter(|event| event["type"] == "prompt.queued")
                .map(|event| {
                    (event["message"]["id"].clone(), event["message"]["pushed"].clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            announced(database.events_since("session-1".into(), 0).await.unwrap()),
            vec![(json!("line-0001"), json!(true))],
        );

        registry
            .execute(&command(CommandKind::SessionStop, json!({"sessionId":"session-1"})))
            .await
            .unwrap();
        let waiting = database.queued_messages("session-1".into()).await.unwrap();
        assert_eq!(waiting[0]["pushed"], json!(false));
        assert_eq!(
            announced(database.events_since("session-1".into(), 0).await.unwrap()).last(),
            Some(&(json!("line-0001"), json!(false))),
        );
        // Sent later, it is recorded under the same name.
        let prompt = queued_as_prompt("session-1", &waiting[0]).unwrap();
        assert_eq!(prompt.at("messageId"), &json!("line-0001"));
    }

    /// A driver that ends turns but will not take a prompt.
    struct NoPromptDriver;
    impl ProviderDriver for NoPromptDriver {
        fn provider(&self) -> &'static str {
            "claude"
        }
        fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
            let refused = command.kind == CommandKind::PromptSend;
            Box::pin(async move {
                if refused {
                    Err("the agent would not take it".to_string())
                } else {
                    Ok(json!({"ok":true}))
                }
            })
        }
        fn close<'a>(&'a mut self) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"ok":true})) })
        }
    }

    /// A line pushed into a turn, whose send is then refused, is waiting
    /// again, and is no longer drawn as sent.
    #[tokio::test]
    async fn a_pushed_line_the_agent_refuses_goes_back_to_waiting() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let registry = WorkbenchRegistry::new(
            database.clone(),
            paths(root.path()),
            Arc::new(OneDriverFactory {
                driver: std::sync::Mutex::new(Some(Box::new(NoPromptDriver))),
            }),
        );
        database.create_session(a_chat("running_tool")).await.unwrap();
        registry
            .execute(&command(CommandKind::SessionStart, json!({"sessionId":"session-1","provider":"claude"})))
            .await
            .unwrap();
        say_state(&database, "running_tool").await;
        registry
            .execute(&command(
                CommandKind::PromptSend,
                json!({"sessionId":"session-1","messageId":"line-0002","text":"read this now"}),
            ))
            .await
            .unwrap();

        say_state(&database, "idle").await;
        let mut last = Value::Null;
        for _ in 0..100 {
            last = database
                .events_since("session-1".into(), 0)
                .await
                .unwrap()
                .into_iter()
                .map(|event| serde_json::to_value(event).unwrap())
                .filter(|event| event["type"] == "prompt.queued")
                .last()
                .unwrap_or(Value::Null);
            if last["message"]["pushed"] == json!(false) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(last["message"]["id"], json!("line-0002"));
        assert_eq!(last["message"]["pushed"], json!(false), "the screen is told it is waiting again");
        let waiting = database.queued_messages("session-1".into()).await.unwrap();
        assert_eq!(waiting[0]["pushed"], json!(false));
    }

    #[test]
    fn a_message_id_the_composer_did_not_choose_well_is_replaced() {
        let named = |id: Value| {
            message_id(&command(CommandKind::PromptSend, json!({"sessionId":"s","messageId":id})))
        };
        assert_eq!(named(json!("0d1c8a52-6c1e-4f35-9a55-1b6f0f1d2c3e")), "0d1c8a52-6c1e-4f35-9a55-1b6f0f1d2c3e");
        for bad in [json!("short"), json!("has space in it"), json!("x".repeat(65)), json!(7), Value::Null] {
            let id = named(bad.clone());
            assert_ne!(json!(id), bad);
            assert_eq!(id.len(), 36);
        }
    }

    /// bw-fhyi: pushing a queued message into a turn is the same path — it
    /// goes to the front and the turn is ended for it.
    #[tokio::test]
    async fn a_queued_message_pushed_into_a_turn_goes_first_and_ends_the_turn() {
        let root = tempfile::tempdir().unwrap();
        let (registry, database, seen) = kinds_registry(root.path(), "thinking").await;
        for text in ["first written", "pushed now"] {
            registry
                .execute(&command(CommandKind::PromptQueue, json!({"sessionId":"session-1","text":text})))
                .await
                .unwrap();
        }
        let waiting = database.queued_messages("session-1".into()).await.unwrap();
        let pushed = waiting[1]["id"].clone();

        registry
            .execute(&command(CommandKind::PromptPush, json!({"sessionId":"session-1","queuedId":pushed})))
            .await
            .unwrap();
        assert_eq!(*seen.lock().unwrap(), vec!["session.interrupt".to_string()]);
        let waiting = database.queued_messages("session-1".into()).await.unwrap();
        assert_eq!(waiting_texts(&waiting), vec!["pushed now", "first written"]);
    }

    async fn open_with_a_running_subagent(database: &ChatDb) {
        database
            .append(
                serde_json::from_value(json!({
                    "type":"agent.started","sessionId":"session-1","seq":0,
                    "at":"2026-09-19T00:00:01Z","agentId":"subagent-1","toolCallId":"call-1",
                    "kind":"subagent","what":"a long search","agentType":null,"model":null
                }))
                .unwrap(),
            )
            .await
            .unwrap();
    }

    /// bw-pnhyd.1: with a subagent running, sending now stops only the main
    /// agent's tools and steers the message into the turn. No cancel is sent,
    /// so the subagent is not ended with the turn.
    #[tokio::test]
    async fn a_message_sent_now_past_a_running_subagent_keeps_the_subagent() {
        let root = tempfile::tempdir().unwrap();
        let (registry, database, seen) = kinds_registry(root.path(), "running_tool").await;
        open_with_a_running_subagent(&database).await;
        say_state(&database, "running_tool").await;

        registry
            .execute(&command(CommandKind::PromptSend, json!({"sessionId":"session-1","text":"stop and read this"})))
            .await
            .unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            vec!["session.stop-main".to_string(), "prompt.send stop and read this".to_string()],
        );
        assert!(database.queued_messages("session-1".into()).await.unwrap().is_empty(), "the agent has it");
    }

    /// bw-pnhyd.1: a provider without the main-agent stop gets the cancel, as
    /// before, and the message waits first in the queue for the turn's end.
    #[tokio::test]
    async fn without_the_main_stop_a_message_sent_now_ends_the_turn() {
        let root = tempfile::tempdir().unwrap();
        let (registry, database, seen) =
            refusing_kinds_registry(root.path(), "running_tool", Some("session.stop-main"), 1).await;
        open_with_a_running_subagent(&database).await;
        say_state(&database, "running_tool").await;

        registry
            .execute(&command(CommandKind::PromptSend, json!({"sessionId":"session-1","text":"stop and read this"})))
            .await
            .unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            vec!["session.stop-main".to_string(), "session.interrupt".to_string()],
        );
        let waiting = database.queued_messages("session-1".into()).await.unwrap();
        assert_eq!(waiting_texts(&waiting), vec!["stop and read this"]);
        assert_eq!(waiting[0]["pushed"], json!(true), "drawn as sent, not as waiting");
    }

    /// bw-pnhyd.1: a tool the main stop could not move is still running, and
    /// a question is only cleared by the cancel. Either way the message would
    /// wait behind it, so the turn is ended as before.
    #[tokio::test]
    async fn a_main_agent_the_stop_cannot_reach_still_gets_the_cancel() {
        for (state, expected) in [
            ("running_tool", vec!["session.stop-main", "session.interrupt"]),
            ("waiting_permission", vec!["session.interrupt"]),
        ] {
            let root = tempfile::tempdir().unwrap();
            let (registry, database, seen) = refusing_kinds_registry(root.path(), state, None, 0).await;
            open_with_a_running_subagent(&database).await;
            say_state(&database, state).await;

            registry
                .execute(&command(CommandKind::PromptSend, json!({"sessionId":"session-1","text":"stop and read this"})))
                .await
                .unwrap();
            assert_eq!(*seen.lock().unwrap(), expected, "in {state}");
            let waiting = database.queued_messages("session-1".into()).await.unwrap();
            assert_eq!(waiting_texts(&waiting), vec!["stop and read this"], "in {state}");
        }
    }

    /// bw-fhyi: a chat whose reply is over, waiting only on a task it sent
    /// away, has no turn to end. A message sent then is simply sent.
    #[tokio::test]
    async fn a_message_past_a_finished_reply_is_sent_without_an_interrupt() {
        let root = tempfile::tempdir().unwrap();
        let (registry, database, seen) = kinds_registry(root.path(), "waiting_for_agents").await;
        registry
            .execute(&command(CommandKind::PromptSend, json!({"sessionId":"session-1","text":"and another thing"})))
            .await
            .unwrap();
        assert_eq!(*seen.lock().unwrap(), vec!["prompt.send and another thing".to_string()]);
        assert!(database.queued_messages("session-1".into()).await.unwrap().is_empty());
    }

    /// bw-r54j.3: a provider that refuses the message leaves it waiting, not
    /// stranded with nothing under it.
    #[tokio::test]
    async fn a_refused_push_leaves_the_message_waiting() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let registry = WorkbenchRegistry::new(
            database.clone(),
            paths(root.path()),
            Arc::new(OneDriverFactory {
                driver: std::sync::Mutex::new(Some(Box::new(RefusingDriver))),
            }),
        );
        database.create_session(a_chat("thinking")).await.unwrap();
        registry
            .execute(&command(CommandKind::SessionStart, json!({"sessionId":"session-1","provider":"claude"})))
            .await
            .unwrap();
        let queued = registry
            .execute(&command(CommandKind::PromptQueue, json!({"sessionId":"session-1","text":"say this now"})))
            .await
            .unwrap();
        let queued_id = queued["queued"]["id"].as_str().unwrap().to_string();

        let refused = registry
            .execute(&command(CommandKind::PromptPush, json!({"sessionId":"session-1","queuedId":queued_id})))
            .await;
        assert!(refused.is_err(), "the refusal is the user's to see: {refused:?}");
        let waiting = database.queued_messages("session-1".into()).await.unwrap();
        assert_eq!(waiting.len(), 1, "it is still waiting, and still sendable");
        assert_eq!(waiting[0]["text"], json!("say this now"));
        // Waiting, not drawn as sent: the screen's last word on it says so.
        assert_eq!(waiting[0]["pushed"], json!(false));
        let last = database
            .events_since("session-1".into(), 0)
            .await
            .unwrap()
            .into_iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .filter(|event| event["type"] == "prompt.queued")
            .last()
            .unwrap();
        assert_eq!(last["message"]["pushed"], json!(false));

        // And it can still be dropped, which a claimed message could not be.
        registry
            .execute(&command(CommandKind::PromptDrop, json!({"sessionId":"session-1","queuedId":queued_id})))
            .await
            .unwrap();
        assert!(database.queued_messages("session-1".into()).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn extensions_commands_read_and_change_the_named_accounts_files() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let registry = WorkbenchRegistry::new(
            database,
            RegistryPaths {
                home: root.path().join("home"),
                system: std::collections::BTreeMap::from([("claude", root.path().join("claude")), ("codex", root.path().join("codex"))]),
                profiles: root.path().join("profiles"),
                media: root.path().join("media"),
            },
            Arc::new(FakeFactory { calls: Arc::new(AtomicUsize::new(0)) }),
        );
        let market = root.path().join("claude/plugins/known_marketplaces.json");
        std::fs::create_dir_all(market.parent().unwrap()).unwrap();
        std::fs::write(&market, r#"{"official":{"source":{"source":"github","repo":"anthropics/official"}}}"#).unwrap();

        // The system account reads the directory the server booted with.
        let listed = registry
            .execute(&command(CommandKind::ExtensionsList, json!({"provider":"claude","scope":"account"})))
            .await
            .unwrap();
        assert_eq!(listed["kinds"][0]["kind"], json!("plugins"));
        assert_eq!(listed["kinds"][1]["kind"], json!("marketplaces"));
        assert_eq!(listed["kinds"][1]["items"][0]["id"], json!("official"));
        assert_eq!(listed["kinds"][1]["items"][0]["description"], json!("github anthropics/official"));
        // Codex plugins belong to an account: a project lists the account's,
        // read off disk, and has none to move. (An account's are its CLI's
        // answers, and the adapter's own tests cover them.)
        let project = root.path().join("project");
        let listed = registry
            .execute(&command(CommandKind::ExtensionsList, json!({"provider":"codex","scope":"project","projectPath":project})))
            .await
            .unwrap();
        assert_eq!(listed["kinds"], json!([{"kind": "plugins", "label": "Plugins", "items": []}]));
        assert_eq!(listed["fixed"], json!(true));
        let refused = registry
            .execute(&command(CommandKind::PluginInstall, json!({"provider":"codex","scope":"project","projectPath":project,"id":"gmail@openai-curated-remote"})))
            .await;
        assert!(refused.unwrap_err().contains("account"));

        // A created account reads its own directory, which starts empty.
        let made = registry
            .execute(&command(CommandKind::ProfileCreate, json!({"provider":"claude","name":"Work"})))
            .await
            .unwrap();
        let profile = made["profile"]["id"].as_str().unwrap().to_string();
        let listed = registry
            .execute(&command(CommandKind::ExtensionsList, json!({"provider":"claude","scope":"account","profileId":profile})))
            .await
            .unwrap();
        assert_eq!(listed["kinds"][1]["items"], json!([]));

        // Switching a plugin on lands in that account's settings.json, whether
        // Claude's CLI did it or the fallback edit did.
        let answer = registry
            .execute(&command(
                CommandKind::PluginSetEnabled,
                json!({"provider":"claude","scope":"account","profileId":profile,"id":"notion@official","enabled":true}),
            ))
            .await
            .unwrap();
        assert_eq!(answer["ok"], json!(true), "{answer}");
        let settings: Value = serde_json::from_str(
            &std::fs::read_to_string(registry.account_dir("claude", Some(&profile)).join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(settings["enabledPlugins"]["notion@official"], json!(true));
        assert_eq!(answer["kinds"][0]["items"][0]["id"], json!("notion@official"));
        assert_eq!(answer["kinds"][0]["items"][0]["enabled"], json!(true));
        assert!(!root.path().join("claude/settings.json").exists(), "the system account was left alone");

        assert!(registry
            .execute(&command(CommandKind::ExtensionsList, json!({"provider":"claude","scope":"project","projectPath":"relative"})))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn account_switch_resolves_only_the_previous_sign_in_requests() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let registry = WorkbenchRegistry::new(
            database.clone(),
            paths(root.path()),
            Arc::new(FakeFactory { calls: Arc::new(AtomicUsize::new(0)) }),
        );
        let chat = a_chat("idle");
        database.create_session(chat.clone()).await.unwrap();
        super::super::provider::append_started(&database, &chat, false).await.unwrap();
        let failure = |id: &str, kind: &str| serde_json::from_value(json!({
            "type":"provider.message","sessionId":chat.id,"seq":0,"at":chat.created_at,
            "signal":{"id":id,"kind":kind,"phase":"active","scope":"session","severity":"blocking"}
        })).unwrap();
        database.append_many(vec![
            failure("condition:authentication", "authentication"),
            failure("provider-login", "authentication"),
            failure("network", "network"),
        ]).await.unwrap();
        let switch = |profile: &str| command(
            CommandKind::SessionProfile, json!({"sessionId":chat.id,"profileId":profile}),
        );
        registry.execute(&switch("system")).await.unwrap();
        assert_eq!(database.current_notices(chat.id.clone()).await.unwrap().len(), 3);
        let made = registry.execute(&command(
            CommandKind::ProfileCreate, json!({"provider":"claude","name":"Work"}),
        )).await.unwrap();
        registry.execute(&switch(made["profile"]["id"].as_str().unwrap())).await.unwrap();

        let current = database.current_notices(chat.id.clone()).await.unwrap();
        assert_eq!(current.len(), 1, "only the network notice should remain: {current:?}");
        assert_eq!(current[0]["kind"], "network");
        let snapshot = database.snapshot(chat.id.clone()).await.unwrap();
        let phases: Vec<_> = snapshot.page.items.iter()
            .filter(|row| row["signal"]["kind"] == "authentication")
            .map(|row| row["signal"]["phase"].as_str().unwrap())
            .collect();
        assert_eq!(phases, ["active", "active", "resolved", "resolved"]);

        database.append_replay(vec![super::super::provider::reset_event(&chat.id).unwrap()]).await.unwrap();
        assert_eq!(database.current_notices(chat.id.clone()).await.unwrap(), current);
        database.append(failure("provider-login", "authentication")).await.unwrap();
        assert_eq!(database.current_notices(chat.id.clone()).await.unwrap().len(), 2);
        registry.execute(&command(CommandKind::SessionProfile, json!({
            "sessionId":chat.id,"provider":"codex","profileId":"system",
        }))).await.unwrap();
        assert_eq!(database.current_notices(chat.id).await.unwrap(), current);
    }

    #[tokio::test]
    async fn changing_account_keeps_the_chat_and_hands_its_words_to_the_next_process() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let registry = WorkbenchRegistry::new(
            database.clone(),
            RegistryPaths {
                home: root.path().join("home"),
                system: std::collections::BTreeMap::from([("claude", root.path().join("claude")), ("codex", root.path().join("codex"))]),
                profiles: root.path().join("profiles"),
                media: root.path().join("media"),
            },
            Arc::new(FakeFactory { calls: Arc::new(AtomicUsize::new(0)) }),
        );
        database.create_session(crate::workbench::store::Session {
            id: "session-1".into(),
            provider: "claude".into(),
            external_id: Some("old-thread".into()),
            project_id: "project".into(),
            project_path: "/project".into(),
            cwd: "/project".into(),
            model: None,
            permission_mode: "default".into(),
            effort: None,
            collaboration_mode: None,
            profile: None,
            title: Some("Existing chat".into()),
            state: "idle".into(),
            origin: "app".into(),
            created_at: "2026-09-13T00:00:00Z".into(),
            last_active_at: "2026-09-13T00:00:00Z".into(),
            last_spoke_at: None,
            begun_by: Some("person".into()),
            named_by_owner: false,
            auto_approve: false,
            parent_session_id: None,
            workers: None,
        }).await.unwrap();
        for value in [
            json!({"type":"message.started","sessionId":"session-1","seq":0,"at":"2026-09-13T00:00:01Z","messageId":"u1","role":"user"}),
            json!({"type":"text.delta","sessionId":"session-1","seq":0,"at":"2026-09-13T00:00:01Z","messageId":"u1","text":"remember the blue door"}),
            json!({"type":"message.completed","sessionId":"session-1","seq":0,"at":"2026-09-13T00:00:01Z","messageId":"u1"}),
        ] {
            database.append(serde_json::from_value(value).unwrap()).await.unwrap();
        }
        let made = registry.execute(&command(
            CommandKind::ProfileCreate,
            json!({"provider":"claude","name":"Work"}),
        )).await.unwrap();
        let profile = made["profile"]["id"].as_str().unwrap();

        registry.execute(&command(
            CommandKind::SessionProfile,
            json!({"sessionId":"session-1","profileId":profile}),
        )).await.unwrap();

        let stored = database.get_session("session-1".into()).await.unwrap().unwrap();
        assert_eq!(stored.profile.as_deref(), Some(profile));
        assert_eq!(stored.external_id, None, "the old account's remote id is not reused");
        assert_eq!(stored.state, "dormant");
        let handoff = database.saved_account_handoff("session-1".into()).await.unwrap().unwrap();
        assert!(handoff.contains("User: remember the blue door"), "{handoff}");
        assert!(database.timeline_count("session-1".into()).await.unwrap() >= 1);
    }

    #[tokio::test]
    async fn changing_provider_is_changing_account_to_another_provider() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let registry = WorkbenchRegistry::new(
            database.clone(),
            RegistryPaths {
                home: root.path().join("home"),
                system: std::collections::BTreeMap::from([("claude", root.path().join("claude")), ("codex", root.path().join("codex"))]),
                profiles: root.path().join("profiles"),
                media: root.path().join("media"),
            },
            Arc::new(FakeFactory { calls: Arc::new(AtomicUsize::new(0)) }),
        );
        database.create_session(crate::workbench::store::Session {
            id: "session-1".into(),
            provider: "claude".into(),
            external_id: Some("claude-thread".into()),
            project_id: "project".into(),
            project_path: "/project".into(),
            cwd: "/project".into(),
            model: Some("opus".into()),
            permission_mode: "acceptEdits".into(),
            effort: Some("high".into()),
            collaboration_mode: Some("plan".into()),
            profile: None,
            title: Some("Existing chat".into()),
            state: "idle".into(),
            origin: "app".into(),
            created_at: "2026-09-13T00:00:00Z".into(),
            last_active_at: "2026-09-13T00:00:00Z".into(),
            last_spoke_at: None,
            begun_by: Some("person".into()),
            named_by_owner: false,
            auto_approve: false,
            parent_session_id: None,
            workers: None,
        }).await.unwrap();
        for value in [
            json!({"type":"message.started","sessionId":"session-1","seq":0,"at":"2026-09-13T00:00:01Z","messageId":"u1","role":"user"}),
            json!({"type":"text.delta","sessionId":"session-1","seq":0,"at":"2026-09-13T00:00:01Z","messageId":"u1","text":"remember the blue door"}),
            json!({"type":"message.completed","sessionId":"session-1","seq":0,"at":"2026-09-13T00:00:01Z","messageId":"u1"}),
            json!({"type":"session.menu","sessionId":"session-1","seq":0,"at":"2026-09-13T00:00:02Z","models":[{"value":"opus","displayName":"Opus"}]}),
        ] {
            database.append(serde_json::from_value(value).unwrap()).await.unwrap();
        }

        let moved = registry.execute(&command(
            CommandKind::SessionProfile,
            json!({"sessionId":"session-1","provider":"codex","profileId":"system"}),
        )).await.unwrap();
        assert_eq!(moved["moved"], true, "the reply says so, for the new provider to be asked its choices");
        let offered = database.offered_menu("session-1".into()).await.unwrap();
        assert!(offered["models"].as_array().is_none_or(|models| models.iter().all(|m| m["value"] != "opus")),
            "a chat moved to Codex is not offered Claude's models: {offered}");

        let stored = database.get_session("session-1".into()).await.unwrap().unwrap();
        assert_eq!(stored.provider, "codex");
        assert_eq!(stored.external_id, None, "the Claude conversation is not resumed under Codex");
        assert_ne!(stored.model.as_deref(), Some("opus"), "Claude's model is not carried to Codex");
        assert_ne!(stored.permission_mode, "acceptEdits");
        assert_eq!(stored.collaboration_mode, None);
        assert_eq!(stored.state, "dormant");
        let handoff = database.saved_account_handoff("session-1".into()).await.unwrap().unwrap();
        assert!(handoff.contains("User: remember the blue door"), "{handoff}");
        assert_eq!(
            super::super::provider_reconciliation::complete_history_choice(&database, "session-1").await.unwrap(),
            super::super::provider_reconciliation::HistoryChoice::Leave,
            "opening the chat keeps its past instead of reading the new provider's record over it",
        );
        let notices: Vec<String> = database.events_since("session-1".into(), 0).await.unwrap().into_iter()
            .filter(|event| event.kind == crate::workbench::protocol::EventKind::Notice)
            .filter_map(|event| event.fields.get("text").and_then(Value::as_str).map(str::to_string))
            .collect();
        assert!(notices.iter().any(|text| text.starts_with("Switched to Codex.")), "{notices:?}");

        // Claude reads its records under a newer recipe than Codex; moving
        // back must not make an older Codex mark look stale and re-read.
        registry.execute(&command(
            CommandKind::SessionProfile,
            json!({"sessionId":"session-1","provider":"claude","profileId":"system"}),
        )).await.unwrap();
        assert_eq!(database.get_session("session-1".into()).await.unwrap().unwrap().provider, "claude");
        assert_eq!(
            super::super::provider_reconciliation::complete_history_choice(&database, "session-1").await.unwrap(),
            super::super::provider_reconciliation::HistoryChoice::Leave,
        );
    }

    #[tokio::test]
    async fn native_workbench_services_registry_routes_without_changing_command_replies() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let home = root.path().join("home");
        std::fs::create_dir_all(project.join(".claude")).unwrap();
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(project.join("CLAUDE.md"), "project rules").unwrap();
        std::fs::write(home.join(".claude/CLAUDE.md"), "personal rules").unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let registry = WorkbenchRegistry::new(
            database,
            RegistryPaths {
                home: home.clone(),
                system: std::collections::BTreeMap::from([("claude", home.join(".claude")), ("codex", home.join(".codex"))]),
                profiles: root.path().join("profiles"),
                media: root.path().join("media"),
            },
            Arc::new(FakeFactory {
                calls: calls.clone(),
            }),
        );

        let listed = registry
            .execute(&command(
                CommandKind::AgentFilesList,
                json!({"projectPath":project}),
            ))
            .await
            .unwrap();
        assert!(listed["files"]
            .as_array()
            .is_some_and(|files| !files.is_empty()));

        // Naming no project is the screen's opening view, not a mistake: the
        // personal files are still there to read, and a machine with nothing
        // registered has only those.
        let personal = registry
            .execute(&command(CommandKind::AgentFilesList, json!({})))
            .await
            .unwrap();
        let own = home.join(".claude/CLAUDE.md");
        assert!(personal["files"]
            .as_array()
            .is_some_and(|files| files.iter().any(|file| file["path"] == json!(own))));
        assert_eq!(
            registry
                .execute(&command(CommandKind::AgentFilesRead, json!({"path":own}),))
                .await
                .unwrap()["content"],
            json!("personal rules")
        );

        registry
            .execute(&command(
                CommandKind::ProviderDefaultsWrite,
                json!({"provider":"claude","kind":"effort","value":"high"}),
            ))
            .await
            .unwrap();
        assert_eq!(
            registry
                .execute(&command(
                    CommandKind::ProviderDefaultsRead,
                    json!({"provider":"claude"}),
                ))
                .await
                .unwrap()["effort"],
            "high"
        );

        let opened = registry
            .execute(&command(
                CommandKind::SessionStart,
                json!({"provider":"claude"}),
            ))
            .await
            .unwrap();
        assert_eq!(opened, json!({"id":"session-1","provider":"claude"}));
        let sent = registry
            .execute(&command(
                CommandKind::PromptSend,
                json!({"sessionId":"session-1","text":"hello"}),
            ))
            .await
            .unwrap();
        assert_eq!(sent, json!({"ok":true,"messageId":"message-1"}));
        registry
            .execute(&command(
                CommandKind::SessionClose,
                json!({"sessionId":"session-1"}),
            ))
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(!registry.has_driver("session-1").await);

        assert!(registry
            .execute(&command(
                CommandKind::SessionStart,
                json!({"provider":"broken"}),
            ))
            .await
            .is_err());
        assert!(!registry.has_driver("session-1").await);
    }

    /// A default is a fact about the account it is saved under.
    ///
    /// Starring a model while working on the work profile writes the work
    /// account's settings file. The user's own directory — the one their
    /// terminal reads — must be left exactly as it was, or a preference set
    /// inside one account would silently follow them into the other.
    #[tokio::test]
    async fn a_default_is_written_to_the_account_the_chat_runs_on() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let paths = RegistryPaths {
            home: home.clone(),
            system: std::collections::BTreeMap::from([("claude", home.join(".claude")), ("codex", home.join(".codex"))]),
            profiles: root.path().join("profiles"),
            media: root.path().join("media"),
        };
        let profiles = Profiles::new(paths.profiles.clone(), paths.system.clone());
        let work = profiles.create("claude", "Work").unwrap();
        let registry = WorkbenchRegistry::new(
            database,
            paths,
            Arc::new(FakeFactory {
                calls: Arc::new(AtomicUsize::new(0)),
            }),
        );

        registry
            .execute(&command(
                CommandKind::ProviderDefaultsWrite,
                json!({"provider":"claude","kind":"effort","value":"high","profileId":work.id}),
            ))
            .await
            .unwrap();

        assert_eq!(
            registry
                .execute(&command(
                    CommandKind::ProviderDefaultsRead,
                    json!({"provider":"claude","profileId":work.id}),
                ))
                .await
                .unwrap()["effort"],
            "high"
        );
        assert_eq!(
            registry
                .execute(&command(
                    CommandKind::ProviderDefaultsRead,
                    json!({"provider":"claude"}),
                ))
                .await
                .unwrap()["effort"],
            Value::Null,
            "the account the server booted with is untouched"
        );
        assert!(
            !home.join(".claude/settings.json").exists(),
            "the user's own settings file was not even created"
        );
        assert!(profiles
            .chat_dir("claude", Some(&work.id))
            .join("settings.json")
            .is_file());
    }

    #[tokio::test]
    async fn opening_a_live_session_keeps_its_driver_and_state() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        database
            .create_session(crate::workbench::store::Session {
                id: "session-1".into(),
                provider: "claude".into(),
                external_id: Some("external-1".into()),
                project_id: "project".into(),
                project_path: "/project".into(),
                cwd: "/project".into(),
                model: Some("sonnet".into()),
                permission_mode: "default".into(),
                effort: None,
                collaboration_mode: None,
                profile: None,
                title: Some("Live".into()),
                state: "streaming".into(),
                origin: "app".into(),
                created_at: "2026-08-30T00:00:00Z".into(),
                last_active_at: "2026-08-30T00:00:01Z".into(),
                last_spoke_at: None,
                begun_by: None,
                named_by_owner: false,
                auto_approve: false,
                parent_session_id: None,
                workers: None,
            })
            .await
            .unwrap();
        let registry = WorkbenchRegistry::new(
            database.clone(),
            RegistryPaths {
                home: root.path().into(),
                system: std::collections::BTreeMap::from([("claude", root.path().join("claude")), ("codex", root.path().join("codex"))]),
                profiles: root.path().join("profiles"),
                media: root.path().join("media"),
            },
            Arc::new(FakeFactory {
                calls: Arc::new(AtomicUsize::new(0)),
            }),
        );
        registry
            .execute(&command(
                CommandKind::SessionStart,
                json!({"provider":"claude"}),
            ))
            .await
            .unwrap();

        let opened = registry
            .execute(&command(
                CommandKind::SessionOpen,
                json!({
                    "sessionId":"stale-client-id",
                    "externalId":"external-1",
                    "provider":"claude"
                }),
            ))
            .await
            .unwrap();

        assert_eq!(opened["id"], "session-1");
        assert_eq!(opened["state"], "streaming");
        assert!(registry.has_driver("session-1").await);
        assert_eq!(
            database
                .get_session("session-1".into())
                .await
                .unwrap()
                .unwrap()
                .state,
            "streaming"
        );
        registry.shutdown().await;
    }

    #[tokio::test]
    async fn reading_by_address_reconciles_a_stale_saved_session() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let mut session = crate::workbench::store::Session {
            id: "saved".into(),
            provider: "claude".into(),
            external_id: None,
            project_id: "project".into(),
            project_path: "/project".into(),
            cwd: "/project".into(),
            model: None,
            permission_mode: "default".into(),
            effort: None,
            collaboration_mode: None,
            profile: None,
            title: Some("Saved".into()),
            state: "starting".into(),
            origin: "app".into(),
            created_at: "2026-08-30T00:00:00Z".into(),
            last_active_at: "2026-08-30T00:00:01Z".into(),
            last_spoke_at: None,
            begun_by: None,
            named_by_owner: false,
            auto_approve: false,
            parent_session_id: None,
            workers: None,
        };
        database.create_session(session.clone()).await.unwrap();
        let registry = WorkbenchRegistry::new(
            database.clone(),
            RegistryPaths {
                home: root.path().into(),
                system: std::collections::BTreeMap::from([("claude", root.path().join("claude")), ("codex", root.path().join("codex"))]),
                profiles: root.path().join("profiles"),
                media: root.path().join("media"),
            },
            Arc::new(crate::workbench::provider::NativeProviderFactory::new(
                Profiles::new(
                    root.path().join("profiles"),
                    std::collections::BTreeMap::from([("claude", root.path().join("claude")), ("codex", root.path().join("codex"))]),
                ),
            )),
        );

        registry.looked_at("saved").await;

        session = database.get_session("saved".into()).await.unwrap().unwrap();
        assert_eq!(session.state, "dormant");
        assert!(!registry.has_driver("saved").await);
        assert!(database
            .events_since("saved".into(), 0)
            .await
            .unwrap()
            .iter()
            .any(
                |event| event.kind == crate::workbench::protocol::EventKind::SessionState
                    && event.fields["state"] == "dormant"
            ));
    }

    /// Reading a new local chat by address does not put it to sleep.
    ///
    /// Starting a chat navigates straight to it, so this read happens within a
    /// breath of the chat being made. A local chat waiting to be told its
    /// model has no driver on purpose, and judging it on the driver alone
    /// filed it as "Asleep" — after which the sidebar dropped it, because the
    /// live half of that list keeps only what is awake (bw-u6cl.2).
    #[tokio::test]
    async fn reading_a_new_local_chat_by_address_leaves_it_awake() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        database
            .create_session(crate::workbench::store::Session {
                id: "waiting".into(),
                provider: "local".into(),
                external_id: None,
                project_id: "project".into(),
                project_path: "/project".into(),
                cwd: "/project".into(),
                // No model yet: this is the whole shape under test.
                model: None,
                permission_mode: "on-request".into(),
                effort: None,
                collaboration_mode: None,
                profile: None,
                title: None,
                state: "idle".into(),
                origin: "app".into(),
                created_at: "2026-09-04T00:00:00Z".into(),
                last_active_at: "2026-09-04T00:00:00Z".into(),
                last_spoke_at: None,
                begun_by: None,
                named_by_owner: false,
                auto_approve: false,
                parent_session_id: None,
                workers: None,
            })
            .await
            .unwrap();
        let registry = WorkbenchRegistry::new(
            database.clone(),
            RegistryPaths {
                home: root.path().into(),
                system: std::collections::BTreeMap::from([("claude", root.path().join("claude")), ("codex", root.path().join("codex"))]),
                profiles: root.path().join("profiles"),
                media: root.path().join("media"),
            },
            Arc::new(crate::workbench::provider::NativeProviderFactory::new(
                Profiles::new(
                    root.path().join("profiles"),
                    std::collections::BTreeMap::from([("claude", root.path().join("claude")), ("codex", root.path().join("codex"))]),
                ),
            )),
        );

        registry.looked_at("waiting").await;

        let session = database
            .get_session("waiting".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(session.state, "idle");
        assert!(!registry.has_driver("waiting").await);
        assert!(
            !database
                .events_since("waiting".into(), 0)
                .await
                .unwrap()
                .iter()
                .any(
                    |event| event.kind == crate::workbench::protocol::EventKind::SessionState
                        && event.fields["state"] == "dormant"
                ),
            "reading a chat that is waiting for its model must not file it as asleep"
        );
    }

    /// Choosing a model for a local chat does not draw its turn as finished.
    ///
    /// Picking a model makes such a chat usable, and this said so by publishing
    /// Ready — whatever the chat was doing. Done mid-turn it stopped the clock
    /// and dropped the row out of the working list, with the turn still running
    /// and nothing after it to put either right. The manager: "some chats are
    /// straight up showing as idle even they are are working" (bw-xfb4).
    #[tokio::test]
    async fn native_workbench_registry_repairs_stale_local_activity_before_model_selection() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let chat = |id: &str, state: &str| crate::workbench::store::Session {
            id: id.into(),
            provider: "local".into(),
            external_id: None,
            project_id: "project".into(),
            project_path: "/project".into(),
            cwd: "/project".into(),
            model: Some("qwen3".into()),
            permission_mode: "default".into(),
            effort: None,
            collaboration_mode: None,
            profile: None,
            title: Some("Local".into()),
            state: state.into(),
            origin: "app".into(),
            created_at: "2026-09-05T00:00:00Z".into(),
            last_active_at: "2026-09-05T00:00:00Z".into(),
            last_spoke_at: None,
            begun_by: None,
            named_by_owner: false,
            auto_approve: false,
            parent_session_id: None,
            workers: None,
        };
        database
            .create_session(chat("working", "running_tool"))
            .await
            .unwrap();
        database
            .create_session(chat("resting", "idle"))
            .await
            .unwrap();
        // A model can only be pinned if the chat advertises it, so both are
        // handed the catalogue the pin is checked against.
        for id in ["working", "resting"] {
            let menu: crate::workbench::protocol::Event = serde_json::from_value(json!({
                "type":"session.menu","sessionId":id,"seq":0,"at":"2026-09-05T00:00:01Z",
                "models":[{"value":"qwen3","label":"Qwen 3"}]
            }))
            .unwrap();
            database.append(menu).await.unwrap();
        }
        let registry = WorkbenchRegistry::new(
            database.clone(),
            RegistryPaths {
                home: root.path().into(),
                system: std::collections::BTreeMap::from([("claude", root.path().join("claude")), ("codex", root.path().join("codex"))]),
                profiles: root.path().join("profiles"),
                media: root.path().join("media"),
            },
            Arc::new(FakeFactory {
                calls: Arc::new(AtomicUsize::new(0)),
            }),
        );

        // Another provider initializing must not postpone recovery of this
        // chat's stale Answering/Running state.
        registry.launching.store(1, Ordering::Release);

        let ready_events = |id: &'static str| {
            let database = database.clone();
            async move {
                database
                    .view_events(id.into())
                    .await
                    .unwrap()
                    .iter()
                    .map(|event| serde_json::to_value(event).unwrap())
                    .filter(|event| event["type"] == "session.state")
                    .map(|event| event["state"].as_str().unwrap_or_default().to_string())
                    .collect::<Vec<_>>()
            }
        };

        for id in ["working", "resting"] {
            registry
                .execute(&command(
                    CommandKind::SessionModel,
                    json!({"sessionId":id,"model":"qwen3"}),
                ))
                .await
                .unwrap();
        }
        assert_eq!(
            ready_events("working").await,
            vec!["idle".to_string()],
            "a driverless cached running state must not pretend that a turn exists"
        );
        // And a chat at rest is still told it is ready, which is what this
        // write is for.
        assert_eq!(ready_events("resting").await, vec!["idle"]);
    }

    #[tokio::test]
    async fn a_message_to_a_chat_with_no_model_is_refused_before_it_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        for (id, provider) in [("waiting", "local"), ("on-its-default", "claude")] {
            let session = serde_json::from_value(json!({
                "id":id, "provider":provider, "externalId":Value::Null, "projectId":"project",
                "projectPath":"/project", "cwd":"/project", "model":Value::Null, "permissionMode":"default",
                "effort":Value::Null, "collaborationMode":Value::Null, "profile":Value::Null, "title":"A chat",
                "state":"idle", "origin":"app", "createdAt":"2026-09-05T00:00:00Z", "lastActiveAt":"2026-09-05T00:00:00Z"
            }))
            .unwrap();
            database.create_session(session).await.unwrap();
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let registry = WorkbenchRegistry::new(
            database.clone(),
            RegistryPaths {
                home: root.path().into(),
                system: std::collections::BTreeMap::from([("claude", root.path().join("claude"))]),
                profiles: root.path().join("profiles"),
                media: root.path().join("media"),
            },
            Arc::new(FakeFactory { calls: calls.clone() }),
        );
        let send = |id: &str| command(CommandKind::PromptSend, json!({"sessionId":id, "text":"hello"}));

        // Whether this computer serves a model decides which of the two it is.
        let refused = registry.execute(&send("waiting")).await.unwrap_err();
        assert!(
            refused == "Choose a model before sending." || refused.starts_with("There is no model for this chat to run on"),
            "{refused}"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0, "no agent is started for it");
        assert!(!registry.has_driver("waiting").await);
        let written = database.view_events("waiting".into()).await.unwrap();
        assert!(written.is_empty(), "nothing is written of it: {written:?}");

        // A provider that picks for itself needs no model named.
        assert!(!registry
            .execute(&send("on-its-default"))
            .await
            .is_err_and(|error| error.contains("model")));
    }

    #[tokio::test]
    async fn native_workbench_registry_pins_settings_without_waking_a_saved_chat() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        database
            .create_session(crate::workbench::store::Session {
                id: "saved".into(),
                provider: "claude".into(),
                external_id: Some("external".into()),
                project_id: "project".into(),
                project_path: "/project".into(),
                cwd: "/project".into(),
                model: Some("opus".into()),
                permission_mode: "default".into(),
                effort: Some("high".into()),
                collaboration_mode: None,
                profile: None,
                title: Some("Saved".into()),
                state: "dormant".into(),
                origin: "terminal".into(),
                created_at: "2026-08-30T00:00:00Z".into(),
                last_active_at: "2026-08-30T00:00:00Z".into(),
                last_spoke_at: None,
                begun_by: None,
                named_by_owner: false,
                auto_approve: false,
                parent_session_id: None,
                workers: None,
            })
            .await
            .unwrap();
        let registry = WorkbenchRegistry::new(
            database.clone(),
            RegistryPaths {
                home: root.path().into(),
                system: std::collections::BTreeMap::from([("claude", root.path().join("claude")), ("codex", root.path().join("codex"))]),
                profiles: root.path().join("profiles"),
                media: root.path().join("media"),
            },
            Arc::new(FakeFactory {
                calls: Arc::new(AtomicUsize::new(0)),
            }),
        );

        for (kind, fields) in [
            (
                CommandKind::SessionMode,
                json!({"sessionId":"saved","mode":"plan"}),
            ),
            (
                CommandKind::SessionEffort,
                json!({"sessionId":"saved","effort":"xhigh"}),
            ),
            (
                CommandKind::SessionModel,
                json!({"sessionId":"saved","model":"default"}),
            ),
            // Auto-approve beside plan mode, not instead of it (bw-q8ehk.1).
            (
                CommandKind::SessionAutoApprove,
                json!({"sessionId":"saved","on":true}),
            ),
        ] {
            assert_eq!(
                registry.execute(&command(kind, fields)).await.unwrap(),
                json!({"ok":true})
            );
        }
        assert!(registry
            .execute(&command(
                CommandKind::SessionMode,
                json!({"sessionId":"saved","mode":"atelierAuto"})
            ))
            .await
            .is_err());
        assert!(!registry.has_driver("saved").await);
        let saved = database.get_session("saved".into()).await.unwrap().unwrap();
        assert_eq!(saved.permission_mode, "plan");
        assert!(saved.auto_approve);
        assert_eq!(saved.effort.as_deref(), Some("xhigh"));
        assert_eq!(saved.model, None);
        let view = crate::workbench::projection::fold_all(
            &database.view_events("saved".into()).await.unwrap(),
        );
        assert_eq!(view.view["permissionMode"], "plan");
        assert_eq!(view.view["autoApprove"], true);
        assert_eq!(view.view["effort"], "xhigh");
        assert!(view.view["model"].is_null());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_provider_being_killed_stays_ours_until_it_is_gone() {
        let root = tempfile::tempdir().unwrap();
        let claude = root.path().join("claude");
        std::fs::create_dir_all(claude.join("sessions")).unwrap();
        let proc_root = root.path().join("proc");
        let process = proc_root.join("42");
        std::fs::create_dir_all(&process).unwrap();
        let stat = |state: &str, start: &str| {
            let mut fields = vec!["0"; 18];
            fields.insert(0, state);
            fields.push(start);
            format!("42 (claude) {}", fields.join(" "))
        };
        std::fs::write(process.join("stat"), stat("S", "777")).unwrap();
        std::fs::write(
            process.join("environ"),
            format!("{}={}\0", external::OWNER_ENV, external::owner_token()),
        )
        .unwrap();
        let marker = |start: &str| {
            serde_json::to_vec(&json!({
                "sessionId":"thread", "pid":42, "cwd":"/project", "startedAt":1,
                "procStart":start, "entrypoint":"sdk-ts", "kind":"interactive", "status":"busy"
            }))
            .unwrap()
        };
        std::fs::write(claude.join("sessions/42.json"), marker("777")).unwrap();
        let registry = WorkbenchRegistry::new(
            ChatDb::open(&root.path().join("workbench.db")).unwrap(),
            RegistryPaths {
                home: root.path().into(),
                system: std::collections::BTreeMap::from([("claude", claude.clone()), ("codex", root.path().join("codex"))]),
                profiles: root.path().join("profiles"),
                media: root.path().join("media"),
            },
            Arc::new(FakeFactory {
                calls: Arc::new(AtomicUsize::new(0)),
            }),
        );
        let external_pids = |registry: &WorkbenchRegistry| {
            registry
                .external_sessions(&proc_root, 1_000)
                .into_iter()
                .flat_map(|hold| hold.pids)
                .collect::<Vec<_>>()
        };
        assert_eq!(registry.provider_ownership(&proc_root, 1_000).ours.len(), 1);

        // SIGKILL: the environment has been removed before the pid leaves the table,
        // and the marker, which the provider never got to delete, remains.
        std::fs::write(process.join("environ"), "").unwrap();
        std::fs::write(process.join("stat"), stat("R", "777")).unwrap();
        assert!(external_pids(&registry).is_empty());
        // A zombie process waiting to be reaped has nothing open.
        std::fs::write(process.join("stat"), stat("Z", "777")).unwrap();
        assert!(registry.provider_ownership(&proc_root, 1_000).ours.is_empty());
        assert!(external_pids(&registry).is_empty());

        // Gone, and the pid reused by a stranger's provider: not ours.
        std::fs::write(process.join("stat"), stat("S", "888")).unwrap();
        std::fs::write(claude.join("sessions/42.json"), marker("888")).unwrap();
        assert_eq!(external_pids(&registry), vec![42]);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn dropped_driver_child_is_reaped_and_can_never_be_an_external_owner() {
        use std::io::BufRead as _;
        use std::os::unix::process::CommandExt as _;

        struct OwnedGroup(std::process::Child);
        impl Drop for OwnedGroup {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        let root = tempfile::tempdir().unwrap();
        let claude = root.path().join("claude");
        std::fs::create_dir_all(claude.join("sessions")).unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        database
            .create_session(crate::workbench::store::Session {
                id: "session-1".into(),
                provider: "claude".into(),
                external_id: Some("owned-thread".into()),
                project_id: "project".into(),
                project_path: "/project".into(),
                cwd: "/project".into(),
                model: None,
                permission_mode: "default".into(),
                effort: None,
                collaboration_mode: None,
                profile: None,
                title: Some("Owned orphan".into()),
                state: "dormant".into(),
                origin: "app".into(),
                created_at: "2026-09-13T00:00:00Z".into(),
                last_active_at: "2026-09-13T00:00:00Z".into(),
                last_spoke_at: None,
                begun_by: None,
                named_by_owner: false,
                auto_approve: false,
                parent_session_id: None,
                workers: None,
            })
            .await
            .unwrap();

        // The ACP adapter is the group leader and its provider is a member.
        // The registry process is the adapter's parent, exactly as in production.
        let mut adapter = OwnedGroup(
            std::process::Command::new("sh")
                .args(["-c", "sleep 60 & echo $!; wait"])
                .env(external::OWNER_ENV, external::owner_token())
                .process_group(0)
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut line = String::new();
        std::io::BufReader::new(adapter.0.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let provider_pid: u32 = line.trim().parse().unwrap();
        let token_ready = std::time::Instant::now() + Duration::from_secs(1);
        while !external::owned_by_this_process(provider_pid, Path::new("/proc"))
            && std::time::Instant::now() < token_ready
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(external::owned_by_this_process(
            provider_pid,
            Path::new("/proc")
        ));
        // The in-memory driver is absent, while both adapter and provider
        // processes remain: the exact shape of the reported failure.
        let stat = std::fs::read_to_string(format!("/proc/{provider_pid}/stat")).unwrap();
        let close = stat.rfind(')').unwrap();
        let proc_start = stat[close + 1..].split_whitespace().nth(19).unwrap();
        std::fs::write(
            claude.join("sessions").join(format!("{provider_pid}.json")),
            serde_json::to_vec(&json!({
                "sessionId":"owned-thread", "pid":provider_pid, "cwd":"/project",
                "startedAt":1, "procStart":proc_start, "entrypoint":"sdk-ts",
                "kind":"interactive", "status":"idle"
            }))
            .unwrap(),
        )
        .unwrap();

        let calls = Arc::new(AtomicUsize::new(0));
        let registry = WorkbenchRegistry::new(
            database,
            RegistryPaths {
                home: root.path().into(),
                system: std::collections::BTreeMap::from([("claude", claude), ("codex", root.path().join("codex"))]),
                profiles: root.path().join("profiles"),
                media: root.path().join("media"),
            },
            Arc::new(FakeFactory {
                calls: calls.clone(),
            }),
        );

        let ownership = registry.provider_ownership(Path::new("/proc"), 1_000);
        assert_eq!(ownership.ours.len(), 1);
        assert!(ownership.ours[0].pids.contains(&provider_pid));
        // /proc also contains unrelated live terminal agents. This fixture
        // proves that its owned provider is never classified as external.
        assert!(ownership.external.iter().all(|hold| !hold.pids.contains(&provider_pid)));
        let sent = registry
            .execute(&command(
                CommandKind::PromptSend,
                json!({"sessionId":"session-1", "provider":"claude", "text":"continue"}),
            ))
            .await
            .unwrap();
        assert_eq!(sent, json!({"ok":true,"messageId":"message-1"}));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(!external::pid_alive(provider_pid, Path::new("/proc")));
        registry.shutdown().await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn prompt_takeover_stops_only_the_exact_external_holder_before_launch() {
        struct OwnedChild(std::process::Child);
        impl Drop for OwnedChild {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        let root = tempfile::tempdir().unwrap();
        let claude = root.path().join("claude");
        std::fs::create_dir_all(claude.join("sessions")).unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        database
            .create_session(crate::workbench::store::Session {
                id: "session-1".into(),
                provider: "claude".into(),
                external_id: Some("external-thread".into()),
                project_id: "project".into(),
                project_path: "/project".into(),
                cwd: "/project".into(),
                model: None,
                permission_mode: "default".into(),
                effort: None,
                collaboration_mode: None,
                profile: None,
                title: Some("External".into()),
                state: "dormant".into(),
                origin: "terminal".into(),
                created_at: "2026-08-30T00:00:00Z".into(),
                last_active_at: "2026-08-30T00:00:00Z".into(),
                last_spoke_at: None,
                begun_by: None,
                named_by_owner: false,
                auto_approve: false,
                parent_session_id: None,
                workers: None,
            })
            .await
            .unwrap();

        let mut child = OwnedChild(
            std::process::Command::new("sleep")
                .arg("60")
                .spawn()
                .unwrap(),
        );
        let pid = child.0.id();
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let close = stat.rfind(')').unwrap();
        let proc_start = stat[close + 1..].split_whitespace().nth(19).unwrap();
        std::fs::write(
            claude.join("sessions").join(format!("{pid}.json")),
            serde_json::to_vec(&json!({
                "sessionId":"external-thread", "pid":pid, "cwd":"/project",
                "startedAt":1, "procStart":proc_start, "entrypoint":"cli",
                "kind":"interactive", "status":"idle"
            }))
            .unwrap(),
        )
        .unwrap();

        let calls = Arc::new(AtomicUsize::new(0));
        let registry = WorkbenchRegistry::new(
            database,
            RegistryPaths {
                home: root.path().into(),
                system: std::collections::BTreeMap::from([("claude", claude), ("codex", root.path().join("codex"))]),
                profiles: root.path().join("profiles"),
                media: root.path().join("media"),
            },
            Arc::new(FakeFactory {
                calls: calls.clone(),
            }),
        );
        let refused = registry
            .execute(&command(
                CommandKind::PromptSend,
                json!({"sessionId":"session-1", "provider":"claude", "text":"continue"}),
            ))
            .await
            .unwrap_err();
        assert_eq!(refused, "This chat is open in another app");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(external::pid_alive(pid, Path::new("/proc")));

        registry
            .execute(&command(
                CommandKind::PromptSend,
                json!({
                    "sessionId":"session-1", "provider":"claude",
                    "takeover":true, "text":"continue"
                }),
            ))
            .await
            .unwrap();

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(child.0.try_wait().unwrap().is_some());
        registry.shutdown().await;
    }

    struct DroppedDriver {
        database: ChatDb,
        phase: usize,
    }

    struct RefusesTeardown;

    impl ProviderDriver for RefusesTeardown {
        fn provider(&self) -> &'static str {
            "claude"
        }
        fn command<'a>(&'a mut self, _: &'a Command) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"ok":true})) })
        }
        fn close<'a>(&'a mut self) -> DriverFuture<'a> {
            Box::pin(async { Err("provider process stayed behind".into()) })
        }
    }

    fn provider_event(identity: &str, text: &str) -> Event {
        serde_json::from_value(json!({
            "type":"notice", "sessionId":"session-1", "seq":0,
            "at":"2026-08-30T00:00:00.000Z", "text":text,
            "providerEvent": {"provider":"codex","threadId":"thread-1","eventId":identity,"delivery":"live"}
        })).unwrap()
    }

    impl ProviderDriver for DroppedDriver {
        fn provider(&self) -> &'static str {
            "codex"
        }
        fn command<'a>(&'a mut self, _: &'a Command) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"ok":true})) })
        }
        fn next<'a>(&'a mut self) -> DriverFuture<'a> {
            Box::pin(async move {
                match self.phase {
                    0 => {
                        self.database
                            .append(provider_event("same", "before drop"))
                            .await?;
                        self.phase = 1;
                        Err("stream dropped".into())
                    }
                    _ => {
                        std::future::pending::<()>().await;
                        unreachable!()
                    }
                }
            })
        }
        fn close<'a>(&'a mut self) -> DriverFuture<'a> {
            Box::pin(async { Ok(json!({"ok":true})) })
        }
    }

    #[tokio::test]
    async fn native_workbench_supervisor_retires_a_dropped_provider_stream() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let (send, receive) = mpsc::unbounded_channel();
        let task = tokio::spawn(supervise_driver(
            database.clone(),
            "session-1".into(),
            Box::new(DroppedDriver {
                database: database.clone(),
                phase: 0,
            }),
            receive,
            Default::default(),
        ));
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("a dead provider is released promptly")
            .unwrap();
        let events = database.events_since("session-1".into(), 0).await.unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].fields["text"], "before drop");
        assert_eq!(events[1].kind, crate::workbench::protocol::EventKind::Error);
        assert!(events[1].fields["message"]
            .as_str()
            .unwrap()
            .contains("Provider stream closed: stream dropped; cleanup completed"));
        drop(send);
    }

    #[tokio::test]
    async fn closing_detaches_even_when_provider_teardown_fails() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let (send, receive) = mpsc::unbounded_channel();
        let task = tokio::spawn(supervise_driver(
            database.clone(),
            "session-1".into(),
            Box::new(RefusesTeardown),
            receive,
            Default::default(),
        ));
        let (reply, answer) = oneshot::channel();
        send.send(DriverRequest::Close(
            command(CommandKind::SessionClose, json!({"sessionId":"session-1"})),
            reply,
        ))
        .unwrap();

        assert_eq!(answer.await.unwrap().unwrap(), json!({"ok":true}));
        task.await.unwrap();
        let events = database.events_since("session-1".into(), 0).await.unwrap();
        assert!(events.iter().any(|event| {
            event.kind == crate::workbench::protocol::EventKind::Error
                && event.fields["fatal"] == false
                && event.fields["message"]
                    .as_str()
                    .is_some_and(|message| message.contains("provider process stayed behind"))
        }));
    }
}

/// Watcher notes queued together and sent as one message still say which
/// watchers sent them, so the chat's filter can show or hide each watcher.
#[cfg(test)]
mod merged_watcher_tests {
    use super::*;

    fn note(id: &str, label: &str) -> Value {
        json!({"text": format!("{label}\n\n- x"), "from": {"kind": "watcher", "label": label, "watcher": {"session": "s", "id": id}}})
    }

    #[test]
    fn merged_watcher_notes_keep_the_watchers_that_sent_them() {
        let one = combined(&[note("verification", "Verification guard notes"), note("verification", "Verification guard notes")]);
        assert_eq!(one["from"]["watcher"], json!({"session": "s", "id": "verification"}), "one watcher stays named");
        let two = combined(&[note("verification", "Verification guard notes"), note("drift", "Drift guard notes")]);
        assert_eq!(two["from"]["kind"], "watcher");
        assert_eq!(
            two["from"]["watchers"],
            json!([{"session": "s", "id": "verification"}, {"session": "s", "id": "drift"}]),
        );
        assert_eq!(two["from"]["watcher"], json!({"session": "s", "id": "verification"}), "the first watcher names the message");
    }
}

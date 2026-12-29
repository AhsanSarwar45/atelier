//! The driver of a chat whose agent waits for the user before it starts: for
//! an answer about the repository, or until the system keyring is unlocked.
//! Once the agent has started, every call goes to it.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures::future::{BoxFuture, FutureExt};
use serde_json::{json, Value};
use tokio::sync::{broadcast, Mutex};
use tokio::task::JoinHandle;

use super::{look, Cleared, TrustCheck, Question, DECLINE, TRUST, WITHOUT};
use crate::provider_cli::capabilities::{Keyring, LoginState, LoginUse};
use crate::provider_cli::CliAdapter;
use crate::workbench::acp::client::{record_failure, AcpDriver};
use crate::workbench::actor::{ChatDb, SessionUpdate};
use crate::workbench::profiles;
use crate::workbench::protocol::{Command, CommandKind, Event, EventKind};
use crate::workbench::provider::{append_notice, append_state, now};
use crate::workbench::registry::{is_from_the_user, note_queued, DriverFuture, ProviderDriver, WorkbenchRegistry};
use crate::workbench::status::{self, Reconciler, RuntimeFacts, NEEDS_INPUT};

/// What a chat's status says while it waits for the password.
const KEYRING: &str = "Unlock the system keyring";
const LOCKED: &str = "The agent has not started: the system keyring is locked.";
const UNANSWERED: &str = "The agent has not started: this chat waits for your answer about its repository.";

pub struct Asking {
    chat: Chat,
    stage: Stage,
}

enum Stage {
    Asked { question: Question, ask_id: String },
    /// Until the user has unlocked the keyring. Dropped, they are no longer
    /// asked for its password.
    Unlocking { cleared: Cleared, unlocked: BoxFuture<'static, Result<Asks, String>> },
    /// What the chat does next, for example starting its agent.
    Moving(JoinHandle<Stage>),
    Started(AcpDriver),
    Ended,
}

#[derive(Clone)]
struct Chat {
    database: ChatDb,
    session_id: String,
    cli: &'static dyn CliAdapter,
    /// Said once the agent has started.
    notice: Option<&'static str>,
    /// Held while the status is written, so that an older one never replaces
    /// what came after it.
    standing: Arc<Mutex<Standing>>,
}

/// Where the chat's status comes from.
enum Standing {
    /// The chat waits for the user to do this.
    Waits(&'static str),
    /// It was written with what happened.
    Written,
    Agent(Reconciler),
}

/// Whether the user is asked for the password of the keyring at once. If not,
/// they may be away, and are asked when they send something to the chat.
type Asks = bool;

/// Wait until the login in the keyring can be read, however long that takes.
/// The user is asked for the password only once they send something to the chat.
/// Says whether they did.
async fn unlocked_when_wanted(keyring: &dyn Keyring, mut updates: broadcast::Receiver<SessionUpdate>) -> Result<Asks, String> {
    const AGAIN: Duration = Duration::from_secs(5);
    let mut wanted = Box::pin(async move {
        loop {
            match updates.recv().await {
                Ok(SessionUpdate::Event(event)) if is_sent_by_the_user(&event) => return,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => std::future::pending().await,
            }
        }
    });
    while keyring.login(LoginUse::Read).await != LoginState::Ready {
        if tokio::time::timeout(AGAIN, &mut wanted).await.is_ok() {
            return keyring.unlock().await.map(|()| true);
        }
    }
    Ok(wanted.now_or_never().is_some())
}

/// Whether the user wrote a message, or sent one that was in the queue.
fn is_sent_by_the_user(event: &Event) -> bool {
    let field = |name| event.fields.get(name).unwrap_or(&Value::Null);
    event.kind == EventKind::PromptQueued && (field("first") == true || is_from_the_user(&field("message")["from"]))
}

impl Asking {
    /// Put the question to a chat that is already stored.
    pub async fn ask(database: ChatDb, session_id: String, question: Question, notice: Option<&'static str>) -> Result<Self, String> {
        let chat = Chat::new(database, session_id, question.cli, notice);
        let stage = chat.asked(question).await?;
        Ok(Self { chat, stage })
    }

    /// Have a chat that is already stored wait for the keyring. It `asks` the
    /// user for the password at once, or only when they want the chat to go on.
    pub async fn unlock(
        database: ChatDb,
        session_id: String,
        cleared: Cleared,
        keyring: &'static dyn Keyring,
        asks: Asks,
        notice: Option<&'static str>,
    ) -> Result<Self, String> {
        let chat = Chat::new(database, session_id, cleared.cli(), notice);
        let stage = chat.unlocking(cleared, keyring, asks).await?;
        Ok(Self { chat, stage })
    }

    /// Wait until the chat has done what it is doing. A call that is dropped
    /// meanwhile loses nothing.
    async fn settled(&mut self) -> &mut Stage {
        if let Stage::Moving(next) = &mut self.stage {
            self.stage = next.await.unwrap_or(Stage::Ended);
        }
        &mut self.stage
    }

    async fn answer(&mut self, command: &Command) -> Result<Value, String> {
        let asked = command.at("askId").as_str().unwrap_or_default();
        let Stage::Asked { question, ask_id } = &self.stage else {
            return Err(format!("request {asked} is no longer pending"));
        };
        if asked != ask_id {
            return Err(format!("request {asked} is no longer pending"));
        }
        let chosen = command.at("optionId").as_str().unwrap_or_default();
        match chosen {
            TRUST => {
                question.trust(&self.chat.database).await?;
                self.chat.starts(ask_id, chosen).await?;
                let (chat, folder) = (self.chat.clone(), question.folder.clone());
                self.stage = Stage::Moving(tokio::spawn(async move { chat.start_in(&folder, true).await }));
                Ok(json!({"ok":true}))
            }
            WITHOUT => {
                let cleared = question.without().ok_or_else(|| format!("unknown answer {chosen}"))?;
                self.chat.starts(ask_id, chosen).await?;
                self.stage = Stage::Moving(tokio::spawn(self.chat.clone().start(cleared, true)));
                Ok(json!({"ok":true}))
            }
            DECLINE => {
                self.chat.resolved(ask_id, chosen).await?;
                let name = self.chat.cli.about().name;
                append_notice(&self.chat.database, &self.chat.session_id, &format!("{name} was not started. To be asked again, send a message.")).await?;
                self.end("stopped", "Stopped").await?;
                Ok(json!({"ok":true,"detached":true}))
            }
            _ => Err(format!("unknown answer {chosen}")),
        }
    }

    async fn end(&mut self, state: &str, label: &str) -> Result<(), String> {
        *self.chat.standing.lock().await = Standing::Written;
        self.stage = Stage::Ended;
        self.chat.keep_the_messages().await?;
        append_state(&self.chat.database, &self.chat.session_id, state, label).await
    }

    async fn run(&mut self, command: &Command) -> Result<Value, String> {
        match (self.settled().await, command.kind) {
            (Stage::Started(agent), _) => agent.command(command).await,
            (Stage::Asked { .. }, CommandKind::AskAnswer) => self.answer(command).await,
            // No turn runs, and the chat goes on waiting.
            (Stage::Asked { .. } | Stage::Unlocking { .. }, CommandKind::SessionInterrupt) => Ok(json!({"ok":true})),
            (Stage::Asked { .. } | Stage::Unlocking { .. }, CommandKind::QuestionAnswer) => Ok(json!({"ok":false,"pending":false})),
            (
                Stage::Asked { .. } | Stage::Unlocking { .. },
                CommandKind::SessionMode
                | CommandKind::SessionAutoApprove
                | CommandKind::SessionModel
                | CommandKind::SessionEffort
                | CommandKind::SessionCollaborationMode
                | CommandKind::SessionConfigOption,
            ) => WorkbenchRegistry::pin_saved_session(&self.chat.database, command).await,
            (_, CommandKind::SessionStop) => {
                self.end("stopped", "Stopped").await?;
                Ok(json!({"ok":true,"detached":true}))
            }
            (_, CommandKind::SessionClose) => {
                self.end("dormant", "Asleep").await?;
                Ok(json!({"ok":true}))
            }
            (Stage::Ended, _) => Ok(json!({"detached":true, "unread":true})),
            // The message waits in the chat's queue with it.
            (Stage::Unlocking { .. }, CommandKind::PromptSend) => Ok(json!({"waits":LOCKED})),
            (_, CommandKind::PromptSend) => Ok(json!({"waits":UNANSWERED})),
            (Stage::Unlocking { .. }, _) => Err(LOCKED.into()),
            _ => Err(UNANSWERED.into()),
        }
    }

    async fn coming(&mut self) -> Result<Value, String> {
        match self.settled().await {
            Stage::Started(agent) => return agent.next().await,
            Stage::Ended => return Ok(json!({"detached":true})),
            Stage::Moving(_) => return Ok(Value::Null),
            Stage::Asked { question, .. } => {
                let _ = question.trusted.changed().await;
            }
            Stage::Unlocking { unlocked, .. } => {
                let unlocked = unlocked.await;
                if let Stage::Unlocking { cleared, .. } = std::mem::replace(&mut self.stage, Stage::Ended) {
                    self.stage = Stage::Moving(tokio::spawn(self.chat.clone().unlocked(cleared, unlocked)));
                }
                return Ok(Value::Null);
            }
        }
        // Another chat's answer may have been about this repository too.
        if let Stage::Asked { question, ask_id } = std::mem::replace(&mut self.stage, Stage::Ended) {
            let chat = self.chat.clone();
            self.stage = Stage::Moving(tokio::spawn(async move {
                match look(&chat.database, chat.cli, &question.folder).await {
                    Ok(TrustCheck::Cleared(cleared)) => match chat.starts(&ask_id, TRUST).await {
                        Ok(()) => chat.start(cleared, true).await,
                        Err(error) => chat.failed(&error).await,
                    },
                    _ => Stage::Asked { question, ask_id },
                }
            }));
        }
        Ok(Value::Null)
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        if let Stage::Moving(next) = &self.stage {
            next.abort();
        }
    }
}

impl Chat {
    fn new(database: ChatDb, session_id: String, cli: &'static dyn CliAdapter, notice: Option<&'static str>) -> Self {
        Self { database, session_id, cli, notice, standing: Arc::new(Mutex::new(Standing::Written)) }
    }

    async fn record(&self, events: Vec<Value>) -> Result<(), String> {
        let events = events.into_iter().map(serde_json::from_value).collect::<Result<Vec<Event>, _>>().map_err(|error| error.to_string())?;
        self.database.append_many(events).await.map(drop)
    }

    async fn asked(&self, question: Question) -> Result<Stage, String> {
        let ask_id = uuid::Uuid::new_v4().to_string();
        let mut standing = self.standing.lock().await;
        self.record(vec![
            question.event(&self.session_id, &ask_id),
            json!({"type":"session.state", "sessionId":self.session_id, "seq":0, "at":now(), "state":"waiting_permission", "label":NEEDS_INPUT}),
        ])
        .await?;
        *standing = Standing::Waits(NEEDS_INPUT);
        Ok(Stage::Asked { question, ask_id })
    }

    async fn unlocking(&self, cleared: Cleared, keyring: &'static dyn Keyring, asks: Asks) -> Result<Stage, String> {
        let updates = self.database.subscribe_session(&self.session_id);
        let mut standing = self.standing.lock().await;
        append_state(&self.database, &self.session_id, "waiting_permission", KEYRING).await?;
        *standing = Standing::Waits(KEYRING);
        if !asks {
            append_notice(&self.database, &self.session_id, "To unlock the system keyring, send a message.").await?;
        }
        let unlocked: BoxFuture<'static, _> = match asks {
            true => Box::pin(async move { keyring.unlock().await.map(|()| true) }),
            false => Box::pin(unlocked_when_wanted(keyring, updates)),
        };
        Ok(Stage::Unlocking { cleared, unlocked })
    }

    async fn unlocked(self, cleared: Cleared, unlocked: Result<Asks, String>) -> Stage {
        *self.standing.lock().await = Standing::Written;
        let starting = async {
            let asks = unlocked?;
            append_state(&self.database, &self.session_id, "starting", "Starting").await.map(|()| asks)
        };
        match (starting.await, cleared.folder()) {
            (Err(error), _) => self.failed(&error).await,
            // Commands may have been added to the repository during the wait.
            (Ok(asks), Some(folder)) if cleared.leave_out().is_empty() => self.start_in(folder, asks).await,
            (Ok(asks), _) => self.start(cleared, asks).await,
        }
    }

    async fn resolved(&self, ask_id: &str, chosen: &str) -> Result<(), String> {
        self.record(vec![json!({"type":"ask.resolved", "sessionId":self.session_id, "seq":0, "at":now(), "askId":ask_id, "chosen":chosen})]).await
    }

    /// The question is answered, and the agent starts.
    async fn starts(&self, ask_id: &str, chosen: &str) -> Result<(), String> {
        *self.standing.lock().await = Standing::Written;
        self.resolved(ask_id, chosen).await?;
        append_state(&self.database, &self.session_id, "starting", "Starting").await
    }

    /// Start the agent in this folder, or ask about what its repository has
    /// that the user has not trusted.
    async fn start_in(self, folder: &Path, asks: Asks) -> Stage {
        let asked = match look(&self.database, self.cli, folder).await {
            Ok(TrustCheck::Cleared(cleared)) => return self.start(cleared, asks).await,
            Ok(TrustCheck::Ask(question)) => self.asked(question).await,
            Err(error) => Err(error),
        };
        match asked {
            Ok(asked) => asked,
            Err(error) => self.failed(&error).await,
        }
    }

    async fn start(self, cleared: Cleared, asks: Asks) -> Stage {
        // Read now: its settings may have been changed while it waited.
        let mut session = match self.database.get_session(self.session_id.clone()).await {
            Ok(Some(session)) => session,
            Ok(None) => return Stage::Ended,
            Err(error) => return self.failed(&error).await,
        };
        if let Some(keyring) = profiles::awaited_keyring(&session, asks).await {
            return match self.unlocking(cleared, keyring, asks).await {
                Ok(unlocking) => unlocking,
                Err(error) => self.failed(&error).await,
            };
        }
        session.state = "starting".into();
        let agent = match AcpDriver::connect(self.database.clone(), session, false, &cleared).await {
            Ok(agent) => agent,
            Err(error) => return self.failed(&error).await,
        };
        if let Some(reconcile) = agent.reconciler() {
            *self.standing.lock().await = Standing::Agent(reconcile);
        }
        if let Some(notice) = self.notice {
            let _ = append_notice(&self.database, &self.session_id, notice).await;
        }
        Stage::Started(agent)
    }

    /// The agent did not start. Most failures are in the chat already.
    async fn failed(&self, error: &str) -> Stage {
        let _ = self.keep_the_messages().await;
        if let Ok(Some(session)) = self.database.get_session(self.session_id.clone()).await {
            if matches!(session.state.as_str(), "starting" | "waiting_permission") {
                record_failure(&self.database, &session, error, None).await;
            }
        }
        Stage::Ended
    }

    /// What the user sent while the chat waited is drawn as sent, and no agent
    /// has read it. It goes back to the queue.
    async fn keep_the_messages(&self) -> Result<(), String> {
        for queued in self.database.unpush_queued(self.session_id.clone()).await? {
            note_queued(&self.database, &self.session_id, &queued, false).await?;
        }
        Ok(())
    }

    async fn reconcile(&self) -> Result<Value, String> {
        let standing = self.standing.lock().await;
        let agents = match &*standing {
            Standing::Written => return Ok(Value::Null),
            Standing::Waits(label) => {
                let activity = Some(json!({"state":"waiting_permission", "label":label}));
                let waits = RuntimeFacts { connected: true, turn_open: false, pending_answer: true, activity, outcome: Value::Null, prompted_at: None };
                return status::reconcile(&self.database, &self.session_id, Some(&waits)).await;
            }
            Standing::Agent(reconcile) => reconcile.clone(),
        };
        drop(standing);
        agents().await
    }
}

impl ProviderDriver for Asking {
    fn prepare_reload(&self) {
        if let Stage::Started(agent) = &self.stage {
            agent.prepare_reload();
        }
    }

    fn has_agent(&self) -> bool {
        !matches!(self.stage, Stage::Asked { .. } | Stage::Unlocking { .. } | Stage::Ended)
    }

    fn reconciler(&self) -> Option<Reconciler> {
        let chat = self.chat.clone();
        Some(Arc::new(move || {
            let chat = chat.clone();
            Box::pin(async move { chat.reconcile().await })
        }))
    }

    fn provider(&self) -> &'static str {
        self.chat.cli.about().id
    }

    fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
        Box::pin(self.run(command))
    }

    fn next<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(self.coming())
    }

    fn window_now<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async move {
            match self.settled().await {
                Stage::Started(agent) => agent.window_now().await,
                _ => Err("The agent has not started.".into()),
            }
        })
    }

    fn close<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async move {
            match self.settled().await {
                Stage::Started(agent) => agent.close().await,
                _ => Ok(json!({"ok":true})),
            }
        })
    }

    fn retire<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async move {
            match self.settled().await {
                Stage::Started(agent) => agent.retire().await,
                _ => Ok(json!({"ok":true})),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    /// It can be read from the `ready_after`th time on that it is looked at.
    #[derive(Default)]
    struct Pretend {
        ready_after: usize,
        looked: AtomicUsize,
        asked: AtomicUsize,
    }

    impl Keyring for Pretend {
        fn login(&self, _: LoginUse) -> BoxFuture<'_, LoginState> {
            let looked = self.looked.fetch_add(1, SeqCst) + 1;
            let state = if looked >= self.ready_after { LoginState::Ready } else { LoginState::Gone };
            Box::pin(async move { state })
        }

        fn unlock(&self) -> BoxFuture<'_, Result<(), String>> {
            self.asked.fetch_add(1, SeqCst);
            Box::pin(async { Ok(()) })
        }
    }

    fn sent(from: Value) -> SessionUpdate {
        let event = json!({"type":"prompt.queued", "sessionId":"one", "seq":1, "at":now(), "first":false, "message":{"id":"m", "text":"hello", "from":from}});
        SessionUpdate::Event(serde_json::from_value(event).unwrap())
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_for_the_keyring_ends_without_asking_once_the_login_can_be_read() {
        let (updates, seen) = broadcast::channel(4);
        let keyring = Pretend { ready_after: 100, ..Pretend::default() };
        updates.send(sent(json!({"kind":"chat", "label":"Another chat"}))).unwrap();
        assert_eq!(unlocked_when_wanted(&keyring, seen).await, Ok(false));
        assert_eq!((keyring.looked.load(SeqCst), keyring.asked.load(SeqCst)), (100, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn the_users_own_message_ends_the_wait_and_asks() {
        let (updates, seen) = broadcast::channel(4);
        let keyring = Pretend { ready_after: usize::MAX, ..Pretend::default() };
        updates.send(sent(Value::Null)).unwrap();
        assert_eq!(unlocked_when_wanted(&keyring, seen).await, Ok(true));
        assert_eq!(keyring.asked.load(SeqCst), 1);
        // Nothing has to be unlocked, but the user is there if it is locked again.
        let keyring = Pretend::default();
        let seen = updates.subscribe();
        updates.send(sent(Value::Null)).unwrap();
        assert_eq!(unlocked_when_wanted(&keyring, seen).await, Ok(true));
        assert_eq!(keyring.asked.load(SeqCst), 0);
    }
}

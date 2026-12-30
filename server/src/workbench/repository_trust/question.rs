//! The driver of a chat whose agent cannot start yet: the chat asks about its
//! repository first, or the agent's program is still to be downloaded. Once
//! the agent has started, every call goes to it.

use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use super::{look, Cleared, TrustCheck, Question, DECLINE, TRUST, WITHOUT};
use crate::provider_cli::managed::Managed;
use crate::provider_cli::{self, CliAdapter};
use crate::workbench::acp::client::{record_failure, AcpDriver};
use crate::workbench::actor::ChatDb;
use crate::workbench::protocol::{Command, CommandKind, Event};
use crate::workbench::provider::{append_notice, append_state, now};
use crate::workbench::registry::{note_queued, DriverFuture, ProviderDriver, WorkbenchRegistry};
use crate::workbench::status::{self, Reconciler, RuntimeFacts};

const UNANSWERED: &str = "The agent has not started: this chat waits for your answer about its repository.";
const DOWNLOADING: &str = "The agent has not started: its program is still being downloaded.";

/// How often a chat says how far the download is.
const TELLS_EVERY: Duration = Duration::from_secs(2);

pub struct Unstarted {
    chat: Chat,
    stage: Stage,
}

enum Stage {
    Asked { question: Question, ask_id: String },
    Fetching(Fetching),
    /// What the chat does next, for example starting its agent.
    Moving(JoinHandle<Stage>),
    Started(AcpDriver),
    Ended,
}

/// The agent's program is downloaded, and the agent starts after that.
struct Fetching {
    program: &'static Managed,
    fetched: BoxFuture<'static, Result<(), String>>,
    tells: tokio::time::Interval,
    /// How far the chat says it is.
    told: String,
    cleared: Cleared,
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
    Question,
    /// It was written with what happened.
    Written,
    Agent(Reconciler),
}

impl Unstarted {
    /// Begin with a chat that is already stored.
    pub async fn begin(database: ChatDb, session_id: String, cli: &'static dyn CliAdapter, trust: TrustCheck, notice: Option<&'static str>) -> Result<Self, String> {
        let chat = Chat { database, session_id, cli, notice, standing: Arc::new(Mutex::new(Standing::Written)) };
        let stage = match trust {
            TrustCheck::Ask(question) => chat.asked(question).await?,
            TrustCheck::Cleared(cleared) => chat.clone().begin(cleared).await,
        };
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
                self.stage = Stage::Moving(tokio::spawn(async move {
                    match look(&chat.database, chat.cli, &folder).await {
                        Ok(TrustCheck::Cleared(cleared)) => chat.begin(cleared).await,
                        // Something was added since the question was asked.
                        Ok(TrustCheck::Ask(question)) => match chat.asked(question).await {
                            Ok(asked) => asked,
                            Err(error) => chat.failed(&error).await,
                        },
                        Err(error) => chat.failed(&error).await,
                    }
                }));
                Ok(json!({"ok":true}))
            }
            WITHOUT => {
                let cleared = question.without().ok_or_else(|| format!("unknown answer {chosen}"))?;
                self.chat.starts(ask_id, chosen).await?;
                self.stage = Stage::Moving(tokio::spawn(self.chat.clone().begin(cleared)));
                Ok(json!({"ok":true}))
            }
            DECLINE => {
                self.chat.resolved(ask_id, chosen).await?;
                let name = self.chat.cli.about().cli_name;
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
        append_state(&self.chat.database, &self.chat.session_id, state, label, None).await
    }

    async fn run(&mut self, command: &Command) -> Result<Value, String> {
        match (self.settled().await, command.kind) {
            (Stage::Started(agent), _) => agent.command(command).await,
            (Stage::Asked { .. } | Stage::Fetching(_), CommandKind::AskAnswer) => self.answer(command).await,
            // No turn runs, and the chat goes on waiting.
            (Stage::Asked { .. } | Stage::Fetching(_), CommandKind::SessionInterrupt) => Ok(json!({"ok":true})),
            (Stage::Asked { .. } | Stage::Fetching(_), CommandKind::QuestionAnswer) => Ok(json!({"ok":false,"pending":false})),
            (
                Stage::Asked { .. } | Stage::Fetching(_),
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
            (Stage::Fetching(_), CommandKind::PromptSend) => Ok(json!({"waits":DOWNLOADING})),
            (_, CommandKind::PromptSend) => Ok(json!({"waits":UNANSWERED})),
            (Stage::Fetching(_), _) => Err(DOWNLOADING.into()),
            _ => Err(UNANSWERED.into()),
        }
    }

    async fn coming(&mut self) -> Result<Value, String> {
        match self.settled().await {
            Stage::Started(agent) => return agent.next().await,
            Stage::Ended => return Ok(json!({"detached":true})),
            Stage::Moving(_) => return Ok(Value::Null),
            Stage::Fetching(download) => {
                let fetched = tokio::select! {
                    fetched = &mut download.fetched => Some(fetched),
                    _ = download.tells.tick() => None,
                };
                match fetched {
                    Some(fetched) => self.fetched(fetched),
                    None => self.tell().await?,
                }
                return Ok(Value::Null);
            }
            Stage::Asked { question, .. } => {
                let _ = question.trusted.changed().await;
            }
        }
        // Another chat's answer may have been about this repository too.
        if let Stage::Asked { question, ask_id } = std::mem::replace(&mut self.stage, Stage::Ended) {
            let chat = self.chat.clone();
            self.stage = Stage::Moving(tokio::spawn(async move {
                match look(&chat.database, chat.cli, &question.folder).await {
                    Ok(TrustCheck::Cleared(cleared)) => match chat.starts(&ask_id, TRUST).await {
                        Ok(()) => chat.begin(cleared).await,
                        Err(error) => chat.failed(&error).await,
                    },
                    _ => Stage::Asked { question, ask_id },
                }
            }));
        }
        Ok(Value::Null)
    }

    /// Say how far the download is, where that has changed.
    async fn tell(&mut self) -> Result<(), String> {
        let Stage::Fetching(download) = &mut self.stage else { return Ok(()) };
        let (what, so_far) = download.program.progress();
        if so_far != download.told {
            append_state(&self.chat.database, &self.chat.session_id, "starting", &what, Some(&so_far)).await?;
            download.told = so_far;
        }
        Ok(())
    }

    /// The download has ended.
    fn fetched(&mut self, fetched: Result<(), String>) {
        let chat = self.chat.clone();
        if let Stage::Fetching(Fetching { cleared, .. }) = std::mem::replace(&mut self.stage, Stage::Ended) {
            self.stage = Stage::Moving(tokio::spawn(async move {
                if let Err(why) = fetched {
                    return chat.failed(&why).await;
                }
                let _ = append_state(&chat.database, &chat.session_id, "starting", "Starting", None).await;
                chat.start(cleared).await
            }));
        }
    }
}

impl Drop for Unstarted {
    fn drop(&mut self) {
        if let Stage::Moving(next) = &self.stage {
            next.abort();
        }
    }
}

impl Chat {
    async fn record(&self, events: Vec<Value>) -> Result<(), String> {
        let events = events.into_iter().map(serde_json::from_value).collect::<Result<Vec<Event>, _>>().map_err(|error| error.to_string())?;
        self.database.append_many(events).await.map(drop)
    }

    async fn asked(&self, question: Question) -> Result<Stage, String> {
        let ask_id = uuid::Uuid::new_v4().to_string();
        let mut standing = self.standing.lock().await;
        self.record(vec![
            question.event(&self.session_id, &ask_id),
            json!({"type":"session.state", "sessionId":self.session_id, "seq":0, "at":now(), "state":"waiting_permission", "label":"Needs input"}),
        ])
        .await?;
        *standing = Standing::Question;
        Ok(Stage::Asked { question, ask_id })
    }

    async fn resolved(&self, ask_id: &str, chosen: &str) -> Result<(), String> {
        self.record(vec![json!({"type":"ask.resolved", "sessionId":self.session_id, "seq":0, "at":now(), "askId":ask_id, "chosen":chosen})]).await
    }

    /// The question is answered, and the agent starts.
    async fn starts(&self, ask_id: &str, chosen: &str) -> Result<(), String> {
        *self.standing.lock().await = Standing::Written;
        self.resolved(ask_id, chosen).await?;
        append_state(&self.database, &self.session_id, "starting", "Starting", None).await
    }

    /// Start the agent, once its program is here.
    async fn begin(self, cleared: Cleared) -> Stage {
        let Some(program) = provider_cli::to_fetch(self.cli) else {
            return self.start(cleared).await;
        };
        let (what, told) = program.progress();
        if let Err(error) = append_state(&self.database, &self.session_id, "starting", &what, Some(&told)).await {
            return self.failed(&error).await;
        }
        let tells = tokio::time::interval(TELLS_EVERY);
        Stage::Fetching(Fetching { program, fetched: Box::pin(program.fetch()), tells, told, cleared })
    }

    async fn start(self, cleared: Cleared) -> Stage {
        // Read now: its settings may have been changed while it waited.
        let mut session = match self.database.get_session(self.session_id.clone()).await {
            Ok(Some(session)) => session,
            Ok(None) => return Stage::Ended,
            Err(error) => return self.failed(&error).await,
        };
        session.state = "starting".into();
        let agent = match AcpDriver::connect(self.database.clone(), session, false, &cleared).await {
            Ok(agent) => agent,
            Err(refusal) => return self.failed(&refusal.message).await,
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
            Standing::Question => {
                let waits = RuntimeFacts { connected: true, turn_open: false, pending_answer: true, activity: None, outcome: Value::Null, prompted_at: None };
                return status::reconcile(&self.database, &self.session_id, Some(&waits)).await;
            }
            Standing::Agent(reconcile) => reconcile.clone(),
        };
        drop(standing);
        agents().await
    }
}

impl ProviderDriver for Unstarted {
    fn prepare_reload(&self) {
        if let Stage::Started(agent) = &self.stage {
            agent.prepare_reload();
        }
    }

    fn has_agent(&self) -> bool {
        !matches!(self.stage, Stage::Asked { .. } | Stage::Fetching(_) | Stage::Ended)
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

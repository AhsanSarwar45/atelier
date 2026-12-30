//! A chat has one place, and one agent at a time holds it: from before the
//! agent starts until its process has ended and its record is handed back.
//!
//! The place is a lock with a first come, first served queue. One task owns
//! each agent ([`WorkbenchRegistry::own`]), holds the place for it and is the
//! only thing that starts, runs and ends it. The agent is in the table from
//! the moment it is asked for, so everyone who comes while it starts finds
//! that agent, and their commands wait in its channel in the order they came.
//! What changes a chat from outside its agent takes the place first
//! ([`WorkbenchRegistry::vacate`]).
use super::questions::one_at_a_time;
use super::*;
use futures::future::BoxFuture;
use std::task::Poll;
use tokio::sync::{watch, OwnedMutexGuard};

/// Held by whoever has the chat's place.
pub(super) type Place = OwnedMutexGuard<()>;

/// How far an agent has come. Everything that waits for it reads this.
#[derive(Clone)]
pub(super) enum Stage {
    Starting,
    /// With what its launch answered.
    Started(Value),
    Over(Over),
}

/// Why an agent is gone, for those whose command it never answered.
#[derive(Clone)]
pub(super) enum Over {
    /// The user stopped or closed the chat.
    Stopped,
    /// Atelier let it go, and the next message starts another.
    Retired,
    /// It could not start.
    Failed(String),
    /// The chat was opened, and there is no agent to start yet.
    NoAgent(Value),
}

/// Why a command to a chat's agent was not done.
pub(super) enum Unanswered {
    /// The chat has no agent, or its agent ended before it read the command.
    /// Another agent can take it.
    Unread(String),
    /// Its agent never got it, and no other agent is to be started for it.
    Gone(String),
    /// Its agent waits for the user before it starts.
    Waits(String),
    Refused(String),
}

impl Unanswered {
    pub(super) fn why(self) -> String {
        match self {
            Self::Unread(why) | Self::Gone(why) | Self::Waits(why) | Self::Refused(why) => why,
        }
    }
}

impl From<String> for Unanswered {
    fn from(why: String) -> Self {
        Self::Refused(why)
    }
}

/// An agent as the table has it, from the moment it is asked for.
#[derive(Clone)]
pub(super) struct Driver {
    pub(super) requests: mpsc::UnboundedSender<DriverRequest>,
    /// `None` while the agent starts or is being replaced: nothing outside
    /// can tell the chat's status then.
    pub(super) reconcile: Option<crate::workbench::status::Reconciler>,
    pub(super) reload: ReloadState,
    pub(super) provider: &'static str,
    /// The provider CLI build the agent was started on.
    pub(super) build: Option<String>,
    stage: watch::Sender<Stage>,
}

impl std::ops::Deref for Driver {
    type Target = mpsc::UnboundedSender<DriverRequest>;
    fn deref(&self) -> &Self::Target {
        &self.requests
    }
}

impl Driver {
    pub(super) fn starting() -> (Self, mpsc::UnboundedReceiver<DriverRequest>) {
        let (requests, receiver) = mpsc::unbounded_channel();
        let stage = watch::Sender::new(Stage::Starting);
        (Self { requests, reconcile: None, reload: ReloadState::Ready, provider: "", build: None, stage }, receiver)
    }

    pub(super) fn is_starting(&self) -> bool {
        matches!(*self.stage.borrow(), Stage::Starting)
    }

    fn is_retired(&self) -> bool {
        matches!(*self.stage.borrow(), Stage::Over(Over::Retired))
    }

    /// The agent runs, unless it was ended meanwhile.
    pub(super) fn started(&self, reply: Value) {
        self.stage.send_if_modified(|stage| {
            let starting = matches!(stage, Stage::Starting);
            if starting {
                *stage = Stage::Started(reply);
            }
            starting
        });
    }

    /// End the agent, or say why it ended. The first reason stands.
    fn over(&self, why: Over) {
        self.stage.send_if_modified(|stage| {
            let ends = !matches!(stage, Stage::Over(_));
            if ends {
                *stage = Stage::Over(why);
            }
            ends
        });
    }

    /// Wait until somebody ends the agent.
    pub(super) async fn ended(&self) {
        let _ = self.stage.subscribe().wait_for(|stage| matches!(stage, Stage::Over(_))).await.map(drop);
    }

    /// Wait until the agent has started. Answers what its launch answered, or
    /// why there is none: `None` when another is to be started instead.
    async fn launched(&self) -> Result<Value, Option<String>> {
        let mut stage = self.stage.subscribe();
        tokio::select! {
            biased;
            _ = stage.wait_for(|stage| !matches!(stage, Stage::Starting)) => {}
            () = self.requests.closed() => {}
        }
        let stage = self.stage.borrow();
        match &*stage {
            Stage::Started(reply) | Stage::Over(Over::NoAgent(reply)) => Ok(reply.clone()),
            Stage::Over(Over::Retired) => Err(None),
            Stage::Over(Over::Stopped) => Err(Some("The chat was stopped before its agent started.".into())),
            Stage::Over(Over::Failed(why)) => Err(Some(why.clone())),
            Stage::Starting => Err(Some("The agent stopped while it started.".into())),
        }
    }

    /// Give the agent a command, which it reads once it has started.
    pub(super) async fn give(&self, command: &Command) -> Result<Value, Unanswered> {
        let (reply, answer) = oneshot::channel();
        let _ = self.send(DriverRequest::Command(command.clone(), reply));
        match answer.await {
            Ok(Ok(said)) => match said["waits"].as_str() {
                Some(why) => Err(Unanswered::Waits(why.to_string())),
                None => Ok(said),
            },
            Ok(Err(why)) => Err(Unanswered::Refused(why)),
            // The command was dropped with the agent, which says why it went.
            Err(_) => Err(match &*self.stage.borrow() {
                Stage::Over(Over::Stopped) => Unanswered::Gone("The chat was stopped before its agent got this.".into()),
                Stage::Over(Over::Failed(why)) => Unanswered::Gone(why.clone()),
                Stage::Over(Over::NoAgent(_)) => Unanswered::Gone("This chat has no agent.".into()),
                _ => Unanswered::Unread("The agent stopped before it got this.".into()),
            }),
        }
    }
}

/// How the agent is asked to go before it is ended.
pub(super) enum Ask<'a> {
    Close(&'a Command),
    Retire,
}

/// A chat with no agent, for as long as this is kept.
pub(super) struct Vacated {
    /// Whether an agent that had started was attached.
    pub(super) attached: bool,
    /// What it said when it was asked to go. `None` when it was not asked, or
    /// did not answer in time and was ended.
    pub(super) answer: Option<Result<Value, String>>,
    _place: Place,
}

/// End what an agent of this chat left running: the process groups this
/// server started for the chat. Only the holder of the chat's place may do
/// this; for anyone else such a process can be an agent that is starting.
///
/// A program the agent started in a session of its own is not in its group,
/// and goes on.
#[cfg(target_os = "linux")]
pub(super) async fn end_left_behind(session_id: &str) -> Result<(), String> {
    use crate::workbench::memory::{children, environ_chat, read_stat};
    let chat = session_id.to_string();
    let ended = tokio::task::spawn_blocking(move || {
        let left: Vec<u32> = children(std::process::id())
            .into_iter()
            .filter(|pid| {
                read_stat(*pid).is_some_and(|stat| {
                    stat.group == Some(*pid) && environ_chat(*pid, stat.started).as_deref() == Some(chat.as_str())
                }) && external::carries_owner_token(*pid, Path::new("/proc"))
            })
            .collect();
        for leader in &left {
            tracing::warn!(session_id = chat, leader, "ended an agent that was left behind");
            crate::launch::end_group(*leader);
        }
        let until = std::time::Instant::now() + Duration::from_secs(3);
        while !left.is_empty() && any_runs(&left) {
            if std::time::Instant::now() > until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    })
    .await
    .map_err(|error| error.to_string())?;
    if ended { Ok(()) } else { Err("The previous agent is still shutting down.".into()) }
}

/// Whether a process of one of these groups still runs.
#[cfg(target_os = "linux")]
fn any_runs(groups: &[u32]) -> bool {
    let processes = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    processes
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(crate::workbench::memory::read_stat)
        .any(|stat| stat.group.is_some_and(|group| groups.contains(&group)) && !matches!(stat.state, 'Z' | 'X'))
}

#[cfg(not(target_os = "linux"))]
pub(super) async fn end_left_behind(_: &str) -> Result<(), String> {
    Ok(())
}

/// Start another agent where `agent` is, on the same conversation. Answers the
/// provider build it was started on.
pub(super) async fn replace(
    factory: &dyn SessionFactory,
    database: &ChatDb,
    session_id: &str,
    agent: &mut Box<dyn ProviderDriver>,
    resume: &Command,
) -> Result<Option<String>, String> {
    tokio::time::timeout(CLOSE_WAIT, agent.retire())
        .await
        .map_err(|_| "The previous agent did not disconnect in time.")??;
    end_left_behind(session_id).await?;
    let build = crate::workbench::provider_build::current(agent.provider());
    let launched = factory.launch(database.clone(), resume).await?;
    *agent = launched.driver.ok_or("No agent available to resume this chat.")?;
    Ok(build)
}

impl WorkbenchRegistry {
    /// Get in line for the chat's place. The caller holds the table's write
    /// lock, so the line has the order in which the table was changed.
    async fn line_up(&self, session_id: &str) -> BoxFuture<'static, Place> {
        let (places, id) = (self.places.clone(), session_id.to_string());
        let mut place: BoxFuture<'static, Place> = Box::pin(async move { one_at_a_time(&places, &id).await });
        // The first poll is what takes a position in the line. It must not be
        // put off by the task's cooperative budget.
        match futures::poll!(tokio::task::unconstrained(&mut place)) {
            Poll::Ready(place) => Box::pin(std::future::ready(place)),
            Poll::Pending => place,
        }
    }

    /// The chat's agent, and whether this call asked for it. A chat with none
    /// gets one, which `command` starts; it may still be starting.
    pub(super) async fn agent(&self, session_id: &str, command: &Command, takeover: bool) -> (Driver, bool) {
        let mut table = self.drivers.write().await;
        if let Some(driver) = table.get(session_id).filter(|driver| !driver.is_closed()) {
            return (driver.clone(), false);
        }
        let (driver, requests) = Driver::starting();
        let place = self.line_up(session_id).await;
        table.insert(session_id.to_string(), driver.clone());
        drop(table);
        let mut command = command.clone();
        command.fields.insert("sessionId".into(), json!(session_id));
        tokio::spawn(self.clone().own(session_id.to_string(), command, takeover, driver.clone(), requests, place));
        (driver, true)
    }

    /// Start the chat's agent, or wait for the one that is starting, and
    /// answer what its launch answered.
    pub(super) async fn launch(&self, command: &Command, takeover: bool) -> Result<Value, String> {
        let session_id = self.chat_of(command).await?;
        loop {
            let (driver, _) = self.agent(&session_id, command, takeover).await;
            match driver.launched().await {
                Ok(reply) => return Ok(reply),
                Err(Some(why)) => return Err(why),
                Err(None) => {}
            }
        }
    }

    /// The id of the chat a command starts: the one it names, or a new one.
    pub(super) async fn chat_of(&self, command: &Command) -> Result<String, String> {
        if let Some(session) = crate::workbench::provider::existing(&self.database, command).await? {
            return Ok(session.id);
        }
        Ok(Self::maybe(command, "sessionId").map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_string))
    }

    /// Show a chat without starting its agent.
    pub(super) async fn open(&self, command: &Command) -> Result<Value, String> {
        let session_id = self.chat_of(command).await?;
        let place = {
            let table = self.drivers.write().await;
            match table.get(&session_id).filter(|driver| !driver.is_closed()).cloned() {
                Some(driver) => Err(driver),
                None => Ok(self.line_up(&session_id).await),
            }
        };
        // Kept while the chat is read: what is written of a chat at rest must
        // not land on an agent that has started meanwhile.
        let _place = match place {
            Ok(place) => Some(place.await),
            Err(_) => None,
        };
        if let Some(session) = self.already_live_open(command).await? {
            return Ok(session);
        }
        // Being made just now, and not stored yet.
        if self.starting(&session_id).await.is_some() && _place.is_none() {
            return self.launch(command, false).await;
        }
        Ok(self.factory.launch(self.database.clone(), &self.with_new_chat_defaults(command)).await?.reply)
    }

    /// The agent of the chat, while it starts.
    pub(super) async fn starting(&self, session_id: &str) -> Option<Driver> {
        let table = self.drivers.read().await;
        table.get(session_id).filter(|driver| !driver.is_closed() && driver.is_starting()).cloned()
    }

    /// The whole life of one agent. Everything that ends it early goes through
    /// `driver`'s stage, and a start or call in progress is then dropped, which
    /// ends the process with it.
    async fn own(
        self,
        id: String,
        command: Command,
        takeover: bool,
        driver: Driver,
        mut requests: mpsc::UnboundedReceiver<DriverRequest>,
        place: BoxFuture<'static, Place>,
    ) {
        let _place = tokio::select! {
            biased;
            () = driver.ended() => return,
            place = place => place,
        };
        // The chat has an agent from here until this goes. It is let go before
        // the place is, so whoever takes the place finds the chat closed.
        let lease = self.database.attach(&id);
        let launched = tokio::select! {
            biased;
            () = driver.ended() => return,
            launched = self.start_agent(&id, &command, takeover) => launched,
        };
        let (reply, mut agent, build) = match launched {
            Ok((LaunchedSession { reply, driver: Some(agent), .. }, build)) => (reply, agent, build),
            none => {
                // Out of the table before the reason is told: whoever comes
                // now asks for another agent instead of getting this answer.
                self.forget(&id, &driver).await;
                drop(lease);
                driver.over(match none {
                    Ok((mut launched, _)) => {
                        // It was answered while the chat had an agent coming.
                        if let Ok(Some(session)) = self.database.get_session(id.clone()).await {
                            launched.reply["state"] = json!(session.state);
                        }
                        Over::NoAgent(launched.reply)
                    }
                    Err(why) => Over::Failed(why),
                });
                return;
            }
        };
        self.describe(&id, &driver, &mut agent, build).await;
        begin_supervising(&self.supervising, &self.database, &self.profiles, &id).await;
        // A message that started the agent says what the chat does next.
        let quiet = command.kind != CommandKind::PromptSend;
        if quiet {
            self.say_ready(&id).await;
        }
        driver.started(reply);
        tokio::select! {
            biased;
            () = driver.ended() => {
                let _ = tokio::time::timeout(Duration::from_secs(1), agent.close()).await;
            }
            () = self.serve(&id, &driver, &mut agent, &mut requests) => {}
            // Beside the commands, never before them: an agent that does not
            // answer this must still take a Stop.
            () = self.look_once(&id, quiet) => {}
        }
        // The table is released first: every command looks in it, and none of
        // them should wait for this chat's process or database writes.
        self.forget(&id, &driver).await;
        drop((requests, agent));
        if let Err(error) = end_left_behind(&id).await {
            tracing::warn!(session_id = id, %error, "an ended agent left processes running");
        }
        drop(lease);
        if let Err(error) = questions::agent_ended(&self.database, &id).await {
            tracing::warn!(session_id = id, %error, "what an ended agent left open could not be closed");
        }
        // The background work of the agent that went is over with it.
        let _ = crate::workbench::status::reconcile(&self.database, &id, None).await;
        end_supervising(&self.supervising, &self.database, &self.profiles, &id).await;
    }

    /// Say that a chat is open once its agent has started. An agent that has
    /// nothing to do may say nothing, and the chat would look as if it were
    /// still starting.
    async fn say_ready(&self, id: &str) {
        let seq = self.database.latest_state_seq(id);
        if self.database.live_state(id).as_deref() != Some("starting") {
            return;
        }
        let (state, label) = crate::workbench::live_status::READY;
        let event = serde_json::from_value(json!({
            "type": "session.state", "sessionId": id, "seq": 0, "at": chrono::Utc::now().to_rfc3339(),
            "state": state, "label": label, "detail": null, "call": null,
        }));
        if let Ok(event) = event {
            let _ = self.database.append_if_state_at(event, seq).await;
        }
    }

    /// Take in what still stands from before the agent started, such as a
    /// sign-in the user has to do. Never ends: the agent's life does not
    /// depend on it.
    async fn look_once(&self, id: &str, quiet: bool) {
        if quiet {
            let _ = reconcile_session(&self.database, &self.drivers, id).await;
        }
        std::future::pending().await
    }

    async fn start_agent(&self, id: &str, command: &Command, takeover: bool) -> Result<(LaunchedSession, Option<String>), String> {
        end_left_behind(id).await?;
        self.prepare_unattached(command, takeover).await?;
        // Read first: the chat's provider is known once it is launched, and a
        // CLI replaced while the agent starts must count as newer than it.
        let builds = reload::installed_builds();
        let launched = self.factory.launch(self.database.clone(), command).await?;
        let build = launched.driver.as_ref().and_then(|agent| builds.get(agent.provider()).cloned().flatten());
        Ok((launched, build))
    }

    /// Answer commands until the agent ends.
    async fn serve(
        &self,
        id: &str,
        driver: &Driver,
        agent: &mut Box<dyn ProviderDriver>,
        requests: &mut mpsc::UnboundedReceiver<DriverRequest>,
    ) {
        let mut pending = None;
        while let Some(unread) = supervise_driver(&self.database, id, agent, requests, &self.queued, &mut pending).await {
            if let Err(why) = self.send_again(id, driver, agent, unread).await {
                append_error(&self.database, id, format!("The agent did not get the message: {why}")).await;
                return;
            }
        }
    }

    /// The agent has lost its session and read nothing of `unread`. Another
    /// one gets it, once. The turn the message began goes on meanwhile.
    async fn send_again(&self, id: &str, driver: &Driver, agent: &mut Box<dyn ProviderDriver>, unread: Command) -> Result<(), String> {
        if let Some(entry) = self.drivers.write().await.get_mut(id).filter(|entry| entry.same_channel(driver)) {
            entry.reconcile = None;
        }
        let mut resume = Command {
            kind: CommandKind::SessionResume,
            fields: serde_json::Map::from_iter([
                ("sessionId".into(), json!(id)),
                ("reload".into(), json!(true)),
                ("midTurn".into(), json!(true)),
            ]),
        };
        // Whether the user is there to be asked for something.
        if let Some(from) = unread.fields.get("from") {
            resume.fields.insert("from".into(), from.clone());
        }
        let build = replace(self.factory.as_ref(), &self.database, id, agent, &resume).await?;
        let said = agent.command(&unread).await?;
        if said["waits"].is_string() {
            let queued = self.queue_for_the_agent(&unread).await?;
            note_queued(&self.database, id, &queued, true).await?;
        }
        self.describe(id, driver, agent, build).await;
        Ok(())
    }

    /// Put what is known of a started agent in the table.
    async fn describe(&self, id: &str, driver: &Driver, agent: &mut Box<dyn ProviderDriver>, build: Option<String>) {
        let mut table = self.drivers.write().await;
        if let Some(entry) = table.get_mut(id).filter(|entry| entry.same_channel(driver)) {
            entry.reconcile = agent.reconciler();
            entry.provider = agent.provider();
            entry.build = build;
        }
    }

    /// Take this agent out of the table, if it is still there.
    async fn forget(&self, id: &str, driver: &Driver) -> bool {
        let mut table = self.drivers.write().await;
        let ours = table.get(id).is_some_and(|entry| entry.same_channel(driver));
        if ours {
            table.remove(id);
        }
        ours
    }

    /// Take the chat's place from its agent. The agent is asked to go first,
    /// if it has started, and ended if it does not. No other starts while the
    /// result is kept; what is sent meanwhile waits for the next one.
    pub(super) async fn vacate(&self, session_id: &str, why: Over, ask: Option<Ask<'_>>) -> Vacated {
        let (driver, place) = {
            let mut table = self.drivers.write().await;
            let place = self.line_up(session_id).await;
            (table.remove(session_id).filter(|driver| !driver.is_closed()), place)
        };
        let attached = driver.as_ref().is_some_and(|driver| !driver.is_starting());
        let mut answer = None;
        if let Some(driver) = driver {
            if let Some(ask) = ask.filter(|_| attached) {
                let (reply, receive) = oneshot::channel();
                let _ = driver.send(match ask {
                    Ask::Close(command) => DriverRequest::Close(command.clone(), reply),
                    Ask::Retire => DriverRequest::Retire(reply),
                });
                answer = tokio::time::timeout(CLOSE_WAIT, receive).await.ok().and_then(Result::ok);
                if answer.is_none() {
                    tracing::warn!(session_id, "the agent did not go when it was asked to; it was ended");
                }
            }
            driver.over(why);
        }
        let place = place.await;
        if let Err(error) = end_left_behind(session_id).await {
            tracing::warn!(session_id, %error, "an agent that was left behind could not be ended");
        }
        Vacated { attached, answer, _place: place }
    }

    /// Let the chat's agent go. The conversation stays open at the provider,
    /// and the next message starts another agent.
    pub(super) async fn retire(&self, session_id: &str) -> Result<Vacated, String> {
        let mut vacated = self.vacate(session_id, Over::Retired, Some(Ask::Retire)).await;
        match vacated.answer.take() {
            Some(Err(why)) => Err(why),
            _ => Ok(vacated),
        }
    }

    /// End everything the agent does and keep its process. A program that does
    /// not respond in time, or that something goes on in, is ended instead, and
    /// the chat is closed.
    pub(super) async fn stop(&self, command: &Command) -> Result<Value, String> {
        let session_id = Self::field(command, "sessionId")?;
        // A replacement may already be starting. Revoke its continuation
        // before the agent gets to Stop.
        let driver = self.drivers.write().await.get_mut(session_id).filter(|driver| !driver.is_closed()).map(|driver| {
            driver.reload = ReloadState::Ready;
            driver.clone()
        });
        if let Some(driver) = driver.filter(|driver| !driver.is_starting()) {
            match tokio::time::timeout(STOP_WAIT, driver.give(command)).await {
                Ok(Ok(said)) => return Ok(said),
                Ok(Err(Unanswered::Refused(why))) if command.kind != CommandKind::SessionStop => return Err(why),
                Ok(Err(why)) => tracing::warn!(session_id, why = why.why(), "the agent could not be stopped; it was ended"),
                Err(_) => tracing::warn!(session_id, "the agent did not respond to Stop in time; it was ended"),
            }
        }
        let vacated = self.vacate(session_id, Over::Stopped, None).await;
        self.end_by_conversation(command, &vacated).await?;
        Ok(if vacated.attached { json!({"ok":true,"detached":true,"unanswered":true}) } else { json!({"ok":true,"detached":true}) })
    }

    pub(super) async fn close(&self, command: &Command) -> Result<Value, String> {
        let session_id = Self::field(command, "sessionId")?;
        let mut vacated = self.vacate(session_id, Over::Stopped, Some(Ask::Close(command))).await;
        // The user is done with the chat, and with what it had to say.
        self.database.mark_told(session_id.to_string()).await?;
        if let Some(answer) = vacated.answer.take() {
            return answer;
        }
        self.end_by_conversation(command, &vacated).await?;
        Ok(if vacated.attached { json!({"ok":true,"unanswered":true}) } else { json!({"ok":true}) })
    }

    /// End what of ours has the conversation open. A chat that had no agent
    /// here and is open in another app is refused; one that had is let go.
    pub(super) async fn end_by_conversation(&self, command: &Command, vacated: &Vacated) -> Result<(), String> {
        match self.prepare_unattached(command, false).await {
            Err(why) if !vacated.attached => Err(why),
            _ => Ok(()),
        }
    }

    /// Give a message to the chat's agent.
    ///
    /// Opening a saved conversation is deliberately read-only. The first
    /// prompt is what wakes (or resumes) its provider, so an agent is started
    /// here, also when the one before ended without reading it.
    pub(super) async fn send_prompt(&self, command: &Command) -> Result<Value, String> {
        let session_id = Self::field(command, "sessionId")?;
        let takeover = command.at("takeover") == &json!(true);
        loop {
            let (driver, ours) = self.agent(session_id, command, takeover).await;
            match driver.give(command).await {
                Ok(said) => return Ok(said),
                Err(Unanswered::Unread(_)) if !ours || driver.is_retired() => continue,
                // It waited for the user first. When the wait has failed
                // already, the message stays in the queue.
                Err(Unanswered::Waits(_)) => {}
                Err(Unanswered::Unread(_)) if driver.launched().await.is_ok_and(|reply| reply["state"] == "waiting_permission") => {}
                Err(unanswered) => return Err(unanswered.why()),
            }
            let queued = self.queue_for_the_agent(command).await?;
            note_queued(&self.database, session_id, &queued, false).await?;
            return Ok(json!({"ok":true,"queued":queued}));
        }
    }
}

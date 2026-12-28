//! Replace the agent behind the chat's existing command channel. The supervisor
//! serializes this with prompts, approvals and Stop, so no caller sees a gap
//! between detaching the old process and resuming the saved conversation.
use super::*;
use crate::workbench::{profiles::{self, SYSTEM}, status, usage_stop};
use std::sync::Weak;

const CONTINUE: &str = "Guidance and tools reloaded. Continue unfinished work from the last completed action. Check prior results before retrying anything. If the request was already complete, do not repeat it.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReloadState {
    Ready,
    /// Waiting for the turn to end, leaving the turn alone. Anything else may
    /// take its place.
    Quiet,
    /// Waiting until the login in the system keyring can be read. The agent
    /// goes on and gets what is sent meanwhile.
    Postponed,
    Pending,
    Reconnecting,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReloadReason {
    /// The user asked for it.
    User,
    /// The user chose a mode that takes another agent.
    Mode,
    /// Guidance, tools or settings changed.
    Settings,
    /// The provider's CLI was updated.
    Build,
}

impl ReloadReason {
    /// Reconnect once the chat is idle. The running turn is neither
    /// interrupted nor continued: nothing it was told has changed.
    fn quiet(self) -> bool {
        matches!(self, Self::Mode | Self::Build)
    }

    /// Nobody may be at the computer.
    fn in_the_background(self) -> bool {
        matches!(self, Self::Settings | Self::Build)
    }
}

pub(super) struct Reload {
    factory: Arc<dyn SessionFactory>,
    live: Weak<RwLock<HashMap<String, Driver>>>,
    owner: mpsc::WeakUnboundedSender<DriverRequest>,
    continue_work: bool,
    in_the_background: bool,
    /// As [`ReloadReason::quiet`].
    quiet: bool,
}

/// The CLI build installed for each provider.
pub(super) fn installed_builds() -> HashMap<&'static str, Option<String>> {
    crate::provider_cli::all()
        .iter()
        .map(|cli| (cli.about().id, crate::workbench::provider_build::current(cli.about().id)))
        .collect()
}

impl WorkbenchRegistry {
    pub(super) async fn reload(&self, id: &str, reason: ReloadReason) -> Result<Value, String> {
        let quiet = reason.quiet();
        let (reply, answer) = oneshot::channel();
        {
            let mut live = self.drivers.write().await;
            let driver = live.get_mut(id).ok_or("This chat has no connected agent.")?;
            // A second click can share an in-flight reload. A new settings
            // write might have arrived after the replacement read its files.
            let replaces = matches!(driver.reload, ReloadState::Quiet | ReloadState::Postponed) && reason != ReloadReason::Build;
            if driver.reload != ReloadState::Ready && !replaces {
                if reason == ReloadReason::Settings {
                    driver.reload = ReloadState::Pending;
                }
                return Ok(json!({"ok":true,"pending":true}));
            }
            let request = Reload {
                factory: self.factory.clone(),
                live: Arc::downgrade(&self.drivers),
                owner: driver.requests.downgrade(),
                continue_work: false,
                in_the_background: reason.in_the_background(),
                quiet,
            };
            driver
                .send(DriverRequest::Reload(request, reply))
                .map_err(|_| "The agent stopped.")?;
            driver.reload = if quiet { ReloadState::Quiet } else { ReloadState::Pending };
        }
        let result = answer.await.map_err(|_| "The agent stopped during reload.")??;
        if result["ok"] == false {
            return Err("The agent stopped before it could reload.".into());
        }
        Ok(result)
    }

    /// Reconnect the chats whose agent was started on another build of the
    /// provider's CLI than `build`, the one installed now, so they offer its
    /// models. One at a time, those in `first` before the others. A chat that
    /// is working reconnects when its turn ends.
    pub(crate) async fn reload_onto_build(&self, provider: &str, build: &str, first: &[String]) {
        let mut behind: Vec<String> = self
            .drivers
            .read()
            .await
            .iter()
            .filter(|(_, driver)| {
                !driver.is_closed()
                    && driver.reload == ReloadState::Ready
                    && driver.provider == provider
                    && driver.build.as_deref() != Some(build)
            })
            .map(|(id, _)| id.clone())
            .collect();
        behind.sort_by_key(|id| !first.contains(id));
        for id in behind {
            if let Err(error) = self.reload(&id, ReloadReason::Build).await {
                tracing::warn!(%id, %error, "Could not reconnect a chat to the updated CLI");
            }
        }
    }

    pub(crate) async fn reload_guidance(&self, folder: Option<&Path>) {
        self.reload_matching(folder, None, None).await;
    }

    pub(super) async fn reload_tools(&self, command: &Command) {
        let Some(provider) = Self::maybe(command, "provider") else {
            return;
        };
        let folder = Self::maybe(command, "projectPath")
            .filter(|_| command.at("scope") == "project")
            .map(Path::new);
        // A project's files apply across accounts; what an account keeps about
        // a project applies to that account only.
        let in_account = Self::maybe(command, "source").is_some_and(|source| {
            let cli = provider_cli::find(&ProviderId::stored(provider)).ok();
            cli.and_then(|cli| cli.mcp().yes()).is_some_and(|mcp| mcp.in_account(source))
        });
        let account_only = folder.is_none() || in_account;
        let profile = account_only.then(|| Self::maybe(command, "profileId").unwrap_or(SYSTEM));
        self.reload_matching(folder, Some(provider), profile).await;
    }

    /// Missing filters match all connected chats in that scope.
    pub(super) async fn reload_matching(
        &self,
        folder: Option<&Path>,
        provider: Option<&str>,
        profile: Option<&str>,
    ) {
        for id in self.driving().await {
            let Ok(Some(session)) = self.database.get_session(id.clone()).await else {
                continue;
            };
            if folder.is_some_and(|path| {
                path != Path::new(&session.project_path) && path != Path::new(&session.cwd)
            }) || provider.is_some_and(|name| session.provider != name)
                || profile.is_some_and(|name| session.profile.as_deref().unwrap_or(SYSTEM) != name)
            {
                continue;
            }
            let registry = self.clone();
            tokio::spawn(async move {
                if let Err(error) = registry.reload(&id, ReloadReason::Settings).await {
                    tracing::warn!(%id, %error, "Could not reload agent");
                }
            });
        }
    }
}

impl Reload {
    fn current<'a>(&self, table: &'a mut HashMap<String, Driver>, id: &str) -> Option<&'a mut Driver> {
        let owner = self.owner.upgrade()?;
        table.get_mut(id).filter(|entry| entry.same_channel(&owner))
    }

    async fn cancel(&self, id: &str) {
        if let Some(live) = self.live.upgrade() {
            if let Some(entry) = self.current(&mut *live.write().await, id) {
                entry.reload = ReloadState::Ready;
            }
        }
    }

    pub(super) async fn apply(
        mut self,
        database: &ChatDb,
        id: &str,
        driver: &mut Box<dyn ProviderDriver>,
        pending: &mut Option<Self>,
    ) -> Result<Value, String> {
        let live = self.live.upgrade().ok_or("Chat closed.")?;
        if self.quiet {
            // A reload the user or a settings change asked for took its place,
            // or Stop cancelled it.
            let mut table = live.write().await;
            if self.current(&mut table, id).is_none_or(|entry| !matches!(entry.reload, ReloadState::Quiet | ReloadState::Postponed)) {
                return Ok(json!({"ok":true,"pending":true}));
            }
        }
        if !driver.has_agent() {
            self.cancel(id).await;
            return Ok(json!({"ok":true,"pending":false}));
        }
        let session = database
            .get_session(id.to_string())
            .await?
            .ok_or("Chat closed.")?;
        let stopped = || usage_stop::refusal(&session.provider, session.profile.as_deref()).is_some();
        if stopped() {
            self.cancel(id).await;
            return Ok(json!({"ok":false,"pending":false}));
        }
        // It takes the place of one the user waits for.
        self.in_the_background &= pending.as_ref().is_none_or(|before| before.in_the_background);
        // Another agent could not start while the keyring is locked, or gone
        // because the user logged out of the desktop. Only what the user does
        // asks them to unlock it, so this agent goes on until then. One that
        // has left its work for the reload is continued only by it.
        if self.in_the_background && !self.continue_work && profiles::awaited_keyring(&session, false).await.is_some() {
            let mut table = live.write().await;
            let entry = self.current(&mut table, id).ok_or("Chat closed.")?;
            if entry.reload == ReloadState::Ready {
                return Ok(json!({"ok":false,"pending":false}));
            }
            entry.reload = ReloadState::Postponed;
            drop(table);
            self.quiet = true;
            *pending = Some(self);
            return Ok(json!({"ok":true,"pending":true}));
        }
        if status::is_active(&session.state) && self.quiet {
            *pending = Some(self);
            return Ok(json!({"ok":true,"pending":true}));
        }
        if status::is_active(&session.state) {
            self.continue_work |= status::is_mid_turn(&session.state);
            if !matches!(
                session.state.as_str(),
                "waiting_permission" | "waiting_for_agents" | "starting" | "compacting"
            ) {
                driver.prepare_reload();
            }
            *pending = Some(self);
            return Ok(json!({"ok":true,"pending":true}));
        }
        if session.state != "idle" {
            self.cancel(id).await;
            return Ok(json!({"ok":false,"pending":false}));
        }

        let from = json!({"kind":"reload","label":"Agent reloaded"});
        let mut resume = Command {
            kind: CommandKind::SessionResume,
            fields: serde_json::Map::from_iter([
                ("sessionId".into(), json!(id)),
                ("reload".into(), json!(true)),
            ]),
        };
        if self.in_the_background {
            resume.fields.insert("from".into(), from.clone());
        }
        let has_queue = loop {
            {
                let mut table = live.write().await;
                let entry = self.current(&mut table, id).ok_or("Chat closed.")?;
                if entry.reload == ReloadState::Ready {
                    return Ok(json!({"ok":false,"pending":false}));
                }
                entry.reload = ReloadState::Reconnecting;
                // The retiring process must not overwrite the new agent's status.
                entry.reconcile = None;
            }
            tokio::time::timeout(CLOSE_WAIT, driver.retire())
                .await
                .map_err(|_| "The previous agent did not disconnect in time.")??;
            let build = crate::workbench::provider_build::current(&session.provider);
            let replacement = self.factory.launch(database.clone(), &resume).await?;
            *driver = replacement
                .driver
                .ok_or("No agent available to resume this chat.")?;
            // Include messages that arrived while the agent was connecting.
            let waiting = !database.queued_messages(id.to_string()).await?.is_empty();
            let mut table = live.write().await;
            let entry = self.current(&mut table, id).ok_or("Chat closed.")?;
            entry.reconcile = driver.reconciler();
            entry.build = build;
            // A save during startup may have missed the new connection.
            // Apply it before sending anything to the agent.
            if entry.reload == ReloadState::Ready || stopped() {
                entry.reload = ReloadState::Ready;
                return Ok(json!({"ok":false,"pending":false}));
            }
            if entry.reload == ReloadState::Reconnecting {
                entry.reload = ReloadState::Ready;
                break waiting;
            }
        };
        if has_queue {
            let db = database.clone();
            let id = id.to_string();
            tokio::spawn(async move { drain_queue(&db, &live, &id).await });
        } else if self.continue_work {
            if !driver.has_agent() {
                leave_queued(database, id, CONTINUE, from).await?;
                return Ok(json!({"ok":true,"pending":false}));
            }
            let prompt = Command {
                kind: CommandKind::PromptSend,
                fields: serde_json::Map::from_iter([
                    ("sessionId".into(), json!(id)),
                    ("text".into(), json!(CONTINUE)),
                    ("from".into(), from),
                ]),
            };
            driver.command(&prompt).await?;
        }
        Ok(json!({"ok":true,"pending":false}))
    }
}

//! Replace the agent behind the chat's existing command channel. The supervisor
//! serializes this with prompts, approvals and Stop, so no caller sees a gap
//! between detaching the old process and resuming the saved conversation.
use super::*;
use crate::workbench::{profiles::SYSTEM, status, usage_stop};
use std::sync::Weak;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReloadState {
    Ready,
    Pending,
    Reconnecting,
}

pub(super) struct Reload {
    factory: Arc<dyn SessionFactory>,
    live: Weak<RwLock<HashMap<String, Driver>>>,
    owner: mpsc::WeakUnboundedSender<DriverRequest>,
    continue_work: bool,
}

impl WorkbenchRegistry {
    pub(super) async fn reload(&self, id: &str, changed: bool) -> Result<Value, String> {
        let (reply, answer) = oneshot::channel();
        {
            let mut live = self.drivers.write().await;
            let driver = live.get_mut(id).ok_or("This chat has no connected agent.")?;
            // A second click can share an in-flight reload. A new settings
            // write might have arrived after the replacement read its files.
            if driver.reload != ReloadState::Ready {
                if changed {
                    driver.reload = ReloadState::Pending;
                }
                return Ok(json!({"ok":true,"pending":true}));
            }
            let request = Reload {
                factory: self.factory.clone(),
                live: Arc::downgrade(&self.drivers),
                owner: driver.requests.downgrade(),
                continue_work: false,
            };
            driver
                .send(DriverRequest::Reload(request, reply))
                .map_err(|_| "The agent stopped.")?;
            driver.reload = ReloadState::Pending;
        }
        let result = answer.await.map_err(|_| "The agent stopped during reload.")??;
        if result["ok"] == false {
            return Err("The agent stopped before it could reload.".into());
        }
        Ok(result)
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
        // Project files apply across accounts. Claude's user and local
        // servers store project overrides in the selected account instead.
        let account_only =
            folder.is_none() || matches!(command.at("source").as_str(), Some("local" | "user"));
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
                if let Err(error) = registry.reload(&id, true).await {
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
        let session = database
            .get_session(id.to_string())
            .await?
            .ok_or("Chat closed.")?;
        let stopped = || usage_stop::refusal(&session.provider, session.profile.as_deref()).is_some();
        if stopped() {
            self.cancel(id).await;
            return Ok(json!({"ok":false,"pending":false}));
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

        let resume = Command {
            kind: CommandKind::SessionResume,
            fields: serde_json::Map::from_iter([
                ("sessionId".into(), json!(id)),
                ("reload".into(), json!(true)),
            ]),
        };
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
            let replacement = self.factory.launch(database.clone(), &resume).await?;
            *driver = replacement
                .driver
                .ok_or("No agent available to resume this chat.")?;
            // Include messages that arrived while the agent was connecting.
            let waiting = !database.queued_messages(id.to_string()).await?.is_empty();
            let mut table = live.write().await;
            let entry = self.current(&mut table, id).ok_or("Chat closed.")?;
            entry.reconcile = driver.reconciler();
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
            let prompt = Command {
                kind: CommandKind::PromptSend,
                fields: serde_json::Map::from_iter([
                    ("sessionId".into(), json!(id)),
                    ("text".into(), json!("Guidance and tools reloaded. Continue unfinished work from the last completed action. Check prior results before retrying anything. If the request was already complete, do not repeat it.")),
                    ("from".into(), json!({"kind":"reload","label":"Agent reloaded"})),
                ]),
            };
            driver.command(&prompt).await?;
        }
        Ok(json!({"ok":true,"pending":false}))
    }
}

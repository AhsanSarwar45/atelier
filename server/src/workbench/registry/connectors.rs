//! The connectors, for the accounts, the projects and the open chats of this
//! registry (`crate::connectors`).
use super::*;
use futures::StreamExt;

use crate::connectors::{self, chat, own, reach::Project, store};

/// Changes that come this close together are followed at once.
const TOGETHER: Duration = Duration::from_millis(300);
/// How many agents start again at a time. A change can be for every open chat.
const AT_A_TIME: usize = 2;

impl WorkbenchRegistry {
    fn world(&self) -> Result<own::World, String> {
        let projects = match &self.settings {
            Some(settings) => settings.get_projects_filtered(false, false).map_err(|error| error.to_string())?,
            None => Vec::new(),
        };
        let place = |project: crate::db::Project| {
            let path = project.local_path.filter(|path| !path.is_empty()).unwrap_or(project.path);
            (Project { id: project.id, path }, project.name)
        };
        Ok(own::World {
            profiles: self.profiles.clone(),
            home: self.paths.home.clone(),
            projects: projects.into_iter().map(place).collect(),
        })
    }

    pub(super) async fn connectors(&self, command: &Command) -> Result<Value, String> {
        connectors::commands::run(command, self.world()?, &self.database).await
    }

    /// Bring the open chats onto what they get now, whenever that changes. A
    /// chat that is working reconnects when its turn ends. What was taken away
    /// is refused at once ([`connectors::gateway`]).
    pub fn watch_connectors(&self) {
        let registry = self.clone();
        let mut changes = store::changes().subscribe();
        tokio::spawn(async move {
            while changes.changed().await.is_ok() {
                tokio::time::sleep(TOGETHER).await;
                changes.mark_unchanged();
                if let Err(error) = registry.follow_connectors().await {
                    tracing::warn!(%error, "The open chats could not follow a change of the connectors");
                }
            }
        });
    }

    async fn follow_connectors(&self) -> Result<(), String> {
        let world = self.world()?;
        let behind = tokio::task::spawn_blocking(move || {
            own::settle(&world)?;
            Ok::<_, String>(chat::changed(&store::read()?, &world))
        });
        let behind = behind.await.map_err(|error| error.to_string())??;
        // One that is working answers at once, and reconnects by itself later.
        let reload = |id: String| async move {
            if let Err(error) = self.reload(&id, true, true).await {
                tracing::warn!(%id, %error, "Could not reconnect a chat to its connectors");
            }
        };
        futures::stream::iter(behind).for_each_concurrent(AT_A_TIME, reload).await;
        Ok(())
    }
}

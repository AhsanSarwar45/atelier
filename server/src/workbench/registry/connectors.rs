//! The connectors, for the accounts, the projects and the open chats of this
//! registry (`crate::connectors`).
use super::*;
use crate::connectors::{self, chat, own, reach::Project, store, waiting};

/// Ask the agent of a chat to reconnect, if the chat gets something else than
/// that agent was started with. This does not wait for it: what is sent to the
/// chat next is read by the new agent, in the order it was sent.
///
/// Every message asks, because a chat can miss a change that the other chats
/// follow: the user stops it, or it is not its turn yet.
pub(super) async fn catch_up(factory: &Arc<dyn SessionFactory>, drivers: &Arc<RwLock<HashMap<String, Driver>>>, id: &str) -> Option<reload::Asked> {
    let chat = id.to_string();
    let behind = tokio::task::spawn_blocking(move || chat::is_behind(&chat));
    if !behind.await.unwrap_or(false) {
        return None;
    }
    reload::ask(factory, drivers, id, true, true).await.ok()
}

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

    /// The open chats that were started with something else than they get now.
    pub(crate) async fn behind_connectors(&self) -> Result<Vec<String>, String> {
        let world = self.world()?;
        let behind = tokio::task::spawn_blocking(move || {
            own::settle(&world)?;
            Ok(chat::changed(&store::read()?, &world))
        });
        behind.await.map_err(|error| error.to_string())?
    }

    /// Bring a chat onto what it gets now. One that is working answers at once,
    /// and reconnects by itself when its turn ends.
    pub(crate) async fn reconnect(&self, id: &str) {
        let Some(answer) = catch_up(&self.factory, &self.drivers, id).await else { return };
        if let Err(error) = answer.wait().await {
            tracing::warn!(%id, %error, "Could not reconnect a chat to its connectors");
        }
    }

    /// The chats that wait for something, or those of one project.
    pub(crate) async fn waiting_in(&self, project: Option<&str>) -> Vec<String> {
        let mut chats = Vec::new();
        for session in waiting::sessions() {
            let chat = self.database.get_session(session.clone()).await.ok().flatten();
            if chat.is_some_and(|chat| project.is_none_or(|path| chat::Place::of(&chat).at().project == path)) {
                chats.push(session);
            }
        }
        chats
    }

    /// Take what a chat waited for and has now.
    pub(crate) async fn arrived(&self, session: &str) -> Result<Vec<waiting::Here>, String> {
        let Some(chat) = self.database.get_session(session.to_string()).await? else {
            waiting::stop(session);
            return Ok(Vec::new());
        };
        let (world, place) = (self.world()?, chat::Place::of(&chat));
        let arrived = tokio::task::spawn_blocking(move || Ok(waiting::arrived(&store::read()?, &world, &place)));
        arrived.await.map_err(|error| error.to_string())?
    }
}

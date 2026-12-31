//! The chats whose agent showed the user something it needs, and went to wait
//! for it. Each is told when it is there
//! (`crate::routes::workbench::connectors`).

use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::chat::{self, Place};
use super::own::{self, Out, World};
use super::reach::Account;
use super::store::{self, Connector, Saved, State};
use super::{agent, CHROME};

/// What a chat waits for: a control of the app, as the chat shows it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "control", content = "params")]
pub enum What {
    /// The id of a connector or of a service, or the address or the command of
    /// a server that is not here yet.
    #[serde(rename = "connector")]
    Connector { id: String },
    /// A server of an account's own, or of the project.
    #[serde(rename = "mcp.server", alias = "mcp.project-server")]
    Server { provider: String, id: String, account: Option<String> },
    #[serde(rename = "plugin")]
    Plugin { provider: String, id: String, account: Option<String> },
}

/// Something a chat has now, and the name its agent knows it by.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Here {
    pub title: String,
    pub name: String,
}

impl What {
    pub fn read(control: &str, params: &Value) -> Result<Self, String> {
        serde_json::from_value(json!({"control": control, "params": params})).map_err(|_| format!("A chat cannot wait for {control}."))
    }

    fn is(&self, connector: &Connector) -> bool {
        let Self::Connector { id } = self else { return false };
        connector.id == *id
            || match &connector.service {
                Some(service) => service == id,
                None => agent::describes(id, &connector.server),
            }
    }

    /// What of it the chat has and can use: a service can have several
    /// connectors. Plugins say so themselves when they are turned on
    /// ([`plugins_on`]).
    pub fn here(&self, saved: &Saved, world: &World, place: &Place) -> Vec<Here> {
        match self {
            Self::Connector { id } if id == CHROME => {
                let given = saved.built_in(CHROME).has(&place.account, &place.project);
                given.then(|| Here { title: chat::chrome_look().0, name: CHROME.into() }).into_iter().collect()
            }
            Self::Connector { .. } => {
                let ready = |given: chat::Given| {
                    let connector = saved.find(&given.id).filter(|one| self.is(one) && one.state == State::Connected)?;
                    Some(Here { title: connector.title(), name: given.name })
                };
                chat::plan(saved, world, place).servers.into_iter().filter_map(ready).collect()
            }
            Self::Server { provider, id, account } => {
                let account = Account::new(provider, account.as_deref());
                let own = own::of_chat(saved, world, &account, place.at());
                // A connector can have come in its place.
                let replaced = own.left_out.into_iter().filter(|(server, _)| server.id == *id);
                let mut by = replaced.filter_map(|(_, out)| if let Out::Replaced(by) = out { Some(by) } else { None });
                if let Some(by) = by.next_back() {
                    return Self::Connector { id: by }.here(saved, world, place);
                }
                let ready = own.has.into_iter().filter(|server| server.id == *id && !own::needs_sign_in(server));
                ready.map(|server| Here { title: own::catalogue(&server).0, name: server.id }).collect()
            }
            Self::Plugin { .. } => Vec::new(),
        }
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
struct Wait {
    session: String,
    #[serde(flatten)]
    what: What,
    /// What of it the chat had when the user was shown it, by name: the news
    /// is another one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    had: Vec<String>,
}

impl Wait {
    /// What came since. One that went away in between is news again.
    fn news(&mut self, here: Vec<Here>) -> Option<Here> {
        self.had.retain(|name| here.iter().any(|one| one.name == *name));
        here.into_iter().find(|one| !self.had.contains(&one.name))
    }
}

/// It is kept in a file, as the user can take longer than Atelier runs.
fn change<T>(change: impl FnOnce(&mut Vec<Wait>) -> T) -> T {
    static LOCK: Mutex<()> = Mutex::new(());
    let _lock = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut waiting: Vec<Wait> = store::extra("waiting").unwrap_or_default();
    let before = waiting.clone();
    let answer = change(&mut waiting);
    if waiting != before {
        if let Err(error) = store::save_extra("waiting", &waiting) {
            tracing::warn!(%error, "Could not save which chats wait for a connector");
        }
    }
    answer
}

pub fn start(session: &str, what: What, here: &[Here]) {
    let had = here.iter().map(|one| one.name.clone()).collect();
    let wait = Wait { session: session.into(), what, had };
    change(|waiting| {
        waiting.retain(|one| one.session != wait.session || one.what != wait.what);
        waiting.push(wait);
    });
}

/// The user went on without it.
pub fn stop(session: &str) {
    change(|waiting| waiting.retain(|one| one.session != session));
}

pub fn sessions() -> Vec<String> {
    change(|waiting| waiting.iter().map(|one| one.session.clone()).collect())
}

/// Take what this chat waited for and has now.
pub fn arrived(saved: &Saved, world: &World, place: &Place) -> Vec<Here> {
    let mut here = Vec::new();
    change(|waiting| {
        waiting.retain_mut(|one| {
            if one.session != place.session {
                return true;
            }
            let news = one.news(one.what.here(saved, world, place));
            let waits = news.is_none();
            here.extend(news);
            waits
        });
    });
    here
}

/// These plugins of an account are on, for these chats: the chats that waited
/// for one of them, and which.
pub fn plugins_on(provider: &str, account: Option<&str>, on: &[Here], chats: &[String]) -> Vec<(String, Here)> {
    let changed = Account::new(provider, account);
    let mut arrived = Vec::new();
    change(|waiting| {
        waiting.retain(|one| {
            let What::Plugin { provider, id, account } = &one.what else { return true };
            let is_there = chats.contains(&one.session) && Account::new(provider, account.as_deref()) == changed;
            let Some(plugin) = on.iter().find(|plugin| is_there && plugin.name == *id) else { return true };
            arrived.push((one.session.clone(), plugin.clone()));
            false
        });
    });
    arrived
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_is_kept_as_the_control_that_was_shown() {
        let what = What::read("connector", &json!({"id": "slack"})).unwrap();
        let wait = Wait { session: "s".into(), what, had: Vec::new() };
        let kept = serde_json::to_value(&wait).unwrap();
        assert_eq!(kept, json!({"session": "s", "control": "connector", "params": {"id": "slack"}}));
        assert!(serde_json::from_value::<Wait>(kept).unwrap() == wait);
        assert!(What::read("setting", &json!({"group": "new-chat"})).is_err());
    }

    #[test]
    fn another_sign_in_of_a_service_the_chat_has_is_news_and_so_is_one_that_came_back() {
        let here = |names: &[&str]| names.iter().map(|name| Here { title: name.to_uppercase(), name: name.to_string() }).collect::<Vec<_>>();
        let what = What::read("connector", &json!({"id": "notion"})).unwrap();
        let mut wait = Wait { session: "s".into(), what, had: vec!["notion".into()] };
        assert_eq!(wait.news(here(&["notion"])), None);
        assert_eq!(wait.news(here(&["notion", "notion-studio"])).unwrap().name, "notion-studio");
        assert_eq!(wait.news(here(&[])), None);
        assert_eq!(wait.news(here(&["notion"])).unwrap().name, "notion");
    }
}

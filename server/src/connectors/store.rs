//! What is kept of the connectors, in `connectors/` of the data folder:
//!
//! - `connectors.json`: each connector and who has it, with no secret in it.
//! - `secrets/<id>.json`: what signs it in, readable by the user alone.
//! - `secrets/app-<service>.json`: the client ID of an app the user made.
//! - `tools/<id>.json`: the tools as they were read last.
//! - `waiting.json`: the chats that wait for the user to connect something.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::definitions::{self, Definition, Kind, Server};
use super::reach::{Account, Reach};
use crate::workbench::provider_defaults::atomic_write;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    #[default]
    Read,
    Write,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum State {
    #[default]
    Connected,
    SignedOut,
    Failed,
}

/// One sign-in to a service, or one MCP server.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connector {
    pub id: String,
    /// The definition it was made from. None for a custom server.
    #[serde(default)]
    pub service: Option<String>,
    pub name: String,
    #[serde(default)]
    pub label: Option<String>,
    /// Whether the user wrote the label. It is the service's name for who
    /// signed in otherwise, and follows that.
    #[serde(default)]
    pub labelled: bool,
    #[serde(default)]
    pub address: Option<String>,
    pub agent_name: String,
    pub server: Server,
    #[serde(default)]
    pub sign_in: Kind,
    #[serde(default)]
    pub access: Access,
    #[serde(default)]
    pub reach: Reach,
    #[serde(default)]
    pub state: State,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub created_at: String,
    /// A sign-in that is being tried, used in place of the saved one.
    #[serde(skip)]
    pub trial: Option<Trial>,
}

/// Secrets that are not saved, and not printed.
#[derive(Clone)]
pub struct Trial(pub Secrets);

impl std::fmt::Debug for Trial {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str("Trial")
    }
}

impl Connector {
    pub fn secrets(&self) -> Result<Secrets, String> {
        match &self.trial {
            Some(Trial(secrets)) => Ok(secrets.clone()),
            None => secrets(&self.id),
        }
    }

    pub fn definition(&self) -> Option<&'static Definition> {
        definitions::find(self.service.as_deref()?)
    }

    pub fn url(&self) -> Option<&str> {
        match &self.server {
            Server::Remote { url } => Some(url),
            Server::Local { .. } => None,
        }
    }

    /// "Slack (Acme)", in a message to an agent.
    pub fn said(&self) -> String {
        match &self.label {
            Some(label) => format!("{} ({label})", self.name),
            None => self.name.clone(),
        }
    }

    /// "Slack · Acme", on a screen.
    pub fn title(&self) -> String {
        match &self.label {
            Some(label) => format!("{} · {label}", self.name),
            None => self.name.clone(),
        }
    }
}

/// A server a provider has of its own, and whether Atelier's chats use it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OwnServer {
    pub provider: String,
    /// The account it is on. None for a server of a repository's file, which
    /// every account of the provider reads.
    #[serde(default)]
    pub profile: Option<String>,
    /// The folder of the project, for a server of a repository's file.
    #[serde(default)]
    pub project: Option<String>,
    pub source: String,
    pub id: String,
    pub on: bool,
    /// The connector used in its place.
    #[serde(default)]
    pub replaced_by: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    pub connectors: Vec<Connector>,
    /// Who has each of Atelier's own servers. One with no entry is everywhere.
    pub built_in: BTreeMap<String, Reach>,
    pub own: Vec<OwnServer>,
}

impl Saved {
    pub fn find(&self, id: &str) -> Option<&Connector> {
        self.connectors.iter().find(|connector| connector.id == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Result<&mut Connector, String> {
        self.connectors.iter_mut().find(|connector| connector.id == id).ok_or_else(gone)
    }

    /// The reach of a connector or of a built-in server.
    pub fn reach_mut(&mut self, id: &str) -> Result<&mut Reach, String> {
        if id == super::CHROME {
            return Ok(self.built_in.entry(id.into()).or_insert_with(Reach::everyone));
        }
        self.find_mut(id).map(|connector| &mut connector.reach)
    }

    pub fn built_in(&self, id: &str) -> Reach {
        self.built_in.get(id).cloned().unwrap_or_else(Reach::everyone)
    }

    /// A label no other sign-in to the same service has: "Studio", then
    /// "Studio 2". One service can be signed in to twice as one person, to
    /// give its accounts different access.
    pub fn free_label(&self, connector: &Connector) -> Option<String> {
        let taken = |label: Option<&str>| {
            self.connectors.iter().any(|other| {
                other.id != connector.id && other.service == connector.service && other.name == connector.name && other.label.as_deref() == label
            })
        };
        let wanted = connector.label.as_deref();
        if !taken(wanted) {
            return connector.label.clone();
        }
        (2..).map(|number| wanted.map_or(number.to_string(), |label| format!("{label} {number}"))).find(|label| !taken(Some(label)))
    }

    /// Name a connector after who is signed in to it now. A name for agents
    /// that was made from the old label would send them to the wrong one, so it
    /// is made again.
    pub fn relabel(&mut self, id: &str, label: Option<String>) {
        let Some(at) = self.connectors.iter().position(|connector| connector.id == id) else { return };
        let mut connector = self.connectors.remove(at);
        let old = connector.label.as_deref().map(slug).filter(|old| !old.is_empty());
        let wanted = old.and_then(|old| connector.agent_name.strip_suffix(&format!("-{old}")).map(str::to_string));
        connector.label = label;
        connector.label = self.free_label(&connector);
        if let Some(wanted) = wanted {
            connector.agent_name = self.free_agent_name(&wanted, connector.label.as_deref());
        }
        self.connectors.insert(at, connector);
    }

    /// A name for agents that no other connector has: "slack", then
    /// "slack-studio" by its label, then "slack-2".
    pub fn free_agent_name(&self, wanted: &str, label: Option<&str>) -> String {
        let free = |name: &String| name != super::CHROME && !self.connectors.iter().any(|connector| connector.agent_name == *name);
        let labelled = label.map(slug).filter(|label| !label.is_empty()).map(|label| format!("{wanted}-{label}"));
        std::iter::once(wanted.to_string())
            .chain(labelled)
            .chain((2..).map(|number| format!("{wanted}-{number}")))
            .find(free)
            .unwrap_or_else(|| wanted.into())
    }
}

pub fn gone() -> String {
    "This connector is not in Atelier any more.".into()
}

/// Letters, digits and dashes, as every provider takes them in a server's name.
pub fn slug(name: &str) -> String {
    let mut slug = String::new();
    for letter in name.chars().flat_map(char::to_lowercase) {
        if letter.is_ascii_alphanumeric() {
            slug.push(letter);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_end_matches('-').chars().take(40).collect()
}

/// The tokens of one sign-in, and how to renew them.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Secrets {
    pub oauth: Option<super::oauth::SignedIn>,
    pub key: Option<String>,
    /// The user signed out. Kept because a program on this computer would go
    /// on giving its token.
    pub signed_out: bool,
    /// Of a custom server.
    pub headers: BTreeMap<String, String>,
    pub env: BTreeMap<String, String>,
}

/// Client credentials of an app the user made at a service.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    pub client_id: String,
    #[serde(default)]
    pub client_secret: Option<String>,
}

/// The tools of a server, and what else it said when it was connected.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Tools {
    /// As the server lists them.
    pub tools: Vec<Value>,
    pub capabilities: Value,
    pub instructions: Option<String>,
    /// In ms since the epoch.
    pub at: u64,
}

impl Tools {
    /// Their names. A server can list the same tools in another order.
    pub fn names(&self) -> BTreeSet<&str> {
        self.tools.iter().filter_map(|tool| tool["name"].as_str()).collect()
    }
}

fn folder() -> Result<PathBuf, String> {
    crate::identity::data_dir().map(|data| data.join("connectors")).ok_or_else(|| "This computer has no data folder.".into())
}

/// Another small file here, such as `waiting.json`.
fn extra_file(name: &str) -> Result<PathBuf, String> {
    Ok(folder()?.join(format!("{name}.json")))
}

pub fn extra<T: DeserializeOwned>(name: &str) -> Option<T> {
    read_file(&extra_file(name).ok()?).ok().flatten()
}

pub fn save_extra<T: Serialize>(name: &str, value: &T) -> Result<(), String> {
    write_file(&extra_file(name)?, value)
}

fn main_file() -> Result<PathBuf, String> {
    Ok(folder()?.join("connectors.json"))
}

fn secrets_file(name: &str) -> Result<PathBuf, String> {
    private(folder()?.join("secrets")).map(|folder| folder.join(format!("{name}.json")))
}

/// Make a folder only this user can open.
fn private(folder: PathBuf) -> Result<PathBuf, String> {
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).map_err(|error| error.to_string())?;
    }
    Ok(folder)
}

/// Where the token files of the chats are ([`super::gateway`]).
pub fn tokens_folder() -> Result<PathBuf, String> {
    private(folder()?.join("tokens"))
}

fn read_file<T: DeserializeOwned>(path: &std::path::Path) -> Result<Option<T>, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|error| format!("Could not read {}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Could not read {}: {error}", path.display())),
    }
}

/// Only this user can read it, as every file here.
pub fn write_private(path: &std::path::Path, value: &Value) -> Result<(), String> {
    write_file(path, value)
}

fn write_file<T: Serialize>(path: &std::path::Path, value: &T) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    atomic_write(path, &bytes)
}

fn lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn read() -> Result<Saved, String> {
    Ok(read_file(&main_file()?)?.unwrap_or_default())
}

/// Read, change and write in one step. Nothing is written when `change` fails.
/// A file that is there and cannot be read is an error: written over, it would
/// lose every connector.
pub fn change<T>(change: impl FnOnce(&mut Saved) -> Result<T, String>) -> Result<T, String> {
    let _lock = lock();
    let mut saved = read()?;
    let answer = change(&mut saved)?;
    write_file(&main_file()?, &saved)?;
    touch();
    Ok(answer)
}

/// Told after every change, so that the open chats follow it.
pub fn changes() -> &'static tokio::sync::watch::Sender<u64> {
    static CHANGES: OnceLock<tokio::sync::watch::Sender<u64>> = OnceLock::new();
    CHANGES.get_or_init(|| tokio::sync::watch::channel(0).0)
}

/// Something changed in what the chats have.
pub fn touch() {
    changes().send_modify(|count| *count += 1);
}

/// The last change that every open chat has followed.
static FOLLOWED: AtomicU64 = AtomicU64::new(0);

/// Every open chat follows the changes up to this one.
pub fn followed(change: u64) {
    FOLLOWED.fetch_max(change, Ordering::Relaxed);
}

pub fn is_followed() -> bool {
    *changes().borrow() == FOLLOWED.load(Ordering::Relaxed)
}

/// Note how the last connection went, when that is news.
pub fn note_state(id: &str, state: State, problem: Option<String>) {
    // One that is signed out already goes on saying how it came to be.
    let known = |connector: &Connector| state == State::SignedOut && problem.is_none() && connector.state == state;
    let news = |connector: &Connector| !known(connector) && (connector.state != state || connector.problem != problem);
    if !read().is_ok_and(|saved| saved.find(id).is_some_and(news)) {
        return;
    }
    let noted = change(|saved| {
        // The last call before the user signed out can end after it.
        if state == State::Connected && secrets(id)?.signed_out {
            return Ok(());
        }
        let connector = saved.find_mut(id)?;
        connector.state = state;
        connector.problem = problem;
        Ok(())
    });
    if let Err(error) = noted {
        tracing::warn!(%id, %error, "Could not save the state of a connector");
    }
}

pub fn secrets(id: &str) -> Result<Secrets, String> {
    Ok(read_file(&secrets_file(id)?)?.unwrap_or_default())
}

pub fn save_secrets(id: &str, secrets: &Secrets) -> Result<(), String> {
    write_file(&secrets_file(id)?, secrets)
}

pub fn app(key: &str) -> Option<App> {
    read_file(&secrets_file(&format!("app-{key}")).ok()?).ok().flatten()
}

pub fn save_app(key: &str, app: &App) -> Result<(), String> {
    write_file(&secrets_file(&format!("app-{key}"))?, app)
}

pub fn tools(id: &str) -> Option<Tools> {
    read_file(&folder().ok()?.join("tools").join(format!("{id}.json"))).ok().flatten()
}

/// Save the tools. The open chats follow when there are others than before.
pub fn save_tools(id: &str, read: &Tools) -> Result<(), String> {
    let news = tools(id).is_none_or(|before| before.names() != read.names());
    write_file(&folder()?.join("tools").join(format!("{id}.json")), read)?;
    if news {
        touch();
    }
    Ok(())
}

/// Remove a connector and everything kept for it.
pub fn remove(id: &str) -> Result<(), String> {
    change(|saved| {
        let before = saved.connectors.len();
        saved.connectors.retain(|connector| connector.id != id);
        if saved.connectors.len() == before { Err(gone()) } else { Ok(()) }
    })?;
    remove_files(id)
}

/// Remove the sign-in and the tools of a connector.
pub fn remove_files(id: &str) -> Result<(), String> {
    for file in [secrets_file(id)?, folder()?.join("tools").join(format!("{id}.json"))] {
        match std::fs::remove_file(&file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.to_string()),
            _ => {}
        }
    }
    Ok(())
}

/// An account was removed: what was kept for it goes with it.
pub fn forget_account(provider: &str, profile: &str) {
    let account = Account::new(provider, Some(profile));
    let forgotten = change(|saved| {
        for connector in &mut saved.connectors {
            connector.reach.forget(&account);
        }
        for reach in saved.built_in.values_mut() {
            reach.forget(&account);
        }
        saved.own.retain(|own| own.provider != provider || own.profile.as_deref() != Some(profile));
        Ok(())
    });
    if let Err(error) = forgotten {
        tracing::warn!(%provider, %error, "Could not forget the connectors of a removed account");
    }
}

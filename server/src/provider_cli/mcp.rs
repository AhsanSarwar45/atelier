//! The MCP servers a provider loads, and what can be done with them.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use futures::future::BoxFuture;
use serde::Serialize;
use serde_json::{json, Map, Value};

use super::site::Site;
use super::Support;
use crate::workbench::provider_settings::load_json;

pub trait Mcp: Send + Sync {
    /// Where a server can be added to an account or a project, the usual place
    /// first.
    fn places(&self, project: bool) -> &'static [McpPlace];
    /// Every server a chat there loads. May run the provider's program and
    /// wait for it.
    fn list(&self, site: &Site) -> Result<Vec<Server>, String>;
    /// The servers someone added there, read from files only. Whether the user
    /// is signed in to one is given where a file tells it.
    fn defined(&self, site: &Site) -> Result<Vec<Server>, String>;
    /// Fills in the sign-ins that no file tells, by asking the provider's
    /// program.
    fn ask_sign_ins(&self, _: &Site, _: &mut [Server]) {}
    /// Every server the account itself brings to a chat there, read from files
    /// only: its own, those of its plugins and those of its sign-in, and not
    /// the repository's. In a project, one that is switched off for the
    /// project is off here. Sign-ins are given as in `defined`.
    fn brought(&self, site: &Site) -> Result<Vec<Server>, String>;
    /// The `_meta` that makes one chat start without these servers, whatever
    /// the provider's files say. None when one of them cannot be left out.
    fn leave_out(&self, servers: &[Server]) -> Option<Value>;
    fn add(&self, site: &Site, source: &str, id: &str, config: &Map<String, Value>) -> Result<(), String>;
    fn remove(&self, site: &Site, source: &str, id: &str) -> Result<(), String>;
    /// Switches a server on or off without removing it.
    fn switch(&self, site: &Site, source: &str, id: &str, on: bool) -> Result<(), String>;
    /// Whether a project's setting for a server from `source` is kept in the
    /// account, not in the project's files that every account reads.
    fn in_account(&self, source: &str) -> bool;
    /// Something changed which servers are loaded: forgets what was kept.
    fn changed(&self);
    /// Signing in to a server from Atelier.
    fn sign_in(&self) -> Support<McpSignIn>;
}

/// An MCP server of Atelier's that a chat's agent reaches over HTTP
/// (`crate::connectors::gateway`).
#[derive(Clone, Debug)]
pub struct ServedServer {
    pub name: String,
    pub url: String,
    /// What the agent signs each request with, as a bearer token.
    pub token: String,
    /// The same as the headers of a request, in a file only the user reads.
    pub token_file: PathBuf,
}

/// How an agent is told of those servers when a chat is opened.
pub enum Served {
    /// In the request itself, as ACP says.
    Request,
    /// In the `_meta` of the request.
    Meta(fn(&[ServedServer]) -> Value),
}

pub enum McpSignIn {
    /// A command of the provider's does it. The browser calls back to it.
    Command(&'static dyn SignInCommand),
    /// The page gives the user a code to enter in Atelier.
    Code(&'static dyn SignInByCode),
}

pub trait SignInByCode: Send + Sync {
    fn start<'a>(&'a self, site: &'a Site, id: &'a str) -> BoxFuture<'a, Result<Box<dyn AwaitsCode>, String>>;
    fn sign_out<'a>(&'a self, site: &'a Site, id: &'a str) -> BoxFuture<'a, Result<(), String>>;
}

/// A sign-in that was started.
pub trait AwaitsCode: Send + Sync {
    /// The address to sign in at.
    fn page(&self) -> &str;
    fn enter<'a>(&'a self, code: &'a str) -> BoxFuture<'a, Result<(), CodeError>>;
    /// Ends what runs for it, after a sign-in or without one.
    fn close(self: Box<Self>) -> BoxFuture<'static, ()>;
}

/// Why a code did not sign in, as a sentence for the user.
#[derive(Debug, Eq, PartialEq)]
pub enum CodeError {
    /// Another code can be entered.
    Refused(String),
    /// It has to be started again.
    Over(String),
}

/// Signing in to an MCP server with a command that asks for a terminal.
pub trait SignInCommand: Send + Sync {
    /// The words before the server's name that sign in, or sign out.
    fn verb(&self, out: bool) -> &'static [&'static str];
    /// Arguments before those words, for this run only, with which the command
    /// accepts a project's server that nobody approved in a terminal. The
    /// provider's chats in Atelier load such a server without asking.
    fn approving(&self, site: &Site, id: &str) -> Vec<String>;
    /// The names the server may go by, in the order to try them. An error when
    /// `id` is no server's name.
    fn names(&self, site: &Site, id: &str) -> Result<Vec<String>, String>;
    /// Whether a line the command printed says it knows no such server.
    fn unknown(&self, said: &str) -> bool;
    /// The error for the user after every name was unknown. `said` is what
    /// the command said to the first.
    fn refused(&self, site: &Site, id: &str, said: String) -> String;
}

/// A place a server can be defined in.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct McpPlace {
    /// The adapter's own word for it.
    pub source: &'static str,
    pub label: &'static str,
}

/// What the user can do with a listed server.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Switch,
    SignIn,
    SignOut,
    Remove,
}

/// Whether a remote server's sign-in is usable, as the
/// provider's own credential store says.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Auth {
    SignedIn,
    NotSignedIn,
    Expired,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub id: String,
    /// The name shown for it.
    pub name: String,
    /// One of the adapter's own words for where a server comes from.
    pub source: &'static str,
    /// Where it comes from, as the user reads it.
    pub from: String,
    /// What the user can do with it here.
    pub actions: Vec<Action>,
    /// How it is connected, when that is not from this computer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<&'static str>,
    /// The file the entry is in.
    pub path: PathBuf,
    pub enabled: bool,
    /// For a server the provider asks about before it starts it: `approved`,
    /// `pending` or `rejected`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<&'static str>,
    /// `stdio`, `http`, `sse` or `ws`.
    pub transport: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<Map<String, Value>>,
    /// Remote servers only: whether the CLI holds a usable sign-in for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<Auth>,
    /// The entry exactly as the file holds it.
    pub config: Value,
    /// What the catalogue knows about this server, matched by what starts it
    /// (bw-6ecp.16). A settings file holds a command line and nothing else, so
    /// without this a row can only say `npx -y @modelcontextprotocol/…`, which
    /// tells the user nothing about what the server is for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// For a plugin's server: the plugin it comes with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    /// Where the catalogue says it is published, for its page's README.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// The entry that runs in its place, because it starts the same server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<String>,
    /// Why the provider does not load it, when it does not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_loaded: Option<&'static str>,
}

impl Server {
    /// An entry of the `mcpServers` format most providers share, switched on
    /// and with no actions yet.
    pub fn of_entry(id: &str, place: McpPlace, path: &Path, config: &Value) -> Self {
        let transport = match config.get("type").and_then(Value::as_str) {
            Some("http") | Some("streamable-http") => "http",
            Some("sse") => "sse",
            Some("ws") => "ws",
            Some("stdio") => "stdio",
            _ if config.get("url").is_some() => "http",
            _ => "stdio",
        };
        Self {
            id: id.to_string(),
            name: id.to_string(),
            source: place.source,
            from: place.label.to_string(),
            actions: Vec::new(),
            via: None,
            path: path.to_path_buf(),
            enabled: true,
            approval: None,
            transport: transport.into(),
            command: text(config, "command"),
            args: strings(config.get("args")),
            url: text(config, "url"),
            env: config.get("env").and_then(Value::as_object).cloned(),
            headers: config.get("headers").and_then(Value::as_object).cloned(),
            auth: None,
            config: config.clone(),
            title: None,
            description: None,
            icon: None,
            plugin: None,
            repository: None,
            duplicate_of: None,
            not_loaded: None,
        }
    }

    /// Whether a chat's agent starts it. An agent that no terminal shows has
    /// nobody to ask, and starts a server that waits for an approval.
    pub fn starts_in_a_chat(&self) -> bool {
        (self.enabled || self.approval == Some("pending")) && self.not_loaded.is_none()
    }

    pub fn is_remote(&self) -> bool {
        self.transport != "stdio"
    }

    /// Offers to sign in or out, by what `auth` says. A server on this
    /// computer or one that is not loaded has no sign-in.
    pub fn offer_sign_in(&mut self) {
        if self.is_remote() && self.not_loaded.is_none() {
            self.actions.push(if self.auth == Some(Auth::SignedIn) { Action::SignOut } else { Action::SignIn });
        }
    }
}

/// The error for a place `places` does not name.
pub fn unknown_place(places: &[McpPlace], site: &Site, source: &str) -> String {
    let known = places.iter().map(|place| place.source).collect::<Vec<_>>().join(" or ");
    let what = if site.project().is_some() { "a project" } else { "an account" };
    format!("{what} has no {source} servers; use source {known}")
}

/// The error for a server its file does not define.
pub fn not_defined(path: &Path, id: &str) -> String {
    format!("{} has no server called {id}", path.display())
}

/// The error for removing a server that comes with a plugin.
pub fn comes_with_a_plugin(id: &str) -> String {
    format!("{id} comes with a plugin; switch the plugin off on the Plugins tab")
}

/// A plugin's server definitions: its `.mcp.json` (bare, or under
/// `mcpServers`), and `mcpServers` in its manifest, inline or as a
/// file. `manifests` are where a manifest may be, the usual place first.
pub fn plugin_server_files(dir: &Path, manifests: &[&str]) -> Vec<(PathBuf, Value)> {
    let unwrap = |value: Map<String, Value>| match value.get("mcpServers") {
        Some(inner) => inner.clone(),
        None => Value::Object(value),
    };
    let mut out = Vec::new();
    let mcp_json = dir.join(".mcp.json");
    if let Ok(value) = load_json(&mcp_json) {
        out.push((mcp_json, unwrap(value)));
    }
    let manifest_path = manifests.iter().map(|manifest| dir.join(manifest)).find(|path| path.is_file());
    if let Some((manifest_path, manifest)) = manifest_path.and_then(|path| load_json(&path).ok().map(|manifest| (path, manifest))) {
        match manifest.get("mcpServers") {
            Some(Value::Object(inline)) => out.push((manifest_path, Value::Object(inline.clone()))),
            Some(Value::String(relative)) => {
                let file = dir.join(relative.trim_start_matches("./"));
                if let Ok(value) = load_json(&file) {
                    out.push((file, unwrap(value)));
                }
            }
            _ => {}
        }
    }
    out
}

/// A plugin's configuration with the variables that stand for its folder
/// replaced by the folder itself.
pub fn with_plugin_root(config: &Value, dir: &Path, variables: &[&str]) -> Value {
    match config {
        Value::String(text) => {
            Value::String(variables.iter().fold(text.clone(), |text, variable| text.replace(variable, &dir.to_string_lossy())))
        }
        Value::Array(items) => Value::Array(items.iter().map(|item| with_plugin_root(item, dir, variables)).collect()),
        Value::Object(map) => {
            Value::Object(map.iter().map(|(key, item)| (key.clone(), with_plugin_root(item, dir, variables))).collect())
        }
        other => other.clone(),
    }
}

pub fn check_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
    {
        return Err("a server id is letters, digits, dots, dashes and underscores".into());
    }
    Ok(())
}

pub fn object_at<'a>(
    object: &'a mut Map<String, Value>,
    key: &str,
) -> Result<&'a mut Map<String, Value>, String> {
    if !object.get(key).is_some_and(Value::is_object) {
        if object.get(key).is_some_and(|value| !value.is_null()) {
            return Err(format!(
                "\"{key}\" is not an object, so the file was left alone"
            ));
        }
        object.insert(key.to_string(), Value::Object(Map::new()));
    }
    object
        .get_mut(key)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| format!("\"{key}\" could not be created"))
}

pub fn list_insert(object: &mut Map<String, Value>, key: &str, id: &str) {
    let list = object.entry(key).or_insert_with(|| json!([]));
    if !list.is_array() {
        *list = json!([]);
    }
    if let Some(list) = list.as_array_mut() {
        if !list.iter().any(|name| name == id) {
            list.push(json!(id));
        }
    }
}

pub fn list_remove(object: &mut Map<String, Value>, key: &str, id: &str) {
    if let Some(list) = object.get_mut(key).and_then(Value::as_array_mut) {
        list.retain(|name| name != id);
    }
}

pub fn entries(value: Option<&Value>) -> impl Iterator<Item = (&str, &Value)> {
    value
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|map| map.iter())
        .filter(|(_, config)| config.is_object())
        .map(|(id, config)| (id.as_str(), config))
}

pub fn names(value: Option<&Value>) -> Vec<String> {
    strings(value).unwrap_or_default()
}

pub fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    value.and_then(Value::as_array).map(|items| {
        items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    })
}

pub fn text(config: &Value, key: &str) -> Option<String> {
    config.get(key).and_then(Value::as_str).map(str::to_string)
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0)
}

/// A file read for its shape only; missing or unreadable counts as empty, and
/// nothing of what it holds is logged.
pub fn read_credentials(path: &Path) -> Map<String, Value> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

pub fn filled(value: Option<&Value>) -> bool {
    value.and_then(Value::as_str).is_some_and(|s| !s.is_empty())
}

pub fn epoch_ms(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_f64).map(|ms| ms.max(0.0) as u64)
}

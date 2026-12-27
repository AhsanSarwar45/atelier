//! MCP servers per account and per project, read from and written into the
//! files the provider CLIs themselves read.
//!
//! Neither CLI gives a machine-readable list worth trusting — `claude mcp
//! list` health-checks every server and prints prose, `codex mcp list --json`
//! answers for one `CODEX_HOME` and needs a process per account — so this
//! reads the files directly and writes them the way a settings write does:
//! the whole document parsed, one entry changed, a backup kept, the file
//! replaced atomically.
//!
//! ## Where Claude Code keeps things (2.1.289, read from the docs and the binary)
//!
//! - user servers: `<cfg>/.claude.json` top-level `mcpServers`;
//! - local servers: `<cfg>/.claude.json` `projects[<path>].mcpServers`;
//! - project servers: `<project>/.mcp.json` `mcpServers`;
//! - a user or local server switched off for one project:
//!   `projects[<path>].disabledMcpServers` in `.claude.json`, which is what
//!   `/mcp` toggles;
//! - approval of `.mcp.json` servers: `enabledMcpjsonServers`,
//!   `disabledMcpjsonServers` and `enableAllProjectMcpServers` in the settings
//!   files. The interactive dialog writes its answer to
//!   `.claude/settings.local.json`, so that is where a toggle here goes too.
//!   Since 2.1.289 an approval in the checkout's own settings files counts
//!   only when the account's `.claude.json` has `hasTrustDialogAccepted` for
//!   the folder (a worktree inside it counts as the folder). A server that is
//!   not approved is *pending*, and a chat does not load it, so `enabled` for
//!   a project server means "approved", and a toggle on also trusts the
//!   folder for that account.
//! - one name in more than one place: a local entry outranks a `.mcp.json`
//!   one, which outranks a user one; a project lists only the one that wins.
//!
//! ## Where Codex keeps things (0.153.4)
//!
//! `[mcp_servers.<id>]` in `<CODEX_HOME>/config.toml`, or in a trusted
//! project's `.codex/config.toml`. `enabled = false` switches one off.
//!
//! ## Where each CLI keeps a remote server's sign-in (read, never written)
//!
//! Claude Code puts its OAuth tokens in `<cfg>/.credentials.json` under
//! `mcpOAuth`, where `<cfg>` is `CLAUDE_SECURESTORAGE_CONFIG_DIR` when set and
//! the account's config directory otherwise; each entry names its server in
//! `serverName`, so it is matched by name rather than by the hashed key. Codex
//! keeps its tokens in the OS keyring (service "Codex MCP Credentials") and
//! falls back to `<CODEX_HOME>/.credentials.json`, keyed by server, with
//! `server_name` inside. When the file has no entry the keyring may still, so
//! `codex mcp list --json` is asked for its `auth_status`, on demand and with
//! a short deadline. Token values are never logged or answered.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use portable_pty::{native_pty_system, PtySize};
use std::io::Read;

use super::provider_settings::{
    self, item_to_json, load_json, load_toml, rewrite_json, rewrite_toml, set_toml, Scope,
};
use crate::provider_cli::{self, ProviderId};

/// How long a login is watched for the address it prints before the browser
/// is answered. The flow itself keeps running after that. Long enough that a
/// command failing while it starts is reported as a failure; short enough that
/// a command opening the browser itself, printing no address, is not a long wait.
const URL_WITHIN: Duration = Duration::from_secs(8);

/// How long `codex mcp list --json` is given to answer for the sign-ins the
/// file could not tell.
const CODEX_LIST_WITHIN: Duration = Duration::from_secs(5);

/// Codex treats a token due to expire this soon as already expired.
const CODEX_EXPIRY_SLACK_MS: u64 = 30_000;

/// The file a server is defined in.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// The account's own file: `.claude.json` top level or `config.toml`.
    User,
    /// The project's shared file: `.mcp.json` or `.codex/config.toml`.
    Project,
    /// Claude's `.claude.json` entry for one project path.
    Local,
    /// Bundled with a plugin the account loads, in the plugin's own
    /// `.mcp.json` or manifest. Claude names it `plugin:<plugin>:<id>`; Codex
    /// keeps the name the plugin gives it.
    Plugin,
    /// A connector the claude.ai account brings, named `claude.ai <Name>`.
    Connector,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::User => "user",
            Source::Project => "project",
            Source::Local => "local",
            Source::Plugin => "plugin",
            Source::Connector => "connector",
        }
    }
}

/// One account's files, as the registry resolves them. `claude_json` is where
/// this account's `.claude.json` is: inside the config directory for a created
/// profile, `~/.claude.json` for the system account when no `CLAUDE_CONFIG_DIR`
/// is set, because that is where Claude itself looks.
#[derive(Clone, Debug)]
pub struct Account {
    pub dir: PathBuf,
    pub claude_json: PathBuf,
    /// True for the system account, which a spawned CLI must be left to find
    /// on its own rather than pointed at by environment.
    pub system: bool,
}

/// Whether a remote server's sign-in is usable, as the CLI's own credential
/// store says.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Auth {
    SignedIn,
    NotSignedIn,
    Expired,
}

/// Answers a Codex account's `codex mcp list --json` as server id to
/// `auth_status`, or `None` when the command could not be run. Injectable so
/// tests need no `codex` program.
pub type CodexStatus<'a> = &'a dyn Fn(&Account, &Scope) -> Option<HashMap<String, String>>;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub id: String,
    pub source: Source,
    /// The file the entry is in.
    pub path: PathBuf,
    pub enabled: bool,
    /// Claude project servers only: `approved`, `pending` or `rejected`.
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
    /// For a plugin's server Claude does not start because another entry
    /// starts the same thing (same URL, or same command and arguments): that
    /// entry's name. Claude keeps a server configured by hand, then the first
    /// plugin's, and drops the rest under their own names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<String>,
    /// For a plugin's server: Claude does not load it under any name, because
    /// a claude.ai connector at the same address takes its place. Known once
    /// `claude mcp list` has been read for this account.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub not_loaded: bool,
}

impl Server {
    /// Wears the catalogue's name, line and icon, when the catalogue has a
    /// record of what starts this server.
    fn named(mut self) -> Self {
        let args = self.args.clone().unwrap_or_default();
        if let Some(entry) =
            super::mcp_catalogue::identify(self.command.as_deref(), &args, self.url.as_deref())
        {
            self.title = Some(entry.title.clone());
            if !entry.description.is_empty() {
                self.description = Some(entry.description.clone());
            }
            self.icon = entry.icon.clone();
            self.repository = entry.repository.clone();
        }
        self
    }
}

/// A server one of this provider's OTHER accounts defines.
///
/// Each account keeps its own servers — the system account in `~/.claude.json`
/// or the directory the server booted with, every other in its own profile
/// directory — and a chat is launched pointed at the account's directory, so
/// the agent loads that account's servers and no others. That is consistent,
/// but it is invisible: a server added on one account simply is not there on
/// the next, with nothing on the screen to say where it went (bw-6ecp.2). So
/// the panel names them, and offers to put one where it is wanted.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Elsewhere {
    /// The account it is defined on.
    pub account: String,
    /// That account's name, as the picker shows it.
    pub account_name: String,
    pub server: Server,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub servers: Vec<Server>,
    /// Servers the other accounts of this provider define, which this account's
    /// agents do not load. Empty for a project scope, where the account is not
    /// what decides.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elsewhere: Vec<Elsewhere>,
}

/// What a login or logout answered with once it was under way.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    pub started: bool,
    /// The first `https://` address the command printed, when it printed one
    /// in time: the page to finish signing in on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Every server this scope of this provider can see.
pub fn list(provider: &str, scope: &Scope, account: &Account) -> Result<Listing, String> {
    // Unit tests hand in their own answer through `list_with`, so none of
    // them runs the real program.
    #[cfg(not(test))]
    let status: CodexStatus = &codex_status_by_cli;
    #[cfg(test)]
    let status: CodexStatus = &|_, _| None;
    list_with(provider, scope, account, status)
}

/// `list`, with the Codex CLI step supplied.
pub fn list_with(
    provider: &str,
    scope: &Scope,
    account: &Account,
    status: CodexStatus,
) -> Result<Listing, String> {
    check(provider, scope)?;
    let mut servers = match (provider, scope) {
        ("claude", Scope::Account { .. }) => {
            let mut servers = claude_user(account)?;
            servers.extend(claude_bundled(account, None)?);
            servers
        }
        ("claude", Scope::Project { path }) => {
            let mut servers = claude_project(account, path)?;
            servers.extend(claude_bundled(account, Some(path))?);
            servers
        }
        ("codex", Scope::Account { .. }) => {
            let mut servers = codex_file(&account.dir.join("config.toml"), Source::User)?;
            for server in codex_bundled(account)? {
                // A server of the account's own by the same name is the one Codex starts.
                if !servers.iter().any(|s| s.id == server.id) {
                    servers.push(server);
                }
            }
            servers
        }
        ("codex", Scope::Project { path }) => {
            codex_file(&path.join(".codex/config.toml"), Source::Project)?
        }
        _ => unreachable!("checked above"),
    };
    match provider {
        "claude" => {
            let store = claude_credentials(account);
            // A connector signs in on claude.ai, so its state was read with it.
            for server in servers
                .iter_mut()
                .filter(|s| s.transport != "stdio" && s.source != Source::Connector)
            {
                server.auth = Some(claude_auth(&store, &server.id));
            }
            mark_shared(&mut servers);
            let project = match scope {
                Scope::Project { path } => Some(path.as_path()),
                Scope::Account { .. } => None,
            };
            if let Some(loaded) = claude_loaded(account, project) {
                apply_loaded(&mut servers, &loaded);
            }
        }
        _ => {
            let store = codex_credentials(account);
            let mut asked = None;
            for server in servers.iter_mut().filter(|s| s.transport != "stdio") {
                server.auth = Some(match codex_auth(&store, &server.id) {
                    Some(auth) => auth,
                    None => {
                        let answers = asked.get_or_insert_with(|| status(account, scope));
                        match answers
                            .as_ref()
                            .and_then(|by_id| by_id.get(&server.id))
                            .map(String::as_str)
                        {
                            Some("o_auth") => Auth::SignedIn,
                            _ => Auth::NotSignedIn,
                        }
                    }
                });
            }
        }
    }
    Ok(Listing {
        servers: servers.into_iter().map(Server::named).collect(),
        elsewhere: Vec::new(),
    })
}

/// What Claude tells servers apart by: the address of a remote one, the
/// command and arguments of a local one.
fn same_server_key(server: &Server) -> Option<String> {
    if let Some(url) = server.url.as_deref().filter(|u| !u.is_empty()) {
        return Some(format!("url:{}", url.trim_end_matches('/')));
    }
    let command = server.command.as_deref().filter(|c| !c.is_empty())?;
    Some(format!("command:{command}\u{0}{}", server.args.clone().unwrap_or_default().join("\u{0}")))
}

/// Marks each plugin server Claude drops as a copy of another entry, and
/// gives every copy the sign-in the group holds: Claude runs one of them, and
/// which plugin's copy that is follows the order it loads plugins in.
fn mark_shared(servers: &mut [Server]) {
    let mut first: HashMap<String, String> = HashMap::new();
    // Servers configured by hand come first, whatever their place in the list.
    let order: Vec<usize> = (0..servers.len())
        .filter(|&i| servers[i].source != Source::Plugin)
        .chain((0..servers.len()).filter(|&i| servers[i].source == Source::Plugin))
        .collect();
    for i in order {
        if servers[i].source == Source::Connector || (servers[i].source != Source::Plugin && !servers[i].enabled) {
            continue;
        }
        let Some(key) = same_server_key(&servers[i]) else { continue };
        match first.get(&key) {
            Some(kept) if servers[i].source == Source::Plugin => servers[i].duplicate_of = Some(kept.clone()),
            Some(_) => {}
            None => {
                first.insert(key, servers[i].id.clone());
            }
        }
    }
    let mut signed_in: HashMap<String, Auth> = HashMap::new();
    for server in servers.iter() {
        if let (Some(key), Some(Auth::SignedIn)) = (same_server_key(server), server.auth) {
            signed_in.insert(key, Auth::SignedIn);
        }
    }
    for server in servers.iter_mut().filter(|s| s.source == Source::Plugin && s.auth.is_some()) {
        if let Some(auth) = same_server_key(server).and_then(|key| signed_in.get(&key).copied()) {
            server.auth = Some(auth);
        }
    }
}

/// How long what `claude mcp list` answered is used before it is read again.
/// Reading it starts every server to check its health, so it is not done on
/// every look at the list.
const CLAUDE_LOADED_KEPT: Duration = Duration::from_secs(10 * 60);

/// How long `claude mcp list` may run in the background.
const CLAUDE_LIST_WITHIN: Duration = Duration::from_secs(90);

type LoadedCache = HashMap<(PathBuf, Option<PathBuf>), (std::time::Instant, Option<std::collections::HashSet<String>>)>;

fn loaded_cache() -> &'static std::sync::Mutex<LoadedCache> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<LoadedCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Reads `claude mcp list` again on the next look, after something that
/// changes which servers Claude loads.
pub fn forget_loaded() {
    loaded_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// The server names Claude loads for this account and folder, as `claude mcp
/// list` last answered; `None` until it has. A read older than
/// `CLAUDE_LOADED_KEPT` is still answered while a new one runs.
#[cfg(not(test))]
fn claude_loaded(account: &Account, project: Option<&Path>) -> Option<std::collections::HashSet<String>> {
    let key = (account.dir.clone(), project.map(Path::to_path_buf));
    let mut cache = loaded_cache().lock().unwrap_or_else(|e| e.into_inner());
    let (fresh, known) = match cache.get(&key) {
        Some((at, known)) => (at.elapsed() < CLAUDE_LOADED_KEPT, known.clone()),
        None => (false, None),
    };
    if !fresh {
        // Marked as read now, so one read runs at a time.
        cache.insert(key.clone(), (std::time::Instant::now(), known.clone()));
        let account = account.clone();
        std::thread::spawn(move || {
            let names = claude_list_names(&account, key.1.as_deref());
            let mut cache = loaded_cache().lock().unwrap_or_else(|e| e.into_inner());
            match names {
                Some(names) => {
                    cache.insert(key, (std::time::Instant::now(), Some(names)));
                }
                // A failed read is tried again on the next look.
                None => {
                    cache.remove(&key);
                }
            }
        });
    }
    known
}

#[cfg(test)]
fn claude_loaded(_: &Account, _: Option<&Path>) -> Option<std::collections::HashSet<String>> {
    None
}

/// Runs `claude mcp list` the way a chat of this account in this folder
/// would load its servers, and answers the names it printed.
#[cfg(not(test))]
fn claude_list_names(account: &Account, project: Option<&Path>) -> Option<std::collections::HashSet<String>> {
    let program = crate::provider_cli::installed_at(&crate::provider_cli::adapters::claude::Claude)?;
    let mut command = std::process::Command::new(program);
    command.args(["mcp", "list"]);
    match project {
        Some(path) => {
            command.current_dir(path);
        }
        None => {
            command.current_dir(super::profiles::account_folder());
        }
    }
    if !account.system {
        if let Some(variable) = super::profiles::variable("claude") {
            command.env(variable, &account.dir);
        }
    }
    command
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::BufReader::new(stdout), &mut out);
        out
    });
    let deadline = std::time::Instant::now() + CLAUDE_LIST_WITHIN;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let out = reader.join().ok()?;
    Some(listed_names(&String::from_utf8_lossy(&out)))
}

/// The names in `claude mcp list`'s lines, `NAME: TARGET - STATUS`. A name
/// may hold colons (`plugin:design:slack`) but not a colon and a space.
fn listed_names(text: &str) -> std::collections::HashSet<String> {
    text.lines()
        .filter(|line| line.contains(" - "))
        .filter_map(|line| line.split_once(": ").map(|(name, _)| name.trim().to_string()))
        .filter(|name| !name.is_empty())
        .collect()
}

/// Corrects the copies `mark_shared` guessed by what Claude loaded: of a
/// group of plugin servers that start the same thing, the one Claude listed
/// is kept and the rest are its duplicates; a group Claude listed none of is
/// not loaded at all, a claude.ai connector standing in for it.
fn apply_loaded(servers: &mut [Server], loaded: &std::collections::HashSet<String>) {
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, server) in servers.iter().enumerate() {
        if server.source != Source::Plugin || !server.enabled {
            continue;
        }
        if let Some(key) = same_server_key(server) {
            groups.entry(key).or_default().push(i);
        }
    }
    for members in groups.values() {
        let kept = members.iter().find(|&&i| loaded.contains(&servers[i].id)).copied();
        match kept {
            Some(kept) => {
                let name = servers[kept].id.clone();
                for &i in members {
                    servers[i].not_loaded = false;
                    servers[i].duplicate_of = (i != kept).then(|| name.clone());
                }
            }
            // A server configured by hand keeps it: `mark_shared` said so.
            None if members.iter().all(|&i| {
                servers[i].duplicate_of.as_deref().is_none_or(|of| of.starts_with("plugin:"))
            }) =>
            {
                for &i in members {
                    servers[i].duplicate_of = None;
                    servers[i].not_loaded = true;
                }
            }
            None => {}
        }
    }
}

/// The names to sign in under for `id`, in order: its own, then every other
/// entry that starts the same server, since Claude knows only the one it kept.
fn sign_in_names(provider: &str, scope: &Scope, account: &Account, id: &str) -> Vec<String> {
    let mut names = vec![id.to_string()];
    if provider != "claude" {
        return names;
    }
    let Ok(listing) = list(provider, scope, account) else { return names };
    let Some(key) = listing.servers.iter().find(|s| s.id == id).and_then(same_server_key) else {
        return names;
    };
    // The one Claude is thought to keep is tried first.
    let mut group: Vec<&Server> = listing
        .servers
        .iter()
        .filter(|s| s.id != id && s.source != Source::Connector && same_server_key(s).as_deref() == Some(key.as_str()))
        .collect();
    group.sort_by_key(|s| s.duplicate_of.is_some());
    names.splice(0..0, group.iter().filter(|s| s.duplicate_of.is_none()).map(|s| s.id.clone()));
    names.extend(group.iter().filter(|s| s.duplicate_of.is_some()).map(|s| s.id.clone()));
    names
}

/// Put one server into the named file and answer the scope as it now reads.
pub fn add(
    provider: &str,
    scope: &Scope,
    account: &Account,
    source: Source,
    id: &str,
    config: &Map<String, Value>,
) -> Result<Listing, String> {
    check(provider, scope)?;
    check_id(id)?;
    let has = |key: &str| {
        config
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
    };
    if !has("command") && !has("url") {
        return Err("a server needs a command to run or a url to reach".into());
    }
    let path = file_for(provider, scope, account, source)?;
    match provider {
        "claude" => {
            let mut entry = config.clone();
            if !entry.contains_key("type") {
                // Claude reads an entry with a url and no type as stdio and
                // skips it, so name the transport it plainly means.
                entry.insert(
                    "type".into(),
                    json!(if has("command") { "stdio" } else { "http" }),
                );
            }
            let entry = Value::Object(entry);
            rewrite_json(&path, |root| {
                let servers = match source {
                    Source::Local => project_entry(root, scope)?,
                    _ => root,
                };
                object_at(servers, "mcpServers")?.insert(id.to_string(), entry);
                Ok(())
            })?;
        }
        _ => {
            if let Some(unknown) = config
                .keys()
                .find(|key| !CODEX_KEYS.contains(&key.as_str()))
            {
                return Err(format!(
                    "Codex does not know the server setting \"{unknown}\""
                ));
            }
            rewrite_toml(&path, |document| {
                set_toml(
                    document.as_item_mut(),
                    &["mcp_servers", id],
                    &Value::Object(config.clone()),
                )
            })?;
        }
    }
    list(provider, scope, account)
}

/// Take one server out of the named file and answer the scope as it now reads.
pub fn remove(
    provider: &str,
    scope: &Scope,
    account: &Account,
    source: Source,
    id: &str,
) -> Result<Listing, String> {
    check(provider, scope)?;
    match source {
        Source::Plugin => {
            return Err(format!("{id} comes with a plugin; switch the plugin off on the Plugins tab"))
        }
        Source::Connector => {
            return Err(format!("{id} is a claude.ai connector; remove it in claude.ai settings"))
        }
        _ => {}
    }
    check_id(id)?;
    let path = file_for(provider, scope, account, source)?;
    let missing = || format!("{} has no server called {id}", path.display());
    match provider {
        "claude" => rewrite_json(&path, |root| {
            let servers = match source {
                Source::Local => project_entry(root, scope)?,
                _ => root,
            };
            let removed = servers
                .get_mut("mcpServers")
                .and_then(Value::as_object_mut)
                .and_then(|servers| servers.shift_remove(id));
            removed.map(|_| ()).ok_or_else(missing)
        })?,
        _ => rewrite_toml(&path, |document| {
            if !codex_has(document, id) {
                return Err(missing());
            }
            set_toml(document.as_item_mut(), &["mcp_servers", id], &Value::Null)
        })?,
    }
    list(provider, scope, account)
}

/// Switch one server on or off without removing it.
///
/// Claude has no such switch on an account: a user server is always on and
/// is only ever switched off for one project. In a project, a user or local
/// server is switched through `.claude.json`'s `disabledMcpServers` for that
/// path, and a `.mcp.json` server through the approval lists in
/// `.claude/settings.local.json`. Codex sets `enabled` on the table.
pub fn set_enabled(
    provider: &str,
    scope: &Scope,
    account: &Account,
    source: Source,
    id: &str,
    enabled: bool,
) -> Result<Listing, String> {
    check(provider, scope)?;
    if matches!(source, Source::Plugin | Source::Connector) {
        return set_bundled_enabled(provider, scope, account, source, id, enabled);
    }
    check_id(id)?;
    let path = file_for(provider, scope, account, source)?;
    let missing = || format!("{} has no server called {id}", path.display());
    match (provider, scope, source) {
        ("claude", Scope::Account { .. }, _) => {
            return Err(
                "Claude Code has no switch for a user server; it is on everywhere, and can only be switched off inside one project".into(),
            );
        }
        ("claude", Scope::Project { path: project }, Source::Project) => {
            if !list(provider, scope, account)?
                .servers
                .iter()
                .any(|server| server.source == Source::Project && server.id == id)
            {
                return Err(missing());
            }
            let local = project.join(".claude/settings.local.json");
            if enabled {
                // A rejection in a shared or account file outranks anything
                // written here, so say which file instead of writing a switch
                // that would change nothing.
                let files = provider_settings::read("claude", scope, &account.dir)?
                    .files
                    .into_iter()
                    .chain(
                        provider_settings::read(
                            "claude",
                            &Scope::Account { profile_id: None },
                            &account.dir,
                        )?
                        .files,
                    );
                for file in files {
                    if file.path != local
                        && names(file.value.get("disabledMcpjsonServers"))
                            .iter()
                            .any(|name| name == id)
                    {
                        return Err(format!(
                            "{} rejects {id} in disabledMcpjsonServers; take it out there first",
                            file.path.display()
                        ));
                    }
                }
            }
            rewrite_json(&local, |settings| {
                let (add_to, take_from) = if enabled {
                    ("enabledMcpjsonServers", "disabledMcpjsonServers")
                } else {
                    ("disabledMcpjsonServers", "enabledMcpjsonServers")
                };
                list_insert(settings, add_to, id);
                list_remove(settings, take_from, id);
                Ok(())
            })?;
            if enabled {
                // The approval above is read only from a folder this account
                // trusts, so switching a server on trusts the folder too, as
                // answering Claude's own trust prompt would.
                rewrite_json(&account.claude_json, |root| {
                    project_entry(root, scope)?
                        .insert("hasTrustDialogAccepted".into(), Value::Bool(true));
                    Ok(())
                })?;
            }
        }
        ("claude", Scope::Project { .. }, _) => {
            if source == Source::Local && !claude_has(&path, scope, id)? {
                return Err(missing());
            }
            if source == Source::User
                && !claude_has(&path, &Scope::Account { profile_id: None }, id)?
            {
                return Err(missing());
            }
            rewrite_json(&path, |root| {
                let entry = project_entry(root, scope)?;
                if enabled {
                    list_remove(entry, "disabledMcpServers", id);
                } else {
                    list_insert(entry, "disabledMcpServers", id);
                }
                Ok(())
            })?;
        }
        _ => rewrite_toml(&path, |document| {
            if !codex_has(document, id) {
                return Err(missing());
            }
            let value = if enabled { Value::Null } else { json!(false) };
            set_toml(
                document.as_item_mut(),
                &["mcp_servers", id, "enabled"],
                &value,
            )
        })?,
    }
    list(provider, scope, account)
}

/// Start `<provider> mcp login <id>` (or `logout`) for this account, in the
/// project when one is named, and answer as soon as it has printed the page to
/// open or eight seconds have passed. The command keeps running on its own:
/// an OAuth flow finishes in the browser and calls back to the command, not
/// to this server.
pub async fn login(
    provider: &str,
    scope: &Scope,
    account: &Account,
    id: &str,
    out: bool,
) -> Result<Started, String> {
    login_tracked(provider, scope, account, id, out).await.map(|(started, _)| started)
}

// A URL starts authorization. The terminal process confirms success later.
type Login = (Started, tokio::sync::oneshot::Receiver<()>);

pub(super) async fn login_tracked(
    provider: &str,
    scope: &Scope,
    account: &Account,
    id: &str,
    out: bool,
) -> Result<Login, String> {
    let program = provider_cli::program(provider_cli::find(&ProviderId::stored(provider))?)?;
    login_program(&program, provider, scope, account, id, out).await
}

pub async fn login_with(
    program: &Path,
    provider: &str,
    scope: &Scope,
    account: &Account,
    id: &str,
    out: bool,
) -> Result<Started, String> {
    login_program(program, provider, scope, account, id, out).await.map(|(started, _)| started)
}

/// `login`, run with `program`. A plugin's server that another entry also
/// starts exists to Claude under one name only, so each name the server goes
/// by is tried until Claude knows one.
async fn login_program(
    program: &Path,
    provider: &str,
    scope: &Scope,
    account: &Account,
    id: &str,
    out: bool,
) -> Result<Login, String> {
    check(provider, scope)?;
    if check_id(id).is_err() {
        check_bundled_name(id)?;
    }
    let names = sign_in_names(provider, scope, account, id);
    let mut refused = None;
    for name in &names {
        match login_once(program, provider, scope, account, name, out).await {
            Err(why) if why.contains("No MCP server named") => {
                refused.get_or_insert(why);
            }
            answer => return answer,
        }
    }
    // Claude drops a plugin's server when a claude.ai connector has the same
    // address, so every name for it is refused. Said only when the list shows
    // that is the case: any other refusal is the CLI's own, said as it is.
    Err(match refused {
        Some(_) if provider == "claude" && id.starts_with("plugin:") && known_not_loaded(scope, account, id) => format!(
            "Claude does not load {id}: a claude.ai connector at the same address takes its place. Sign in to that connector on claude.ai."
        ),
        // The CLI lists every server it knows after the refusal: too long to show.
        Some(why) => match why.split_once(" Configured servers:") {
            Some((refusal, _)) => refusal.to_string(),
            None => why,
        },
        None => format!("{provider} mcp could not sign in to {id}"),
    })
}

/// Whether the list marks `id` as a plugin server Claude does not load.
fn known_not_loaded(scope: &Scope, account: &Account, id: &str) -> bool {
    list("claude", scope, account)
        .ok()
        .and_then(|listing| listing.servers.into_iter().find(|s| s.id == id))
        .is_some_and(|server| server.not_loaded)
}

async fn login_once(
    program: &Path,
    provider: &str,
    scope: &Scope,
    account: &Account,
    id: &str,
    out: bool,
) -> Result<Login, String> {
    let verb = if out { "logout" } else { "login" };
    // On a terminal of its own: `claude mcp login` (2.1.x) refuses to sign in
    // when its input is not a valid one, so that it can ask for a pasted redirect
    // address if the browser cannot call back.
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 40,
            cols: 400,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| format!("{provider} mcp {verb} could not open a terminal: {error}"))?;
    let mut command = crate::launch::in_a_terminal(crate::launch::Purpose::Agent, program);
    command.args(["mcp", verb, id]);
    match scope {
        Scope::Project { path } => command.cwd(path),
        Scope::Account { .. } => command.cwd(super::profiles::account_folder()),
    }
    if !account.system {
        if let Some(variable) = super::profiles::variable(provider) {
            command.env(variable, &account.dir);
        }
    }
    command.env("NO_COLOR", "1");
    command.env("TERM", "xterm-256color");
    let mut child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| format!("{provider} mcp {verb} could not start: {error}"))?;
    drop(pair.slave);
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| format!("{provider} mcp {verb} could not be loaded: {error}"))?;
    let writer = pair.master.take_writer().ok();
    let (success, completed) = tokio::sync::oneshot::channel();
    let (said_send, mut heard) = tokio::sync::mpsc::unbounded_channel::<Heard>();
    // A thread of its own rather than a blocking task: it lasts as long as the
    // sign-in, and the runtime waits for its blocking tasks before it stops.
    std::thread::spawn(move || {
        // The terminal stays open until the command ends, however long the
        // browser takes: closing it would send the command a hangup, and its input
        // stays open so a prompt for a pasted address waits rather than ends.
        let _terminal = (pair.master, writer);
        let mut pending = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => pending.extend_from_slice(&chunk[..n]),
            }
            while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                // Nobody listening once the answer is given; the terminal is
                // still read so the command never blocks on a full one.
                let _ = said_send.send(Heard::Line(String::from_utf8_lossy(&line).into_owned()));
            }
        }
        if !pending.is_empty() {
            let _ = said_send.send(Heard::Line(String::from_utf8_lossy(&pending).into_owned()));
        }
        let status = child.wait().ok();
        if status.as_ref().is_some_and(|status| status.success()) {
            let _ = success.send(());
        }
        let _ = said_send.send(Heard::Ended(status));
    });
    let deadline = tokio::time::Instant::now() + URL_WITHIN;
    let mut said = Vec::new();
    let mut url = None;
    loop {
        tokio::select! {
            heard = heard.recv() => match heard {
                Some(Heard::Line(line)) => {
                    for line in super::signin::plain(&line).lines() {
                        if url.is_none() {
                            url = first_url(line);
                        }
                        said.push(line.to_string());
                    }
                    if url.is_some() {
                        break;
                    }
                }
                // The output closing is not the answer: the exit status is.
                Some(Heard::Ended(status)) => {
                    if let Some(status) = status {
                        if !status.success() {
                            // An unknown name is said first, with the known ones after it.
                            let last = said
                                .iter()
                                .find(|line| line.contains("No MCP server named"))
                                .or_else(|| said.iter().rev().find(|line| !line.trim().is_empty()));
                            return Err(match last {
                                Some(line) => format!("{provider} mcp {verb} failed: {}", line.trim()),
                                None => format!("{provider} mcp {verb} failed with exit code {}", status.exit_code()),
                            });
                        }
                    }
                    break;
                }
                None => break,
            },
            _ = tokio::time::sleep_until(deadline) => break,
        }
    }
    Ok((Started { started: true, url }, completed))
}

/// What the terminal a login runs on hands back: a line it printed, or the
/// command's end with its exit status.
enum Heard {
    Line(String),
    Ended(Option<portable_pty::ExitStatus>),
}

// ----- reading -----

fn claude_user(account: &Account) -> Result<Vec<Server>, String> {
    let root = load_json(&account.claude_json)?;
    Ok(entries(root.get("mcpServers"))
        .map(|(id, config)| {
            claude_server(id, config, Source::User, &account.claude_json, true, None)
        })
        .collect())
}

/// The servers Claude brings in without a settings entry (bw-xrffk.1): those
/// bundled with a plugin the account loads, and the claude.ai connectors. In a
/// project each can be switched off through `disabledMcpServers`, which is what
/// `/mcp` writes for them too; on an account they are always on.
fn claude_bundled(account: &Account, project: Option<&Path>) -> Result<Vec<Server>, String> {
    let root = load_json(&account.claude_json)?;
    let disabled = project
        .map(|project| {
            names(
                root.get("projects")
                    .and_then(|projects| projects.get(project_key(project)))
                    .and_then(|entry| entry.get("disabledMcpServers")),
            )
        })
        .unwrap_or_default();
    let on = |id: &str| !disabled.iter().any(|name| name == id);
    let mut servers = Vec::new();

    for (plugin, dir) in super::extensions::loaded_plugins(&account.dir, project) {
        for (file, defined) in plugin_server_files(&dir) {
            for (name, config) in entries(Some(&defined)) {
                let id = format!("plugin:{plugin}:{name}");
                if servers.iter().any(|s: &Server| s.id == id) {
                    continue;
                }
                let config = with_plugin_root(config, &dir);
                let mut server = claude_server(&id, &config, Source::Plugin, &file, on(&id), None);
                server.plugin = Some(plugin.clone());
                servers.push(server);
            }
        }
    }

    servers.sort_by(|a, b| a.id.cmp(&b.id));

    // claude.ai lists an account's connectors only to a running chat; what is
    // kept on disk is the ones that have connected and the ones waiting on a
    // sign-in.
    let waiting: Vec<String> = load_json(&account.dir.join("mcp-needs-auth-cache.json"))
        .ok()
        .map(|cache| cache.keys().cloned().collect())
        .unwrap_or_default();
    let mut connectors: Vec<String> = names(root.get("claudeAiMcpEverConnected"));
    connectors.extend(waiting.iter().cloned());
    connectors.retain(|name| name.starts_with("claude.ai "));
    connectors.sort();
    connectors.dedup();
    for id in connectors {
        let mut server = claude_server(
            &id,
            &json!({ "type": "http" }),
            Source::Connector,
            &account.claude_json,
            on(&id),
            None,
        );
        server.auth = Some(if waiting.contains(&id) {
            Auth::NotSignedIn
        } else {
            Auth::SignedIn
        });
        servers.push(server);
    }
    // Plugin servers carry a `plugin:` sign-in record of their own, so a
    // waiting one is told by the credential store, not by the cache.
    Ok(servers)
}

/// The servers that come with the Codex plugins an account has installed and
/// switched on (bw-moh1k.3). Codex keeps each server's own name, and switches
/// one off with `[plugins."<plugin>".mcp_servers.<name>] enabled = false`.
fn codex_bundled(account: &Account) -> Result<Vec<Server>, String> {
    let config = provider_settings::item_to_json(load_toml(&account.dir.join("config.toml"))?.as_item());
    let plugins = config.get("plugins");
    let mut servers: Vec<Server> = Vec::new();
    for (id, dir) in super::codex_plugins::installed_copies(&account.dir) {
        let own = plugins.and_then(|p| p.get(&id));
        if own.and_then(|o| o.get("enabled")) == Some(&Value::Bool(false)) {
            continue;
        }
        for (file, defined) in plugin_server_files(&dir) {
            for (server_name, config) in entries(Some(&defined)) {
                if servers.iter().any(|s| s.id == server_name) {
                    continue;
                }
                let on = own
                    .and_then(|o| o.get("mcp_servers"))
                    .and_then(|m| m.get(server_name))
                    .and_then(|m| m.get("enabled"))
                    != Some(&Value::Bool(false));
                let config = with_plugin_root(config, &dir);
                let mut server = claude_server(server_name, &config, Source::Plugin, &file, on, None);
                server.plugin = Some(id.clone());
                servers.push(server);
            }
        }
    }
    servers.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(servers)
}

/// The installed Codex plugin a server of this name comes with.
fn codex_plugin_of(account: &Account, server: &str) -> Option<String> {
    super::codex_plugins::installed_copies(&account.dir)
        .into_iter()
        .find(|(_, dir)| plugin_server_files(dir).iter().any(|(_, defined)| entries(Some(defined)).any(|(name, _)| name == server)))
        .map(|(id, _)| id)
}

/// A plugin's server definitions: its `.mcp.json` (bare, or under
/// `mcpServers`), and `mcpServers` in its manifest, inline or as a file.
fn plugin_server_files(dir: &Path) -> Vec<(PathBuf, Value)> {
    let unwrap = |value: Map<String, Value>| match value.get("mcpServers") {
        Some(inner) => inner.clone(),
        None => Value::Object(value),
    };
    let mut out = Vec::new();
    let mcp_json = dir.join(".mcp.json");
    if let Ok(value) = load_json(&mcp_json) {
        out.push((mcp_json, unwrap(value)));
    }
    let manifest_path = [".claude-plugin/plugin.json", ".codex-plugin/plugin.json"]
        .iter()
        .map(|m| dir.join(m))
        .find(|m| m.is_file())
        .unwrap_or_else(|| dir.join(".claude-plugin/plugin.json"));
    if let Ok(manifest) = load_json(&manifest_path) {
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

/// A plugin's command names its folder as `${CLAUDE_PLUGIN_ROOT}`; the row
/// shows the folder itself.
fn with_plugin_root(config: &Value, dir: &Path) -> Value {
    let root = dir.to_string_lossy();
    match config {
        Value::String(text) => Value::String(text.replace("${CLAUDE_PLUGIN_ROOT}", &root).replace("${PLUGIN_ROOT}", &root)),
        Value::Array(items) => Value::Array(items.iter().map(|v| with_plugin_root(v, dir)).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), with_plugin_root(v, dir)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// A plugin server's or connector's name, which carries a colon or a space no
/// settings entry may.
fn check_bundled_name(id: &str) -> Result<(), String> {
    let shaped = id.starts_with("plugin:") || id.starts_with("claude.ai ");
    if !shaped || id.chars().any(char::is_control) || id.len() > 200 {
        return Err("not a plugin server or claude.ai connector".into());
    }
    Ok(())
}

/// Switch a plugin's server or a connector on or off for one project, the way
/// `/mcp` does: by its name in that project's `disabledMcpServers`.
fn set_bundled_enabled(
    provider: &str,
    scope: &Scope,
    account: &Account,
    source: Source,
    id: &str,
    enabled: bool,
) -> Result<Listing, String> {
    if let ("codex", Scope::Account { .. }, Source::Plugin) = (provider, scope, source) {
        check_id(id)?;
        let plugin = codex_plugin_of(account, id).ok_or_else(|| format!("no installed plugin has a server called {id}"))?;
        provider_settings::rewrite_toml(&account.dir.join("config.toml"), |document| {
            let table = |item: &mut toml_edit::Item| {
                if item.is_none() {
                    let mut t = toml_edit::Table::new();
                    t.set_implicit(true);
                    *item = toml_edit::Item::Table(t);
                }
            };
            let plugins = &mut document["plugins"];
            table(plugins);
            let own = &mut plugins[plugin.as_str()];
            table(own);
            let servers = &mut own["mcp_servers"];
            table(servers);
            let entry = &mut servers[id];
            if entry.is_none() {
                *entry = toml_edit::Item::Table(toml_edit::Table::new());
            }
            entry["enabled"] = toml_edit::value(enabled);
            Ok(())
        })?;
        return list(provider, scope, account);
    }
    check_bundled_name(id)?;
    let project = match (provider, scope) {
        ("claude", Scope::Project { path }) => path,
        ("claude", Scope::Account { .. }) => {
            return Err(
                "Claude Code switches this server off only inside one project; open the project's MCP tab".into(),
            )
        }
        _ => return Err(format!("a {provider} account has no plugin servers")),
    };
    if !claude_bundled(account, Some(project))?
        .iter()
        .any(|server| server.source == source && server.id == id)
    {
        return Err(format!("this account loads no server called {id}"));
    }
    rewrite_json(&account.claude_json, |root| {
        let entry = project_entry(root, scope)?;
        if enabled {
            list_remove(entry, "disabledMcpServers", id);
        } else {
            list_insert(entry, "disabledMcpServers", id);
        }
        Ok(())
    })?;
    list(provider, scope, account)
}

fn claude_project(account: &Account, project: &Path) -> Result<Vec<Server>, String> {
    let mcp_json = project.join(".mcp.json");
    let root = load_json(&account.claude_json)?;
    let entry = root
        .get("projects")
        .and_then(|projects| projects.get(project_key(project)))
        .and_then(Value::as_object);
    let disabled = names(entry.and_then(|entry| entry.get("disabledMcpServers")));
    // Claude honors an approval written inside the checkout only once this
    // account trusts the folder; until then only the account's own files and
    // the managed ones count. A rejection counts wherever it is written.
    let trusted = is_trusted(entry);
    let repo = provider_settings::read(
        "claude",
        &Scope::Project {
            path: project.to_path_buf(),
        },
        &account.dir,
    )?
    .files
    .into_iter()
    .map(|file| file.value)
    .collect::<Vec<_>>();
    let own = provider_settings::read("claude", &Scope::Account { profile_id: None }, &account.dir)?
        .files
        .into_iter()
        .map(|file| file.value)
        .collect::<Vec<_>>();
    let rejected = repo
        .iter()
        .chain(own.iter())
        .flat_map(|value| names(value.get("disabledMcpjsonServers")))
        .collect::<Vec<_>>();
    let counted = || own.iter().chain(repo.iter().filter(|_| trusted));
    let approve_all =
        counted().any(|value| value.get("enableAllProjectMcpServers") == Some(&Value::Bool(true)));
    let approved = counted()
        .flat_map(|value| names(value.get("enabledMcpjsonServers")))
        .collect::<Vec<_>>();
    let mut servers: Vec<Server> = entries(load_json(&mcp_json)?.get("mcpServers"))
        .map(|(id, config)| {
            let approval = if rejected.iter().any(|name| name == id) {
                "rejected"
            } else if approve_all || approved.iter().any(|name| name == id) {
                "approved"
            } else {
                "pending"
            };
            claude_server(
                id,
                config,
                Source::Project,
                &mcp_json,
                approval == "approved",
                Some(approval),
            )
        })
        .collect();
    servers.extend(
        entries(entry.and_then(|entry| entry.get("mcpServers"))).map(|(id, config)| {
            claude_server(
                id,
                config,
                Source::Local,
                &account.claude_json,
                !disabled.iter().any(|name| name == id),
                None,
            )
        }),
    );
    // A local entry outranks a `.mcp.json` one of the same name, so a chat
    // here gets only the local one; list only what a chat gets.
    let local: Vec<String> = servers
        .iter()
        .filter(|server| server.source == Source::Local)
        .map(|server| server.id.clone())
        .collect();
    servers.retain(|server| server.source != Source::Project || !local.contains(&server.id));
    Ok(servers)
}

/// Whether this account's `.claude.json` entry for a folder says the folder
/// is trusted, which is what lets Claude read approvals from its settings.
fn is_trusted(entry: Option<&Map<String, Value>>) -> bool {
    entry.and_then(|entry| entry.get("hasTrustDialogAccepted")) == Some(&Value::Bool(true))
}

fn claude_server(
    id: &str,
    config: &Value,
    source: Source,
    path: &Path,
    enabled: bool,
    approval: Option<&'static str>,
) -> Server {
    let kind = config.get("type").and_then(Value::as_str);
    let transport = match kind {
        Some("http") | Some("streamable-http") => "http",
        Some("sse") => "sse",
        Some("ws") => "ws",
        Some("stdio") => "stdio",
        _ if config.get("url").is_some() => "http",
        _ => "stdio",
    };
    Server {
        id: id.to_string(),
        source,
        path: path.to_path_buf(),
        enabled,
        approval,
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
        not_loaded: false,
    }
}

fn codex_file(path: &Path, source: Source) -> Result<Vec<Server>, String> {
    let document = load_toml(path)?;
    let Some(table) = document
        .get("mcp_servers")
        .and_then(|item| item.as_table_like())
    else {
        return Ok(Vec::new());
    };
    Ok(table
        .iter()
        .map(|(id, item)| {
            let config = item_to_json(item);
            let transport = if config.get("url").is_some() {
                "http"
            } else {
                "stdio"
            };
            Server {
                id: id.to_string(),
                source,
                path: path.to_path_buf(),
                enabled: config.get("enabled") != Some(&Value::Bool(false)),
                approval: None,
                transport: transport.into(),
                command: text(&config, "command"),
                args: strings(config.get("args")),
                url: text(&config, "url"),
                env: config.get("env").and_then(Value::as_object).cloned(),
                headers: config
                    .get("http_headers")
                    .and_then(Value::as_object)
                    .cloned(),
                auth: None,
                config,
                title: None,
                description: None,
                icon: None,
                plugin: None,
                repository: None,
                duplicate_of: None,
                not_loaded: false,
            }
        })
        .collect())
}

// ----- sign-ins -----

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0)
}

/// A file read for its shape only; missing or unreadable counts as empty, and
/// nothing of what it holds is logged.
fn read_credentials(path: &Path) -> Map<String, Value> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn filled(value: Option<&Value>) -> bool {
    value.and_then(Value::as_str).is_some_and(|s| !s.is_empty())
}

fn epoch_ms(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_f64).map(|ms| ms.max(0.0) as u64)
}

/// The `mcpOAuth` entries of the account's `.credentials.json`.
fn claude_credentials(account: &Account) -> Vec<Value> {
    let dir = std::env::var_os("CLAUDE_SECURESTORAGE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| account.dir.clone());
    read_credentials(&dir.join(".credentials.json"))
        .get("mcpOAuth")
        .and_then(Value::as_object)
        .map(|entries| entries.values().cloned().collect())
        .unwrap_or_default()
}

fn claude_auth(store: &[Value], id: &str) -> Auth {
    let Some(entry) = store
        .iter()
        .find(|entry| entry.get("serverName").and_then(Value::as_str) == Some(id))
    else {
        return Auth::NotSignedIn;
    };
    if !filled(entry.get("accessToken")) {
        return Auth::NotSignedIn;
    }
    let refreshable = filled(entry.get("refreshToken"));
    match epoch_ms(entry.get("expiresAt")) {
        Some(expires_at) if !refreshable && expires_at <= now_ms() => Auth::Expired,
        _ => Auth::SignedIn,
    }
}

/// The entries of the account's `.credentials.json`, Codex's keyring fallback.
fn codex_credentials(account: &Account) -> Vec<Value> {
    read_credentials(&account.dir.join(".credentials.json"))
        .values()
        .cloned()
        .collect()
}

/// What the file says about one server, or `None` when it has no entry and
/// the keyring must be asked through the CLI.
fn codex_auth(store: &[Value], id: &str) -> Option<Auth> {
    let entry = store
        .iter()
        .find(|entry| entry.get("server_name").and_then(Value::as_str) == Some(id))?;
    if !filled(entry.get("client_id")) {
        return Some(Auth::NotSignedIn);
    }
    let due = epoch_ms(entry.get("expires_at"))
        .is_some_and(|expires_at| expires_at.saturating_sub(CODEX_EXPIRY_SLACK_MS) <= now_ms());
    Some(if due {
        if filled(entry.get("issuer")) && filled(entry.get("refresh_token")) {
            Auth::SignedIn
        } else {
            Auth::Expired
        }
    } else if filled(entry.get("access_token")) {
        Auth::SignedIn
    } else {
        Auth::NotSignedIn
    })
}

/// `codex mcp list --json` for this account, in the project when one is
/// named, as server name to `auth_status`. `None` when the program is
/// missing, fails, or is not done within `CODEX_LIST_WITHIN`.
fn codex_status_by_cli(account: &Account, scope: &Scope) -> Option<HashMap<String, String>> {
    let program = crate::provider_cli::installed_at(&crate::provider_cli::adapters::codex::Codex)?;
    let mut command = std::process::Command::new(program);
    command.args(["mcp", "list", "--json"]);
    match scope {
        Scope::Project { path } => command.current_dir(path),
        Scope::Account { .. } => command.current_dir(super::profiles::account_folder()),
    };
    if !account.system {
        if let Some(variable) = super::profiles::variable("codex") {
            command.env(variable, &account.dir);
        }
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::BufReader::new(stdout), &mut out);
        out
    });
    let deadline = std::time::Instant::now() + CODEX_LIST_WITHIN;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let out = reader.join().ok()?;
    let value = serde_json::from_slice::<Value>(&out).ok()?;
    Some(
        value
            .as_array()?
            .iter()
            .filter_map(|entry| {
                Some((
                    entry.get("name")?.as_str()?.to_string(),
                    entry.get("auth_status")?.as_str()?.to_string(),
                ))
            })
            .collect(),
    )
}

// ----- shared -----

/// The keys Codex 0.153 reads under `[mcp_servers.<id>]`. Anything else makes
/// Codex refuse its whole config at start-up, which is worse than refusing
/// here.
const CODEX_KEYS: &[&str] = &[
    "command",
    "args",
    "env",
    "cwd",
    "url",
    "bearer_token_env_var",
    "http_headers",
    "env_http_headers",
    "enabled",
    "enabled_tools",
    "disabled_tools",
    "startup_timeout_sec",
    "tool_timeout_sec",
];

fn check(provider: &str, scope: &Scope) -> Result<(), String> {
    if provider != "claude" && provider != "codex" {
        return Err("provider must be claude or codex".into());
    }
    if let Scope::Project { path } = scope {
        if !path.is_absolute() {
            return Err("projectPath must be absolute".into());
        }
    }
    Ok(())
}

fn check_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
    {
        return Err("a server id is letters, digits, dots, dashes and underscores".into());
    }
    Ok(())
}

/// The file a source points to in this scope, or why it names none.
fn file_for(
    provider: &str,
    scope: &Scope,
    account: &Account,
    source: Source,
) -> Result<PathBuf, String> {
    Ok(match (provider, scope, source) {
        ("claude", Scope::Account { .. }, Source::User) => account.claude_json.clone(),
        ("claude", Scope::Project { .. }, Source::User) => account.claude_json.clone(),
        ("claude", Scope::Project { .. }, Source::Local) => account.claude_json.clone(),
        ("claude", Scope::Project { path }, Source::Project) => path.join(".mcp.json"),
        ("codex", Scope::Account { .. }, Source::User) => account.dir.join("config.toml"),
        ("codex", Scope::Project { path }, Source::Project) => path.join(".codex/config.toml"),
        (_, Scope::Account { .. }, _) => {
            return Err(format!(
                "an account has no {} servers; use source user",
                source.name()
            ))
        }
        _ => {
            return Err(format!(
                "a {provider} project has no {} servers",
                source.name()
            ))
        }
    })
}

/// Claude keys `projects` by the path as given, so the key is the path's own
/// text with no normalizing beyond dropping a trailing slash.
fn project_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    match text.strip_suffix('/') {
        Some(stripped) if !stripped.is_empty() => stripped.to_string(),
        _ => text.into_owned(),
    }
}

fn project_entry<'a>(
    root: &'a mut Map<String, Value>,
    scope: &Scope,
) -> Result<&'a mut Map<String, Value>, String> {
    let Scope::Project { path } = scope else {
        return Err("a local server belongs to a project".into());
    };
    object_at(object_at(root, "projects")?, &project_key(path))
}

fn object_at<'a>(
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

fn list_insert(object: &mut Map<String, Value>, key: &str, id: &str) {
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

fn list_remove(object: &mut Map<String, Value>, key: &str, id: &str) {
    if let Some(list) = object.get_mut(key).and_then(Value::as_array_mut) {
        list.retain(|name| name != id);
    }
}

fn claude_has(path: &Path, scope: &Scope, id: &str) -> Result<bool, String> {
    let mut root = load_json(path)?;
    let entry = match scope {
        Scope::Project { .. } => project_entry(&mut root, scope)?,
        Scope::Account { .. } => &mut root,
    };
    Ok(entry
        .get("mcpServers")
        .and_then(Value::as_object)
        .is_some_and(|servers| servers.contains_key(id)))
}

fn codex_has(document: &toml_edit::DocumentMut, id: &str) -> bool {
    document
        .get("mcp_servers")
        .and_then(|item| item.as_table_like())
        .is_some_and(|table| table.get(id).is_some_and(|item| item.is_table_like()))
}

fn entries(value: Option<&Value>) -> impl Iterator<Item = (&str, &Value)> {
    value
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|map| map.iter())
        .filter(|(_, config)| config.is_object())
        .map(|(id, config)| (id.as_str(), config))
}

fn names(value: Option<&Value>) -> Vec<String> {
    strings(value).unwrap_or_default()
}

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    value.and_then(Value::as_array).map(|items| {
        items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    })
}

fn text(config: &Value, key: &str) -> Option<String> {
    config.get(key).and_then(Value::as_str).map(str::to_string)
}

fn first_url(line: &str) -> Option<String> {
    let start = line.find("https://")?;
    let rest = &line[start..];
    let end = rest
        .find(|c: char| {
            c.is_whitespace() || c.is_control() || c == '"' || c == '\'' || c == '>' || c == ')'
        })
        .unwrap_or(rest.len());
    let url = rest[..end].trim_end_matches(['.', ',']);
    (url.len() > "https://".len()).then(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn account_in(home: &Path) -> Account {
        Account {
            dir: home.join("claude"),
            claude_json: home.join("claude/.claude.json"),
            system: false,
        }
    }

    fn account() -> Scope {
        Scope::Account { profile_id: None }
    }

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    /// An account with a synced plugin bundling Slack (in `.mcp.json`), an
    /// installed plugin bundling a stdio server (in its manifest), an installed
    /// plugin switched off, and two claude.ai connectors, one waiting on a
    /// sign-in.
    fn account_with_plugins(home: &Path) -> Account {
        let account = account_in(home);
        let dir = &account.dir;
        let synced = dir.join("plugins/synced/bucket");
        fs::create_dir_all(synced.join("design/.claude-plugin")).unwrap();
        fs::write(
            synced.join("manifest.json"),
            json!({"plugins": [{"name": "design", "version": "1.0.0"}]}).to_string(),
        )
        .unwrap();
        fs::write(synced.join("design/.claude-plugin/plugin.json"), json!({"name": "design"}).to_string()).unwrap();
        fs::write(
            synced.join("design/.mcp.json"),
            json!({"mcpServers": {"slack": {"type": "http", "url": "https://mcp.slack.com/mcp"}}}).to_string(),
        )
        .unwrap();
        let tools = home.join("cache/tools");
        fs::create_dir_all(tools.join(".claude-plugin")).unwrap();
        fs::write(
            tools.join(".claude-plugin/plugin.json"),
            json!({"name": "tools", "mcpServers": {"grep": {"command": "${CLAUDE_PLUGIN_ROOT}/bin/grep-mcp"}}}).to_string(),
        )
        .unwrap();
        let off = home.join("cache/off");
        fs::create_dir_all(&off).unwrap();
        fs::write(off.join(".mcp.json"), json!({"hidden": {"command": "x"}}).to_string()).unwrap();
        fs::write(
            dir.join("plugins/installed_plugins.json"),
            json!({"version": 2, "plugins": {
                "tools@market": [{"scope": "user", "installPath": tools, "version": "2.0.0"}],
                "off@market": [{"scope": "user", "installPath": off, "version": "1.0.0"}]
            }})
            .to_string(),
        )
        .unwrap();
        fs::write(
            dir.join("settings.json"),
            json!({"enabledPlugins": {"tools@market": true, "off@market": false}}).to_string(),
        )
        .unwrap();
        fs::write(
            &account.claude_json,
            json!({"claudeAiMcpEverConnected": ["claude.ai Gmail", "not a connector"]}).to_string(),
        )
        .unwrap();
        fs::write(
            dir.join("mcp-needs-auth-cache.json"),
            json!({"claude.ai Canva": {"timestamp": 1}, "plugin:design:slack": {"timestamp": 1}}).to_string(),
        )
        .unwrap();
        account
    }

    #[test]
    fn native_workbench_mcp_lists_servers_that_come_with_plugins_and_claude_ai() {
        let home = tempfile::tempdir().unwrap();
        let acct = account_with_plugins(home.path());
        let listing = list("claude", &account(), &acct).unwrap();
        let ids: Vec<&str> = listing.servers.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            ["plugin:design:slack", "plugin:tools:grep", "claude.ai Canva", "claude.ai Gmail"]
        );
        let slack = &listing.servers[0];
        assert_eq!(slack.source, Source::Plugin);
        assert_eq!(slack.plugin.as_deref(), Some("design"));
        assert_eq!(slack.url.as_deref(), Some("https://mcp.slack.com/mcp"));
        assert_eq!(slack.auth, Some(Auth::NotSignedIn));
        assert!(slack.enabled);
        let grep = &listing.servers[1];
        assert_eq!(grep.transport, "stdio");
        assert_eq!(
            grep.command,
            Some(format!("{}/bin/grep-mcp", home.path().join("cache/tools").display()))
        );
        assert_eq!(grep.auth, None);
        assert_eq!(listing.servers[2].source, Source::Connector);
        assert_eq!(listing.servers[2].auth, Some(Auth::NotSignedIn));
        assert_eq!(listing.servers[3].auth, Some(Auth::SignedIn));
    }

    #[test]
    fn native_workbench_mcp_a_plugin_server_is_switched_per_project_the_way_mcp_does() {
        let home = tempfile::tempdir().unwrap();
        let acct = account_with_plugins(home.path());
        let project = home.path().join("repo");
        fs::create_dir_all(&project).unwrap();
        let scope = Scope::Project { path: project.clone() };

        let refused = set_enabled("claude", &account(), &acct, Source::Plugin, "plugin:design:slack", false);
        assert!(refused.unwrap_err().contains("only inside one project"));

        let listing =
            set_enabled("claude", &scope, &acct, Source::Plugin, "plugin:design:slack", false).unwrap();
        let slack = listing.servers.iter().find(|s| s.id == "plugin:design:slack").unwrap();
        assert!(!slack.enabled);
        let root = load_json(&acct.claude_json).unwrap();
        assert_eq!(
            root["projects"][project_key(&project)]["disabledMcpServers"],
            json!(["plugin:design:slack"])
        );
        // Off here, still on for the account and every other project.
        assert!(list("claude", &account(), &acct).unwrap().servers[0].enabled);

        set_enabled("claude", &scope, &acct, Source::Connector, "claude.ai Gmail", false).unwrap();
        let listing =
            set_enabled("claude", &scope, &acct, Source::Plugin, "plugin:design:slack", true).unwrap();
        assert!(listing.servers.iter().find(|s| s.id == "plugin:design:slack").unwrap().enabled);
        assert!(!listing.servers.iter().find(|s| s.id == "claude.ai Gmail").unwrap().enabled);
        let root = load_json(&acct.claude_json).unwrap();
        assert_eq!(
            root["projects"][project_key(&project)]["disabledMcpServers"],
            json!(["claude.ai Gmail"])
        );

        assert!(set_enabled("claude", &scope, &acct, Source::Plugin, "plugin:off:hidden", false).is_err());
        assert!(remove("claude", &scope, &acct, Source::Plugin, "plugin:design:slack")
            .unwrap_err()
            .contains("Plugins tab"));
    }

    #[test]
    fn native_workbench_mcp_a_project_switching_a_plugin_off_hides_its_servers_there() {
        let home = tempfile::tempdir().unwrap();
        let acct = account_with_plugins(home.path());
        let project = home.path().join("repo");
        fs::create_dir_all(project.join(".claude")).unwrap();
        fs::write(
            project.join(".claude/settings.json"),
            json!({"enabledPlugins": {"design@synced": false}}).to_string(),
        )
        .unwrap();
        let listing = list("claude", &Scope::Project { path: project }, &acct).unwrap();
        assert!(!listing.servers.iter().any(|s| s.id == "plugin:design:slack"));
        assert!(listing.servers.iter().any(|s| s.id == "plugin:tools:grep"));
    }

    #[test]
    fn native_workbench_services_mcp_claude_account_adds_lists_and_removes_user_servers() {
        let home = tempfile::tempdir().unwrap();
        let account_files = account_in(home.path());
        fs::create_dir_all(&account_files.dir).unwrap();
        fs::write(
            &account_files.claude_json,
            "{\n  \"oauthAccount\": {\"email\": \"a@b\"},\n  \"mcpServers\": {\"docs\": {\"type\": \"stdio\", \"command\": \"npx\", \"args\": [\"docs\"], \"env\": {\"K\": \"v\"}}}\n}\n",
        )
        .unwrap();
        let listing = list("claude", &account(), &account_files).unwrap();
        assert_eq!(listing.servers.len(), 1);
        let docs = &listing.servers[0];
        assert_eq!(docs.id, "docs");
        assert_eq!(docs.source, Source::User);
        assert_eq!(docs.transport, "stdio");
        assert_eq!(docs.command.as_deref(), Some("npx"));
        assert_eq!(docs.args, Some(vec!["docs".to_string()]));
        assert_eq!(docs.env, Some(object(json!({"K": "v"}))));
        assert!(docs.enabled && docs.approval.is_none());
        assert_eq!(docs.path, account_files.claude_json);

        let listing = add(
            "claude",
            &account(),
            &account_files,
            Source::User,
            "sentry",
            &object(json!({"url": "https://mcp.sentry.dev/mcp", "headers": {"X": "1"}})),
        )
        .unwrap();
        let sentry = listing.servers.iter().find(|s| s.id == "sentry").unwrap();
        assert_eq!(sentry.transport, "http");
        assert_eq!(
            sentry.config["type"],
            json!("http"),
            "a url with no type is named http"
        );
        assert_eq!(sentry.headers, Some(object(json!({"X": "1"}))));
        let text = fs::read_to_string(&account_files.claude_json).unwrap();
        assert!(
            text.contains("\"oauthAccount\""),
            "unrelated keys kept: {text}"
        );
        assert!(text.find("\"docs\"").unwrap() < text.find("\"sentry\"").unwrap());
        assert!(provider_settings::backup_of(&account_files.claude_json).exists());

        let error = set_enabled(
            "claude",
            &account(),
            &account_files,
            Source::User,
            "docs",
            false,
        )
        .unwrap_err();
        assert!(error.contains("no switch"), "{error}");

        let listing = remove("claude", &account(), &account_files, Source::User, "docs").unwrap();
        assert_eq!(
            listing
                .servers
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>(),
            ["sentry"]
        );
        assert!(remove("claude", &account(), &account_files, Source::User, "docs").is_err());
        assert!(add(
            "claude",
            &account(),
            &account_files,
            Source::Project,
            "x",
            &object(json!({"command": "x"}))
        )
        .is_err());
        assert!(add(
            "claude",
            &account(),
            &account_files,
            Source::User,
            "bad id",
            &object(json!({"command": "x"}))
        )
        .is_err());
        assert!(add(
            "claude",
            &account(),
            &account_files,
            Source::User,
            "noway",
            &object(json!({"args": []}))
        )
        .is_err());
        // A missing .claude.json lists nothing rather than failing.
        let empty = Account {
            dir: home.path().join("other"),
            claude_json: home.path().join("other/.claude.json"),
            system: false,
        };
        assert!(list("claude", &account(), &empty)
            .unwrap()
            .servers
            .is_empty());
    }

    #[test]
    fn claude_project_approval_counts_only_in_a_trusted_folder_and_one_name_is_one_row() {
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let account_files = account_in(home.path());
        fs::create_dir_all(&account_files.dir).unwrap();
        let scope = Scope::Project {
            path: project.path().to_path_buf(),
        };
        let key = project.path().to_string_lossy().into_owned();
        fs::write(
            project.path().join(".mcp.json"),
            r#"{"mcpServers": {"sentry": {"type": "http", "url": "https://mcp.sentry.dev/mcp"},
                "twin": {"type": "http", "url": "https://shared"}}}"#,
        )
        .unwrap();
        fs::create_dir_all(project.path().join(".claude")).unwrap();
        fs::write(
            project.path().join(".claude/settings.local.json"),
            r#"{"enableAllProjectMcpServers": true}"#,
        )
        .unwrap();
        let write_account = |trusted: bool| {
            fs::write(
                &account_files.claude_json,
                serde_json::to_string(&json!({"projects": {&key: {
                    "hasTrustDialogAccepted": trusted,
                    "mcpServers": {"twin": {"type": "http", "url": "https://mine"}}
                }}}))
                .unwrap(),
            )
            .unwrap();
        };

        // The approval sits in the checkout, which this account never trusted.
        write_account(false);
        let listing = list("claude", &scope, &account_files).unwrap();
        let sentry = listing.servers.iter().find(|s| s.id == "sentry").unwrap();
        assert_eq!(sentry.approval, Some("pending"));
        assert!(!sentry.enabled);
        // The local twin is what a chat gets, so it is the only twin listed.
        let twins: Vec<_> = listing.servers.iter().filter(|s| s.id == "twin").collect();
        assert_eq!(twins.len(), 1, "{listing:?}");
        assert_eq!(twins[0].source, Source::Local);
        assert_eq!(twins[0].url.as_deref(), Some("https://mine"));

        // Once the account trusts the folder the same file approves it.
        write_account(true);
        let listing = list("claude", &scope, &account_files).unwrap();
        let sentry = listing.servers.iter().find(|s| s.id == "sentry").unwrap();
        assert_eq!(sentry.approval, Some("approved"));
        assert!(sentry.enabled);

        // An approval in the account's own settings counts without trust.
        write_account(false);
        fs::write(
            account_files.dir.join("settings.json"),
            r#"{"enabledMcpjsonServers": ["sentry"]}"#,
        )
        .unwrap();
        let listing = list("claude", &scope, &account_files).unwrap();
        assert_eq!(
            listing.servers.iter().find(|s| s.id == "sentry").unwrap().approval,
            Some("approved")
        );
    }

    #[test]
    fn native_workbench_services_mcp_claude_project_reads_mcp_json_local_entries_and_approvals() {
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let account_files = account_in(home.path());
        fs::create_dir_all(&account_files.dir).unwrap();
        let scope = Scope::Project {
            path: project.path().to_path_buf(),
        };
        let key = project.path().to_string_lossy().into_owned();
        fs::write(
            &account_files.claude_json,
            serde_json::to_string_pretty(&json!({
                "mcpServers": {"user-one": {"type": "http", "url": "https://u"}},
                "projects": {
                    &key: {
                        "allowedTools": [],
                        "mcpServers": {"chrome": {"type": "stdio", "command": "npx"}},
                        "disabledMcpServers": ["chrome", "user-one"]
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            project.path().join(".mcp.json"),
            serde_json::to_string(&json!({"mcpServers": {
                "shared": {"type": "sse", "url": "https://s"},
                "rejected": {"command": "r"},
                "blessed": {"type": "streamable-http", "url": "https://b"}
            }}))
            .unwrap(),
        )
        .unwrap();
        fs::create_dir_all(project.path().join(".claude")).unwrap();
        fs::write(
            project.path().join(".claude/settings.json"),
            "{\"disabledMcpjsonServers\": [\"rejected\"]}",
        )
        .unwrap();
        fs::write(
            account_files.dir.join("settings.json"),
            "{\"enabledMcpjsonServers\": [\"blessed\"]}",
        )
        .unwrap();

        let listing = list("claude", &scope, &account_files).unwrap();
        let by_id = |id: &str| listing.servers.iter().find(|s| s.id == id).unwrap();
        assert_eq!(listing.servers.len(), 4, "{listing:?}");
        assert_eq!(by_id("shared").source, Source::Project);
        assert_eq!(by_id("shared").transport, "sse");
        assert_eq!(by_id("shared").approval, Some("pending"));
        assert!(
            !by_id("shared").enabled,
            "a pending server is not loaded in a chat"
        );
        assert_eq!(by_id("rejected").approval, Some("rejected"));
        assert!(!by_id("rejected").enabled);
        assert_eq!(by_id("blessed").approval, Some("approved"));
        assert_eq!(by_id("blessed").transport, "http");
        assert_eq!(by_id("shared").path, project.path().join(".mcp.json"));
        assert_eq!(by_id("chrome").source, Source::Local);
        assert!(!by_id("chrome").enabled);
        assert_eq!(by_id("chrome").path, account_files.claude_json);

        // A rejection in the shared settings.json outranks the local file, so
        // switching that server on is refused by name rather than written for
        // nothing.
        let error = set_enabled(
            "claude",
            &scope,
            &account_files,
            Source::Project,
            "rejected",
            true,
        )
        .unwrap_err();
        assert!(
            error.contains(".claude/settings.json") && error.contains("rejected"),
            "{error}"
        );
        assert!(!project.path().join(".claude/settings.local.json").exists());
        // Switching a project server writes the lists Claude's own dialog writes.
        let listing = set_enabled(
            "claude",
            &scope,
            &account_files,
            Source::Project,
            "shared",
            false,
        )
        .unwrap();
        assert!(
            !listing
                .servers
                .iter()
                .find(|s| s.id == "shared")
                .unwrap()
                .enabled
        );
        let local: Value = serde_json::from_str(
            &fs::read_to_string(project.path().join(".claude/settings.local.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(local["disabledMcpjsonServers"], json!(["shared"]));
        let listing = set_enabled(
            "claude",
            &scope,
            &account_files,
            Source::Project,
            "shared",
            true,
        )
        .unwrap();
        let shared = listing.servers.iter().find(|s| s.id == "shared").unwrap();
        assert!(shared.enabled && shared.approval == Some("approved"));
        let local: Value = serde_json::from_str(
            &fs::read_to_string(project.path().join(".claude/settings.local.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(local["disabledMcpjsonServers"], json!([]));
        assert_eq!(local["enabledMcpjsonServers"], json!(["shared"]));
        let root: Value =
            serde_json::from_str(&fs::read_to_string(&account_files.claude_json).unwrap()).unwrap();
        assert_eq!(
            root["projects"][&key]["hasTrustDialogAccepted"],
            json!(true),
            "switching on trusts the folder, or Claude ignores the approval"
        );

        // A local server is switched through .claude.json's project entry.
        let listing = set_enabled(
            "claude",
            &scope,
            &account_files,
            Source::Local,
            "chrome",
            true,
        )
        .unwrap();
        assert!(
            listing
                .servers
                .iter()
                .find(|s| s.id == "chrome")
                .unwrap()
                .enabled
        );
        let root: Value =
            serde_json::from_str(&fs::read_to_string(&account_files.claude_json).unwrap()).unwrap();
        assert_eq!(
            root["projects"][&key]["disabledMcpServers"],
            json!(["user-one"])
        );
        assert_eq!(
            root["projects"][&key]["allowedTools"],
            json!([]),
            "other project keys kept"
        );
        assert!(set_enabled(
            "claude",
            &scope,
            &account_files,
            Source::Local,
            "nope",
            true
        )
        .is_err());
        // A user server can be switched off for this one project too.
        set_enabled(
            "claude",
            &scope,
            &account_files,
            Source::User,
            "user-one",
            true,
        )
        .unwrap();
        let root: Value =
            serde_json::from_str(&fs::read_to_string(&account_files.claude_json).unwrap()).unwrap();
        assert_eq!(root["projects"][&key]["disabledMcpServers"], json!([]));

        // Adding and removing in each project file.
        let listing = add(
            "claude",
            &scope,
            &account_files,
            Source::Local,
            "local-two",
            &object(json!({"command": "two"})),
        )
        .unwrap();
        let two = listing
            .servers
            .iter()
            .find(|s| s.id == "local-two")
            .unwrap();
        assert_eq!(
            (two.source, two.transport.as_str()),
            (Source::Local, "stdio")
        );
        let root: Value =
            serde_json::from_str(&fs::read_to_string(&account_files.claude_json).unwrap()).unwrap();
        assert_eq!(
            root["projects"][&key]["mcpServers"]["local-two"]["type"],
            json!("stdio")
        );
        let listing = add(
            "claude",
            &scope,
            &account_files,
            Source::Project,
            "shared-two",
            &object(json!({"type": "http", "url": "https://t"})),
        )
        .unwrap();
        assert_eq!(
            listing
                .servers
                .iter()
                .filter(|s| s.source == Source::Project)
                .count(),
            4
        );
        let listing = remove(
            "claude",
            &scope,
            &account_files,
            Source::Project,
            "shared-two",
        )
        .unwrap();
        assert_eq!(
            listing
                .servers
                .iter()
                .filter(|s| s.source == Source::Project)
                .count(),
            3
        );
        let listing = remove("claude", &scope, &account_files, Source::Local, "chrome").unwrap();
        assert!(!listing.servers.iter().any(|s| s.id == "chrome"));
        // A user server may be added from a project too; it lands at the top level.
        add(
            "claude",
            &scope,
            &account_files,
            Source::User,
            "u",
            &object(json!({"command": "u"})),
        )
        .unwrap();
        let root: Value =
            serde_json::from_str(&fs::read_to_string(&account_files.claude_json).unwrap()).unwrap();
        assert_eq!(root["mcpServers"]["u"]["command"], json!("u"));

        // A fresh project with nothing configured lists nothing and can start a .mcp.json.
        let bare = tempfile::tempdir().unwrap();
        let bare_scope = Scope::Project {
            path: bare.path().to_path_buf(),
        };
        assert!(list("claude", &bare_scope, &account_files)
            .unwrap()
            .servers
            .is_empty());
        let listing = add(
            "claude",
            &bare_scope,
            &account_files,
            Source::Project,
            "first",
            &object(json!({"command": "f"})),
        )
        .unwrap();
        assert_eq!(listing.servers[0].approval, Some("pending"));
        assert!(bare.path().join(".mcp.json").is_file());
        assert!(list(
            "claude",
            &Scope::Project {
                path: "relative".into()
            },
            &account_files
        )
        .is_err());
    }

    #[test]
    fn native_workbench_services_mcp_codex_edits_config_toml_tables_and_keeps_comments() {
        let home = tempfile::tempdir().unwrap();
        let account_files = account_in(home.path());
        fs::create_dir_all(&account_files.dir).unwrap();
        let file = account_files.dir.join("config.toml");
        fs::write(
            &file,
            "# mine\nmodel = \"gpt-5\" # pinned\n\n[mcp_servers.linear]\nurl = \"https://mcp.linear.app/mcp\"\n\n[mcp_servers.blender]\ncommand = \"blender-mcp\"\nenabled = false\n",
        )
        .unwrap();
        let listing = list("codex", &account(), &account_files).unwrap();
        assert_eq!(listing.servers.len(), 2);
        let linear = &listing.servers[0];
        assert_eq!(
            (
                linear.id.as_str(),
                linear.transport.as_str(),
                linear.enabled
            ),
            ("linear", "http", true)
        );
        assert_eq!(linear.url.as_deref(), Some("https://mcp.linear.app/mcp"));
        assert_eq!(linear.source, Source::User);
        assert_eq!(linear.path, file);
        let blender = &listing.servers[1];
        assert_eq!(
            (blender.transport.as_str(), blender.enabled),
            ("stdio", false)
        );
        assert_eq!(blender.command.as_deref(), Some("blender-mcp"));

        let listing = add(
            "codex",
            &account(),
            &account_files,
            Source::User,
            "docs",
            &object(json!({"command": "npx", "args": ["-y", "docs"], "env": {"K": "v"}, "startup_timeout_sec": 20})),
        )
        .unwrap();
        let docs = listing.servers.iter().find(|s| s.id == "docs").unwrap();
        assert_eq!(docs.args, Some(vec!["-y".to_string(), "docs".to_string()]));
        assert_eq!(docs.env, Some(object(json!({"K": "v"}))));
        assert_eq!(docs.config["startup_timeout_sec"], json!(20));
        let text = fs::read_to_string(&file).unwrap();
        assert!(
            text.starts_with("# mine\nmodel = \"gpt-5\" # pinned\n"),
            "{text}"
        );
        assert!(
            text.contains("[mcp_servers.docs]\ncommand = \"npx\"\nargs = [\"-y\", \"docs\"]\n"),
            "{text}"
        );
        assert!(provider_settings::backup_of(&file).exists());

        let listing = set_enabled(
            "codex",
            &account(),
            &account_files,
            Source::User,
            "linear",
            false,
        )
        .unwrap();
        assert!(
            !listing
                .servers
                .iter()
                .find(|s| s.id == "linear")
                .unwrap()
                .enabled
        );
        let text = fs::read_to_string(&file).unwrap();
        assert!(
            text.contains(
                "[mcp_servers.linear]\nurl = \"https://mcp.linear.app/mcp\"\nenabled = false\n"
            ),
            "{text}"
        );
        let listing = set_enabled(
            "codex",
            &account(),
            &account_files,
            Source::User,
            "blender",
            true,
        )
        .unwrap();
        assert!(
            listing
                .servers
                .iter()
                .find(|s| s.id == "blender")
                .unwrap()
                .enabled
        );
        let text = fs::read_to_string(&file).unwrap();
        assert!(
            text.contains("[mcp_servers.blender]\ncommand = \"blender-mcp\"\n"),
            "{text}"
        );
        assert!(
            !text.contains("command = \"blender-mcp\"\nenabled"),
            "{text}"
        );
        assert!(set_enabled(
            "codex",
            &account(),
            &account_files,
            Source::User,
            "nope",
            true
        )
        .is_err());

        let listing = remove("codex", &account(), &account_files, Source::User, "linear").unwrap();
        assert_eq!(
            listing
                .servers
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>(),
            ["blender", "docs"]
        );
        let text = fs::read_to_string(&file).unwrap();
        assert!(!text.contains("linear"), "{text}");
        assert!(text.contains("# mine\n"), "{text}");
        assert!(remove("codex", &account(), &account_files, Source::User, "linear").is_err());
        let error = add(
            "codex",
            &account(),
            &account_files,
            Source::User,
            "odd",
            &object(json!({"command": "x", "type": "stdio"})),
        )
        .unwrap_err();
        assert!(error.contains("\"type\""), "{error}");
        assert!(add(
            "codex",
            &account(),
            &account_files,
            Source::Local,
            "x",
            &object(json!({"command": "x"}))
        )
        .is_err());

        // A project's own file, started from nothing.
        let project = tempfile::tempdir().unwrap();
        let scope = Scope::Project {
            path: project.path().to_path_buf(),
        };
        assert!(list("codex", &scope, &account_files)
            .unwrap()
            .servers
            .is_empty());
        let listing = add(
            "codex",
            &scope,
            &account_files,
            Source::Project,
            "here",
            &object(json!({"url": "https://h", "bearer_token_env_var": "TOKEN"})),
        )
        .unwrap();
        assert_eq!(listing.servers[0].source, Source::Project);
        assert_eq!(
            listing.servers[0].path,
            project.path().join(".codex/config.toml")
        );
        assert_eq!(
            fs::read_to_string(project.path().join(".codex/config.toml")).unwrap(),
            "[mcp_servers.here]\nurl = \"https://h\"\nbearer_token_env_var = \"TOKEN\"\n"
        );
        assert!(add(
            "codex",
            &scope,
            &account_files,
            Source::User,
            "x",
            &object(json!({"command": "x"}))
        )
        .is_err());
        // A malformed file is refused and left alone.
        fs::write(&file, "model = \n").unwrap();
        assert!(list("codex", &account(), &account_files).is_err());
        assert!(add(
            "codex",
            &account(),
            &account_files,
            Source::User,
            "x",
            &object(json!({"command": "x"}))
        )
        .is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "model = \n");
    }

    #[test]
    fn native_workbench_services_mcp_wire_shapes_and_url_reading() {
        let source: Source = serde_json::from_value(json!("local")).unwrap();
        assert_eq!(source, Source::Local);
        assert!(serde_json::from_value::<Source>(json!("managed")).is_err());
        let listing = Listing {
            servers: vec![Server {
                id: "a".into(),
                source: Source::Project,
                path: "/p/.mcp.json".into(),
                enabled: true,
                approval: Some("pending"),
                transport: "http".into(),
                command: None,
                args: None,
                url: Some("https://a".into()),
                env: None,
                headers: None,
                auth: Some(Auth::Expired),
                config: json!({"type": "http", "url": "https://a"}),
                title: None,
                description: None,
                icon: None,
                plugin: None,
                repository: None,
                duplicate_of: None,
                not_loaded: false,
            }],
            // Empty, and the shape below says so: an account with nothing to
            // report elsewhere sends no `elsewhere` key at all.
            elsewhere: Vec::new(),
        };
        assert_eq!(
            serde_json::to_value(&listing).unwrap(),
            json!({"servers": [{"id": "a", "source": "project", "path": "/p/.mcp.json", "enabled": true, "approval": "pending", "transport": "http", "url": "https://a", "auth": "expired", "config": {"type": "http", "url": "https://a"}}]})
        );
        assert_eq!(
            serde_json::to_value(Auth::SignedIn).unwrap(),
            json!("signedIn")
        );
        assert_eq!(
            serde_json::to_value(Auth::NotSignedIn).unwrap(),
            json!("notSignedIn")
        );
        assert_eq!(
            serde_json::to_value(Started {
                started: true,
                url: None
            })
            .unwrap(),
            json!({"started": true})
        );
        assert_eq!(
            first_url("Open this: https://auth.example.com/authorize?x=1&y=2 and wait."),
            Some("https://auth.example.com/authorize?x=1&y=2".into())
        );
        assert_eq!(
            first_url("\u{1b}[1mhttps://a.b/c\u{1b}[0m"),
            Some("https://a.b/c".into())
        );
        assert_eq!(first_url("nothing here"), None);
        assert_eq!(first_url("https://"), None);
    }

    fn auth_of(listing: &Listing, id: &str) -> Option<Auth> {
        listing.servers.iter().find(|s| s.id == id).unwrap().auth
    }

    #[test]
    fn native_workbench_services_mcp_claude_sign_ins_are_read_from_the_credentials_file() {
        let home = tempfile::tempdir().unwrap();
        let account_files = account_in(home.path());
        fs::create_dir_all(&account_files.dir).unwrap();
        let far = now_ms() + 3_600_000;
        fs::write(
            &account_files.claude_json,
            serde_json::to_string(&json!({"mcpServers": {
                "fresh": {"type": "http", "url": "https://f"},
                "renewable": {"type": "sse", "url": "https://r"},
                "forever": {"type": "http", "url": "https://v"},
                "stale": {"type": "http", "url": "https://s"},
                "blank": {"type": "http", "url": "https://b"},
                "unknown": {"type": "http", "url": "https://u"},
                "local": {"type": "stdio", "command": "x"}
            }}))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            account_files.dir.join(".credentials.json"),
            serde_json::to_string(&json!({"mcpOAuth": {
                "fresh|h1": {"serverName": "fresh", "serverUrl": "https://f", "accessToken": "t", "expiresAt": far},
                "renewable|h2": {"serverName": "renewable", "serverUrl": "https://r", "accessToken": "t", "refreshToken": "r", "expiresAt": 1},
                "forever|h3": {"serverName": "forever", "serverUrl": "https://v", "accessToken": "t"},
                "stale|h4": {"serverName": "stale", "serverUrl": "https://s", "accessToken": "t", "expiresAt": 1},
                "blank|h5": {"serverName": "blank", "serverUrl": "https://b", "accessToken": ""}
            }}))
            .unwrap(),
        )
        .unwrap();
        let listing = list("claude", &account(), &account_files).unwrap();
        assert_eq!(auth_of(&listing, "fresh"), Some(Auth::SignedIn));
        assert_eq!(auth_of(&listing, "renewable"), Some(Auth::SignedIn));
        assert_eq!(auth_of(&listing, "forever"), Some(Auth::SignedIn));
        assert_eq!(auth_of(&listing, "stale"), Some(Auth::Expired));
        assert_eq!(auth_of(&listing, "blank"), Some(Auth::NotSignedIn));
        assert_eq!(auth_of(&listing, "unknown"), Some(Auth::NotSignedIn));
        assert_eq!(auth_of(&listing, "local"), None, "stdio has no sign-in");
        // Local servers of a project are read against the same file.
        let project = tempfile::tempdir().unwrap();
        let key = project.path().to_string_lossy().into_owned();
        fs::write(
            &account_files.claude_json,
            serde_json::to_string(&json!({"projects": {key: {"mcpServers": {
                "fresh": {"type": "http", "url": "https://f"}
            }}}}))
            .unwrap(),
        )
        .unwrap();
        let scope = Scope::Project {
            path: project.path().to_path_buf(),
        };
        let listing = list("claude", &scope, &account_files).unwrap();
        assert_eq!(auth_of(&listing, "fresh"), Some(Auth::SignedIn));
        // No credentials file at all: every remote server is not signed in.
        fs::remove_file(account_files.dir.join(".credentials.json")).unwrap();
        let listing = list("claude", &scope, &account_files).unwrap();
        assert_eq!(auth_of(&listing, "fresh"), Some(Auth::NotSignedIn));
    }

    #[test]
    fn native_workbench_services_mcp_codex_sign_ins_come_from_the_file_then_the_cli() {
        let home = tempfile::tempdir().unwrap();
        let account_files = account_in(home.path());
        fs::create_dir_all(&account_files.dir).unwrap();
        let now = now_ms();
        fs::write(
            account_files.dir.join("config.toml"),
            "[mcp_servers.fresh]\nurl = \"https://f\"\n[mcp_servers.soon]\nurl = \"https://s\"\n[mcp_servers.renewable]\nurl = \"https://r\"\n[mcp_servers.noclient]\nurl = \"https://n\"\n[mcp_servers.keyring]\nurl = \"https://k\"\n[mcp_servers.unknown]\nurl = \"https://u\"\n[mcp_servers.local]\ncommand = \"x\"\n",
        )
        .unwrap();
        fs::write(
            account_files.dir.join(".credentials.json"),
            serde_json::to_string(&json!({
                "fresh": {"server_name": "fresh", "server_url": "https://f", "client_id": "c", "access_token": "t", "expires_at": now + 3_600_000},
                "soon": {"server_name": "soon", "server_url": "https://s", "client_id": "c", "access_token": "t", "expires_at": now + 10_000},
                "renewable": {"server_name": "renewable", "server_url": "https://r", "client_id": "c", "access_token": "t", "expires_at": 1, "refresh_token": "r", "issuer": "https://i"},
                "noclient": {"server_name": "noclient", "server_url": "https://n", "client_id": "", "access_token": "t"}
            }))
            .unwrap(),
        )
        .unwrap();
        let asked = std::cell::Cell::new(0);
        let status: CodexStatus = &|account_seen: &Account, scope: &Scope| {
            asked.set(asked.get() + 1);
            assert_eq!(account_seen.dir, account_files.dir);
            assert_eq!(*scope, account());
            Some(HashMap::from([
                ("keyring".to_string(), "o_auth".to_string()),
                ("unknown".to_string(), "not_logged_in".to_string()),
                ("local".to_string(), "o_auth".to_string()),
            ]))
        };
        let listing = list_with("codex", &account(), &account_files, status).unwrap();
        assert_eq!(auth_of(&listing, "fresh"), Some(Auth::SignedIn));
        assert_eq!(
            auth_of(&listing, "soon"),
            Some(Auth::Expired),
            "due within 30 s"
        );
        assert_eq!(auth_of(&listing, "renewable"), Some(Auth::SignedIn));
        assert_eq!(auth_of(&listing, "noclient"), Some(Auth::NotSignedIn));
        assert_eq!(auth_of(&listing, "keyring"), Some(Auth::SignedIn));
        assert_eq!(auth_of(&listing, "unknown"), Some(Auth::NotSignedIn));
        assert_eq!(auth_of(&listing, "local"), None, "stdio is never asked");
        assert_eq!(asked.get(), 1, "the program is run once per listing");
        // A program that cannot answer leaves the rest not signed in.
        let listing = list_with("codex", &account(), &account_files, &|_, _| None).unwrap();
        assert_eq!(auth_of(&listing, "fresh"), Some(Auth::SignedIn));
        assert_eq!(auth_of(&listing, "keyring"), Some(Auth::NotSignedIn));
        // Nothing to ask about: the program is not run at all.
        asked.set(0);
        fs::write(
            account_files.dir.join("config.toml"),
            "[mcp_servers.fresh]\nurl = \"https://f\"\n",
        )
        .unwrap();
        let listing = list_with("codex", &account(), &account_files, status).unwrap();
        assert_eq!(auth_of(&listing, "fresh"), Some(Auth::SignedIn));
        assert_eq!(asked.get(), 0);
        // The real program, when it is here, answers or is skipped in time.
        if crate::provider_cli::installed_at(&crate::provider_cli::adapters::codex::Codex).is_some() {
            let answer = codex_status_by_cli(&account_files, &account());
            assert!(answer.is_none() || answer.is_some_and(|by_id| by_id.len() <= 1));
        }
    }

    #[tokio::test]
    async fn native_workbench_services_mcp_login_answers_a_failed_command_with_its_last_line() {
        let home = tempfile::tempdir().unwrap();
        let account_files = account_in(home.path());
        // `codex mcp login` for a server nobody configured ends at once with an
        // error; the answer names it rather than claiming a login started.
        // Skipped when the program is not on this machine.
        if crate::provider_cli::installed_at(&crate::provider_cli::adapters::codex::Codex).is_none() {
            return;
        }
        fs::create_dir_all(&account_files.dir).unwrap();
        let answer = login(
            "codex",
            &account(),
            &account_files,
            "no-such-server-here",
            false,
        )
        .await;
        match answer {
            Err(error) => assert!(error.starts_with("codex mcp login failed"), "{error}"),
            Ok(started) => assert!(started.started, "a slow start still counts as started"),
        }
        assert!(login("gemini", &account(), &account_files, "x", false)
            .await
            .is_err());
    }

    #[test]
    fn native_workbench_mcp_servers_lists_and_switches_codex_plugin_servers() {
        let home = tempfile::tempdir().unwrap();
        let files = account_in(home.path());
        let copy = files.dir.join("plugins/cache/market/notes/1.0.0");
        fs::create_dir_all(copy.join(".codex-plugin")).unwrap();
        fs::write(copy.join(".codex-plugin/plugin.json"), r#"{"name":"notes"}"#).unwrap();
        fs::write(
            copy.join(".mcp.json"),
            r#"{"mcpServers":{"notes-db":{"command":"node","args":["${PLUGIN_ROOT}/db.js"]},"docs":{"url":"https://docs.example/mcp"}}}"#,
        )
        .unwrap();
        // A switched-off plugin brings no servers.
        let off = files.dir.join("plugins/cache/market/quiet/1.0.0");
        fs::create_dir_all(off.join(".codex-plugin")).unwrap();
        fs::write(off.join(".codex-plugin/plugin.json"), r#"{"name":"quiet","mcpServers":{"hush":{"command":"x"}}}"#).unwrap();
        fs::write(files.dir.join("config.toml"), "[plugins.\"quiet@market\"]\nenabled = false\n").unwrap();

        let listing = list_with("codex", &account(), &files, &|_, _| None).unwrap();
        let db = listing.servers.iter().find(|s| s.id == "notes-db").expect("listed under its own name");
        assert_eq!(db.source, Source::Plugin);
        assert_eq!(db.plugin.as_deref(), Some("notes@market"));
        assert!(db.enabled);
        assert_eq!(db.args.as_deref().unwrap()[0], format!("{}/db.js", copy.display()));
        assert!(listing.servers.iter().any(|s| s.id == "docs" && s.transport == "http"));
        assert!(!listing.servers.iter().any(|s| s.id == "hush"));

        let listing = set_enabled("codex", &account(), &files, Source::Plugin, "notes-db", false).unwrap();
        assert!(!listing.servers.iter().find(|s| s.id == "notes-db").unwrap().enabled);
        let written = fs::read_to_string(files.dir.join("config.toml")).unwrap();
        assert!(written.contains("[plugins.\"notes@market\".mcp_servers.notes-db]"), "{written}");
        assert!(written.contains("enabled = false"));
        assert!(remove("codex", &account(), &files, Source::Plugin, "notes-db").is_err());
    }

    /// An account whose synced `design` and `engineering` plugins both bring
    /// Slack at the same address, and `engineering` alone brings PagerDuty.
    /// Claude runs one copy of a server that two plugins share.
    fn account_with_shared_slack(home: &Path) -> Account {
        let account = account_in(home);
        let synced = account.dir.join("plugins/synced/bucket");
        fs::create_dir_all(&synced).unwrap();
        fs::write(
            synced.join("manifest.json"),
            json!({"plugins": [{"name": "design"}, {"name": "engineering"}]}).to_string(),
        )
        .unwrap();
        for (plugin, servers) in [
            ("design", json!({"slack": {"type": "http", "url": "https://mcp.slack.com/mcp"}})),
            (
                "engineering",
                json!({
                    "slack": {"type": "http", "url": "https://mcp.slack.com/mcp"},
                    "pagerduty": {"type": "http", "url": "https://mcp.pagerduty.com/mcp"}
                }),
            ),
        ] {
            fs::create_dir_all(synced.join(plugin).join(".claude-plugin")).unwrap();
            fs::write(
                synced.join(plugin).join(".claude-plugin/plugin.json"),
                json!({"name": plugin}).to_string(),
            )
            .unwrap();
            fs::write(synced.join(plugin).join(".mcp.json"), json!({"mcpServers": servers}).to_string()).unwrap();
        }
        fs::write(&account.claude_json, "{}").unwrap();
        account
    }

    #[test]
    fn native_workbench_mcp_a_plugin_server_another_plugin_also_brings_is_marked_as_the_same_server() {
        let home = tempfile::tempdir().unwrap();
        let acct = account_with_shared_slack(home.path());
        let listing = list("claude", &account(), &acct).unwrap();
        let find = |id: &str| listing.servers.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("{id} listed"));
        assert_eq!(find("plugin:design:slack").duplicate_of, None);
        assert_eq!(
            find("plugin:engineering:slack").duplicate_of.as_deref(),
            Some("plugin:design:slack")
        );
        assert_eq!(find("plugin:engineering:pagerduty").duplicate_of, None);
    }

    #[test]
    fn native_workbench_mcp_a_shared_plugin_server_shows_the_sign_in_its_running_copy_holds() {
        let home = tempfile::tempdir().unwrap();
        let acct = account_with_shared_slack(home.path());
        fs::write(
            acct.dir.join(".credentials.json"),
            json!({"mcpOAuth": {"slack|1": {"serverName": "plugin:design:slack", "accessToken": "t", "refreshToken": "r"}}})
                .to_string(),
        )
        .unwrap();
        let listing = list("claude", &account(), &acct).unwrap();
        let auth = |id: &str| listing.servers.iter().find(|s| s.id == id).unwrap().auth;
        assert_eq!(auth("plugin:engineering:slack"), Some(Auth::SignedIn));
        assert_eq!(auth("plugin:engineering:pagerduty"), Some(Auth::NotSignedIn));
    }

    #[tokio::test]
    async fn native_workbench_mcp_signing_in_to_a_shared_plugin_server_reaches_the_copy_claude_runs() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let acct = account_with_shared_slack(home.path());
        // Claude kept engineering's copy this time; design's name is unknown to it.
        let program = home.path().join("claude-cli");
        fs::write(
            &program,
            "#!/bin/sh\nif [ \"$3\" = \"plugin:engineering:slack\" ]; then echo 'Open https://slack.example/oauth to sign in'; sleep 5; else echo \"No MCP server named \\\"$3\\\". Configured servers: plugin:engineering:slack\"; exit 1; fi\n",
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let started = login_with(&program, "claude", &account(), &acct, "plugin:design:slack", false)
            .await
            .unwrap();
        assert_eq!(started.url.as_deref(), Some("https://slack.example/oauth"));
    }

    #[tokio::test]
    async fn native_workbench_mcp_account_sign_in_runs_outside_the_home_folder() {
        use std::os::unix::fs::PermissionsExt;
        // From the home folder Claude reads ~/.claude/settings.json as project
        // settings, which can switch off the very plugin being signed in to.
        let home = tempfile::tempdir().unwrap();
        let acct = account_with_shared_slack(home.path());
        let program = home.path().join("claude-cli");
        let seen = home.path().join("cwd");
        fs::write(
            &program,
            format!("#!/bin/sh\npwd > '{}'\necho 'Open https://slack.example/oauth to sign in'\nsleep 5\n", seen.display()),
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        login_with(&program, "claude", &account(), &acct, "plugin:engineering:slack", false)
            .await
            .unwrap();
        let ran_in = PathBuf::from(fs::read_to_string(&seen).unwrap().trim());
        assert_eq!(ran_in.canonicalize().unwrap(), super::super::profiles::account_folder().canonicalize().unwrap());
        assert!(!ran_in.join(".claude").exists());
    }

    #[tokio::test]
    async fn native_workbench_mcp_an_unknown_name_is_refused_in_the_cli_words_not_blamed_on_a_connector() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let acct = account_with_shared_slack(home.path());
        let program = home.path().join("claude-cli");
        fs::write(
            &program,
            "#!/bin/sh\necho \"No MCP server named \\\"$3\\\". Configured servers: claude.ai Gmail, claude.ai Box\"; exit 1\n",
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let refused = login_with(&program, "claude", &account(), &acct, "plugin:engineering:pagerduty", false)
            .await
            .unwrap_err();
        assert!(refused.contains("No MCP server named \"plugin:engineering:pagerduty\""), "{refused}");
        assert!(!refused.contains("Configured servers"), "{refused}");
        assert!(!refused.contains("connector"), "{refused}");
    }

    #[test]
    fn native_workbench_mcp_claude_list_names_are_read_with_their_colons() {
        let names = listed_names(
            "Checking MCP server health…\n\nclaude.ai Gmail: https://x - ✔ Connected\nplugin:design:slack: https://mcp.slack.com/mcp (HTTP) - ! Needs authentication\nplugin:design:google calendar:  (HTTP) - - Not configured\n",
        );
        assert!(names.contains("claude.ai Gmail"));
        assert!(names.contains("plugin:design:slack"));
        assert!(names.contains("plugin:design:google calendar"));
        assert_eq!(names.len(), 3);
    }

    #[test]
    fn native_workbench_mcp_what_claude_loaded_decides_the_kept_copy_and_the_dropped_ones() {
        let home = tempfile::tempdir().unwrap();
        let acct = account_with_shared_slack(home.path());
        let mut servers = list("claude", &account(), &acct).unwrap().servers;
        // Claude kept engineering's Slack, and a connector replaced PagerDuty.
        let loaded = ["plugin:engineering:slack".to_string()].into_iter().collect();
        apply_loaded(&mut servers, &loaded);
        let find = |id: &str| servers.iter().find(|s| s.id == id).unwrap();
        assert_eq!(find("plugin:engineering:slack").duplicate_of, None);
        assert_eq!(find("plugin:design:slack").duplicate_of.as_deref(), Some("plugin:engineering:slack"));
        assert!(find("plugin:engineering:pagerduty").not_loaded);
        assert!(!find("plugin:design:slack").not_loaded);
    }
}

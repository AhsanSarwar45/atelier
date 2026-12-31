//! The MCP servers Claude Code loads: the account's own in `.claude.json`, a
//! project's in `.mcp.json` or under the project in `.claude.json`, and those
//! that come with plugins and with the claude.ai account.
//!
//! Sign-ins are read from `mcpOAuth` in `.credentials.json`, each with the
//! server's `serverName`. Token values are never logged or answered.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};

use super::plugins::loaded_plugins;
use super::Claude;
use crate::provider_cli::mcp::{
    check_id, comes_with_a_plugin, entries, epoch_ms, filled, list_insert, list_remove, names, not_defined, now_ms,
    object_at, plugin_server_files, read_credentials, unknown_place, with_plugin_root, Action, Auth, Mcp, McpPlace,
    McpSignIn, Server, SignInCommand,
};
use crate::provider_cli::{plain, Account, Run, Site, Support};
use crate::workbench::provider_settings::{self, load_json, rewrite_json, Scope};

const USER: &str = "user";
const PROJECT: &str = "project";
/// `.claude.json`'s own entry for one project.
const LOCAL: &str = "local";
/// Named `plugin:<plugin>:<id>`.
const PLUGIN: &str = "plugin";
/// Brought by the claude.ai account, named `claude.ai <Name>`.
const CONNECTOR: &str = "connector";
const CONNECTOR_PREFIX: &str = "claude.ai ";

const ACCOUNT_PLACES: &[McpPlace] = &[McpPlace { source: USER, label: "Account" }];
const PROJECT_PLACES: &[McpPlace] =
    &[McpPlace { source: PROJECT, label: "Project" }, McpPlace { source: LOCAL, label: "Project, this computer" }];

const MANIFEST: &str = ".claude-plugin/plugin.json";
const ROOT_VARIABLE: &str = "${CLAUDE_PLUGIN_ROOT}";

/// Why a plugin's server is not loaded under any name.
const CONNECTOR_INSTEAD: &str = "A claude.ai connector at the same address takes its place";

impl Mcp for Claude {
    fn places(&self, project: bool) -> &'static [McpPlace] {
        if project { PROJECT_PLACES } else { ACCOUNT_PLACES }
    }

    fn list(&self, site: &Site) -> Result<Vec<Server>, String> {
        let mut servers = self.defined(site)?;
        servers.extend(bundled(site)?);
        read_sign_ins(site, &mut servers);
        if let Some(loaded) = loaded(site) {
            apply_loaded(&mut servers, &loaded);
        }
        for server in &mut servers {
            if site.project().is_some() {
                server.actions.push(Action::Switch);
            }
            if server.source != CONNECTOR || server.auth != Some(Auth::SignedIn) {
                server.offer_sign_in();
            }
            if ![PLUGIN, CONNECTOR].contains(&server.source) {
                server.actions.push(Action::Remove);
            }
        }
        Ok(servers)
    }

    fn defined(&self, site: &Site) -> Result<Vec<Server>, String> {
        let mut servers = match site.project() {
            Some(project) => project_servers(site, project)?,
            None => account_servers(site)?,
        };
        read_sign_ins(site, &mut servers);
        Ok(servers)
    }

    fn brought(&self, site: &Site) -> Result<Vec<Server>, String> {
        let mut servers = account_servers(site)?;
        if let Some(project) = site.project() {
            let state = state_file(site);
            let root = load_json(&state)?;
            let entry = entry_of(&root, project);
            let local = local_servers(&state, entry);
            // A local entry outranks the account's one of the same name.
            servers.retain(|server| !local.iter().any(|one| one.id == server.id));
            let disabled = names(entry.and_then(|entry| entry.get("disabledMcpServers")));
            for server in &mut servers {
                server.enabled = !disabled.contains(&server.id);
            }
            servers.extend(local);
        }
        servers.extend(bundled(site)?);
        read_sign_ins(site, &mut servers);
        Ok(servers)
    }

    /// By name: an address also leaves out every other entry that starts the
    /// same server, and is on the command line with any key it has in it. A
    /// connector of Atelier's never has the name of one of these
    /// (`crate::connectors::chat::plan`).
    fn leave_out(&self, servers: &[Server]) -> Option<Value> {
        let denied: Vec<Value> = servers.iter().map(|server| json!({ "serverName": server.id })).collect();
        Some(json!({"claudeCode": {"options": {"settings": {"deniedMcpServers": denied}}}}))
    }

    fn add(&self, site: &Site, source: &str, id: &str, config: &Map<String, Value>) -> Result<(), String> {
        let path = file_for(site, source)?;
        let mut entry = config.clone();
        if !entry.contains_key("type") {
            // Claude reads an entry with a url and no type as stdio and skips
            // it, so name the transport it plainly means.
            let transport = if filled(config.get("command")) { "stdio" } else { "http" };
            entry.insert("type".into(), json!(transport));
        }
        rewrite_json(&path, |root| {
            object_at(scope_object(root, site, source)?, "mcpServers")?.insert(id.to_string(), Value::Object(entry));
            Ok(())
        })
    }

    fn remove(&self, site: &Site, source: &str, id: &str) -> Result<(), String> {
        match source {
            PLUGIN => return Err(comes_with_a_plugin(id)),
            CONNECTOR => return Err(format!("{id} is a claude.ai connector; remove it in claude.ai settings")),
            _ => {}
        }
        check_id(id)?;
        let path = file_for(site, source)?;
        rewrite_json(&path, |root| {
            scope_object(root, site, source)?
                .get_mut("mcpServers")
                .and_then(Value::as_object_mut)
                .and_then(|servers| servers.shift_remove(id))
                .map(|_| ())
                .ok_or_else(|| not_defined(&path, id))
        })
    }

    /// Claude has no switch on an account: a server there is always on, and is
    /// switched off for one project. In a project, a `.mcp.json` server is
    /// switched through the approval lists in `.claude/settings.local.json`,
    /// and any other through `disabledMcpServers` for that path in
    /// `.claude.json`, which is what `/mcp` writes too.
    fn switch(&self, site: &Site, source: &str, id: &str, on: bool) -> Result<(), String> {
        let bundled_one = [PLUGIN, CONNECTOR].contains(&source);
        if bundled_one {
            check_bundled_name(id)?;
        } else {
            check_id(id)?;
            file_for(site, source)?;
        }
        let Some(project) = site.project() else {
            return Err(if bundled_one {
                "Claude Code has no switch for this server on an account; it is on everywhere, and can be switched off only inside one project".into()
            } else {
                "Claude Code has no switch for a user server; it is on everywhere, and can only be switched off inside one project".into()
            });
        };
        let path = state_file(site);
        if bundled_one {
            if !bundled(site)?.iter().any(|server| server.source == source && server.id == id) {
                return Err(format!("this account loads no server called {id}"));
            }
        } else {
            let file = file_for(site, source)?;
            if source == PROJECT {
                if !project_servers(site, project)?.iter().any(|server| server.source == PROJECT && server.id == id) {
                    return Err(not_defined(&file, id));
                }
                return approve(site, project, id, on);
            }
            let mut root = load_json(&file)?;
            if scope_object(&mut root, site, source)?.get("mcpServers").and_then(|servers| servers.get(id)).is_none() {
                return Err(not_defined(&file, id));
            }
        }
        rewrite_json(&path, |root| {
            let entry = project_entry(root, project)?;
            if on {
                list_remove(entry, "disabledMcpServers", id);
            } else {
                list_insert(entry, "disabledMcpServers", id);
            }
            Ok(())
        })
    }

    /// A project turns the servers of an account off in `~/.claude.json`.
    fn in_account(&self, source: &str) -> bool {
        source == LOCAL || source == USER
    }

    fn changed(&self) {
        loaded_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn sign_in(&self) -> Support<McpSignIn> {
        Support::Yes(&McpSignIn::Command(&Claude))
    }
}

impl SignInCommand for Claude {
    fn verb(&self, out: bool) -> &'static [&'static str] {
        if out { &["mcp", "logout"] } else { &["mcp", "login"] }
    }

    fn approving(&self, site: &Site, id: &str) -> Vec<String> {
        site.project().map_or_else(Vec::new, |_| vec!["--settings".into(), json!({ "enabledMcpjsonServers": [id] }).to_string()])
    }

    /// Its own name, then every other entry that starts the same server, since
    /// Claude knows only the one it kept.
    fn names(&self, site: &Site, id: &str) -> Result<Vec<String>, String> {
        if check_id(id).is_err() {
            check_bundled_name(id)?;
        }
        let mut names = vec![id.to_string()];
        let Ok(servers) = self.list(site) else { return Ok(names) };
        let Some(key) = servers.iter().find(|server| server.id == id).and_then(same_server_key) else { return Ok(names) };
        let (kept, copies): (Vec<&Server>, Vec<&Server>) = servers
            .iter()
            .filter(|server| server.id != id && server.source != CONNECTOR && same_server_key(server).as_ref() == Some(&key))
            .partition(|server| server.duplicate_of.is_none());
        // The one Claude is thought to keep is tried first.
        names.splice(0..0, kept.iter().map(|server| server.id.clone()));
        names.extend(copies.iter().map(|server| server.id.clone()));
        Ok(names)
    }

    fn unknown(&self, said: &str) -> bool {
        said.contains("No MCP server named")
    }

    /// Claude drops a plugin's server when a claude.ai connector has the same
    /// address, so every name for it is refused. Said only when the list shows
    /// that is the case: any other refusal is Claude's own, said as it is.
    fn refused(&self, site: &Site, id: &str, said: String) -> String {
        let servers = self.list(site).unwrap_or_default();
        if servers.iter().any(|server| server.id == id && server.not_loaded.is_some()) {
            return format!(
                "Claude Code does not load {id}: a claude.ai connector at the same address takes its place. Sign in to that connector on claude.ai."
            );
        }
        // Every server it knows follows the refusal: too long to show.
        said.split_once(" Configured servers:").map_or(said.clone(), |(refusal, _)| refusal.to_string())
    }
}

/// The account's `.claude.json`: in its folder, but in the home folder for the
/// computer's own account unless `CLAUDE_CONFIG_DIR` is set. Claude looks for
/// it the same way.
fn state_file(site: &Site) -> PathBuf {
    let folder = if site.account == Account::System && std::env::var_os("CLAUDE_CONFIG_DIR").is_none() {
        &site.home
    } else {
        &site.folder
    };
    folder.join(".claude.json")
}

/// The file a server of `source` is defined in.
fn file_for(site: &Site, source: &str) -> Result<PathBuf, String> {
    match (site.project(), source) {
        (_, USER) | (Some(_), LOCAL) => Ok(state_file(site)),
        (Some(project), PROJECT) => Ok(project.join(".mcp.json")),
        (project, _) => Err(unknown_place(if project.is_some() { PROJECT_PLACES } else { ACCOUNT_PLACES }, site, source)),
    }
}

/// The object in that file that holds `mcpServers`.
fn scope_object<'a>(root: &'a mut Map<String, Value>, site: &Site, source: &str) -> Result<&'a mut Map<String, Value>, String> {
    match site.project() {
        Some(project) if source == LOCAL => project_entry(root, project),
        _ => Ok(root),
    }
}

/// Switches a `.mcp.json` server on or off for this checkout.
fn approve(site: &Site, project: &Path, id: &str, enabled: bool) -> Result<(), String> {
    let local = project.join(".claude/settings.local.json");
    if enabled {
        // A rejection in a shared or account file outranks anything
        // written here, so say which file instead of writing a switch
        // that would change nothing.
        let files = provider_settings::read(&Claude, &site.scope, &site.folder)?
            .files
            .into_iter()
            .chain(
                provider_settings::read(
                    &Claude,
                    &Scope::Account { profile_id: None },
                    &site.folder,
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
        rewrite_json(&state_file(site), |root| {
            project_entry(root, project)?
                .insert("hasTrustDialogAccepted".into(), Value::Bool(true));
            Ok(())
        })?;
    }
    Ok(())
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

/// Notes what the account is signed in to, and which servers are copies.
fn read_sign_ins(site: &Site, servers: &mut [Server]) {
    let store = credentials(site);
    // A connector signs in on claude.ai, so its state was read with it.
    for server in servers.iter_mut().filter(|server| server.is_remote() && server.source != CONNECTOR) {
        server.auth = Some(auth_of(&store, &server.id));
    }
    mark_shared(servers);
}

/// Marks each plugin server Claude drops as a copy of another entry, and
/// gives every copy the sign-in the group holds: Claude runs one of them, and
/// which plugin's copy that is follows the order it loads plugins in.
fn mark_shared(servers: &mut [Server]) {
    let mut first: HashMap<String, String> = HashMap::new();
    // Servers configured manually come first, whatever their place in the list.
    let order: Vec<usize> = (0..servers.len())
        .filter(|&i| servers[i].source != PLUGIN)
        .chain((0..servers.len()).filter(|&i| servers[i].source == PLUGIN))
        .collect();
    for i in order {
        if servers[i].source == CONNECTOR || (servers[i].source != PLUGIN && !servers[i].enabled) {
            continue;
        }
        let Some(key) = same_server_key(&servers[i]) else { continue };
        match first.get(&key) {
            Some(kept) if servers[i].source == PLUGIN => servers[i].duplicate_of = Some(kept.clone()),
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
    for server in servers.iter_mut().filter(|s| s.source == PLUGIN && s.auth.is_some()) {
        if let Some(auth) = same_server_key(server).and_then(|key| signed_in.get(&key).copied()) {
            server.auth = Some(auth);
        }
    }
}

/// How long what `claude mcp list` answered is used before it is read again.
/// Reading it starts every server to check its health, so it is not done on
/// every look at the list.
const LOADED_KEPT: Duration = Duration::from_secs(10 * 60);

/// How long `claude mcp list` may run in the background.
const LIST_WITHIN: Duration = Duration::from_secs(90);

type LoadedCache = HashMap<(PathBuf, Option<PathBuf>), (std::time::Instant, Option<HashSet<String>>)>;

fn loaded_cache() -> &'static std::sync::Mutex<LoadedCache> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<LoadedCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The server names Claude loads for this account and folder, as `claude mcp
/// list` last answered; `None` until it has. A read older than
/// `LOADED_KEPT` is still answered while a new one runs.
fn loaded(site: &Site) -> Option<HashSet<String>> {
    // No unit test runs the real program.
    if cfg!(test) {
        return None;
    }
    let key = (site.folder.clone(), site.project().map(Path::to_path_buf));
    let mut cache = loaded_cache().lock().unwrap_or_else(|e| e.into_inner());
    let (fresh, known) = match cache.get(&key) {
        Some((at, known)) => (at.elapsed() < LOADED_KEPT, known.clone()),
        None => (false, None),
    };
    if !fresh {
        // Marked as read now, so one read runs at a time.
        cache.insert(key.clone(), (std::time::Instant::now(), known.clone()));
        let site = site.clone();
        std::thread::spawn(move || {
            let names = list_names(&site);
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

/// The names `claude mcp list` prints: what a chat there would load.
fn list_names(site: &Site) -> Option<HashSet<String>> {
    let mut run = Run::new(&Claude).ok()?;
    run.args(["mcp", "list"]).env("NO_COLOR", "1");
    Some(listed_names(&String::from_utf8_lossy(&plain::printed(run, site, LIST_WITHIN)?)))
}

/// The names in `claude mcp list`'s lines, `NAME: TARGET - STATUS`. A name
/// may hold colons (`plugin:design:slack`) but not a colon and a space.
fn listed_names(text: &str) -> HashSet<String> {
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
fn apply_loaded(servers: &mut [Server], loaded: &HashSet<String>) {
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, server) in servers.iter().enumerate() {
        if server.source != PLUGIN || !server.enabled {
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
                    servers[i].not_loaded = None;
                    servers[i].duplicate_of = (i != kept).then(|| name.clone());
                }
            }
            // A server configured manually keeps it: `mark_shared` said so.
            None if members.iter().all(|&i| {
                servers[i].duplicate_of.as_deref().is_none_or(|of| of.starts_with("plugin:"))
            }) =>
            {
                for &i in members {
                    servers[i].duplicate_of = None;
                    servers[i].not_loaded = Some(CONNECTOR_INSTEAD);
                }
            }
            None => {}
        }
    }
}

fn account_servers(site: &Site) -> Result<Vec<Server>, String> {
    let path = state_file(site);
    let root = load_json(&path)?;
    Ok(entries(root.get("mcpServers")).map(|(id, config)| Server::of_entry(id, ACCOUNT_PLACES[0], &path, config)).collect())
}

/// The servers Claude brings in without a settings entry (bw-xrffk.1): those
/// bundled with a plugin the account loads, and the claude.ai connectors. In a
/// project each can be switched off through `disabledMcpServers`, which is what
/// `/mcp` writes for them too; on an account they are always on.
fn bundled(site: &Site) -> Result<Vec<Server>, String> {
    let project = site.project();
    let state = state_file(site);
    let root = load_json(&state)?;
    let disabled = names(project.and_then(|project| entry_of(&root, project)?.get("disabledMcpServers")));
    let on = |id: &str| !disabled.iter().any(|name| name == id);
    let mut servers = Vec::new();

    for (plugin, dir) in loaded_plugins(&site.folder, project) {
        for (file, defined) in plugin_server_files(&dir, &[MANIFEST]) {
            for (name, config) in entries(Some(&defined)) {
                let id = format!("plugin:{plugin}:{name}");
                if servers.iter().any(|s: &Server| s.id == id) {
                    continue;
                }
                let config = with_plugin_root(config, &dir, &[ROOT_VARIABLE]);
                let mut server = Server::of_entry(&id, McpPlace { source: PLUGIN, label: "" }, &file, &config);
                server.name = name.to_string();
                server.from = format!("{plugin} plugin");
                server.plugin = Some(plugin.clone());
                server.enabled = on(&id);
                servers.push(server);
            }
        }
    }

    servers.sort_by(|a, b| a.id.cmp(&b.id));

    // claude.ai lists an account's connectors only to a running chat; what is
    // kept on disk is the ones that have connected and the ones waiting on a
    // sign-in.
    let waiting: Vec<String> = load_json(&site.folder.join("mcp-needs-auth-cache.json"))
        .ok()
        .map(|cache| cache.keys().cloned().collect())
        .unwrap_or_default();
    let mut connectors: Vec<String> = names(root.get("claudeAiMcpEverConnected"));
    connectors.extend(waiting.iter().cloned());
    connectors.retain(|name| name.starts_with(CONNECTOR_PREFIX));
    connectors.sort();
    connectors.dedup();
    for id in connectors {
        let place = McpPlace { source: CONNECTOR, label: "claude.ai" };
        let mut server = Server::of_entry(&id, place, &state, &json!({ "type": "http" }));
        server.name = id.trim_start_matches(CONNECTOR_PREFIX).to_string();
        server.via = Some("Connected through claude.ai");
        server.enabled = on(&id);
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

/// A plugin server's or connector's name, which carries a colon or a space no
/// settings entry may.
fn check_bundled_name(id: &str) -> Result<(), String> {
    let shaped = id.starts_with("plugin:") || id.starts_with(CONNECTOR_PREFIX);
    if !shaped || id.chars().any(char::is_control) || id.len() > 200 {
        return Err("not a plugin server or claude.ai connector".into());
    }
    Ok(())
}

/// What `.claude.json` holds for one project.
fn entry_of<'a>(root: &'a Map<String, Value>, project: &Path) -> Option<&'a Map<String, Value>> {
    root.get("projects")?.get(project_key(project))?.as_object()
}

/// The servers the account has in one project alone.
fn local_servers(state: &Path, entry: Option<&Map<String, Value>>) -> Vec<Server> {
    let disabled = names(entry.and_then(|entry| entry.get("disabledMcpServers")));
    let server = |(id, config): (&str, &Value)| Server {
        enabled: !disabled.iter().any(|name| name == id),
        ..Server::of_entry(id, PROJECT_PLACES[1], state, config)
    };
    entries(entry.and_then(|entry| entry.get("mcpServers"))).map(server).collect()
}

fn project_servers(site: &Site, project: &Path) -> Result<Vec<Server>, String> {
    let mcp_json = project.join(".mcp.json");
    let state = state_file(site);
    let root = load_json(&state)?;
    let entry = entry_of(&root, project);
    // Claude honors an approval written inside the checkout only once this
    // account trusts the folder; until then only the account's own files and
    // the managed ones count. A rejection counts wherever it is written.
    let trusted = is_trusted(entry);
    let repo = provider_settings::read(
        &Claude,
        &Scope::Project {
            path: project.to_path_buf(),
        },
        &site.folder,
    )?
    .files
    .into_iter()
    .map(|file| file.value)
    .collect::<Vec<_>>();
    let own = provider_settings::read(&Claude, &Scope::Account { profile_id: None }, &site.folder)?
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
            Server {
                enabled: approval == "approved",
                approval: Some(approval),
                ..Server::of_entry(id, PROJECT_PLACES[0], &mcp_json, config)
            }
        })
        .collect();
    servers.extend(local_servers(&state, entry));
    // A local entry outranks a `.mcp.json` one of the same name, so a chat
    // here gets only the local one; list only what a chat gets.
    let local: Vec<String> = servers
        .iter()
        .filter(|server| server.source == LOCAL)
        .map(|server| server.id.clone())
        .collect();
    servers.retain(|server| server.source != PROJECT || !local.contains(&server.id));
    Ok(servers)
}

/// Whether this account's `.claude.json` entry for a folder says the folder
/// is trusted, which is what lets Claude read approvals from its settings.
fn is_trusted(entry: Option<&Map<String, Value>>) -> bool {
    entry.and_then(|entry| entry.get("hasTrustDialogAccepted")) == Some(&Value::Bool(true))
}

/// The `mcpOAuth` entries of the account's `.credentials.json`.
fn credentials(site: &Site) -> Vec<Value> {
    let dir = std::env::var_os("CLAUDE_SECURESTORAGE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| site.folder.clone());
    read_credentials(&dir.join(".credentials.json"))
        .get("mcpOAuth")
        .and_then(Value::as_object)
        .map(|entries| entries.values().cloned().collect())
        .unwrap_or_default()
}

fn auth_of(store: &[Value], id: &str) -> Auth {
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

/// Claude keys `projects` by the path as given, so the key is the path's own
/// text with no normalizing beyond dropping a trailing slash.
fn project_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    match text.strip_suffix('/') {
        Some(stripped) if !stripped.is_empty() => stripped.to_string(),
        _ => text.into_owned(),
    }
}

fn project_entry<'a>(root: &'a mut Map<String, Value>, project: &Path) -> Result<&'a mut Map<String, Value>, String> {
    object_at(object_at(root, "projects")?, &project_key(project))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_cli::account::Added;
    use crate::workbench::mcp_servers::{self, Listing};
    use std::fs;

    /// `site`'s account or project, whichever `scope` names.
    fn site_of(home: &Path, folder: &Path) -> Site {
        let person = Added { id: "work".into(), name: "Work".into(), folder: folder.to_path_buf(), person: None };
        Site { scope: account(), home: home.to_path_buf(), folder: folder.to_path_buf(), account: Account::Added(person) }
    }

    fn site_in(home: &Path) -> Site {
        site_of(home, &home.join("claude"))
    }

    fn at(scope: &Scope, site: &Site) -> Site {
        Site { scope: scope.clone(), ..site.clone() }
    }

    fn list(scope: &Scope, site: &Site) -> Result<Listing, String> {
        mcp_servers::list(&Claude, &at(scope, site))
    }

    fn add(scope: &Scope, site: &Site, source: &str, id: &str, config: &Map<String, Value>) -> Result<Listing, String> {
        mcp_servers::add(&Claude, &at(scope, site), source, id, config)
    }

    fn remove(scope: &Scope, site: &Site, source: &str, id: &str) -> Result<Listing, String> {
        mcp_servers::remove(&Claude, &at(scope, site), source, id)
    }

    fn set_enabled(scope: &Scope, site: &Site, source: &str, id: &str, on: bool) -> Result<Listing, String> {
        mcp_servers::set_enabled(&Claude, &at(scope, site), source, id, on)
    }

    fn auth_shown(listing: &Listing, id: &str) -> Option<Auth> {
        listing.servers.iter().find(|server| server.id == id).unwrap().auth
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
    fn account_with_plugins(home: &Path) -> Site {
        let account = site_in(home);
        let dir = &account.folder;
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
            state_file(&account),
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

    /// An account whose synced `design` and `engineering` plugins both bring
    /// Slack at the same address, and `engineering` alone brings PagerDuty.
    /// Claude runs one copy of a server that two plugins share.
    fn account_with_shared_slack(home: &Path) -> Site {
        let account = site_in(home);
        let synced = account.folder.join("plugins/synced/bucket");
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
        fs::write(state_file(&account), "{}").unwrap();
        account
    }

    #[test]
    fn native_workbench_mcp_lists_servers_that_come_with_plugins_and_claude_ai() {
        let home = tempfile::tempdir().unwrap();
        let acct = account_with_plugins(home.path());
        let listing = list(&account(), &acct).unwrap();
        let ids: Vec<&str> = listing.servers.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            ["plugin:design:slack", "plugin:tools:grep", "claude.ai Canva", "claude.ai Gmail"]
        );
        let slack = &listing.servers[0];
        assert_eq!(slack.source, PLUGIN);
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
        assert_eq!(listing.servers[2].source, CONNECTOR);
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

        let refused = set_enabled(&account(), &acct, PLUGIN, "plugin:design:slack", false);
        assert!(refused.unwrap_err().contains("only inside one project"));

        let listing =
            set_enabled(&scope, &acct, PLUGIN, "plugin:design:slack", false).unwrap();
        let slack = listing.servers.iter().find(|s| s.id == "plugin:design:slack").unwrap();
        assert!(!slack.enabled);
        let root = load_json(&state_file(&acct)).unwrap();
        assert_eq!(
            root["projects"][project_key(&project)]["disabledMcpServers"],
            json!(["plugin:design:slack"])
        );
        // Off here, still on for the account and every other project.
        assert!(list(&account(), &acct).unwrap().servers[0].enabled);

        set_enabled(&scope, &acct, CONNECTOR, "claude.ai Gmail", false).unwrap();
        let listing =
            set_enabled(&scope, &acct, PLUGIN, "plugin:design:slack", true).unwrap();
        assert!(listing.servers.iter().find(|s| s.id == "plugin:design:slack").unwrap().enabled);
        assert!(!listing.servers.iter().find(|s| s.id == "claude.ai Gmail").unwrap().enabled);
        let root = load_json(&state_file(&acct)).unwrap();
        assert_eq!(
            root["projects"][project_key(&project)]["disabledMcpServers"],
            json!(["claude.ai Gmail"])
        );

        assert!(set_enabled(&scope, &acct, PLUGIN, "plugin:off:hidden", false).is_err());
        assert!(remove(&scope, &acct, PLUGIN, "plugin:design:slack")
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
        let listing = list(&Scope::Project { path: project }, &acct).unwrap();
        assert!(!listing.servers.iter().any(|s| s.id == "plugin:design:slack"));
        assert!(listing.servers.iter().any(|s| s.id == "plugin:tools:grep"));
    }

    #[test]
    fn native_workbench_services_mcp_claude_account_adds_lists_and_removes_user_servers() {
        let home = tempfile::tempdir().unwrap();
        let account_files = site_in(home.path());
        fs::create_dir_all(&account_files.folder).unwrap();
        fs::write(
            state_file(&account_files),
            "{\n  \"oauthAccount\": {\"email\": \"a@b\"},\n  \"mcpServers\": {\"docs\": {\"type\": \"stdio\", \"command\": \"npx\", \"args\": [\"docs\"], \"env\": {\"K\": \"v\"}}}\n}\n",
        )
        .unwrap();
        let listing = list(&account(), &account_files).unwrap();
        assert_eq!(listing.servers.len(), 1);
        let docs = &listing.servers[0];
        assert_eq!(docs.id, "docs");
        assert_eq!(docs.source, USER);
        assert_eq!(docs.transport, "stdio");
        assert_eq!(docs.command.as_deref(), Some("npx"));
        assert_eq!(docs.args, Some(vec!["docs".to_string()]));
        assert_eq!(docs.env, Some(object(json!({"K": "v"}))));
        assert!(docs.enabled && docs.approval.is_none());
        assert_eq!(docs.path, state_file(&account_files));

        let listing = add(
            &account(),
            &account_files,
            USER,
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
        let text = fs::read_to_string(state_file(&account_files)).unwrap();
        assert!(
            text.contains("\"oauthAccount\""),
            "unrelated keys kept: {text}"
        );
        assert!(text.find("\"docs\"").unwrap() < text.find("\"sentry\"").unwrap());
        assert!(provider_settings::backup_of(&state_file(&account_files)).exists());

        let error = set_enabled(
            &account(),
            &account_files,
            USER,
            "docs",
            false,
        )
        .unwrap_err();
        assert!(error.contains("no switch"), "{error}");

        let listing = remove(&account(), &account_files, USER, "docs").unwrap();
        assert_eq!(
            listing
                .servers
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>(),
            ["sentry"]
        );
        assert!(remove(&account(), &account_files, USER, "docs").is_err());
        assert!(add(
            &account(),
            &account_files,
            PROJECT,
            "x",
            &object(json!({"command": "x"}))
        )
        .is_err());
        assert!(add(
            &account(),
            &account_files,
            USER,
            "bad id",
            &object(json!({"command": "x"}))
        )
        .is_err());
        assert!(add(
            &account(),
            &account_files,
            USER,
            "noway",
            &object(json!({"args": []}))
        )
        .is_err());
        // A missing .claude.json lists nothing rather than failing.
        let empty = site_of(home.path(), &home.path().join("other"));
        assert!(list(&account(), &empty)
            .unwrap()
            .servers
            .is_empty());
    }

    #[test]
    fn claude_project_approval_counts_only_in_a_trusted_folder_and_one_name_is_one_row() {
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let account_files = site_in(home.path());
        fs::create_dir_all(&account_files.folder).unwrap();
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
                state_file(&account_files),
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
        let listing = list(&scope, &account_files).unwrap();
        let sentry = listing.servers.iter().find(|s| s.id == "sentry").unwrap();
        assert_eq!(sentry.approval, Some("pending"));
        assert!(!sentry.enabled);
        // The local twin is what a chat gets, so it is the only twin listed.
        let twins: Vec<_> = listing.servers.iter().filter(|s| s.id == "twin").collect();
        assert_eq!(twins.len(), 1, "{listing:?}");
        assert_eq!(twins[0].source, LOCAL);
        assert_eq!(twins[0].url.as_deref(), Some("https://mine"));

        // Once the account trusts the folder the same file approves it.
        write_account(true);
        let listing = list(&scope, &account_files).unwrap();
        let sentry = listing.servers.iter().find(|s| s.id == "sentry").unwrap();
        assert_eq!(sentry.approval, Some("approved"));
        assert!(sentry.enabled);

        // An approval in the account's own settings counts without trust.
        write_account(false);
        fs::write(
            account_files.folder.join("settings.json"),
            r#"{"enabledMcpjsonServers": ["sentry"]}"#,
        )
        .unwrap();
        let listing = list(&scope, &account_files).unwrap();
        assert_eq!(
            listing.servers.iter().find(|s| s.id == "sentry").unwrap().approval,
            Some("approved")
        );
    }

    #[test]
    fn native_workbench_services_mcp_claude_project_reads_mcp_json_local_entries_and_approvals() {
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let account_files = site_in(home.path());
        fs::create_dir_all(&account_files.folder).unwrap();
        let scope = Scope::Project {
            path: project.path().to_path_buf(),
        };
        let key = project.path().to_string_lossy().into_owned();
        fs::write(
            state_file(&account_files),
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
            account_files.folder.join("settings.json"),
            "{\"enabledMcpjsonServers\": [\"blessed\"]}",
        )
        .unwrap();

        let listing = list(&scope, &account_files).unwrap();
        let by_id = |id: &str| listing.servers.iter().find(|s| s.id == id).unwrap();
        assert_eq!(listing.servers.len(), 4, "{listing:?}");
        assert_eq!(by_id("shared").source, PROJECT);
        assert_eq!(by_id("shared").transport, "sse");
        assert_eq!(by_id("shared").approval, Some("pending"));
        assert!(
            !by_id("shared").enabled,
            "a pending server is not approved"
        );
        assert_eq!(by_id("rejected").approval, Some("rejected"));
        assert!(!by_id("rejected").enabled);
        assert_eq!(by_id("blessed").approval, Some("approved"));
        assert_eq!(by_id("blessed").transport, "http");
        assert_eq!(by_id("shared").path, project.path().join(".mcp.json"));
        assert_eq!(by_id("chrome").source, LOCAL);
        assert!(!by_id("chrome").enabled);
        assert_eq!(by_id("chrome").path, state_file(&account_files));

        // A rejection in the shared settings.json outranks the local file, so
        // switching that server on is refused by name rather than written for
        // nothing.
        let error = set_enabled(
            &scope,
            &account_files,
            PROJECT,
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
            &scope,
            &account_files,
            PROJECT,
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
            &scope,
            &account_files,
            PROJECT,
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
            serde_json::from_str(&fs::read_to_string(state_file(&account_files)).unwrap()).unwrap();
        assert_eq!(
            root["projects"][&key]["hasTrustDialogAccepted"],
            json!(true),
            "switching on trusts the folder, or Claude ignores the approval"
        );

        // A local server is switched through .claude.json's project entry.
        let listing = set_enabled(
            &scope,
            &account_files,
            LOCAL,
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
            serde_json::from_str(&fs::read_to_string(state_file(&account_files)).unwrap()).unwrap();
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
            &scope,
            &account_files,
            LOCAL,
            "nope",
            true
        )
        .is_err());
        // A user server can be switched off for this one project too.
        set_enabled(
            &scope,
            &account_files,
            USER,
            "user-one",
            true,
        )
        .unwrap();
        let root: Value =
            serde_json::from_str(&fs::read_to_string(state_file(&account_files)).unwrap()).unwrap();
        assert_eq!(root["projects"][&key]["disabledMcpServers"], json!([]));

        // Adding and removing in each project file.
        let listing = add(
            &scope,
            &account_files,
            LOCAL,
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
            (LOCAL, "stdio")
        );
        let root: Value =
            serde_json::from_str(&fs::read_to_string(state_file(&account_files)).unwrap()).unwrap();
        assert_eq!(
            root["projects"][&key]["mcpServers"]["local-two"]["type"],
            json!("stdio")
        );
        let listing = add(
            &scope,
            &account_files,
            PROJECT,
            "shared-two",
            &object(json!({"type": "http", "url": "https://t"})),
        )
        .unwrap();
        assert_eq!(
            listing
                .servers
                .iter()
                .filter(|s| s.source == PROJECT)
                .count(),
            4
        );
        let listing = remove(
            &scope,
            &account_files,
            PROJECT,
            "shared-two",
        )
        .unwrap();
        assert_eq!(
            listing
                .servers
                .iter()
                .filter(|s| s.source == PROJECT)
                .count(),
            3
        );
        let listing = remove(&scope, &account_files, LOCAL, "chrome").unwrap();
        assert!(!listing.servers.iter().any(|s| s.id == "chrome"));
        // A user server may be added from a project too; it lands at the top level.
        add(
            &scope,
            &account_files,
            USER,
            "u",
            &object(json!({"command": "u"})),
        )
        .unwrap();
        let root: Value =
            serde_json::from_str(&fs::read_to_string(state_file(&account_files)).unwrap()).unwrap();
        assert_eq!(root["mcpServers"]["u"]["command"], json!("u"));

        // A fresh project with nothing configured lists nothing and can start a .mcp.json.
        let bare = tempfile::tempdir().unwrap();
        let bare_scope = Scope::Project {
            path: bare.path().to_path_buf(),
        };
        assert!(list(&bare_scope, &account_files)
            .unwrap()
            .servers
            .is_empty());
        let listing = add(
            &bare_scope,
            &account_files,
            PROJECT,
            "first",
            &object(json!({"command": "f"})),
        )
        .unwrap();
        assert_eq!(listing.servers[0].approval, Some("pending"));
        assert!(bare.path().join(".mcp.json").is_file());
        assert!(list(
            &Scope::Project {
                path: "relative".into()
            },
            &account_files
        )
        .is_err());
    }

    #[test]
    fn native_workbench_services_mcp_claude_sign_ins_are_read_from_the_credentials_file() {
        let home = tempfile::tempdir().unwrap();
        let account_files = site_in(home.path());
        fs::create_dir_all(&account_files.folder).unwrap();
        let far = now_ms() + 3_600_000;
        fs::write(
            state_file(&account_files),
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
            account_files.folder.join(".credentials.json"),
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
        let listing = list(&account(), &account_files).unwrap();
        assert_eq!(auth_shown(&listing, "fresh"), Some(Auth::SignedIn));
        assert_eq!(auth_shown(&listing, "renewable"), Some(Auth::SignedIn));
        assert_eq!(auth_shown(&listing, "forever"), Some(Auth::SignedIn));
        assert_eq!(auth_shown(&listing, "stale"), Some(Auth::Expired));
        assert_eq!(auth_shown(&listing, "blank"), Some(Auth::NotSignedIn));
        assert_eq!(auth_shown(&listing, "unknown"), Some(Auth::NotSignedIn));
        assert_eq!(auth_shown(&listing, "local"), None, "stdio has no sign-in");
        // Local servers of a project are read against the same file.
        let project = tempfile::tempdir().unwrap();
        let key = project.path().to_string_lossy().into_owned();
        fs::write(
            state_file(&account_files),
            serde_json::to_string(&json!({"projects": {key: {"mcpServers": {
                "fresh": {"type": "http", "url": "https://f"}
            }}}}))
            .unwrap(),
        )
        .unwrap();
        let scope = Scope::Project {
            path: project.path().to_path_buf(),
        };
        let listing = list(&scope, &account_files).unwrap();
        assert_eq!(auth_shown(&listing, "fresh"), Some(Auth::SignedIn));
        // No credentials file at all: every remote server is not signed in.
        fs::remove_file(account_files.folder.join(".credentials.json")).unwrap();
        let listing = list(&scope, &account_files).unwrap();
        assert_eq!(auth_shown(&listing, "fresh"), Some(Auth::NotSignedIn));
    }

    #[test]
    fn native_workbench_mcp_a_plugin_server_another_plugin_also_brings_is_marked_as_the_same_server() {
        let home = tempfile::tempdir().unwrap();
        let acct = account_with_shared_slack(home.path());
        let listing = list(&account(), &acct).unwrap();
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
            acct.folder.join(".credentials.json"),
            json!({"mcpOAuth": {"slack|1": {"serverName": "plugin:design:slack", "accessToken": "t", "refreshToken": "r"}}})
                .to_string(),
        )
        .unwrap();
        let listing = list(&account(), &acct).unwrap();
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
        let started = mcp_servers::login_with(&program, &Claude, &acct, "plugin:design:slack", false)
            .await
            .unwrap();
        assert_eq!(started.url.as_deref(), Some("https://slack.example/oauth"));
    }

    #[tokio::test]
    async fn signing_in_to_a_repository_server_approves_it_for_that_run() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let mut site = account_with_shared_slack(home.path());
        // Claude Code 2.1.358 refuses one that is not approved.
        let program = home.path().join("claude-cli");
        fs::write(
            &program,
            r#"#!/bin/sh
if [ "$*" = '--settings {"enabledMcpjsonServers":["wiki"]} mcp login wiki' ]; then echo 'Open https://wiki.example/oauth to sign in'; sleep 5
elif [ "$*" = 'mcp login wiki' ]; then echo '"wiki" is from .mcp.json and awaiting approval.'; exit 1
fi
"#,
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let project = home.path().join("repo");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join(".mcp.json"), json!({"mcpServers": {"wiki": {"type": "http", "url": "https://wiki.example/mcp"}}}).to_string()).unwrap();
        site.scope = Scope::Project { path: project.clone() };
        let started = mcp_servers::login_with(&program, &Claude, &site, "wiki", false).await.unwrap();
        assert_eq!(started.url.as_deref(), Some("https://wiki.example/oauth"));
        assert!(!project.join(".claude").exists(), "the repository's files stay as they are");
        site.scope = Scope::Account { profile_id: None };
        let refused = mcp_servers::login_with(&program, &Claude, &site, "wiki", false).await.unwrap_err();
        assert!(refused.contains("awaiting approval"), "{refused}");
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
        mcp_servers::login_with(&program, &Claude, &acct, "plugin:engineering:slack", false)
            .await
            .unwrap();
        let ran_in = PathBuf::from(fs::read_to_string(&seen).unwrap().trim());
        assert_eq!(ran_in.canonicalize().unwrap(), crate::workbench::profiles::account_folder().canonicalize().unwrap());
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
        let refused = mcp_servers::login_with(&program, &Claude, &acct, "plugin:engineering:pagerduty", false)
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
        let mut servers = list(&account(), &acct).unwrap().servers;
        // Claude kept engineering's Slack, and a connector replaced PagerDuty.
        let loaded = ["plugin:engineering:slack".to_string()].into_iter().collect();
        apply_loaded(&mut servers, &loaded);
        let find = |id: &str| servers.iter().find(|s| s.id == id).unwrap();
        assert_eq!(find("plugin:engineering:slack").duplicate_of, None);
        assert_eq!(find("plugin:design:slack").duplicate_of.as_deref(), Some("plugin:engineering:slack"));
        assert!(find("plugin:engineering:pagerduty").not_loaded.is_some());
        assert!(find("plugin:design:slack").not_loaded.is_none());
    }
}

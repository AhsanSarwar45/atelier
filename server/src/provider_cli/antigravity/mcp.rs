//! The MCP servers Antigravity loads: `config/mcp_config.json` in the account's
//! folder, `.agents/mcp_config.json` in a project, and the same file in each
//! plugin. `"disabled": true` switches one off.

use std::path::PathBuf;

use serde_json::{json, Map, Value};

use super::mcp_signin::SignIns;
use super::{plugins, Antigravity};
use crate::provider_cli::mcp::{
    check_id, comes_with_a_plugin, entries, not_defined, object_at, unknown_place, Action, Mcp, McpPlace, McpSignIn, Server,
};
use crate::provider_cli::{Site, Support};
use crate::workbench::provider_settings::{load_json, rewrite_json};

/// In a plugin's folder. The other two are below `config` and `.agents`.
pub const FILE: &str = "mcp_config.json";

const USER: &str = "user";
const PROJECT: &str = "project";
/// Named `<plugin>_<server>`.
const PLUGIN: &str = "plugin";

const ACCOUNT_PLACES: &[McpPlace] = &[McpPlace { source: USER, label: "Account" }];
const PROJECT_PLACES: &[McpPlace] = &[McpPlace { source: PROJECT, label: "Project" }];

impl Mcp for Antigravity {
    fn places(&self, project: bool) -> &'static [McpPlace] {
        if project { PROJECT_PLACES } else { ACCOUNT_PLACES }
    }

    fn list(&self, site: &Site) -> Result<Vec<Server>, String> {
        let mut servers = self.defined(site)?;
        for server in &mut servers {
            server.actions = vec![Action::Switch, Action::Remove];
        }
        servers.extend(plugins::servers(site));
        let sign_ins = SignIns::of(&site.folder);
        for server in &mut servers {
            sign_ins.offer(server);
        }
        Ok(servers)
    }

    fn defined(&self, site: &Site) -> Result<Vec<Server>, String> {
        let path = file(site);
        let place = self.places(site.project().is_some())[0];
        let root = load_json(&path)?;
        let sign_ins = SignIns::of(&site.folder);
        let noted = |(id, config): (&str, &Value)| {
            let mut server = server(id, place, &path, config);
            sign_ins.note(&mut server);
            server
        };
        Ok(entries(root.get("mcpServers")).map(noted).collect())
    }

    fn brought(&self, site: &Site) -> Result<Vec<Server>, String> {
        let mut servers = self.defined(&site.of_account())?;
        servers.extend(plugins::servers(site));
        let sign_ins = SignIns::of(&site.folder);
        servers.iter_mut().for_each(|server| sign_ins.note(server));
        Ok(servers)
    }

    /// It has no setting for one chat.
    fn leave_out(&self, _: &[Server]) -> Option<Value> {
        None
    }

    /// A remote server's address is `serverUrl`, and there is no `type`: what
    /// is there says how it is reached.
    fn add(&self, site: &Site, source: &str, id: &str, config: &Map<String, Value>) -> Result<(), String> {
        let path = file_for(site, source)?;
        if config.get("type").is_some_and(|kind| kind == "sse" || kind == "ws") {
            return Err("Antigravity CLI connects to a remote MCP server only over streamable HTTP.".into());
        }
        let mut entry = Map::new();
        for (key, value) in config.iter().filter(|(key, _)| *key != "type") {
            entry.insert(if key == "url" { "serverUrl".into() } else { key.clone() }, value.clone());
        }
        rewrite_json(&path, |root| {
            object_at(root, "mcpServers")?.insert(id.to_string(), Value::Object(entry));
            Ok(())
        })
    }

    fn remove(&self, site: &Site, source: &str, id: &str) -> Result<(), String> {
        change(site, source, id, |servers| {
            servers.shift_remove(id);
        })
    }

    fn switch(&self, site: &Site, source: &str, id: &str, on: bool) -> Result<(), String> {
        change(site, source, id, |servers| {
            let Some(entry) = servers.get_mut(id).and_then(Value::as_object_mut) else { return };
            if on {
                entry.shift_remove("disabled");
            } else {
                entry.insert("disabled".into(), json!(true));
            }
        })
    }

    fn in_account(&self, source: &str) -> bool {
        source == USER
    }

    fn changed(&self) {}

    fn sign_in(&self) -> Support<McpSignIn> {
        Support::Yes(&McpSignIn::Code(&Antigravity))
    }
}

/// One entry of a file, with the address and the switch as Antigravity writes
/// them.
pub fn server(id: &str, place: McpPlace, path: &std::path::Path, config: &Value) -> Server {
    let mut read = Server::of_entry(id, place, path, config);
    if let Some(url) = config.get("serverUrl").and_then(Value::as_str) {
        read.url = Some(url.into());
        read.transport = "http".into();
    }
    read.enabled = config.get("disabled") != Some(&Value::Bool(true));
    read
}

fn file(site: &Site) -> PathBuf {
    match site.project() {
        Some(project) => project.join(".agents").join(FILE),
        None => site.folder.join("config").join(FILE),
    }
}

fn file_for(site: &Site, source: &str) -> Result<PathBuf, String> {
    let places = Antigravity.places(site.project().is_some());
    if places.iter().any(|place| place.source == source) { Ok(file(site)) } else { Err(unknown_place(places, site, source)) }
}

fn change(site: &Site, source: &str, id: &str, edit: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
    if source == PLUGIN {
        return Err(comes_with_a_plugin(id));
    }
    check_id(id)?;
    let path = file_for(site, source)?;
    rewrite_json(&path, |root| {
        let servers = root.get_mut("mcpServers").and_then(Value::as_object_mut).filter(|servers| servers.contains_key(id));
        edit(servers.ok_or_else(|| not_defined(&path, id))?);
        Ok(())
    })
}

/// A plugin's server, under the name the agent calls it by.
pub fn of_plugin(plugin: &str, name: &str, path: &std::path::Path, config: &Value) -> Server {
    let mut read = server(&format!("{plugin}_{name}"), McpPlace { source: PLUGIN, label: "" }, path, config);
    read.name = name.into();
    read.from = format!("{plugin} plugin");
    read.plugin = Some(plugin.into());
    read
}

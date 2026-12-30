//! The MCP servers of an account. DeepSeek Harness keeps none of its own that
//! a chat in Atelier would use, so Atelier has a file for them in the
//! account's folder, and `mcp.mjs` connects each chat to them.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::{kept, DeepSeek};
use crate::provider_cli::mcp::{check_id, entries, not_defined, object_at, unknown_place, Action, Mcp, McpPlace, McpSignIn, Server};
use crate::provider_cli::{Site, Support};
use crate::workbench::provider_settings::{load_json, rewrite_json};

const SERVERS: &str = "mcpServers";
const PLACES: &[McpPlace] = &[McpPlace { source: "user", label: "Account" }];

fn file(account: &Path) -> PathBuf {
    kept(account, "mcp.json")
}

impl Mcp for DeepSeek {
    fn places(&self, project: bool) -> &'static [McpPlace] {
        if project { &[] } else { PLACES }
    }

    fn list(&self, site: &Site) -> Result<Vec<Server>, String> {
        let mut servers = self.defined(site)?;
        for server in &mut servers {
            server.actions = vec![Action::Switch, Action::Remove];
        }
        Ok(servers)
    }

    fn defined(&self, site: &Site) -> Result<Vec<Server>, String> {
        let Some(place) = self.places(site.project().is_some()).first() else { return Ok(Vec::new()) };
        let path = file(&site.folder);
        let root = load_json(&path)?;
        let server = |(id, config): (&str, &Value)| Server { enabled: config["disabled"] != true, ..Server::of_entry(id, *place, &path, config) };
        Ok(entries(root.get(SERVERS)).map(server).collect())
    }

    fn brought(&self, site: &Site) -> Result<Vec<Server>, String> {
        self.defined(&site.of_account())
    }

    fn leave_out(&self, servers: &[Server]) -> Option<Value> {
        let ids: Vec<&String> = servers.iter().map(|server| &server.id).collect();
        Some(json!({"deepseek": {"mcp": {"leaveOut": ids}}}))
    }

    fn add(&self, site: &Site, source: &str, id: &str, config: &Map<String, Value>) -> Result<(), String> {
        let path = file_for(site, source)?;
        if config.get("type").is_some_and(|kind| kind == "sse" || kind == "ws") {
            return Err("DeepSeek Harness connects to a remote MCP server only over streamable HTTP.".into());
        }
        let entry = config.iter().filter(|(key, _)| *key != "type").map(|(key, value)| (key.clone(), value.clone())).collect();
        rewrite_json(&path, |root| {
            object_at(root, SERVERS)?.insert(id.to_string(), Value::Object(entry));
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

    fn in_account(&self, _: &str) -> bool {
        true
    }

    fn changed(&self) {}

    fn sign_in(&self) -> Support<McpSignIn> {
        Support::No("DeepSeek Harness cannot sign in to an MCP server. Add the server with a token in its headers.")
    }
}

fn file_for(site: &Site, source: &str) -> Result<PathBuf, String> {
    let places = DeepSeek.places(site.project().is_some());
    if places.iter().any(|place| place.source == source) { Ok(file(&site.folder)) } else { Err(unknown_place(places, site, source)) }
}

fn change(site: &Site, source: &str, id: &str, edit: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
    check_id(id)?;
    let path = file_for(site, source)?;
    rewrite_json(&path, |root| {
        let servers = root.get_mut(SERVERS).and_then(Value::as_object_mut).filter(|servers| servers.contains_key(id));
        edit(servers.ok_or_else(|| not_defined(&path, id))?);
        Ok(())
    })
}

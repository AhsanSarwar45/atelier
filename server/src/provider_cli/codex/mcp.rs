//! The MCP servers Codex loads: the tables `[mcp_servers.<id>]` in the
//! account's `config.toml` or a trusted project's `.codex/config.toml`, and
//! those that come with the account's plugins. `enabled = false` switches one
//! off.
//!
//! Codex keeps its sign-ins in the keyring of the operating system (service
//! "Codex MCP Credentials") and falls back to `.credentials.json` in the
//! account's folder, keyed by server, with `server_name` inside. When the file
//! has no entry the keyring may still, so `codex mcp list --json` is asked for
//! its `auth_status`. Token values are never logged or answered.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Map, Value};

use super::plugins;
use super::Codex;
use crate::provider_cli::mcp::{
    check_id, comes_with_a_plugin, entries, epoch_ms, filled, not_defined, now_ms, plugin_server_files,
    read_credentials, unknown_place, with_plugin_root, Action, Auth, Mcp, McpPlace, McpSignIn, Server, SignInCommand,
};
use crate::provider_cli::{plain, Run, Site, Support};
use crate::workbench::provider_settings::{item_to_json, load_toml, rewrite_toml, set_toml};

const USER: &str = "user";
const PROJECT: &str = "project";
/// Keeps the name the plugin gives it.
const PLUGIN: &str = "plugin";

const ACCOUNT_PLACES: &[McpPlace] = &[McpPlace { source: USER, label: "Account" }];
const PROJECT_PLACES: &[McpPlace] = &[McpPlace { source: PROJECT, label: "Project" }];

/// Where a plugin's manifest may be.
const MANIFESTS: &[&str] = &[".codex-plugin/plugin.json", ".claude-plugin/plugin.json"];
const ROOT_VARIABLES: &[&str] = &["${PLUGIN_ROOT}", "${CLAUDE_PLUGIN_ROOT}"];

/// How long `codex mcp list --json` is given to answer for the sign-ins the
/// file could not tell.
const LIST_WITHIN: Duration = Duration::from_secs(5);

/// Codex treats a token due to expire this soon as already expired.
const EXPIRY_SLACK_MS: u64 = 30_000;

/// The keys Codex 0.153 reads under `[mcp_servers.<id>]`. Anything else makes
/// Codex refuse its whole config at start-up, which is worse than refusing
/// here.
const KEYS: &[&str] = &[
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

/// The sign-in states Codex prints, server by server, or none when it could
/// not be run.
type Statuses<'a> = &'a dyn Fn(&Site) -> Option<HashMap<String, String>>;

impl Mcp for Codex {
    fn places(&self, project: bool) -> &'static [McpPlace] {
        if project { PROJECT_PLACES } else { ACCOUNT_PLACES }
    }

    fn list(&self, site: &Site) -> Result<Vec<Server>, String> {
        list_with(site, &printed_statuses)
    }

    fn ask_sign_ins(&self, site: &Site, servers: &mut [Server]) {
        ask_with(site, servers, &printed_statuses);
    }

    fn defined(&self, site: &Site) -> Result<Vec<Server>, String> {
        let path = config_file(site);
        let place = self.places(site.project().is_some())[0];
        let document = load_toml(&path)?;
        let table = document.get("mcp_servers").and_then(|item| item.as_table_like());
        let server = |(id, item): (&str, &toml_edit::Item)| {
            let config = item_to_json(item);
            Server {
                enabled: config.get("enabled") != Some(&Value::Bool(false)),
                headers: config.get("http_headers").and_then(Value::as_object).cloned(),
                ..Server::of_entry(id, place, &path, &config)
            }
        };
        let mut servers = table.into_iter().flat_map(|table| table.iter()).map(server).collect::<Vec<_>>();
        note_sign_ins(site, &mut servers);
        Ok(servers)
    }

    fn brought(&self, site: &Site) -> Result<Vec<Server>, String> {
        let account = site.of_account();
        let mut servers = with_bundled(&account, self.defined(&account)?)?;
        note_sign_ins(&account, &mut servers);
        Ok(servers)
    }

    /// Codex takes settings for one thread, on top of its files.
    fn leave_out(&self, servers: &[Server]) -> Option<Value> {
        let (mut own, mut plugins) = (Map::new(), Map::new());
        for server in servers {
            match &server.plugin {
                Some(plugin) => {
                    let plugin = plugins.entry(plugin).or_insert_with(|| json!({"enabled": true, "mcp_servers": {}}));
                    plugin["mcp_servers"][&server.id] = json!({"enabled": false});
                }
                None => {
                    // The whole entry: Codex does not read the file of a folder
                    // it does not trust, and refuses half an entry.
                    let mut entry = server.config.clone();
                    entry["enabled"] = json!(false);
                    own.insert(server.id.clone(), entry);
                }
            }
        }
        Some(json!({"atelier": {"config": {"mcp_servers": own, "plugins": plugins}}}))
    }

    fn add(&self, site: &Site, source: &str, id: &str, config: &Map<String, Value>) -> Result<(), String> {
        let path = file_for(site, source)?;
        if let Some(unknown) = config.keys().find(|key| !KEYS.contains(&key.as_str())) {
            return Err(format!("Codex CLI does not know the server setting \"{unknown}\""));
        }
        rewrite_toml(&path, |document| {
            set_toml(document.as_item_mut(), &["mcp_servers", id], &Value::Object(config.clone()))
        })
    }

    fn remove(&self, site: &Site, source: &str, id: &str) -> Result<(), String> {
        if source == PLUGIN {
            return Err(comes_with_a_plugin(id));
        }
        edit(site, source, id, &["mcp_servers", id], &Value::Null)
    }

    fn switch(&self, site: &Site, source: &str, id: &str, on: bool) -> Result<(), String> {
        check_id(id)?;
        if source == PLUGIN && site.project().is_none() {
            return switch_bundled(site, id, on);
        }
        edit(site, source, id, &["mcp_servers", id, "enabled"], &if on { Value::Null } else { json!(false) })
    }

    fn in_account(&self, source: &str) -> bool {
        source == USER
    }

    fn changed(&self) {}

    fn sign_in(&self) -> Support<McpSignIn> {
        Support::Yes(&McpSignIn::Command(&Codex))
    }
}

impl SignInCommand for Codex {
    fn verb(&self, out: bool) -> &'static [&'static str] {
        if out { &["mcp", "logout"] } else { &["mcp", "login"] }
    }

    fn approving(&self, site: &Site, _: &str) -> Vec<String> {
        trusting(site)
    }

    fn names(&self, _: &Site, id: &str) -> Result<Vec<String>, String> {
        check_id(id).map(|()| vec![id.to_string()])
    }

    fn unknown(&self, _: &str) -> bool {
        false
    }

    fn refused(&self, _: &Site, _: &str, said: String) -> String {
        said
    }
}

/// Codex reads `.codex/config.toml` only in a folder it trusts: the arguments
/// that make a project one for this run.
fn trusting(site: &Site) -> Vec<String> {
    let Some(project) = site.project() else { return Vec::new() };
    let trusted = toml_edit::InlineTable::from_iter([("trust_level", "trusted")]);
    let projects = toml_edit::InlineTable::from_iter([(project.to_string_lossy().as_ref(), trusted)]);
    vec!["-c".into(), format!("projects={}", projects.to_string().trim())]
}

fn config_file(site: &Site) -> PathBuf {
    site.project().map_or_else(|| site.folder.join("config.toml"), |project| project.join(".codex/config.toml"))
}

fn file_for(site: &Site, source: &str) -> Result<PathBuf, String> {
    let places = Codex.places(site.project().is_some());
    if places.iter().any(|place| place.source == source) { Ok(config_file(site)) } else { Err(unknown_place(places, site, source)) }
}

/// Sets one value of a server its file already defines.
fn edit(site: &Site, source: &str, id: &str, key: &[&str], value: &Value) -> Result<(), String> {
    check_id(id)?;
    let path = file_for(site, source)?;
    rewrite_toml(&path, |document| {
        if !has(document, id) {
            return Err(not_defined(&path, id));
        }
        set_toml(document.as_item_mut(), key, value)
    })
}

fn has(document: &toml_edit::DocumentMut, id: &str) -> bool {
    document
        .get("mcp_servers")
        .and_then(|item| item.as_table_like())
        .is_some_and(|table| table.get(id).is_some_and(|item| item.is_table_like()))
}

fn list_with(site: &Site, statuses: Statuses) -> Result<Vec<Server>, String> {
    let mut servers = Codex.defined(site)?;
    if site.project().is_none() {
        servers = with_bundled(site, servers)?;
    }
    note_sign_ins(site, &mut servers);
    ask_with(site, &mut servers, statuses);
    for server in &mut servers {
        server.actions.push(Action::Switch);
        server.offer_sign_in();
        if server.source != PLUGIN {
            server.actions.push(Action::Remove);
        }
    }
    Ok(servers)
}

fn ask_with(site: &Site, servers: &mut [Server], statuses: Statuses) {
    let mut asked = None;
    for server in servers.iter_mut().filter(|server| server.is_remote() && server.auth.is_none()) {
        let printed = asked.get_or_insert_with(|| statuses(site)).as_ref().and_then(|by_id| by_id.get(&server.id));
        server.auth = Some(if printed.is_some_and(|status| status == "o_auth") { Auth::SignedIn } else { Auth::NotSignedIn });
    }
}

/// An account's servers, with those of its plugins.
fn with_bundled(site: &Site, mut servers: Vec<Server>) -> Result<Vec<Server>, String> {
    for server in bundled(site)? {
        // A server of the account's own by the same name is the one Codex starts.
        if !servers.iter().any(|own| own.id == server.id) {
            servers.push(server);
        }
    }
    Ok(servers)
}

/// The servers that come with the plugins an account has installed and
/// switched on. Codex switches one off with
/// `[plugins."<plugin>".mcp_servers.<name>] enabled = false`.
fn bundled(site: &Site) -> Result<Vec<Server>, String> {
    let config = item_to_json(load_toml(&site.folder.join("config.toml"))?.as_item());
    let off = |table: Option<&Value>| table.and_then(|table| table.get("enabled")) == Some(&Value::Bool(false));
    let mut servers: Vec<Server> = Vec::new();
    for (id, dir) in plugins::installed_copies(&site.folder) {
        let own = config.get("plugins").and_then(|plugins| plugins.get(&id));
        if off(own) {
            continue;
        }
        for (file, defined) in plugin_server_files(&dir, MANIFESTS) {
            for (name, config) in entries(Some(&defined)) {
                if servers.iter().any(|server| server.id == name) {
                    continue;
                }
                let config = with_plugin_root(config, &dir, ROOT_VARIABLES);
                let mut server = Server::of_entry(name, McpPlace { source: PLUGIN, label: "" }, &file, &config);
                server.from = format!("{} plugin", id.split('@').next().unwrap_or(&id));
                server.enabled = !off(own.and_then(|own| own.get("mcp_servers")).and_then(|servers| servers.get(name)));
                server.plugin = Some(id.clone());
                servers.push(server);
            }
        }
    }
    servers.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(servers)
}

/// Switches a server that comes with an installed plugin.
fn switch_bundled(site: &Site, id: &str, on: bool) -> Result<(), String> {
    let (plugin, _) = plugins::installed_copies(&site.folder)
        .into_iter()
        .find(|(_, dir)| plugin_server_files(dir, MANIFESTS).iter().any(|(_, defined)| entries(Some(defined)).any(|(name, _)| name == id)))
        .ok_or_else(|| format!("no installed plugin has a server called {id}"))?;
    rewrite_toml(&site.folder.join("config.toml"), |document| {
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
        entry["enabled"] = toml_edit::value(on);
        Ok(())
    })
}

fn credentials(site: &Site) -> Vec<Value> {
    read_credentials(&site.folder.join(".credentials.json")).values().cloned().collect()
}

/// Notes what the account is signed in to, as far as a file tells it.
fn note_sign_ins(site: &Site, servers: &mut [Server]) {
    let store = credentials(site);
    for server in servers.iter_mut().filter(|server| server.is_remote()) {
        server.auth = auth_of(&store, &server.id);
    }
}

/// What the file says about one server, or `None` when it has no entry and
/// the keyring must be asked through the CLI.
fn auth_of(store: &[Value], id: &str) -> Option<Auth> {
    let entry = store
        .iter()
        .find(|entry| entry.get("server_name").and_then(Value::as_str) == Some(id))?;
    if !filled(entry.get("client_id")) {
        return Some(Auth::NotSignedIn);
    }
    let due = epoch_ms(entry.get("expires_at"))
        .is_some_and(|expires_at| expires_at.saturating_sub(EXPIRY_SLACK_MS) <= now_ms());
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

fn printed_statuses(site: &Site) -> Option<HashMap<String, String>> {
    // No unit test runs the real program.
    if cfg!(test) {
        return None;
    }
    let mut run = Run::new(&Codex).ok()?;
    run.args(trusting(site)).args(["mcp", "list", "--json"]);
    let printed: Value = serde_json::from_slice(&plain::printed(run, site, LIST_WITHIN)?).ok()?;
    let status = |server: &Value| Some((server.get("name")?.as_str()?.to_string(), server.get("auth_status")?.as_str()?.to_string()));
    Some(printed.as_array()?.iter().filter_map(status).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_cli::account::{Account, Added};
    use crate::workbench::mcp_servers::{self, Listing};
    use crate::workbench::provider_settings::Scope;
    use std::fs;
    use std::path::Path;

    /// `site`'s account or project, whichever `scope` names.
    fn at(scope: &Scope, site: &Site) -> Site {
        Site { scope: scope.clone(), ..site.clone() }
    }

    fn list(scope: &Scope, site: &Site) -> Result<Listing, String> {
        mcp_servers::list(&Codex, &at(scope, site))
    }

    fn add(scope: &Scope, site: &Site, source: &str, id: &str, config: &Map<String, Value>) -> Result<Listing, String> {
        mcp_servers::add(&Codex, &at(scope, site), source, id, config)
    }

    fn remove(scope: &Scope, site: &Site, source: &str, id: &str) -> Result<Listing, String> {
        mcp_servers::remove(&Codex, &at(scope, site), source, id)
    }

    fn set_enabled(scope: &Scope, site: &Site, source: &str, id: &str, on: bool) -> Result<Listing, String> {
        mcp_servers::set_enabled(&Codex, &at(scope, site), source, id, on)
    }

    fn list_with(scope: &Scope, site: &Site, statuses: Statuses) -> Result<Listing, String> {
        super::list_with(&at(scope, site), statuses).map(|servers| Listing { servers, places: &[], elsewhere: Vec::new() })
    }

    #[test]
    fn signing_in_to_a_repository_server_trusts_its_folder_for_that_run() {
        let folder = PathBuf::from("/x");
        let account = Account::Added(Added { id: "work".into(), name: "Work".into(), folder: folder.clone(), person: None });
        let mut site = Site { scope: Scope::Account { profile_id: None }, home: folder.clone(), folder, account };
        assert!(Codex.approving(&site, "wiki").is_empty());
        let path = r#"/home/me/a.b "c" \d"#;
        site.scope = Scope::Project { path: path.into() };
        let args = Codex.approving(&site, "wiki");
        assert_eq!(args[0], "-c");
        let read: toml_edit::DocumentMut = args[1].parse().unwrap();
        assert_eq!(read["projects"][path]["trust_level"].as_str(), Some("trusted"), "{}", args[1]);
    }

    fn site_in(home: &Path) -> Site {
        let folder = home.join("codex");
        let person = Added { id: "work".into(), name: "Work".into(), folder: folder.clone(), person: None };
        Site { scope: account(), home: home.to_path_buf(), folder, account: Account::Added(person) }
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

    #[test]
    fn native_workbench_services_mcp_codex_edits_config_toml_tables_and_keeps_comments() {
        let home = tempfile::tempdir().unwrap();
        let account_files = site_in(home.path());
        fs::create_dir_all(&account_files.folder).unwrap();
        let file = account_files.folder.join("config.toml");
        fs::write(
            &file,
            "# mine\nmodel = \"gpt-5\" # pinned\n\n[mcp_servers.linear]\nurl = \"https://mcp.linear.app/mcp\"\n\n[mcp_servers.blender]\ncommand = \"blender-mcp\"\nenabled = false\n",
        )
        .unwrap();
        let listing = list(&account(), &account_files).unwrap();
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
        assert_eq!(linear.source, USER);
        assert_eq!(linear.path, file);
        let blender = &listing.servers[1];
        assert_eq!(
            (blender.transport.as_str(), blender.enabled),
            ("stdio", false)
        );
        assert_eq!(blender.command.as_deref(), Some("blender-mcp"));

        let listing = add(
            &account(),
            &account_files,
            USER,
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
        assert!(crate::workbench::provider_settings::backup_of(&file).exists());

        let listing = set_enabled(
            &account(),
            &account_files,
            USER,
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
            &account(),
            &account_files,
            USER,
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
            &account(),
            &account_files,
            USER,
            "nope",
            true
        )
        .is_err());

        let listing = remove(&account(), &account_files, USER, "linear").unwrap();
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
        assert!(remove(&account(), &account_files, USER, "linear").is_err());
        let error = add(
            &account(),
            &account_files,
            USER,
            "odd",
            &object(json!({"command": "x", "type": "stdio"})),
        )
        .unwrap_err();
        assert!(error.contains("\"type\""), "{error}");
        assert!(add(
            &account(),
            &account_files,
            "local",
            "x",
            &object(json!({"command": "x"}))
        )
        .is_err());

        // A project's own file, started from nothing.
        let project = tempfile::tempdir().unwrap();
        let scope = Scope::Project {
            path: project.path().to_path_buf(),
        };
        assert!(list(&scope, &account_files)
            .unwrap()
            .servers
            .is_empty());
        let listing = add(
            &scope,
            &account_files,
            PROJECT,
            "here",
            &object(json!({"url": "https://h", "bearer_token_env_var": "TOKEN"})),
        )
        .unwrap();
        assert_eq!(listing.servers[0].source, PROJECT);
        assert_eq!(
            listing.servers[0].path,
            project.path().join(".codex/config.toml")
        );
        assert_eq!(
            fs::read_to_string(project.path().join(".codex/config.toml")).unwrap(),
            "[mcp_servers.here]\nurl = \"https://h\"\nbearer_token_env_var = \"TOKEN\"\n"
        );
        assert!(add(
            &scope,
            &account_files,
            USER,
            "x",
            &object(json!({"command": "x"}))
        )
        .is_err());
        // A malformed file is refused and left alone.
        fs::write(&file, "model = \n").unwrap();
        assert!(list(&account(), &account_files).is_err());
        assert!(add(
            &account(),
            &account_files,
            USER,
            "x",
            &object(json!({"command": "x"}))
        )
        .is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "model = \n");
    }

    #[test]
    fn native_workbench_services_mcp_codex_sign_ins_come_from_the_file_then_the_cli() {
        let home = tempfile::tempdir().unwrap();
        let account_files = site_in(home.path());
        fs::create_dir_all(&account_files.folder).unwrap();
        let now = now_ms();
        fs::write(
            account_files.folder.join("config.toml"),
            "[mcp_servers.fresh]\nurl = \"https://f\"\n[mcp_servers.soon]\nurl = \"https://s\"\n[mcp_servers.renewable]\nurl = \"https://r\"\n[mcp_servers.noclient]\nurl = \"https://n\"\n[mcp_servers.keyring]\nurl = \"https://k\"\n[mcp_servers.unknown]\nurl = \"https://u\"\n[mcp_servers.local]\ncommand = \"x\"\n",
        )
        .unwrap();
        fs::write(
            account_files.folder.join(".credentials.json"),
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
        let status: Statuses = &|site: &Site| {
            asked.set(asked.get() + 1);
            assert_eq!(site.folder, account_files.folder);
            assert_eq!(site.scope, account());
            Some(HashMap::from([
                ("keyring".to_string(), "o_auth".to_string()),
                ("unknown".to_string(), "not_logged_in".to_string()),
                ("local".to_string(), "o_auth".to_string()),
            ]))
        };
        let listing = list_with(&account(), &account_files, status).unwrap();
        assert_eq!(auth_shown(&listing, "fresh"), Some(Auth::SignedIn));
        assert_eq!(
            auth_shown(&listing, "soon"),
            Some(Auth::Expired),
            "due within 30 s"
        );
        assert_eq!(auth_shown(&listing, "renewable"), Some(Auth::SignedIn));
        assert_eq!(auth_shown(&listing, "noclient"), Some(Auth::NotSignedIn));
        assert_eq!(auth_shown(&listing, "keyring"), Some(Auth::SignedIn));
        assert_eq!(auth_shown(&listing, "unknown"), Some(Auth::NotSignedIn));
        assert_eq!(auth_shown(&listing, "local"), None, "stdio is never asked");
        assert_eq!(asked.get(), 1, "the program is run once per listing");
        // A program that cannot answer leaves the rest not signed in.
        let listing = list_with(&account(), &account_files, &|_| None).unwrap();
        assert_eq!(auth_shown(&listing, "fresh"), Some(Auth::SignedIn));
        assert_eq!(auth_shown(&listing, "keyring"), Some(Auth::NotSignedIn));
        // Nothing to ask about: the program is not run at all.
        asked.set(0);
        fs::write(
            account_files.folder.join("config.toml"),
            "[mcp_servers.fresh]\nurl = \"https://f\"\n",
        )
        .unwrap();
        let listing = list_with(&account(), &account_files, status).unwrap();
        assert_eq!(auth_shown(&listing, "fresh"), Some(Auth::SignedIn));
        assert_eq!(asked.get(), 0);
        // The real program, when it is here, answers or is skipped in time.
        if crate::provider_cli::installed_at(&Codex).is_some() {
            let answer = printed_statuses(&account_files);
            assert!(answer.is_none() || answer.is_some_and(|by_id| by_id.len() <= 1));
        }
    }

    #[tokio::test]
    async fn native_workbench_services_mcp_login_answers_a_failed_command_with_its_last_line() {
        let home = tempfile::tempdir().unwrap();
        let account_files = site_in(home.path());
        // `codex mcp login` for a server nobody configured ends at once with an
        // error; the answer names it rather than claiming a login started.
        // Skipped when the program is not on this machine.
        if crate::provider_cli::installed_at(&Codex).is_none() {
            return;
        }
        fs::create_dir_all(&account_files.folder).unwrap();
        let answer = mcp_servers::login(&Codex, &account_files, "no-such-server-here", false).await;
        match answer {
            Err(error) => assert!(error.starts_with("codex mcp login failed"), "{error}"),
            Ok(started) => assert!(started.started, "a slow start still counts as started"),
        }
    }

    #[test]
    fn native_workbench_mcp_servers_lists_and_switches_codex_plugin_servers() {
        let home = tempfile::tempdir().unwrap();
        let files = site_in(home.path());
        let copy = files.folder.join("plugins/cache/market/notes/1.0.0");
        fs::create_dir_all(copy.join(".codex-plugin")).unwrap();
        fs::write(copy.join(".codex-plugin/plugin.json"), r#"{"name":"notes"}"#).unwrap();
        fs::write(
            copy.join(".mcp.json"),
            r#"{"mcpServers":{"notes-db":{"command":"node","args":["${PLUGIN_ROOT}/db.js"]},"docs":{"url":"https://docs.example/mcp"}}}"#,
        )
        .unwrap();
        // A switched-off plugin brings no servers.
        let off = files.folder.join("plugins/cache/market/quiet/1.0.0");
        fs::create_dir_all(off.join(".codex-plugin")).unwrap();
        fs::write(off.join(".codex-plugin/plugin.json"), r#"{"name":"quiet","mcpServers":{"hush":{"command":"x"}}}"#).unwrap();
        fs::write(files.folder.join("config.toml"), "[plugins.\"quiet@market\"]\nenabled = false\n").unwrap();

        let listing = list_with(&account(), &files, &|_| None).unwrap();
        let db = listing.servers.iter().find(|s| s.id == "notes-db").expect("listed under its own name");
        assert_eq!(db.source, PLUGIN);
        assert_eq!(db.plugin.as_deref(), Some("notes@market"));
        assert!(db.enabled);
        assert_eq!(db.args.as_deref().unwrap()[0], format!("{}/db.js", copy.display()));
        assert!(listing.servers.iter().any(|s| s.id == "docs" && s.transport == "http"));
        assert!(!listing.servers.iter().any(|s| s.id == "hush"));

        let listing = set_enabled(&account(), &files, PLUGIN, "notes-db", false).unwrap();
        assert!(!listing.servers.iter().find(|s| s.id == "notes-db").unwrap().enabled);
        let written = fs::read_to_string(files.folder.join("config.toml")).unwrap();
        assert!(written.contains("[plugins.\"notes@market\".mcp_servers.notes-db]"), "{written}");
        assert!(written.contains("enabled = false"));
        assert!(remove(&account(), &files, PLUGIN, "notes-db").is_err());
    }
}

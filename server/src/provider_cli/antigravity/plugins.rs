//! Antigravity's plugins. An account's are in `config/plugins`, and
//! `config/config.json` holds their switches; a project's are in
//! `.agents/plugins`. The program has no command that lists the marketplaces of
//! its maker, so they are read from the page that shows them.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use regex::Regex;
use serde_json::Value;

use super::local::SWITCHES;
use super::marketplaces::Added;
use super::{marketplaces, mcp, run, Antigravity};
use crate::provider_cli::mcp::{entries, Server};
use crate::provider_cli::plugins::{
    run_cli, run_cli_json, shelves, Add, Item, Kind, KindList, Kinds, Layout, Listing, Marketplaces, Offered, Origin, Outcome, Plugins, Source,
    QUICK_CLI, SLOW_CLI,
};
use crate::provider_cli::{Site, Support};
use crate::workbench::item_detail::{fill_from_folder, github_readme, github_repo, read_json, text, PluginDetail};
use crate::workbench::provider_settings::Scope;

static LAYOUT: Layout = Layout { manifest: "plugin.json", servers: mcp::FILE, server_url: "serverUrl", hooks: "hooks.json" };

const ADD: Add = Add {
    title: "Install plugin",
    what: "Install a plugin by name, GitHub URL, or local path",
    placeholder: "name@marketplace, URL, or path",
};

/// Where the program keeps the plugins it comes with.
const BUILT_IN: &str = "antigravity-cli/builtin";

pub const OF_THE_ACCOUNT: &str = "Antigravity CLI's plugins are changed in the settings of its account.";

const OFFICIAL: &str = "antigravity-plugins-official";

/// The page of the marketplaces, and the variable that names another one.
const CATALOGUE: &str = "https://antigravity.google/docs/marketplace.md";
const CATALOGUE_VARIABLE: &str = "ATELIER_AGY_MARKETPLACE";
const PATIENCE: Duration = Duration::from_secs(8);
const KEEP: Duration = Duration::from_secs(10 * 60);

impl Plugins for Antigravity {
    fn layout(&self) -> &'static Layout {
        &LAYOUT
    }

    /// A project shows the account's plugins beside its own. The program is
    /// asked about the account alone, so nothing runs in the project's folder.
    fn kinds<'a>(&'a self, site: &'a Site) -> BoxFuture<'a, Result<Kinds, String>> {
        Box::pin(async move {
            let plugins = |items| KindList { kind: Kind::Plugins, label: "Plugins", add: Some(ADD), cannot_add: None, items };
            let Some(project) = site.project() else {
                let (items, marketplaces) = tokio::join!(installed(site), marketplaces::list(site));
                return Ok(Kinds { kinds: vec![plugins(items?), marketplaces], ..Kinds::default() });
            };
            let mut items = installed(site).await?;
            items.extend(in_project(project));
            items.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(Kinds { kinds: vec![plugins(items)], fixed: true, ..Kinds::default() })
        })
    }

    fn switch<'a>(&'a self, site: &'a Site, id: &'a str, on: bool) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(change(site, if on { "enable" } else { "disable" }, name_in(id), QUICK_CLI))
    }

    fn install<'a>(&'a self, site: &'a Site, id: &'a str) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            let added = marketplaces::added(&site.folder);
            match id.split_once('@').and_then(|(name, from)| Some((name, marketplaces::named(&added, from)?))) {
                Some((name, from)) => marketplaces::install(site, name, from).await,
                None => change(site, "install", id, SLOW_CLI).await,
            }
        })
    }

    fn uninstall<'a>(&'a self, site: &'a Site, id: &'a str) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(change(site, "uninstall", name_in(id), SLOW_CLI))
    }

    fn browse<'a>(&'a self, site: &'a Site) -> BoxFuture<'a, Result<Listing, String>> {
        Box::pin(async move {
            let (have, published, (mut entries, mut unreachable)) = tokio::join!(installed(site), catalogue(), marketplaces::offered(site));
            let have: HashSet<String> = have?.into_iter().map(|item| item.name).collect();
            match published {
                Ok(offered) => entries.extend(offered.iter().cloned()),
                Err(why) => unreachable.push(format!("Couldn't load Antigravity CLI's marketplace: {why}")),
            }
            entries.sort_by_key(|entry| entry.title.to_lowercase());
            for entry in &mut entries {
                entry.installed = have.contains(&entry.name);
            }
            Ok(Listing {
                categories: shelves(&entries, |entry| &entry.category),
                marketplaces: shelves(&entries, |entry| &entry.marketplace),
                entries,
                unreachable,
                refreshing: false,
            })
        })
    }

    fn install_offered<'a>(&'a self, site: &'a Site, id: &'a str, _: Origin<'a>) -> BoxFuture<'a, Result<Outcome, String>> {
        self.install(site, id)
    }

    fn detail<'a>(&'a self, site: &'a Site, id: &'a str) -> BoxFuture<'a, Result<PluginDetail, String>> {
        Box::pin(async move {
            let (name, marketplace) = id.split_once('@').unwrap_or((id, ""));
            let mut detail = PluginDetail { id: id.into(), name: name.into(), marketplace: marketplace.into(), ..PluginDetail::default() };
            let mut all = installed(site).await?;
            all.extend(site.project().map(in_project).unwrap_or_default());
            let plugin = all.into_iter().find(|item| item.name == name);
            // The catalogue only adds to what the plugin's own files say.
            let offered = if marketplaces::named(&marketplaces::added(&site.folder), marketplace).is_some() {
                marketplaces::offered(site).await.0
            } else {
                catalogue().await.map(|offered| offered.as_ref().clone()).unwrap_or_default()
            };
            let offered = offered.iter().find(|entry| entry.id == id || (marketplace.is_empty() && entry.name == name));
            if let Some(entry) = offered {
                detail.title = entry.title.clone();
                detail.description = entry.description.clone();
                detail.category = entry.category.clone();
                detail.author = entry.author.clone();
                detail.homepage = entry.homepage.clone();
                detail.marketplace = entry.marketplace.clone();
            }
            if let Some(plugin) = plugin {
                detail.installed = true;
                if detail.marketplace.is_empty() {
                    detail.marketplace = plugin.marketplace.clone().unwrap_or_default();
                }
                fill_from_folder(&mut detail, &plugin.path);
            } else if let Some((repo, path)) = github_repo(&detail.homepage) {
                detail.repository = detail.homepage.clone();
                detail.readme = github_readme(&repo, &path).await.ok().flatten();
            }
            if detail.title.is_empty() {
                detail.title = detail.name.clone();
            }
            Ok(detail)
        })
    }

    fn marketplaces(&self) -> Support<dyn Marketplaces> {
        Support::Yes(&Antigravity)
    }
}

/// The program knows an installed plugin by its name alone.
fn name_in(id: &str) -> &str {
    id.split_once('@').map_or(id, |(name, _)| name)
}

/// Every command of the program is about the account's own plugins.
async fn change(site: &Site, verb: &str, id: &str, within: Duration) -> Result<Outcome, String> {
    if site.project().is_some() {
        return Err(OF_THE_ACCOUNT.into());
    }
    if id.is_empty() || id.starts_with('-') {
        return Err(format!("\"{id}\" is not the name of a plugin."));
    }
    run_cli(run(&["plugin", verb, id])?, site, within).await
}

fn account_of(site: &Site) -> Site {
    let profile_id = Some(site.account.id().to_string()).filter(|_| site.account != crate::provider_cli::Account::System);
    Site { scope: Scope::Account { profile_id }, ..site.clone() }
}

async fn installed(site: &Site) -> Result<Vec<Item>, String> {
    let listed = run_cli_json(run(&["plugin", "list", "--json"])?, &account_of(site), QUICK_CLI).await?;
    let added = marketplaces::added(&site.folder);
    Ok(listed.as_array().into_iter().flatten().filter_map(|row| item(row, &site.folder, &added)).collect())
}

fn item(row: &Value, folder: &Path, added: &[Added]) -> Option<Item> {
    let name = Some(text(row.get("name"))).filter(|name| !name.is_empty())?;
    let path = PathBuf::from(text(row.get("path")));
    let built_in = path.starts_with(folder.join(BUILT_IN));
    let manifest = read_json(&path.join(LAYOUT.manifest)).unwrap_or_default();
    let shown = |value: Option<&Value>| Some(text(value)).filter(|text| !text.is_empty());
    let source = shown(row.get("source"));
    let marketplace = source.as_ref().and_then(|source| match added.iter().find(|marketplace| marketplace.id == *source) {
        Some(marketplace) => Some(marketplace.name.clone()),
        None => Some(source.clone()).filter(|source| source.starts_with("antigravity-plugins-")),
    });
    Some(Item {
        // As its marketplace offers it.
        id: source.filter(|_| marketplace.is_some()).map_or_else(|| name.clone(), |source| format!("{name}@{source}")),
        name,
        description: shown(manifest.get("description")),
        path,
        enabled: Some(row.get("enabled") != Some(&Value::Bool(false))),
        version: shown(row.get("version")),
        marketplace,
        source: Some(Source::User),
        removable: built_in.then_some(false),
        badge: built_in.then_some("Built-in"),
        ..Item::default()
    })
}

/// The plugins in a project's own folder. They are always on.
fn in_project(project: &Path) -> Vec<Item> {
    let read = |dir: PathBuf| {
        let manifest = read_json(&dir.join(LAYOUT.manifest))?;
        let shown = |key: &str| Some(text(manifest.get(key))).filter(|text| !text.is_empty());
        let name = shown("name").or_else(|| Some(dir.file_name()?.to_str()?.to_string()))?;
        Some(Item {
            id: name.clone(),
            name,
            description: shown("description"),
            path: dir,
            enabled: Some(true),
            version: shown("version"),
            source: Some(Source::Project),
            removable: Some(false),
            ..Item::default()
        })
    };
    folders(&project.join(".agents/plugins")).into_iter().filter_map(read).collect()
}

fn folders(of: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(of).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect();
    found.sort();
    found
}

/// The names of the account's plugins.
pub fn names(account: &Path) -> Vec<String> {
    folders(&account.join("config/plugins")).iter().map(|dir| name_of(dir)).collect()
}

/// The MCP servers of the plugins that are on, read from their files.
pub fn servers(site: &Site) -> Vec<Server> {
    let switches = read_json(&site.folder.join(SWITCHES)).unwrap_or_default();
    let on = |name: &str| switches["plugins"][name]["enabled"] != Value::Bool(false);
    let of_account = folders(&site.folder.join("config/plugins")).into_iter().filter(|dir| on(&name_of(dir)));
    let of_project = site.project().map(|project| folders(&project.join(".agents/plugins"))).unwrap_or_default();
    let read = |dir: PathBuf| {
        let (plugin, file) = (name_of(&dir), dir.join(LAYOUT.servers));
        let servers = read_json(&file).unwrap_or_default();
        entries(servers.get("mcpServers")).map(|(name, config)| mcp::of_plugin(&plugin, name, &file, config)).collect::<Vec<_>>()
    };
    of_account.chain(of_project).flat_map(read).collect()
}

/// What a plugin calls itself, or the name of its folder.
fn name_of(dir: &Path) -> String {
    let own = text(read_json(&dir.join(LAYOUT.manifest)).unwrap_or_default().get("name"));
    if own.is_empty() { dir.file_name().unwrap_or_default().to_string_lossy().into_owned() } else { own }
}

/// What the marketplaces offer, as it was at most ten minutes ago.
async fn catalogue() -> Result<Arc<Vec<Offered>>, String> {
    static LAST: Mutex<Option<(Instant, Arc<Vec<Offered>>)>> = Mutex::new(None);
    let last = || LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((_, offered)) = last().as_ref().filter(|(at, _)| at.elapsed() < KEEP) {
        return Ok(offered.clone());
    }
    let address = std::env::var(CATALOGUE_VARIABLE).unwrap_or_else(|_| CATALOGUE.into());
    let client = reqwest::Client::builder().timeout(PATIENCE).build().map_err(|error| error.to_string())?;
    let answer = client.get(address).send().await.and_then(|answer| answer.error_for_status()).map_err(|error| error.to_string())?;
    let offered = offered_on(&answer.text().await.map_err(|error| error.to_string())?);
    if offered.is_empty() {
        return Err("its page lists no plugins.".into());
    }
    let offered = Arc::new(offered);
    *last() = Some((Instant::now(), offered.clone()));
    Ok(offered)
}

/// The plugins on that page. Each has a heading, then who publishes it, its
/// shelf, what it does and a link that names its marketplace and its id.
fn offered_on(page: &str) -> Vec<Offered> {
    let link = Regex::new(r"\(antigravity://customizations/marketplaces/([\w.-]+)/plugins/([\w.-]+)").expect("a valid pattern");
    let docs = Regex::new(r"^\[(?:Docs|Guide)\]\((\S+?)[\s)]").expect("a valid pattern");
    let read = |block: &str| {
        let lines: Vec<&str> = block.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("![")).collect();
        let at = lines.iter().position(|line| link.is_match(line))?;
        let named = link.captures(lines[at])?;
        let (marketplace, name) = (named[1].to_string(), named[2].to_string());
        let about = |line: usize| lines.get(line).filter(|_| line < at).map(|text| text.to_string()).unwrap_or_default();
        let homepage = lines[at + 1..].iter().find_map(|line| docs.captures(line)).map(|found| match &found[1] {
            page if page.starts_with('/') => format!("https://antigravity.google{page}"),
            page => page.to_string(),
        });
        Some(Offered {
            id: format!("{name}@{marketplace}"),
            name,
            title: about(0),
            // A partner's own name is only in the plugin's title.
            author: if marketplace == OFFICIAL { about(1) } else { String::new() },
            category: about(2),
            description: lines[at.min(3)..at].join(" "),
            homepage: homepage.unwrap_or_default(),
            marketplace,
            known: true,
            ..Offered::default()
        })
    };
    let mut offered: Vec<Offered> = page.split("\n### ").skip(1).filter_map(read).collect();
    offered.sort_by_key(|entry| entry.title.to_lowercase());
    offered.dedup_by(|a, b| a.id == b.id);
    offered
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_cli::Account;
    use serde_json::json;

    const PAGE: &str = r#"# Marketplace

### Install one

Some words.

## Browse Marketplace plugins

![](https://example.com/icon.svg)

### Sentry

Partner

Developer Tools

Find and fix errors.

[Open in Antigravity](antigravity://customizations/marketplaces/antigravity-plugins-partners/plugins/sentry "Open Sentry")

[Docs](https://github.com/getsentry/plugin "View documentation")

### Firebase

Google

Build with Google

Build an app.

[Open in Antigravity](antigravity://customizations/marketplaces/antigravity-plugins-official/plugins/firebase "Open Firebase")

[Guide](/docs/build-with-google/#firebase "View in Build with Google")

* * *

## Next steps
"#;

    #[test]
    fn the_page_of_the_marketplaces_lists_what_can_be_installed() {
        let offered = offered_on(PAGE);
        let ids: Vec<_> = offered.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, ["firebase@antigravity-plugins-official", "sentry@antigravity-plugins-partners"]);
        let [firebase, sentry] = &offered[..] else { unreachable!() };
        assert_eq!((firebase.author.as_str(), sentry.author.as_str()), ("Google", ""));
        assert_eq!((sentry.title.as_str(), sentry.category.as_str(), sentry.description.as_str()), ("Sentry", "Developer Tools", "Find and fix errors."));
        assert_eq!(firebase.homepage, "https://antigravity.google/docs/build-with-google/#firebase");
        assert_eq!(sentry.homepage, "https://github.com/getsentry/plugin");
    }

    #[test]
    fn a_built_in_plugin_can_be_switched_off_and_not_removed() {
        let row = |path: &str| item(&json!({"name": "swarm", "enabled": false, "version": "1.0", "source": "builtin", "path": path}), Path::new("/g"), &[]).unwrap();
        let built_in = row("/g/antigravity-cli/builtin/plugins/swarm");
        assert_eq!((built_in.enabled, built_in.removable, built_in.marketplace), (Some(false), Some(false), None));
        assert_eq!((built_in.id.as_str(), row("/g/config/plugins/swarm").removable), ("swarm", None));
    }

    #[test]
    fn an_installed_plugin_has_the_id_its_marketplace_offers_it_by() {
        let from = |source: &str| {
            let added = [Added { id: "custom-a".into(), name: "Zoo".into(), source: String::new() }];
            let row = json!({"name": "firebase", "source": source, "path": "/g/config/plugins/firebase"});
            let plugin = item(&row, Path::new("/g"), &added).unwrap();
            (plugin.id, plugin.marketplace.unwrap_or_default())
        };
        assert_eq!(from("antigravity-plugins-official"), ("firebase@antigravity-plugins-official".into(), "antigravity-plugins-official".into()));
        assert_eq!(from("custom-a"), ("firebase@custom-a".into(), "Zoo".into()));
        assert_eq!(from("https://example.com/firebase"), ("firebase".into(), String::new()));
        assert_eq!(name_in("firebase@custom-a"), "firebase");
    }

    #[test]
    fn a_plugin_brings_its_servers_while_it_is_on() {
        let folder = tempfile::tempdir().unwrap();
        let write = |path: &str, body: Value| {
            let path = folder.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body.to_string()).unwrap();
        };
        let site = Site { scope: Scope::Account { profile_id: None }, home: folder.path().into(), folder: folder.path().into(), account: Account::System };
        write("config/plugins/notes/plugin.json", json!({"name": "notes"}));
        write("config/plugins/notes/mcp_config.json", json!({"mcpServers": {"search": {"serverUrl": "https://example.com/mcp"}}}));
        let [server] = &servers(&site)[..] else { panic!("one server") };
        assert_eq!((server.id.as_str(), server.plugin.as_deref(), server.url.as_deref()), ("notes_search", Some("notes"), Some("https://example.com/mcp")));
        write("config/config.json", json!({"plugins": {"notes": {"enabled": false}}}));
        assert!(servers(&site).is_empty());
    }
}

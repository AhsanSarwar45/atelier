//! Claude's plugins and the marketplaces they come from.
//!
//! They are listed from Claude's own records (`plugins/installed_plugins.json`,
//! `plugins/known_marketplaces.json`, the `plugins/synced` manifests) and from
//! the settings files that switch them on, so the screen shows what a chat
//! would load. Claude's own CLI moves them, which keeps its records consistent
//! with each other; `set_enabled_in_settings` is for when the CLI is not there.
//!
//! The catalogue (bw-6ecp.7) lists what the marketplaces offer: the account's
//! own, from the copies Claude keeps on disk, and those Anthropic publishes,
//! fetched, so they are there before anybody has added one. A marketplace is a
//! `.claude-plugin/marketplace.json`: `name`, `owner`, and a `plugins` array
//! whose entries carry `name`, `description`, `category`, `version` and the
//! rest. Nothing is shown about a plugin that its own marketplace does not say.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use serde_json::{Map, Value};

use super::Claude;
use crate::provider_cli::plugins::{
    run_cli, shelves, Item, KindList, Kinds, Layout, Listing, Marketplaces, Offered, Origin, Outcome, Plugins, Source, QUICK_CLI, SLOW_CLI,
};
use crate::provider_cli::{Run, Site, Support};
use crate::workbench::item_detail::{self, entry_place, fill_from_entry, fill_from_folder, github_repo, Place, PluginDetail};
use crate::workbench::provider_defaults::atomic_write;
use crate::workbench::provider_settings::backup_of;

const MANIFEST: &str = ".claude-plugin/plugin.json";
const MARKETPLACE: &str = ".claude-plugin/marketplace.json";
/// Where the plugins claude.ai syncs to the account say they are from.
const SYNCED: &str = "synced";

/// How long to wait on a published marketplace before listing without it.
const PATIENCE: Duration = Duration::from_secs(8);

/// The marketplaces Anthropic publishes, known without anybody typing them in.
///
/// Claude Code adds the first of these itself the first time it is run
/// interactively; the others are its community directory and its own demo
/// marketplace. Here they can be browsed before they are added; installing
/// from one still adds it through Claude's own CLI.
const PUBLISHED: [&str; 3] = [
    "anthropics/claude-plugins-official",
    "anthropics/claude-plugins-community",
    "anthropics/claude-code",
];

/// How long a fetched marketplace is reused before it is asked for again.
const KEEP: Duration = Duration::from_secs(10 * 60);

static LAYOUT: Layout = Layout { manifest: MANIFEST, servers: ".mcp.json", server_url: "url", hooks: "hooks/hooks.json" };

impl Plugins for Claude {
    fn layout(&self) -> &'static Layout {
        &LAYOUT
    }

    fn kinds<'a>(&'a self, site: &'a Site) -> BoxFuture<'a, Result<Kinds, String>> {
        Box::pin(async { Ok(Kinds { kinds: kinds(site), ..Kinds::default() }) })
    }

    fn switch<'a>(&'a self, site: &'a Site, id: &'a str, on: bool) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            match claude(site, &["plugin", if on { "enable" } else { "disable" }, id], QUICK_CLI).await {
                Ok(outcome) if outcome.ok => Ok(outcome),
                // The CLI is not there or refused: the switch is one key in
                // the settings file, so it is set there directly.
                _ => {
                    let settings = site.project().map_or_else(|| site.folder.join("settings.json"), |project| project.join(PROJECT_SETTINGS[0]));
                    set_enabled_in_settings(&settings, id, on)?;
                    Ok(Outcome::switched_in(&settings, on))
                }
            }
        })
    }

    fn install<'a>(&'a self, site: &'a Site, id: &'a str) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move { claude(site, &["plugin", "install", id], SLOW_CLI).await })
    }

    fn uninstall<'a>(&'a self, site: &'a Site, id: &'a str) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move { claude(site, &["plugin", "uninstall", id], SLOW_CLI).await })
    }

    fn browse<'a>(&'a self, site: &'a Site) -> BoxFuture<'a, Result<Listing, String>> {
        Box::pin(async { Ok(browse(&site.folder).await) })
    }

    /// `plugin install` cannot reach into a marketplace it has never heard of,
    /// so one the account does not have is added first.
    fn install_offered<'a>(&'a self, site: &'a Site, id: &'a str, from: Origin<'a>) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            if !from.known && !from.marketplace.is_empty() {
                let added = self.add(site, from.marketplace).await?;
                if !added.ok {
                    return Ok(added);
                }
            }
            self.install(site, id).await
        })
    }

    fn detail<'a>(&'a self, site: &'a Site, id: &'a str) -> BoxFuture<'a, Result<PluginDetail, String>> {
        Box::pin(async move {
            // The folder the list shows, so the page of an installed or synced
            // plugin is read from exactly what a chat loads.
            let installed_at = plugins(site).into_iter().find(|plugin| plugin.id == id).map(|plugin| plugin.path);
            Ok(detail(&site.folder, installed_at, id).await)
        })
    }

    fn marketplaces(&self) -> Support<dyn Marketplaces> {
        Support::Yes(&Claude)
    }
}

impl Marketplaces for Claude {
    fn add<'a>(&'a self, site: &'a Site, source: &'a str) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move { claude(site, &["plugin", "marketplace", "add", source], SLOW_CLI).await })
    }

    fn remove<'a>(&'a self, site: &'a Site, name: &'a str) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move { claude(site, &["plugin", "marketplace", "remove", name], QUICK_CLI).await })
    }
}

/// Runs Claude's own CLI for the account or the project.
async fn claude(site: &Site, words: &[&str], within: Duration) -> Result<Outcome, String> {
    let mut run = Run::new(&Claude)?;
    let flag = if words[1] == "marketplace" { "--scope" } else { "-s" };
    run.args(words).args([flag, if site.project().is_some() { "project" } else { "user" }]);
    run_cli(run, site, within).await
}

/// The settings files of a project that switch plugins on, in the order they
/// are read.
const PROJECT_SETTINGS: [&str; 2] = [".claude/settings.json", ".claude/settings.local.json"];

fn kinds(site: &Site) -> Vec<KindList> {
    let marketplaces = match site.project() {
        None => added_marketplaces(&site.folder, &site.folder.join("settings.json")),
        Some(project) => declared_marketplaces(&PROJECT_SETTINGS.map(|file| project.join(file)), &site.folder),
    };
    vec![KindList::plugins(plugins(site)), KindList::marketplaces(marketplaces)]
}

/// The plugins of the account, or those the project switches on or off.
fn plugins(site: &Site) -> Vec<Item> {
    match site.project() {
        None => account_plugins(&site.folder),
        Some(project) => declared_plugins(&PROJECT_SETTINGS.map(|file| project.join(file)), &site.folder),
    }
}

/// An account's plugins. A synced one that is switched off is also a bare
/// `enabledPlugins` entry; the synced one says more, so it stands in for it.
fn account_plugins(account_dir: &Path) -> Vec<Item> {
    let settings = account_dir.join("settings.json");
    let synced = synced_plugins(account_dir, &settings);
    let mut plugins = installed_plugins(account_dir, &settings);
    plugins.retain(|plugin| !synced.iter().any(|one| one.id == plugin.id));
    plugins.extend(synced);
    plugins.sort_by(|a, b| a.id.cmp(&b.id));
    plugins
}

/// The Claude plugins a chat on this account loads, as the name each gives
/// itself and the folder it is in (bw-xrffk.1). A project's own settings files
/// switch a plugin on or off for that project, over what the account says.
pub(super) fn loaded_plugins(account_dir: &Path, project: Option<&Path>) -> Vec<(String, PathBuf)> {
    let mut overrides = Map::new();
    if let Some(project) = project {
        for file in PROJECT_SETTINGS {
            overrides.extend(enabled_plugins(&read_object(&project.join(file))));
        }
    }
    account_plugins(account_dir)
        .into_iter()
        .filter(|plugin| {
            overrides
                .get(&plugin.id)
                .and_then(Value::as_bool)
                .or(plugin.enabled)
                .unwrap_or(false)
        })
        .filter(|plugin| plugin.path.is_dir())
        .map(|plugin| (plugin.name, plugin.path))
        .collect()
}

fn read_object(path: &Path) -> Map<String, Value> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| match value {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default()
}

fn string_of(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// The name and description a plugin gives itself in its manifest.
fn plugin_manifest(install_path: &Path) -> (Option<String>, Option<String>) {
    let manifest = read_object(&install_path.join(MANIFEST));
    (
        manifest.get("name").and_then(string_of),
        manifest.get("description").and_then(string_of),
    )
}

/// `installed_plugins.json` version 2: `{ plugins: { "<id>": [ { scope,
/// installPath, version } ] } }`. Lower versions keep the same keys under
/// `plugins`, with one object instead of a list.
fn installed_records(account_dir: &Path) -> Vec<(String, Map<String, Value>)> {
    let file = read_object(&account_dir.join("plugins/installed_plugins.json"));
    let Some(Value::Object(plugins)) = file.get("plugins") else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for (id, records) in plugins {
        match records {
            Value::Array(items) => {
                for record in items {
                    if let Value::Object(record) = record {
                        rows.push((id.clone(), record.clone()));
                    }
                }
            }
            Value::Object(record) => rows.push((id.clone(), record.clone())),
            _ => {}
        }
    }
    rows
}

fn enabled_plugins(settings: &Map<String, Value>) -> Map<String, Value> {
    match settings.get("enabledPlugins") {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    }
}

fn plugin_item(
    id: &str,
    record: Option<&Map<String, Value>>,
    enabled: Option<bool>,
    source: Source,
    fallback_path: PathBuf,
) -> Item {
    let (short, marketplace) = match id.split_once('@') {
        Some((short, marketplace)) => (short.to_string(), Some(marketplace.to_string())),
        None => (id.to_string(), None),
    };
    let install_path = record
        .and_then(|record| record.get("installPath"))
        .and_then(string_of)
        .map(PathBuf::from);
    let (name, description) = install_path
        .as_deref()
        .map(plugin_manifest)
        .unwrap_or((None, None));
    Item {
        id: id.to_string(),
        name: name.unwrap_or(short),
        description,
        path: install_path.unwrap_or(fallback_path),
        enabled,
        version: record
            .and_then(|record| record.get("version"))
            .and_then(string_of),
        marketplace,
        source: Some(source),
        // A plugin is named by `plugin@marketplace`; only a marketplace has an
        // address of its own.
        origin: None,
        ..Item::default()
    }
}

/// Installed plugins with whether the account's settings enable them. A
/// plugin that is installed but not named in `enabledPlugins` is off, which
/// is how `claude plugin list` reads it too.
fn installed_plugins(account_dir: &Path, settings: &Path) -> Vec<Item> {
    let enabled = enabled_plugins(&read_object(settings));
    let plugins_dir = account_dir.join("plugins");
    let mut items = Vec::new();
    for (id, record) in installed_records(account_dir) {
        let source = match record.get("scope").and_then(Value::as_str) {
            Some("user") | None => Source::User,
            _ => Source::Project,
        };
        let on = enabled.get(&id).and_then(Value::as_bool).unwrap_or(false);
        items.push(plugin_item(
            &id,
            Some(&record),
            Some(on),
            source,
            plugins_dir.clone(),
        ));
    }
    // A plugin the settings switch on or off that is not installed here is
    // still a fact about this account, so it is shown without a version.
    for (id, flag) in &enabled {
        if items.iter().any(|item| item.id == *id) {
            continue;
        }
        items.push(plugin_item(
            id,
            None,
            flag.as_bool(),
            Source::User,
            plugins_dir.clone(),
        ));
    }
    items.sort_by(|a, b| a.id.cmp(&b.id));
    items
}

/// Plugins claude.ai syncs to the account, from each bucket's `manifest.json`
/// under `plugins/synced`. Each loads as `name@synced` and is on unless the
/// settings switch it off; there is no install record to remove, only the
/// switch. A folder is not the name to go by — a later generation is kept as
/// `name~g2` — so the manifest is.
fn synced_plugins(account_dir: &Path, settings: &Path) -> Vec<Item> {
    let enabled = enabled_plugins(&read_object(settings));
    let synced = account_dir.join("plugins/synced");
    let Ok(buckets) = fs::read_dir(&synced) else {
        return Vec::new();
    };
    let mut items: Vec<Item> = Vec::new();
    let mut buckets: Vec<PathBuf> = buckets.flatten().map(|entry| entry.path()).collect();
    buckets.sort();
    for bucket in buckets.iter().filter(|path| path.is_dir()) {
        let manifest = read_object(&bucket.join("manifest.json"));
        let Some(Value::Array(plugins)) = manifest.get("plugins") else {
            continue;
        };
        for plugin in plugins {
            let Some(name) = plugin.get("name").and_then(string_of) else {
                continue;
            };
            let id = format!("{name}@{SYNCED}");
            if items.iter().any(|item| item.id == id) {
                continue;
            }
            let folder = match plugin.get("generation").and_then(Value::as_u64) {
                Some(generation) if generation > 1 => format!("{name}~g{generation}"),
                _ => name.clone(),
            };
            items.push(Item {
                name: name.clone(),
                description: plugin.get("description").and_then(string_of),
                path: bucket.join(folder),
                enabled: Some(enabled.get(&id).and_then(Value::as_bool).unwrap_or(true)),
                version: plugin.get("version").and_then(string_of),
                marketplace: Some(SYNCED.into()),
                source: Some(Source::User),
                removable: Some(false),
                badge: Some("Synced"),
                id,
                ..Item::default()
            });
        }
    }
    items
}

/// Plugins the project's own settings files switch on or off, with what the
/// account has installed for each.
fn declared_plugins(files: &[PathBuf], account_dir: &Path) -> Vec<Item> {
    let installed = installed_records(account_dir);
    let plugins_dir = account_dir.join("plugins");
    let mut items: Vec<Item> = Vec::new();
    for file in files {
        for (id, flag) in enabled_plugins(&read_object(file)) {
            let record = installed
                .iter()
                .find(|(known, _)| *known == id)
                .map(|(_, r)| r);
            let mut item = plugin_item(
                &id,
                record,
                flag.as_bool(),
                Source::Project,
                plugins_dir.clone(),
            );
            if record.is_none() {
                item.path = file.clone();
            }
            // settings.local.json is read after settings.json, so a later
            // flag for the same id is the one that wins.
            match items.iter_mut().find(|known| known.id == item.id) {
                Some(known) => known.enabled = item.enabled,
                None => items.push(item),
            }
        }
    }
    items.sort_by(|a, b| a.id.cmp(&b.id));
    items
}

fn describe_source(source: &Value) -> Option<String> {
    let kind = source.as_object()?.get("source").and_then(string_of)?;
    Some(match origin_of(source) {
        Some(place) => format!("{kind} {place}"),
        None => kind,
    })
}

/// The address the marketplace was added from, whichever key holds it.
fn origin_of(source: &Value) -> Option<String> {
    let object = source.as_object()?;
    ["repo", "url", "path"]
        .iter()
        .find_map(|key| object.get(*key).and_then(string_of))
}

fn marketplace_item(name: &str, entry: &Value, source: Source, fallback_path: PathBuf) -> Item {
    let object = entry.as_object();
    Item {
        id: name.to_string(),
        name: name.to_string(),
        description: object
            .and_then(|o| o.get("source"))
            .and_then(describe_source),
        path: object
            .and_then(|o| o.get("installLocation"))
            .and_then(string_of)
            .map(PathBuf::from)
            .unwrap_or(fallback_path),
        source: Some(source),
        origin: object.and_then(|o| o.get("source")).and_then(origin_of),
        ..Item::default()
    }
}

/// Marketplaces the account has added (`known_marketplaces.json`), plus any
/// its settings declare in `extraKnownMarketplaces` but has not fetched yet.
fn added_marketplaces(account_dir: &Path, settings: &Path) -> Vec<Item> {
    let marketplaces = account_dir.join("plugins/marketplaces");
    let mut items: Vec<Item> = read_object(&account_dir.join("plugins/known_marketplaces.json"))
        .iter()
        .map(|(name, entry)| marketplace_item(name, entry, Source::User, marketplaces.join(name)))
        .collect();
    if let Some(Value::Object(extra)) = read_object(settings).get("extraKnownMarketplaces") {
        for (name, entry) in extra {
            if !items.iter().any(|item| item.id == *name) {
                items.push(marketplace_item(
                    name,
                    entry,
                    Source::User,
                    marketplaces.join(name),
                ));
            }
        }
    }
    items.sort_by(|a, b| a.id.cmp(&b.id));
    items
}

fn declared_marketplaces(files: &[PathBuf], account_dir: &Path) -> Vec<Item> {
    let known = read_object(&account_dir.join("plugins/known_marketplaces.json"));
    let marketplaces = account_dir.join("plugins/marketplaces");
    let mut items: Vec<Item> = Vec::new();
    for file in files {
        if let Some(Value::Object(extra)) = read_object(file).get("extraKnownMarketplaces") {
            for (name, entry) in extra {
                if items.iter().any(|item| item.id == *name) {
                    continue;
                }
                let mut item =
                    marketplace_item(name, entry, Source::Project, marketplaces.join(name));
                if let Some(fetched) = known
                    .get(name)
                    .and_then(|k| k.get("installLocation"))
                    .and_then(string_of)
                {
                    item.path = PathBuf::from(fetched);
                }
                items.push(item);
            }
        }
    }
    items.sort_by(|a, b| a.id.cmp(&b.id));
    items
}

/// Switches one plugin on or off in a settings file. The file's other keys are kept as they are.
fn set_enabled_in_settings(settings: &Path, id: &str, enabled: bool) -> Result<(), String> {
    let existing = match fs::read_to_string(settings) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("{} could not be loaded: {error}", settings.display())),
    };
    let mut object = match existing.as_deref().map(str::trim) {
        None | Some("") => Map::new(),
        Some(text) => match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(map)) => map,
            _ => {
                return Err(format!(
                    "{} is not valid JSON; skipped",
                    settings.display()
                ))
            }
        },
    };
    if !matches!(object.get("enabledPlugins"), Some(Value::Object(_))) {
        object.insert("enabledPlugins".into(), Value::Object(Map::new()));
    }
    if let Some(Value::Object(plugins)) = object.get_mut("enabledPlugins") {
        plugins.insert(id.to_string(), Value::Bool(enabled));
    }
    let mut bytes = serde_json::to_vec_pretty(&Value::Object(object)).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    if existing.is_some() {
        fs::copy(settings, backup_of(settings))
            .map_err(|error| format!("{} could not be backed up: {error}", settings.display()))?;
    }
    atomic_write(settings, &bytes)
}

/// Where a marketplace's manifest is fetched from, given `owner/repo`.
fn manifest_url(repo: &str) -> String {
    format!("https://raw.githubusercontent.com/{repo}/HEAD/.claude-plugin/marketplace.json")
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn text(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

/// A person's name out of the `owner` or `author` object, or the plain string
/// some marketplaces put there instead.
fn person(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(name)) => name.trim().to_string(),
        Some(Value::Object(object)) => text(object.get("name")),
        _ => String::new(),
    }
}

fn words(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|w| w.as_str()).map(str::to_string).collect())
        .unwrap_or_default()
}

/// Every plugin one manifest offers.
///
/// A plugin with no name cannot be installed by name, so it is not offered: an
/// Install button on it would have nothing to pass to the CLI.
fn from_manifest(manifest: &Value, origin: &str, known: bool, installed: &HashSet<String>) -> Vec<Offered> {
    let market = text(manifest.get("name"));
    if market.is_empty() {
        return Vec::new();
    }
    let owner = person(manifest.get("owner"));
    manifest
        .get("plugins")
        .and_then(Value::as_array)
        .map(|list| list.as_slice())
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| {
            let name = text(entry.get("name"));
            if name.is_empty() {
                return None;
            }
            let id = format!("{name}@{market}");
            let title = match text(entry.get("displayName")) {
                shown if shown.is_empty() => name.clone(),
                shown => shown,
            };
            let author = match person(entry.get("author")) {
                who if who.is_empty() => owner.clone(),
                who => who,
            };
            let mut keywords = words(entry.get("keywords"));
            keywords.extend(words(entry.get("tags")));
            Some(Offered {
                installed: installed.contains(&id),
                id,
                name,
                title,
                description: text(entry.get("description")),
                category: text(entry.get("category")),
                keywords,
                version: text(entry.get("version")),
                author,
                homepage: text(entry.get("homepage")),
                marketplace: market.clone(),
                origin: origin.to_string(),
                known,
            })
        })
        .collect()
}

/// The marketplaces this account has, as name → (where its copy is, where it
/// was added from).
fn known_marketplaces(account_dir: &Path) -> HashMap<String, (PathBuf, String)> {
    let file = read_json(&account_dir.join("plugins/known_marketplaces.json"));
    let Some(Value::Object(object)) = file else {
        return HashMap::new();
    };
    object
        .iter()
        .map(|(name, entry)| {
            let source = entry.get("source");
            let origin = ["repo", "url", "path"]
                .iter()
                .find_map(|key| source.and_then(|s| s.get(*key)).and_then(Value::as_str))
                .unwrap_or_default()
                .to_string();
            let place = text(entry.get("installLocation"));
            let path = if place.is_empty() {
                account_dir.join("plugins/marketplaces").join(name)
            } else {
                PathBuf::from(place)
            };
            (name.clone(), (path, origin))
        })
        .collect()
}

/// The ids of the plugins this account has installed, as `name@marketplace`.
fn installed_ids(account_dir: &Path) -> HashSet<String> {
    let file = read_json(&account_dir.join("plugins/installed_plugins.json"));
    match file.as_ref().and_then(|f| f.get("plugins")) {
        Some(Value::Object(object)) => object.keys().cloned().collect(),
        _ => HashSet::new(),
    }
}

/// Everything the account can install: its own marketplaces read off disk, and
/// the published ones fetched.
async fn browse(account_dir: &Path) -> Listing {
    let installed = installed_ids(account_dir);
    let known = known_marketplaces(account_dir);
    let mut entries: Vec<Offered> = Vec::new();
    let mut unreachable: Vec<String> = Vec::new();
    let mut origins: HashSet<String> = HashSet::new();

    for (name, (path, origin)) in &known {
        origins.insert(origin.to_ascii_lowercase());
        let manifest = read_json(&path.join(MARKETPLACE));
        match manifest {
            Some(manifest) => entries.extend(from_manifest(&manifest, origin, true, &installed)),
            // Added but never fetched, or fetched somewhere this cannot see.
            None => unreachable.push(format!("{name} hasn't been downloaded yet")),
        }
    }

    // Fetched side by side, so a slow one costs its own wait and not the sum.
    let wanted: Vec<&str> = PUBLISHED
        .into_iter()
        .filter(|repo| !origins.contains(&repo.to_ascii_lowercase()))
        .collect();
    let fetched = futures::future::join_all(wanted.iter().map(|repo| fetch_kept(repo))).await;
    for (repo, got) in wanted.into_iter().zip(fetched) {
        match got {
            Ok(manifest) => entries.extend(from_manifest(&manifest, repo, false, &installed)),
            Err(why) => unreachable.push(format!("{repo} could not be loaded: {why}")),
        }
    }

    entries.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    entries.dedup_by(|a, b| a.id == b.id);
    Listing {
        categories: shelves(&entries, |e| &e.category),
        marketplaces: shelves(&entries, |e| &e.marketplace),
        entries,
        unreachable,
        refreshing: false,
    }
}

/// One plugin's page (bw-moh1k.1): what its marketplace says, and, when it is
/// on this computer, its own manifest, README and what it adds. A plugin only a
/// published marketplace has is read from GitHub: its README, and nothing it
/// adds until it is installed.
async fn detail(account_dir: &Path, installed_at: Option<PathBuf>, id: &str) -> PluginDetail {
    let (name, market) = id.split_once('@').unwrap_or((id, ""));
    let mut detail = PluginDetail {
        id: id.to_string(),
        name: name.to_string(),
        marketplace: market.to_string(),
        installed: installed_at.is_some() || installed_ids(account_dir).contains(id),
        ..PluginDetail::default()
    };
    let find = |manifest: &Value| -> Option<Value> {
        manifest
            .get("plugins")?
            .as_array()?
            .iter()
            .find(|entry| text(entry.get("name")) == name)
            .cloned()
    };
    let known = known_marketplaces(account_dir);
    let mut entry: Option<Value> = None;
    let mut root: Option<PathBuf> = None;
    let mut repo: Option<String> = None;
    if let Some((path, origin)) = known.get(market) {
        entry = read_json(&path.join(MARKETPLACE)).and_then(|m| find(&m));
        root = Some(path.clone());
        repo = github_of(origin);
    }
    if entry.is_none() {
        for published in PUBLISHED {
            if let Ok(manifest) = fetch_kept(published).await {
                if text(manifest.get("name")) == market {
                    entry = find(&manifest);
                    repo = Some(published.to_string());
                    break;
                }
            }
        }
    }
    if let Some(entry) = &entry {
        fill_from_entry(&mut detail, entry);
    }
    if let Some(dir) = installed_at.filter(|dir| dir.is_dir()) {
        fill_from_folder(&mut detail, &dir);
        detail.installed = true;
        return detail;
    }
    match entry.as_ref().map(|e| entry_place(e, root.as_deref(), repo.as_deref())) {
        Some(Place::Folder(dir)) => fill_from_folder(&mut detail, &dir),
        Some(Place::GitHub { repo, path }) => {
            detail.readme = item_detail::github_readme(&repo, &path).await.ok().flatten();
            if detail.repository.is_empty() {
                detail.repository = if path.is_empty() {
                    format!("https://github.com/{repo}")
                } else {
                    format!("https://github.com/{repo}/tree/HEAD/{path}")
                };
            }
        }
        _ => {}
    }
    if detail.title.is_empty() {
        detail.title = detail.name.clone();
    }
    detail
}

/// `owner/repo` out of the address a marketplace was added from, when that is
/// GitHub.
fn github_of(origin: &str) -> Option<String> {
    if let Some((repo, _)) = github_repo(origin) {
        return Some(repo);
    }
    let parts: Vec<&str> = origin.split('/').collect();
    (parts.len() == 2 && !origin.contains(':') && !origin.starts_with('.') && parts.iter().all(|p| !p.is_empty()))
        .then(|| origin.to_string())
}

/// Published marketplaces fetched recently, so reopening the catalogue is instant.
fn kept() -> &'static Mutex<HashMap<String, (Instant, Arc<Value>)>> {
    static KEPT: OnceLock<Mutex<HashMap<String, (Instant, Arc<Value>)>>> = OnceLock::new();
    KEPT.get_or_init(Default::default)
}

async fn fetch_kept(repo: &str) -> Result<Arc<Value>, String> {
    if let Some((at, manifest)) = kept().lock().unwrap().get(repo) {
        if at.elapsed() < KEEP {
            return Ok(manifest.clone());
        }
    }
    let manifest = Arc::new(fetch(repo).await?);
    kept()
        .lock()
        .unwrap()
        .insert(repo.to_string(), (Instant::now(), manifest.clone()));
    Ok(manifest)
}

async fn fetch(repo: &str) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .timeout(PATIENCE)
        .build()
        .map_err(|e| e.to_string())?;
    client
        .get(manifest_url(repo))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_cli::account::{Account, Added};
    use crate::provider_cli::plugins::Kind;
    use crate::workbench::provider_settings::Scope;
    use serde_json::json;

    fn account() -> Scope {
        Scope::Account { profile_id: None }
    }

    fn list(scope: &Scope, folder: &Path) -> Vec<KindList> {
        kinds(&Site { scope: scope.clone(), home: folder.to_path_buf(), folder: folder.to_path_buf(), account: Account::System })
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn kind(kinds: &[KindList], want: Kind) -> &KindList {
        kinds.iter().find(|row| row.kind == want).unwrap()
    }

    #[test]
    fn native_workbench_services_extensions_lists_a_claude_account() {
        let cfg = tempfile::tempdir().unwrap();
        let cache = cfg.path().join("plugins/cache/official/notion/0.1.0");
        write(
            &cache.join(".claude-plugin/plugin.json"),
            r#"{"name":"Notion","description":"Notion tools."}"#,
        );
        write(
            &cfg.path().join("plugins/installed_plugins.json"),
            &json!({"version": 2, "plugins": {
                "notion@official": [{"scope": "user", "installPath": cache, "version": "0.1.0"}],
                "lsp@official": [{"scope": "user", "installPath": "/nowhere", "version": "1.0.0"}]
            }})
            .to_string(),
        );
        write(
            &cfg.path().join("plugins/known_marketplaces.json"),
            &json!({"official": {"source": {"source": "github", "repo": "anthropics/official"},
                "installLocation": cfg.path().join("plugins/marketplaces/official")}})
            .to_string(),
        );
        write(
            &cfg.path().join("settings.json"),
            &json!({
                "enabledPlugins": {"notion@official": true, "gone@official": false},
                "extraKnownMarketplaces": {"mine": {"source": {"source": "git", "url": "https://x/y.git"}}},
                "hooks": {"Stop": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "say done"}]}]}
            })
            .to_string(),
        );
        // Files the Agent files screen owns are not extensions.
        write(
            &cfg.path().join("skills/report/SKILL.md"),
            "---\nname: report\n---\nBody\n",
        );
        write(&cfg.path().join("agents/reviewer.md"), "---\nname: reviewer\n---\n");
        write(&cfg.path().join("output-styles/terse.md"), "---\nname: Terse\n---\n");

        let kinds = list(&account(), cfg.path());
        assert_eq!(
            kinds.iter().map(|row| row.kind).collect::<Vec<_>>(),
            [Kind::Plugins, Kind::Marketplaces]
        );
        let plugins = &kind(&kinds, Kind::Plugins).items;
        assert_eq!(
            plugins
                .iter()
                .map(|p| (p.id.as_str(), p.enabled))
                .collect::<Vec<_>>(),
            [
                ("gone@official", Some(false)),
                ("lsp@official", Some(false)),
                ("notion@official", Some(true))
            ]
        );
        let notion = &plugins[2];
        assert_eq!(notion.name, "Notion");
        assert_eq!(notion.description.as_deref(), Some("Notion tools."));
        assert_eq!(notion.version.as_deref(), Some("0.1.0"));
        assert_eq!(notion.marketplace.as_deref(), Some("official"));
        assert_eq!(notion.path, cache);
        assert_eq!(notion.source, Some(Source::User));
        assert_eq!(plugins[1].name, "lsp");
        assert_eq!(plugins[0].version, None);

        let markets = &kind(&kinds, Kind::Marketplaces).items;
        assert_eq!(
            markets.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["mine", "official"]
        );
        assert_eq!(
            markets[1].description.as_deref(),
            Some("github anthropics/official")
        );
        assert_eq!(
            markets[0].description.as_deref(),
            Some("git https://x/y.git")
        );
        assert_eq!(
            markets[0].path,
            cfg.path().join("plugins/marketplaces/mine")
        );
        // The address, apart from the prose, so the same marketplace can be
        // added on another account (bw-6ecp.5).
        assert_eq!(markets[1].origin.as_deref(), Some("anthropics/official"));
        assert_eq!(markets[0].origin.as_deref(), Some("https://x/y.git"));
        assert_eq!(plugins[2].origin, None);

        let wire = serde_json::to_value(&kinds).unwrap();
        assert_eq!(wire[0]["kind"], json!("plugins"));
        assert_eq!(wire[1]["kind"], json!("marketplaces"));
        assert_eq!(wire[0]["items"][2]["marketplace"], json!("official"));
        assert_eq!(wire[0]["items"][2]["source"], json!("user"));
        assert_eq!(wire[1]["items"][1]["origin"], json!("anthropics/official"));
        assert!(wire[0]["items"][2].get("origin").is_none());
        assert!(wire[0].get("shared").is_none());
    }

    #[test]
    fn native_workbench_services_extensions_lists_a_claude_project() {
        let cfg = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        write(
            &project.path().join(".claude/settings.json"),
            &json!({"enabledPlugins": {"a@m": true}, "extraKnownMarketplaces": {"m": {"source": {"source": "github", "repo": "o/m"}}},
                "hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "lint"}]}]}})
            .to_string(),
        );
        write(
            &project.path().join(".claude/settings.local.json"),
            &json!({"enabledPlugins": {"a@m": false, "b@m": true}}).to_string(),
        );
        write(
            &project.path().join(".claude/rules/style/rust.md"),
            "---\ndescription: Rust style\n---\n",
        );
        write(
            &project.path().join(".claude/skills/deploy/SKILL.md"),
            "---\nname: deploy\n---\n",
        );
        let scope = Scope::Project {
            path: project.path().to_path_buf(),
        };
        let kinds = list(&scope, cfg.path());
        assert_eq!(
            kinds.iter().map(|row| row.kind).collect::<Vec<_>>(),
            [Kind::Plugins, Kind::Marketplaces]
        );
        let plugins = &kind(&kinds, Kind::Plugins).items;
        assert_eq!(
            plugins
                .iter()
                .map(|p| (p.id.as_str(), p.enabled, p.source))
                .collect::<Vec<_>>(),
            [
                ("a@m", Some(false), Some(Source::Project)),
                ("b@m", Some(true), Some(Source::Project))
            ]
        );
        assert_eq!(
            plugins[0].path,
            project.path().join(".claude/settings.json")
        );
        let markets = &kind(&kinds, Kind::Marketplaces).items;
        assert_eq!(markets.len(), 1);
        assert_eq!(markets[0].id, "m");
        assert_eq!(markets[0].description.as_deref(), Some("github o/m"));
        assert_eq!(markets[0].source, Some(Source::Project));
    }

    #[test]
    fn synced_plugins_are_listed_on_unless_switched_off_and_cannot_be_removed() {
        let account_dir = tempfile::tempdir().unwrap();
        let bucket = account_dir.path().join("plugins/synced/org_account");
        write(
            &bucket.join("manifest.json"),
            &serde_json::to_string(&json!({"plugins": [
                {"pluginId": "plugin_1", "name": "design", "description": "Design work", "version": "0040"},
                {"pluginId": "plugin_2", "name": "pdf-viewer", "description": "PDFs", "version": "0038", "generation": 2},
            ]}))
            .unwrap(),
        );
        write(
            &account_dir.path().join("settings.json"),
            r#"{"enabledPlugins":{"pdf-viewer@synced":false}}"#,
        );
        let kinds = list(&account(), account_dir.path());
        let plugins = &kinds[0].items;
        assert_eq!(plugins.len(), 2, "the switched-off one is not listed twice: {plugins:?}");
        assert_eq!(plugins[0].id, "design@synced");
        assert_eq!(plugins[0].enabled, Some(true));
        assert_eq!(plugins[0].removable, Some(false));
        assert_eq!(plugins[0].badge, Some("Synced"));
        assert_eq!(plugins[0].description.as_deref(), Some("Design work"));
        assert_eq!(plugins[1].id, "pdf-viewer@synced");
        assert_eq!(plugins[1].enabled, Some(false));
        assert_eq!(plugins[1].path, bucket.join("pdf-viewer~g2"));
        assert_eq!(serde_json::to_value(&plugins[1]).unwrap()["removable"], json!(false));
    }

    #[test]
    fn native_workbench_services_extensions_set_enabled_edits_settings_and_keeps_the_rest() {
        let cfg = tempfile::tempdir().unwrap();
        let settings = cfg.path().join("settings.json");
        set_enabled_in_settings(&settings, "a@m", true).unwrap();
        assert_eq!(
            fs::read_to_string(&settings).unwrap(),
            "{\n  \"enabledPlugins\": {\n    \"a@m\": true\n  }\n}\n"
        );
        write(
            &settings,
            "{\n  \"model\": \"opus\",\n  \"enabledPlugins\": {\"a@m\": true, \"b@m\": true}\n}\n",
        );
        set_enabled_in_settings(&settings, "a@m", false).unwrap();
        let after: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(
            after,
            json!({"model": "opus", "enabledPlugins": {"a@m": false, "b@m": true}})
        );
        assert!(fs::read_to_string(&settings)
            .unwrap()
            .starts_with("{\n  \"model\""));
        assert!(backup_of(&settings).is_file());
        write(&settings, "{ nope");
        assert!(set_enabled_in_settings(&settings, "a@m", true).is_err());
        assert_eq!(fs::read_to_string(&settings).unwrap(), "{ nope");
    }

    #[tokio::test]
    async fn native_workbench_services_extensions_run_cli_reports_exit_output_and_env() {
        let run = |program: &str, args: &[&str]| {
            let mut run = Run::of(&Claude, program);
            run.args(args);
            run
        };
        let folder = tempfile::tempdir().unwrap();
        let person = Added { id: "work".into(), name: "Work".into(), folder: folder.path().to_path_buf(), person: None };
        let on = |account: Account| Site { scope: self::account(), home: folder.path().into(), folder: folder.path().into(), account };
        let (added, system) = (on(Account::Added(person)), on(Account::System));
        let outcome = run_cli(
            run("sh", &["-c", "echo \"$CLAUDE_CONFIG_DIR\"; echo oops >&2; exit 3"]),
            &added,
            QUICK_CLI,
        )
        .await
        .unwrap();
        assert!(!outcome.ok);
        assert_eq!(outcome.output, format!("{}\noops", folder.path().display()));
        let outcome = run_cli(run("sh", &["-c", "true"]), &system, QUICK_CLI).await.unwrap();
        assert!(outcome.ok && outcome.output.is_empty());
        let error = run_cli(run("sh", &["-c", "sleep 5"]), &system, Duration::from_millis(200))
            .await
            .unwrap_err();
        assert!(error.contains("did not finish"), "{error}");
        assert!(run_cli(run("/nonexistent/claude", &[]), &system, QUICK_CLI).await.is_err());
    }

    #[test]
    fn native_workbench_plugin_catalogue_reads_a_manifest_as_offers() {
        let manifest = json!({
            "name": "acme",
            "owner": {"name": "Acme"},
            "plugins": [
                {"name": "formatter", "displayName": "Code Formatter", "description": "Formats", "category": "productivity", "version": "2.1.0", "tags": ["style"]},
                {"name": "deploy"},
                {"description": "nameless, so not offered"}
            ]
        });
        let installed = HashSet::from(["deploy@acme".to_string()]);
        let offers = from_manifest(&manifest, "acme/tools", true, &installed);
        assert_eq!(offers.len(), 2, "the nameless entry is not offered");
        assert_eq!(offers[0].id, "formatter@acme");
        assert_eq!(offers[0].title, "Code Formatter");
        assert_eq!(offers[0].category, "productivity");
        assert_eq!(offers[0].keywords, vec!["style".to_string()]);
        // No author of its own, so the marketplace's owner answers for it.
        assert_eq!(offers[0].author, "Acme");
        assert!(!offers[0].installed);
        // No displayName, and already installed.
        assert_eq!(offers[1].title, "deploy");
        assert!(offers[1].installed);
    }

    #[tokio::test]
    async fn native_workbench_plugin_catalogue_lists_the_accounts_own_marketplaces() {
        let root = tempfile::tempdir().unwrap();
        let account = root.path();
        let copy = account.join("plugins/marketplaces/acme");
        write(
            &account.join("plugins/known_marketplaces.json"),
            &json!({"acme": {"source": {"source": "github", "repo": "acme/tools"}}}).to_string(),
        );
        write(
            &account.join("plugins/installed_plugins.json"),
            &json!({"plugins": {"deploy@acme": [{"scope": "user"}]}}).to_string(),
        );
        write(
            &copy.join(".claude-plugin/marketplace.json"),
            &json!({
                "name": "acme",
                "owner": {"name": "Acme"},
                "plugins": [
                    {"name": "formatter", "category": "productivity"},
                    {"name": "deploy", "category": "devops"}
                ]
            })
            .to_string(),
        );

        let listing = browse(account).await;
        let mine: Vec<&Offered> = listing
            .entries
            .iter()
            .filter(|e| e.marketplace == "acme")
            .collect();
        assert_eq!(mine.len(), 2);
        assert!(mine.iter().all(|e| e.known), "it is already on the account");
        assert!(mine.iter().any(|e| e.id == "deploy@acme" && e.installed));
        // The shelves count what is actually offered.
        assert!(listing
            .categories
            .iter()
            .any(|s| s.id == "productivity" && s.count >= 1));
        assert!(listing.marketplaces.iter().any(|s| s.id == "acme"));
    }
}

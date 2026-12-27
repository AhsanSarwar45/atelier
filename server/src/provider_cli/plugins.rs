//! The plugins a provider loads, the marketplaces they come from, and what can
//! be done with them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::account::Ready;
use super::{Run, Site, Support};
use crate::workbench::item_detail::PluginDetail;

pub trait Plugins: Send + Sync {
    /// The file in a plugin's folder that describes the plugin.
    fn manifest(&self) -> &'static str;
    /// What is there now, kind by kind.
    fn kinds<'a>(&'a self, site: &'a Site) -> BoxFuture<'a, Result<Kinds, String>>;
    fn switch<'a>(&'a self, site: &'a Site, id: &'a str, on: bool) -> BoxFuture<'a, Result<Outcome, String>>;
    fn install<'a>(&'a self, site: &'a Site, id: &'a str) -> BoxFuture<'a, Result<Outcome, String>>;
    fn uninstall<'a>(&'a self, site: &'a Site, id: &'a str) -> BoxFuture<'a, Result<Outcome, String>>;
    /// The plugins that could be installed there.
    fn browse<'a>(&'a self, site: &'a Site) -> BoxFuture<'a, Result<Listing, String>>;
    /// Installs one that `browse` offered.
    fn install_offered<'a>(&'a self, site: &'a Site, id: &'a str, from: Origin<'a>) -> BoxFuture<'a, Result<Outcome, String>>;
    /// Everything known about one plugin, installed or offered.
    fn detail<'a>(&'a self, site: &'a Site, id: &'a str) -> BoxFuture<'a, Result<PluginDetail, String>>;
    /// Adding and removing the marketplaces plugins come from.
    fn marketplaces(&self) -> Support<dyn Marketplaces>;
}

pub trait Marketplaces: Send + Sync {
    /// `source` is `owner/repo`, a URL or a path.
    fn add<'a>(&'a self, site: &'a Site, source: &'a str) -> BoxFuture<'a, Result<Outcome, String>>;
    fn remove<'a>(&'a self, site: &'a Site, name: &'a str) -> BoxFuture<'a, Result<Outcome, String>>;
}

/// Where an offered plugin comes from.
#[derive(Clone, Copy, Debug)]
pub struct Origin<'a> {
    /// The address its marketplace was added from, or an empty text.
    pub marketplace: &'a str,
    /// The account has that marketplace already.
    pub known: bool,
}

/// How long a command that clones a repository may take: an install, an
/// uninstall or a marketplace add.
pub const SLOW_CLI: Duration = Duration::from_secs(120);

/// How long enabling or disabling may take: a settings edit.
pub const QUICK_CLI: Duration = Duration::from_secs(30);

/// How much of a command's output is kept for the user.
const MAX_OUTPUT: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Plugins,
    Marketplaces,
}

/// Which settings file declared an item: the account's own or the project's.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    User,
    Project,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marketplace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    /// A marketplace's own address: the `owner/repo`, URL or path it was
    /// added from, which is what adding it to another account needs (bw-6ecp.5).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// `Some(false)` for what the provider puts there itself and will not
    /// take away. It can be switched off where that exists, never removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removable: Option<bool>,
    /// A word shown beside the name, such as where the provider got it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<&'static str>,
}

/// The button that adds something of one kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct Add {
    pub title: &'static str,
    pub what: &'static str,
    pub placeholder: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KindList {
    pub kind: Kind,
    pub label: &'static str,
    /// Absent where nothing can be added.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add: Option<Add>,
    pub items: Vec<Item>,
}

impl KindList {
    /// Plugins that are installed by name from a marketplace.
    pub fn plugins(items: Vec<Item>) -> KindList {
        let add = Add {
            title: "Install plugin",
            what: "Install a plugin named plugin@marketplace",
            placeholder: "name@marketplace",
        };
        KindList { kind: Kind::Plugins, label: "Plugins", add: Some(add), items }
    }

    pub fn marketplaces(items: Vec<Item>) -> KindList {
        let add = Add {
            title: "Add marketplace",
            what: "Add a plugin marketplace by owner/repo, git URL, or local path",
            placeholder: "owner/repo, URL, or path",
        };
        KindList { kind: Kind::Marketplaces, label: "Marketplaces", add: Some(add), items }
    }
}

/// Every kind an account or a project has.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct Kinds {
    pub kinds: Vec<KindList>,
    /// The provider is still fetching its catalogue, so an item may be missing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub refreshing: bool,
    /// Shown here and changed in the account's own settings.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fixed: bool,
}

/// One plugin as the catalogue screen draws it, and as Install uses it.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offered {
    /// `name@marketplace`, which is what installing it is given.
    pub id: String,
    pub name: String,
    /// What the marketplace calls it for a reader: `displayName`, else `name`.
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub homepage: String,
    pub marketplace: String,
    /// The `owner/repo` the marketplace was added from, when that is known.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub origin: String,
    /// The account has this marketplace already, so installing does not add it.
    pub known: bool,
    /// The account has this plugin already.
    pub installed: bool,
}

/// One shelf, and how many plugins are on it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Shelf {
    pub id: String,
    pub count: usize,
}

/// What the screen is shown: the plugins, the shelves, the marketplaces they
/// came from, and any that could not be loaded.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub entries: Vec<Offered>,
    pub categories: Vec<Shelf>,
    pub marketplaces: Vec<Shelf>,
    /// A marketplace that was not read, and why, for a screen that must not
    /// quietly list less than it says it lists.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unreachable: Vec<String>,
    /// The provider is still fetching its catalogue, so there will be more.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub refreshing: bool,
}

/// The shelves `of` puts the plugins on, the fullest first.
pub fn shelves<F: Fn(&Offered) -> &str>(entries: &[Offered], of: F) -> Vec<Shelf> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for entry in entries {
        let id = of(entry);
        if !id.is_empty() {
            *counts.entry(id).or_default() += 1;
        }
    }
    let mut shelves: Vec<Shelf> = counts
        .into_iter()
        .map(|(id, count)| Shelf {
            id: id.to_string(),
            count,
        })
        .collect();
    shelves.sort_by(|a, b| b.count.cmp(&a.count).then(a.id.cmp(&b.id)));
    shelves
}

/// What one run of the provider's program came back with.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub ok: bool,
    pub output: String,
}

impl Outcome {
    /// A switch written straight into a settings file.
    pub fn switched_in(file: &Path, on: bool) -> Outcome {
        let state = if on { "enabled" } else { "disabled" };
        Outcome { ok: true, output: format!("{state} was set in {}", file.display()) }
    }
}

/// Runs the provider's program there. The output is stdout and stderr
/// together, trimmed, with terminal colour off.
pub async fn run_cli(run: Run, site: &Site, within: Duration) -> Result<Outcome, String> {
    let ready = without_colour(run).on(&site.account).await?;
    let finished = cli_output(&ready, site, within).await?;
    let mut output = String::from_utf8_lossy(&finished.stdout).trim().to_string();
    let errors = String::from_utf8_lossy(&finished.stderr).trim().to_string();
    if !errors.is_empty() {
        if !output.is_empty() {
            output.push('\n');
        }
        output.push_str(&errors);
    }
    if output.len() > MAX_OUTPUT {
        let cut = output
            .char_indices()
            .map(|(i, _)| i)
            .take_while(|i| *i <= MAX_OUTPUT)
            .last()
            .unwrap_or(0);
        output.truncate(cut);
        output.push_str("\n…");
    }
    Ok(Outcome {
        ok: finished.status.success(),
        output,
    })
}

/// `run_cli` for a command that answers in JSON on stdout: the whole answer,
/// parsed, or what the program said instead. Nothing is cut, since a listing can
/// run to megabytes.
pub async fn run_cli_json(run: Run, site: &Site, within: Duration) -> Result<Value, String> {
    let ready = without_colour(run).on(&site.account).await?;
    let finished = cli_output(&ready, site, within).await?;
    if !finished.status.success() {
        let said = String::from_utf8_lossy(&finished.stderr).trim().to_string();
        return Err(if said.is_empty() {
            format!("{ready} failed")
        } else {
            said
        });
    }
    serde_json::from_slice(&finished.stdout).map_err(|error| format!("{ready} did not respond in JSON: {error}"))
}

fn without_colour(mut run: Run) -> Run {
    run.env("NO_COLOR", "1").env("FORCE_COLOR", "0");
    run
}

async fn cli_output(ready: &Ready, site: &Site, within: Duration) -> Result<std::process::Output, String> {
    let mut command = ready.command(crate::launch::Purpose::Tool);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .current_dir(site.run_in());
    let child = command
        .spawn()
        .map_err(|error| format!("{} could not be started: {error}", ready.program().display()))?;
    let finished = tokio::time::timeout(within, child.wait_with_output())
        .await
        .map_err(|_| format!("{ready} did not finish within {} seconds", within.as_secs()))?
        .map_err(|error| format!("{} could not be waited for: {error}", ready.program().display()))?;
    Ok(finished)
}

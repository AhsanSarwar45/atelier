//! The marketplaces a user adds to Antigravity. `agy` has no command for them,
//! only its local server does. They are kept in the account's
//! `config/config.json`, beside the switches of its plugins, and Google
//! decides which accounts may add one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use serde_json::{json, Value};

use super::local::{Config, Server, Unanswered, SWITCHES};
use super::{plugins, signin, Antigravity};
use crate::provider_cli::plugins::{Add, Item, Kind, KindList, Marketplaces, Offered, Outcome};
use crate::provider_cli::usage::text;
use crate::provider_cli::{Account, Site};
use crate::workbench::item_detail::read_json;

const ADD: Add = Add {
    title: "Add marketplace",
    what: "Add a plugin marketplace by owner/repo or URL",
    placeholder: "owner/repo or URL",
};

const NOT_ALLOWED: &str = "Google does not let this account add marketplaces.";

/// The marketplaces its maker publishes. Every account has them.
const BUILT_IN: [&str; 2] = ["antigravity-plugins-official", "antigravity-plugins-partners"];

/// How long the list waits to learn whether the account may add one.
const PATIENCE: Duration = Duration::from_secs(10);
const KEEP: Duration = Duration::from_secs(10 * 60);

/// A marketplace the user added.
#[derive(Debug, PartialEq)]
pub struct Added {
    /// `custom-` and what it was added from: `custom-owner-repo`.
    pub id: String,
    /// What it calls itself.
    pub name: String,
    pub source: String,
}

/// Those of an account, from its folder.
pub fn added(account: &Path) -> Vec<Added> {
    let held = read_json(&account.join(SWITCHES)).unwrap_or_default();
    let read = |(id, about): (&String, &Value)| Added {
        id: id.clone(),
        name: text(&about["displayName"]).unwrap_or_else(|| id.clone()),
        source: text(&about["source"]).unwrap_or_default(),
    };
    let mut added: Vec<Added> = held["marketplaces"].as_object().into_iter().flatten().map(read).collect();
    added.sort_by_key(|marketplace| marketplace.name.to_lowercase());
    added
}

/// The one a plugin's `name@marketplace` is about, by its id or its name.
pub fn named<'a>(added: &'a [Added], marketplace: &str) -> Option<&'a Added> {
    added.iter().find(|one| one.id == marketplace).or_else(|| added.iter().find(|one| one.name == marketplace))
}

/// What an account has, and whether it can have more.
pub async fn list(site: &Site) -> KindList {
    let allowed = may_add(&site.account).await;
    let built_in = BUILT_IN.map(|id| Item { id: id.into(), name: id.into(), removable: Some(false), badge: Some("Built-in"), ..Item::default() });
    let added = added(&site.folder).into_iter().map(|one| Item {
        id: one.id,
        name: one.name,
        path: site.folder.join(SWITCHES),
        description: Some(one.source.clone()).filter(|source| !source.is_empty()),
        origin: Some(one.source).filter(|source| !source.is_empty()),
        ..Item::default()
    });
    KindList {
        kind: Kind::Marketplaces,
        label: "Marketplaces",
        // Where it is not known, adding one says why it does not work.
        add: (allowed != Some(false)).then_some(ADD),
        cannot_add: (allowed == Some(false)).then_some(NOT_ALLOWED),
        items: added.chain(built_in).collect(),
    }
}

/// Whether an account may add one, as it was at most ten minutes ago.
type Rights = HashMap<PathBuf, (Instant, bool)>;

fn rights() -> MutexGuard<'static, Rights> {
    static RIGHTS: LazyLock<Mutex<Rights>> = LazyLock::new(Default::default);
    RIGHTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Another Google account may be signed in to this folder now.
pub fn forget(account: &Path) {
    rights().remove(account);
}

/// No answer when it could not be learned.
async fn may_add(account: &Account) -> Option<bool> {
    let folder = signin::folder_of(account);
    if let Some((_, allowed)) = rights().get(&folder).filter(|(at, _)| at.elapsed() < KEEP) {
        return Some(*allowed);
    }
    let allowed = tokio::time::timeout(PATIENCE, ask_whether_allowed(account)).await.ok().flatten()?;
    rights().insert(folder, (Instant::now(), allowed));
    Some(allowed)
}

async fn ask_whether_allowed(account: &Account) -> Option<bool> {
    let server = Server::open(account, Config::Marketplaces).await.ok()?;
    let allowed = match server.ask("AddCustomMarketplace", &json!({"validateOnly": true})).await {
        // It misses the address, so it would have taken one.
        Ok(_) | Err(Unanswered::Refused { status: 400, .. }) => Some(true),
        // It says so too when it could not reach Google, and knows nothing of
        // what the account may do then.
        Err(Unanswered::Refused { status: 403, .. }) => {
            let flags = server.ask("GetMendelFlags", &json!({})).await.unwrap_or_default();
            flags["experimentConfig"]["experiments"].as_array().is_some_and(|flags| !flags.is_empty()).then_some(false)
        }
        Err(_) => None,
    };
    server.close().await;
    allowed
}

impl Marketplaces for Antigravity {
    fn add<'a>(&'a self, site: &'a Site, source: &'a str) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            let answer = change(site, "AddCustomMarketplace", json!({"source": source.trim()})).await?;
            let about = &answer["marketplace"];
            let name = text(&about["displayName"]).or_else(|| text(&about["name"])).unwrap_or_else(|| source.trim().into());
            Ok(Outcome { ok: true, output: format!("{name} was added.") })
        })
    }

    fn remove<'a>(&'a self, site: &'a Site, name: &'a str) -> BoxFuture<'a, Result<Outcome, String>> {
        Box::pin(async move {
            change(site, "RemoveCustomMarketplace", json!({"name": name})).await?;
            Ok(Outcome { ok: true, output: format!("{name} was removed.") })
        })
    }
}

/// Install a plugin of a marketplace the user added. The command for it only
/// knows those of the maker.
pub async fn install(site: &Site, plugin: &str, from: &Added) -> Result<Outcome, String> {
    let answer = change(site, "InstallCustomization", json!({"id": format!("{}{KIND}{plugin}", from.id)})).await?;
    let output = text(&answer["message"]).unwrap_or_else(|| format!("{plugin} was installed."));
    Ok(Outcome { ok: answer["success"] != Value::Bool(false), output })
}

/// What stands between a marketplace and the name of its plugin in an id.
const KIND: &str = "/plugin/";

async fn change(site: &Site, method: &str, what: Value) -> Result<Value, String> {
    if site.project().is_some() {
        return Err(plugins::OF_THE_ACCOUNT.into());
    }
    let server = Server::open(&site.account, Config::Whole).await.map_err(|refusal| refusal.message)?;
    let answer = server.ask(method, &what).await;
    server.close().await;
    answer.map_err(|why| match why {
        Unanswered::Refused { status: 403, .. } => NOT_ALLOWED.into(),
        why => why.into(),
    })
}

/// The plugins of the marketplaces the user added, and why one of them could
/// not be read.
pub async fn offered(site: &Site) -> (Vec<Offered>, Vec<String>) {
    let added = added(&site.folder);
    if added.is_empty() {
        return Default::default();
    }
    let unread = |marketplace: &Added, why: String| format!("Couldn't load {}: {why}", marketplace.name);
    let server = match Server::open(&site.account, Config::Marketplaces).await {
        Ok(server) => server,
        Err(refusal) => return (Vec::new(), added.iter().map(|one| unread(one, refusal.message.clone())).collect()),
    };
    let (mut offered, mut unreachable) = (Vec::new(), Vec::new());
    for marketplace in &added {
        match server.ask("SearchMarketplace", &json!({"marketplace": marketplace.id})).await {
            Ok(answer) => offered.extend(plugins_in(&answer, marketplace)),
            Err(why) => unreachable.push(unread(marketplace, why.into())),
        }
    }
    server.close().await;
    (offered, unreachable)
}

fn plugins_in(answer: &Value, marketplace: &Added) -> Vec<Offered> {
    let read = |one: &Value| {
        let name = one["id"].as_str()?.strip_prefix(&marketplace.id)?.strip_prefix(KIND)?.to_string();
        Some(Offered {
            id: format!("{name}@{}", marketplace.id),
            title: text(&one["displayName"]).unwrap_or_else(|| name.clone()),
            name,
            description: text(&one["description"]).unwrap_or_default(),
            version: text(&one["version"]).unwrap_or_default(),
            marketplace: marketplace.name.clone(),
            origin: marketplace.source.clone(),
            known: true,
            ..Offered::default()
        })
    };
    answer["customizations"].as_array().into_iter().flatten().filter_map(read).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn market(id: &str, name: &str) -> Added {
        Added { id: id.into(), name: name.into(), source: format!("https://example.com/{id}.git") }
    }

    #[test]
    fn the_added_ones_are_read_from_the_accounts_file() {
        let account = tempfile::tempdir().unwrap();
        assert_eq!(added(account.path()), []);
        std::fs::create_dir(account.path().join("config")).unwrap();
        let held = json!({"plugins": {}, "marketplaces": {"custom-b": {"displayName": "Zoo", "source": "https://example.com/custom-b.git"}, "custom-a": {}}});
        std::fs::write(account.path().join(SWITCHES), held.to_string()).unwrap();
        assert_eq!(added(account.path()), [Added { id: "custom-a".into(), name: "custom-a".into(), source: String::new() }, market("custom-b", "Zoo")]);
    }

    #[test]
    fn a_plugin_names_its_marketplace_by_its_id_or_its_name() {
        let added = [market("custom-a", "custom-b"), market("custom-b", "Zoo")];
        assert_eq!(named(&added, "custom-b"), Some(&added[1]), "an id comes before a name");
        assert_eq!(named(&added, "Zoo"), Some(&added[1]));
        assert_eq!(named(&added, "antigravity-plugins-official"), None);
    }

    #[test]
    fn only_the_plugins_of_a_marketplace_are_offered() {
        let answer = json!({"customizations": [
            {"id": "custom-a/plugin/hello", "displayName": "Hello", "description": "Says hello", "version": "1.0.0"},
            {"id": "custom-a/skill/other"}, {"id": "custom-ab/plugin/hello"},
        ]});
        let offered = plugins_in(&answer, &market("custom-a", "Zoo"));
        let [hello] = &offered[..] else { panic!("{offered:?}") };
        assert_eq!((hello.id.as_str(), hello.title.as_str(), hello.marketplace.as_str(), hello.known), ("hello@custom-a", "Hello", "Zoo", true));
    }
}

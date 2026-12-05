//! Stopping every chat on an account whose usage reached the stop level the
//! user set for it (docs/designs/stop-at-usage-limit.md).
//!
//! Some accounts have paid extra usage past their plan: once a window is
//! full the provider keeps answering and bills the rest. Others the user
//! wants to keep a share of. Each account can have its own stop level, from
//! [`LOWEST`]% to 100%. For an account with one, the watcher here reads its
//! usage every [`EVERY`], whether or not a page is open. When any window
//! reads at or past the level, the account is marked stopped and every live
//! chat on it is closed, which ends its provider process and the subagents
//! inside it, and programs it left running are killed.
//!
//! While an account is stopped, [`refusal`] answers why for it, and every
//! way of spending its usage asks first: `WorkbenchRegistry::execute` before a
//! message, a chat start or a resume, and `commit_message::ask_once` before a
//! watcher run, the ledger scribe or a commit message. A one-shot call already
//! running when the account stops is ended too ([`until_stopped`]).
//!
//! The stop lifts when a later reading shows every window under the level,
//! when the level is raised past the reading, or when the stop is turned off.
//! Nothing restarts on its own.
//!
//! Which accounts are stopped is held for the whole server, not in the
//! registry: the one-shot calls run without one.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, RwLock};
use std::time::Duration;

use serde_json::{json, Value};

use super::profiles::SYSTEM;
use super::protocol::{Command, CommandKind};
use super::registry::WorkbenchRegistry;

/// The setting that holds each account's stop level, as a JSON object of
/// `provider/profile` keys to a percent.
pub const STOP_AT: &str = "workbench.limits.stop-at";

/// The lowest stop level that can be set, in percent.
pub const LOWEST: u8 = 10;

/// How often the accounts with a stop level are read.
const EVERY: Duration = Duration::from_secs(30);

/// How far under its level an account is read at most a minute apart.
const NEAR: f64 = 10.0;

/// Each account's stop level, by key.
pub type Levels = BTreeMap<String, u8>;

/// Accounts stopped at their level, by key, with the level they stopped at.
static STOPPED: LazyLock<RwLock<HashMap<String, u8>>> = LazyLock::new(Default::default);

/// Each account's stop level, as the watcher last read them.
static WATCHED: LazyLock<RwLock<Levels>> = LazyLock::new(Default::default);

/// One account's key, the same one the usage cache uses. The computer's own
/// account is `system`, however it is named.
pub fn account_key(provider: &str, profile: Option<&str>) -> String {
    let profile = profile.filter(|profile| !profile.is_empty()).unwrap_or(SYSTEM);
    format!("{provider}/{profile}")
}

/// Whether a saved key names an account: a provider that has accounts and
/// one profile id.
pub fn valid_key(key: &str) -> bool {
    match key.split_once('/') {
        Some((provider, profile)) => {
            matches!(provider, "claude" | "codex")
                && !profile.is_empty()
                && !profile.contains('/')
                && !profile.chars().any(char::is_whitespace)
        }
        None => false,
    }
}

/// The fullest window of a reading, in percent, or `None` when it has no figure.
fn fullest(usage: &Value) -> Option<f64> {
    if usage["available"] == false {
        return None;
    }
    let windows = [&usage["session"], &usage["week"]]
        .into_iter()
        .chain(usage["perModel"].as_array().into_iter().flatten());
    windows.filter_map(|window| window["percent"].as_f64()).reduce(f64::max)
}

/// Whether any window of a usage reading is at `level` percent or past it.
pub fn at_level(usage: &Value, level: u8) -> bool {
    fullest(usage).is_some_and(|percent| percent >= f64::from(level))
}

/// Whether a reading of `key` should be taken again sooner than usual: it
/// has a stop level and is within [`NEAR`] points of it, so less usage can be
/// spent past the level before the stop.
pub fn wants_fresh_reading(key: &str, usage: &Value) -> bool {
    let level = WATCHED.read().unwrap_or_else(|poisoned| poisoned.into_inner()).get(key).copied();
    level.is_some_and(|level| fullest(usage).is_some_and(|percent| percent >= f64::from(level) - NEAR))
}

/// What one round does.
#[derive(Debug, Default, PartialEq)]
pub struct Decision {
    /// Accounts to stop.
    pub stop: Vec<String>,
    /// Stopped accounts to release.
    pub release: Vec<String>,
}

/// Which accounts to stop and which to release, from each account's stop
/// level, this round's readings and the accounts already stopped.
///
/// A stopped account is released when it no longer has a level, or when it
/// was read and is under its level. A reading that could not be taken
/// releases nothing.
pub fn decide(levels: &Levels, readings: &HashMap<String, Value>, stopped: &HashSet<String>) -> Decision {
    let mut decision = Decision::default();
    for (key, level) in levels {
        if !stopped.contains(key) && readings.get(key).is_some_and(|usage| at_level(usage, *level)) {
            decision.stop.push(key.clone());
        }
    }
    for key in stopped {
        let release = match levels.get(key) {
            None => true,
            Some(level) => readings
                .get(key)
                .is_some_and(|usage| fullest(usage).is_some() && !at_level(usage, *level)),
        };
        if release {
            decision.release.push(key.clone());
        }
    }
    decision.release.sort();
    decision
}

/// The accounts stopped right now.
pub fn stopped() -> HashSet<String> {
    STOPPED.read().unwrap_or_else(|poisoned| poisoned.into_inner()).keys().cloned().collect()
}

/// Why nothing may run on this account now, or `None` when it may.
pub fn refusal(provider: &str, profile: Option<&str>) -> Option<String> {
    let key = account_key(provider, profile);
    let level = STOPPED.read().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key).copied();
    level.map(|level| refusal_for(&key, level))
}

/// The refusal for an account, by key, stopped at `level` percent.
pub fn refusal_for(key: &str, level: u8) -> String {
    format!(
        "Usage for this account ({key}) reached its stop level of {level}%. Its chats are stopped until \
         the usage resets, or until the level is raised or turned off in Settings > Usage limits."
    )
}

/// Resolves once `key` is stopped, for a one-shot call to end on, with the
/// refusal to answer it with.
pub async fn until_stopped(key: String) -> String {
    loop {
        let level = STOPPED.read().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key).copied();
        if let Some(level) = level {
            return refusal_for(&key, level);
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Lift the stop on an account.
pub fn release(provider: &str, profile: &str) {
    release_key(&account_key(provider, Some(profile)));
}

fn release_key(key: &str) {
    let lifted = STOPPED.write().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(key);
    if lifted.is_some() {
        tracing::info!(account = key, "usage is under its stop level again; chats on the account may run");
    }
}

/// Mark an account stopped at `level` percent and close every live chat on
/// it. Answers the chats it closed.
pub async fn stop_account(registry: &WorkbenchRegistry, provider: &str, profile: &str, level: u8) -> Vec<String> {
    let key = account_key(provider, Some(profile));
    let before = STOPPED.write().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(key.clone(), level);
    if before.is_none() {
        tracing::warn!(account = key, level, "usage reached its stop level; stopping every chat on the account");
    }
    let mut closed = Vec::new();
    for session_id in registry.driving().await {
        let Ok(Some(session)) = registry.database().get_session(session_id.clone()).await else {
            continue;
        };
        if session.provider != provider || account_key(provider, session.profile.as_deref()) != key {
            continue;
        }
        let close = Command {
            kind: CommandKind::SessionClose,
            fields: serde_json::Map::from_iter([("sessionId".into(), json!(session_id))]),
        };
        if let Err(error) = registry.execute(&close).await {
            tracing::warn!(chat = session_id, %error, "a chat on a stopped account could not be closed");
            continue;
        }
        let id = session_id.clone();
        let outlived = tokio::task::spawn_blocking(move || super::memory::stop_outlived(&id)).await.unwrap_or(0);
        if outlived > 0 {
            tracing::warn!(chat = session_id, outlived, "killed programs left by a chat on a stopped account");
        }
        if let Err(error) = tell(registry, &session_id, level).await {
            tracing::warn!(chat = session_id, %error, "the reason a chat stopped could not be recorded");
        }
        closed.push(session_id);
    }
    closed
}

/// Say in the chat why it stopped. The user's to know, so drawn by default.
async fn tell(registry: &WorkbenchRegistry, session_id: &str, level: u8) -> Result<(), String> {
    let notice = serde_json::from_value(json!({
        "type":"notice", "sessionId":session_id, "seq":0, "at":chrono::Utc::now().to_rfc3339(),
        "text":notice(level), "family":"waiting", "audience":"you"
    }))
    .map_err(|error: serde_json::Error| error.to_string())?;
    registry.database().append(notice).await.map(|_| ())
}

/// What a chat stopped at `level` percent says in its transcript.
pub fn notice(level: u8) -> String {
    format!("Stopped: usage at {level}%")
}

/// Whether `level` can be set as a stop level.
pub fn valid_level(level: u8) -> bool {
    (LOWEST..=100).contains(&level)
}

/// Each account's stop level, as stored. Anything malformed is left out.
pub fn stop_levels(settings: &crate::db::Database) -> Result<Levels, String> {
    let stored = settings.setting(STOP_AT).map_err(|why| why.to_string())?;
    Ok(stored
        .and_then(|json| serde_json::from_str::<Levels>(&json).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|(key, level)| valid_key(key) && valid_level(*level))
        .collect())
}

/// Store each account's stop level.
pub fn save_stop_levels(settings: &crate::db::Database, levels: &Levels) -> Result<(), String> {
    let stored = (!levels.is_empty()).then(|| serde_json::to_string(levels).unwrap_or_default());
    settings.set_setting(STOP_AT, stored.as_deref()).map_err(|why| why.to_string())
}

/// Reads one account's usage: provider, profile id.
pub type Reader =
    Arc<dyn Fn(String, String) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>> + Send + Sync>;

/// Watch the accounts with a stop level for as long as the registry lives.
pub fn watch(settings: Arc<crate::db::Database>, registry: Arc<WorkbenchRegistry>, read: Reader) {
    let registry = Arc::downgrade(&registry);
    tokio::spawn(async move {
        let mut every = tokio::time::interval(EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            let Some(registry) = registry.upgrade() else {
                break;
            };
            let levels = match stop_levels(&settings) {
                Ok(levels) => levels,
                Err(error) => {
                    tracing::warn!(%error, "the stop levels are unreadable; nothing is stopped or released");
                    continue;
                }
            };
            *WATCHED.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = levels.clone();
            let mut readings = HashMap::new();
            for key in levels.keys() {
                let Some((provider, profile)) = key.split_once('/') else { continue };
                match read(provider.to_string(), profile.to_string()).await {
                    Ok(usage) => {
                        readings.insert(key.clone(), usage);
                    }
                    Err(error) => tracing::debug!(account = key, %error, "usage unreadable this round"),
                }
            }
            let stopped = stopped();
            let decision = decide(&levels, &readings, &stopped);
            for key in &decision.release {
                release_key(key);
            }
            // Accounts still stopped are swept again, for a chat that slipped
            // in between.
            let sweep = decision.stop.iter().chain(stopped.iter().filter(|key| !decision.release.contains(key)));
            for key in sweep {
                let (Some((provider, profile)), Some(level)) = (key.split_once('/'), levels.get(key)) else {
                    continue;
                };
                stop_account(&registry, provider, profile, *level).await;
            }
        }
    });
}

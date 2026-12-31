//! Stopping every chat on an account whose usage reached the stop level the
//! user set for it (docs/designs/stop-at-usage-limit.md).
//!
//! Some accounts have paid extra usage past their plan: once a window is
//! full the provider keeps answering and bills the rest. Others the user
//! wants to keep a share of. Each account can have its own stop level, from
//! [`LOWEST`]% to 100%. For an account with one, the watcher here reads its
//! usage every [`EVERY`] and as soon as a level is saved, whether or not a
//! page is open. When any window reads at or past the level, the account is
//! marked stopped and every live chat on it is closed, which ends its provider
//! process and the subagents inside it, and programs it left running are
//! killed.
//!
//! While an account is stopped, [`refusal`] answers why for it, and every
//! way of spending its usage asks first: `WorkbenchRegistry::execute` before a
//! message, a resume or the start of an existing chat, and `ai_run::run` before
//! any short AI run, such as a watcher or a commit message. One already
//! running when the account stops is ended too ([`until_stopped`]).
//!
//! The stop lifts when a later reading shows every window under the level,
//! when the level is raised past the reading, or when the stop is turned off.
//! With Auto-resume on, as for a provider's own limit (`limit_resume`), the
//! chats the stop held are sent on then: the first line waiting in a chat's
//! queue goes out, or `continue` to a chat cut off mid-turn. Otherwise they
//! wait for the user.
//!
//! A new chat can still be made on a stopped account: it is created without
//! its agent, says why, and its first message waits in its queue. Anything
//! else sent to a chat on a stopped account is refused, and Atelier's own
//! lines (`tell_chat`) wait in the queue instead, each once. Open pages are told which accounts are stopped
//! ([`stopped_frame`]), so the chat says so before anything is sent.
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
use crate::provider_cli::{self, ProviderId};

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

/// Cohesive runtime state for usage-limit account stops.
///
/// Consolidates saved-level change notifications, currently stopped accounts,
/// watched stop levels, held chats, page broadcast notifications, and immediate
/// wakeups for [`Self::until_stopped`].
pub struct UsageStop {
    saved: tokio::sync::watch::Sender<()>,
    stopped: RwLock<HashMap<String, u8>>,
    watched: RwLock<Levels>,
    held: RwLock<HashMap<String, HashSet<String>>>,
    told: RwLock<Option<tokio::sync::broadcast::Sender<Value>>>,
    changed: tokio::sync::Notify,
}

impl Default for UsageStop {
    fn default() -> Self {
        Self::new()
    }
}

impl UsageStop {
    pub fn new() -> Self {
        Self {
            saved: tokio::sync::watch::channel(()).0,
            stopped: RwLock::default(),
            watched: RwLock::default(),
            held: RwLock::default(),
            told: RwLock::default(),
            changed: tokio::sync::Notify::new(),
        }
    }

    pub fn wants_fresh_reading(&self, key: &str, usage: &Value) -> bool {
        let level = self
            .watched
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(key)
            .copied();
        level.is_some_and(|level| {
            fullest(usage).is_some_and(|percent| percent >= f64::from(level) - NEAR)
        })
    }

    #[cfg(test)]
    pub(crate) fn watch_at(&self, key: &str, level: u8) {
        self.watched
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key.to_string(), level);
    }

    pub fn stopped(&self) -> HashSet<String> {
        self.stopped
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .keys()
            .cloned()
            .collect()
    }

    pub fn stopped_level(&self, provider: &str, profile: Option<&str>) -> Option<u8> {
        let key = account_key(provider, profile);
        self.stopped
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&key)
            .copied()
    }

    pub fn stopped_frame(&self) -> Value {
        let stopped = self
            .stopped
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        json!({"kind":"usage-stop","stopped":stopped})
    }

    pub fn tell_pages(&self, sender: tokio::sync::broadcast::Sender<Value>) {
        *self
            .told
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(sender);
    }

    fn told(&self) {
        if let Some(sender) = self
            .told
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
        {
            let _ = sender.send(self.stopped_frame());
        }
    }

    pub fn refusal(&self, provider: &str, profile: Option<&str>) -> Option<String> {
        let key = account_key(provider, profile);
        let level = self
            .stopped
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&key)
            .copied();
        level.map(|level| refusal_for(&key, level))
    }

    pub async fn until_stopped(&self, key: String) -> String {
        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let level = self
                .stopped
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&key)
                .copied();
            if let Some(level) = level {
                return refusal_for(&key, level);
            }
            notified.await;
        }
    }

    pub fn hold(&self, provider: &str, profile: Option<&str>, session_id: &str) {
        let key = account_key(provider, profile);
        if self
            .stopped
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(&key)
        {
            self.held
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .entry(key)
                .or_default()
                .insert(session_id.to_string());
        }
    }

    pub fn release(&self, provider: &str, profile: &str) -> HashSet<String> {
        self.release_key(&account_key(provider, Some(profile)))
    }

    fn release_key(&self, key: &str) -> HashSet<String> {
        let lifted = self
            .stopped
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key);
        let held = self
            .held
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key)
            .unwrap_or_default();
        if lifted.is_some() {
            self.told();
            tracing::info!(
                account = key,
                "usage is under its stop level again; chats on the account may run"
            );
        }
        held
    }

    fn mark_stopped(&self, key: String, level: u8) -> Option<u8> {
        let before = self
            .stopped
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key, level);
        if before != Some(level) {
            self.changed.notify_waiters();
            self.told();
        }
        before
    }

    fn notify_saved(&self) {
        self.saved.send_replace(());
    }

    fn subscribe_saved(&self) -> tokio::sync::watch::Receiver<()> {
        self.saved.subscribe()
    }

    fn set_watched(&self, levels: Levels) {
        *self
            .watched
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = levels;
    }
}

static GLOBAL: LazyLock<UsageStop> = LazyLock::new(UsageStop::new);

/// One account's key, the same one the usage cache uses. The computer's own
/// account is `system`, however it is named.
pub fn account_key(provider: &str, profile: Option<&str>) -> String {
    let profile = profile.filter(|profile| !profile.is_empty()).unwrap_or(SYSTEM);
    format!("{provider}/{profile}")
}

/// Whether a saved key is written as an account's: a provider and one profile
/// id. The provider may be one this version does not have, so its level is
/// still there when it is back.
pub fn valid_key(key: &str) -> bool {
    key.split_once('/').is_some_and(|(provider, profile)| {
        !provider.is_empty()
            && !profile.is_empty()
            && !profile.contains('/')
            && !profile.chars().any(char::is_whitespace)
    })
}

/// Why a stop level cannot be set for an account: its provider is not known,
/// or has no limits it says the use of.
pub fn refuses(key: &str) -> Option<String> {
    if !valid_key(key) {
        return Some(format!("{key:?} is not an account"));
    }
    let provider = ProviderId::stored(key.split_once('/')?.0);
    match provider_cli::find(&provider) {
        Ok(cli) => cli.usage().and(|usage| usage.limits()).or_refuse().err(),
        Err(unknown) => Some(unknown.to_string()),
    }
}

/// The fullest window of a reading, in percent, or `None` when it has no figure.
fn fullest(usage: &Value) -> Option<f64> {
    if usage["available"] == false {
        return None;
    }
    let windows = usage["windows"].as_array().into_iter().flatten();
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
    GLOBAL.wants_fresh_reading(key, usage)
}

/// Watch an account at this level without a running watcher.
#[cfg(test)]
pub(crate) fn watch_at(key: &str, level: u8) {
    GLOBAL.watch_at(key, level);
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
    GLOBAL.stopped()
}

/// The level an account stopped at, or `None` while it may run.
pub fn stopped_level(provider: &str, profile: Option<&str>) -> Option<u8> {
    GLOBAL.stopped_level(provider, profile)
}

/// The frame that tells a page which accounts are stopped, and at what level.
pub fn stopped_frame() -> Value {
    GLOBAL.stopped_frame()
}

/// Tell every open page from now on when an account stops or its stop lifts.
pub fn tell_pages(sender: tokio::sync::broadcast::Sender<Value>) {
    GLOBAL.tell_pages(sender);
}

/// Why nothing may run on this account now, or `None` when it may.
pub fn refusal(provider: &str, profile: Option<&str>) -> Option<String> {
    GLOBAL.refusal(provider, profile)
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
    GLOBAL.until_stopped(key).await
}

/// Remember that chat `session_id` waits for its account's stop to lift,
/// while the account is stopped.
pub fn hold(provider: &str, profile: Option<&str>, session_id: &str) {
    GLOBAL.hold(provider, profile, session_id);
}

/// Lift the stop on an account. Answers the chats it held.
pub fn release(provider: &str, profile: &str) -> HashSet<String> {
    GLOBAL.release(provider, profile)
}

fn release_key(key: &str) -> HashSet<String> {
    GLOBAL.release_key(key)
}

/// Send on the chats a lifted stop held: the first line waiting in a chat's
/// queue, or `continue` to one cut off mid-turn, as Auto-resume does after a
/// provider's own limit.
pub async fn send_on(registry: &WorkbenchRegistry, held: HashSet<String>) {
    for session_id in held {
        let waiting = registry.database().queued_messages(session_id.clone()).await.unwrap_or_default();
        if waiting.is_empty() {
            super::limit_resume::resume(registry, &session_id).await;
            continue;
        }
        let push = Command {
            kind: CommandKind::PromptPush,
            fields: serde_json::Map::from_iter([
                ("sessionId".into(), json!(session_id)),
                ("from".into(), json!({"kind": "limit", "label": "Usage is under its stop level again"})),
            ]),
        };
        if let Err(error) = registry.execute(&push).await {
            tracing::warn!(chat = session_id, %error, "a chat could not be sent on after its account's stop lifted");
        }
    }
}

/// Mark an account stopped at `level` percent and close every live chat on
/// it. Answers the chats it closed.
pub async fn stop_account(registry: &WorkbenchRegistry, provider: &str, profile: &str, level: u8) -> Vec<String> {
    let key = account_key(provider, Some(profile));
    let before = GLOBAL.mark_stopped(key.clone(), level);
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
        if registry.mid_turn(&session_id).await.unwrap_or(false) {
            hold(provider, session.profile.as_deref(), &session_id);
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
pub async fn tell(registry: &WorkbenchRegistry, session_id: &str, level: u8) -> Result<(), String> {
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
    settings.set_setting(STOP_AT, stored.as_deref()).map_err(|why| why.to_string())?;
    GLOBAL.notify_saved();
    Ok(())
}

/// Reads one account's usage: provider, profile id.
pub type Reader =
    Arc<dyn Fn(String, String) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>> + Send + Sync>;

/// Watch the accounts with a stop level for as long as the registry lives.
pub fn watch(settings: Arc<crate::db::Database>, registry: Arc<WorkbenchRegistry>, read: Reader) {
    let registry = Arc::downgrade(&registry);
    let mut saved = GLOBAL.subscribe_saved();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            // The sender is never dropped, so `changed` only answers a save.
            tokio::select! {
                _ = every.tick() => {}
                _ = saved.changed() => {}
            }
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
            GLOBAL.set_watched(levels.clone());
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
            let resuming = matches!(crate::routes::limit_settings::resuming_since(&settings), Ok(Some(_)));
            for key in &decision.release {
                let held = release_key(key);
                if resuming {
                    send_on(&registry, held).await;
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn usage_stop_instances_are_isolated_and_wake_immediately() {
        let a = Arc::new(UsageStop::new());
        let b = UsageStop::new();

        let waiter_a = a.clone();
        let waiting = tokio::spawn(async move { waiter_a.until_stopped("claude/work".into()).await });
        tokio::task::yield_now().await;

        assert_eq!(b.stopped_level("claude", Some("work")), None);
        a.mark_stopped("claude/work".into(), 85);
        assert_eq!(b.stopped_level("claude", Some("work")), None);

        let message = tokio::time::timeout(Duration::from_millis(250), waiting)
            .await
            .expect("until_stopped should wake immediately without 1s polling")
            .unwrap();
        assert!(message.contains("85%"));

        a.hold("claude", Some("work"), "chat-1");
        assert_eq!(a.release("claude", "work"), HashSet::from(["chat-1".to_string()]));
        assert_eq!(a.stopped_level("claude", Some("work")), None);
    }
}

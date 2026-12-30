//! The maintenance of every provider's files: what each one needs is its
//! adapter's answer (`provider_cli::maintenance`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::profiles::Profiles;
use super::records;
use super::registry::WorkbenchRegistry;
use super::store::Session;
use crate::maintenance::Job;
use crate::provider_cli::maintenance::{folders_in, Maintenance};
use crate::provider_cli::{self, ProviderId};

/// Every provider whose files need it, with its id.
fn each() -> impl Iterator<Item = (&'static str, &'static dyn Maintenance)> {
    provider_cli::all().iter().filter_map(|cli| Some((cli.about().id, cli.maintenance().yes()?)))
}

/// The jobs of every provider, once, when the app starts.
pub fn start(data: &Path) -> Vec<Job> {
    each().flat_map(|(_, maintenance)| maintenance.start(data)).collect()
}

/// How long an approval review has been idle before it is deleted.
const REVIEW_IDLE: Duration = Duration::from_secs(3600);

/// Delete a chat at its provider. Once its agent has deleted it, the chat is
/// deleted in the app too, so what cannot be cleared after that is only logged.
pub async fn delete(registry: &WorkbenchRegistry, session: &Session) -> Result<(), String> {
    // A chat that its provider never named is kept only by the app.
    let Some(chat) = session.external_id.clone() else { return Ok(()) };
    let held = Session { profile: holder(registry.accounts(), session, &chat), ..session.clone() };
    let session = &held;
    let (provider, profile) = (&session.provider, session.profile.as_deref());
    // An account that was removed took its record of the chat with it.
    if super::profiles::ambient().is_some_and(|accounts| accounts.removed(provider, profile)) {
        return Ok(());
    }
    let maintenance = provider_cli::find(&ProviderId::stored(provider))?.maintenance().yes();
    let by_agent = maintenance.is_none_or(|maintenance| maintenance.agent_deletes());
    if by_agent {
        super::acp::client::delete_session(session).await?;
    }
    let Some(maintenance) = maintenance else { return Ok(()) };
    let (account, folder) = (registry.account(provider, profile)?, registry.account_dir(provider, profile));
    let forgotten = blocking(move || maintenance.forget(&account, &folder, &chat)).await;
    if let (true, Err(error)) = (by_agent, &forgotten) {
        tracing::warn!(%error, session = %session.id, %provider, "what the provider kept of a deleted chat is still there");
        return Ok(());
    }
    forgotten
}

/// The account that keeps a chat's record. A chat found on the disk by an older
/// version of Atelier names no account; deleted in the wrong one, it is found
/// again on the next load.
fn holder(accounts: &Profiles, session: &Session, chat: &str) -> Option<String> {
    let own = session.profile.clone();
    if own.is_some() || records::find(&session.provider, &accounts.chat_dir(&session.provider, None), chat).is_some() {
        return own;
    }
    accounts
        .everywhere(&session.provider)
        .into_iter()
        .find(|(_, folder)| records::find(&session.provider, folder, chat).is_some())
        .map(|(id, _)| id)
}

/// Delete the finished approval reviews of every account, and the saved chats
/// that older versions of Atelier made of them.
pub async fn clear_reviews(registry: &WorkbenchRegistry) {
    for (provider, maintenance) in each() {
        let mut accounts = registry.account_directories(provider);
        accounts.sort();
        accounts.dedup();
        for account in accounts {
            let folder = account.clone();
            let cleared = match blocking(move || maintenance.clear_reviews(&folder, REVIEW_IDLE)).await {
                Ok(cleared) => cleared,
                Err(error) => {
                    tracing::info!(provider, account = %account.display(), %error, "approval reviews not deleted");
                    continue;
                }
            };
            if !cleared.is_empty() {
                tracing::info!(provider, account = %account.display(), reviews = cleared.len(), "approval reviews deleted");
            }
            for id in cleared {
                if let Err(error) = forget_saved(registry, provider, id).await {
                    tracing::warn!(provider, %error, "the saved chat of an approval review not deleted");
                }
            }
        }
    }
}

async fn forget_saved(registry: &WorkbenchRegistry, provider: &str, external_id: String) -> Result<(), String> {
    match registry.database().session_by_external_id(external_id).await? {
        Some(saved) if saved.provider == provider => registry.database().delete_session(saved.id).await,
        _ => Ok(()),
    }
}

/// Delete the chats that agents began and nobody used for `older_than`, in
/// every account, and answer the bytes that gave back. An account that fails is
/// logged and left for the next run.
pub async fn sweep(registry: &WorkbenchRegistry, older_than: Duration) -> u64 {
    let mut bytes = 0;
    for (provider, maintenance) in each() {
        let mut accounts = registry.account_directories(provider);
        accounts.sort();
        accounts.dedup();
        for account in accounts {
            let folder = account.clone();
            match blocking(move || maintenance.sweep(&folder, older_than)).await {
                Ok(swept) => {
                    bytes += swept.bytes;
                    if swept.chats > 0 {
                        tracing::info!(provider, account = %account.display(), chats = swept.chats, bytes = swept.bytes, "old chats of agents deleted");
                    }
                }
                Err(error) => tracing::info!(provider, account = %account.display(), %error, "old chats of agents not deleted"),
            }
        }
    }
    bytes
}

/// The records of chats that agents began, in the accounts the app keeps under
/// `profiles`.
pub fn records_by_agents(profiles: &Path) -> Vec<PathBuf> {
    each()
        .flat_map(|(provider, maintenance)| {
            folders_in(&profiles.join(provider)).into_iter().flat_map(move |account| maintenance.records_by_agents(&account))
        })
        .collect()
}

/// Take out of every provider's own settings what older versions of Atelier
/// wrote there.
pub fn tidy() -> Vec<Result<String, String>> {
    each().filter_map(|(_, maintenance)| maintenance.tidy().transpose()).collect()
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(work).await.map_err(|error| error.to_string()).and_then(|done| done)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const THREAD: &str = "01a10296-033b-7ff1-90fa-f84e4cb55d28";

    /// A chat saved without its account is deleted in the one that keeps it.
    #[test]
    fn a_chat_without_an_account_is_deleted_where_its_record_is() {
        let root = tempfile::tempdir().unwrap();
        let system = std::collections::BTreeMap::from([("codex", root.path().join("codex"))]);
        let accounts = Profiles::new(root.path().join("profiles"), system);
        let work = accounts.create("codex", "Work").unwrap().id;
        let session = |profile: Option<&str>| -> Session {
            serde_json::from_value(json!({
                "id":"c", "provider":"codex", "externalId":THREAD, "projectId":"p", "projectPath":"/p", "cwd":"/p",
                "model":null, "permissionMode":"on-request", "effort":null, "collaborationMode":null, "profile":profile,
                "title":null, "state":"dormant", "origin":"terminal",
                "createdAt":"2026-09-05T00:00:00Z", "lastActiveAt":"2026-09-05T00:00:00Z"
            }))
            .unwrap()
        };
        assert_eq!(holder(&accounts, &session(None), THREAD), None, "a chat with no record keeps no account");

        let day = accounts.chat_dir("codex", Some(&work)).join("sessions/2026/09/05");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(day.join(format!("rollout-2026-09-05T00-00-00-{THREAD}.jsonl")), "{}\n").unwrap();
        assert_eq!(holder(&accounts, &session(None), THREAD), Some(work), "WRONG_ACCOUNT");
        assert_eq!(holder(&accounts, &session(Some("other")), THREAD).as_deref(), Some("other"));
    }
}

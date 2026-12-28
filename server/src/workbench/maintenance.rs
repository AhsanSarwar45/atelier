//! The maintenance of every provider's files: what each one needs is its
//! adapter's answer (`provider_cli::maintenance`).

use std::path::{Path, PathBuf};
use std::time::Duration;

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

/// Delete a chat at its provider. Once its agent has deleted it, the chat is
/// deleted in the app too, so what cannot be cleared after that is only logged.
pub async fn delete(registry: &WorkbenchRegistry, session: &Session) -> Result<(), String> {
    // A chat that its provider never named is kept only by the app.
    let Some(chat) = session.external_id.clone() else { return Ok(()) };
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

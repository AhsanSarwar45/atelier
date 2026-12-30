//! The work a provider's own files need that no chat asks for.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::account::Account;
use crate::maintenance::Job;

/// The maintenance of a provider's files. A folder is that of one of its
/// accounts.
pub trait Maintenance: Send + Sync {
    /// The app starts. `data` is its own data folder, where the adapter may
    /// keep what it learned from the provider's files, so that it reads them
    /// only once. The jobs run as long as the app does.
    fn start(&self, data: &Path) -> Vec<Job>;

    /// Whether the provider's agent deletes a chat it is asked to delete. If
    /// not, [`Maintenance::forget`] deletes the chat.
    fn agent_deletes(&self) -> bool;

    /// Delete what is left of a chat once the provider's agent was asked to
    /// delete it, or the whole chat where the agent cannot. A chat that is not
    /// there is deleted already.
    fn forget(&self, account: &Account, folder: &Path, chat: &str) -> Result<(), String>;

    /// Delete the chats of an account that agents began and that nobody used
    /// for `older_than`. The app lists none of them, so no other rule deletes
    /// them.
    fn sweep(&self, folder: &Path, older_than: Duration) -> Result<Swept, String>;

    /// Delete the chats in which the provider's own agent only decided on an
    /// approval request, once they have been idle for `older_than`, and answer
    /// their ids. The chat that asked shows the decision.
    fn clear_reviews(&self, folder: &Path, older_than: Duration) -> Result<Vec<String>, String>;

    /// The records of an account's chats that agents began. Nobody opens those
    /// again, so the images in them are replaced once they are finished.
    fn records_by_agents(&self, folder: &Path) -> Vec<PathBuf>;

    /// Take out of the provider's own settings what older versions of Atelier
    /// wrote there. The answer tells the user what was removed.
    fn tidy(&self) -> Result<Option<String>, String>;
}

/// What a sweep deleted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub chats: usize,
    /// The bytes that the account's folder is smaller by.
    pub bytes: u64,
}

/// The folders directly in a folder.
pub fn folders_in(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

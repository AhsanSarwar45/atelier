//! The conversations DeepSeek Harness keeps. Atelier's plugin deletes a chat
//! with those of its subagents.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::DeepSeek;
use crate::maintenance::Job;
use crate::provider_cli::maintenance::{folders_in, Maintenance, Swept};
use crate::provider_cli::Account;

impl Maintenance for DeepSeek {
    fn start(&self, _: &Path) -> Vec<Job> {
        Vec::new()
    }

    fn agent_deletes(&self) -> bool {
        true
    }

    fn forget(&self, _: &Account, folder: &Path, chat: &str) -> Result<(), String> {
        delete(folder, chat)
    }

    /// The conversation of a subagent is deleted with its chat.
    fn sweep(&self, _: &Path, _: Duration) -> Result<Swept, String> {
        Ok(Swept::default())
    }

    /// They are compressed, and no program but the harness reads them.
    fn records_by_agents(&self, _: &Path) -> Vec<PathBuf> {
        Vec::new()
    }

    fn tidy(&self) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// Delete one conversation of an account, wherever its project was. One that
/// is not there is deleted already.
pub fn delete(account: &Path, conversation: &str) -> Result<(), String> {
    if uuid::Uuid::parse_str(conversation).is_err() {
        return Err(format!("{conversation} is not a DeepSeek conversation."));
    }
    let index = account.join("storages/session_projcache/sessions").join(format!("{conversation}.json"));
    let folders = folders_in(&account.join("sessions")).into_iter().map(|project| project.join(conversation));
    let removed = folders.map(std::fs::remove_dir_all).chain([std::fs::remove_file(index)]);
    match removed.filter_map(Result::err).find(|error| error.kind() != std::io::ErrorKind::NotFound) {
        Some(error) => Err(error.to_string()),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_conversation_is_deleted() {
        let account = tempfile::tempdir().unwrap();
        let (one, other) = ("6f2b0a52-0b54-4a35-9d0a-7f0f2b7a1c01", "6f2b0a52-0b54-4a35-9d0a-7f0f2b7a1c02");
        for id in [one, other] {
            std::fs::create_dir_all(account.path().join("sessions/--home-me--").join(id)).unwrap();
        }
        delete(account.path(), one).unwrap();
        delete(account.path(), one).unwrap();
        assert!(!account.path().join("sessions/--home-me--").join(one).exists());
        assert!(account.path().join("sessions/--home-me--").join(other).exists());
        assert!(delete(account.path(), "..").is_err());
    }
}

//! The maintenance of Antigravity's files.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{conversations, Antigravity};
use crate::maintenance::Job;
use crate::provider_cli::maintenance::{Maintenance, Swept};
use crate::provider_cli::Account;

impl Maintenance for Antigravity {
    fn start(&self, _: &Path) -> Vec<Job> {
        Vec::new()
    }

    /// It has no request for it.
    fn agent_deletes(&self) -> bool {
        false
    }

    fn forget(&self, account: &Account, folder: &Path, chat: &str) -> Result<(), String> {
        tokio::runtime::Handle::current().block_on(conversations::delete(account, folder, chat))
    }

    /// The conversation of a subagent is deleted with the chat that started it,
    /// and that of a short run by the run itself.
    fn sweep(&self, _: &Path, _: Duration) -> Result<Swept, String> {
        Ok(Swept::default())
    }

    /// It keeps none.
    fn clear_reviews(&self, _: &Path, _: Duration) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    /// A transcript names the files of its images and holds none.
    fn records_by_agents(&self, _: &Path) -> Vec<PathBuf> {
        Vec::new()
    }

    fn tidy(&self) -> Result<Option<String>, String> {
        Ok(None)
    }
}

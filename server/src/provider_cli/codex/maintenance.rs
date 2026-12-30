//! The maintenance of Codex's files: it never deletes anything of a thread by
//! itself (`sweep.rs`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{history, records, sweep, Codex};
use crate::maintenance::Job;
use crate::provider_cli::maintenance::{Swept, Maintenance};
use crate::provider_cli::Account;

impl Maintenance for Codex {
    /// What the end of each rollout says is kept, so a restart does not read
    /// every rollout again.
    fn start(&self, data: &Path) -> Vec<Job> {
        history::keep_answers_in(data.join("codex-rollouts.json"));
        Vec::new()
    }

    /// It only archives a thread, so its files are left to delete.
    fn agent_deletes(&self) -> bool {
        true
    }

    fn forget(&self, _: &Account, folder: &Path, chat: &str) -> Result<(), String> {
        sweep::forget_thread(folder, chat)
    }

    fn sweep(&self, account: &Path, older_than: Duration) -> Result<Swept, String> {
        sweep::sweep(account, Path::new("/proc"), older_than, chrono::Utc::now())
    }

    fn clear_reviews(&self, account: &Path, older_than: Duration) -> Result<Vec<String>, String> {
        sweep::clear_reviews(account, Path::new("/proc"), older_than, chrono::Utc::now())
    }

    fn records_by_agents(&self, account: &Path) -> Vec<PathBuf> {
        records::records_by_agents(account)
    }

    fn tidy(&self) -> Result<Option<String>, String> {
        Ok(None)
    }
}

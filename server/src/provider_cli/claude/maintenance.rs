//! The maintenance of Claude Code's files. It deletes old chats itself,
//! by its own setting, and the chats it is asked to delete.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{doing_hook, history, record_scan, Claude};
use crate::maintenance::Job;
use crate::provider_cli::maintenance::{Swept, Maintenance};
use crate::provider_cli::Account;

impl Maintenance for Claude {
    /// What each record says is kept, so a restart does not read every record
    /// again (bw-69sa.3), and so is how far each was read, so opening a chat
    /// again reads only the lines written since.
    fn start(&self, data: &Path) -> Vec<Job> {
        history::keep_summaries_in(data.join("claude-summaries.json"));
        record_scan::keep_in(data.join("transcript-scans.json"));
        vec![record_scan::job()]
    }

    fn agent_deletes(&self) -> bool {
        true
    }

    fn forget(&self, _: &Account, _: &Path, _chat: &str) -> Result<(), String> {
        Ok(())
    }

    fn sweep(&self, _account: &Path, _older_than: Duration) -> Result<Swept, String> {
        Ok(Swept::default())
    }

    /// It keeps none.
    fn clear_reviews(&self, _: &Path, _: Duration) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    /// The records of subagents, which are kept beside their chat's.
    fn records_by_agents(&self, account: &Path) -> Vec<PathBuf> {
        history::subagent_record_files(account)
    }

    /// The `doing` hook, which older versions wrote into the user's settings
    /// at every start (bw-t26l.20).
    fn tidy(&self) -> Result<Option<String>, String> {
        let (taken, settings) = doing_hook::unwire_global()?;
        let hooks = if taken == 1 { "hook" } else { "hooks" };
        Ok((taken > 0).then(|| format!("Removed {taken} legacy chat-status {hooks} from {}.", settings.display())))
    }
}

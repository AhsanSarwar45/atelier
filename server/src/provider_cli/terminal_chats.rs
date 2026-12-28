//! The chats of a provider that another program has open, such as a terminal.

use std::path::{Path, PathBuf};

use crate::workbench::external::{ExternalSession, ProviderActivity};

/// How a provider's own programs show which chats they have open.
pub trait TerminalChats: Send + Sync {
    /// The chats of these accounts that programs on this computer have open,
    /// this app's own agents included. `accounts` are the folders of the
    /// accounts, and `proc_root` is where the system lists its processes.
    fn open_now(&self, accounts: &[PathBuf], proc_root: &Path, now_ms: i64) -> Vec<ExternalSession>;

    /// How what a chat is doing is read from its record. It is asked for a
    /// chat that `open_now` cannot say it of, and is None when `open_now`
    /// reads the record itself.
    fn doing(&self) -> Option<fn(record: &Path) -> ProviderActivity>;

    /// What `atelier hook NAME` does with the event that it is given, for a
    /// hook that this provider's settings run. None for any other name.
    fn hook(&self, name: &str) -> Option<fn(event: &str)>;
}

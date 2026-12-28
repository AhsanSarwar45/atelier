//! What in a repository makes a provider's agent run commands of its own
//! accord, before or without asking the user.

use std::path::{Path, PathBuf};

use super::Support;

/// A file of a repository, and what the agent would run from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeFile {
    pub path: PathBuf,
    /// Each one complete, as a user would type it: trust is given to these
    /// words, so two that do different things must read differently.
    pub commands: Vec<String>,
}

pub trait ProjectCode: Send + Sync {
    /// The files that apply to a chat in `folder`, whose checkout is at `root`.
    fn in_folder(&self, folder: &Path, root: &Path) -> Vec<CodeFile>;
    /// The arguments that start its agent without any of it.
    fn leave_out(&self) -> Support<[&'static str]>;
}

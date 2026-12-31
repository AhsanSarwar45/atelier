//! Where a provider's settings of one kind apply: a whole account, or one
//! project worked on as that account.

use super::Account;
use crate::workbench::{profiles, provider_settings::Scope};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Site {
    pub scope: Scope,
    /// The home folder.
    pub home: PathBuf,
    /// The account's folder.
    pub folder: PathBuf,
    pub account: Account,
}

impl Site {
    pub fn project(&self) -> Option<&Path> {
        match &self.scope {
            Scope::Account { .. } => None,
            Scope::Project { path } => Some(path),
        }
    }

    /// The account itself, wherever this is.
    pub fn of_account(&self) -> Self {
        Self { scope: Scope::Account { profile_id: None }, ..self.clone() }
    }

    /// The folder the provider's program runs in for it.
    pub fn run_in(&self) -> PathBuf {
        self.project().map_or_else(profiles::account_folder, Path::to_path_buf)
    }
}

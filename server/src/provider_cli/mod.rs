//! The command-line tools the providers ship, and what the app does with
//! every one of them alike: read the installed version, find the latest
//! release, and run the tool's own update, as root when only root can change
//! the install.
//!
//! Nothing here names a provider. What differs between them, from how a
//! version is printed to where a default is saved, is a [`CliAdapter`], one
//! file for each provider beside this one. A new provider is a new adapter
//! and a line in [`ADAPTERS`].

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::workbench::provider_defaults::{OwnerSettings, ProviderDefaults};

// Read as part of this folder, so each `mod` line in it is a folder here.
#[path = "adapters.rs"]
pub(crate) mod adapters;
pub mod one_shot;
pub mod releases;
pub use adapters::ADAPTERS;

/// What one provider's command-line tool needs that the others do not.
pub trait CliAdapter: Send + Sync {
    /// The provider's id, as chats and settings store it.
    fn provider(&self) -> &'static str;
    /// The tool's name as its maker writes it.
    fn name(&self) -> &'static str;
    /// The program, as it is typed.
    fn tool(&self) -> &'static str;
    /// The environment variable that names the program to use.
    fn path_variable(&self) -> &'static str;
    /// The package its releases are published under on npm.
    fn package(&self) -> &'static str;
    /// The release channel this computer follows: an npm distribution tag.
    fn channel(&self) -> String {
        "latest".into()
    }
    /// The arguments that make the tool update itself.
    fn update_arguments(&self) -> &'static [&'static str] {
        &["update"]
    }
    /// The version in what `--version` prints.
    fn version(&self, printed: &str) -> Option<String> {
        releases::first_version(printed)
    }

    /// The settings file, in an account's folder, that holds its defaults.
    fn defaults_file(&self) -> &'static str;
    fn read_defaults(&self, file: &Path) -> Result<ProviderDefaults, String>;
    /// Save one default. `None` removes it, so the provider's own applies.
    fn write_default(&self, file: &Path, kind: &str, value: Option<&str>) -> Result<(), String>;
    /// Why the provider would not keep this value as a default, if it wouldn't.
    fn refuses_default(&self, _kind: &str, _value: &str) -> Option<&'static str> {
        None
    }
    /// The defaults a new chat starts with in a project: the account's, and
    /// any settings the provider lets the project or the computer add.
    fn settings_for_chat(&self, account: &Path, _project: &Path) -> OwnerSettings {
        match self.read_defaults(&account.join(self.defaults_file())) {
            Ok(defaults) => defaults.into(),
            Err(_) => OwnerSettings::default(),
        }
    }
    /// The permission mode of a chat nobody chose one for.
    fn permission_mode(&self) -> &'static str;
    /// The row of the model list that a saved model means, when it is
    /// spelled in a way only this provider uses. An exact spelling has been
    /// looked for already.
    fn row_for<'a>(&self, _models: &'a [Value], _saved: &str) -> Option<&'a Value> {
        None
    }
    /// How it answers one prompt with no chat (`crate::ai_run`), if it can.
    fn one_shot(&self) -> Option<&'static dyn one_shot::OneShot> {
        None
    }
}

pub fn all() -> &'static [&'static dyn CliAdapter] {
    ADAPTERS
}

/// The providers that can answer one prompt with no chat.
pub fn one_shot_providers() -> impl Iterator<Item = &'static str> {
    ADAPTERS.iter().filter(|adapter| adapter.one_shot().is_some()).map(|adapter| adapter.provider())
}

pub fn find(provider: &str) -> Option<&'static dyn CliAdapter> {
    ADAPTERS.iter().copied().find(|adapter| adapter.provider() == provider)
}

/// The installed program, or none. A path named in the environment is the
/// only one looked at: updating some other copy because that one is missing
/// would change a program the user did not point the app at.
fn installed_at(cli: &dyn CliAdapter) -> Option<PathBuf> {
    if let Some(named) = std::env::var_os(cli.path_variable()).filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(named)).filter(|path| crate::routes::runnable(path));
    }
    crate::routes::find_tool(cli.tool(), &[]).filter(|path| crate::routes::runnable(path))
}

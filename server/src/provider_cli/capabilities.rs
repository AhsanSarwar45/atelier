//! What a provider may be able to do. Each trait holds what shared code asks
//! about one ability; an ability with nothing more to ask yet is a
//! [`Support<()>`](Support).

use std::path::Path;

use futures::future::BoxFuture;
use serde_json::Value;

use super::support::Support;
use crate::workbench::provider_defaults::{OwnerSettings, ProviderDefaults};

/// The releases of the provider's program, and its update.
pub trait Releases: Send + Sync {
    /// The release channel this computer follows.
    fn channel(&self) -> String;
    /// The newest version in a channel, or why it is not known.
    fn latest(&self, channel: String) -> BoxFuture<'static, Result<String, String>>;
    /// The arguments that make the program update itself.
    fn update(&self) -> &'static [&'static str];
    /// The version in what `--version` prints.
    fn version(&self, printed: &str) -> Option<String>;
}

/// Signing in to an account.
pub trait Accounts: Send + Sync {
    /// Whether an account can be added beside the one the program uses itself.
    fn several(&self) -> Support<()>;
}

/// How much of the account's plan is used.
pub trait Usage: Send + Sync {
    /// What the usage was spent on.
    fn breakdown(&self) -> Support<()>;
    /// Using a reset the account holds.
    fn reset(&self) -> Support<()>;
}

/// What the provider starts a new chat with, kept in its own settings.
pub trait Defaults: Send + Sync {
    /// The defaults saved in an account's folder.
    fn read(&self, account: &Path) -> Result<ProviderDefaults, String>;
    /// Save one default. `None` removes it, so the provider's own applies.
    fn write(&self, account: &Path, kind: &str, value: Option<&str>) -> Result<(), String>;
    /// Why the provider would not keep this value as a default, if it wouldn't.
    fn refuses(&self, kind: &str, value: &str) -> Option<&'static str>;
    /// The defaults a new chat starts with in a project: the account's, and
    /// any settings the provider lets the project or the computer add.
    fn for_chat(&self, account: &Path, project: &Path) -> OwnerSettings;
    /// The row of the model list that a saved model means, when it is
    /// spelled in a way only this provider uses. An exact spelling has been
    /// looked for already.
    fn row_for<'a>(&self, models: &'a [Value], saved: &str) -> Option<&'a Value>;
}

/// The provider's settings files, shown and changed in Atelier.
pub trait Settings: Send + Sync {
    /// The name of the settings page they are on.
    fn page(&self) -> &'static str;
}

/// The MCP servers in the provider's own settings.
pub trait Mcp: Send + Sync {
    /// Signing in to a server from Atelier.
    fn sign_in(&self) -> Support<()>;
}

pub trait Plugins: Send + Sync {
    /// Adding and removing the marketplaces plugins come from.
    fn marketplaces(&self) -> Support<()>;
}

/// The files that instruct the provider's agents.
pub trait AgentFiles: Send + Sync {
    /// The names of the files its instructions are read from.
    fn instructions(&self) -> &'static [&'static str];
}

/// What the user can do with a running chat.
pub struct Controls {
    /// Say something to the agent while it works.
    pub steer: Support<()>,
    pub stop_subagent: Support<()>,
    /// Ask what fills the context window.
    pub context_breakdown: Support<()>,
    /// Answer a permission request for every later one like it.
    pub always_allow: Support<()>,
}

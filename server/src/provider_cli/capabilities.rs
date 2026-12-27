//! What a provider may be able to do. Each trait holds what shared code asks
//! about one ability; an ability with nothing more to ask yet is a
//! [`Support<()>`](Support).

use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use serde_json::{Map, Value};

use super::account::{Run, Standing};
use super::files::{Place, SettingsFile, SettingsOf};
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

/// Signing in to an account, and running the program as one.
pub trait Accounts: Send + Sync {
    /// Whether an account can be added beside the one the program uses itself.
    fn several(&self) -> Support<()>;
    /// The folder the program keeps its own account in, for a user whose home
    /// folder is `home`.
    fn system_folder(&self, home: &Path) -> PathBuf;
    /// Make `run` use the account kept in `folder`: a variable, or flags
    /// before or after what is in `run.args` already. Files the program needs
    /// in the folder before it starts are written here too.
    fn point(&self, folder: &Path, run: &mut Run) -> std::io::Result<()>;
    fn sign_in(&self) -> &'static SignIn;
    /// The arguments that sign the account out.
    fn sign_out(&self) -> &'static [&'static str];
    fn who(&self) -> &'static Who;
    /// Whether the program may use another account than the one it is pointed
    /// at. An added account is then asked who is signed in before every start.
    fn confirm_every_start(&self) -> bool;
}

/// The program's own sign-in. It runs in a terminal, because a program may
/// print nothing and read nothing without one.
pub struct SignIn {
    pub args: &'static [&'static str],
    /// How the address of the page to open starts, in what it prints.
    pub page: &'static str,
    /// The one-time code to enter on that page, in what it prints.
    pub one_time_code: fn(&str) -> Option<String>,
    /// What it prints when it waits for a code from that page.
    pub asks_for_code: Option<&'static str>,
}

/// The question who is signed in.
pub struct Who {
    pub args: &'static [&'static str],
    /// It answers in full only in a terminal.
    pub in_a_terminal: bool,
    /// Read what it printed, on both its outputs.
    pub read: fn(&str) -> Standing,
}

/// The API the provider's agent sends its requests to, where the user can
/// have it use another one.
pub trait Apis: Send + Sync {
    /// Whether this is the API every chat uses unless the user changes it.
    fn ordinary(&self, api_type: &str, base_url: &str) -> bool;
    /// Whether this kind of API is the provider's own, at any address.
    fn own(&self, api_type: &str) -> bool;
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
    /// What is on that page, as JSON: the settings, the control each one has,
    /// and the layers they are kept in, strongest first. The screen draws it
    /// (`provider-schema.ts` has its shape).
    fn pages(&self) -> &'static str;
    /// The files the settings are kept in, weakest first.
    fn files(&self, of: SettingsOf) -> Vec<SettingsFile>;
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
    /// Where they are, category by category.
    fn places(&self) -> &'static [Place];
    /// The agents the user defined, for the menu of a chat in `project`.
    /// Empty when that menu does not list them.
    fn agents(&self, account: &Path, project: &Path) -> Vec<Value>;
}

/// The records the provider keeps of its chats, which Atelier can import.
/// `record` is the chat's own record.
pub trait Records: Send + Sync {
    /// The fields of the row of a finished workflow run: `state`, `seconds`,
    /// `tokens`, `calls` and `workflow`. None while it runs, and when the
    /// record does not know the task.
    fn finished_run(&self, record: &Path, task: &str) -> Option<Map<String, Value>>;
    /// The transcript of one agent of a workflow run, as the rows a chat's
    /// page is made of. None when no run of this chat has the agent.
    fn run_agent(&self, record: &Path, agent: &str) -> Option<Vec<Value>>;
    /// How a subagent's own record says which model and effort it runs on.
    /// None when the agent's messages say it.
    fn subagent_settings(&self) -> Option<SubagentSettingsOf>;
    /// The agent type an older version of Atelier saved for a workflow run.
    fn old_run_type(&self) -> Option<&'static str>;
}

/// The model and the effort of one subagent of the chat with this record. None
/// until they are written down.
pub type SubagentSettingsOf = fn(record: &Path, agent: &str) -> Option<(String, Option<String>)>;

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

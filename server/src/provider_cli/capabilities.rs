//! What a provider may be able to do. Each trait holds what shared code asks
//! about one ability; an ability with nothing more to ask yet is a
//! [`Support<()>`](Support).

use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use serde::Serialize;
use serde_json::Value;

use super::account::{Account, Run, Standing};
use super::files::{Place, SettingsFile, SettingsOf};
use super::support::Support;
pub use super::mcp::Mcp;
pub use super::plugins::Plugins;
pub use super::records::{Records, SubagentSettingsOf};
pub use super::terminal_chats::TerminalChats;
pub use super::maintenance::Maintenance;
pub use super::usage::Usage;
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

/// Its accounts: how one signs in, and running the program as one.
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
    /// Make `run` use the program's own account, which it finds by itself
    /// unless the environment says otherwise.
    fn point_at_system(&self, run: &mut Run);
    fn sign_in(&self) -> &'static SignIn;
    fn sign_out(&self, account: &Account) -> SignOut;
    fn who(&self) -> &'static Who;
    /// The plan, for a program that names it only when a conversation opens:
    /// read from the `_meta` of that answer.
    fn plan(&self, opened: &Value) -> Option<String>;
    /// Whether the program may use another account than the one it is pointed
    /// at. An added account is then asked who is signed in before every start.
    fn confirm_every_start(&self) -> bool;
}

/// A line the program waits for during a sign-in.
#[derive(Debug, PartialEq)]
pub struct Prompt {
    /// What it prints while it waits.
    pub says: &'static str,
    /// The field for the line, or `None` for the code the page hands out.
    pub field: Option<Field>,
}

impl Prompt {
    pub const fn code(says: &'static str) -> Self {
        Self { says, field: None }
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Field {
    pub label: &'static str,
    pub placeholder: &'static str,
    /// It is hidden while it is typed.
    pub secret: bool,
    /// The page where the user finds what to enter.
    pub link: Option<Link>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Link {
    pub label: &'static str,
    pub url: &'static str,
}

/// The program's own sign-in. It runs in a terminal, because a program may
/// print nothing and read nothing without one.
pub struct SignIn {
    pub args: &'static [&'static str],
    /// Get the account's folder ready, for a program that reads there where to
    /// keep the login.
    pub prepare: Option<fn(&Account) -> std::io::Result<AfterSignIn>>,
    /// How the address of the page to open starts, in what it prints.
    pub page: &'static str,
    /// The one-time code to enter on that page, in what it prints.
    pub one_time_code: fn(&str) -> Option<String>,
    /// The lines it may wait for: a code from that page, or something else.
    pub prompts: &'static [Prompt],
    /// The question it waits on in what it printed, where it has the user
    /// choose something before the sign-in is complete.
    pub choice: fn(&str) -> Option<Choice>,
}

/// What is left to do in the account's folder once a sign-in has ended, told
/// whether the account is signed in by it. If not, the folder has to be as it
/// was before the sign-in was prepared.
pub type AfterSignIn = Box<dyn FnOnce(bool) -> std::io::Result<()> + Send>;

/// A question the program asks during a sign-in, with the answers it takes.
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct Choice {
    pub question: String,
    pub options: Vec<ChoiceOption>,
}

#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct ChoiceOption {
    /// What is entered in the program to choose this one.
    pub answer: String,
    pub label: String,
}

/// How an account is signed out.
pub enum SignOut {
    /// The arguments for the program.
    Run(&'static [&'static str]),
    /// Remove this file of the account's folder, for a program whose own
    /// sign-out could reach another account.
    Remove(&'static str),
}

/// The question who is signed in.
pub enum Who {
    /// The program answers it.
    Program {
        args: &'static [&'static str],
        /// It answers in full only in a terminal.
        in_a_terminal: bool,
        /// Read what it printed about this account, on both its outputs.
        read: fn(&str, &Account) -> Standing,
    },
    /// The account's folder answers it, for a program that does not say or
    /// that may not be on this computer yet.
    Folder(fn(&Path) -> Standing),
}

/// The API the provider's agent sends its requests to, where the user can
/// have it use another one.
pub trait Apis: Send + Sync {
    /// Whether this is the API every chat uses unless the user changes it.
    fn ordinary(&self, api_type: &str, base_url: &str) -> bool;
    /// Whether this kind of API is the provider's own, at any address.
    fn own(&self, api_type: &str) -> bool;
}

/// What the provider starts a new chat with, kept in its own settings.
pub trait Defaults: Send + Sync {
    /// The defaults saved in an account's folder.
    fn read(&self, account: &Path) -> Result<ProviderDefaults, String>;
    /// Save one default. `None` removes it, so the provider's own applies.
    /// `models` are the rows of the account's model list.
    fn write(&self, account: &Path, kind: &str, value: Option<&str>, models: &[Value]) -> Result<(), String>;
    /// Why the provider would not keep this value as a default, if it wouldn't.
    fn refuses(&self, kind: &str, value: &str) -> Option<&'static str>;
    /// Whether the provider's settings could hold this permission mode only for
    /// every chat of the account at once. As a default it is then kept by
    /// Atelier, which gives it to the new chats.
    fn mode_is_for_every_chat(&self, mode: &str) -> bool;
    /// What to tell a chat in this permission mode when the account's settings
    /// have the agent ask less than the mode says. None when they don't.
    fn asks_less(&self, account: &Path, mode: &str) -> Option<&'static str>;
    /// Whether the default effort is saved as part of the default model, so
    /// only one of that model's efforts can be saved.
    fn effort_is_of_its_model(&self) -> bool;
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
    /// What is on the provider's settings page, as JSON: the settings, the control each one has,
    /// and the layers they are kept in, strongest first. The screen draws it
    /// (`provider-schema.ts` has its shape).
    fn pages(&self) -> &'static str;
    /// The files the settings are kept in, weakest first.
    fn files(&self, of: SettingsOf) -> Vec<SettingsFile>;
}

/// The files that instruct the provider's agents.
pub trait AgentFiles: Send + Sync {
    /// Where they are, category by category.
    fn places(&self) -> &'static [Place];
    /// The agents the user defined, for the menu of a chat in `project`.
    /// Empty when that menu does not list them.
    fn agents(&self, account: &Path, project: &Path) -> Vec<Value>;
}

/// What the user can do with a chat. Three of these can be Atelier's own
/// requests to its agent, `_atelier/session/stop-main`, `subagent-control` and
/// `context-breakdown`: yes to the first, and `Asked` for the others, means
/// that the agent answers it.
pub struct Controls {
    /// Say something to the agent while it works. Without it, the message
    /// waits for the end of the turn.
    pub steer: Support<Steer>,
    /// Stop what the agent itself runs and keep its subagents. Without it, a
    /// message that cannot wait ends the whole turn.
    pub stop_main: Support<()>,
    /// End everything the agent does at once and keep its process. Without it,
    /// the turn is cancelled, and each subagent by itself.
    pub stop_all: Support<()>,
    pub stop_subagent: Support<StopSubagent>,
    pub context_breakdown: Support<ContextBreakdown>,
    /// Answer a permission request for every later one like it.
    pub always_allow: Support<AlwaysAllow>,
    /// Answer a plan with the next message, for an agent that ends its turn
    /// with the plan and does not wait.
    pub plan_by_message: Support<PlanByMessage>,
}

/// Where what fills the context window is learned. Each gives what the screen
/// draws, or none when the provider does not say.
pub enum ContextBreakdown {
    /// The agent of a running chat is asked, and this reads its answer.
    Asked(fn(&Value) -> Option<Value>),
    /// The provider writes it down. This reads it by the account's folder and
    /// the conversation, also when the chat does not run.
    Recorded(fn(&Path, &str) -> Option<Value>),
}

pub struct PlanByMessage {
    /// The mode the agent plans in. An approved plan is carried out in another.
    pub mode: &'static str,
    /// What tells the agent that its plan is approved.
    pub approved: &'static str,
}

/// How a message reaches the turn that is running.
pub enum Steer {
    /// A request of the agent's own that takes `sessionId` and `prompt`.
    Method(&'static str),
    /// A second `session/prompt`. The agent leaves what it was doing for it:
    /// the first one is answered, and the turn goes on in the second.
    SecondPrompt,
}

/// How one subagent is stopped while the others work on.
pub enum StopSubagent {
    /// Atelier's own request. The agent says which controls it has.
    Asked,
    /// ACP's `session/cancel`, with the conversations that
    /// [`Reader::working`](super::reader::Reader::working) names.
    Cancel,
}

pub enum AlwaysAllow {
    /// One of the answers the agent offers, which it remembers itself.
    Offered,
    /// The agent only asks about the one call. Atelier offers the answer, gives
    /// it for the rest of the chat, and keeps it for later chats.
    Kept(&'static dyn KeptRules),
}

/// The provider's own list of calls its agent need not ask about. An agent may
/// read it only when it starts.
pub trait KeptRules: Send + Sync {
    /// The rule that allows the call of a permission request, or none for a
    /// call no rule can allow.
    fn rule(&self, call: &Value) -> Option<Rule>;
    /// Add what [`Rule::kept`] says to the settings in an account's folder.
    fn keep(&self, account: &Path, rule: &str) -> Result<(), String>;
}

pub struct Rule {
    /// What it allows, on the button. The request shows the call itself, so
    /// this never does: a whole command would fill the card.
    pub says: &'static str,
    /// How far it reaches, in the button's tooltip.
    pub covers: String,
    /// The rule as the provider's list has it. It covers all that the user
    /// agreed to: two calls with the same one are both allowed.
    pub kept: String,
}

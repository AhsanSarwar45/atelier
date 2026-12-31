//! The providers: what each one is, and what it can do.
//!
//! Shared code never asks which provider it has. It asks the provider's
//! [`CliAdapter`], and an adapter that cannot do something says why in a
//! sentence for the user. Everything that differs lives in the adapter's own
//! folder beside this file. A new provider is a new folder and a line in each
//! half of `adapters.rs`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use futures::future::BoxFuture;
use serde_json::Value;

pub mod about;
pub mod account;
// Read as part of this folder, so each `mod` line in it is a folder here.
#[path = "adapters.rs"]
pub mod adapters;
pub mod capabilities;
pub mod describe;
pub mod failure;
pub mod files;
pub mod guidance;
pub mod id;
pub mod launch;
pub mod lines;
pub mod maintenance;
pub mod managed;
pub mod mcp;
pub mod models;
pub mod one_shot;
pub mod patch;
pub mod plain;
pub mod plugins;
pub mod project_code;
pub mod publishers;
pub mod reader;
pub mod records;
pub mod releases;
pub mod site;
pub mod support;
pub mod terminal_chats;
pub mod tasks;
pub mod tools;
pub mod usage;

pub use about::About;
pub use account::{Account, Refusal, Run, Standing};
pub use adapters::ADAPTERS;
pub use failure::Failure;
pub use id::{ProviderId, UnknownProvider};
pub use site::Site;
pub use support::Support;

/// Everything shared code asks about one provider. Nothing here answers for an
/// adapter, so one that leaves a question out does not compile.
pub trait CliAdapter: Send + Sync {
    /// Arguments for a bounded review under a named personal agent.
    fn review_args(&self, _name: &str) -> Option<Vec<String>> { None }

    fn about(&self) -> &'static About;
    /// Whether a chat can start on this computer now.
    fn availability(&self) -> BoxFuture<'_, Availability>;
    fn modes(&self) -> &'static about::Modes;
    fn models(&self) -> &'static dyn models::Models;
    fn controls(&self) -> capabilities::Controls;
    fn guidance(&self) -> guidance::Guidance;
    /// The program Atelier ships that speaks ACP for it, or none when its own
    /// program does.
    fn bundled(&self) -> Option<&'static launch::Bundled>;
    /// The program Atelier downloads for it, or none when the user installs
    /// it or it comes with Atelier.
    fn managed(&self) -> Option<&'static managed::Managed>;
    /// How its agent is started for a chat.
    fn launch(&self, ask: &launch::Ask) -> Result<launch::Launch, String>;
    /// What reads the agent of one chat: everything it says beyond ACP.
    fn reader(&self) -> Box<dyn reader::Reader>;
    /// What only asking can tell when a prompt has been answered, such as a
    /// program that stopped under it. `told` is the failure its [`Reader`]
    /// read in the answer, to give back or to say more about.
    ///
    /// [`Reader`]: reader::Reader
    fn after_turn<'a>(&'a self, account: &'a Account, model: Option<&'a str>, told: Option<Failure>) -> BoxFuture<'a, Option<Failure>>;
    /// Bring an item of a chat an older build stored to what it writes now:
    /// the names of its calls, and the family and words of its lines.
    fn stored(&self, item: &mut Value);

    fn releases(&self) -> Support<dyn capabilities::Releases>;
    fn accounts(&self) -> Support<dyn capabilities::Accounts>;
    fn apis(&self) -> Support<dyn capabilities::Apis>;
    fn usage(&self) -> Support<dyn capabilities::Usage>;
    fn defaults(&self) -> Support<dyn capabilities::Defaults>;
    fn settings(&self) -> Support<dyn capabilities::Settings>;
    /// How its agent is told of the MCP servers Atelier serves.
    fn connectors(&self) -> mcp::Served;
    fn mcp(&self) -> Support<dyn mcp::Mcp>;
    fn plugins(&self) -> Support<dyn plugins::Plugins>;
    fn agent_files(&self) -> Support<dyn capabilities::AgentFiles>;
    /// The commands of a repository its agent runs unasked, for which Atelier
    /// asks first. An adapter that says no gives the reason nothing is asked.
    fn project_code(&self) -> Support<dyn project_code::ProjectCode>;
    /// The records it keeps of its chats, which Atelier can import.
    fn records(&self) -> Support<dyn capabilities::Records>;
    /// Its chats that another program has open, such as a terminal.
    fn terminal_chats(&self) -> Support<dyn capabilities::TerminalChats>;
    /// The work its own files need that no chat asks for.
    fn maintenance(&self) -> Support<dyn maintenance::Maintenance>;
    /// Answering one prompt with no chat (`crate::ai_run`).
    fn one_shot(&self) -> Support<dyn one_shot::OneShot>;
}

/// What a provider needs on this computer to run a chat, and what is missing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Availability {
    pub available: bool,
    /// The user's own program, where the provider has one.
    pub path: Option<PathBuf>,
    /// The program Atelier ships that speaks ACP for it, where it needs one.
    pub adapter: Option<PathBuf>,
    /// Why a chat cannot start.
    pub reason: Option<String>,
    /// The models it serves, where that is known without a chat.
    pub models: Vec<Value>,
}

/// The providers of this process.
static REGISTERED: OnceLock<Vec<&'static dyn CliAdapter>> = OnceLock::new();

pub fn all() -> &'static [&'static dyn CliAdapter] {
    REGISTERED.get_or_init(|| ADAPTERS.to_vec())
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("The providers were already read and cannot change now.")]
pub struct AlreadyInstalled;

/// Use these providers instead of [`ADAPTERS`]. Only a test does this, before
/// anything has asked for [`all`].
pub fn install(adapters: Vec<&'static dyn CliAdapter>) -> Result<(), AlreadyInstalled> {
    REGISTERED.set(adapters).map_err(|_| AlreadyInstalled)
}

pub fn find(id: &ProviderId) -> Result<&'static dyn CliAdapter, UnknownProvider> {
    let named = id.to_string();
    all().iter().copied().find(|cli| cli.about().id == named).ok_or_else(|| UnknownProvider(id.clone()))
}

/// The provider a person means by this word: its id, its name, the name of its
/// program or another word it goes by, in any case.
pub fn called(word: &str) -> Option<&'static dyn CliAdapter> {
    all().iter().copied().find(|cli| {
        let about = cli.about();
        [about.id, about.name, about.cli_name].iter().chain(about.aliases).any(|name| name.eq_ignore_ascii_case(word))
    })
}

/// The adapter with this id, for a test about one provider.
#[cfg(test)]
pub(crate) fn adapter(id: &str) -> &'static dyn CliAdapter {
    find(&ProviderId::stored(id)).unwrap()
}

/// The name of the provider a stored row was written for: the row's own word
/// when that provider is no longer here.
pub fn name_of(stored: &str) -> &str {
    find(&ProviderId::stored(stored)).map_or(stored, |cli| cli.about().name)
}

/// These names as a choice in a sentence: "A, B or C".
pub fn any_of(names: &[&str]) -> String {
    match names {
        [first @ .., before, last] => [first, &[&format!("{before} or {last}")]].concat().join(", "),
        _ => names.concat(),
    }
}

/// What reads this provider's agent. An agent no adapter is here for is read
/// as plain ACP.
pub fn reader_of(provider: &str) -> Box<dyn reader::Reader> {
    find(&ProviderId::stored(provider)).map_or_else(|_| Box::new(reader::Plain) as Box<dyn reader::Reader>, |cli| cli.reader())
}

/// An item of a stored chat as the screens take it. The row itself is kept as
/// it was written.
pub fn stored(provider: &str, item: &mut Value) {
    if let Ok(cli) = find(&ProviderId::stored(provider)) {
        cli.stored(item);
    }
    lines::settle(item);
}

/// The file a command of this provider goes on writing to after `answer`.
pub fn background_output(provider: &str, answer: &str) -> Option<std::path::PathBuf> {
    match find(&ProviderId::stored(provider)).ok()?.records() {
        Support::Yes(records) => records.background_output(answer),
        _ => None,
    }
}

/// The first provider a chat can start on, for a choice nobody made.
pub async fn first_available() -> Option<&'static dyn CliAdapter> {
    for cli in all() {
        if cli.availability().await.available {
            return Some(*cli);
        }
    }
    None
}

/// The folder of every provider's own account, by provider id. A provider with
/// no accounts has none.
pub type SystemFolders = BTreeMap<&'static str, PathBuf>;

pub fn system_folders(home: &Path) -> SystemFolders {
    all()
        .iter()
        .filter_map(|cli| Some((cli.about().id, cli.accounts().yes()?.system_folder(home))))
        .collect()
}

/// The provider's program, or none. One that Atelier downloads is none until
/// it was needed for the first time ([`fetch`]). A file named in the environment is the
/// only one looked at: starting or updating some other copy because that one
/// is missing would use a program the user did not point the app at.
pub fn installed_at(cli: &dyn CliAdapter) -> Option<PathBuf> {
    if let Some(managed) = cli.managed() {
        return managed.installed();
    }
    let program = cli.about().program.as_ref()?;
    if let Some(named) = std::env::var_os(program.variable).filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(named)).filter(|path| crate::routes::runnable(path));
    }
    crate::routes::find_tool(program.name, &[]).filter(|path| crate::routes::runnable(path))
}

/// [`installed_at`], or a sentence that says the program is missing.
pub fn program(cli: &dyn CliAdapter) -> Result<PathBuf, String> {
    installed_at(cli).ok_or_else(|| format!("{} is not installed.", cli.about().cli_name))
}

/// Whether [`fetch`] and then a start can work, or a sentence that says why not.
pub fn can_run(cli: &dyn CliAdapter) -> Result<(), String> {
    match cli.managed() {
        Some(managed) => managed.for_this_platform(),
        None => program(cli).map(|_| ()),
    }
}

/// What Atelier has to download before the provider's program can run.
pub fn to_fetch(cli: &dyn CliAdapter) -> Option<&'static managed::Managed> {
    cli.managed().filter(|managed| managed.installed().is_none())
}

/// Why the provider cannot be asked anything yet: a question is no reason for
/// a download.
pub fn not_downloaded(cli: &dyn CliAdapter) -> Option<String> {
    to_fetch(cli).map(|managed| format!("{} is not downloaded yet. The first chat or sign-in downloads it.", managed.name))
}

/// Before the provider's program runs: download it, where Atelier does that
/// and it is not here yet.
pub async fn fetch(cli: &dyn CliAdapter) -> Result<(), String> {
    match to_fetch(cli) {
        Some(managed) => managed.fetch().await,
        None => Ok(()),
    }
}

/// Bring the programs Atelier downloaded to the versions it names now.
pub async fn keep_current() {
    for managed in all().iter().filter_map(|cli| cli.managed()) {
        managed.keep_current().await;
    }
}

/// Forget where the provider's program was found, because it may have moved.
pub fn look_again(cli: &dyn CliAdapter) {
    if let Some(program) = &cli.about().program {
        crate::routes::forget_tool(program.name);
    }
}

#[cfg(test)]
mod tests {
    use super::any_of;

    #[test]
    fn names_are_offered_as_a_choice() {
        assert_eq!(any_of(&[]), "");
        assert_eq!(any_of(&["A"]), "A");
        assert_eq!(any_of(&["A", "B"]), "A or B");
        assert_eq!(any_of(&["A", "B", "C"]), "A, B or C");
    }
}

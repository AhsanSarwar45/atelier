//! The account a provider's program runs as, and the one place its commands
//! are built. A [`Run`] becomes a command only once it is on an account, so
//! nothing starts as somebody else by leaving the account out.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use portable_pty::CommandBuilder;
use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

use super::capabilities::Accounts;
use super::CliAdapter;
use crate::launch::Purpose;

/// Whose account a program uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Account {
    /// The one the program uses in a terminal. It is told nothing.
    System,
    Added(Added),
}

impl Account {
    /// Its id among the accounts of its provider.
    pub fn id(&self) -> &str {
        match self {
            Self::System => crate::workbench::profiles::SYSTEM,
            Self::Added(added) => &added.id,
        }
    }

    /// The folder it is kept in.
    pub fn kept_in(&self, accounts: &dyn Accounts) -> PathBuf {
        match self {
            Self::System => accounts.system_folder(&directories::BaseDirs::new().map(|base| base.home_dir().to_path_buf()).unwrap_or_default()),
            Self::Added(added) => added.folder.clone(),
        }
    }
}

/// An account added in Atelier, with a folder of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub id: String,
    pub name: String,
    pub folder: PathBuf,
    /// Who signed in to it here, for a provider that is asked before every
    /// start.
    pub person: Option<String>,
}

/// Whether an account is signed in, in the provider's own words.
#[derive(Clone, Debug, PartialEq)]
pub enum Standing {
    /// Each part is `None` where the provider does not say it.
    SignedIn {
        who: Option<String>,
        plan: Option<String>,
        /// What was signed in with, where no person is named.
        how: Option<String>,
    },
    SignedOut,
    /// It could not be asked, or its answer could not be read.
    Unknown(String),
}

impl Standing {
    pub fn signed_in(&self) -> bool {
        matches!(self, Self::SignedIn { .. })
    }

    pub fn who(&self) -> Option<&str> {
        match self {
            Self::SignedIn { who, .. } => who.as_deref(),
            _ => None,
        }
    }
}

impl Serialize for Standing {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (who, plan, how) = match self {
            Self::SignedIn { who, plan, how } => (who.as_ref(), plan.as_ref(), how.as_ref()),
            _ => (None, None, None),
        };
        let unknown = match self {
            Self::Unknown(why) => Some(why),
            _ => None,
        };
        let mut row = serializer.serialize_struct("Standing", 5)?;
        row.serialize_field("signedIn", &self.signed_in())?;
        row.serialize_field("account", &who)?;
        row.serialize_field("plan", &plan)?;
        row.serialize_field("how", &how)?;
        row.serialize_field("unknown", &unknown)?;
        row.end()
    }
}

/// Why a program was not started.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct Refusal {
    pub message: String,
    /// Signing in to the account is what helps.
    pub sign_in: bool,
}

impl Refusal {
    /// The account has to be signed in to first.
    pub fn signed_out(cli: &dyn CliAdapter, account: &Account) -> Self {
        let name = cli.about().name;
        let message = match account {
            Account::Added(added) => format!("The {name} account \"{}\" is signed out. Sign in to it again.", added.name),
            Account::System => format!("{name} is signed out. Sign in to it again."),
        };
        Self { message, sign_in: true }
    }
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self { message, sign_in: false }
    }
}

impl From<super::UnknownProvider> for Refusal {
    fn from(unknown: super::UnknownProvider) -> Self {
        unknown.to_string().into()
    }
}

impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        refusal.message
    }
}

/// A provider's program about to start.
pub struct Run {
    cli: &'static dyn CliAdapter,
    program: PathBuf,
    pub args: Vec<OsString>,
    /// `None` removes a variable the server itself has.
    pub env: Vec<(OsString, Option<OsString>)>,
    /// Where it starts, for a program that must not start just anywhere.
    pub folder: Option<PathBuf>,
}

impl Run {
    /// The user's own program.
    pub fn new(cli: &'static dyn CliAdapter) -> Result<Self, String> {
        Self::own(cli, super::program(cli)?)
    }

    /// The provider's own program, which is this file.
    pub fn own(cli: &'static dyn CliAdapter, program: impl Into<PathBuf>) -> Result<Self, String> {
        let mut run = Self::of(cli, program);
        if let Some(managed) = cli.managed() {
            managed.prepare(&mut run)?;
        }
        Ok(run)
    }

    /// Another program that runs as the provider's account.
    pub fn of(cli: &'static dyn CliAdapter, program: impl Into<PathBuf>) -> Self {
        Self { cli, program: program.into(), args: Vec::new(), env: Vec::new(), folder: None }
    }

    pub fn arg(&mut self, arg: impl AsRef<OsStr>) -> &mut Self {
        self.args.push(arg.as_ref().to_owned());
        self
    }

    pub fn args(&mut self, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> &mut Self {
        self.args.extend(args.into_iter().map(|arg| arg.as_ref().to_owned()));
        self
    }

    pub fn env(&mut self, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> &mut Self {
        self.env.push((name.as_ref().to_owned(), Some(value.as_ref().to_owned())));
        self
    }

    pub fn env_remove(&mut self, name: impl AsRef<OsStr>) -> &mut Self {
        self.env.push((name.as_ref().to_owned(), None));
        self
    }

    /// Run as this account. An added one whose provider asks for it is started
    /// only while the person who signed in to it here is still signed in.
    pub async fn on(self, account: &Account) -> Result<Ready, Refusal> {
        if let Account::Added(added) = account {
            still_theirs(self.cli, added, account).await?;
        }
        Ok(self.unconfirmed(account)?)
    }

    /// [`Run::on`] for code that waits in place.
    pub fn on_in_place(self, account: &Account) -> Result<Ready, Refusal> {
        std::thread::scope(|scope| {
            let asking = scope.spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
                runtime.map_err(|error| Refusal::from(error.to_string()))?.block_on(self.on(account))
            });
            asking.join().unwrap_or_else(|_| Err("The account could not be checked.".to_string().into()))
        })
    }

    /// Run as this account without asking who is signed in: for the sign-in,
    /// the sign-out and that question itself.
    pub fn unconfirmed(mut self, account: &Account) -> Result<Ready, String> {
        match account {
            Account::Added(added) => {
                let accounts = self.cli.accounts().or_refuse()?;
                let name = self.cli.about().name;
                std::fs::read_dir(&added.folder)
                    .and_then(|_| accounts.point(&added.folder, &mut self))
                    .map_err(|error| format!("The folder of the {name} account \"{}\" could not be used: {error}", added.name))?;
            }
            Account::System => {
                if let Some(accounts) = self.cli.accounts().yes() {
                    accounts.point_at_system(&mut self);
                }
            }
        }
        let always = self.cli.about().program.as_ref().map_or(&[][..], |program| program.env);
        Ok(Ready { program: self.program, args: self.args, env: self.env, folder: self.folder, always })
    }
}

async fn still_theirs(cli: &'static dyn CliAdapter, added: &Added, account: &Account) -> Result<(), Refusal> {
    if !cli.accounts().or_refuse()?.confirm_every_start() {
        return Ok(());
    }
    let standing = crate::workbench::signin::standing(cli, account).await;
    let (name, title) = (cli.about().name, &added.name);
    let message = match standing {
        Standing::SignedIn { who: Some(who), .. } if Some(&who) == added.person.as_ref() => return Ok(()),
        Standing::SignedIn { .. } => format!("The {name} account \"{title}\" is signed in as someone else. Sign in to it again."),
        Standing::SignedOut => return Err(Refusal::signed_out(cli, account)),
        Standing::Unknown(why) => {
            format!("It is not known who the {name} account \"{title}\" is signed in as, so it was not used. {why} Sign in to it again.")
        }
    };
    Err(Refusal { message, sign_in: true })
}

/// A provider's program on an account, ready to start.
#[derive(Clone, Debug)]
pub struct Ready {
    program: PathBuf,
    args: Vec<OsString>,
    env: Vec<(OsString, Option<OsString>)>,
    folder: Option<PathBuf>,
    /// Set on every start but an update.
    always: &'static [(&'static str, &'static str)],
}

/// The command line, for a message.
impl std::fmt::Display for Ready {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.program.display())?;
        self.args.iter().try_for_each(|arg| write!(f, " {}", arg.to_string_lossy()))
    }
}

impl Ready {
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// Where it has to start, or none when any folder will do.
    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// To be awaited.
    pub fn command(&self, purpose: Purpose) -> tokio::process::Command {
        let mut command = crate::launch::command(purpose, &self.program);
        self.fill(command.as_std_mut(), purpose);
        command
    }

    /// For code that waits on it in place.
    pub fn blocking(&self, purpose: Purpose) -> std::process::Command {
        let mut command = crate::launch::blocking(purpose, &self.program);
        self.fill(&mut command, purpose);
        command
    }

    fn always(&self, purpose: Purpose) -> impl Iterator<Item = (&'static str, &'static str)> {
        self.always.iter().copied().filter(move |_| purpose != Purpose::Update)
    }

    fn fill(&self, command: &mut std::process::Command, purpose: Purpose) {
        command.args(&self.args).envs(self.always(purpose));
        for (name, value) in &self.env {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        if let Some(folder) = &self.folder {
            command.current_dir(folder);
        }
    }

    /// To run inside a terminal of its own.
    pub fn in_a_terminal(&self, purpose: Purpose) -> CommandBuilder {
        let mut command = crate::launch::in_a_terminal(purpose, &self.program);
        command.args(&self.args);
        for (name, value) in self.always(purpose) {
            command.env(name, value);
        }
        for (name, value) in &self.env {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        if let Some(folder) = &self.folder {
            command.cwd(folder);
        }
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_added_account_changes_where_the_program_looks() {
        let folder = tempfile::tempdir().unwrap();
        let added = Account::Added(Added { id: "work".into(), name: "Work".into(), folder: folder.path().into(), person: None });
        for cli in crate::provider_cli::all().iter().filter(|cli| cli.accounts().yes().is_some()) {
            let told = |account: &Account| {
                let ready = Run::of(*cli, "true").unconfirmed(account).unwrap();
                ready.env.into_iter().filter_map(|(_, value)| value).chain(ready.args).collect::<Vec<_>>()
            };
            let name = cli.about().name;
            assert_eq!(told(&Account::System), Vec::<OsString>::new(), "{name} was told where the user's own account is, which it knows better");
            let named = told(&added);
            assert!(named.iter().any(|word| word.to_string_lossy().contains(&*folder.path().to_string_lossy())), "{name}: {named:?}");
        }
    }
}

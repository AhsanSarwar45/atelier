//! Whether an agent may start in a repository. Some agents run a repository's
//! own hooks and servers without asking (`CliAdapter::project_code`), so
//! Atelier asks before it starts one there, once for each repository.
//!
//! An agent's process starts only with a [`Cleared`], which only this file
//! makes.

pub mod question;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use rusqlite::Transaction;
use serde_json::{json, Value};
use tokio::sync::watch;

use super::actor::ChatDb;
use crate::provider_cli::project_code::{CodeFile, ProjectCode};
use crate::provider_cli::{CliAdapter, Support};

/// The hook that Atelier writes into every project, with and without the end
/// that keeps a failure of it from the agent.
const OWN_HOOK: [&str; 2] = ["atelier hook doing", "atelier hook doing || true"];

/// The options of the question.
const TRUST: &str = "trust";
const WITHOUT: &str = "without";
const DECLINE: &str = "decline";

/// The most commands one question lists, and the most characters of each.
const SHOWN_COMMANDS: usize = 50;
const SHOWN_CHARACTERS: usize = 1000;

/// Told each time a repository is trusted, for the other chats that wait for it.
static TRUSTED: LazyLock<watch::Sender<()>> = LazyLock::new(|| watch::channel(()).0);

pub fn ensure_schema(transaction: &Transaction<'_>) -> rusqlite::Result<()> {
    // The commands the user has trusted each repository with, word for word.
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS repository_trust (
           root TEXT NOT NULL,
           command TEXT NOT NULL,
           trusted_at TEXT NOT NULL,
           PRIMARY KEY (root, command)
         ) WITHOUT ROWID;",
    )
}

/// Leave to start one agent process.
pub struct Cleared {
    cli: &'static dyn CliAdapter,
    folder: Option<PathBuf>,
    leave_out: &'static [&'static str],
    /// Kept for as long as the process may run.
    _empty: Option<tempfile::TempDir>,
}

impl Cleared {
    /// A provider that runs nothing of a repository unasked starts as it is.
    fn anywhere(cli: &'static dyn CliAdapter) -> Self {
        Self { cli, folder: None, leave_out: &[], _empty: None }
    }

    pub fn cli(&self) -> &'static dyn CliAdapter {
        self.cli
    }

    /// The only folder the process may start in, where that matters.
    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// The arguments that make the agent leave the repository's code out.
    pub fn leave_out(&self) -> &'static [&'static str] {
        self.leave_out
    }
}

pub enum TrustCheck {
    Cleared(Cleared),
    Ask(Question),
}

impl TrustCheck {
    /// For a start that has no chat to ask in.
    pub fn cleared(self) -> Result<Cleared, String> {
        match self {
            Self::Cleared(cleared) => Ok(cleared),
            Self::Ask(question) => Err(format!(
                "{} runs commands of this repository that you have not trusted yet. Send a message in the chat to be asked about them.",
                question.cli.about().cli_name
            )),
        }
    }
}

/// The commands of a repository that wait for the user's trust.
pub struct Question {
    cli: &'static dyn CliAdapter,
    folder: PathBuf,
    checkout: PathBuf,
    repository: String,
    files: Vec<CodeFile>,
    /// The user has trusted other commands of this repository.
    trusted_before: bool,
    trusted: watch::Receiver<()>,
}

/// Whether an agent of this provider may start in `folder`.
pub async fn look(database: &ChatDb, cli: &'static dyn CliAdapter, folder: &Path) -> Result<TrustCheck, String> {
    let Support::Yes(code) = cli.project_code() else {
        return Ok(TrustCheck::Cleared(Cleared::anywhere(cli)));
    };
    // Before the look, so that trust given during it is not missed.
    let trusted = TRUSTED.subscribe();
    let asked = folder.to_path_buf();
    let (folder, checkout, repository, mut files) = tokio::task::spawn_blocking(move || {
        let folder = asked.canonicalize().map_err(|_| format!("directory not found: {}", asked.display()))?;
        let checkout = checkout_of(&folder);
        let repository = repository_of(&folder, &checkout).display().to_string();
        let files = files_in(code, &folder, &checkout);
        Ok::<_, String>((folder, checkout, repository, files))
    })
    .await
    .map_err(|error| error.to_string())??;
    let mut trusted_before = false;
    if !files.is_empty() {
        let known = trusted_commands(database, repository.clone()).await?;
        trusted_before = !known.is_empty();
        files.retain_mut(|file| {
            file.commands.retain(|command| !known.contains(command));
            !file.commands.is_empty()
        });
    }
    if files.is_empty() {
        return Ok(TrustCheck::Cleared(Cleared { folder: Some(folder), ..Cleared::anywhere(cli) }));
    }
    Ok(TrustCheck::Ask(Question { cli, folder, checkout, repository, files, trusted_before, trusted }))
}

/// Leave to start an agent that needs no repository, in an empty folder.
pub fn outside_a_project(cli: &'static dyn CliAdapter) -> Result<Cleared, String> {
    if cli.project_code().yes().is_none() {
        return Ok(Cleared::anywhere(cli));
    }
    let empty = tempfile::Builder::new().prefix("atelier-no-project-").tempdir().map_err(|error| error.to_string())?;
    let folder = free_of_code(cli, empty.path())?;
    Ok(Cleared { folder: Some(folder), _empty: Some(empty), ..Cleared::anywhere(cli) })
}

/// `folder`, once it is sure that the agent would run nothing from it.
pub fn free_of_code(cli: &dyn CliAdapter, folder: &Path) -> Result<PathBuf, String> {
    let folder = folder.canonicalize().map_err(|error| error.to_string())?;
    if let Support::Yes(code) = cli.project_code() {
        if let Some(file) = files_in(code, &folder, &checkout_of(&folder)).first() {
            return Err(format!("{} would run commands from {}, so it was not started.", cli.about().cli_name, file.path.display()));
        }
    }
    Ok(folder)
}

/// The files with a command that is not Atelier's own.
fn files_in(code: &dyn ProjectCode, folder: &Path, checkout: &Path) -> Vec<CodeFile> {
    let mut files = code.in_folder(folder, checkout);
    files.retain_mut(|file| {
        file.commands.retain(|command| !OWN_HOOK.contains(&command.trim()));
        !file.commands.is_empty()
    });
    files
}

async fn trusted_commands(database: &ChatDb, repository: String) -> Result<HashSet<String>, String> {
    database
        .read_tasks(move |store| {
            store
                .connection()
                .prepare_cached("SELECT command FROM repository_trust WHERE root = ?1")?
                .query_map([repository], |row| row.get(0))?
                .collect()
        })
        .await
}

/// The folder at the top of the checkout that `folder` is in, or `folder`
/// where it is in none. A repository can hold a `.jj` folder of its own making
/// and cannot hold a `.git`, so git's word counts first.
fn checkout_of(folder: &Path) -> PathBuf {
    let marks: [fn(&Path) -> bool; 3] = [is_git, is_jj, |folder| folder.join(".git").exists()];
    marks.iter().find_map(|marks| folder.ancestors().find(|folder| marks(folder))).unwrap_or(folder).to_path_buf()
}

fn is_git(folder: &Path) -> bool {
    folder.join(".git/HEAD").is_file() || linked_to(folder).is_some()
}

fn is_jj(folder: &Path) -> bool {
    folder.join(".jj").is_dir()
}

/// The folder that git keeps for a checkout whose `.git` is a file.
fn linked_to(checkout: &Path) -> Option<PathBuf> {
    let link = std::fs::read_to_string(checkout.join(".git")).ok()?;
    checkout.join(link.strip_prefix("gitdir:")?.trim()).canonicalize().ok()
}

/// What the trust given in `folder` is kept for: the repository, which every
/// worktree of it shares. A `.git` that git does not know makes none.
fn repository_of(folder: &Path, checkout: &Path) -> PathBuf {
    let checkout = if is_git(checkout) || is_jj(checkout) { checkout } else { folder };
    main_checkout(checkout).unwrap_or_else(|| checkout.to_path_buf())
}

/// The main checkout of a worktree. Only a worktree that git's own folder for
/// it names back counts: any folder can hold a `.git` file that names a
/// trusted repository.
fn main_checkout(worktree: &Path) -> Option<PathBuf> {
    let own = linked_to(worktree)?;
    let line = |name: &str| std::fs::read_to_string(own.join(name)).ok();
    let common = own.join(line("commondir")?.trim()).canonicalize().ok()?;
    let named_back = own.join(line("gitdir")?.trim()).canonicalize().ok()?;
    if own.parent()? != common.join("worktrees") || named_back != worktree.join(".git") {
        return None;
    }
    match common.file_name()?.to_str() {
        Some(".git") => common.parent().map(Path::to_path_buf),
        _ => Some(common),
    }
}

impl Question {
    /// The question as an event of chat `session_id`.
    fn event(&self, session_id: &str, ask_id: &str) -> Value {
        let option = |id: &str, label: &str, kind: &str| json!({"id": id, "label": label, "kind": kind});
        let mut options = vec![option(TRUST, "Trust and start", "allow_always")];
        if self.without().is_some() {
            options.push(option(WITHOUT, "Start without them", "allow_once"));
        }
        options.push(option(DECLINE, "Don't start", "reject_once"));
        json!({
            "type": "ask.permission", "sessionId": session_id, "seq": 0, "at": super::provider::now(),
            "askId": ask_id, "toolName": "commands from this repository", "title": self.text(),
            "input": {"files": self.files.iter().map(|file| json!({"path": self.named(file), "commands": file.commands})).collect::<Vec<_>>()},
            "parentToolCallId": Value::Null, "options": options,
        })
    }

    /// The files, each with the commands that would run.
    fn text(&self) -> String {
        let name = self.cli.about().cli_name;
        let mut lines = vec![if self.trusted_before {
            format!("{name} runs these commands without asking. They are new since you trusted this repository.")
        } else {
            format!("{name} runs these commands without asking.")
        }];
        let all: usize = self.files.iter().map(|file| file.commands.len()).sum();
        let mut left = SHOWN_COMMANDS;
        for file in &self.files {
            if left == 0 {
                break;
            }
            lines.push(plain(&self.named(file)));
            lines.extend(file.commands.iter().take(left).map(|command| format!("- {}", shown(command))));
            left = left.saturating_sub(file.commands.len());
        }
        if all > SHOWN_COMMANDS {
            lines.push(format!("And {} more.", all - SHOWN_COMMANDS));
        }
        if let Support::No(reason) = self.leave_out() {
            lines.push(reason.to_string());
        }
        lines.join("\n")
    }

    fn named(&self, file: &CodeFile) -> String {
        file.path.strip_prefix(&self.checkout).unwrap_or(&file.path).display().to_string()
    }

    fn leave_out(&self) -> Support<[&'static str]> {
        self.cli.project_code().and(|code| code.leave_out())
    }

    /// Leave to start without the repository's code, for this start alone.
    fn without(&self) -> Option<Cleared> {
        let leave_out = self.leave_out().yes()?;
        Some(Cleared { folder: Some(self.folder.clone()), leave_out, ..Cleared::anywhere(self.cli) })
    }

    /// Trust the repository with the commands that were shown.
    async fn trust(&self, database: &ChatDb) -> Result<(), String> {
        let (repository, at) = (self.repository.clone(), super::provider::now());
        let commands: Vec<String> = self.files.iter().flat_map(|file| file.commands.iter().cloned()).collect();
        database
            .write_tasks(move |store| -> rusqlite::Result<()> {
                let transaction = store.connection().unchecked_transaction()?;
                for command in &commands {
                    transaction.execute(
                        "INSERT OR IGNORE INTO repository_trust (root, command, trusted_at) VALUES (?1, ?2, ?3)",
                        [&repository, command, &at],
                    )?;
                }
                transaction.commit()
            })
            .await?
            .map_err(|error| format!("The repository could not be trusted: {error}"))?;
        TRUSTED.send_replace(());
        Ok(())
    }
}

/// A command as the question shows it. Trust is given to the whole command.
fn shown(command: &str) -> String {
    let length = command.chars().count();
    if length <= SHOWN_CHARACTERS {
        return plain(command);
    }
    let start: String = command.chars().take(SHOWN_CHARACTERS).collect();
    format!("{}… ({length} characters)", plain(&start))
}

/// `text` with every character written out that would hide or reorder what is
/// around it.
fn plain(text: &str) -> String {
    let hides = |character: char| {
        character.is_control()
            || matches!(character, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
    };
    text.chars().fold(String::new(), |mut plain, character| {
        if hides(character) {
            plain.extend(character.escape_default());
        } else {
            plain.push(character);
        }
        plain
    })
}

#[cfg(test)]
mod tests;

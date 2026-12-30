//! A server of the `agy` command on this computer. It knows what neither the
//! other commands nor the agent tell: the saved resets, the credits, the
//! sign-in to an MCP server and the marketplaces a user added.
//!
//! Only one can run in a folder, and the user may run one. So Atelier starts
//! its own in a temporary folder with links to what the account's folder has,
//! and ends it after the question.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tempfile::TempDir;

use super::{failure, run, signin, Antigravity};
use crate::launch::{Group, Purpose};
use crate::provider_cli::account::{Account, Refusal};
use crate::provider_cli::failure::{flat, Kind};
use crate::provider_cli::usage::text;

const START: Duration = Duration::from_secs(20);
const ANSWER: Duration = Duration::from_secs(40);
const END: Duration = Duration::from_secs(5);
const LOOK_AGAIN: Duration = Duration::from_millis(20);

const DATA: &str = "antigravity-cli";
/// Its address and the word to say with each question.
const ABOUT: &str = "antigravity-cli/daemon/cli-server.json";
/// The switches of the plugins, and the marketplaces the user added.
pub const SWITCHES: &str = "config/config.json";
const SERVICE: &str = "exa.language_server_pb.LanguageServerService";

/// The tokens of the MCP servers. They are written in place, so a link takes
/// them to the account also when it has none yet.
pub const MCP_TOKENS: &str = "mcp_oauth_tokens.json";
const MCP_TOKENS_LOCK: &str = "mcp_oauth_tokens.json.write.lock";

/// What the server gets of the account's `config` folder.
pub enum Config {
    /// Only these MCP servers, as the file of them has them. It starts all it
    /// knows.
    Servers(Value),
    /// What it says of the marketplaces, to be read, and no MCP server.
    Marketplaces,
    /// All of it, to be changed.
    Whole,
}

pub struct Server {
    // Ended before its folder is deleted.
    process: Group,
    folder: TempDir,
    address: String,
    word: String,
    client: reqwest::Client,
}

/// Why a question has no answer.
#[derive(Debug, PartialEq, thiserror::Error)]
pub enum Unanswered {
    /// The server says why not, with this HTTP status.
    #[error("{why}")]
    Refused { status: u16, why: String },
    /// Whether it did what was asked is not known.
    #[error("{0}")]
    Lost(String),
}

impl From<Unanswered> for String {
    fn from(why: Unanswered) -> Self {
        why.to_string()
    }
}

impl Server {
    /// Start one on this account. The refusal asks for a sign-in when the
    /// account has none.
    pub async fn open(account: &Account, config: Config) -> Result<Self, Refusal> {
        let folder = tempfile::tempdir().map_err(|error| format!("A temporary folder could not be made: {error}"))?;
        let mut run = run(&["server", "run"])?;
        signin::use_folder(folder.path(), &mut run);
        let ready = run.on(account).await?;
        let said = folder.path().join("said.txt");
        let output = lay_out(folder.path(), &signin::folder_of(account), config)
            .and_then(|()| File::create(&said))
            .and_then(|file| Ok((file.try_clone()?, file)))
            .map_err(|error| format!("The account's folder could not be used: {error}"))?;

        let mut command = ready.command(Purpose::Tool);
        command.stdin(Stdio::null()).stdout(output.0).stderr(output.1).current_dir(crate::workbench::profiles::account_folder());
        #[cfg(unix)]
        command.process_group(0);
        let process = command.kill_on_drop(true).spawn().map_err(|error| format!("{} could not be started: {error}", ready.program().display()))?;
        let mut process = Group(process);

        let client = reqwest::Client::builder().no_proxy().build().map_err(|error| error.to_string())?;
        let begun = Instant::now();
        loop {
            if let Some((address, word)) = about(&folder.path().join(ABOUT)) {
                return Ok(Self { process, folder, address, word, client });
            }
            if !matches!(process.0.try_wait(), Ok(None)) {
                return Err(did_not_start(account, &fs::read_to_string(&said).unwrap_or_default()));
            }
            if begun.elapsed() > START {
                return Err("Antigravity CLI did not respond in time.".to_string().into());
            }
            tokio::time::sleep(LOOK_AGAIN).await;
        }
    }

    pub async fn ask(&self, method: &str, what: &Value) -> Result<Value, Unanswered> {
        let lost = |error: reqwest::Error| {
            tracing::debug!(%error, method, "Antigravity CLI's local server did not answer");
            Unanswered::Lost(if error.is_timeout() { "Antigravity CLI did not respond in time." } else { "Antigravity CLI stopped responding." }.into())
        };
        let question = self.client.post(format!("{}/{method}", self.address)).header("x-codeium-csrf-token", &self.word).json(what);
        let answer = question.timeout(ANSWER).send().await.map_err(lost)?;
        let status = answer.status();
        let said = answer.bytes().await.map_err(lost)?;
        let read = serde_json::from_slice::<Value>(&said).ok();
        if status.is_success() {
            return read.ok_or_else(|| Unanswered::Lost("Antigravity CLI's answer could not be read.".into()));
        }
        let why = read.and_then(|error| text(&error["message"])).map_or_else(|| format!("Antigravity CLI returned {status}."), |message| why(&message));
        Err(Unanswered::Refused { status: status.as_u16(), why })
    }

    /// End it and everything it started, and delete its folder.
    pub async fn close(self) {
        let Self { mut process, folder, .. } = self;
        #[cfg(unix)]
        if let Some(id) = process.0.id().and_then(|id| i32::try_from(id).ok()) {
            // SAFETY: `kill` takes two numbers and touches no memory. The
            // process is this one's child and was not waited for yet.
            unsafe { libc::kill(id, libc::SIGTERM) };
        }
        // Dropped, the process and its group are killed.
        let _ = tokio::time::timeout(END, process.0.wait()).await;
        drop(process);
        drop(folder);
    }
}

/// Make the folder the server runs in look like the account's.
fn lay_out(folder: &Path, account: &Path, config: Config) -> io::Result<()> {
    let (data, its_data) = (folder.join(DATA), account.join(DATA));
    fs::create_dir(&data)?;
    // A new account has none. What the server keeps is written through links
    // into it.
    fs::create_dir_all(&its_data)?;
    let entries = fs::read_dir(&its_data)?.map(|entry| entry.map(|entry| entry.file_name())).collect::<io::Result<Vec<_>>>()?;
    // Where the server says that it runs.
    let shared = entries.iter().filter(|name| *name != "daemon").map(|name| name.as_os_str());
    let absent = [MCP_TOKENS, MCP_TOKENS_LOCK].map(OsStr::new).into_iter().filter(|name| !entries.iter().any(|entry| entry == name));
    for name in shared.chain(absent) {
        link(&its_data.join(name), &data.join(name))?;
    }
    match config {
        Config::Servers(servers) => only_servers(folder, &servers),
        Config::Marketplaces => {
            only_servers(folder, &json!({"mcpServers": {}}))?;
            match fs::copy(account.join(SWITCHES), folder.join(SWITCHES)) {
                Err(why) if why.kind() != io::ErrorKind::NotFound => Err(why),
                _ => Ok(()),
            }
        }
        Config::Whole => {
            // It keeps copies of the marketplaces there.
            fs::create_dir_all(its_data.join("cache"))?;
            if !entries.iter().any(|name| name == "cache") {
                link(&its_data.join("cache"), &data.join("cache"))?;
            }
            // Its files are replaced when they change, so a link to one of
            // them would not lead to the account any more.
            fs::create_dir_all(account.join("config"))?;
            link(&account.join("config"), &folder.join("config"))
        }
    }
}

fn only_servers(folder: &Path, servers: &Value) -> io::Result<()> {
    fs::create_dir(folder.join("config"))?;
    fs::write(folder.join("config/mcp_config.json"), servers.to_string())
}

#[cfg(unix)]
fn link(to: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(to, at)
}

#[cfg(windows)]
fn link(to: &Path, at: &Path) -> io::Result<()> {
    if to.is_dir() { std::os::windows::fs::symlink_dir(to, at) } else { std::os::windows::fs::symlink_file(to, at) }
}

/// The address to ask at and the word to say, once both are written.
fn about(file: &Path) -> Option<(String, String)> {
    let about: Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    Some((format!("http://127.0.0.1:{}/{SERVICE}", about["port"].as_u64()?), text(&about["csrfToken"])?))
}

fn did_not_start(account: &Account, said: &str) -> Refusal {
    if failure::read(said).is_some_and(|failure| failure.kind == Kind::SignIn) {
        return Refusal::signed_out(&Antigravity, account);
    }
    format!("Antigravity CLI's local server did not start. {}", flat(said)).trim().to_string().into()
}

/// What an error says, without the name and the id it has for the program:
/// `not_found: marketplace "x" is not added (error ID: 5f2e…)`.
fn why(message: &str) -> String {
    let message = message.rsplit_once(" (error ID: ").map_or(message, |(message, _)| message);
    let named = message.split_once(": ").filter(|(name, _)| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_'));
    let message = named.map_or(message, |(_, message)| message).trim();
    let mut letters = message.chars();
    let sentence: String = letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default();
    if sentence.ends_with(['.', '!', '?']) { sentence } else { format!("{sentence}.") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn deleting_its_folder_leaves_everything_of_the_account() {
        let account = tempfile::tempdir().unwrap();
        for (file, said) in [("antigravity-cli/settings.json", "{}"), ("antigravity-cli/daemon/cli-server.json", "the user's"), ("antigravity-cli/brain/x/y", "a chat"), ("config/config.json", "{\"a\":1}")] {
            fs::create_dir_all(account.path().join(file).parent().unwrap()).unwrap();
            fs::write(account.path().join(file), said).unwrap();
        }
        for (config, has_the_switches) in [(Config::Whole, true), (Config::Marketplaces, true), (Config::Servers(json!({"mcpServers": {}})), false)] {
            let copied = matches!(config, Config::Marketplaces);
            let folder = tempfile::tempdir().unwrap();
            lay_out(folder.path(), account.path(), config).unwrap();
            assert!(!folder.path().join(ABOUT).exists(), "the server the user runs is not its own");
            assert_eq!(fs::read_to_string(folder.path().join("antigravity-cli/brain/x/y")).unwrap(), "a chat");
            assert_eq!(folder.path().join(SWITCHES).exists(), has_the_switches);
            if copied {
                fs::write(folder.path().join(SWITCHES), "changed in the copy").unwrap();
            }
            fs::write(folder.path().join(DATA).join(MCP_TOKENS), "kept").unwrap();
        }
        let read = |file: &str| fs::read_to_string(account.path().join(file)).unwrap();
        assert_eq!([read("antigravity-cli/brain/x/y"), read("config/config.json"), read(ABOUT), read("antigravity-cli/mcp_oauth_tokens.json")], ["a chat", "{\"a\":1}", "the user's", "kept"]);
    }

    #[test]
    fn an_error_is_told_without_its_name_and_id() {
        assert_eq!(why("not_found: marketplace \"x\" is not added (error ID: 5f2e)"), "Marketplace \"x\" is not added.");
        assert_eq!(why("Error 503, Message: Unavailable."), "Error 503, Message: Unavailable.");
        assert_eq!(why("public does not support OAuth sign-in: use a key"), "Public does not support OAuth sign-in: use a key.");
    }

    #[test]
    fn a_signed_out_account_is_told_apart_from_a_failure() {
        assert!(did_not_start(&Account::System, "Error: shared CLI server requires saved CLI credentials (not signed in; run `agy login` to sign in first).").sign_in);
        let failed = did_not_start(&Account::System, "Error: unknown command \"server\" for \"agy\"\n");
        assert_eq!((failed.sign_in, failed.message.contains("unknown command")), (false, true));
    }
}

//! The command-line tools the providers ship, and what the app does with
//! every one of them alike: read the installed version, find the latest
//! release, and run the tool's own update, as root when only root can change
//! the install.
//!
//! Nothing here names a provider. What differs between them, from how a
//! version is printed to where a default is saved, is a [`CliAdapter`], one
//! file for each provider beside this one. A new provider is a new adapter
//! and a line in [`ADAPTERS`].

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use tokio::sync::Notify;

use crate::root_grant::elevate;
use crate::workbench::provider_defaults::{OwnerSettings, ProviderDefaults};

pub(crate) mod adapters;
pub mod one_shot;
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
        first_version(printed)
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
    /// The permission mode in which a chat never asks. `None` when the
    /// provider has no such mode. A provider may accept it only when a chat
    /// starts, so a running chat is not switched to it.
    fn full_access_mode(&self) -> Option<&'static str> {
        None
    }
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

/// Versions already read, each with the build it was read from.
static VERSIONS: LazyLock<Mutex<HashMap<&'static str, (String, String)>>> = LazyLock::new(Default::default);
static RELEASES: LazyLock<Mutex<HashMap<&'static str, Release>>> = LazyLock::new(Default::default);
static RUNS: LazyLock<Mutex<HashMap<&'static str, Run>>> = LazyLock::new(Default::default);
/// Told each time an update run ends, so its result is acted on at once.
static FINISHED: Notify = Notify::const_new();

const VERSION_WAIT: Duration = Duration::from_secs(10);
const RELEASE_WAIT: Duration = Duration::from_secs(10);
const UPDATE_WAIT: Duration = Duration::from_secs(15 * 60);
/// How often a running update is looked at for the password window.
const WATCH_EVERY: Duration = Duration::from_millis(250);
/// How long a release that was found, or could not be, is not asked for again.
const RELEASE_KEPT: Duration = Duration::from_secs(60 * 60);
const FAILURE_KEPT: Duration = Duration::from_secs(5 * 60);

#[derive(Clone)]
struct Release {
    channel: String,
    latest: Result<String, String>,
    at: Instant,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Idle,
    Running,
    Done,
    Failed,
}

/// The last update of one CLI since the app started.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub phase: Phase,
    /// The CLI is installed where only root can write, and the system's
    /// password window is open.
    pub waiting_for_password: bool,
    /// The version installed when the run ended.
    pub version: Option<String>,
    pub failed: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Standing {
    pub provider: &'static str,
    pub name: &'static str,
    pub tool: &'static str,
    pub found: bool,
    pub installed: Option<String>,
    pub latest: Option<String>,
    pub update_available: bool,
    /// Filled in by the route, which has the settings.
    pub skipped_version: Option<String>,
    /// Why the latest release is not known.
    pub error: Option<String>,
    pub run: Run,
}

/// Where a CLI stands: what is installed, what is released, and its last run.
pub async fn standing(cli: &'static dyn CliAdapter, refresh: bool) -> Standing {
    let path = installed_at(cli);
    let run = run_of(cli);
    let (installed, release) = match &path {
        // A CLI that is not here has nothing to update to.
        None => (None, None),
        Some(path) => {
            let (installed, release) = tokio::join!(installed_version(cli, path, refresh), latest(cli, refresh));
            (installed, Some(release))
        }
    };
    let (latest, error) = match release {
        Some(Ok(latest)) => (Some(latest), None),
        Some(Err(error)) => (None, Some(error)),
        None => (None, None),
    };
    let update_available = matches!((&latest, &installed), (Some(latest), Some(installed)) if is_newer(latest, installed));
    Standing {
        provider: cli.provider(),
        name: cli.name(),
        tool: cli.tool(),
        found: path.is_some(),
        installed,
        latest,
        update_available,
        skipped_version: None,
        error,
        run,
    }
}

fn run_of(cli: &dyn CliAdapter) -> Run {
    RUNS.lock().map(|runs| runs.get(cli.provider()).cloned().unwrap_or_default()).unwrap_or_default()
}

pub fn is_updating(provider: &str) -> bool {
    RUNS.lock().is_ok_and(|runs| runs.get(provider).is_some_and(|run| run.phase == Phase::Running))
}

/// Resolves when an update run ends.
pub async fn an_update_finished() {
    FINISHED.notified().await;
}

/// The version `path` prints. Starting a CLI is slow, so an answer is kept
/// until its build changes. While an update runs the program may be half
/// replaced, so the last answer stands.
async fn installed_version(cli: &'static dyn CliAdapter, path: &Path, refresh: bool) -> Option<String> {
    let build = crate::workbench::provider_build::of(path).unwrap_or_default();
    let kept = VERSIONS.lock().ok().and_then(|kept| kept.get(cli.provider()).cloned());
    if let Some((from, version)) = kept {
        if is_updating(cli.provider()) || (!refresh && from == build) {
            return Some(version);
        }
    }
    let version = read_version(cli, path).await?;
    if let Ok(mut kept) = VERSIONS.lock() {
        kept.insert(cli.provider(), (build, version.clone()));
    }
    Some(version)
}

async fn read_version(cli: &dyn CliAdapter, path: &Path) -> Option<String> {
    let asked = crate::launch::command(crate::launch::Purpose::Probe, path)
        .arg("--version")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let said = tokio::time::timeout(VERSION_WAIT, asked).await.ok()?.ok()?;
    cli.version(&String::from_utf8_lossy(&said.stdout))
        .or_else(|| cli.version(&String::from_utf8_lossy(&said.stderr)))
}

async fn latest(cli: &'static dyn CliAdapter, refresh: bool) -> Result<String, String> {
    let channel = cli.channel();
    let kept = RELEASES.lock().ok().and_then(|kept| kept.get(cli.provider()).cloned());
    if let Some(kept) = kept.filter(|kept| !refresh && kept.channel == channel) {
        let fresh = if kept.latest.is_ok() { RELEASE_KEPT } else { FAILURE_KEPT };
        if kept.at.elapsed() < fresh {
            return kept.latest;
        }
    }
    let latest = published(cli.package(), &channel).await;
    if let Err(error) = &latest {
        tracing::info!(provider = cli.provider(), %error, "could not check for a newer CLI");
    }
    if let Ok(mut kept) = RELEASES.lock() {
        kept.insert(cli.provider(), Release { channel, latest: latest.clone(), at: Instant::now() });
    }
    latest
}

/// The version an npm distribution tag points at.
async fn published(package: &str, channel: &str) -> Result<String, String> {
    let registry = std::env::var("ATELIER_NPM_REGISTRY").unwrap_or_else(|_| "https://registry.npmjs.org".into());
    let url = format!("{}/-/package/{package}/dist-tags", registry.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .user_agent(crate::identity::NAME)
        .timeout(RELEASE_WAIT)
        .build()
        .map_err(|error| error.to_string())?;
    let response = client.get(url).send().await.map_err(|error| {
        if error.is_timeout() { "The npm registry didn't respond in time.".to_string() } else { "Can't reach the npm registry.".to_string() }
    })?;
    if !response.status().is_success() {
        return Err(format!("The npm registry returned {}.", response.status()));
    }
    let tags: Value = response.json().await.map_err(|_| "The npm registry returned an unreadable response.".to_string())?;
    tags[channel]
        .as_str()
        .filter(|version| is_version(version))
        .map(str::to_string)
        .ok_or_else(|| format!("The npm registry lists no {channel} release."))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    NotInstalled,
    AlreadyRunning,
}

/// Start the CLI's own update in the background. The result is read from
/// [`standing`].
pub fn start_update(cli: &'static dyn CliAdapter) -> Result<(), Refused> {
    let path = installed_at(cli).ok_or(Refused::NotInstalled)?;
    {
        let mut runs = RUNS.lock().map_err(|_| Refused::AlreadyRunning)?;
        let run = runs.entry(cli.provider()).or_default();
        if run.phase == Phase::Running {
            return Err(Refused::AlreadyRunning);
        }
        *run = Run { phase: Phase::Running, ..Run::default() };
    }
    tokio::spawn(async move {
        let result = update(cli, &path).await;
        match &result {
            Ok(version) => tracing::info!(provider = cli.provider(), %version, "updated the CLI"),
            Err(error) => tracing::warn!(provider = cli.provider(), %error, "could not update the CLI"),
        }
        // An update may have moved the program, not only replaced it.
        crate::routes::forget_tool(cli.tool());
        let version = match installed_at(cli) {
            Some(path) => read_version(cli, &path).await.map(|version| (path, version)),
            None => None,
        };
        if let Ok(mut kept) = VERSIONS.lock() {
            match &version {
                Some((path, version)) => {
                    let build = crate::workbench::provider_build::of(path).unwrap_or_default();
                    kept.insert(cli.provider(), (build, version.clone()));
                }
                None => { kept.remove(cli.provider()); }
            }
        }
        if let Ok(mut runs) = RUNS.lock() {
            runs.insert(cli.provider(), Run {
                phase: if result.is_ok() { Phase::Done } else { Phase::Failed },
                waiting_for_password: false,
                version: version.map(|(_, version)| version),
                failed: result.err(),
            });
        }
        FINISHED.notify_waiters();
    });
    Ok(())
}

/// Run the update, and return the version it installed.
async fn update(cli: &'static dyn CliAdapter, path: &Path) -> Result<String, String> {
    let before = read_version(cli, path).await;
    let mut command = crate::launch::command(crate::launch::Purpose::Update, path);
    command.args(cli.update_arguments()).env("NO_COLOR", "1").current_dir(crate::workbench::profiles::account_folder());
    let started = spawned(command).map_err(|error| format!("{} couldn't be started: {error}", path.display()))?;
    let mut ended = finished(started, |_| {}).await?;
    if !ended.status.success() && was_not_permitted(&ended) {
        if let Some(as_root) = update_as_root(cli, path).await? {
            ended = as_root;
        }
    }
    let (said, errors) = (String::from_utf8_lossy(&ended.stdout), String::from_utf8_lossy(&ended.stderr));
    if !ended.status.success() {
        return Err(reason(&errors, &said).unwrap_or_else(|| format!("The update ended with {}.", ended.status)));
    }
    crate::routes::forget_tool(cli.tool());
    let after = match installed_at(cli) {
        Some(path) => read_version(cli, &path).await,
        None => None,
    };
    let Some(after) = after else {
        return Err(format!("{} isn't responding after the update.", cli.name()));
    };
    // The CLI can end well having changed nothing: an install it leaves to a
    // package manager only prints the command to run.
    if before.as_deref() == Some(after.as_str()) {
        let newest = latest(cli, false).await;
        if newest.map_or(true, |newest| is_newer(&newest, &after)) {
            let hint = last_line(&said).or_else(|| last_line(&errors)).map(|line| format!(" {line}")).unwrap_or_default();
            return Err(format!("{} is still version {after}.{hint}", cli.name()));
        }
    }
    Ok(after)
}

fn spawned(mut command: tokio::process::Command) -> std::io::Result<tokio::process::Child> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn()
}

/// Wait for an update to end, giving its process id to `watch` meanwhile.
async fn finished(update: tokio::process::Child, watch: impl Fn(u32)) -> Result<std::process::Output, String> {
    let id = update.id();
    let watching = async {
        loop {
            id.iter().copied().for_each(&watch);
            tokio::time::sleep(WATCH_EVERY).await;
        }
    };
    tokio::select! {
        ended = update.wait_with_output() => ended.map_err(|error| error.to_string()),
        () = watching => unreachable!("the loop has no end"),
        () = tokio::time::sleep(UPDATE_WAIT) => Err(format!("The update didn't finish within {} minutes.", UPDATE_WAIT.as_secs() / 60)),
    }
}

/// Whether an update ended because this user may not change the install.
fn was_not_permitted(ended: &std::process::Output) -> bool {
    [&ended.stderr, &ended.stdout].iter().any(|text| {
        let text = String::from_utf8_lossy(text).to_lowercase();
        ["eacces", "eperm", "permission", "not permitted", "sudo", "as root"].iter().any(|word| text.contains(word))
    })
}

/// Run the update again as root, once the user enters their password in the
/// system's window. `None` when the install is not root's own, or this
/// computer has no such window: then the CLI's own error stands.
async fn update_as_root(cli: &'static dyn CliAdapter, path: &Path) -> Result<Option<std::process::Output>, String> {
    let Some(program) = elevate::root_only(path) else { return Ok(None) };
    // Root starts with a bare PATH, and the CLI may need a program installed
    // next to it, such as the package manager that updates it.
    let beside = [path.parent(), program.parent()].into_iter().flatten().filter_map(elevate::root_only_folder);
    let system = ["/usr/local/sbin", "/usr/local/bin", "/usr/sbin", "/usr/bin", "/sbin", "/bin"].map(PathBuf::from);
    let mut search = OsString::from("PATH=");
    search.push(std::env::join_paths(beside.chain(system)).map_err(|error| error.to_string())?);
    let mut arguments: Vec<OsString> = vec!["/usr/bin/env".into(), "NO_COLOR=1".into(), search, program.into()];
    arguments.extend(cli.update_arguments().iter().map(OsString::from));

    let window = match spawned(elevate::command(arguments).into()) {
        Ok(window) => window,
        Err(error) => {
            tracing::info!(provider = cli.provider(), %error, "no password window to update the CLI with");
            return Ok(None);
        }
    };
    let waiting = |yes: bool| {
        if let Ok(mut runs) = RUNS.lock() {
            runs.entry(cli.provider()).or_default().waiting_for_password = yes;
        }
    };
    let ended = finished(window, |id| waiting(elevate::is_waiting(id))).await?;
    match elevate::refusal(ended.status.code()) {
        Some(refused) => Err(refused.into()),
        None => Ok(Some(ended)),
    }
}

/// The line that says what went wrong: the first that reads as an error, or
/// the last one printed.
fn reason(errors: &str, said: &str) -> Option<String> {
    let telling = |text: &str| {
        let lines = || text.lines().map(clean);
        lines().find(|line| line.to_lowercase().contains("error:")).or_else(|| lines().find(|line| {
            let lower = line.to_lowercase();
            ["eacces", "eperm", "enospc", "denied", "failed", "cannot", "unable"].iter().any(|word| lower.contains(word))
        }))
    };
    telling(errors).or_else(|| telling(said)).or_else(|| last_line(errors)).or_else(|| last_line(said))
}

fn last_line(text: &str) -> Option<String> {
    text.lines().rev().map(clean).find(|line| !line.is_empty())
}

/// A printed line without terminal colours, short enough for a row.
fn clean(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else if !c.is_control() {
            out.push(c);
        }
    }
    let out = out.trim();
    if out.chars().count() > 300 { format!("{}…", out.chars().take(300).collect::<String>()) } else { out.to_string() }
}

fn first_version(printed: &str) -> Option<String> {
    printed.split_whitespace().map(|word| word.strip_prefix('v').unwrap_or(word)).find(|word| is_version(word)).map(str::to_string)
}

/// Whether text is a version as npm writes one: three numbers, and perhaps a
/// pre-release after a dash.
pub fn is_version(text: &str) -> bool {
    parsed(text).is_some_and(|(numbers, _)| numbers.len() == 3)
}

fn parsed(text: &str) -> Option<(Vec<u64>, Vec<&str>)> {
    let text = text.split('+').next()?;
    let (numbers, before) = text.split_once('-').map_or((text, None), |(numbers, before)| (numbers, Some(before)));
    let numbers = numbers.split('.').map(|part| part.parse().ok()).collect::<Option<Vec<u64>>>()?;
    let before: Vec<&str> = before.map(|before| before.split('.').collect()).unwrap_or_default();
    before.iter().all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then_some((numbers, before))
}

/// Whether `latest` comes after `installed`, by semantic versioning's order.
pub fn is_newer(latest: &str, installed: &str) -> bool {
    let (Some((latest, latest_pre)), Some((installed, installed_pre))) = (parsed(latest), parsed(installed)) else {
        return false;
    };
    latest.cmp(&installed).then_with(|| pre_release_order(&latest_pre, &installed_pre)) == Ordering::Greater
}

/// A release comes after its own pre-releases; two pre-releases compare part
/// by part, numbers as numbers and below words.
fn pre_release_order(one: &[&str], other: &[&str]) -> Ordering {
    match (one.is_empty(), other.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        _ => {}
    }
    for (one, other) in one.iter().zip(other) {
        let order = match (one.parse::<u64>(), other.parse::<u64>()) {
            (Ok(one), Ok(other)) => one.cmp(&other),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            _ => one.cmp(other),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    one.len().cmp(&other.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_version_is_told_by_semantic_versioning() {
        for (latest, installed) in [("1.1.0", "1.0.9"), ("2.1.10", "2.1.9"), ("1.0.0", "1.0.0-alpha.3"), ("0.178.0-alpha.10", "0.178.0-alpha.9")] {
            assert!(is_newer(latest, installed), "{latest} is newer than {installed}");
            assert!(!is_newer(installed, latest), "{installed} is older than {latest}");
        }
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("garbage", "1.0.0"));
    }

    #[test]
    fn a_version_is_found_in_what_a_cli_prints() {
        assert_eq!(first_version("2.1.358 (Some CLI)\n").as_deref(), Some("2.1.358"));
        assert_eq!(first_version("some-cli v0.177.0-alpha.1").as_deref(), Some("0.177.0-alpha.1"));
        assert_eq!(first_version("command not found"), None);
        assert!(!is_version("1.0"));
        assert!(!is_version("1.1.0; rm -rf"));
    }

    #[test]
    fn the_reason_is_the_line_that_reads_as_an_error() {
        let npm = "npm warn old\n\u{1b}[31mnpm error\u{1b}[0m EACCES: permission denied, mkdir '/usr/lib'\nnpm error A complete log of this run can be found in: /x\n";
        assert_eq!(reason(npm, "Checking").as_deref(), Some("npm error EACCES: permission denied, mkdir '/usr/lib'"));
        assert_eq!(reason("", "Checking\nNot today\n").as_deref(), Some("Not today"));
        assert_eq!(reason("", ""), None);
    }
}

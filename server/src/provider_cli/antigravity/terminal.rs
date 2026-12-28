//! Which conversations a program on this computer has open, and what each is
//! doing. The program locks a file for the conversation it has open, except
//! where it is the agent of another program. What a conversation is doing is
//! read from the end of its transcript.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use serde_json::Value;

use super::transcript::{self, About, Kind, Step};
use super::{calls, conversations, Antigravity, ABOUT};
use crate::launch::{self, Purpose};
use crate::provider_cli::terminal_chats::TerminalChats;
use crate::workbench::external::{short_detail, stamp_ms, ActivityAtEnd, ExternalClient, ExternalDoing, ExternalSession, ProviderActivity};

/// How long nothing is written before a failed request is not tried again.
pub const GIVES_UP_AFTER: Duration = Duration::from_secs(60);

impl TerminalChats for Antigravity {
    fn open_now(&self, accounts: &[PathBuf], proc_root: &Path, now_ms: i64) -> Vec<ExternalSession> {
        let locks = Locks::read(proc_root);
        let open = accounts.iter().flat_map(|account| {
            let locked = std::fs::read_dir(account.join(PRESENCE)).into_iter().flatten().flatten().map(|file| file.path());
            let of_conversations = locked.filter_map(|file| Some((file.file_stem()?.to_str().filter(|id| conversations::is_id(id))?.to_string(), file)));
            of_conversations.map(move |(id, file)| (account, id, file))
        });
        open.filter_map(|(account, id, file)| {
            let pids = locks.holders(&file).filter(|pids| !pids.is_empty())?;
            let record = transcript::of(&conversations::brain(account, &id));
            let activity = record.map_or_else(ProviderActivity::unknown, |record| activity(&record, now_ms));
            Some(ExternalSession {
                provider: ABOUT.id,
                id,
                client: ExternalClient::Terminal,
                doing: activity.doing,
                detail: activity.detail,
                told: false,
                since: activity.since,
                turn_since: activity.turn_since,
                typical_ms: None,
                pids,
            })
        })
        .collect()
    }

    /// `open_now` reads the transcript itself.
    fn doing(&self) -> Option<fn(record: &Path) -> ProviderActivity> {
        None
    }

    fn hook(&self, _: &str) -> Option<fn(event: &str)> {
        None
    }
}

/// Where a conversation that is open has a locked file. One that was closed may
/// leave the file.
const PRESENCE: &str = "antigravity-cli/presence";

/// Whether a program has a conversation open.
pub fn is_open(account: &Path, conversation: &str) -> bool {
    let file = account.join(PRESENCE).join(format!("{conversation}.lock"));
    file.is_file() && Locks::read(Path::new("/proc")).holders(&file).is_some()
}

/// The locks that Linux lists: which processes hold a file, by its inode.
/// Asking the list first leaves a file alone that nobody has locked: a lock
/// taken only to look could make an `agy` that starts just then take its
/// conversation for open elsewhere.
struct Locks(Option<HashMap<u64, BTreeSet<u32>>>);

impl Locks {
    fn read(proc_root: &Path) -> Self {
        Self(std::fs::read_to_string(proc_root.join("locks")).ok().map(|list| {
            let mut holders: HashMap<u64, BTreeSet<u32>> = HashMap::new();
            for line in list.lines() {
                // `1: FLOCK  ADVISORY  WRITE 1234 103:06:3829894711 0 EOF`. One
                // that waits for a lock has `->` after its number.
                let [_, "FLOCK", _, _, pid, file, ..] = line.split_whitespace().collect::<Vec<_>>()[..] else { continue };
                let inode = file.rsplit(':').next().and_then(|inode| inode.parse().ok());
                if let (Ok(pid), Some(inode)) = (pid.parse(), inode) {
                    holders.entry(inode).or_default().insert(pid);
                }
            }
            holders
        }))
    }

    /// The processes that have a file locked, as far as the system says which.
    /// None when nobody has.
    fn holders(&self, file: &Path) -> Option<BTreeSet<u32>> {
        let listed = match &self.0 {
            Some(holders) => Some(holders.get(&inode(file)?)?),
            None => None,
        };
        // Another file system may have a file of the same number.
        let locked = matches!(File::open(file).ok()?.try_lock_shared(), Err(TryLockError::WouldBlock));
        locked.then(|| listed.cloned().unwrap_or_else(|| that_have_open(file)))
    }
}

#[cfg(unix)]
fn inode(file: &Path) -> Option<u64> {
    Some(std::os::unix::fs::MetadataExt::ino(&file.metadata().ok()?))
}

#[cfg(not(unix))]
fn inode(_: &Path) -> Option<u64> {
    None
}

/// The processes that have a file open, on a system that does not list its
/// locks. macOS comes with `lsof`.
fn that_have_open(file: &Path) -> BTreeSet<u32> {
    let listed = launch::blocking(Purpose::Probe, "lsof").arg("-t").arg("--").arg(file).output();
    let listed = listed.map(|output| String::from_utf8_lossy(&output.stdout).into_owned()).unwrap_or_default();
    listed.lines().filter_map(|pid| pid.trim().parse().ok()).filter(|pid| *pid != std::process::id()).collect()
}

fn activity(record: &Path, now_ms: i64) -> ProviderActivity {
    static AT_END: LazyLock<ActivityAtEnd> = LazyLock::new(|| ActivityAtEnd::new(at_end));
    let activity = AT_END.read(record);
    // The transcript does not say which attempt was the last.
    let gave_up = activity.doing == ExternalDoing::Retrying && activity.since.is_some_and(|since| now_ms - since > GIVES_UP_AFTER.as_millis() as i64);
    if gave_up { ProviderActivity::idle() } else { activity }
}

/// What a conversation is doing after these lines, the last ones of its
/// transcript.
fn at_end(lines: &[String]) -> ProviderActivity {
    let mut now = ProviderActivity::idle();
    let mut turn = None;
    // The calls of the last answer without a result, and what goes on in the
    // background that the agent waits for.
    let mut calls: VecDeque<(String, Value)> = VecDeque::new();
    let mut background: HashSet<String> = HashSet::new();
    for step in lines.iter().filter_map(|line| Step::read(line)) {
        let at = stamp_ms(&step.at());
        if step.kind() == Kind::Message {
            turn = at;
        }
        let doing = |doing, detail| ProviderActivity { doing, detail, since: at, turn_since: turn };
        let goes_on = |calls: &VecDeque<(String, Value)>| calls.front().map_or_else(|| doing(ExternalDoing::Thinking, None), |call| runs(call, doing));
        now = match step.kind() {
            Kind::Message => doing(ExternalDoing::Thinking, None),
            Kind::Answer | Kind::Result if step.is("CANCELED") => {
                calls.clear();
                ProviderActivity::idle()
            }
            Kind::Answer => {
                calls = step.calls(false).into_iter().map(|(_, name, input)| (name, input)).collect();
                match calls.front() {
                    Some(call) => runs(call, doing),
                    None if background.is_empty() => ProviderActivity::idle(),
                    None => doing(ExternalDoing::Helping, None),
                }
            }
            Kind::Result => {
                let (call, text) = (calls.pop_front(), step.result().2);
                match call {
                    Some((name, _)) if name == calls::SUBAGENT => background.extend(transcript::begun(text).into_iter().map(str::to_string)),
                    Some((_, input)) if step.is("RUNNING") && input["IsDaemon"] != true => background.extend(transcript::task(text).map(str::to_string)),
                    _ => {}
                }
                goes_on(&calls)
            }
            Kind::Notice => {
                for notice in step.notices() {
                    let (About::Subagent(id) | About::Task { id, .. }) = notice.about;
                    background.remove(id);
                }
                goes_on(&calls)
            }
            Kind::Summary => goes_on(&calls),
            Kind::Failure => doing(ExternalDoing::Retrying, None),
            Kind::Other => continue,
        };
    }
    now
}

fn runs((name, input): &(String, Value), doing: impl Fn(ExternalDoing, Option<String>) -> ProviderActivity) -> ProviderActivity {
    let call = calls::call(name, input.clone());
    if call.name == crate::provider_cli::tools::ASK {
        return doing(ExternalDoing::Waiting, None);
    }
    let about = ["description", "command", "file_path", "pattern", "query", "url"].iter().find_map(|field| call.input[field].as_str());
    doing(ExternalDoing::Running, short_detail(about.unwrap_or(&transcript::shown(name, input).1)))
}

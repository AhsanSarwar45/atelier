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
use super::{calls, conversations, summaries, Antigravity, ABOUT};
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
            let pids = locks.owners(&file).filter(|pids| !pids.is_empty())?;
            let record = transcript::of(&conversations::brain(account, &id));
            let mut activity = record.map_or_else(ProviderActivity::unknown, |record| activity(&record, now_ms));
            // A call that is not answered runs, or waits for the user's permission.
            if matches!(activity.doing, ExternalDoing::Running | ExternalDoing::Helping) && summaries::waits(account, &id) {
                activity.doing = ExternalDoing::Waiting;
            }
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
    file.is_file() && Locks::read(Path::new("/proc")).owners(&file).is_some()
}

/// The locks that Linux lists: which processes hold a file, by its inode.
/// Asking the list first leaves a file alone that nobody has locked: a lock
/// taken only to look could make an `agy` that starts just then take its
/// conversation for open elsewhere.
struct Locks(Option<HashMap<u64, BTreeSet<u32>>>);

impl Locks {
    fn read(proc_root: &Path) -> Self {
        Self(std::fs::read_to_string(proc_root.join("locks")).ok().map(|list| {
            let mut owners: HashMap<u64, BTreeSet<u32>> = HashMap::new();
            for line in list.lines() {
                // `1: FLOCK  ADVISORY  WRITE 1234 103:06:3829894711 0 EOF`. One
                // that waits for a lock has `->` after its number.
                let [_, "FLOCK", _, _, pid, file, ..] = line.split_whitespace().collect::<Vec<_>>()[..] else { continue };
                let inode = file.rsplit(':').next().and_then(|inode| inode.parse().ok());
                if let (Ok(pid), Some(inode)) = (pid.parse(), inode) {
                    owners.entry(inode).or_default().insert(pid);
                }
            }
            owners
        }))
    }

    /// The processes that have a file locked, as far as the system says which.
    /// None when nobody has.
    fn owners(&self, file: &Path) -> Option<BTreeSet<u32>> {
        let listed = match &self.0 {
            Some(owners) => Some(owners.get(&inode(file)?)?),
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::recorded::{answers, asks, fails, keep, lines, result, tells, CHILD};
    use super::*;

    const CHAT: &str = "00000000-0000-4000-8000-000000000001";

    fn doing(steps: &[Value]) -> (ExternalDoing, Option<String>) {
        let activity = at_end(&lines(steps).lines().map(str::to_string).collect::<Vec<_>>());
        (activity.doing, activity.detail)
    }

    #[test]
    fn the_last_steps_say_what_a_conversation_is_doing() {
        let make = ("run_command", json!({"CommandLine": "make"}));
        assert_eq!(doing(&[]).0, ExternalDoing::Idle);
        assert_eq!(doing(&[asks("Build")]).0, ExternalDoing::Thinking);
        assert_eq!(doing(&[asks("Build"), answers("", std::slice::from_ref(&make))]), (ExternalDoing::Running, Some("make".into())));
        let done = result("DONE", "Completed At: 2026-12-27T19:00:31+05:00\nCommand exited with code 0.");
        assert_eq!(doing(&[asks("Build"), answers("", std::slice::from_ref(&make)), done.clone()]).0, ExternalDoing::Thinking);
        assert_eq!(doing(&[asks("Build"), answers("", std::slice::from_ref(&make)), done, answers("Built.", &[])]).0, ExternalDoing::Idle);
        assert_eq!(doing(&[asks("Build"), answers("", &[make]), result("CANCELED", "")]).0, ExternalDoing::Idle);
        assert_eq!(doing(&[asks("Build"), fails("API error (attempt 1): connection reset")]).0, ExternalDoing::Retrying);
    }

    #[test]
    fn a_conversation_waits_for_its_subagents() {
        let begun = result("DONE", &format!("Completed At: 2026-12-27T19:00:31+05:00\nCreated the following subagent:\n{{\n  \"conversationId\":  \"{CHILD}\"\n}}"));
        let mut steps = vec![asks("Ask it"), answers("", &[("invoke_subagent", json!({"Prompt": "Kiwi", "Role": "Researcher", "TypeName": "self"}))]), begun, answers("It works on it.", &[])];
        assert_eq!(doing(&steps).0, ExternalDoing::Helping);
        steps.extend([tells(CHILD, "kiwi"), answers("Kiwi.", &[])]);
        assert_eq!(doing(&steps).0, ExternalDoing::Idle);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_conversation_is_open_while_its_file_is_locked() {
        let account = tempfile::tempdir().unwrap();
        let open = || Antigravity.open_now(&[account.path().to_path_buf()], Path::new("/proc"), 0);
        keep(account.path(), CHAT, &lines(&[asks("Build")]));
        assert!(open().is_empty(), "no program has run");
        let file = account.path().join(PRESENCE).join(format!("{CHAT}.lock"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let locked = File::create(&file).unwrap();
        assert!(open().is_empty() && !is_open(account.path(), CHAT), "a program that ended leaves the file");
        locked.lock().unwrap();
        assert!(is_open(account.path(), CHAT));
        let [found] = &open()[..] else { panic!("one conversation is open") };
        assert_eq!((found.id.as_str(), found.doing, &found.pids), (CHAT, ExternalDoing::Thinking, &BTreeSet::from([std::process::id()])));

        keep(account.path(), CHAT, &lines(&[asks("Build"), answers("", &[("run_command", json!({"CommandLine": "make"}))])]));
        summaries::write(account.path(), &[[CHAT, "Build", "", "", "", "", ""]]);
        let now = || (open()[0].doing, open()[0].detail.clone());
        assert_eq!(now(), (ExternalDoing::Running, Some("make".into())));
        summaries::wait(account.path(), CHAT, true);
        assert_eq!(now(), (ExternalDoing::Waiting, Some("make".into())), "the user is asked whether it may run");
        locked.unlock().unwrap();
        assert!(open().is_empty());
    }

    #[test]
    fn a_program_that_waits_for_a_lock_does_not_hold_it() {
        let proc = tempfile::tempdir().unwrap();
        std::fs::write(proc.path().join("locks"), "1: FLOCK  ADVISORY  WRITE 1234 103:06:77 0 EOF\n1: -> FLOCK  ADVISORY  WRITE 5678 103:06:77 0 EOF\n2: POSIX  ADVISORY  READ 9 103:06:78 0 EOF\n").unwrap();
        assert_eq!(Locks::read(proc.path()).0, Some(HashMap::from([(77, BTreeSet::from([1234]))])));
        assert_eq!(Locks::read(Path::new("/nowhere")).0, None);
    }
}

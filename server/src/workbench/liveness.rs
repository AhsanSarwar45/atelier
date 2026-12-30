//! Facts about a chat's work that the app checks for itself instead of being told.
//!
//! A provider's word that work has ended can arrive late or never. In
//! bw-1fw6 a background command finished at 10:08, its notice was written at
//! 15:03 when its process died, and the adapter kept the turn open the whole
//! time on the strength of that missing notice. The chat read Running for five
//! hours, and reloading asked the same wrong question again. This asks the
//! machine, and the provider's own record answers beside it
//! (`provider_cli::records::Notes`), so the status decision (`status.rs`)
//! never waits on a message that may not come.
use std::{
    collections::{HashMap, HashSet},
    fs,
    future::Future,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

/// How old a record's ending must be before it is believed over the wire.
/// The row can be written slightly before the adapter finishes delivering the
/// same answer (measured 2026-09-15: row at .549, last ACP delta at .626).
pub const SETTLED: Duration = Duration::from_secs(2);

/// The same for an agent that says it is still at work and has not answered
/// the prompt. Its reply is over and its turn is not: the user's own `Stop`
/// hooks run in between, and the longest of 1,685 took 86 seconds (measured
/// 2026-12-30). A hook may run for ten minutes before it is ended.
pub const SETTLED_AT_WORK: Duration = Duration::from_secs(11 * 60);

/// The same once it has answered, counted from the answer. It says that it
/// rests within a tenth of a second then, or it goes straight on and writes
/// that down within three (measured 2026-12-30).
pub const SETTLED_AFTER_ANSWER: Duration = Duration::from_secs(10);

/// How long one check of the open files is cached. The sweep asks every five
/// seconds and a live turn asks on every event; the machine is read at most
/// this often per file.
const CACHED_FOR: Duration = Duration::from_secs(2);

/// How often an adapter's agent is looked for, and how many looks in a row
/// have to miss it. An adapter may end its agent to start another, and looks
/// are counted instead of seconds so that a server that was held up itself
/// does not take that for the end.
const LOOK_EVERY: Duration = Duration::from_secs(5);
const LOOKS: u32 = 3;

/// Returns once the agent that this adapter started has ended and no other has
/// taken its place.
///
/// An adapter outlives its agent and tells no one, or answers as if the turn
/// had ended like any other. Whatever the agent said last would then stand for
/// good. It is asked when the chat is ready: what the adapter has started by
/// then is the agent, and what it starts later may be anything. One that has
/// started nothing is the agent itself, whose end ends the connection.
pub async fn agent_ended(adapter: u32) {
    ended(move || async move {
        tokio::task::spawn_blocking(move || super::memory::has_child(adapter)).await.unwrap_or(true)
    })
    .await;
}

async fn ended<Look: Future<Output = bool>>(runs: impl Fn() -> Look) {
    if !runs().await {
        return std::future::pending().await;
    }
    let mut missed = 0;
    while missed < LOOKS {
        tokio::time::sleep(LOOK_EVERY).await;
        missed = if runs().await { 0 } else { missed + 1 };
    }
}

/// Which of these files some process still has open.
///
/// A backgrounded command's shell and the command under it hold its output
/// file open for as long as it runs, and nothing holds it after (measured on
/// Linux 2026-09-15). That is the one fact about background work no message
/// has to carry. Where the machine cannot be asked, every file counts as
/// open: an ending that cannot be shown is not claimed.
pub fn open_by_process(files: &[PathBuf]) -> HashSet<PathBuf> {
    static SEEN: LazyLock<Mutex<HashMap<PathBuf, (Instant, bool)>>> =
        LazyLock::new(Default::default);
    let mut open_files = HashSet::new();
    let mut unknown = Vec::new();
    {
        let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        for file in files {
            match seen.get(file) {
                Some((at, open)) if at.elapsed() < CACHED_FOR => {
                    if *open {
                        open_files.insert(file.clone());
                    }
                }
                _ => unknown.push(file.clone()),
            }
        }
    }
    if unknown.is_empty() {
        return open_files;
    }
    let found = find_open_files(&unknown);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    for file in unknown {
        let open = found.contains(&file);
        seen.insert(file.clone(), (now, open));
        if open {
            open_files.insert(file);
        }
    }
    open_files
}

#[cfg(target_os = "linux")]
fn find_open_files(files: &[PathBuf]) -> HashSet<PathBuf> {
    open_by_process_in(Path::new("/proc"), files)
}

#[cfg(target_os = "macos")]
fn find_open_files(files: &[PathBuf]) -> HashSet<PathBuf> {
    files
        .iter()
        .filter(|file| {
            !file.exists()
                || crate::launch::blocking(crate::launch::Purpose::Probe, "lsof")
                    .arg("-t")
                    .arg("--")
                    .arg(file.as_os_str())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .map(|status| status.success())
                    .unwrap_or(true)
        })
        .filter(|file| file.exists())
        .cloned()
        .collect()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn find_open_files(files: &[PathBuf]) -> HashSet<PathBuf> {
    files.iter().filter(|file| file.exists()).cloned().collect()
}

/// Every process's open files under one proc root, for the files asked about.
#[cfg(any(target_os = "linux", test))]
fn open_by_process_in(proc_root: &Path, files: &[PathBuf]) -> HashSet<PathBuf> {
    let wanted: HashSet<&Path> = files.iter().map(PathBuf::as_path).collect();
    let Ok(processes) = fs::read_dir(proc_root) else {
        return files.iter().filter(|file| file.exists()).cloned().collect();
    };
    let mut open_files = HashSet::new();
    for process in processes.flatten() {
        let numeric = process
            .file_name()
            .to_str()
            .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_digit()));
        if !numeric {
            continue;
        }
        let Ok(descriptors) = fs::read_dir(process.path().join("fd")) else {
            continue;
        };
        for descriptor in descriptors.flatten() {
            if let Ok(target) = fs::read_link(descriptor.path()) {
                if wanted.contains(target.as_path()) {
                    open_files.insert(target);
                }
            }
        }
        if open_files.len() == wanted.len() {
            break;
        }
    }
    open_files
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many looks it took to find that the agent had ended, or none if it
    /// was not found in ten minutes. `later` is what every look after the
    /// ones named here sees.
    async fn looks_until_ended(seen: &[bool], later: bool) -> Option<usize> {
        let looked = std::cell::Cell::new(0);
        let look = || {
            let at = looked.replace(looked.get() + 1);
            std::future::ready(seen.get(at).copied().unwrap_or(later))
        };
        tokio::time::timeout(Duration::from_secs(600), ended(look)).await.ok().map(|()| looked.get())
    }

    #[tokio::test(start_paused = true)]
    async fn an_agent_has_ended_once_several_looks_in_a_row_miss_it() {
        assert_eq!(looks_until_ended(&[true, true], false).await, Some(2 + LOOKS as usize));
        // Another took its place.
        assert_eq!(looks_until_ended(&[true, false, false], true).await, None);
        assert_eq!(looks_until_ended(&[true, false, false, true], false).await, Some(4 + LOOKS as usize));
    }

    /// What an adapter starts after the chat is ready may be anything, such as
    /// a command of an agent that is the adapter itself.
    #[tokio::test(start_paused = true)]
    async fn an_adapter_that_started_no_agent_is_not_judged() {
        assert_eq!(looks_until_ended(&[], false).await, None);
        assert_eq!(looks_until_ended(&[false, true, true], false).await, None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_is_held_while_a_process_has_it_open_and_not_after() {
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("task.output");
        fs::write(&output, "").unwrap();
        let finished = directory.path().join("finished.output");
        fs::write(&finished, "done").unwrap();
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg("exec 3>>\"$1\"; sleep 30")
            .arg("sh")
            .arg(&output)
            .spawn()
            .unwrap();
        let output = output.canonicalize().unwrap();
        let finished = finished.canonicalize().unwrap();
        let wanted = [output.clone(), finished.clone()];
        let mut open_files = HashSet::new();
        for _ in 0..50 {
            open_files = open_by_process_in(Path::new("/proc"), &wanted);
            if open_files.contains(&output) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(open_files.contains(&output));
        assert!(!open_files.contains(&finished));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!open_by_process_in(Path::new("/proc"), &wanted).contains(&output));
    }
}

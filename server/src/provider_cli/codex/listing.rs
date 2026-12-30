//! The chats of a Codex account, listed from its own state database.
//!
//! Its agent answers `session/list` by starting an app server that reads the
//! same database, and adds nothing the list uses (bw-xeeqg.19).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::history;
use crate::provider_cli::records::Listed;

/// Every thread of an account, wherever it was started. The threads of
/// subagents are listed too: a saved chat that is one of them has to be told
/// so (bw-p61.17). The threads that review an approval request are not: they
/// are part of the chat that asked, and [`super::sweep::clear_reviews`] deletes
/// them.
pub fn list(home: &Path) -> Result<Vec<Listed>, String> {
    let stamp = stamp_of(home);
    let threads = match kept(home, &stamp) {
        Some(threads) => threads,
        None => {
            let threads = history::state_threads(home)?;
            keep(home, stamp, &threads);
            threads
        }
    };
    let listed = threads.iter().filter(|thread| !history::reviews_an_approval(thread)).filter_map(listed).collect();
    history::saved_answers();
    Ok(listed)
}

fn listed(thread: &Value) -> Option<Listed> {
    let words = |value: &Value| value.as_str().map(str::to_string);
    let rollout = thread["path"].as_str().map(Path::new);
    // The rollout's own last word first, and the database's clock only for a
    // thread whose file cannot be read. That clock is when the file was
    // written, which is not when anything happened in the chat (bw-t26l.22).
    let written = || Some(chrono::DateTime::from_timestamp(thread["updatedAt"].as_i64()?, 0)?.to_rfc3339());
    Some(Listed {
        id: words(&thread["id"])?,
        name: words(&thread["name"]).or_else(|| words(&thread["title"])),
        cwd: words(&thread["cwd"]),
        branch: words(&thread["gitInfo"]["branch"]),
        last_active_at: rollout.and_then(history::last_happened_at).or_else(written),
        last_spoke_at: rollout.and_then(history::last_spoke_at),
        begun_by: history::begun_by(thread),
    })
}

/// How long a Codex thread list stands while nothing it is drawn from moved.
const THREADS_KEPT: Duration = Duration::from_secs(300);

type ListedThreads = HashMap<PathBuf, (String, Instant, Vec<Value>)>;

static LISTED_THREADS: LazyLock<Mutex<ListedThreads>> = LazyLock::new(Default::default);

/// What a Codex account's thread list is drawn from, as sizes and clocks:
/// its state database and the folders a new thread's rollout lands in. When
/// none moved there is no new thread, no renamed one and none deleted, and
/// reading every thread again learns nothing.
/// A thread's own clocks are read from its rollout on every discovery
/// regardless (bw-sppo.2).
fn stamp_of(home: &Path) -> String {
    let mut places: Vec<PathBuf> = fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("state") || name.starts_with("session_index"))
        })
        .collect();
    let today = chrono::Local::now().date_naive();
    for day in [today, today - chrono::Days::new(1)] {
        places.push(home.join("sessions").join(day.format("%Y/%m/%d").to_string()));
    }
    places.sort();
    places
        .iter()
        .map(|place| match fs::metadata(place) {
            Ok(meta) => format!(
                "{}:{}:{:?}",
                place.display(),
                meta.len(),
                meta.modified().ok()
            ),
            Err(_) => format!("{}:-", place.display()),
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn kept(home: &Path, stamp: &str) -> Option<Vec<Value>> {
    let listed = LISTED_THREADS.lock().unwrap_or_else(|e| e.into_inner());
    let (known, at, threads) = listed.get(home)?;
    (known == stamp && at.elapsed() < THREADS_KEPT).then(|| threads.clone())
}

fn keep(home: &Path, stamp: String, threads: &[Value]) {
    LISTED_THREADS.lock().unwrap_or_else(|e| e.into_inner()).insert(
        home.to_path_buf(),
        (stamp, Instant::now(), threads.to_vec()),
    );
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /**
     * A Codex thread list is asked again only when what it is drawn from
     * moved: a new rollout today, or the state database (bw-sppo.2).
     */
    #[test]
    fn a_thread_list_is_reused_until_a_thread_is_added() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        fs::write(home.join("state_5.sqlite"), "state").unwrap();
        let stamp = stamp_of(home);
        keep(home, stamp.clone(), &[json!({"id":"thread-one"})]);
        assert_eq!(
            kept(home, &stamp_of(home)),
            Some(vec![json!({"id":"thread-one"})])
        );

        // A new rollout lands in today's folder: the old list is not reused.
        let today = home
            .join("sessions")
            .join(chrono::Local::now().date_naive().format("%Y/%m/%d").to_string());
        fs::create_dir_all(&today).unwrap();
        fs::write(today.join("rollout-new.jsonl"), "{}\n").unwrap();
        let moved = stamp_of(home);
        assert_ne!(moved, stamp);
        assert_eq!(kept(home, &moved), None);

        // Nor when the state database changes.
        keep(home, moved.clone(), &[]);
        fs::write(home.join("state_5.sqlite"), "state, renamed").unwrap();
        assert_eq!(kept(home, &stamp_of(home)), None);
    }
}

//! Finds the records that providers keep of their chats, and says whose a
//! written one is. It works alike for every provider and every account: where
//! records are and what is in them is the adapter's answer
//! (`provider_cli::records`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use super::profiles::Profiles;
use crate::provider_cli::records::Records;
use crate::provider_cli::{self, ProviderId};

/// How long [`find_lately`] believes that a chat has no record.
const MISSING_FOR: Duration = Duration::from_secs(10);

/// The version of the reader of a provider that keeps no records, and of the
/// ids of events that come from an agent.
pub const PLAIN_VERSION: i64 = 11;

/// The reader of the records a provider keeps, if it keeps any.
pub fn of(provider: &str) -> Option<&'static dyn Records> {
    provider_cli::find(&ProviderId::stored(provider)).ok()?.records().yes()
}

/// The version of the code that reads a provider's records.
pub fn version(provider: &str) -> i64 {
    of(provider).map_or(PLAIN_VERSION, |records| records.version())
}

/// A chat's record. It is looked for on the disk until it is found.
pub fn find(provider: &str, account: &Path, chat: &str) -> Option<PathBuf> {
    look(provider, account, chat, Duration::ZERO)
}

/// [`find`], for a caller that asks every few seconds: a chat that has no
/// record is looked for again only after a while. Looking can mean reading
/// every folder of an account, and asked for each live chat every two seconds
/// it never stopped (bw-ifjt.2).
pub fn find_lately(provider: &str, account: &Path, chat: &str) -> Option<PathBuf> {
    look(provider, account, chat, MISSING_FOR)
}

type Found = HashMap<(String, PathBuf, String), Result<PathBuf, Instant>>;

fn look(provider: &str, account: &Path, chat: &str, missing_for: Duration) -> Option<PathBuf> {
    static FOUND: LazyLock<Mutex<Found>> = LazyLock::new(Default::default);
    let known = || FOUND.lock().unwrap_or_else(|e| e.into_inner());
    let records = of(provider)?;
    let key = (provider.to_string(), account.to_path_buf(), chat.to_string());
    let before = known().get(&key).cloned();
    match before {
        Some(Ok(record)) if record.is_file() => return Some(records.newest(&record)),
        Some(Err(missed)) if missed.elapsed() < missing_for => return None,
        _ => {}
    }
    let found = records.find(account, chat);
    known().insert(key, found.clone().ok_or_else(Instant::now));
    found
}

/// A chat's record under whichever account of its provider keeps it.
pub fn find_in_any_account(accounts: &Profiles, provider: &str, chat: &str) -> Option<PathBuf> {
    accounts.everywhere(provider).into_iter().find_map(|(_, folder)| find(provider, &folder, chat))
}

/// A folder of one account that its provider writes records in.
#[derive(Clone)]
pub struct Watched {
    records: &'static dyn Records,
    pub folder: PathBuf,
}

/// Every folder that holds records, of every provider and every account. A
/// chat worked on in another program moves nothing on screen when the account
/// it runs on is not among them (bw-5ihw.8).
pub fn watched(accounts: &Profiles) -> Vec<Watched> {
    let mut all = Vec::new();
    for cli in provider_cli::all() {
        let Some(records) = cli.records().yes() else { continue };
        for (_, account) in accounts.everywhere(cli.about().id) {
            all.extend(records.folders(&account).into_iter().map(|folder| Watched { records, folder }));
        }
    }
    all
}

/// The provider's id, in lower case, of the chat a written file belongs to.
pub fn chat_of(written: &Path, watched: &[Watched]) -> Option<String> {
    let under = watched.iter().find(|under| written.starts_with(&under.folder))?;
    under.records.owner(&under.folder, written)?.chat
}

/// The folders that the chats work in whose records were written to, for a
/// list that shows only some projects. None means that one of them could not
/// be told, and that every list reads again rather than miss a chat. `known`
/// keeps the answers from one call to the next.
pub fn changed_folders(written: &HashSet<PathBuf>, watched: &[Watched], known: &mut HashMap<PathBuf, String>) -> Option<Vec<String>> {
    let mut moved = Vec::new();
    for path in written {
        let Some(under) = watched.iter().find(|under| path.starts_with(&under.folder)) else { continue };
        let place = under.records.owner(&under.folder, path)?.place;
        let folder = match known.get(&place) {
            Some(folder) => folder.clone(),
            None => {
                let folder = under.records.working_folder(&place)?;
                known.insert(place, folder.clone());
                folder
            }
        };
        moved.push(folder);
    }
    moved.sort();
    moved.dedup();
    (!moved.is_empty()).then_some(moved)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const CHAT: &str = "7e57c0de-0000-4000-8000-00000000abcd";

    /// The record folders of these accounts, each with its provider.
    fn under(accounts: &[(&str, PathBuf)]) -> Vec<Watched> {
        accounts
            .iter()
            .flat_map(|(provider, account)| {
                let records = of(provider).unwrap();
                records.folders(account).into_iter().map(move |folder| Watched { records, folder })
            })
            .collect()
    }

    fn written(path: PathBuf, text: &str) -> HashSet<PathBuf> {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        HashSet::from([path])
    }

    #[test]
    fn a_written_record_is_placed_with_its_chat() {
        let watched = under(&[("claude", "/c".into()), ("codex", "/x".into())]);
        let id = |path: &str| chat_of(Path::new(path), &watched);
        assert_eq!(id(&format!("/c/projects/-work/{CHAT}.jsonl")).as_deref(), Some(CHAT));
        assert_eq!(id(&format!("/c/projects/-work/{}/subagents/agent-1.jsonl", CHAT.to_uppercase())).as_deref(), Some(CHAT));
        assert_eq!(id(&format!("/x/sessions/2026/09/27/rollout-2026-09-27T10-00-00-{CHAT}.jsonl")).as_deref(), Some(CHAT));
        assert_eq!(id("/c/projects/-work"), None);
        assert_eq!(id("/elsewhere/a.jsonl"), None);
    }

    #[test]
    fn outside_change_names_only_the_claude_project_from_record_metadata() {
        let home = tempfile::tempdir().unwrap();
        let paths = written(home.path().join("projects/-work-project/session.jsonl"), "{\"type\":\"meta\",\"cwd\":\"/work/project\"}\n");
        let watched = under(&[("claude", home.path().into())]);
        assert_eq!(changed_folders(&paths, &watched, &mut HashMap::new()), Some(vec!["/work/project".to_string()]));
    }

    /// A record written under a second account is still a record.
    ///
    /// The watch used to be handed one folder per provider, so a chat worked
    /// on in a terminal under the work account moved nothing on screen: its
    /// path belonged to no folder the placer knew, and it was silently skipped
    /// (bw-5ihw.8).
    #[test]
    fn outside_change_is_placed_under_whichever_account_wrote_it() {
        let home = tempfile::tempdir().unwrap();
        let (mine, work) = (home.path().join("claude"), home.path().join("profiles/claude/work"));
        let paths = written(work.join("projects/-work-elsewhere/session.jsonl"), "{\"type\":\"meta\",\"cwd\":\"/work/elsewhere\"}\n");
        let one = under(&[("claude", mine.clone())]);
        assert_eq!(changed_folders(&paths, &one, &mut HashMap::new()), None, "the work account's record belonged to no folder the placer knew");
        let both = under(&[("claude", mine), ("claude", work)]);
        assert_eq!(changed_folders(&paths, &both, &mut HashMap::new()), Some(vec!["/work/elsewhere".to_string()]));
    }

    #[test]
    fn outside_change_reads_codex_payload_cwd_without_scanning_the_transcript() {
        let home = tempfile::tempdir().unwrap();
        let paths = written(home.path().join("sessions/2026/09/01/rollout.jsonl"), "{\"type\":\"session_meta\",\"payload\":{\"cwd\":\"/work/codex\"}}\n");
        let watched = under(&[("codex", home.path().into())]);
        assert_eq!(changed_folders(&paths, &watched, &mut HashMap::new()), Some(vec!["/work/codex".to_string()]));
    }

    #[test]
    fn outside_change_falls_back_to_all_projects_when_any_record_is_unplaceable() {
        let home = tempfile::tempdir().unwrap();
        let paths = written(home.path().join("sessions/unfinished.jsonl"), "{\"type\":\"session_meta\"}\n");
        let watched = under(&[("codex", home.path().into())]);
        assert_eq!(changed_folders(&paths, &watched, &mut HashMap::new()), None);
    }

    /// Once found, a record is not looked for again: the project folders can
    /// no longer be listed, and the record still comes back.
    #[test]
    fn a_found_record_is_not_looked_for_again() {
        use std::os::unix::fs::PermissionsExt;
        let account = tempfile::tempdir().unwrap();
        let projects = account.path().join("projects");
        let record = projects.join("-home-someone").join(format!("{CHAT}.jsonl"));
        written(record.clone(), "");
        assert_eq!(find("claude", account.path(), CHAT), Some(record.clone()));

        fs::set_permissions(&projects, fs::Permissions::from_mode(0o300)).unwrap();
        assert!(fs::read_dir(&projects).is_err());
        assert_eq!(find("claude", account.path(), CHAT), Some(record));
        fs::set_permissions(&projects, fs::Permissions::from_mode(0o700)).unwrap();
    }

    /// A follower that starts gives up when there is no record, so it is not
    /// handed an answer that is seconds old.
    #[test]
    fn a_record_that_was_missing_is_found_when_a_follower_starts() {
        let account = tempfile::tempdir().unwrap();
        assert_eq!(find_lately("codex", account.path(), CHAT), None);
        let record = account.path().join(format!("sessions/2026/09/01/rollout-{CHAT}.jsonl"));
        written(record.clone(), "");
        assert_eq!(find_lately("codex", account.path(), CHAT), None);
        assert_eq!(find("codex", account.path(), CHAT), Some(record));
    }

    #[test]
    fn each_provider_reads_its_records_with_its_own_version() {
        assert_eq!((version("claude"), version("codex")), (13, 11));
        assert_eq!(version("a provider that was removed"), PLAIN_VERSION);
    }
}

//! Per-provider account profiles.
//!
//! A provider CLI keeps its whole identity in one directory: Claude reads
//! `CLAUDE_CONFIG_DIR`, Codex reads `CODEX_HOME`, and the token that says who
//! you are lives under it. Pointing a spawned CLI at a different directory is
//! therefore the whole of switching account, and two directories mean two
//! accounts signed in at the same time rather than one person logging out and
//! back in between a work chat and a personal one.
//!
//! A profile belongs to exactly one provider. Somebody with two Claude accounts
//! and one Codex account should not have to invent a pairing between them, so
//! there is no profile that spans providers.
//!
//! Every provider also has a *system* profile, which is not stored here: it is
//! whatever directory the server itself resolved at boot, normally `~/.claude`
//! and `~/.codex`. That is the account the user already signed into from a
//! terminal, so a fresh install has a working profile without being asked to
//! create one.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use super::provider_defaults::atomic_write;

/// The id of the profile backed by the directory the server booted with.
pub const SYSTEM: &str = "system";

/// The providers whose CLI keeps its account in a relocatable directory. The
/// local provider runs no hosted account, so it has no profiles at all.
const PROVIDERS: &[(&str, &str)] = &[("claude", "CLAUDE_CONFIG_DIR"), ("codex", "CODEX_HOME")];

/// The environment variable a provider reads its config directory from, or `None`
/// for a provider that has no account to switch.
/// Locked across every read-modify-write of the index.
///
/// Adding, renaming and deleting all read `profiles.json` whole, change one
/// entry and write it back. Two of those at once and the later write is of a
/// copy read before the earlier one landed, so an account that was created and
/// answered for simply vanishes — which is what the settings cases running
/// together kept finding (bw-6ecp.18). One process's calls are serialised here;
/// each copy of the app has a data directory of its own, so there is no second
/// writer to lock against.
static INDEX: Mutex<()> = Mutex::new(());

/// A poisoned lock means a previous writer panicked, not that the index is
/// unusable: take it anyway rather than refusing every account from then on.
fn index_lock() -> MutexGuard<'static, ()> {
    INDEX.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn variable(provider: &str) -> Option<&'static str> {
    PROVIDERS
        .iter()
        .find(|(name, _)| *name == provider)
        .map(|(_, variable)| *variable)
}

/// Where a provider's system profile lives: the directory the user already
/// signed into from a terminal. One rule, read both when the server boots and
/// when a chat is spawned, so the two can never disagree about which directory
/// "system" means.
pub fn system_dir(provider: &str) -> Option<PathBuf> {
    let variable = variable(provider)?;
    if let Some(configured) = std::env::var_os(variable) {
        return Some(PathBuf::from(configured));
    }
    let home = directories::BaseDirs::new()?.home_dir().to_path_buf();
    Some(home.join(match provider {
        "claude" => ".claude",
        _ => ".codex",
    }))
}

/// The folder a provider's CLI runs in for an account-wide command. Never the
/// home folder: from there Claude reads `~/.claude/settings.json` (and Codex
/// `~/.codex/config.toml`) a second time as the folder's project settings,
/// which can switch off a plugin the account itself has on. An empty folder
/// of the app's own has no project settings at all.
pub fn account_folder() -> PathBuf {
    #[cfg(test)]
    let folder = std::env::temp_dir().join("atelier-account-folder-test");
    #[cfg(not(test))]
    let folder = crate::identity::data_dir()
        .map(|dir| dir.join("account-folder"))
        .unwrap_or_else(|| std::env::temp_dir().join("atelier-account-folder"));
    if std::fs::create_dir_all(&folder).is_ok() {
        folder
    } else {
        std::env::temp_dir()
    }
}

/// Where one chat reads its account from, for the call sites that hold a
/// session but no registry handle. `system` is the directory the server booted
/// with, which is what a chat on the system profile answers.
pub fn chat_dir(provider: &str, profile: Option<&str>, system: &Path) -> PathBuf {
    match profile.filter(|id| *id != SYSTEM) {
        None => system.to_path_buf(),
        Some(id) => ambient()
            .map(|profiles| profiles.chat_dir(provider, Some(id)))
            .unwrap_or_else(|| system.to_path_buf()),
    }
}

/// The registry as the running app sees it, for the spawn path, which has no
/// registry handle of its own.
pub fn ambient() -> Option<Profiles> {
    Some(Profiles::new(
        crate::identity::data_dir()?.join("profiles"),
        system_dir("claude")?,
        system_dir("codex")?,
    ))
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    #[serde(alias = "brand")]
    pub provider: String,
    pub name: String,
    /// True for the boot-time directory, which cannot be renamed or deleted
    /// because the app does not own it.
    pub system: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Index {
    #[serde(default)]
    profiles: Vec<Stored>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    id: String,
    #[serde(alias = "brand")]
    provider: String,
    name: String,
}

/// The registry of account profiles and the directories behind them.
#[derive(Clone, Debug)]
pub struct Profiles {
    root: PathBuf,
    system: BTreeMap<String, PathBuf>,
}

impl Profiles {
    /// `root` is where created profiles live; the two configured paths are the
    /// system profile for their provider.
    pub fn new(root: PathBuf, claude_config: PathBuf, codex_home: PathBuf) -> Self {
        Self {
            root,
            system: BTreeMap::from([
                ("claude".to_string(), claude_config),
                ("codex".to_string(), codex_home),
            ]),
        }
    }

    fn index_path(&self) -> PathBuf {
        self.root.join("profiles.json")
    }

    fn read_index(&self) -> Index {
        // A missing or unreadable index means no profiles have been created,
        // not a dead app: the system profile still works, so answer with it
        // rather than refusing every list.
        fs::read(self.index_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write_index(&self, index: &Index) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(index).map_err(|error| error.to_string())?;
        atomic_write(&self.index_path(), &bytes)
    }

    fn system_profile(&self, provider: &str) -> Option<Profile> {
        self.system.contains_key(provider).then(|| Profile {
            id: SYSTEM.to_string(),
            provider: provider.to_string(),
            name: "System".to_string(),
            system: true,
        })
    }

    /// Every profile for one provider, the system profile first. A provider with no
    /// relocatable account answers with nothing, which is what hides the
    /// profile picker for it.
    pub fn list(&self, provider: &str) -> Vec<Profile> {
        let Some(system) = self.system_profile(provider) else {
            return Vec::new();
        };
        let mut profiles = vec![system];
        profiles.extend(self.read_index().profiles.into_iter().filter_map(|stored| {
            (stored.provider == provider).then_some(Profile {
                id: stored.id,
                provider: stored.provider,
                name: stored.name,
                system: false,
            })
        }));
        profiles
    }

    /// The directory a chat on this profile must point its CLI at.
    pub fn directory(&self, provider: &str, id: &str) -> Result<PathBuf, String> {
        if id == SYSTEM {
            return self
                .system
                .get(provider)
                .cloned()
                .ok_or_else(|| format!("{provider} has no account directory"));
        }
        let known = self
            .read_index()
            .profiles
            .into_iter()
            .any(|stored| stored.id == id && stored.provider == provider);
        if !known {
            return Err(format!("no {provider} profile {id}"));
        }
        Ok(self.directory_for(provider, id))
    }

    fn directory_for(&self, provider: &str, id: &str) -> PathBuf {
        self.root.join(provider).join(id)
    }

    /// Where one chat's account lives, whether or not the profile is still
    /// registered.
    ///
    /// Deliberately not `directory`: a read must never fall back to the
    /// directory the server booted with when a profile has been deleted,
    /// because that would answer a work chat with the user's own history. An
    /// unregistered profile simply names a path that is not there, and the
    /// read answers empty.
    pub fn chat_dir(&self, provider: &str, profile: Option<&str>) -> PathBuf {
        match profile.filter(|id| *id != SYSTEM) {
            Some(id) => self.directory_for(provider, id),
            None => self
                .system
                .get(provider)
                .cloned()
                .unwrap_or_else(|| self.root.join(provider).join(SYSTEM)),
        }
    }

    /// The settings files one account's defaults are read from and starred
    /// into: its model, effort and permission mode.
    ///
    /// The one answer for both the star and a new chat. They once resolved
    /// the folder separately, and a Claude chat on a named account showed the
    /// star from that account's folder and then started on the computer's
    /// own, so nothing starred there ever reached a new chat.
    pub fn default_files(&self, provider: &str, profile: Option<&str>) -> super::provider_defaults::ProviderDefaultFiles {
        super::provider_defaults::ProviderDefaultFiles::in_directory(&self.chat_dir(provider, profile))
    }

    /// Every account one provider can be read on, as an id and the directory that
    /// holds it.
    ///
    /// The app-wide scans — plan usage, which chats are open in another program,
    /// the watch on the record directories, the provider's own list of
    /// sessions — each used to look in one directory and so answered for one
    /// account, whichever the server booted with. They walk this instead
    /// (bw-5ihw.8).
    ///
    /// The system profile answers with its own resolved directory here, unlike
    /// the sign-in path which leaves it `None` on purpose: a scan reads files
    /// and needs a path to read, while `claude auth` must be left to find its
    /// own or it looks for `~/.claude/.claude.json` (see `signin::standing`).
    pub fn everywhere(&self, provider: &str) -> Vec<(String, PathBuf)> {
        self.list(provider)
            .into_iter()
            .map(|profile| {
                let directory = self.chat_dir(provider, Some(&profile.id));
                (profile.id, directory)
            })
            .collect()
    }

    /// Create an empty profile and the directory that will hold its login.
    ///
    /// The directory is made here rather than at first sign-in so that the
    /// login command has somewhere to write, and so a profile that has not
    /// been signed into yet is still a real thing the picker can show.
    pub fn create(&self, provider: &str, name: &str) -> Result<Profile, String> {
        if variable(provider).is_none() {
            return Err(format!("{provider} has no account to switch"));
        }
        let name = name.trim();
        if name.is_empty() {
            return Err("a profile needs a name".to_string());
        }
        let _index = index_lock();
        let mut index = self.read_index();
        if index
            .profiles
            .iter()
            .any(|stored| stored.provider == provider && stored.name.eq_ignore_ascii_case(name))
        {
            return Err(format!("there is already a {provider} profile called {name}"));
        }
        let id = self.unique_id(&index, provider, name);
        let directory = self.directory_for(provider, &id);
        create_private_dir(&directory)?;
        index.profiles.push(Stored {
            id: id.clone(),
            provider: provider.to_string(),
            name: name.to_string(),
        });
        self.write_index(&index)?;
        Ok(Profile {
            id,
            provider: provider.to_string(),
            name: name.to_string(),
            system: false,
        })
    }

    /// A readable directory name, because the whole point of a profile is that
    /// somebody can also point the CLI at it manually from a terminal.
    fn unique_id(&self, index: &Index, provider: &str, name: &str) -> String {
        let base = slug(name);
        let taken = |candidate: &str| {
            index
                .profiles
                .iter()
                .any(|stored| stored.provider == provider && stored.id == candidate)
                || self.directory_for(provider, candidate).exists()
        };
        if !taken(&base) {
            return base;
        }
        (2..)
            .map(|suffix| format!("{base}-{suffix}"))
            .find(|candidate| !taken(candidate))
            .expect("an unused suffix always exists")
    }

    pub fn rename(&self, provider: &str, id: &str, name: &str) -> Result<Profile, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("a profile needs a name".to_string());
        }
        if id == SYSTEM {
            return Err("the system profile cannot be renamed".to_string());
        }
        let _index = index_lock();
        let mut index = self.read_index();
        if index.profiles.iter().any(|stored| {
            stored.provider == provider && stored.id != id && stored.name.eq_ignore_ascii_case(name)
        }) {
            return Err(format!("there is already a {provider} profile called {name}"));
        }
        let stored = index
            .profiles
            .iter_mut()
            .find(|stored| stored.provider == provider && stored.id == id)
            .ok_or_else(|| format!("no {provider} profile {id}"))?;
        // The id and its directory stay put: renaming must not move a signed-in
        // account out from under a chat that is already running on it.
        stored.name = name.to_string();
        let renamed = Profile {
            id: id.to_string(),
            provider: provider.to_string(),
            name: name.to_string(),
            system: false,
        };
        self.write_index(&index)?;
        Ok(renamed)
    }

    /// Forget a profile and remove the credentials stored for it.
    pub fn delete(&self, provider: &str, id: &str) -> Result<(), String> {
        if id == SYSTEM {
            return Err("the system profile cannot be deleted".to_string());
        }
        let _index = index_lock();
        let mut index = self.read_index();
        let before = index.profiles.len();
        index
            .profiles
            .retain(|stored| !(stored.provider == provider && stored.id == id));
        if index.profiles.len() == before {
            return Err(format!("no {provider} profile {id}"));
        }
        self.write_index(&index)?;
        // Drop the index entry first. A directory left behind is invisible and
        // harmless; an entry pointing at a directory that is already gone would
        // send a chat to an account that cannot sign in.
        let directory = self.directory_for(provider, id);
        if directory.exists() {
            fs::remove_dir_all(&directory).map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

fn slug(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let mut tidy = String::with_capacity(replaced.len());
    let mut previous_dash = false;
    for character in replaced.trim_matches('-').chars() {
        if character == '-' && previous_dash {
            continue;
        }
        previous_dash = character == '-';
        tidy.push(character);
    }
    if tidy.is_empty() {
        "profile".to_string()
    } else {
        tidy
    }
}

/// A profile directory holds an OAuth token, so it is the user's to read.
fn create_private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_workbench_profiles_keep_every_account_made_at_once() {
        // Twenty at once through the same index: before the lock, the later
        // writes were of copies read before the earlier ones landed, and
        // accounts the call had already answered for were gone (bw-6ecp.18).
        let root = tempfile::tempdir().unwrap();
        let made = std::sync::Arc::new(profiles(root.path()));
        let hands: Vec<_> = (0..20)
            .map(|n| {
                let made = std::sync::Arc::clone(&made);
                std::thread::spawn(move || made.create("claude", &format!("Account {n}")).unwrap())
            })
            .collect();
        let ids: Vec<String> = hands
            .into_iter()
            .map(|hand| hand.join().unwrap().id)
            .collect();
        let listed: Vec<String> = made.list("claude").into_iter().map(|p| p.id).collect();
        for id in &ids {
            assert!(listed.contains(id), "{id} was answered for and then lost");
        }
    }

    fn profiles(root: &Path) -> Profiles {
        Profiles::new(
            root.join("profiles"),
            root.join("system-claude"),
            root.join("system-codex"),
        )
    }

    #[test]
    fn a_provider_starts_with_only_its_system_profile() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        for provider in ["claude", "codex"] {
            let listed = profiles.list(provider);
            assert_eq!(listed.len(), 1, "{provider}");
            assert_eq!(listed[0].id, SYSTEM);
            assert!(listed[0].system);
        }
    }

    #[test]
    fn a_provider_with_no_hosted_account_has_no_profiles() {
        let root = tempfile::tempdir().unwrap();
        assert!(profiles(root.path()).list("local").is_empty());
        assert!(variable("local").is_none());
        assert!(profiles(root.path()).create("local", "Work").is_err());
    }

    #[test]
    fn creating_makes_a_private_directory_and_lists_it() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        for provider in ["claude", "codex"] {
            let made = profiles.create(provider, "Work").unwrap();
            assert_eq!(made.id, "work");
            assert!(!made.system);

            let directory = profiles.directory(provider, &made.id).unwrap();
            assert!(directory.is_dir());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(&directory).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o700, "{provider}");
            }

            let listed = profiles.list(provider);
            assert_eq!(listed.len(), 2, "{provider}");
            assert_eq!(listed[0].id, SYSTEM, "system profile comes first");
            assert_eq!(listed[1], made);
        }
    }

    #[test]
    fn a_profile_is_private_to_its_provider() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        profiles.create("claude", "Work").unwrap();
        assert_eq!(profiles.list("codex").len(), 1);
        assert!(profiles.directory("codex", "work").is_err());
    }

    #[test]
    fn the_system_profile_is_the_directory_the_server_booted_with() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        assert_eq!(
            profiles.directory("claude", SYSTEM).unwrap(),
            root.path().join("system-claude")
        );
        assert_eq!(
            profiles.directory("codex", SYSTEM).unwrap(),
            root.path().join("system-codex")
        );
    }

    #[test]
    fn two_profiles_with_one_name_are_refused_but_similar_names_get_their_own_directory() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        profiles.create("claude", "Work").unwrap();
        assert!(profiles.create("claude", "work").is_err());
        assert_eq!(profiles.create("claude", "Work!").unwrap().id, "work-2");
    }

    #[test]
    fn renaming_keeps_the_directory_so_a_running_chat_keeps_its_account() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        let made = profiles.create("claude", "Work").unwrap();
        let before = profiles.directory("claude", &made.id).unwrap();

        let renamed = profiles.rename("claude", &made.id, "Day job").unwrap();
        assert_eq!(renamed.name, "Day job");
        assert_eq!(renamed.id, made.id);
        assert_eq!(profiles.directory("claude", &made.id).unwrap(), before);
        assert_eq!(profiles.list("claude")[1].name, "Day job");
    }

    #[test]
    fn deleting_forgets_the_profile_and_its_credentials() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        let made = profiles.create("codex", "Personal").unwrap();
        let directory = profiles.directory("codex", &made.id).unwrap();
        fs::write(directory.join("auth.json"), b"{}").unwrap();

        profiles.delete("codex", &made.id).unwrap();
        assert!(!directory.exists());
        assert_eq!(profiles.list("codex").len(), 1);
        assert!(profiles.directory("codex", &made.id).is_err());
    }

    #[test]
    fn the_system_profile_cannot_be_renamed_or_deleted() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        assert!(profiles.rename("claude", SYSTEM, "Mine").is_err());
        assert!(profiles.delete("claude", SYSTEM).is_err());
        assert_eq!(profiles.list("claude").len(), 1);
    }

    /// A deleted profile must not send a chat to the user's own account.
    ///
    /// `directory` refuses an unregistered profile, which is right for a
    /// spawn: a chat pinned to a work login must not start spending the
    /// personal one. A read cannot refuse, so it answers a path that is simply
    /// not there — empty history rather than somebody else's.
    #[test]
    fn a_read_never_falls_back_to_the_owners_own_account() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        let made = profiles.create("claude", "Work").unwrap();
        let account = profiles.chat_dir("claude", Some(&made.id));
        assert_eq!(account, profiles.directory("claude", &made.id).unwrap());

        profiles.delete("claude", &made.id).unwrap();
        assert!(profiles.directory("claude", &made.id).is_err());
        assert_eq!(
            profiles.chat_dir("claude", Some(&made.id)),
            account,
            "still its own directory, which no longer exists"
        );
        assert_ne!(
            profiles.chat_dir("claude", Some(&made.id)),
            root.path().join("system-claude")
        );
    }

    #[test]
    fn a_chat_with_no_profile_reads_the_directory_the_server_booted_with() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        for (provider, expected) in [("claude", "system-claude"), ("codex", "system-codex")] {
            assert_eq!(
                profiles.chat_dir(provider, None),
                root.path().join(expected),
                "{provider}"
            );
            assert_eq!(
                profiles.chat_dir(provider, Some(SYSTEM)),
                root.path().join(expected),
                "{provider} named explicitly"
            );
        }
    }

    /// What the app-wide scans walk.
    ///
    /// Plan usage, the holds scan, the watch on the record directories and the
    /// provider's own session list each used to read one directory and so
    /// answered for one account. They walk this instead, and it has to hold
    /// the system account's own directory as a path — unlike the sign-in path,
    /// which must leave it unnamed (bw-5ihw.8).
    #[test]
    fn every_account_of_a_provider_is_somewhere_to_look() {
        let root = tempfile::tempdir().unwrap();
        let made = profiles(root.path()).create("claude", "Work").unwrap();
        let walked = profiles(root.path()).everywhere("claude");

        assert_eq!(walked.len(), 2);
        assert_eq!(walked[0].0, SYSTEM);
        assert_eq!(walked[0].1, root.path().join("system-claude"));
        assert_eq!(walked[1].0, made.id);
        assert!(walked[1].1.is_dir());

        // A provider with no relocatable account has nowhere of its own to look,
        // which is what leaves the boot directory standing for it.
        assert!(profiles(root.path()).everywhere("local").is_empty());
    }

    #[test]
    fn profiles_survive_a_restart() {
        let root = tempfile::tempdir().unwrap();
        let made = profiles(root.path()).create("claude", "Work").unwrap();
        let reopened = profiles(root.path());
        assert_eq!(reopened.list("claude")[1], made);
        assert!(reopened.directory("claude", &made.id).unwrap().is_dir());
    }
}

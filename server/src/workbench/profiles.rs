//! Per-provider account profiles.
//!
//! A provider's program keeps its whole identity in one folder: the token that
//! says who you are lives in it. Pointing a started program at another folder
//! is therefore the whole of switching account, and two folders mean two
//! accounts signed in at the same time rather than one person logging out and
//! back in between a work chat and a personal one.
//!
//! A profile belongs to exactly one provider. Somebody with two accounts of
//! one provider and one of another should not have to invent a pairing between
//! them, so there is no profile that spans providers.
//!
//! Every provider also has a *system* profile, which is not stored here: it is
//! the folder its program uses by itself, as the server resolved it at boot.
//! That is the account the user already signed into from a terminal, so a
//! fresh install has a working profile without being asked to create one.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde_json::Value;

use super::provider_defaults::{atomic_write, OwnerSettings, ProviderDefaultFiles, ProviderDefaults};
use crate::provider_cli::capabilities::Defaults;
use crate::provider_cli::account::Added;
use crate::provider_cli::{self, Account, CliAdapter, ProviderId, SystemFolders};

/// The id of the profile backed by the folder the program uses by itself.
pub const SYSTEM: &str = "system";

/// What is kept of each account beside its folder, one file for each kind: its
/// plan, and the default permission mode its provider could not keep.
const PLANS: &str = "plans.json";
const MODES: &str = "modes.json";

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

fn adapter(provider: &str) -> Result<&'static dyn CliAdapter, String> {
    Ok(provider_cli::find(&ProviderId::stored(provider))?)
}

/// The folder a provider's CLI runs in for an account-wide command. Never the
/// home folder: from there a program reads the system account's own settings a
/// second time as the folder's project settings, which can switch off a plugin
/// the account itself has on. An empty folder of the app's own has no project
/// settings at all.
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
/// session but no registry handle. `system` holds the folders the server
/// booted with, which are what a chat on the system profile answers.
pub fn chat_dir(provider: &str, profile: Option<&str>, system: &SystemFolders) -> PathBuf {
    let root = crate::identity::data_dir().unwrap_or_default().join("profiles");
    Profiles::new(root, system.clone()).chat_dir(provider, profile)
}

/// The registry as the running app sees it, for the spawn path, which has no
/// registry handle of its own.
pub fn ambient() -> Option<Profiles> {
    let base = directories::BaseDirs::new()?;
    Some(Profiles::new(
        crate::identity::data_dir()?.join("profiles"),
        provider_cli::system_folders(base.home_dir()),
    ))
}

/// The account a chat runs as, for the spawn path. The system account needs
/// nothing of Atelier's own.
pub fn account(provider: &str, profile: Option<&str>) -> Result<Account, String> {
    if profile.is_none_or(|id| id == SYSTEM) {
        return Ok(Account::System);
    }
    ambient().ok_or("The folder that holds the accounts could not be found.")?.account(provider, profile)
}

/// The plan kept for an account, whose provider named it when a conversation
/// opened.
pub fn plan(cli: &dyn CliAdapter, account: &Account) -> Option<String> {
    ambient()?.plan(cli.about().id, account)
}

/// Keep the plan of an account, or forget it once it is signed out.
pub fn keep_plan(cli: &dyn CliAdapter, account: &Account, plan: Option<&str>) {
    if let Some(Err(why)) = ambient().map(|profiles| profiles.keep_plan(cli.about().id, account, plan)) {
        tracing::warn!("Couldn't save the plan of an account: {why}");
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    #[serde(alias = "brand")]
    pub provider: String,
    pub name: String,
    /// True for the boot-time directory, which cannot be deleted because the
    /// app does not own it. Its name is a label stored in the index; the folder
    /// itself never moves.
    pub system: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Index {
    #[serde(default)]
    profiles: Vec<Stored>,
    /// Custom names for providers' system accounts, by provider. The folder is
    /// still the one the provider uses by itself; only the label changes.
    #[serde(default, rename = "systemNames", skip_serializing_if = "BTreeMap::is_empty")]
    system_names: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    id: String,
    #[serde(alias = "brand")]
    provider: String,
    name: String,
    /// Who signed in to it here, for a provider that is asked again before
    /// every start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signed_in_as: Option<String>,
}

/// The registry of account profiles and the directories behind them.
#[derive(Clone, Debug)]
pub struct Profiles {
    root: PathBuf,
    system: SystemFolders,
}

impl Profiles {
    /// `root` is where created profiles live; `system` holds the system
    /// profile of each provider.
    pub fn new(root: PathBuf, system: SystemFolders) -> Self {
        Self { root, system }
    }

    fn index_path(&self) -> PathBuf {
        self.root.join("profiles.json")
    }

    /// No index means no profiles have been created. One that is there and
    /// cannot be read is an error: written over, it would lose every account.
    fn read_index(&self) -> Result<Index, String> {
        let unreadable = |error: &dyn std::fmt::Display| format!("Couldn't load the list of accounts: {error}");
        match fs::read(self.index_path()) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| unreadable(&error)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Index::default()),
            Err(error) => Err(unreadable(&error)),
        }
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
    /// accounts answers with nothing, which is what hides the profile picker
    /// for it. An index that cannot be read leaves the system profile, which
    /// still works; a chat on another one is refused with the reason.
    pub fn list(&self, provider: &str) -> Vec<Profile> {
        let Some(mut system) = self.system_profile(provider) else {
            return Vec::new();
        };
        let index = self.read_index().unwrap_or_default();
        if let Some(name) = index.system_names.get(provider) {
            system.name = name.clone();
        }
        let mut profiles = vec![system];
        profiles.extend(index.profiles.into_iter().filter_map(|stored| {
            (stored.provider == provider).then_some(Profile {
                id: stored.id,
                provider: stored.provider,
                name: stored.name,
                system: false,
            })
        }));
        profiles
    }

    /// The account a program is started on. One that was deleted, or cannot be
    /// read, is an error: started on the system account instead, a chat pinned
    /// to a work login would quietly spend the personal one.
    pub fn account(&self, provider: &str, profile: Option<&str>) -> Result<Account, String> {
        let Some(id) = profile.filter(|id| *id != SYSTEM) else {
            return Ok(Account::System);
        };
        let cli = adapter(provider)?;
        let stored = self
            .read_index()?
            .profiles
            .into_iter()
            .find(|stored| stored.id == id && stored.provider == provider)
            .ok_or_else(|| missing(cli, id))?;
        Ok(Account::Added(Added {
            folder: self.directory_for(provider, id),
            id: stored.id,
            name: stored.name,
            person: stored.signed_in_as,
        }))
    }

    /// Whether an added account is gone, and what its folder held with it.
    pub fn removed(&self, provider: &str, profile: Option<&str>) -> bool {
        profile.is_some_and(|id| id != SYSTEM && !self.directory_for(provider, id).exists())
    }

    /// Keep who signed in to an added account, to compare before every start.
    pub fn keep_person(&self, provider: &str, id: &str, person: Option<&str>) -> Result<(), String> {
        let _index = index_lock();
        let mut index = self.read_index()?;
        let Some(stored) = index.profiles.iter_mut().find(|stored| stored.id == id && stored.provider == provider) else {
            return Ok(());
        };
        if stored.signed_in_as.as_deref() == person {
            return Ok(());
        }
        stored.signed_in_as = person.map(str::to_string);
        self.write_index(&index)
    }

    fn all_kept(&self, file: &str) -> BTreeMap<String, String> {
        fs::read(self.root.join(file)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    fn kept(&self, file: &str, provider: &str, id: &str) -> Option<String> {
        self.all_kept(file).remove(&format!("{provider}/{id}"))
    }

    /// Called with the index locked.
    fn keep(&self, file: &str, provider: &str, id: &str, value: Option<&str>) -> Result<(), String> {
        let mut all = self.all_kept(file);
        let key = format!("{provider}/{id}");
        if all.get(&key).map(String::as_str) == value {
            return Ok(());
        }
        match value {
            Some(value) => all.insert(key, value.to_string()),
            None => all.remove(&key),
        };
        let bytes = serde_json::to_vec_pretty(&all).map_err(|error| error.to_string())?;
        atomic_write(&self.root.join(file), &bytes)
    }

    fn plan(&self, provider: &str, account: &Account) -> Option<String> {
        self.kept(PLANS, provider, account.id())
    }

    fn keep_plan(&self, provider: &str, account: &Account, plan: Option<&str>) -> Result<(), String> {
        let _index = index_lock();
        self.keep(PLANS, provider, account.id(), plan)
    }

    /// The default mode Atelier keeps for an account (`Defaults::mode_is_for_every_chat`).
    fn kept_mode(&self, defaults: &dyn Defaults, provider: &str, profile: Option<&str>) -> Option<String> {
        self.kept(MODES, provider, profile.unwrap_or(SYSTEM)).filter(|mode| defaults.mode_is_for_every_chat(mode))
    }

    /// The model, effort and permission mode saved as an account's defaults.
    pub fn defaults(&self, provider: &str, profile: Option<&str>) -> Result<ProviderDefaults, String> {
        let kept = self.kept_mode(adapter(provider)?.defaults().or_refuse()?, provider, profile);
        let saved = self.default_files(provider, profile).read(provider)?;
        Ok(ProviderDefaults { permission_mode: kept.or(saved.permission_mode), ..saved })
    }

    /// Save one default of an account. `None` leaves it to the provider again.
    /// `models` are the rows of the account's model list.
    pub fn save_default(&self, provider: &str, profile: Option<&str>, kind: &str, value: Option<&str>, models: &[Value]) -> Result<ProviderDefaults, String> {
        let defaults = adapter(provider)?.defaults().or_refuse()?;
        let kept = value.filter(|mode| kind == "permission" && defaults.mode_is_for_every_chat(mode));
        let files = self.default_files(provider, profile);
        match value {
            Some(_) if kept.is_some() => {}
            Some(value) => drop(files.write(provider, kind, value, models)?),
            None => drop(files.clear(provider, kind, models)?),
        }
        if kind == "permission" {
            let _index = index_lock();
            self.keep(MODES, provider, profile.unwrap_or(SYSTEM), kept)?;
        }
        self.defaults(provider, profile)
    }

    /// What a new chat on an account starts with in a project, for a provider
    /// that has defaults.
    pub fn for_chat(&self, provider: &str, profile: Option<&str>, project: &Path) -> Option<OwnerSettings> {
        let defaults = adapter(provider).ok()?.defaults().yes()?;
        let saved = defaults.for_chat(&self.chat_dir(provider, profile), project);
        Some(OwnerSettings { permission_mode: self.kept_mode(defaults, provider, profile).or(saved.permission_mode), ..saved })
    }

    fn directory_for(&self, provider: &str, id: &str) -> PathBuf {
        self.root.join(provider).join(id)
    }

    /// Where one chat's account lives, whether or not the profile is still
    /// registered.
    ///
    /// Deliberately not `account`: a read must never fall back to the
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
    /// the folder separately, and a chat on a named account showed the
    /// star from that account's folder and then started on the computer's
    /// own, so nothing starred there ever reached a new chat.
    fn default_files(&self, provider: &str, profile: Option<&str>) -> ProviderDefaultFiles {
        ProviderDefaultFiles::in_directory(&self.chat_dir(provider, profile))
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
    /// a started program, which is told nothing for it and finds its own.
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
        let cli = adapter(provider)?;
        cli.accounts().or_refuse()?.several().or_refuse()?;
        let name = name.trim();
        if name.is_empty() {
            return Err("a profile needs a name".to_string());
        }
        let _index = index_lock();
        let mut index = self.read_index()?;
        if name_taken(&index, provider, None, name) {
            return Err(already(cli, name));
        }
        let id = self.unique_id(&index, provider, name);
        let directory = self.directory_for(provider, &id);
        create_private_dir(&directory)?;
        // A removed account may have had this id.
        for file in [PLANS, MODES] {
            self.keep(file, provider, &id, None)?;
        }
        index.profiles.push(Stored {
            id: id.clone(),
            provider: provider.to_string(),
            name: name.to_string(),
            signed_in_as: None,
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
        let cli = adapter(provider)?;
        let _index = index_lock();
        let mut index = self.read_index()?;
        if name_taken(&index, provider, Some(id), name) {
            return Err(already(cli, name));
        }
        if id == SYSTEM {
            if !self.system.contains_key(provider) {
                return Err(missing(cli, SYSTEM));
            }
            if name == "System" {
                index.system_names.remove(provider);
            } else {
                index.system_names.insert(provider.to_string(), name.to_string());
            }
            self.write_index(&index)?;
            return Ok(Profile {
                id: SYSTEM.to_string(),
                provider: provider.to_string(),
                name: name.to_string(),
                system: true,
            });
        }
        let stored = index
            .profiles
            .iter_mut()
            .find(|stored| stored.provider == provider && stored.id == id)
            .ok_or_else(|| missing(cli, id))?;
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
        let cli = adapter(provider)?;
        let _index = index_lock();
        let mut index = self.read_index()?;
        let before = index.profiles.len();
        index
            .profiles
            .retain(|stored| !(stored.provider == provider && stored.id == id));
        if index.profiles.len() == before {
            return Err(missing(cli, id));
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

fn already(cli: &dyn CliAdapter, name: &str) -> String {
    format!("There is already a {} account called \"{name}\".", cli.about().name)
}

fn missing(cli: &dyn CliAdapter, id: &str) -> String {
    format!("The {} account \"{id}\" is not in Atelier any more.", cli.about().name)
}

/// Whether an account of `provider` already uses `name`, ignoring the account
/// `except` (so it can keep or change its own name).
fn name_taken(index: &Index, provider: &str, except: Option<&str>, name: &str) -> bool {
    index.profiles.iter().any(|stored| {
        stored.provider == provider
            && except != Some(stored.id.as_str())
            && stored.name.eq_ignore_ascii_case(name)
    }) || (except != Some(SYSTEM)
        && index.system_names.get(provider).is_some_and(|one| one.eq_ignore_ascii_case(name)))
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
            SystemFolders::from([("claude", root.join("system-claude")), ("codex", root.join("system-codex"))]),
        )
    }

    /// The folder a program started on this account is pointed at.
    fn folder(profiles: &Profiles, provider: &str, id: &str) -> Result<PathBuf, String> {
        match profiles.account(provider, Some(id))? {
            Account::Added(added) => Ok(added.folder),
            Account::System => Err("the system account is not pointed at".into()),
        }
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

            let directory = folder(&profiles, provider, &made.id).unwrap();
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
        assert!(folder(&profiles, "codex", "work").is_err());
    }

    /// A program on the system account is told nothing, and what is read of it
    /// is read where the server found it at boot.
    #[test]
    fn the_system_profile_is_the_directory_the_server_booted_with() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        for (provider, expected) in [("claude", "system-claude"), ("codex", "system-codex")] {
            for named in [None, Some(SYSTEM)] {
                assert_eq!(profiles.account(provider, named), Ok(Account::System), "{provider}");
                assert_eq!(profiles.chat_dir(provider, named), root.path().join(expected), "{provider}");
            }
        }
    }

    /// An index that cannot be read names accounts nobody can list. Starting a
    /// chat on one is refused with the reason, and nothing writes over it.
    #[test]
    fn accounts_that_cannot_be_read_are_refused_and_never_written_over() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        profiles.create("claude", "Work").unwrap();
        fs::write(profiles.index_path(), b"{\"profiles\": [").unwrap();

        let refused = profiles.account("claude", Some("work")).unwrap_err();
        assert!(refused.starts_with("Couldn't load the list of accounts"), "{refused}");
        assert!(profiles.create("claude", "Home").is_err());
        assert!(profiles.rename("claude", "work", "Day job").is_err());
        assert!(profiles.delete("claude", "work").is_err());
        assert_eq!(fs::read(profiles.index_path()).unwrap(), b"{\"profiles\": [");
        assert_eq!(profiles.account("claude", None), Ok(Account::System), "the system account needs no list");
    }

    #[test]
    fn who_signed_in_is_kept_beside_the_account() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        let made = profiles.create("claude", "Work").unwrap();
        let person = || match profiles.account("claude", Some(&made.id)).unwrap() {
            Account::Added(added) => added.person,
            Account::System => panic!("an added account became the system one"),
        };
        assert_eq!(person(), None);
        profiles.keep_person("claude", &made.id, Some("someone@example.com")).unwrap();
        assert_eq!(person().as_deref(), Some("someone@example.com"));
        profiles.rename("claude", &made.id, "Day job").unwrap();
        assert_eq!(person().as_deref(), Some("someone@example.com"), "a new name does not sign anybody out");
    }

    #[test]
    fn a_plan_is_kept_for_its_own_account_until_it_is_signed_out() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        let made = profiles.create("claude", "Work").unwrap();
        let work = profiles.account("claude", Some(&made.id)).unwrap();
        profiles.keep_plan("claude", &work, Some("Pro")).unwrap();
        assert_eq!((profiles.plan("claude", &work).as_deref(), profiles.plan("claude", &Account::System)), (Some("Pro"), None));
        profiles.keep_plan("claude", &work, None).unwrap();
        assert_eq!(profiles.plan("claude", &work), None);
    }

    #[test]
    fn a_new_account_with_the_id_of_a_removed_one_starts_without_its_plan() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        let made = profiles.create("claude", "Work").unwrap();
        let work = profiles.account("claude", Some(&made.id)).unwrap();
        profiles.keep_plan("claude", &work, Some("Pro")).unwrap();
        profiles.delete("claude", &made.id).unwrap();
        assert_eq!(profiles.create("claude", "Work").unwrap().id, made.id);
        assert_eq!(profiles.plan("claude", &work), None);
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
        let before = folder(&profiles, "claude", &made.id).unwrap();

        let renamed = profiles.rename("claude", &made.id, "Day job").unwrap();
        assert_eq!(renamed.name, "Day job");
        assert_eq!(renamed.id, made.id);
        assert_eq!(folder(&profiles, "claude", &made.id).unwrap(), before);
        assert_eq!(profiles.list("claude")[1].name, "Day job");
    }

    #[test]
    fn deleting_forgets_the_profile_and_its_credentials() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        let made = profiles.create("codex", "Personal").unwrap();
        let directory = folder(&profiles, "codex", &made.id).unwrap();
        fs::write(directory.join("auth.json"), b"{}").unwrap();

        profiles.delete("codex", &made.id).unwrap();
        assert!(!directory.exists());
        assert_eq!(profiles.list("codex").len(), 1);
        assert!(folder(&profiles, "codex", &made.id).is_err());
    }

    #[test]
    fn the_system_profile_can_be_renamed_but_not_deleted() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        let renamed = profiles.rename("claude", SYSTEM, "Mine").unwrap();
        assert_eq!((renamed.id.as_str(), renamed.name.as_str(), renamed.system), (SYSTEM, "Mine", true));
        assert_eq!(profiles.list("claude")[0].name, "Mine");
        assert!(profiles.delete("claude", SYSTEM).is_err());
        assert_eq!(profiles.list("claude").len(), 1);
    }

    /// A deleted profile must not send a chat to the user's own account.
    ///
    /// `account` refuses an unregistered profile, which is right for a
    /// spawn: a chat pinned to a work login must not start spending the
    /// personal one. A read cannot refuse, so it answers a path that is simply
    /// not there — empty history rather than somebody else's.
    #[test]
    fn a_read_never_falls_back_to_the_owners_own_account() {
        let root = tempfile::tempdir().unwrap();
        let profiles = profiles(root.path());
        let made = profiles.create("claude", "Work").unwrap();
        let account = profiles.chat_dir("claude", Some(&made.id));
        assert_eq!(account, folder(&profiles, "claude", &made.id).unwrap());

        profiles.delete("claude", &made.id).unwrap();
        assert!(folder(&profiles, "claude", &made.id).is_err());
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
        assert!(folder(&reopened, "claude", &made.id).unwrap().is_dir());
    }
}

//! Enables and disables Sift, and deletes its data.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::{watch, Notify};
use tokio::task::JoinSet;

use super::clock::Clock;
use super::downloads::{self, Downloads, Item};
use super::routes::Refused;
use super::sources::{limiter::Limiter, Site};
use super::store::Store;
use super::web::Web;
use super::{ai, english, player, settings, speech, streams, translation, videos, Sift};
use crate::db::Database;
use crate::routes::workbench::WorkbenchState;
use crate::workbench::tasks;

/// This file exists in Sift's folder while it is enabled. The guide of
/// `atelier sift` is offered to chats for as long.
const ENABLED: &str = "enabled";
/// How long disabling waits for what is still running.
const ENDING: Duration = Duration::from_secs(4);

pub struct Switch {
    database: Arc<Database>,
    workbench: WorkbenchState,
    /// Atelier's data folder.
    data: PathBuf,
    /// Locked while Sift is being enabled, disabled or deleted.
    changing: Arc<tokio::sync::Mutex<()>>,
    running: RwLock<Option<Arc<Sift>>>,
    /// Why it could not be started.
    failed: Mutex<Option<String>>,
    list: Mutex<Option<Vec<Item>>>,
}

impl Switch {
    /// Sift as the user left it: it is started when it was enabled.
    pub fn new(database: Arc<Database>, workbench: WorkbenchState, data: PathBuf) -> Arc<Self> {
        let switch = Arc::new(Self {
            database, workbench, data,
            changing: Arc::default(),
            running: RwLock::new(None),
            failed: Mutex::new(None),
            list: Mutex::new(None),
        });
        if switch.enabled() {
            // Locked before the first request can ask for Sift.
            let changing = switch.changing.clone().try_lock_owned();
            let switch = switch.clone();
            tokio::spawn(async move {
                let _changing = changing;
                if let Err(error) = switch.start() {
                    tracing::error!("Sift could not be started: {error}");
                }
                switch.report().await;
            });
        }
        switch
    }

    fn enabled(&self) -> bool {
        self.folder().join(ENABLED).exists()
    }

    fn remember(&self, enabled: bool) -> std::io::Result<()> {
        let file = self.folder().join(ENABLED);
        if enabled {
            std::fs::create_dir_all(self.folder())?;
            return std::fs::write(file, "");
        }
        match std::fs::remove_file(file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    pub(super) fn running(&self) -> Option<Arc<Sift>> {
        self.running.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Sift while it is enabled. What is asked while it starts waits for it.
    pub(super) async fn started(&self) -> Option<Arc<Sift>> {
        if self.running().is_none() && self.enabled() {
            let _changing = self.changing.lock().await;
        }
        self.running()
    }

    fn folder(&self) -> PathBuf {
        self.data.join("sift")
    }

    fn chats(&self) -> PathBuf {
        self.folder().join("chats")
    }

    /// The project that holds the chats about videos, shown or hidden.
    fn project(&self) -> Option<String> {
        self.database.get_project_by_path(&self.chats().to_string_lossy()).ok().flatten().map(|project| project.id)
    }

    fn start(&self) -> Result<(), String> {
        let started = self.try_start();
        *self.failed.lock().unwrap_or_else(PoisonError::into_inner) = started.as_ref().err().cloned();
        started
    }

    fn try_start(&self) -> Result<(), String> {
        if self.running().is_some() {
            return Ok(());
        }
        let folder = self.folder();
        for folder in [&folder, &folder.join("cache"), &self.chats()] {
            std::fs::create_dir_all(folder).map_err(|error| format!("Sift's folder could not be created: {error}"))?;
        }
        own_only(&folder)?;
        let store = Store::open(&folder)?;
        let settings = settings::Current::open(&store)?;
        let accounts = ai::Accounts::open(&store)?;
        let limiters = Site::ALL.map(|site| Limiter::open(site, &store));
        let project = self.database.show_managed_project("Sift", &self.chats().to_string_lossy()).map_err(|error| error.to_string())?;
        if let Some(folder) = tasks::switch::project_folder(&self.data, &self.chats()) {
            tasks::switch::write(&folder, Some(false))?;
        }
        let sift = Arc::new(Sift {
            store, settings, clock: Clock::new(), web: Web::default(),
            downloads: Downloads::new(&folder),
            limiters, accounts,
            lookups: videos::Lookups::default(), servers: streams::Servers::default(), speech: speech::Speech::default(),
            player: player::Player::default(), translations: translation::Translations::default(), english: english::English::default(),
            turns: AtomicBool::new(false), refreshing: Mutex::new(()),
            database: self.database.clone(), workbench: self.workbench.clone(), project: project.id,
            jobs: Mutex::new(Some(JoinSet::new())),
            ended: watch::Sender::new(false), bell: watch::Sender::new(0),
            changes: AtomicU8::new(0), changed: Notify::new(),
            folder,
        });
        sift.forget_account_copies();
        sift.begin();
        *self.running.write().unwrap_or_else(PoisonError::into_inner) = Some(sift);
        Ok(())
    }

    /// End everything of Sift that runs. Its data stays.
    async fn stop(&self) {
        let Some(sift) = self.running.write().unwrap_or_else(PoisonError::into_inner).take() else { return };
        sift.ended.send_replace(true);
        let jobs = sift.jobs.lock().unwrap_or_else(PoisonError::into_inner).take();
        let ending = async {
            let jobs = async {
                if let Some(mut jobs) = jobs {
                    jobs.shutdown().await;
                }
            };
            let (_, chats) = tokio::join!(jobs, self.workbench.retire_project(&sift.project));
            if let Err(error) = chats {
                tracing::warn!("Sift: its chats could not be ended: {error}");
            }
        };
        if tokio::time::timeout(ENDING, ending).await.is_err() {
            tracing::warn!("Sift: something was still running after {} s", ENDING.as_secs());
        }
        sift.store.close();
        if let Err(error) = self.database.archive_project(&sift.project) {
            tracing::warn!("Sift: its project could not be hidden: {error}");
        }
    }

    pub(super) async fn set(&self, enabled: bool, scoring: Option<Value>) -> Result<(), Refused> {
        let settings = scoring.map(|scoring| json!({"ai": {"scoring": scoring}}));
        if enabled {
            if let Some(reason) = unsupported() {
                return Err(Refused::bad(reason));
            }
            if let Some(settings) = &settings {
                settings::Settings::default().with(settings).map_err(Refused::bad)?;
            }
        }
        let _changing = self.changing.lock().await;
        self.remember(enabled).map_err(|error| format!("The switch could not be saved: {error}"))?;
        let done = if enabled {
            self.start().and_then(|()| match (settings, self.running()) {
                (Some(settings), Some(sift)) => sift.settings.change(&sift.store, &settings).map(drop),
                _ => Ok(()),
            })
        } else {
            self.stop().await;
            Ok(())
        };
        self.report().await;
        Ok(done?)
    }

    /// Tell every page of the app that Sift was enabled, disabled or deleted.
    async fn report(&self) {
        if let Err(error) = self.workbench.database().record_change("sift", "switch".into(), None).await {
            tracing::warn!("Sift: its switch could not be reported: {error}");
        }
    }

    /// What every page asks: whether Sift is enabled, and why it does not run.
    pub(super) fn brief(&self) -> Value {
        json!({"enabled": self.enabled(), "error": *self.failed.lock().unwrap_or_else(PoisonError::into_inner)})
    }

    /// Delete the data, the chats and the project of a disabled Sift.
    pub(super) async fn delete(&self) -> Result<(), Refused> {
        let _changing = self.changing.lock().await;
        if self.enabled() || self.running().is_some() {
            return Err(Refused::conflict("Disable Sift before you delete its data"));
        }
        if let Some(project) = self.project() {
            for chat in self.workbench.database().list_sessions(Some(project.clone())).await? {
                self.workbench.database().delete_session(chat.id).await?;
            }
            self.database.delete_project(&project).map_err(|error| error.to_string())?;
        }
        if let Some(folder) = tasks::switch::project_folder(&self.data, &self.chats()) {
            remove(&folder)?;
        }
        remove(&self.folder())?;
        *self.failed.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.report().await;
        Ok(())
    }

    /// The files of this version, read once.
    async fn list(&self) -> Result<Vec<Item>, String> {
        if let Some(list) = self.list.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            return Ok(list);
        }
        let list = downloads::list(&Web::default()).await?;
        *self.list.lock().unwrap_or_else(PoisonError::into_inner) = Some(list.clone());
        Ok(list)
    }

    /// What the settings show, enabled or not.
    pub(super) async fn state(&self) -> Result<Value, Refused> {
        let folder = self.folder();
        let list = self.list().await?;
        let chats = match self.project() {
            Some(project) => self.workbench.database().list_sessions(Some(project)).await?.len(),
            None => 0,
        };
        let (bytes, download) = tokio::task::spawn_blocking(move || (size(&folder), downloads::size(&list, &folder))).await.map_err(|error| error.to_string())?;
        Ok(json!({
            "enabled": self.enabled(),
            "error": *self.failed.lock().unwrap_or_else(PoisonError::into_inner),
            "unsupported": unsupported(),
            "download": download,
            "data": {"bytes": bytes, "chats": chats},
            "oldApp": old_app().is_some_and(|folder| folder.join("sift.db").is_file()),
            "ai": {"offered": settings::offered(settings::Part::Scoring), "suggested": self.suggested()},
        }))
    }

    /// The agent the enabling dialog shows first: the user's default for new
    /// chats when it can score, else the first that can.
    fn suggested(&self) -> Value {
        let offered = settings::offered(settings::Part::Scoring);
        let chosen = crate::routes::new_chat::default_account(&self.database);
        let named = chosen.as_ref().and_then(|(provider, _)| offered.iter().find(|one| one["provider"] == *provider));
        let mut suggested = named.or(offered.first()).cloned().unwrap_or(Value::Null);
        if let (Some(_), Some((_, Some(profile)))) = (named, chosen) {
            suggested["profile"] = json!(profile);
        }
        suggested
    }
}

/// The folder of the separate app that Sift was before.
pub(super) fn old_app() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|folder| folder.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
    Some(data.join("sift"))
}

/// Why Sift cannot run on this computer.
fn unsupported() -> Option<&'static str> {
    (!cfg!(all(target_os = "linux", target_arch = "x86_64"))).then_some("Sift needs Linux on an x86-64 processor")
}

/// Nobody else on the computer reads what the user watches.
fn own_only(folder: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn remove(folder: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(folder) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(format!("{} could not be deleted: {error}", folder.display())),
        _ => Ok(()),
    }
}

fn size(folder: &Path) -> u64 {
    std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| match entry.metadata() {
        Ok(found) if found.is_dir() => size(&entry.path()),
        Ok(found) => found.len(),
        Err(_) => 0,
    }).sum()
}

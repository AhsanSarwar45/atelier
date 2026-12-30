//! Sift finds videos worth watching, scores them and plays them in the
//! user's language (docs/designs/sift.md).
//!
//! It is disabled by default. While it is, nothing here runs, opens a file or
//! sends a request: only [`Switch`] exists, which answers its settings.

mod accounts;
mod ai;
mod chats;
pub mod cli;
mod clock;
mod creators;
mod downloads;
mod english;
mod evidence;
mod ffmpeg;
mod frames;
mod import;
mod index;
mod jobs;
mod library;
mod notifications;
mod pages;
mod player;
mod playlist;
mod points;
mod process;
mod queue;
mod routes;
mod scoring;
mod search;
mod settings;
mod sound;
mod sources;
mod speech;
mod store;
mod streams;
mod switch;
mod tells;
mod topics;
mod translation;
mod videos;
mod web;

use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures::FutureExt;
use tokio::sync::{watch, Notify};
use tokio::task::JoinSet;

use crate::db::Database;
use crate::routes::workbench::WorkbenchState;
use clock::Clock;
use downloads::Downloads;
use sources::limiter::Limiter;
use sources::Site;
use store::Store;
use web::Web;

pub use routes::routes;
pub use switch::Switch;

/// What a page may have to read again. Each is a bit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum What {
    Status = 1,
    Videos = 2,
    Topics = 4,
    Settings = 8,
}

const CHANGES: [(What, &str); 4] = [(What::Status, "status"), (What::Videos, "videos"), (What::Topics, "topics"), (What::Settings, "settings")];

/// Sift while it is enabled. Everything that runs for it runs in `jobs`, so
/// that disabling it ends all of it.
pub struct Sift {
    folder: PathBuf,
    store: Store,
    clock: Clock,
    web: Web,
    settings: settings::Current,
    downloads: Downloads,
    limiters: [Limiter; Site::ALL.len()],
    accounts: ai::Accounts,
    lookups: videos::Lookups,
    servers: streams::Servers,
    player: player::Player,
    translations: translation::Translations,
    english: english::English,
    speech: speech::Speech,
    /// Whether a new video or an older one without checked claims is next.
    turns: AtomicBool,
    /// Locked while the points are counted again.
    refreshing: Mutex<()>,
    database: Arc<Database>,
    workbench: WorkbenchState,
    /// The project that holds the chats about videos.
    project: String,
    jobs: Mutex<Option<JoinSet<()>>>,
    /// True once Sift is being disabled, for what is still being sent.
    ended: watch::Sender<bool>,
    /// Rung whenever a job may have something new to do.
    bell: watch::Sender<u64>,
    changes: AtomicU8,
    changed: Notify,
}

impl Sift {
    fn limiter(&self, site: Site) -> &Limiter {
        &self.limiters[site as usize]
    }

    /// Run `work` until it ends or Sift is disabled.
    fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        if let Some(jobs) = self.jobs.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            while jobs.try_join_next().is_some() {}
            jobs.spawn(work);
        }
    }

    /// Run `work` for as long as Sift is enabled. When it panics it is
    /// started again after a while, and the rest goes on.
    fn keep<F: Future<Output = ()> + Send + 'static>(self: &Arc<Self>, name: &'static str, work: impl Fn(Arc<Self>) -> F + Send + 'static) {
        let sift = self.clone();
        self.spawn(async move {
            while AssertUnwindSafe(work(sift.clone())).catch_unwind().await.is_err() {
                tracing::error!("Sift: {name} ended with a panic and starts again");
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        });
    }

    /// The value of `result`. An error is only logged: the work goes on.
    fn report_error<T>(&self, what: &str, result: Result<T, String>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                if error != store::CLOSED {
                    tracing::warn!("Sift: {what}: {error}");
                }
                None
            }
        }
    }

    /// Tell every page of the app that it may have to read something again.
    fn tell(&self, what: What) {
        self.changes.fetch_or(what as u8, Ordering::Relaxed);
        self.changed.notify_one();
    }

    /// Let the jobs look for work.
    fn stir(&self) {
        self.bell.send_modify(|rings| *rings += 1);
    }

    /// Wait for the next ring, or until `seconds` have passed.
    async fn wait(&self, bell: &mut watch::Receiver<u64>, seconds: f64) {
        tokio::select! {
            _ = bell.changed() => {}
            () = self.clock.sleep(seconds) => {}
        }
    }

    /// Report changes to the pages, at most once a second.
    async fn report(self: Arc<Self>) {
        loop {
            self.changed.notified().await;
            let changes = self.changes.swap(0, Ordering::Relaxed);
            for (what, name) in CHANGES {
                if changes & what as u8 != 0 {
                    if let Err(error) = self.workbench.database().record_change("sift", name.into(), None).await {
                        tracing::warn!("Sift: a change could not be reported: {error}");
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn install(self: Arc<Self>) {
        self.downloads.run(&self.web, |what| self.tell(what)).await;
        self.stir();
    }

    /// Start everything that runs while Sift is enabled.
    fn begin(self: &Arc<Self>) {
        self.clear_desks();
        self.report_error("the work of the last run", self.jobs_were_interrupted());
        self.keep("the live connection", Self::report);
        self.keep("the downloads", Self::install);
        self.keep("the updates of yt-dlp", |sift| async move { sources::ytdlp::keep_up_to_date(&sift).await });
        self.keep("the search plans", topics::plan);
        for site in Site::ALL {
            self.keep("the search", move |sift| search::search(sift, site));
        }
        self.keep("the sorting", search::sort);
        self.keep("the scoring", scoring::score);
        self.keep("the user's own criteria", scoring::criteria);
        self.keep("the sound reports", sound::listen);
        self.report_error("the translations of the last run", self.translations_were_interrupted());
        self.keep("the translation", translation::translate);
        self.keep("the speech program", speech::stop_when_idle);
        self.keep("the queue", queue::clean);
    }
}

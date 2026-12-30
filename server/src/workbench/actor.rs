//! One blocking SQLite owner behind asynchronous request channels.
//!
//! `rusqlite::Connection` never enters an Axum request task. The worker assigns
//! event sequence numbers and publishes only committed appends, so replay,
//! per-chat tails and the app-wide watch all observe one monotone order.

use super::live_status::{self, Live};
use super::protocol::{Event, EventKind};
use super::store::{
    Notice, SearchHit, Session, SessionActivity, SessionPage, SessionPatch, Spend, Store, TokenStats,
    TranscriptItemPage,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

type Reply<T> = oneshot::Sender<Result<T, String>>;
type LiveMenus = Arc<Mutex<HashMap<String, Event>>>;
/// One read for the user pool, given that reader's own connection and the
/// menus the provider named live.
type ReadJob = Box<dyn FnOnce(&Store, &LiveMenus) + Send>;

/// Readers beside the one writer. A chat's page, history and search can take
/// seconds on a big chat or a cold disk; on the writer every send, stop and
/// status write queued behind them and the whole app stood still (bw-0xeav.3).
/// SQLite in WAL mode lets these read while the writer writes.
const READERS: usize = 3;

/// The longest the writer spends on one slice of the background fill of
/// older chats' id rows before it looks for a command again.

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreUpdate {
    pub session_id: String,
    pub seq: i64,
    pub event: Event,
    /// First durable sequence in a historical replay committed atomically.
    /// Consumers should refresh or read that range instead of assuming the
    /// representative `event` is the only newly stored row.
    pub batch_from: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SessionUpdate {
    Event(Event),
    ReplayCommitted { from: i64, through: i64 },
}

/// One self-consistent cold-chat read. The watermark and every fact it covers
/// are selected in the same actor turn, so an append can only land wholly
/// before or wholly after the snapshot.
pub struct SnapshotParts {
    pub history: Vec<Event>,
    pub page: TranscriptItemPage,
    pub agents: Vec<serde_json::Value>,
    pub finished_agent_count: usize,
}

/// Maintenance the writer runs as one command: archiving, trimming, reclaiming.
type Maintenance = Box<dyn FnOnce(&mut Store) -> Result<serde_json::Value, String> + Send>;

enum Batch {
    Live,
    Replay,
    MoveProvider { session_id: String, provider: String },
}

enum Command {
    CreateSession(Session, Reply<()>),
    Maintenance(Maintenance, Reply<serde_json::Value>),
    /// Bring a chat's stored items up to date with its log, a run at a time
    /// while the writer has nothing else to do. Sent by an open that found
    /// them behind; nothing waits for it.
    DeleteSession(String, Reply<()>),
    Notices(Reply<HashMap<String, Notice>>),
    MarkTold(String, Reply<()>),
    MarkRead(Vec<(String, String)>, String, Reply<()>),
    MarkAnnounced(String, String, String, Reply<()>),
    ForgetNoticesForProject(String, Reply<usize>),
    GetSession(String, Reply<Option<Session>>),
    SessionByExternalId(String, Reply<Option<Session>>),
    UpdateSession(String, SessionPatch, Option<String>, Reply<()>),
    MarkSpoke(String, String, Reply<()>),
    MarkBegunBy(String, String, Reply<()>),
    CorrectFolders(Vec<(String, String, String)>, Reply<usize>),
    ListSessions(Option<String>, Reply<Vec<Session>>),
    LastModelForProvider(String, Reply<Option<String>>),
    ListRestoreSessions(Option<String>, bool, Vec<std::path::PathBuf>, Reply<Vec<Session>>),
    CloseOpenAsks(Reply<()>),
    SaveAccountHandoff(String, String, Reply<()>),
    SavedAccountHandoff(String, Reply<Option<String>>),
    ClearAccountHandoff(String, Reply<()>),
    SetSessionPage(String, SessionPage, Reply<()>),
    SessionPageOf(String, Reply<Option<SessionPage>>),
    Append(Event, Reply<Option<Event>>),
    AppendIfStateAt(Event, Option<i64>, Reply<Option<Event>>),
    AppendMany(Vec<Event>, Batch, Reply<usize>),
    EventCount(String, Reply<i64>),
    TimelineCount(String, Reply<i64>),
    FollowedTo(String, Reply<Option<i64>>),
    ImportedBy(String, Reply<Option<i64>>),
    MarkImported(String, Reply<()>),
    MoveSession(String, String, Reply<usize>),
    RememberFollowed(String, i64, Reply<()>),
    WasDrivenHere(String, Reply<bool>),
    BeginDriving(String, i64, Reply<()>),
    EndDriving(String, Reply<()>),
    DrivenFrom(String, Reply<Option<i64>>),
    StillDriving(Reply<Vec<String>>),
    SessionStatus(String, Reply<Option<serde_json::Value>>),
    Detached(String, String, bool),
    NoteSummaryRun(String, String, String, i64, Reply<()>),
    SummaryRuns(String, usize, Reply<Vec<i64>>),
    SteeringMenu(String, Reply<serde_json::Value>),
    OfferedMenu(String, Reply<serde_json::Value>),
    OfferCatalogue(String, Option<Event>, Vec<serde_json::Value>, Reply<()>),
    QueueMessage(
        String,
        String,
        String,
        serde_json::Value,
        Option<serde_json::Value>,
        Option<serde_json::Value>,
        String,
        Reply<serde_json::Value>,
    ),
    QueuedMessages(String, Reply<Vec<serde_json::Value>>),
    TakeHeld(String, Option<String>, Reply<Option<serde_json::Value>>),
    ReleaseHeld(String, Reply<()>),
    PutFirst(String, String, Reply<Option<serde_json::Value>>),
    UnpushHeld(String, Reply<Vec<serde_json::Value>>),
    DropHeld(String, String, Reply<Option<serde_json::Value>>),
    ForgetHeld(String, Reply<()>),
    /// A task change (workbench/tasks), run on the writer; it answers through
    /// its own channel because its refusals are not database errors.
    Tasks(String, Box<dyn FnOnce(&Store) + Send>, Reply<()>),
    Shutdown,
}

impl Command {
    /// The name its reads and writes are counted under in the I/O report
    /// (`io_count`), so a busy writer says which command keeps it busy.
    fn name(&self) -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed(match self {
            Command::CreateSession(..) => "chat db: CreateSession",
            Command::Maintenance(..) => "chat db: Maintenance",
            Command::DeleteSession(..) => "chat db: DeleteSession",
            Command::Notices(..) => "chat db: Notices",
            Command::MarkTold(..) => "chat db: MarkTold",
            Command::MarkRead(..) => "chat db: MarkRead",
            Command::MarkAnnounced(..) => "chat db: MarkAnnounced",
            Command::ForgetNoticesForProject(..) => "chat db: ForgetNoticesForProject",
            Command::GetSession(..) => "chat db: GetSession",
            Command::SessionByExternalId(..) => "chat db: SessionByExternalId",
            Command::UpdateSession(..) => "chat db: UpdateSession",
            Command::MarkSpoke(..) => "chat db: MarkSpoke",
            Command::MarkBegunBy(..) => "chat db: MarkBegunBy",
            Command::CorrectFolders(..) => "chat db: CorrectFolders",
            Command::ListSessions(..) => "chat db: ListSessions",
            Command::LastModelForProvider(..) => "chat db: LastModelForProvider",
            Command::ListRestoreSessions(..) => "chat db: ListRestoreSessions",
            Command::CloseOpenAsks(..) => "chat db: CloseOpenAsks",
            Command::SaveAccountHandoff(..) => "chat db: SaveAccountHandoff",
            Command::SavedAccountHandoff(..) => "chat db: SavedAccountHandoff",
            Command::ClearAccountHandoff(..) => "chat db: ClearAccountHandoff",
            Command::SetSessionPage(..) => "chat db: SetSessionPage",
            Command::SessionPageOf(..) => "chat db: SessionPageOf",
            Command::Append(..) => "chat db: Append",
            Command::AppendIfStateAt(..) => "chat db: AppendIfStateAt",
            Command::AppendMany(..) => "chat db: AppendMany",
            Command::EventCount(..) => "chat db: EventCount",
            Command::TimelineCount(..) => "chat db: TimelineCount",
            Command::FollowedTo(..) => "chat db: FollowedTo",
            Command::ImportedBy(..) => "chat db: ImportedBy",
            Command::MarkImported(..) => "chat db: MarkImported",
            Command::MoveSession(..) => "chat db: MoveSession",
            Command::RememberFollowed(..) => "chat db: RememberFollowed",
            Command::WasDrivenHere(..) => "chat db: WasDrivenHere",
            Command::BeginDriving(..) => "chat db: BeginDriving",
            Command::EndDriving(..) => "chat db: EndDriving",
            Command::DrivenFrom(..) => "chat db: DrivenFrom",
            Command::StillDriving(..) => "chat db: StillDriving",
            Command::SessionStatus(..) => "chat db: SessionStatus",
            Command::Detached(..) => "chat db: Detached",
            Command::NoteSummaryRun(..) => "chat db: NoteSummaryRun",
            Command::SummaryRuns(..) => "chat db: SummaryRuns",
            Command::SteeringMenu(..) => "chat db: SteeringMenu",
            Command::OfferedMenu(..) => "chat db: OfferedMenu",
            Command::OfferCatalogue(..) => "chat db: OfferCatalogue",
            Command::QueueMessage(..) => "chat db: QueueMessage",
            Command::QueuedMessages(..) => "chat db: QueuedMessages",
            Command::TakeHeld(..) => "chat db: TakeHeld",
            Command::ReleaseHeld(..) => "chat db: ReleaseHeld",
            Command::PutFirst(..) => "chat db: PutFirst",
            Command::UnpushHeld(..) => "chat db: UnpushHeld",
            Command::DropHeld(..) => "chat db: DropHeld",
            Command::ForgetHeld(..) => "chat db: ForgetHeld",
            Command::Tasks(name, ..) => return name.clone().into(),
            Command::Shutdown => "chat db: Shutdown",
        })
    }
}

struct Owner {
    commands: mpsc::UnboundedSender<Command>,
    worker: Mutex<Option<JoinHandle<()>>>,
    reads: Mutex<Option<std::sync::mpsc::Sender<ReadJob>>>,
    readers: Mutex<Vec<JoinHandle<()>>>,
    #[cfg(test)]
    stopped: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for Owner {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
        if let Some(worker) = self.worker.lock().unwrap().take() {
            let _ = worker.join();
        }
        // With the one sender gone every reader finishes the read it is on
        // and stops.
        self.reads.lock().unwrap().take();
        for reader in self.readers.lock().unwrap().drain(..) {
            let _ = reader.join();
        }
    }
}

/// A chat's agent, for as long as this is kept (`ChatDb::attach`).
pub struct Lease {
    database: ChatDb,
    id: String,
    lease: u64,
}

impl Drop for Lease {
    /// The chat is closed from here on, for every reader. The writer then
    /// tells the windows.
    fn drop(&mut self) {
        let Some(was) = self.database.live.detach(&self.id, self.lease) else { return };
        let id = std::mem::take(&mut self.id);
        let _ = self.database.owner.commands.send(Command::Detached(id, was.state().to_string(), was.seq > 0));
    }
}

#[derive(Clone)]
pub struct ChatDb {
    /// What every chat with an agent is doing now.
    live: Live,
    owner: Arc<Owner>,
    global: broadcast::Sender<StoreUpdate>,
    /// The revision of the last change to anything a window keeps a copy of
    /// (`changes.rs`). A watch holds only the newest value, so a slow reader
    /// can never fall behind it: it just sees a later revision.
    changes: watch::Sender<i64>,
    sessions: Arc<Mutex<HashMap<String, broadcast::Sender<SessionUpdate>>>>,
}

impl ChatDb {
    #[cfg(test)]
    pub(crate) fn fixture(root: &tempfile::TempDir) -> Self {
        Self::open(&Store::fixture_path(root)).unwrap()
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        // Open before starting the thread so migration/open failures are
        // returned to startup instead of becoming a lost worker panic.
        let store = Store::open(path).map_err(|error| error.to_string())?;
        let live = store.live().clone();
        let opening_rev = super::changes::latest(store.connection()).map_err(|error| error.to_string())?;
        let (changes, _) = watch::channel(opening_rev);
        let worker_changes = changes.clone();
        let live_menus: LiveMenus = Default::default();
        let (reads, read_queue) = std::sync::mpsc::channel::<ReadJob>();
        let read_queue = Arc::new(Mutex::new(read_queue));
        let mut readers = Vec::new();
        for index in 0..READERS {
            let reader = Store::open_reader(path, live.clone()).map_err(|error| error.to_string())?;
            let queue = read_queue.clone();
            let menus = live_menus.clone();
            readers.push(
                thread::Builder::new()
                    .name(format!("atelier-chat-read-{index}"))
                    .spawn(move || loop {
                        let job = queue.lock().unwrap().recv();
                        let Ok(job) = job else { break };
                        // A read that panics answers nothing and its caller is
                        // told so; the user stays for the next one.
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            job(&reader, &menus)
                        }));
                    })
                    .map_err(|error| error.to_string())?,
            );
        }
        let worker_menus = live_menus.clone();
        let (commands, receiver) = mpsc::unbounded_channel();
        let (global, _) = broadcast::channel(1024);
        let sessions = Arc::new(Mutex::new(HashMap::new()));
        let worker_global = global.clone();
        let worker_sessions = sessions.clone();
        #[cfg(test)]
        let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        #[cfg(test)]
        let worker_stopped = stopped.clone();
        let worker = thread::Builder::new()
            .name("atelier-chat-db".to_string())
            .spawn(move || {
                run(store, receiver, worker_global, worker_sessions, worker_menus, worker_changes);
                #[cfg(test)]
                worker_stopped.store(true, std::sync::atomic::Ordering::SeqCst);
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            live,
            owner: Arc::new(Owner {
                commands,
                worker: Mutex::new(Some(worker)),
                reads: Mutex::new(Some(reads)),
                readers: Mutex::new(readers),
                #[cfg(test)]
                stopped,
            }),
            global,
            changes,
            sessions,
        })
    }

    /// Run a read on the user pool, never queued behind the writer.
    async fn read<T, W>(&self, work: W) -> Result<T, String>
    where
        T: Send + 'static,
        W: FnOnce(&Store, &LiveMenus) -> rusqlite::Result<T> + Send + 'static,
    {
        let (reply, receive) = oneshot::channel();
        let job: ReadJob = Box::new(move |store, menus| {
            let before = crate::maintenance::thread_bytes();
            let _doing = crate::io_count::doing(&work_name("chat db read", std::any::type_name::<W>()));
            let answer = work(store, menus).map_err(|error| error.to_string());
            name_a_heavy_read(std::any::type_name::<W>(), before);
            let _ = reply.send(answer);
        });
        self.owner
            .reads
            .lock()
            .unwrap()
            .as_ref()
            .ok_or_else(|| "chat database readers stopped".to_string())?
            .send(job)
            .map_err(|_| "chat database readers stopped".to_string())?;
        receive
            .await
            .map_err(|_| "chat database reader stopped before replying".to_string())?
    }

    async fn request<T>(&self, make: impl FnOnce(Reply<T>) -> Command) -> Result<T, String> {
        let (reply, receive) = oneshot::channel();
        self.owner
            .commands
            .send(make(reply))
            .map_err(|_| "chat database worker stopped".to_string())?;
        receive
            .await
            .map_err(|_| "chat database worker stopped before replying".to_string())?
    }

    pub async fn create_session(&self, session: Session) -> Result<(), String> {
        self.request(|reply| Command::CreateSession(session, reply))
            .await
    }

    pub async fn delete_session(&self, id: String) -> Result<(), String> {
        self.request(|reply| Command::DeleteSession(id, reply))
            .await
    }

    /// Run maintenance on the writer, between appends: archiving or restoring a
    /// chat, trimming its output, handing unused pages back (`store/maintenance.rs`).
    pub async fn maintenance(
        &self,
        work: impl FnOnce(&mut Store) -> Result<serde_json::Value, String> + Send + 'static,
    ) -> Result<serde_json::Value, String> {
        self.request(|reply| Command::Maintenance(Box::new(work), reply)).await
    }

    pub async fn get_session(&self, id: String) -> Result<Option<Session>, String> {
        self.request(|reply| Command::GetSession(id, reply)).await
    }

    /// Change tasks on the writer, between appends (workbench/tasks).
    pub async fn write_tasks<T: Send + 'static, W>(&self, work: W) -> Result<T, String>
    where
        W: FnOnce(&Store) -> T + Send + 'static,
    {
        let (sender, receiver) = oneshot::channel();
        let name = work_name("chat db write", std::any::type_name::<W>());
        self.request(|reply| {
            Command::Tasks(
                name,
                Box::new(move |store| {
                    let _ = sender.send(work(store));
                }),
                reply,
            )
        })
        .await?;
        receiver
            .await
            .map_err(|_| "the task write stopped before replying".to_string())
    }

    /// Read tasks on the user pool.
    pub async fn read_tasks<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Store) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, String> {
        self.read(move |store, _| work(store)).await
    }

    /// What has already been said about each chat, and to whom.
    pub async fn notices(&self) -> Result<HashMap<String, Notice>, String> {
        self.request(Command::Notices).await
    }

    /// Write down that the user has read these chats, in the states given.
    /// The user knows what the chat last had to say, whatever it was.
    pub async fn mark_told(&self, session_id: String) -> Result<(), String> {
        self.request(|reply| Command::MarkTold(session_id, reply)).await
    }

    pub async fn mark_read(&self, states: Vec<(String, String)>, at: String) -> Result<(), String> {
        self.request(|reply| Command::MarkRead(states, at, reply))
            .await
    }

    /// Forget everything said about every chat in one project, for when the
    /// project is deleted and nothing will announce them again.
    pub async fn forget_notices_for_project(&self, project_id: String) -> Result<usize, String> {
        self.request(|reply| Command::ForgetNoticesForProject(project_id, reply))
            .await
    }

    /// Write down that a device has been told about this chat, in this state.
    pub async fn mark_announced(
        &self,
        session_id: String,
        state: String,
        at: String,
    ) -> Result<(), String> {
        self.request(|reply| Command::MarkAnnounced(session_id, state, at, reply))
            .await
    }

    pub async fn session_by_external_id(
        &self,
        external_id: String,
    ) -> Result<Option<Session>, String> {
        self.request(|reply| Command::SessionByExternalId(external_id, reply))
            .await
    }

    pub async fn update_session(
        &self,
        id: String,
        patch: SessionPatch,
        touch_at: Option<String>,
    ) -> Result<(), String> {
        self.request(|reply| Command::UpdateSession(id, patch, touch_at, reply))
            .await
    }

    pub async fn mark_spoke(&self, id: String, at: String) -> Result<(), String> {
        self.request(|reply| Command::MarkSpoke(id, at, reply))
            .await
    }

    pub async fn correct_folders(&self, found: Vec<(String, String, String)>) -> Result<usize, String> {
        self.request(|reply| Command::CorrectFolders(found, reply))
            .await
    }

    pub async fn mark_begun_by(&self, id: String, who: String) -> Result<(), String> {
        self.request(|reply| Command::MarkBegunBy(id, who, reply))
            .await
    }

    /// The chats in the middle of a turn, by id.
    pub fn active_session_ids(&self) -> Vec<String> {
        self.live.active()
    }

    /// Say that this chat's agent is about to start. While the lease is kept
    /// the chat's status is what the agent last said of it; when it goes, the
    /// chat is closed. Only the holder of the chat's place takes one.
    pub fn attach(&self, session_id: &str) -> Lease {
        Lease { database: self.clone(), id: session_id.to_string(), lease: self.live.attach(session_id) }
    }

    /// The state a chat's running agent last gave, or `None` for a chat
    /// that has no agent.
    pub fn live_state(&self, session_id: &str) -> Option<String> {
        self.live.state(session_id)
    }

    /// Make a chat look as if it had an agent in `state`, for a test.
    #[cfg(test)]
    pub fn pretend(&self, session_id: &str, state: &str) {
        self.live.pretend(session_id, state);
    }

    /// Keep a chat that looks as if its agent were in the state it is made
    /// with, for a test. A `dormant` one has no agent.
    #[cfg(test)]
    pub async fn create_as_it_is(&self, session: Session) {
        let (id, state) = (session.id.clone(), session.state.clone());
        self.create_session(session).await.unwrap();
        if state != "dormant" {
            self.pretend(&id, &state);
        }
    }

    /// The hold a running chat already has, for a test's stand-in agent to let
    /// go. One hold for each chat: the entry goes with the first one dropped.
    #[cfg(test)]
    pub fn lease_of(&self, session_id: &str) -> Option<Lease> {
        let lease = self.live.lease_of(session_id)?;
        Some(Lease { database: self.clone(), id: session_id.to_string(), lease })
    }

    /// A chat's agent says `state`, for a test. It is started if it has to be,
    /// and `dormant` ends it.
    #[cfg(test)]
    pub async fn becomes(&self, session_id: &str, state: &str) {
        if state == "dormant" {
            drop(self.lease_of(session_id));
            // Answered after the writer has told of the agent's end.
            self.session_status(session_id.to_string()).await.unwrap();
            return;
        }
        if !self.live.is_attached(session_id) {
            std::mem::forget(self.attach(session_id));
        }
        let event = serde_json::json!({
            "type": "session.state", "sessionId": session_id, "seq": 0, "at": chrono::Utc::now().to_rfc3339(), "state": state, "label": "",
        });
        self.append(serde_json::from_value(event).unwrap()).await.unwrap();
    }

    pub async fn background_outputs(
        &self,
        session_id: String,
        tool_call_ids: Vec<String>,
    ) -> Result<Vec<(String, String)>, String> {
        // A reader, not the writer: a chat never opened since its ids were
        // first filed pays that one pass here, and sends must not wait on it.
        self.read(move |store, _| {
            store.background_outputs(&session_id, &tool_call_ids)
        })
        .await
    }

    /// The stored chats with these ids, each found by its key, for work that
    /// names a few chats and must not read every chat to find them.
    pub async fn sessions_with_ids(&self, ids: Vec<String>) -> Result<Vec<Session>, String> {
        self.read(move |store, _| {
            let mut found = Vec::new();
            for id in &ids {
                found.extend(store.get_session(id)?);
            }
            Ok(found)
        })
        .await
    }

    pub async fn list_sessions(&self, project_id: Option<String>) -> Result<Vec<Session>, String> {
        self.request(|reply| Command::ListSessions(project_id, reply))
            .await
    }

    pub async fn last_model_for_provider(&self, provider: String) -> Result<Option<String>, String> {
        self.request(|reply| Command::LastModelForProvider(provider, reply))
            .await
    }

    pub async fn list_restore_sessions(
        &self,
        project_id: Option<String>,
        everything: bool,
        others: Vec<std::path::PathBuf>,
    ) -> Result<Vec<Session>, String> {
        self.request(|reply| Command::ListRestoreSessions(project_id, everything, others, reply))
            .await
    }

    pub async fn close_open_asks(&self) -> Result<(), String> {
        self.request(Command::CloseOpenAsks).await
    }

    pub async fn search(&self, query: String, limit: usize) -> Result<Vec<SearchHit>, String> {
        self.read(move |store, _| store.search(&query, limit)).await
    }
    pub async fn account_handoff(&self, id: String) -> Result<String, String> {
        self.read(move |store, _| store.account_handoff(&id)).await
    }
    /// Whether a chat's kept catalogue was told by a CLI build other than the
    /// one installed now.
    pub async fn catalogue_is_stale(&self, session_id: String, current: Option<String>) -> Result<bool, String> {
        self.read(move |store, _| store.catalogue_is_stale(&session_id, current.as_deref())).await
    }
    pub async fn account_lists(&self, provider: String, profile: String, project_path: String) -> Result<Option<(serde_json::Value, Option<String>)>, String> {
        self.read(move |store, _| store.account_lists(&provider, &profile, &project_path)).await
    }
    pub async fn chat_text(&self, id: String) -> Result<String, String> {
        self.read(move |store, _| store.chat_text(&id)).await
    }
    pub async fn linked_item(&self, id: String, link: String) -> Result<Option<(String, String)>, String> {
        self.read(move |store, _| store.linked_item(&id, &link)).await
    }
    pub async fn asks(&self, id: String) -> Result<Vec<String>, String> {
        self.read(move |store, _| store.asks(&id)).await
    }
    pub async fn last_reply(&self, id: String) -> Result<Option<String>, String> {
        self.read(move |store, _| store.last_reply(&id)).await
    }
    pub async fn save_account_handoff(&self, id: String, context: String) -> Result<(), String> {
        self.request(|reply| Command::SaveAccountHandoff(id, context, reply)).await
    }
    pub async fn saved_account_handoff(&self, id: String) -> Result<Option<String>, String> {
        self.request(|reply| Command::SavedAccountHandoff(id, reply)).await
    }
    pub async fn clear_account_handoff(&self, id: String) -> Result<(), String> {
        self.request(|reply| Command::ClearAccountHandoff(id, reply)).await
    }
    pub async fn set_session_page(&self, id: String, page: SessionPage) -> Result<(), String> {
        self.request(|reply| Command::SetSessionPage(id, page, reply)).await
    }
    pub async fn session_page(&self, id: String) -> Result<Option<SessionPage>, String> {
        self.request(|reply| Command::SessionPageOf(id, reply)).await
    }
    pub async fn spend(&self) -> Result<Vec<Spend>, String> {
        self.read(|store, _| store.spend()).await
    }
    /// The tokens every chat on an account used since `since`.
    pub async fn account_tokens(&self, provider: String, profile: Option<String>, since: String) -> Result<i64, String> {
        self.read(move |store, _| store.account_tokens(&provider, profile.as_deref(), &since)).await
    }
    pub async fn tool_details(
        &self,
        session: String,
        tool: String,
    ) -> Result<Option<serde_json::Value>, String> {
        self.read(move |store, _| {
            store.tool_details(&session, &tool)
        })
        .await
    }

    /// Append a provider event after assigning its durable sequence number.
    /// A duplicate provider identity returns `None` and publishes nothing.
    pub async fn append(&self, event: Event) -> Result<Option<Event>, String> {
        self.request(|reply| Command::Append(event, reply)).await
    }

    /// `append`, unless the chat's newest state row is no longer the one at
    /// `expected`: a status worked out from what the chat was then must not
    /// land over a state written since (bw-cnlk9).
    pub async fn append_if_state_at(
        &self,
        event: Event,
        expected: Option<i64>,
    ) -> Result<Option<Event>, String> {
        self.request(|reply| Command::AppendIfStateAt(event, expected, reply))
            .await
    }

    /// Every chat that was ever told to sign in, for the sweep after signing in.
    pub async fn chats_told_to_sign_in(&self) -> Result<Vec<String>, String> {
        self.read(move |store, _| store.chats_told_to_sign_in()).await
    }

    /// Chats started here whose usage limit still stands (`Store::standing_usage_limits`).
    pub async fn standing_usage_limits(&self) -> Result<Vec<super::store::StandingLimit>, String> {
        self.read(move |store, _| store.standing_usage_limits()).await
    }

    /// The chat's notices whose condition still stands (`Store::current_notices`).
    pub async fn current_notices(&self, session_id: String) -> Result<Vec<serde_json::Value>, String> {
        self.read(move |store, _| store.current_notices(&session_id)).await
    }

    /// The seq of the newest status of a chat that has an agent.
    pub fn latest_state_seq(&self, session_id: &str) -> Option<i64> {
        self.live.now(session_id).map(|now| now.seq)
    }

    /// Persist a provider replay in one actor turn and one SQLite commit.
    /// Publication happens only after the whole batch is durable.
    pub async fn append_many(&self, events: Vec<Event>) -> Result<usize, String> {
        self.request(|reply| Command::AppendMany(events, Batch::Live, reply))
            .await
    }

    /// Keep the previous provider's transcript when the chat moves. The new
    /// provider and its import state must be visible together.
    pub(super) async fn move_provider(&self, session: &Session, events: Vec<Event>) -> Result<(), String> {
        let batch = Batch::MoveProvider { session_id: session.id.clone(), provider: session.provider.clone() };
        self.request(|reply| Command::AppendMany(events, batch, reply)).await?;
        Ok(())
    }

    /// Persist a historical provider replay atomically and notify each live
    /// consumer once. The durable range is authoritative; sending thousands
    /// of replay rows through a bounded live channel only creates lag and
    /// repeated snapshots while adding no information.
    pub async fn append_replay(&self, events: Vec<Event>) -> Result<usize, String> {
        self.request(|reply| Command::AppendMany(events, Batch::Replay, reply))
            .await
    }

    /// The seq of the chat's newest event, 0 for a chat with none.
    pub async fn newest_seq(&self, session_id: String) -> Result<i64, String> {
        self.read(move |store, _| store.newest_seq(&session_id)).await
    }

    /// Every event the store accepted for the chat after `since`, as a test
    /// recorded them (`Store::recorded_events`); the app keeps no such list.
    #[cfg(test)]
    pub async fn events_since(&self, session_id: String, since: i64) -> Result<Vec<Event>, String> {
        self.read(move |store, menus| {
            let live = menus.lock().unwrap().get(&session_id).cloned().filter(|menu| {
                menu.fields
                    .get("seq")
                    .and_then(serde_json::Value::as_i64)
                    .is_some_and(|seq| seq > since)
            });
            let events = store.recorded_events(&session_id, since)?;
            Ok(view_with_live_menu(events, live.as_ref()))
        })
        .await
    }

    pub async fn event_count(&self, session_id: String) -> Result<i64, String> {
        self.request(|reply| Command::EventCount(session_id, reply))
            .await
    }
    pub async fn timeline_count(&self, session_id: String) -> Result<i64, String> {
        self.request(|reply| Command::TimelineCount(session_id, reply))
            .await
    }
    pub async fn followed_to(&self, session_id: String) -> Result<Option<i64>, String> {
        self.request(|reply| Command::FollowedTo(session_id, reply))
            .await
    }
    pub async fn imported_by(&self, session_id: String) -> Result<Option<i64>, String> {
        self.request(|reply| Command::ImportedBy(session_id, reply))
            .await
    }
    pub async fn move_session(&self, session_id: String, cwd: String) -> Result<usize, String> {
        self.request(|reply| Command::MoveSession(session_id, cwd, reply)).await
    }

    pub async fn mark_imported(&self, session_id: String) -> Result<(), String> {
        self.request(|reply| Command::MarkImported(session_id, reply))
            .await
    }
    pub async fn remember_followed(&self, session_id: String, at: i64) -> Result<(), String> {
        self.request(|reply| Command::RememberFollowed(session_id, at, reply))
            .await
    }
    pub async fn begin_driving(&self, session_id: String, from: i64) -> Result<(), String> {
        self.request(|reply| Command::BeginDriving(session_id, from, reply))
            .await
    }
    pub async fn end_driving(&self, session_id: String) -> Result<(), String> {
        self.request(|reply| Command::EndDriving(session_id, reply))
            .await
    }
    pub async fn driven_from(&self, session_id: String) -> Result<Option<i64>, String> {
        self.request(|reply| Command::DrivenFrom(session_id, reply))
            .await
    }
    pub async fn still_driving(&self) -> Result<Vec<String>, String> {
        self.request(Command::StillDriving).await
    }
    pub async fn open_questions(&self, session_id: String) -> Result<Vec<serde_json::Value>, String> {
        self.read(move |store, _| store.open_questions(&session_id)).await
    }
    /// Whether the chat's transcript holds the message `message_id`.
    pub async fn has_message(&self, session_id: String, message_id: String) -> Result<bool, String> {
        self.read(move |store, _| store.has_message(&session_id, &message_id)).await
    }
    pub async fn open_approvals(&self, session_id: String) -> Result<Vec<serde_json::Value>, String> {
        self.read(move |store, _| store.open_approvals(&session_id)).await
    }
    pub async fn unfinished_tools(&self, session_id: String) -> Result<Vec<String>, String> {
        self.read(move |store, _| {
            store.unfinished_tools(&session_id)
        })
        .await
    }
    pub async fn was_driven_here(&self, session_id: String) -> Result<bool, String> {
        self.request(|reply| Command::WasDrivenHere(session_id, reply))
            .await
    }
    pub fn session_activity(&self, session_id: &str) -> SessionActivity {
        self.live.now(session_id).map(SessionActivity::from).unwrap_or_default()
    }
    pub async fn session_status(
        &self,
        session_id: String,
    ) -> Result<Option<serde_json::Value>, String> {
        self.request(|reply| Command::SessionStatus(session_id, reply))
            .await
    }
    /// The activity of every chat that has an agent. It is behind every
    /// chat-list snapshot, and reads nothing from the database.
    pub fn session_activities(&self) -> HashMap<String, SessionActivity> {
        self.live.all().into_iter().map(|(id, now)| (id, now.into())).collect()
    }
    pub async fn token_stats(&self, session_id: String) -> Result<TokenStats, String> {
        self.read(move |store, _| store.token_stats(&session_id)).await
    }
    pub async fn note_summary_run(
        &self,
        project: String,
        session_id: String,
        at: String,
        ms: i64,
    ) -> Result<(), String> {
        self.request(|reply| Command::NoteSummaryRun(project, session_id, at, ms, reply))
            .await
    }
    pub async fn summary_runs(&self, project: String, limit: usize) -> Result<Vec<i64>, String> {
        self.request(|reply| Command::SummaryRuns(project, limit, reply))
            .await
    }

    pub async fn view_events(&self, session_id: String) -> Result<Vec<Event>, String> {
        self.read(move |store, menus| {
            let menus = menus.lock().unwrap().clone();
            let events = store.view_events(&session_id)?;
            let live = live_steering_menu(store, &menus, &session_id);
            Ok(view_with_live_menu(events, live.as_ref()))
        })
        .await
    }

    pub async fn steering_menu(&self, session_id: String) -> Result<serde_json::Value, String> {
        self.request(|reply| Command::SteeringMenu(session_id, reply))
            .await
    }

    /// The choices a chat is offered, including those a stopped chat is
    /// shown from its provider's last menu (bw-y5dc.1).
    /// Keep what a provider offered when asked on a stopped chat's behalf,
    /// and show it to that chat while it stays stopped (bw-zldt.2).
    pub async fn offer_catalogue(
        &self,
        session_id: String,
        menu: Event,
        shared: Vec<serde_json::Value>,
    ) -> Result<(), String> {
        self.request(|reply| Command::OfferCatalogue(session_id, Some(menu), shared, reply))
            .await
    }

    /// Shows a stopped chat what is known without its provider's answer, once
    /// asking has given up, so its menu stops saying the answer is on its way.
    pub async fn settle_menu(&self, session_id: String, shared: Vec<serde_json::Value>) -> Result<(), String> {
        self.request(|reply| Command::OfferCatalogue(session_id, None, shared, reply))
            .await
    }

    pub async fn offered_menu(&self, session_id: String) -> Result<serde_json::Value, String> {
        self.request(|reply| Command::OfferedMenu(session_id, reply))
            .await
    }

    /// Hold one message the user wrote but has not sent (bw-r54j.1).
    pub async fn queue_message(
        &self,
        session_id: String,
        id: String,
        text: String,
        images: serde_json::Value,
        parts: Option<serde_json::Value>,
        from: Option<serde_json::Value>,
        at: String,
    ) -> Result<serde_json::Value, String> {
        self.request(|reply| Command::QueueMessage(session_id, id, text, images, parts, from, at, reply))
            .await
    }

    pub async fn queued_messages(
        &self,
        session_id: String,
    ) -> Result<Vec<serde_json::Value>, String> {
        self.request(|reply| Command::QueuedMessages(session_id, reply))
            .await
    }

    /// Claim a queued message for sending; nothing when another sender has it.
    pub async fn take_queued(
        &self,
        session_id: String,
        id: Option<String>,
    ) -> Result<Option<serde_json::Value>, String> {
        self.request(|reply| Command::TakeHeld(session_id, id, reply))
            .await
    }

    /// Move a queued message to the front of the queue; nothing when it is
    /// no longer queued.
    pub async fn put_first(
        &self,
        session_id: String,
        id: String,
    ) -> Result<Option<serde_json::Value>, String> {
        self.request(|reply| Command::PutFirst(session_id, id, reply))
            .await
    }

    pub async fn unpush_queued(&self, session_id: String,
    ) -> Result<Vec<serde_json::Value>, String> {
        self.request(|reply| Command::UnpushHeld(session_id, reply)).await
    }

    pub async fn release_queued(&self, id: String) -> Result<(), String> {
        self.request(|reply| Command::ReleaseHeld(id, reply)).await
    }

    pub async fn drop_queued(
        &self,
        session_id: String,
        id: String,
    ) -> Result<Option<serde_json::Value>, String> {
        self.request(|reply| Command::DropHeld(session_id, id, reply))
            .await
    }

    pub async fn forget_queued(&self, id: String) -> Result<(), String> {
        self.request(|reply| Command::ForgetHeld(id, reply)).await
    }

    pub async fn snapshot(&self, session_id: String) -> Result<SnapshotParts, String> {
        self.read(move |store, menus| snapshot(store, menus, &session_id)).await
    }

    pub async fn transcript_items(
        &self,
        session_id: String,
        before: Option<i64>,
        limit: usize,
    ) -> Result<TranscriptItemPage, String> {
        self.read(move |store, _| store.transcript_items(&session_id, before, limit))
            .await
    }

    pub async fn agent_transcript_items(
        &self,
        session_id: String,
        parent_id: String,
        before: Option<i64>,
        limit: usize,
    ) -> Result<TranscriptItemPage, String> {
        self.read(move |store, _| {
            store.agent_transcript_items(&session_id, &parent_id, before, limit)
        })
        .await
    }

    pub async fn finished_agents(&self, session_id: String, after: Option<i64>) -> Result<serde_json::Value, String> {
        self.read(move |store, _| store.finished_agents(&session_id, after, 40)).await
    }

    pub async fn projected_agents(
        &self,
        session_id: String,
    ) -> Result<Vec<serde_json::Value>, String> {
        self.read(move |store, _| store.projected_agents(&session_id)).await
    }

    pub async fn agents_of_type(&self, agent_type: &'static str) -> Result<Vec<(String, serde_json::Value)>, String> {
        self.read(move |store, _| store.agents_of_type(agent_type)).await
    }

    /// The subagents not yet finished, folded in full; finished ones' reports
    /// are never read.
    pub async fn open_agents(&self, session_id: String) -> Result<Vec<serde_json::Value>, String> {
        self.read(move |store, _| store.snapshot_agents(&session_id).map(|(open, _)| open))
            .await
    }

    pub fn subscribe_all(&self) -> broadcast::Receiver<StoreUpdate> {
        self.global.subscribe()
    }

    /// The revision of the last change to anything a window keeps a copy of,
    /// updated after every write that moved it.
    pub fn watch_changes(&self) -> watch::Receiver<i64> {
        self.changes.subscribe()
    }

    /// What changed after `rev`, each thing once (`changes::since`).
    pub async fn changes_since(&self, rev: i64) -> Result<Vec<super::changes::Change>, String> {
        self.read(move |store, _| super::changes::since(store.connection(), rev)).await
    }

    /// Record a change kept in a file, where no trigger sees it.
    pub async fn record_change(&self, kind: &'static str, key: String, detail: Option<String>) -> Result<(), String> {
        self.write_tasks(move |store| super::changes::record(store.connection(), kind, &key, detail.as_deref()))
            .await?
            .map_err(|error| error.to_string())
    }

    pub fn subscribe_session(&self, session_id: &str) -> broadcast::Receiver<SessionUpdate> {
        let mut sessions = self.sessions.lock().unwrap();
        let sender = sessions.entry(session_id.to_string()).or_insert_with(|| {
            let (sender, _) = broadcast::channel(1024);
            sender
        });
        sender.subscribe()
    }

    /// The chats some window has open.
    pub fn watched_sessions(&self) -> Vec<String> {
        let sessions = self.sessions.lock().unwrap();
        sessions.iter().filter(|(_, sender)| sender.receiver_count() > 0).map(|(id, _)| id.clone()).collect()
    }

    #[cfg(test)]
    fn stopped_flag(&self) -> Arc<std::sync::atomic::AtomicBool> {
        self.owner.stopped.clone()
    }
}

/// A read's or write's name in the I/O report: the function that asked for
/// it. Work passed through a wrapper such as `read_tasks` carries its caller's closure
/// among the type's generics, so the last function named there outside this
/// module is the caller; without one, the `ChatDb` method itself.
fn work_name(kind: &str, asked_by: &str) -> String {
    let function = |path: &str| {
        let path = path.trim_start_matches('&');
        let mut parts: Vec<&str> = path.split("::").filter(|part| *part != "{{closure}}").collect();
        let method = parts.pop().unwrap_or(path);
        match parts.pop() {
            Some(owner) => format!("{owner}::{method}"),
            None => method.to_string(),
        }
    };
    let caller = asked_by
        .rsplit(['<', '>', ',', ' '])
        .find(|part| {
            part.ends_with("{{closure}}") && !part.starts_with("::") && !part.contains("workbench::actor::ChatDb::")
        });
    match caller {
        Some(caller) => format!("{kind}: {}", function(caller)),
        None => format!("{kind}: {}", function(asked_by.split('<').next().unwrap_or(asked_by))),
    }
}

/// What one read may take from the disk before the log names it.
const HEAVY_READ: u64 = 16 * 1024 * 1024;

/// Name a read in the log when it read a great deal, by the function that
/// asked for it, so the reads that load the disk are found without a
/// profiler. `before` is the thread's byte count when the read began.
fn name_a_heavy_read(asked_by: &'static str, before: Option<crate::maintenance::Counted>) {
    let Some(read) = crate::maintenance::thread_bytes().zip(before).map(|(now, before)| now.saturating_sub(before)) else {
        return;
    };
    if read >= HEAVY_READ {
        tracing::info!(asked_by, mb = read / (1024 * 1024), "a heavy read of the chat database");
    }
}

fn respond<T>(reply: Reply<T>, result: rusqlite::Result<T>) {
    let _ = reply.send(result.map_err(|error| error.to_string()));
}

fn string(event: &Event, name: &str) -> Option<String> {
    event
        .fields
        .get(name)
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

fn apply_session_fact(store: &Store, session_id: &str, event: &Event) -> rusqlite::Result<()> {
    let mut patch = SessionPatch::default();
    let mut said_at: Option<String> = None;
    // Whether this event is something that HAPPENED in the chat. Most are, and
    // date it. Two are not: the app writing down that a chat exists, and a chat
    // going to sleep. Both are stamped with the moment the app got round to
    // them, so a chat discovered this afternoon and never touched since March
    // would report this afternoon — which is the whole complaint about opening
    // a chat making it look newly worked in (bw-t26l.22).
    let mut happened = true;
    match event.kind {
        EventKind::SessionStarted => {
            happened = false;
            if event.fields.contains_key("externalId") {
                patch.external_id = Some(string(event, "externalId"));
            }
            if event.fields.contains_key("model") {
                patch.model = Some(string(event, "model"));
            }
            if let Some(mode) = string(event, "permissionMode") {
                patch.permission_mode = Some(mode);
            }
            if event.fields.contains_key("effort") {
                patch.effort = Some(string(event, "effort"));
            }
            if event.fields.contains_key("collaborationMode") {
                patch.collaboration_mode = Some(string(event, "collaborationMode"));
            }
            if event.fields.contains_key("profile") {
                patch.profile = Some(string(event, "profile"));
            }
        }
        EventKind::SessionState => {
            happened = string(event, "state").as_deref() != Some("dormant");
        }
        EventKind::SessionPinned => {
            // The one clock ACP reports for a session, when the agent sends it.
            // The event's own `at` is when the notification arrived; this is
            // when the agent says the chat was last worked in, which is what
            // the list is dated by (bw-t26l.22).
            if let Some(updated) = string(event, "updatedAt") {
                said_at = Some(updated);
            }
            if let Some(title) = string(event, "title") {
                // Provider titles remain useful until the user names the
                // chat. Once they do, later session-info refreshes cannot take
                // ownership of that choice back.
                let chosen = store.explicit_title(session_id)?;
                if chosen.as_deref().is_none_or(|saved| saved == title) {
                    patch.title = Some(Some(title));
                }
            }
            if let Some(model) = string(event, "model") {
                patch.model = Some(Some(model));
            } else if event
                .fields
                .get("clearModel")
                .and_then(serde_json::Value::as_bool)
                == Some(true)
            {
                patch.model = Some(None);
            }
            if let Some(mode) = string(event, "permissionMode") {
                patch.permission_mode = Some(mode);
            }
            if let Some(on) = event
                .fields
                .get("autoApprove")
                .and_then(serde_json::Value::as_bool)
            {
                patch.auto_approve = Some(on);
            }
            // Set from the chat bar: the choice, or null for None.
            if let Some(choice) = event.fields.get("workers") {
                patch.workers = Some((!choice.is_null()).then(|| choice.to_string()));
            }
            if let Some(effort) = string(event, "effort") {
                patch.effort = Some(Some(effort));
            }
            if let Some(collaboration_mode) = string(event, "collaborationMode") {
                patch.collaboration_mode = Some(Some(collaboration_mode));
            }
        }
        EventKind::SessionEnded => happened = false,
        _ => return Ok(()),
    }
    let touch = said_at.or_else(|| happened.then(|| string(event, "at")).flatten());
    store.update_session(session_id, patch, touch.as_deref())
}

/// A batch that resets a chat's transcript, with the notices only this app
/// recorded put back at its end (`Store::kept_across_reset`). Read before the
/// batch is written, while they are still the chat's newest generation.
fn with_kept_notices(store: &Store, mut events: Vec<Event>) -> Result<Vec<Event>, String> {
    let mut reset: Vec<String> = Vec::new();
    for event in &events {
        if event.kind != EventKind::TranscriptReset {
            continue;
        }
        if let Some(session_id) = event.fields.get("sessionId").and_then(serde_json::Value::as_str) {
            if !reset.iter().any(|seen| seen == session_id) {
                reset.push(session_id.to_string());
            }
        }
    }
    for session_id in reset {
        events.extend(
            store
                .kept_across_reset(&session_id)
                .map_err(|error| error.to_string())?,
        );
    }
    Ok(events)
}

/**
 * Mark a turn's end as followed at once by another turn, because a message is
 * queued for the chat: a Send now cuts the turn short for its message, and a
 * queued one is sent as soon as the turn settles (`drain_queue`).
 *
 * Decided here, while the event is stored, because nothing can have sent the
 * message yet: the queue only drains once the chat's row says it settled,
 * which this very event is what says. Read later, from a watcher, the message
 * may already be gone and the cut-short turn looks like a finished one.
 */
fn mark_a_turn_that_continues(store: &Store, session_id: &str, event: &mut Event) -> Result<(), String> {
    let settled = matches!(
        event.fields.get("state").and_then(serde_json::Value::as_str),
        Some("idle" | "waiting_for_agents")
    );
    if settled && store.has_queued_message(session_id).map_err(|error| error.to_string())? {
        event.fields.insert("continues".into(), serde_json::Value::Bool(true));
    }
    Ok(())
}

/// Only a chat's running agent says what the chat is doing. For a chat that
/// has none the event says it is at rest, whatever it was written to say, and
/// a chat that has one is open, so it is never called closed.
fn say_only_what_is_true(store: &Store, session_id: &str, event: &mut Event) -> Result<(), String> {
    let ended = string(event, "source").as_deref() == Some(live_status::AGENT_ENDED);
    let (state, label) = if store.live().is_attached(session_id) && !ended {
        if string(event, "state").as_deref() != Some("dormant") {
            return Ok(());
        }
        live_status::READY
    } else {
        let Some(session) = store.get_session_at_rest(session_id).map_err(|error| error.to_string())? else {
            return Ok(());
        };
        live_status::resting(&session)
    };
    for (field, value) in [("state", state.into()), ("label", label.into()), ("detail", serde_json::Value::Null), ("call", serde_json::Value::Null)] {
        event.fields.insert(field.into(), value);
    }
    Ok(())
}

/**
 * Name the subagent a call addresses by id in its `to` as `addressee`.
 *
 * Decided here, while the event is stored, because the id alone reads as
 * nothing ("Messaged ad9933d27173998ba") and a reopened chat does not load
 * its finished subagents until the panel is opened. Stamped on the event, the
 * live view and a reopened chat say the same name.
 */
fn name_the_addressed_agent(store: &Store, session_id: &str, event: &mut Event) -> Result<(), String> {
    let Some(id) = addressed_agent(event) else {
        return Ok(());
    };
    if let Some(name) = store.agent_name(session_id, &id).map_err(|error| error.to_string())? {
        event.fields.insert("addressee".into(), serde_json::json!(name));
    }
    Ok(())
}

/// The subagent id a call names in its `to` argument.
fn addressed_agent(event: &Event) -> Option<String> {
    event
        .fields
        .get("input")?["to"]
        .as_str()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

/// The same stamp for a subagent started earlier in the same batch, which is
/// not stored yet when the batch's calls are read.
fn name_agents_started_in_batch(prepared: &mut [Option<(String, Event)>]) {
    let mut names = HashMap::<(String, String), String>::new();
    for (session_id, event) in prepared.iter_mut().flatten() {
        match event.kind {
            EventKind::AgentStarted => {
                let field = |key: &str| event.fields.get(key).and_then(serde_json::Value::as_str).map(str::trim);
                let Some(name) = field("what").filter(|v| !v.is_empty()).or(field("agentType").filter(|v| !v.is_empty())) else {
                    continue;
                };
                for key in ["agentId", "toolCallId"] {
                    if let Some(id) = field(key).filter(|v| !v.is_empty()) {
                        names.insert((session_id.clone(), id.to_string()), name.to_string());
                    }
                }
            }
            EventKind::ToolStarted if !event.fields.contains_key("addressee") => {
                if let Some(name) = addressed_agent(event).and_then(|id| names.get(&(session_id.clone(), id))) {
                    event.fields.insert("addressee".into(), serde_json::json!(name));
                }
            }
            _ => {}
        }
    }
}

fn canonical_event(
    store: &Store,
    agent_lifecycles: &mut HashMap<String, super::lifecycle::AgentLifecycle>,
    mut event: Event,
) -> Result<Option<(String, Event)>, String> {
    super::wire::bound_event(&mut event);
    let session_id = event
        .fields
        .get("sessionId")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    if event.kind == EventKind::TranscriptReset {
        // A provider recipe replay is a new canonical transcript generation.
        // Keeping terminal rows from the previous generation makes the shared
        // lifecycle reject every replayed subagent start as a duplicate, while
        // paging correctly ignores the old child events after this reset.
        // Keep an explicit empty generation. AppendMany canonicalizes the
        // complete batch before persisting its reset, so removing the entry
        // would make the next subagent start reload pre-reset tombstones from
        // SQLite and reject itself again.
        agent_lifecycles.insert(
            session_id.clone(),
            super::lifecycle::AgentLifecycle::default(),
        );
        return Ok(Some((session_id, event)));
    }
    if event.kind == EventKind::ToolStarted {
        name_the_addressed_agent(store, &session_id, &mut event)?;
        return Ok(Some((session_id, event)));
    }
    if event.kind == EventKind::SessionState {
        say_only_what_is_true(store, &session_id, &mut event)?;
        mark_a_turn_that_continues(store, &session_id, &mut event)?;
        return Ok(Some((session_id, event)));
    }
    if !matches!(
        event.kind,
        EventKind::AgentStarted | EventKind::AgentProgress | EventKind::AgentFinished | EventKind::AgentResumed
    ) {
        return Ok(Some((session_id, event)));
    }
    if !agent_lifecycles.contains_key(&session_id) {
        let history = store
            .agent_lifecycle_events(&session_id)
            .map_err(|error| error.to_string())?;
        let mut lifecycle = super::lifecycle::AgentLifecycle::default();
        let prior = history
            .into_iter()
            .filter_map(|event| serde_json::to_value(event).ok())
            .collect();
        let _ = lifecycle.accept(prior);
        agent_lifecycles.insert(session_id.clone(), lifecycle);
    }
    let raw = serde_json::to_value(&event).map_err(|error| error.to_string())?;
    let Some(canonical) = agent_lifecycles
        .entry(session_id.clone())
        .or_default()
        .accept(vec![raw])
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    let event = serde_json::from_value(canonical).map_err(|error| error.to_string())?;
    Ok(Some((session_id, event)))
}

/// Native discovery refreshes provider choices independently of the active
/// connection. Its catalogue cannot remove that connection's shared guidance.
fn preserve_shared_library(event: &mut Event, previous: Option<&Event>) {
    if event.kind != EventKind::SessionMenu || event.fields.contains_key("sharedLibrary") { return; }
    let Some(previous) = previous else { return };
    let Some(library) = previous.fields.get("sharedLibrary") else { return };
    event.fields.insert("sharedLibrary".into(), library.clone());
    let shared = previous.fields.get("commands").and_then(serde_json::Value::as_array).into_iter().flatten()
        .filter(|c| c["execution"] == "shared").cloned();
    let mut commands = event.fields.get("commands").and_then(serde_json::Value::as_array).cloned().unwrap_or_default();
    commands.retain(|c| !c["name"].as_str().is_some_and(|name| name.starts_with("skill:")));
    commands.extend(shared);
    event.fields.insert("commands".into(), serde_json::json!(commands));
}

fn persist_event(
    store: &Store,
    session_id: &str,
    mut event: Event,
    seq: i64,
) -> rusqlite::Result<Option<(i64, Event)>> {
    event
        .fields
        .insert("seq".to_string(), serde_json::json!(seq));
    if event.kind == EventKind::ToolCompleted {
        event.fields.remove("media");
        if event.fields.get("ok").and_then(|v| v.as_bool()) == Some(true) {
            if let Some(id) = string(&event, "toolCallId") {
                if let Some(media) = crate::identity::presentation_media_dir().and_then(|dir| store.capture_read_media(session_id, &id, &dir)) {
                    event.fields.insert("media".into(), serde_json::json!([media]));
                }
            }
        }
    }
    let mut durable = event.clone();
    if durable.kind == EventKind::SessionMenu {
        durable
            .fields
            .retain(|field, _| matches!(field.as_str(), "sessionId" | "seq" | "at"));
    }
    if !store.append_event(&durable)? {
        return Ok(None);
    }
    apply_session_fact(store, session_id, &event)?;
    if event.kind == EventKind::Cost {
        store.remember_turn_cost(
            session_id,
            string(&event, "at").as_deref().unwrap_or_default(),
            event.fields.get("cost").unwrap_or(&serde_json::Value::Null),
        )?;
    }
    // What was said, in the table that "everything ever said" is searched in.
    //
    // Nothing wrote to it outside its own unit tests, so `/api/workbench/search`
    // answered every word in every chat with `[]` -- and read as "nobody has
    // ever said that" rather than as "nobody is keeping the words"
    // (bw-t26l.20).
    match event.kind {
        EventKind::MessageStarted => {
            if let Some(message_id) = string(&event, "messageId") {
                store.open_message(
                    session_id,
                    &message_id,
                    string(&event, "role").as_deref().unwrap_or("assistant"),
                    string(&event, "at").as_deref().unwrap_or(""),
                )?;
            }
        }
        EventKind::TextDelta => {
            // Grown rather than set: this is one piece of a sentence that
            // arrives a few characters at a time.
            if let (Some(message_id), Some(text)) =
                (string(&event, "messageId"), string(&event, "text"))
            {
                store.grow_message(session_id, &message_id, &text)?;
            }
        }
        EventKind::MessageRetracted => {
            // A message the provider undid is one nobody said, and a
            // search that still answered with it would be quoting a chat
            // about a line that is not in it.
            if let Some(message_id) = string(&event, "messageId") {
                store.retract_message(session_id, &message_id)?;
            }
        }
        // Anything but another piece of text ends the replies this chat was
        // streaming: the text buffered so far is stored now.
        _ => store.store_grown(Some(session_id))?,
    }
    Ok(Some((seq, event)))
}

fn view_with_live_menu(mut events: Vec<Event>, live: Option<&Event>) -> Vec<Event> {
    events.retain(|event| event.kind != EventKind::SessionMenu);
    if let Some(menu) = live {
        events.push(menu.clone());
        events.sort_by_key(|event| event.fields.get("seq").and_then(serde_json::Value::as_i64));
    }
    events
}

/// The installed provider's current steering choices for a saved chat.
///
/// A chat's history never keeps a menu: models and modes can change when the
/// provider is upgraded. They are provider facts, though, rather than facts of
/// one conversation, so the provider's last menu is kept beside the chats for
/// a stopped one to be set from until it wakes (bw-y5dc.1). Reopening a dormant chat used to show no picker until its
/// first prompt woke that exact session, even when another session on the same
/// provider had just advertised the current catalogue. Reuse only those
/// provider-wide choices, and the provider's own `/` commands to list; skills,
/// agents and config values remain owned by the session that announced them.
fn live_steering_menu(
    store: &Store,
    live_menus: &HashMap<String, Event>,
    session_id: &str,
) -> Option<Event> {
    match live_menus.get(session_id) {
        Some(own) => Some(with_newer_catalogue(
            store,
            session_id,
            with_what_the_provider_offers(store, live_menus, session_id, own.clone()),
        )),
        None => provider_menu(store, live_menus, session_id),
    }
}

/// Whether this chat's account and project catalogue was told after the
/// chat's own menu was.
fn kept_is_newer(store: &Store, session_id: &str, own: &Event) -> bool {
    let Some(session) = store.get_session(session_id).ok().flatten() else {
        return false;
    };
    let own_at = own.fields.get("at").and_then(serde_json::Value::as_str).unwrap_or("");
    store
        .catalogue_told_at(&session)
        .ok()
        .flatten()
        .is_some_and(|told_at| told_at.as_str() > own_at)
}

/// A chat's own menu, with the provider's lists replaced by newer ones its
/// account and project were told since.
///
/// A chat keeps the menu it announced until the app restarts, even after its
/// agent exits. After a CLI update, a newer chat on the same account and
/// project announces the new models, and the older chat still offered only the
/// models from before the update. The lists are the provider's, so the newest
/// telling wins. The option values stay this chat's own.
fn with_newer_catalogue(store: &Store, session_id: &str, mut own: Event) -> Event {
    if !kept_is_newer(store, session_id, &own) {
        return own;
    }
    let Some(catalogue) = store.provider_catalogue(session_id).ok().flatten() else {
        return own;
    };
    for field in super::store::PROVIDER_CATALOGUE_FIELDS {
        if *field == "configOptions" {
            continue;
        }
        if let Some(list) = catalogue.get(*field).filter(|list| list.as_array().is_some_and(|list| !list.is_empty())) {
            own.fields.insert((*field).into(), list.clone());
        }
    }
    own
}

/// A chat's own menu, with what it did not say taken from its provider's.
///
/// Not every menu a chat records is the provider's answer. An imported chat's
/// is written before any agent is asked, and an adapter can name its `/`
/// commands before its models. Such a menu said nothing about the lists it
/// left empty; the provider never offers no models. Shown as it stands, it
/// hid the provider's lists, so a reopened chat could set no effort and pick
/// only the model it was already on (bw-2m8so.1). A menu that names models is
/// the provider's whole answer and keeps its lists, an empty one included:
/// some models take no effort. The provider's own `/` commands are listed
/// beside any menu that names none (bw-zldt.2).
fn with_what_the_provider_offers(
    store: &Store,
    live_menus: &HashMap<String, Event>,
    session_id: &str,
    mut own: Event,
) -> Event {
    let answered = said(&own, "models");
    let has_commands = names_provider_commands(&own);
    if answered && has_commands {
        return own;
    }
    let Some(provider) = provider_menu(store, live_menus, session_id) else {
        return own;
    };
    if !answered {
        for field in super::store::PROVIDER_CATALOGUE_FIELDS {
            if !said(&own, field) && said(&provider, field) {
                own.fields.insert((*field).into(), provider.fields[*field].clone());
            }
        }
    }
    if !has_commands && said(&provider, "commands") {
        let mut commands = provider.fields["commands"].as_array().cloned().unwrap_or_default();
        commands.extend(own.fields.get("commands").and_then(serde_json::Value::as_array).cloned().unwrap_or_default());
        own.fields.insert("commands".into(), serde_json::json!(commands));
    }
    own
}

/// What the provider of a chat with no menu of its own offers: another live
/// chat's on the same provider account and project, or the last one kept.
fn provider_menu(
    store: &Store,
    live_menus: &HashMap<String, Event>,
    session_id: &str,
) -> Option<Event> {
    let target = store.get_session(session_id).ok().flatten()?;
    let borrowed = live_menus
        .iter()
        .filter(|(id, _)| id.as_str() != session_id)
        .filter(|(id, _)| {
            store
                .get_session(id)
                .ok()
                .flatten()
                .is_some_and(|session| {
                    session.provider == target.provider
                        && session.profile == target.profile
                        && session.project_id == target.project_id
                        && session.project_path == target.project_path
                })
        })
        .max_by_key(|(_, menu)| {
            menu.fields
                .get("at")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string()
        })
        .map(|(id, menu)| (id.clone(), menu.clone()));
    // The commands are this chat's folder's, whichever chat lent the rest: a
    // project's worktrees can each hold commands of their own (bw-zldt.2).
    let lent_here = borrowed.as_ref().is_some_and(|(lender, _)| {
        store.get_session(lender).ok().flatten().is_some_and(|lender| lender.cwd == target.cwd)
    });
    let borrowed = borrowed.map(|(_, menu)| menu);
    // No chat on this provider has spoken since the app started. What it
    // offered last time is still the best account of it, and a stopped chat
    // with no effort or Fast mode to set could only be changed by waking it
    // with a message first (bw-y5dc.1).
    let mut menu = match borrowed {
        Some(menu) => menu,
        None => {
            let catalogue = store.provider_catalogue(session_id).ok().flatten()?;
            let mut fields = catalogue.as_object().cloned().unwrap_or_default();
            fields.insert("type".into(), serde_json::json!("session.menu"));
            fields.insert("seq".into(), serde_json::json!(0));
            fields.insert("at".into(), serde_json::json!(target.last_active_at));
            serde_json::from_value(serde_json::Value::Object(fields)).ok()?
        }
    };
    let lent = super::store::native_commands(&serde_json::Value::Object(menu.fields.clone()));
    let commands = if lent_here && !lent.is_empty() {
        lent
    } else {
        store
            .provider_catalogue(session_id)
            .ok()
            .flatten()
            .map(|catalogue| super::store::native_commands(&catalogue))
            .unwrap_or_default()
    };
    menu.fields.retain(|field, _| {
        matches!(field.as_str(), "type" | "sessionId" | "seq" | "at")
            || super::store::PROVIDER_CATALOGUE_FIELDS.contains(&field.as_str())
    });
    // What the user could type is listed too, so a slash in a stopped chat is not
    // an empty menu. Shown only: the command is accepted or refused by the
    // chat's own session once the prompt wakes it (bw-zldt.2).
    if !commands.is_empty() {
        menu.fields.insert("commands".into(), serde_json::json!(commands));
    }
    menu.fields.insert("sessionId".into(), serde_json::json!(session_id));
    // The options are the provider's; the values set on them are this chat's.
    let pinned = store.steering_menu(session_id).ok();
    if let Some(options) = menu
        .fields
        .get_mut("configOptions")
        .and_then(serde_json::Value::as_array_mut)
    {
        for option in options {
            let own = pinned
                .as_ref()
                .and_then(|pinned| pinned["configOptions"].as_array())
                .into_iter()
                .flatten()
                .find(|patch| patch["id"] == option["id"]);
            // Unset here, it is whatever a freshly woken agent starts at, not
            // what another chat turned it to: the wake sends only this chat's
            // own values, so anything else would be shown and never applied.
            option["currentValue"] = match own {
                Some(own) => own["currentValue"].clone(),
                None if option["type"] == "boolean" => serde_json::json!(false),
                None => {
                    let choices = option["options"].as_array().cloned().unwrap_or_default();
                    choices
                        .iter()
                        .find(|choice| choice["value"].as_str().is_some_and(|value| super::model_rows::is_recommended(&target.provider, value)))
                        .or_else(|| choices.first())
                        .map(|choice| choice["value"].clone())
                        .unwrap_or(serde_json::Value::Null)
                }
            };
        }
    }
    Some(menu)
}

fn said(menu: &Event, field: &str) -> bool {
    menu.fields.get(field).and_then(serde_json::Value::as_array).is_some_and(|list| !list.is_empty())
}

fn names_provider_commands(menu: &Event) -> bool {
    !super::store::native_commands(&serde_json::Value::Object(menu.fields.clone())).is_empty()
}

/// A menu a chat announced: remembered as what its provider offers, and
/// shown with what it left unsaid filled in, so no chat open on it is handed
/// a menu with fewer choices than it already had (bw-2m8so.1).
fn take_menu(store: &Store, live_menus: &mut HashMap<String, Event>, session_id: &str, menu: &mut Event) {
    remember_catalogue(store, session_id, menu);
    // For keeping only: a window has no use for it.
    menu.fields.remove(super::store::CATALOGUE_BUILD);
    *menu = with_what_the_provider_offers(store, live_menus, session_id, menu.clone());
    live_menus.insert(session_id.to_string(), menu.clone());
}

fn remember_catalogue(store: &Store, session_id: &str, menu: &Event) {
    let menu = serde_json::Value::Object(menu.fields.clone());
    if let Err(error) = store.remember_provider_catalogue(session_id, &menu) {
        tracing::warn!(session_id, %error, "could not remember the provider's catalogue");
    }
}

/// What a chat may be set to: the menu it is shown, whether its own
/// provider announced it or it was borrowed for a stopped chat.
fn offered_menu(
    store: &Store,
    live_menus: &HashMap<String, Event>,
    session_id: &str,
) -> serde_json::Value {
    live_steering_menu(store, live_menus, session_id)
        .map(|menu| serde_json::Value::Object(menu.fields))
        .unwrap_or_else(|| serde_json::json!({}))
}

fn steering_menu(
    store: &Store,
    live_menus: &HashMap<String, Event>,
    session_id: &str,
) -> rusqlite::Result<serde_json::Value> {
    let selected = store.steering_menu(session_id)?;
    let Some(live) = live_menus.get(session_id) else {
        return Ok(selected);
    };
    let mut menu = live.fields.clone();
    let selected = selected["configOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|patch| {
            Some((
                patch["id"].as_str()?.to_string(),
                patch["currentValue"].clone(),
            ))
        })
        .collect::<HashMap<_, _>>();
    if let Some(options) = menu
        .get_mut("configOptions")
        .and_then(serde_json::Value::as_array_mut)
    {
        for option in options {
            if let Some(current) = option["id"].as_str().and_then(|id| selected.get(id)) {
                option["currentValue"] = current.clone();
            }
        }
    }
    Ok(serde_json::Value::Object(menu))
}

fn publish_event(
    global: &broadcast::Sender<StoreUpdate>,
    sessions: &Arc<Mutex<HashMap<String, broadcast::Sender<SessionUpdate>>>>,
    session_id: String,
    seq: i64,
    event: Event,
) {
    if let Some(sender) = sessions.lock().unwrap().get(&session_id) {
        let _ = sender.send(SessionUpdate::Event(event.clone()));
    }
    let _ = global.send(StoreUpdate {
        session_id,
        seq,
        event,
        batch_from: None,
    });
}

fn run(
    mut store: Store,
    mut commands: mpsc::UnboundedReceiver<Command>,
    global: broadcast::Sender<StoreUpdate>,
    sessions: Arc<Mutex<HashMap<String, broadcast::Sender<SessionUpdate>>>>,
    shared_menus: LiveMenus,
    changes: watch::Sender<i64>,
) {
    let mut agent_lifecycles: HashMap<String, super::lifecycle::AgentLifecycle> = HashMap::new();
    // Provider catalogues describe the installed provider right now. They are
    // broadcast and replayed while this process is alive, and never restored
    // from a chat's durable history; only the provider's own last menu is
    // (`Store::provider_catalogue`).
    loop {
        // Whatever the last command was and however it ended, a write it made
        // to anything a window keeps a copy of is told before the next one.
        if let Ok(rev) = super::changes::latest(store.connection()) {
            changes.send_if_modified(|told| {
                let moved = *told != rev;
                *told = rev;
                moved
            });
        }
        let command = commands.blocking_recv();
        let Some(command) = command else {
            let _ = store.store_grown(None);
            break;
        };
        let waited = crate::io_count::doing("chat db: streamed reply text");
        if let Err(error) = store.store_grown_that_waited() {
            tracing::warn!(%error, "could not store a streamed reply's text");
        }
        drop(waited);
        // Locked for one command at a time; a reader copies the menus and
        // releases the lock.
        let mut live_menus = shared_menus.lock().unwrap();
        // Checked here, in the writer, so nothing lands between the check and
        // the append.
        let command = match command {
            Command::AppendIfStateAt(event, expected, reply) => {
                let session_id = event
                    .fields
                    .get("sessionId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                if store.live().now(&session_id).map(|now| now.seq) != expected {
                    let _ = reply.send(Ok(None));
                    continue;
                }
                Command::Append(event, reply)
            }
            Command::Detached(session_id, was, said) => {
                if was == "waiting_permission" {
                    if let Err(error) = store.asks_changed(&session_id) {
                        tracing::warn!(session_id, %error, "an ended agent's requests could not be taken back");
                    }
                }
                // Another agent has the chat already, and says so itself; a
                // chat that never came to be has nobody to tell.
                let known = store.get_session(&session_id).ok().flatten().is_some();
                if !said || !known || store.live().is_attached(&session_id) {
                    continue;
                }
                let event = serde_json::from_value(serde_json::json!({
                    "type": "session.state", "sessionId": session_id, "seq": 0, "at": chrono::Utc::now().to_rfc3339(),
                    "state": "dormant", "label": null, "source": live_status::AGENT_ENDED,
                }));
                match event {
                    Ok(event) => Command::Append(event, oneshot::channel().0),
                    Err(_) => continue,
                }
            }
            other => other,
        };
        let _doing = crate::io_count::doing(&command.name());
        match command {
            // Made an append above.
            Command::Detached(..) => {}
            Command::CreateSession(session, reply) => {
                respond(reply, store.create_session(&session))
            }
            Command::DeleteSession(id, reply) => {
                let result = store.delete_session(&id);
                if result.is_ok() {
                    live_menus.remove(&id);
                }
                respond(reply, result)
            }
            Command::Tasks(_, work, reply) => {
                work(&store);
                let _ = reply.send(Ok(()));
            }
            Command::Maintenance(work, reply) => {
                let _ = reply.send(work(&mut store));
            }
            Command::GetSession(id, reply) => respond(reply, store.get_session(&id)),
            Command::Notices(reply) => respond(reply, store.notices()),
            Command::MarkTold(session_id, reply) => respond(reply, store.mark_told(&session_id)),
            Command::MarkRead(states, at, reply) => respond(reply, store.mark_read(&states, &at)),
            Command::ForgetNoticesForProject(project_id, reply) => {
                respond(reply, store.forget_notices_for_project(&project_id))
            }
            Command::MarkAnnounced(session_id, state, at, reply) => {
                respond(reply, store.mark_announced(&session_id, &state, &at))
            }
            Command::SessionByExternalId(id, reply) => {
                respond(reply, store.session_by_external_id(&id))
            }
            Command::UpdateSession(id, patch, touch_at, reply) => {
                // A chat moved to another provider is offered that provider's
                // choices, never the ones the one it left announced.
                let moved = patch.provider.is_some();
                let result = store.update_session(&id, patch, touch_at.as_deref());
                if moved && result.is_ok() {
                    live_menus.remove(&id);
                }
                respond(reply, result)
            }
            Command::MarkSpoke(id, at, reply) => respond(reply, store.mark_spoke(&id, &at)),
            Command::CorrectFolders(found, reply) => respond(reply, store.correct_folders(&found)),
            Command::MarkBegunBy(id, who, reply) => {
                respond(reply, store.mark_begun_by(&id, &who))
            }
            Command::LastModelForProvider(provider, reply) => {
                respond(reply, store.last_model_for_provider(&provider))
            }
            Command::ListSessions(project_id, reply) => {
                respond(reply, store.list_sessions(project_id.as_deref()))
            }
            Command::ListRestoreSessions(project_id, everything, others, reply) => respond(
                reply,
                store.list_restore_sessions(project_id.as_deref(), everything, &others),
            ),
            Command::CloseOpenAsks(reply) => respond(reply, store.close_open_asks()),
            Command::SaveAccountHandoff(id, context, reply) => respond(reply, store.save_account_handoff(&id, &context)),
            Command::SavedAccountHandoff(id, reply) => respond(reply, store.saved_account_handoff(&id)),
            Command::ClearAccountHandoff(id, reply) => respond(reply, store.clear_account_handoff(&id)),
            Command::SetSessionPage(id, page, reply) => respond(reply, store.set_session_page(&id, &page)),
            Command::SessionPageOf(id, reply) => respond(reply, store.session_page(&id)),
            Command::Append(event, reply) => {
                let lifecycle_before = agent_lifecycles.clone();
                let result =
                    canonical_event(&store, &mut agent_lifecycles, event).and_then(|prepared| {
                        match prepared {
                            Some((session_id, event)) => {
                                let seq = store
                                    .next_seq(&session_id)
                                    .map_err(|error| error.to_string())?;
                                persist_event(&store, &session_id, event, seq)
                                    .map(|stored| {
                                        stored.map(|(seq, event)| (session_id, seq, event))
                                    })
                                    .map_err(|error| error.to_string())
                            }
                            None => Ok(None),
                        }
                    });
                match result {
                    Ok(Some((session_id, seq, mut event))) => {
                        preserve_shared_library(&mut event, live_menus.get(&session_id));
                        if event.kind == EventKind::SessionMenu {
                            take_menu(&store, &mut live_menus, &session_id, &mut event);
                        }
                        publish_event(&global, &sessions, session_id, seq, event.clone());
                        let _ = reply.send(Ok(Some(event)));
                    }
                    Ok(None) => {
                        let _ = reply.send(Ok(None));
                    }
                    Err(error) => {
                        agent_lifecycles = lifecycle_before;
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Command::AppendMany(events, batch, reply) => {
                let lifecycle_before = agent_lifecycles.clone();
                let prepared = with_kept_notices(&store, events)
                    .and_then(|events| {
                        events
                            .into_iter()
                            .map(|event| canonical_event(&store, &mut agent_lifecycles, event))
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .map(|mut prepared| {
                        name_agents_started_in_batch(&mut prepared);
                        prepared
                    });
                let result = prepared.and_then(|prepared| {
                    store
                        .begin_event_batch()
                        .map_err(|error| error.to_string())?;
                    let mut next = HashMap::<String, i64>::new();
                    let mut stored = Vec::new();
                    for (session_id, event) in prepared.into_iter().flatten() {
                        let seq = match next.get(&session_id).copied() {
                            Some(seq) => seq,
                            None => match store.next_seq(&session_id) {
                                Ok(seq) => seq,
                                Err(error) => {
                                    store.rollback_event_batch();
                                    return Err(error.to_string());
                                }
                            },
                        };
                        match persist_event(&store, &session_id, event, seq) {
                            Ok(Some((seq, event))) => {
                                next.insert(session_id.clone(), seq + 1);
                                stored.push((session_id, seq, event));
                            }
                            Ok(None) => {}
                            Err(error) => {
                                store.rollback_event_batch();
                                return Err(error.to_string());
                            }
                        }
                    }
                    if let Batch::MoveProvider { session_id, provider } = &batch {
                        // session.started has already detached the old external ID
                        // and saved its alias under the original provider.
                        let patch = SessionPatch { provider: Some(provider.clone()), ..Default::default() };
                        if let Err(error) = store.update_session(session_id, patch, None)
                            .and_then(|_| store.mark_imported(session_id))
                        {
                            store.rollback_event_batch();
                            return Err(error.to_string());
                        }
                    }
                    if let Err(error) = store.commit_event_batch() {
                        store.rollback_event_batch();
                        return Err(error.to_string());
                    }
                    Ok(stored)
                });
                match result {
                    Ok(mut stored) => {
                        if let Batch::MoveProvider { session_id, .. } = &batch {
                            live_menus.remove(session_id);
                        }
                        let count = stored.len();
                        for (session_id, _, event) in &mut stored {
                            preserve_shared_library(event, live_menus.get(session_id));
                            if event.kind == EventKind::SessionMenu {
                                take_menu(&store, &mut live_menus, session_id, event);
                            }
                        }
                        if matches!(batch, Batch::Replay) {
                            let mut ranges = HashMap::<String, (i64, i64, Event)>::new();
                            for (session_id, seq, event) in stored {
                                ranges
                                    .entry(session_id)
                                    .and_modify(|range| {
                                        range.1 = seq;
                                        range.2 = event.clone();
                                    })
                                    .or_insert((seq, seq, event));
                            }
                            for (session_id, (from, through, event)) in ranges {
                                if let Some(sender) = sessions.lock().unwrap().get(&session_id) {
                                    let _ = sender.send(SessionUpdate::ReplayCommitted {
                                        from,
                                        through,
                                    });
                                }
                                let _ = global.send(StoreUpdate {
                                    session_id,
                                    seq: through,
                                    event,
                                    batch_from: Some(from),
                                });
                            }
                        } else {
                            for (session_id, seq, event) in stored {
                                publish_event(&global, &sessions, session_id, seq, event);
                            }
                        }
                        let _ = reply.send(Ok(count));
                    }
                    Err(error) => {
                        // Canonicalization advances the in-memory agent state.
                        // A failed SQLite batch did not make those transitions
                        // durable, so its lifecycle must fail atomically too.
                        agent_lifecycles = lifecycle_before;
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Command::EventCount(session_id, reply) => {
                respond(reply, store.event_count(&session_id))
            }
            Command::TimelineCount(session_id, reply) => {
                respond(reply, store.timeline_count(&session_id))
            }
            Command::FollowedTo(session_id, reply) => {
                respond(reply, store.followed_to(&session_id))
            }
            Command::ImportedBy(session_id, reply) => {
                respond(reply, store.imported_by(&session_id))
            }
            Command::MoveSession(session_id, cwd, reply) => {
                respond(reply, store.move_session(&session_id, &cwd))
            }
            Command::MarkImported(session_id, reply) => {
                respond(reply, store.mark_imported(&session_id).map(|_| ()))
            }
            Command::RememberFollowed(session_id, at, reply) => {
                respond(reply, store.remember_followed(&session_id, at).map(|_| ()))
            }
            Command::WasDrivenHere(session_id, reply) => {
                respond(reply, store.was_driven_here(&session_id))
            }
            Command::BeginDriving(session_id, from, reply) => {
                respond(reply, store.begin_driving(&session_id, from).map(|_| ()))
            }
            Command::EndDriving(session_id, reply) => {
                respond(reply, store.end_driving(&session_id).map(|_| ()))
            }
            Command::DrivenFrom(session_id, reply) => {
                respond(reply, store.driven_from(&session_id))
            }
            Command::StillDriving(reply) => respond(reply, store.still_driving()),
            Command::SessionStatus(session_id, reply) => {
                respond(reply, store.session_status(&session_id))
            }
            Command::NoteSummaryRun(project, session_id, at, ms, reply) => respond(
                reply,
                store.note_summary_run(&project, &session_id, &at, ms),
            ),
            Command::SummaryRuns(project, limit, reply) => {
                respond(reply, store.summary_runs(&project, limit))
            }
            Command::QueueMessage(session_id, id, text, images, parts, from, at, reply) => respond(
                reply,
                store.queue_message(&session_id, &id, &text, &images, parts.as_ref(), from.as_ref(), &at),
            ),
            Command::QueuedMessages(session_id, reply) => {
                respond(reply, store.queued_messages(&session_id))
            }
            Command::TakeHeld(session_id, id, reply) => {
                respond(reply, store.take_queued(&session_id, id.as_deref()))
            }
            Command::ReleaseHeld(id, reply) => respond(reply, store.release_queued(&id)),
            Command::PutFirst(session_id, id, reply) => {
                respond(reply, store.put_first(&session_id, &id))
            }
            Command::UnpushHeld(session_id, reply) => {
                respond(reply, store.unpush_queued(&session_id))
            }
            Command::DropHeld(session_id, id, reply) => {
                respond(reply, store.drop_queued(&session_id, &id))
            }
            Command::ForgetHeld(id, reply) => respond(reply, store.forget_queued(&id)),
            Command::SteeringMenu(session_id, reply) => {
                respond(reply, steering_menu(&store, &live_menus, &session_id))
            }
            Command::OfferedMenu(session_id, reply) => {
                let _ = reply.send(Ok(offered_menu(&store, &live_menus, &session_id)));
            }
            Command::OfferCatalogue(session_id, menu, shared, reply) => {
                let answered = menu.is_some();
                if let Some(menu) = &menu {
                    remember_catalogue(&store, &session_id, menu);
                }
                // A chat whose own session named the provider's models and
                // commands -- one that woke meanwhile -- already shows them.
                // Any other, asleep, stopped or failed, is offered these. Never
                // made the chat's live menu: what it is set to stays its own,
                // and what a sent command is checked against stays its own
                // session's (bw-zldt.2, bw-2m8so.1).
                // One whose own menu is older than this answer is offered it
                // too: it was asked because a CLI update made its lists stale.
                // So is any chat when asking gave up, so its menu stops saying
                // the answer is on its way.
                let lacking = !answered
                    || live_menus.get(&session_id).is_none_or(|own| {
                        !said(own, "models") || !names_provider_commands(own) || kept_is_newer(&store, &session_id, own)
                    });
                let offered = lacking
                    .then(|| {
                        live_steering_menu(&store, &live_menus, &session_id).or_else(|| {
                            // Nothing kept to show but the library: still a menu
                            // that no longer says it is waiting.
                            (!answered)
                                .then(|| {
                                    serde_json::from_value(serde_json::json!({
                                        "type":"session.menu", "sessionId":session_id, "seq":0,
                                        "at":chrono::Utc::now().to_rfc3339(), "commands":[]
                                    }))
                                    .ok()
                                })
                                .flatten()
                        })
                    })
                    .flatten();
                let result = match offered {
                    None => Ok(()),
                    Some(mut offered) => {
                        let mut commands = offered
                            .fields
                            .get("commands")
                            .and_then(serde_json::Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        if !commands.iter().any(|command| command["execution"] == "shared") {
                            commands.extend(shared);
                        }
                        offered.fields.insert("commands".into(), serde_json::json!(commands));
                        store
                            .next_seq(&session_id)
                            .and_then(|seq| persist_event(&store, &session_id, offered, seq))
                            .map(|stored| {
                                if let Some((seq, event)) = stored {
                                    publish_event(&global, &sessions, session_id, seq, event);
                                }
                            })
                            .map_err(|error| error.to_string())
                    }
                };
                let _ = reply.send(result);
            }
            Command::Shutdown => break,
            Command::AppendIfStateAt(..) => unreachable!("made an append above"),
        }
        drop(live_menus);
    }
}

/// One self-consistent cold-chat read on a reader. The history, page and
/// subagents are read in one read transaction, so an append lands wholly before
/// or wholly after the page's `newest_seq`, which the stream uses as its
/// watermark. A chat whose id rows are not filled yet is read without filling
/// them; the writer's background fill does that.
fn snapshot(store: &Store, menus: &LiveMenus, session_id: &str) -> rusqlite::Result<SnapshotParts> {
    let menus = menus.lock().unwrap().clone();
    store.begin_read()?;
    let result = (|| {
        let started = std::time::Instant::now();
        let live = live_steering_menu(store, &menus, session_id);
        let history = view_with_live_menu(store.view_events(session_id)?, live.as_ref());
        let after_history = started.elapsed();
        let page = store.transcript_items(session_id, None, 40)?;
        let after_page = started.elapsed();
        let (agents, finished_agent_count) = store.snapshot_agents(session_id)?;
        tracing::info!(
            session_id,
            history_ms = after_history.as_millis(),
            page_ms = (after_page - after_history).as_millis(),
            agents_ms = (started.elapsed() - after_page).as_millis(),
            "bounded snapshot phases"
        );
        Ok(SnapshotParts {
            history,
            page,
            agents,
            finished_agent_count,
        })
    })();
    let _ = store.end_read();
    result
}

#[cfg(test)]
mod open_cost_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::Ordering;

    async fn list_open_tasks(database: &ChatDb) -> usize {
        database.read_tasks(|store| crate::workbench::tasks::list(store.connection(), None, None).map(|t| t.len())).await.unwrap()
    }

    /// Reads and writes passed through a wrapper such as `read_tasks` are
    /// counted in the I/O report under the function that asked for them, not
    /// under the wrapper or the database thread.
    #[tokio::test]
    async fn the_io_report_names_the_function_that_asked_for_each_read_and_write() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();

        list_open_tasks(&database).await;
        database.write_tasks(|store| store.connection().execute_batch("SELECT 1")).await.unwrap().unwrap();
        database.notices().await.unwrap();

        let names: Vec<String> = crate::io_count::report().into_iter().map(|job| job.name).collect();
        for expected in [
            "chat db read: tests::list_open_tasks",
            "chat db write: tests::the_io_report_names_the_function_that_asked_for_each_read_and_write",
            "chat db: Notices",
        ] {
            assert!(names.iter().any(|name| name == expected), "{expected} is not in the I/O report: {names:?}");
        }
    }

    /// The record goes through the actor the way every other write does, so a
    /// route can reach it without touching the connection (bw-altj).
    #[tokio::test]
    async fn what_has_been_said_about_a_chat_reads_back_through_the_actor() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&directory);

        assert!(
            database.notices().await.unwrap().is_empty(),
            "a fresh database had something to say already"
        );

        database
            .mark_read(
                vec![
                    ("chat-1".to_string(), "errored".to_string()),
                    ("chat-2".to_string(), "idle".to_string()),
                ],
                "2026-09-22T00:00:00Z".to_string(),
            )
            .await
            .unwrap();
        database
            .mark_announced(
                "chat-1".to_string(),
                "waiting_permission".to_string(),
                "2026-09-22T00:01:00Z".to_string(),
            )
            .await
            .unwrap();

        let notices = database.notices().await.unwrap();
        assert_eq!(notices.len(), 2, "clearing two chats wrote {} rows", notices.len());
        assert_eq!(notices["chat-1"].read_state.as_deref(), Some("errored"));
        assert_eq!(
            notices["chat-1"].announced_state.as_deref(),
            Some("waiting_permission")
        );
        assert_eq!(notices["chat-2"].read_state.as_deref(), Some("idle"));
        assert_eq!(notices["chat-2"].announced_state, None);
    }

    fn event(id: usize) -> Event {
        serde_json::from_value(json!({
            "type": "notice", "sessionId": "chat-1", "seq": 999,
            "at": "2026-08-30T00:00:00.000Z", "text": format!("event {id}"),
            "providerEvent": {
                "provider": "codex", "threadId": "thread-1",
                "eventId": format!("event-{id}"), "delivery": "live"
            }
        }))
        .unwrap()
    }

    fn live_event(update: SessionUpdate) -> Event {
        match update {
            SessionUpdate::Event(event) => event,
            SessionUpdate::ReplayCommitted { .. } => panic!("expected a live event"),
        }
    }

    #[test]
    fn provider_refresh_preserves_the_connections_shared_guidance() {
        let previous: Event = serde_json::from_value(json!({"type":"session.menu","sessionId":"chat-1","sharedLibrary":{"revision":"one"},"commands":[{"name":"skill:review","execution":"shared"}]})).unwrap();
        let mut refreshed: Event = serde_json::from_value(json!({"type":"session.menu","sessionId":"chat-1","commands":[{"name":"compact"}]})).unwrap();
        preserve_shared_library(&mut refreshed, Some(&previous));
        assert_eq!(refreshed.fields["sharedLibrary"]["revision"], "one");
        assert_eq!(refreshed.fields["commands"].as_array().unwrap().len(), 2);
        preserve_shared_library(&mut refreshed, Some(&previous));
        assert_eq!(refreshed.fields["commands"].as_array().unwrap().len(), 2);
        refreshed.fields.insert("sharedLibrary".into(), json!({"revision":"two"}));
        preserve_shared_library(&mut refreshed, Some(&previous));
        assert_eq!(refreshed.fields["sharedLibrary"]["revision"], "two");
    }

    #[test]
    fn a_saved_chat_reuses_only_its_providers_live_steering_catalogue() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::fixture(&directory);
        let session = |id: &str, provider: &str| Session {
            id: id.into(), provider: provider.into(), external_id: Some(format!("thread-{id}")),
            project_id: "project".into(), project_path: "/project".into(), cwd: "/project".into(),
            model: None, permission_mode: "on-request".into(), effort: None,
            collaboration_mode: None, profile: None, title: None, state: "dormant".into(),
            origin: "app".into(), created_at: "2026-09-14T00:00:00Z".into(),
            last_active_at: "2026-09-14T00:00:00Z".into(), last_spoke_at: None, begun_by: None, named_by_owner: false, auto_approve: false,
            parent_session_id: None,
            workers: None,
        };
        for row in [session("open", "codex"), session("saved", "codex"), session("other", "claude")] {
            store.create_session(&row).unwrap();
        }
        let menu: Event = serde_json::from_value(json!({
            "type":"session.menu", "sessionId":"open", "seq":7, "at":"2026-09-14T01:00:00Z",
            "models":[{"value":"gpt-5.6-sol","displayName":"GPT 5.6 Sol"}],
            "efforts":[{"value":"high","displayName":"High"}],
            "permissionModes":["on-request","never"],
            "collaborationModes":[{"value":"default","displayName":"Default"}],
            "commands":[{"name":"project-only"},{"name":"skill:private","execution":"shared"}], "skills":["private"], "sharedLibrary":{"revision":"private"},
            "agentDefinitions":[{"name":"worker"}],
            "configOptions":[{"id":"fast","currentValue":true}]
        })).unwrap();
        let live = HashMap::from([("open".to_string(), menu)]);
        let pinned: Event = serde_json::from_value(json!({
            "type":"session.pinned", "sessionId":"saved", "seq":1, "at":"2026-09-14T00:30:00Z",
            "permissionMode":null, "model":null, "effort":null, "collaborationMode":null,
            "configOptions":[{"id":"fast","currentValue":false}]
        })).unwrap();
        assert!(store.append_event(&pinned).unwrap());

        let restored = live_steering_menu(&store, &live, "saved").unwrap();
        assert_eq!(restored.fields["sessionId"], "saved");
        assert_eq!(restored.fields["models"][0]["value"], "gpt-5.6-sol");
        assert_eq!(restored.fields["efforts"][0]["value"], "high");
        for private in ["skills", "agentDefinitions", "sharedLibrary"] {
            assert!(restored.fields.get(private).is_none(), "{private} leaked between chats");
        }
        // The provider's own commands are listed for a slash; Atelier's are
        // read afresh from the library, not borrowed (bw-zldt.2).
        assert_eq!(restored.fields["commands"], json!([{"name":"project-only"}]));
        // The option is the provider's, so a stopped chat can be set with it;
        // the value is the one this chat chose, not the chat it came from.
        assert_eq!(restored.fields["configOptions"], json!([{"id":"fast","currentValue":false}]));
        assert!(live_steering_menu(&store, &live, "other").is_none());
    }

    /// Reopening a chat imports its history, and the menu the import writes
    /// names no models. It used to replace the full lists both in the open
    /// chat and in what every stopped chat on the account is offered, so a
    /// chat could pick only Default or the model it was on, and no effort
    /// (bw-2m8so.1).
    #[test]
    fn an_imported_chats_menu_neither_hides_nor_erases_the_providers_lists() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::fixture(&directory);
        let session = |id: &str| Session {
            id: id.into(), provider: "claude".into(), external_id: Some(format!("thread-{id}")),
            project_id: "here".into(), project_path: "/here".into(), cwd: "/here".into(),
            model: Some("fable".into()), permission_mode: "default".into(), effort: None,
            collaboration_mode: None, profile: Some("azeem".into()), title: None, state: "dormant".into(),
            origin: "app".into(), created_at: "2026-10-06T00:00:00Z".into(),
            last_active_at: "2026-10-06T00:00:00Z".into(), last_spoke_at: None, begun_by: None, named_by_owner: false, auto_approve: false,
            parent_session_id: None,
            workers: None,
        };
        for id in ["spoke", "imported", "haiku"] {
            store.create_session(&session(id)).unwrap();
        }
        let menu = |id: &str, fields: serde_json::Value| -> Event {
            let mut event = json!({"type":"session.menu", "sessionId":id, "seq":1, "at":"2026-10-06T01:00:00Z"});
            event.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
            serde_json::from_value(event).unwrap()
        };
        let mut live = HashMap::new();
        let mut spoke = menu("spoke", json!({
            "models":[{"value":"default"},{"value":"opus"},{"value":"fable"}],
            "efforts":[{"value":"low"},{"value":"high"}],
            "permissionModes":["default","plan"],
            "commands":[{"name":"review"}]
        }));
        take_menu(&store, &mut live, "spoke", &mut spoke);

        // What an import writes before any agent is asked.
        let mut imported = menu("imported", json!({
            "commands":[], "skills":[], "models":[], "efforts":[],
            "permissionModes":["default","acceptEdits"], "agentControls":["stop"]
        }));
        take_menu(&store, &mut live, "imported", &mut imported);

        // The chat open on it is handed the provider's lists, not empty ones.
        assert_eq!(imported.fields["models"].as_array().unwrap().len(), 3);
        assert_eq!(imported.fields["efforts"][1]["value"], "high");
        assert_eq!(imported.fields["commands"][0]["name"], "review");
        // What the import did say stays its own.
        assert_eq!(imported.fields["permissionModes"], json!(["default","acceptEdits"]));
        assert_eq!(imported.fields["agentControls"], json!(["stop"]));
        assert_eq!(live_steering_menu(&store, &live, "imported").unwrap().fields["models"], spoke.fields["models"]);
        // And it did not wipe what every stopped chat is offered after a restart.
        let restarted = live_steering_menu(&store, &HashMap::new(), "haiku").unwrap();
        assert_eq!(restarted.fields["models"].as_array().unwrap().len(), 3);
        assert_eq!(restarted.fields["efforts"].as_array().unwrap().len(), 2);

        // A menu that names models is the provider's whole answer: a model
        // with no effort levels shows none.
        let mut haiku = menu("haiku", json!({
            "models":[{"value":"haiku"}], "efforts":[], "commands":[{"name":"review"}]
        }));
        take_menu(&store, &mut live, "haiku", &mut haiku);
        assert_eq!(haiku.fields["efforts"], json!([]));
    }

    /// A CLI update brings new models. A chat that announced its menu before
    /// the update kept offering the old models after a newer chat on the same
    /// account and project announced the new ones.
    #[test]
    fn an_older_chats_menu_takes_the_models_a_newer_chat_announced() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::fixture(&directory);
        let session = |id: &str, project: &str| Session {
            id: id.into(), provider: "codex".into(), external_id: Some(format!("thread-{id}")),
            project_id: project.into(), project_path: format!("/{project}"), cwd: format!("/{project}"),
            model: None, permission_mode: "default".into(), effort: None,
            collaboration_mode: None, profile: Some("azeem".into()), title: None, state: "dormant".into(),
            origin: "app".into(), created_at: "2026-12-01T00:00:00Z".into(),
            last_active_at: "2026-12-01T00:00:00Z".into(), last_spoke_at: None, begun_by: None, named_by_owner: false, auto_approve: false,
            parent_session_id: None,
            workers: None,
        };
        for row in [session("old", "here"), session("new", "here"), session("elsewhere", "there")] {
            store.create_session(&row).unwrap();
        }
        let menu = |id: &str, at: &str, models: &[&str]| -> Event {
            serde_json::from_value(json!({
                "type":"session.menu", "sessionId":id, "seq":1, "at":at,
                "models": models.iter().map(|m| json!({"value":m,"displayName":m})).collect::<Vec<_>>(),
                "commands":[{"name":"compact"}],
                "configOptions":[{"id":"fast-mode","name":"Fast mode","type":"boolean","currentValue":true}]
            }))
            .unwrap()
        };
        let mut live = HashMap::new();
        let mut old = menu("old", "2026-12-01T01:00:00Z", &["gpt-6-astra"]);
        take_menu(&store, &mut live, "old", &mut old);
        let mut far = menu("elsewhere", "2026-12-01T01:00:00Z", &["gpt-6-astra"]);
        take_menu(&store, &mut live, "elsewhere", &mut far);
        let mut new = menu("new", "2026-12-17T21:00:00Z", &["gpt-6.3-astra", "gpt-6-astra"]);
        take_menu(&store, &mut live, "new", &mut new);

        let shown = live_steering_menu(&store, &live, "old").unwrap();
        assert_eq!(shown.fields["models"][0]["value"], "gpt-6.3-astra");
        // What the old chat set stays its own.
        assert_eq!(shown.fields["configOptions"][0]["currentValue"], true);
        // Another project can limit its models, so its list is not taken.
        let other = live_steering_menu(&store, &live, "elsewhere").unwrap();
        assert_eq!(other.fields["models"], json!([{"value":"gpt-6-astra","displayName":"gpt-6-astra"}]));
    }

    /// A kept catalogue is stale when a different CLI build told it, and one
    /// kept before builds were recorded is stale once.
    #[test]
    fn a_catalogue_from_another_cli_build_is_stale() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::fixture(&directory);
        let session = Session {
            id: "chat".into(), provider: "codex".into(), external_id: Some("thread-chat".into()),
            project_id: "here".into(), project_path: "/here".into(), cwd: "/here".into(),
            model: None, permission_mode: "default".into(), effort: None,
            collaboration_mode: None, profile: None, title: None, state: "dormant".into(),
            origin: "app".into(), created_at: "2026-12-01T00:00:00Z".into(),
            last_active_at: "2026-12-01T00:00:00Z".into(), last_spoke_at: None, begun_by: None, named_by_owner: false, auto_approve: false,
            parent_session_id: None,
            workers: None,
        };
        store.create_session(&session).unwrap();
        // Nothing kept: nothing to refresh.
        assert!(!store.catalogue_is_stale("chat", Some("codex-0.178")).unwrap());
        let menu = json!({"type":"session.menu","sessionId":"chat","at":"2026-12-01T01:00:00Z","models":[{"value":"gpt-6-astra"}]});
        store.remember_catalogue_from(&session, &menu, None).unwrap();
        assert!(store.catalogue_is_stale("chat", Some("codex-0.178")).unwrap());
        store.remember_catalogue_from(&session, &menu, Some("codex-0.153")).unwrap();
        assert!(store.catalogue_is_stale("chat", Some("codex-0.178")).unwrap());
        store.remember_catalogue_from(&session, &menu, Some("codex-0.178")).unwrap();
        assert!(!store.catalogue_is_stale("chat", Some("codex-0.178")).unwrap());
        // No CLI found: nothing can be asked, so nothing is stale.
        assert!(!store.catalogue_is_stale("chat", None).unwrap());
    }

    /// A restart forgets every live menu. A stopped chat still has the
    /// choices its provider offered last time, so its effort and Fast mode
    /// can be set before the message that wakes it (bw-y5dc.1).
    #[test]
    fn a_stopped_chat_is_offered_its_providers_last_menu_after_a_restart() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("workbench.db")).unwrap();
        let session = |id: &str, project: &str, profile: Option<&str>| Session {
            id: id.into(), provider: "claude".into(), external_id: Some(format!("thread-{id}")),
            project_id: project.into(), project_path: format!("/{project}"), cwd: format!("/{project}"),
            model: None, permission_mode: "default".into(), effort: None,
            collaboration_mode: None, profile: profile.map(str::to_string), title: None, state: "dormant".into(),
            origin: "app".into(), created_at: "2026-09-14T00:00:00Z".into(),
            last_active_at: "2026-09-14T00:00:00Z".into(), last_spoke_at: None, begun_by: None, named_by_owner: false, auto_approve: false,
            parent_session_id: None,
            workers: None,
        };
        for row in [
            session("spoke", "here", None),
            session("stopped", "here", None),
            session("elsewhere", "there", None),
            session("other-account", "here", Some("work")),
        ] {
            store.create_session(&row).unwrap();
        }
        let menu = json!({
            "type":"session.menu", "sessionId":"spoke", "seq":3, "at":"2026-09-14T01:00:00Z",
            "models":[{"value":"default","displayName":"Default"}],
            "efforts":[{"value":"default","displayName":"Default"},{"value":"high","displayName":"High"}],
            "commands":[{"name":"project-only"},{"name":"skill:review","execution":"shared"}],
            "configOptions":[
                {"id":"fast-mode","name":"Fast mode","type":"boolean","currentValue":true},
                {"id":"agent","type":"select","currentValue":"default","options":[{"value":"reviewer"}]}
            ]
        });
        store.remember_provider_catalogue("spoke", &menu).unwrap();
        let nothing_live = HashMap::new();

        let offered = live_steering_menu(&store, &nothing_live, "stopped").unwrap();
        assert_eq!(offered.kind, EventKind::SessionMenu);
        assert_eq!(offered.fields["sessionId"], "stopped");
        assert_eq!(offered.fields["efforts"][1]["value"], "high");
        assert_eq!(offered.fields["configOptions"][0]["id"], "fast-mode");
        // The chat that spoke had Fast mode on; this one never set it, so it
        // shows what its own agent will start at.
        assert_eq!(offered.fields["configOptions"][0]["currentValue"], false);
        assert_eq!(offered.fields["configOptions"][1]["currentValue"], "reviewer");
        // What the user could type is still listed after a restart (bw-zldt.2).
        assert_eq!(offered.fields["commands"], json!([{"name":"project-only"}]));
        // A later menu sent before the adapter named its commands changes the
        // choices and keeps the commands already written.
        let mut early = menu.clone();
        early["commands"] = json!([{"name":"skill:review","execution":"shared"}]);
        early["efforts"] = json!([{"value":"default","displayName":"Default"},{"value":"max","displayName":"Max"}]);
        store.remember_provider_catalogue("spoke", &early).unwrap();
        let offered = live_steering_menu(&store, &nothing_live, "stopped").unwrap();
        assert_eq!(offered.fields["efforts"][1]["value"], "max");
        assert_eq!(offered.fields["commands"], json!([{"name":"project-only"}]));
        // One that names them replaces them.
        early["commands"] = json!([{"name":"compact"}]);
        store.remember_provider_catalogue("spoke", &early).unwrap();
        let offered = live_steering_menu(&store, &nothing_live, "stopped").unwrap();
        assert_eq!(offered.fields["commands"], json!([{"name":"compact"}]));

        // Another project may allow its provider different things.
        assert!(live_steering_menu(&store, &nothing_live, "elsewhere").is_none());

        // Another account is another provider install as far as this knows.
        assert!(live_steering_menu(&store, &nothing_live, "other-account").is_none());
        assert_eq!(offered_menu(&store, &nothing_live, "stopped")["configOptions"][0]["id"], "fast-mode");
    }

    /// Worktrees of one project can each hold commands of their own, so a
    /// stopped chat lists its own folder's and never another's (bw-zldt.2).
    #[test]
    fn each_folder_of_a_project_keeps_its_own_provider_commands() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let store = Store::open(&path).unwrap();
        let session = |id: &str, cwd: &str| Session {
            id: id.into(), provider: "claude".into(), external_id: Some(format!("thread-{id}")),
            project_id: "project".into(), project_path: "/repo".into(), cwd: cwd.into(),
            model: None, permission_mode: "default".into(), effort: None,
            collaboration_mode: None, profile: None, title: None, state: "dormant".into(),
            origin: "app".into(), created_at: "now".into(), last_active_at: "now".into(),
            last_spoke_at: None, begun_by: None, named_by_owner: false, auto_approve: false,
            parent_session_id: None,
            workers: None,
        };
        for row in [
            session("main", "/repo"),
            session("tree", "/repo/worktrees/a"),
            session("main-stopped", "/repo"),
            session("tree-stopped", "/repo/worktrees/a"),
            session("elsewhere", "/repo/worktrees/b"),
        ] {
            store.create_session(&row).unwrap();
        }
        let menu = |id: &str, command: &str| json!({
            "type":"session.menu", "sessionId":id, "seq":1, "at":"now",
            "models":[{"value":"default","displayName":"Default"}],
            "commands":[{"name":command}]
        });
        store.remember_provider_catalogue("main", &menu("main", "main-only")).unwrap();
        store.remember_provider_catalogue("tree", &menu("tree", "tree-only")).unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        let nothing_live = HashMap::new();
        let listed = |id: &str| live_steering_menu(&store, &nothing_live, id).unwrap().fields.get("commands").cloned();
        assert_eq!(listed("main-stopped"), Some(json!([{"name":"main-only"}])));
        assert_eq!(listed("tree-stopped"), Some(json!([{"name":"tree-only"}])));
        assert_eq!(listed("elsewhere"), None, "a folder never asked lists none, so it asks");

        // A live chat in another folder lends its choices, not its commands.
        let live = HashMap::from([("tree".to_string(), serde_json::from_value::<Event>(menu("tree", "tree-only")).unwrap())]);
        let lent = live_steering_menu(&store, &live, "main-stopped").unwrap();
        assert_eq!(lent.fields["commands"], json!([{"name":"main-only"}]));
    }

    /// A catalogue kept before commands were kept says nothing a slash could
    /// list. Asking the provider on a stopped chat's behalf fills it, shows the
    /// stopped chat its commands with Atelier's, and gives them to a stopped
    /// chat whose own imported menu named none (bw-zldt.2).
    #[tokio::test]
    async fn a_catalogue_kept_before_commands_is_filled_by_asking_for_a_stopped_chat() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&directory);
        for id in ["old", "stopped", "imported"] {
            database.create_session(Session {
                id: id.into(), provider: "claude".into(), external_id: Some(format!("thread-{id}")),
                project_id: "here".into(), project_path: "/here".into(), cwd: "/here".into(),
                model: None, permission_mode: "default".into(), effort: None,
                collaboration_mode: None, profile: None, title: None, state: "dormant".into(),
                origin: "app".into(), created_at: "now".into(), last_active_at: "now".into(),
                last_spoke_at: None, begun_by: None, named_by_owner: false, auto_approve: false,
                parent_session_id: None,
                workers: None,
            }).await.unwrap();
        }
        let menu = |id: &str, commands: serde_json::Value| -> Event {
            serde_json::from_value(json!({
                "type":"session.menu", "sessionId":id, "seq":0, "at":"now",
                "models":[{"value":"default","displayName":"Default"}], "commands":commands
            })).unwrap()
        };
        // The shape a catalogue had before: models and no commands.
        database.append(menu("old", json!([]))).await.unwrap();
        database.append(menu("imported", json!([{"name":"skill:demo","execution":"shared"}]))).await.unwrap();
        // Restarted: nothing live, only what was kept.
        let database = { drop(database); ChatDb::open(&directory.path().join("workbench.db")).unwrap() };
        assert!(database.offered_menu("stopped".into()).await.unwrap().get("commands").is_none());

        let mut updates = database.subscribe_session("stopped");
        database.offer_catalogue(
            "stopped".into(),
            menu("stopped", json!([{"name":"compact"},{"name":"skill:stale","execution":"shared"}])),
            vec![json!({"name":"skill:demo","execution":"shared"})],
        ).await.unwrap();
        let SessionUpdate::Event(shown) = updates.recv().await.unwrap() else { panic!("no menu shown") };
        assert_eq!(shown.fields["commands"], json!([{"name":"compact"},{"name":"skill:demo","execution":"shared"}]));
        assert_eq!(shown.fields["models"][0]["value"], "default");
        assert_eq!(database.offered_menu("stopped".into()).await.unwrap()["commands"], json!([{"name":"compact"}]));
        // Kept, so the next restart does not need to ask.
        let database = { drop(database); ChatDb::open(&directory.path().join("workbench.db")).unwrap() };
        assert_eq!(database.offered_menu("stopped".into()).await.unwrap()["commands"], json!([{"name":"compact"}]));

        // A chat that stopped or failed rather than fell asleep is not awake
        // either, and is shown the same.
        for state in ["stopped", "errored"] {
            let id = format!("left-{state}");
            database.create_session(Session {
                id: id.clone(), provider: "claude".into(), external_id: Some(format!("thread-{id}")),
                project_id: "here".into(), project_path: "/here".into(), cwd: "/here".into(),
                model: None, permission_mode: "default".into(), effort: None,
                collaboration_mode: None, profile: None, title: None, state: state.into(),
                origin: "app".into(), created_at: "now".into(), last_active_at: "now".into(),
                last_spoke_at: None, begun_by: None, named_by_owner: false, auto_approve: false,
                parent_session_id: None,
                workers: None,
            }).await.unwrap();
            let mut updates = database.subscribe_session(&id);
            database.offer_catalogue(
                id.clone(),
                menu(&id, json!([{"name":"compact"}])),
                vec![json!({"name":"skill:demo","execution":"shared"})],
            ).await.unwrap();
            let SessionUpdate::Event(shown) = updates.recv().await.unwrap() else { panic!("no menu shown") };
            assert_eq!(shown.fields["commands"], json!([{"name":"compact"},{"name":"skill:demo","execution":"shared"}]), "{state}");
        }

        // Asking gave up, and nothing was ever kept for this folder: the chat
        // is still shown a menu, with the library, that no longer waits.
        database.create_session(Session {
            id: "never-answered".into(), provider: "claude".into(), external_id: None,
            project_id: "nowhere".into(), project_path: "/nowhere".into(), cwd: "/nowhere".into(),
            model: None, permission_mode: "default".into(), effort: None,
            collaboration_mode: None, profile: None, title: None, state: "dormant".into(),
            origin: "app".into(), created_at: "now".into(), last_active_at: "now".into(),
            last_spoke_at: None, begun_by: None, named_by_owner: false, auto_approve: false,
            parent_session_id: None,
            workers: None,
        }).await.unwrap();
        let mut updates = database.subscribe_session("never-answered");
        database.settle_menu("never-answered".into(), vec![json!({"name":"skill:demo","execution":"shared"})]).await.unwrap();
        let SessionUpdate::Event(shown) = updates.recv().await.unwrap() else { panic!("no menu shown") };
        assert_eq!(shown.kind, EventKind::SessionMenu);
        assert_eq!(shown.fields["commands"], json!([{"name":"skill:demo","execution":"shared"}]));
        assert!(shown.fields.get("commandsPending").is_none());
        assert!(database.offered_menu("never-answered".into()).await.unwrap().get("models").is_none(), "nothing was kept");
    }

    /// A reply streamed in small pieces costs the disk about what it says.
    ///
    /// Each piece was appended to the stored message by rewriting the whole
    /// message, so a reply wrote its own text a thousand times over: a
    /// 60 KB reply in 2,000 pieces cost 130 MB, 47 MB of it for storing the
    /// 2,000 events themselves. This reply is ten times as long. What the writer thread read and wrote is
    /// the kernel's own count for it.
    #[test]
    fn a_streamed_reply_is_not_rewritten_with_every_piece() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::fixture(&directory);
        let said = |kind: &str, fields: serde_json::Value| -> Event {
            let mut value = json!({"type":kind,"sessionId":"chat-1","seq":0,
                "at":"2026-09-04T00:00:00.000Z"});
            for (name, field) in fields.as_object().unwrap() {
                value[name] = field.clone();
            }
            serde_json::from_value(value).unwrap()
        };
        let mut seq = 0;
        let mut persist = |event: Event| {
            seq += 1;
            persist_event(&store, "chat-1", event, seq).unwrap();
        };
        let piece = "thirty characters of a reply. ".repeat(10);
        let before = crate::maintenance::thread_bytes();
        persist(said("message.started", json!({"messageId":"m1","role":"assistant"})));
        for _ in 0..2000 {
            persist(said("text.delta", json!({"messageId":"m1","text":piece})));
        }
        persist(said("message.completed", json!({"messageId":"m1"})));
        let wrote = crate::maintenance::thread_bytes().zip(before).map(|(now, before)| now - before);

        let found = store.search("thirty characters", 10).unwrap();
        assert_eq!(found[0].text.len(), piece.len() * 2000, "every piece is in the stored reply");
        if let Some(wrote) = wrote {
            assert!(
                wrote < 150 * 1024 * 1024,
                "a 600 KB reply in 2,000 pieces read and wrote {} MB",
                wrote / (1024 * 1024)
            );
        }
    }

    /// Everything ever said, in the table the search reads.
    ///
    /// A word reaches the record as a message that opens and then grows a few
    /// characters at a time, and the search is a `LIKE` over the whole
    /// sentence — so a chat whose words were never assembled has nothing to
    /// match, whatever it said. Nothing assembled them: `open_message` and
    /// `grow_message` were called by their own unit tests and by nothing else,
    /// and `/api/workbench/search` answered `[]` for every word in every chat
    /// on this machine (bw-t26l.20).
    #[test]
    fn what_a_chat_said_is_searchable_once_it_has_been_said() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::fixture(&directory);
        let said = |kind: &str, fields: serde_json::Value| -> Event {
            let mut value = json!({"type":kind,"sessionId":"chat-1","seq":0,
                "at":"2026-09-04T00:00:00.000Z"});
            for (name, field) in fields.as_object().unwrap() {
                value[name] = field.clone();
            }
            serde_json::from_value(value).unwrap()
        };

        let mut seq = 0;
        let mut persist = |event: Event| {
            seq += 1;
            persist_event(&store, "chat-1", event, seq).unwrap();
        };
        persist(said("message.started", json!({"messageId":"m1","role":"assistant"})));
        // A sentence in pieces, which is how one actually arrives.
        persist(said("text.delta", json!({"messageId":"m1","text":"The word is PERI"})));
        persist(said("text.delta", json!({"messageId":"m1","text":"WINKLE in spend-a."})));
        persist(said("message.completed", json!({"messageId":"m1"})));

        let found = store.search("PERIWINKLE", 10).unwrap();
        assert_eq!(found.len(), 1, "the word was said once and found {} times", found.len());
        assert_eq!(found[0].text, "The word is PERIWINKLE in spend-a.");
        assert_eq!(found[0].role, "assistant");
        // What the panel draws: the sentence, and the words as they were
        // written in it. Marking is done by finding the second inside the
        // first, so a hit that answers neither draws an empty mark — which is
        // what the search screen did (search-panel.tsx, `split`).
        assert_eq!(found[0].sentence, "The word is PERIWINKLE in spend-a.");
        assert_eq!(found[0].matched, "PERIWINKLE");

        // Asked for in lower case, marked as it was said.
        let lower = store.search("periwinkle", 10).unwrap();
        assert_eq!(lower[0].matched, "PERIWINKLE");
        assert!(lower[0].sentence.contains(&lower[0].matched));

        // A message the provider undid is one nobody said.
        persist(said("message.retracted", json!({"messageId":"m1"})));
        assert!(store.search("PERIWINKLE", 10).unwrap().is_empty());
    }

    /// A send, a stop and a status write finish while every reader is busy.
    ///
    /// The manager's report: when a big chat was being read the whole app
    /// hung, "i cant stop stuff, i can't send messages, i cant stop chats".
    /// Every read and write took turns on one thread, so a send waited for
    /// whatever page was being read. Reads now run beside the writer; here
    /// each reader is blocked for two seconds and the writes still come back at
    /// once (bw-0xeav.3).
    #[tokio::test]
    async fn a_send_and_a_stop_finish_while_every_reader_is_busy() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&directory);
        database.create_session(Session {
            id: "chat".into(), provider: "claude".into(), external_id: None,
            project_id: "here".into(), project_path: "/here".into(), cwd: "/here".into(),
            model: None, permission_mode: "default".into(), effort: None,
            collaboration_mode: None, profile: None, title: None, state: "running".into(),
            origin: "app".into(), created_at: "now".into(), last_active_at: "now".into(),
            last_spoke_at: None, begun_by: None, named_by_owner: false, auto_approve: false,
            parent_session_id: None,
            workers: None,
        }).await.unwrap();
        let (started, mut all_started) = tokio::sync::mpsc::unbounded_channel();
        let slow: Vec<_> = (0..READERS)
            .map(|_| {
                let database = database.clone();
                let started = started.clone();
                tokio::spawn(async move {
                    database
                        .read(move |store, _| {
                            let _ = started.send(());
                            std::thread::sleep(std::time::Duration::from_secs(2));
                            store.transcript_items("chat", None, 40)
                        })
                        .await
                })
            })
            .collect();
        for _ in 0..READERS {
            all_started.recv().await.unwrap();
        }

        let begun = std::time::Instant::now();
        let said: Event = serde_json::from_value(json!({
            "type":"message.started","sessionId":"chat","seq":0,"at":"now",
            "messageId":"m1","role":"user"
        }))
        .unwrap();
        assert!(database.append(said).await.unwrap().is_some());
        database
            .queue_message("chat".into(), "queued-1".into(), "and then".into(), json!([]), None, None, "now".into())
            .await
            .unwrap();
        database.becomes("chat", "idle").await;
        let took = begun.elapsed();
        assert!(
            took < std::time::Duration::from_millis(500),
            "the writes waited {took:?} behind the reads"
        );
        for read in slow {
            read.await.unwrap().unwrap();
        }
    }

    #[tokio::test]
    async fn workbench_core_actor_serializes_and_publishes_monotone_updates() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&directory);
        let mut chat = database.subscribe_session("chat-1");
        let mut all = database.subscribe_all();
        let mut tasks = Vec::new();
        for id in 0..20 {
            let database = database.clone();
            tasks.push(tokio::spawn(async move {
                database.append(event(id)).await.unwrap().unwrap()
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }

        let mut chat_seq = Vec::new();
        let mut all_seq = Vec::new();
        for _ in 0..20 {
            chat_seq.push(
                live_event(chat.recv().await.unwrap()).fields["seq"]
                    .as_i64()
                    .unwrap(),
            );
            all_seq.push(all.recv().await.unwrap().seq);
        }
        assert_eq!(chat_seq, (1..=20).collect::<Vec<_>>());
        assert_eq!(all_seq, chat_seq);
        assert_eq!(
            database
                .events_since("chat-1".into(), 0)
                .await
                .unwrap()
                .len(),
            20
        );

        // Live/replay duplication crosses the actor boundary once too.
        assert!(database.append(event(0)).await.unwrap().is_none());
        assert!(matches!(
            chat.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
    }

    #[tokio::test]
    async fn workbench_core_actor_commits_replay_batches_once_and_publishes_in_order() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
        let mut chat = database.subscribe_session("chat-1");

        let mut replay = (0..500).map(event).collect::<Vec<_>>();
        replay.push(event(499));
        assert_eq!(database.append_many(replay).await.unwrap(), 500);
        assert_eq!(database.event_count("chat-1".into()).await.unwrap(), 500);

        for expected in 1..=500 {
            let received = live_event(chat.recv().await.unwrap());
            assert_eq!(received.fields["seq"], expected);
        }
        assert!(matches!(
            chat.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
    }

    #[tokio::test]
    async fn historical_replay_publishes_one_authoritative_range() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&directory);
        let mut chat = database.subscribe_session("chat-1");
        let mut all = database.subscribe_all();

        assert_eq!(
            database
                .append_replay((0..500).map(event).collect())
                .await
                .unwrap(),
            500
        );
        assert_eq!(
            chat.recv().await.unwrap(),
            SessionUpdate::ReplayCommitted {
                from: 1,
                through: 500
            }
        );
        assert!(matches!(
            chat.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
        let update = all.recv().await.unwrap();
        assert_eq!(update.batch_from, Some(1));
        assert_eq!(update.seq, 500);
        assert!(matches!(
            all.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
    }

    /// A call that addresses a subagent by id (`SendMessage` `to`) is stored
    /// with that subagent's name, so the row says "Messaged Audit login" and
    /// not the id, live and after the chat is reopened. An id the chat has no
    /// subagent for is left as it is.
    #[tokio::test]
    async fn a_call_to_a_subagent_by_id_is_stored_with_its_name() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&directory);
        let at = "2026-12-04T00:00:00.000Z";
        let decode = |value| serde_json::from_value::<Event>(value).unwrap();
        database
            .append_many(vec![
                decode(json!({
                    "type":"agent.started","sessionId":"chat-1","seq":0,"at":at,
                    "agentId":"ad9933d27173998ba","toolCallId":"toolu_agent","kind":"subagent",
                    "what":"Audit login","agentType":"Explore","model":null
                })),
                decode(json!({
                    "type":"agent.finished","sessionId":"chat-1","seq":0,"at":at,
                    "agentId":"ad9933d27173998ba","state":"done","seconds":1,"tokens":1,
                    "calls":0,"model":null,"result":"Login is fine."
                })),
                decode(json!({
                    "type":"tool.started","sessionId":"chat-1","seq":0,"at":at,
                    "toolCallId":"toolu_send","name":"SendMessage","title":"SendMessage",
                    "parentToolCallId":null,"input":{"to":"ad9933d27173998ba","message":"Check logout"}
                })),
                decode(json!({
                    "type":"tool.started","sessionId":"chat-1","seq":0,"at":at,
                    "toolCallId":"toolu_other","name":"SendMessage","title":"SendMessage",
                    "parentToolCallId":null,"input":{"to":"nobody","message":"Hello"}
                })),
            ])
            .await
            .unwrap();
        let events = database.events_since("chat-1".into(), 0).await.unwrap();
        let addressee = |call: &str| {
            events
                .iter()
                .find(|event| event.fields.get("toolCallId").and_then(|v| v.as_str()) == Some(call))
                .and_then(|event| event.fields.get("addressee").cloned())
        };
        assert_eq!(addressee("toolu_send"), Some(json!("Audit login")));
        assert_eq!(addressee("toolu_other"), None);
    }

    #[tokio::test]
    async fn transcript_reset_rebuilds_subagent_lifecycle_and_private_history() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&directory);
        let at = "2026-09-02T00:00:00.000Z";
        let decode = |value| serde_json::from_value::<Event>(value).unwrap();

        database
            .append_many(vec![
                decode(json!({
                    "type":"agent.started","sessionId":"chat-1","seq":0,"at":at,
                    "agentId":"subagent","toolCallId":"old-call","kind":"subagent",
                    "what":"Inspect","agentType":null,"model":null
                })),
                decode(json!({
                    "type":"agent.finished","sessionId":"chat-1","seq":0,"at":at,
                    "agentId":"subagent","state":"done","seconds":1,"tokens":1,
                    "calls":0,"model":null,"result":"old"
                })),
            ])
            .await
            .unwrap();

        database
            .append_many(vec![
                decode(json!({
                    "type":"transcript.reset","sessionId":"chat-1","seq":0,"at":at
                })),
                decode(json!({
                    "type":"agent.started","sessionId":"chat-1","seq":0,"at":at,
                    "agentId":"subagent","toolCallId":"new-call","kind":"subagent",
                    "what":"Inspect again","agentType":null,"model":null
                })),
                decode(json!({
                    "type":"message.started","sessionId":"chat-1","seq":0,"at":at,
                    "messageId":"answer","role":"assistant","parentToolCallId":"new-call"
                })),
                decode(json!({
                    "type":"text.delta","sessionId":"chat-1","seq":0,"at":at,
                    "messageId":"answer","text":"restored"
                })),
                decode(json!({
                    "type":"message.completed","sessionId":"chat-1","seq":0,"at":at,
                    "messageId":"answer"
                })),
            ])
            .await
            .unwrap();

        let agents = database.projected_agents("chat-1".into()).await.unwrap();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0]["toolCallId"], "new-call");
        let page = database
            .agent_transcript_items("chat-1".into(), "new-call".into(), None, 40)
            .await
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0]["text"], "restored");
    }

    #[tokio::test]
    async fn workbench_core_actor_snapshots_facts_and_watermark_atomically() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&directory);
        database
            .create_session(Session {
                id: "chat-1".into(),
                provider: "codex".into(),
                external_id: Some("thread-1".into()),
                project_id: "project-1".into(),
                project_path: "/project".into(),
                cwd: "/project".into(),
                model: Some("gpt-5".into()),
                permission_mode: "on-request".into(),
                effort: Some("high".into()),
                collaboration_mode: None,
                profile: None,
                title: Some("Saved".into()),
                state: "dormant".into(),
                origin: "app".into(),
                created_at: "now".into(),
                last_active_at: "now".into(),
                last_spoke_at: None,
                begun_by: None,
                named_by_owner: false,
                auto_approve: false,
                parent_session_id: None,
                workers: None,
            })
            .await
            .unwrap();
        let menu: Event = serde_json::from_value(json!({
            "type":"session.menu","sessionId":"chat-1","seq":0,"at":"now",
            "models":[{"id":"gpt-5","label":"GPT-5"}]
        }))
        .unwrap();
        database.append(menu).await.unwrap();

        let snapshot = database.snapshot("chat-1".into()).await.unwrap();

        assert_eq!(snapshot.page.newest_seq, 1);
        assert!(snapshot
            .history
            .iter()
            .any(|event| event.kind == EventKind::SessionMenu
                && event.fields["seq"] == snapshot.page.newest_seq
                && event.fields["models"][0]["id"] == "gpt-5"));

        drop(database);
        let durable = Store::open(&directory.path().join("workbench.db")).unwrap();
        let stored = durable.view_events("chat-1").unwrap();
        let menu = stored
            .iter()
            .find(|event| event.kind == EventKind::SessionMenu)
            .unwrap();
        assert!(menu.fields.get("models").is_none());
        drop(durable);

        // The chat's history never holds the catalogue, but the reopened chat
        // is offered what its provider last announced, kept beside the chats
        // for exactly this, so it can be set before it is woken (bw-y5dc.1).
        let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
        let menus = database
            .snapshot("chat-1".into())
            .await
            .unwrap()
            .history
            .into_iter()
            .filter(|event| event.kind == EventKind::SessionMenu)
            .collect::<Vec<_>>();
        assert_eq!(menus.len(), 1);
        assert_eq!(menus[0].fields["models"][0]["id"], "gpt-5");
    }

    #[tokio::test]
    async fn pinned_nulls_leave_settings_untouched_while_provider_titles_persist() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&directory);
        database
            .create_session(Session {
                id: "chat-1".into(),
                provider: "codex".into(),
                external_id: Some("thread-1".into()),
                project_id: "project-1".into(),
                project_path: "/project".into(),
                cwd: "/project".into(),
                model: Some("gpt-5".into()),
                permission_mode: "on-request".into(),
                effort: Some("high".into()),
                collaboration_mode: Some("default".into()),
                profile: None,
                title: Some("Old title".into()),
                state: "idle".into(),
                origin: "app".into(),
                created_at: "now".into(),
                last_active_at: "now".into(),
                last_spoke_at: None,
                begun_by: None,
                named_by_owner: false,
                auto_approve: false,
                parent_session_id: None,
                workers: None,
            })
            .await
            .unwrap();
        let pinned: Event = serde_json::from_value(json!({
            "type":"session.pinned","sessionId":"chat-1","seq":0,"at":"later",
            "permissionMode":null,"model":null,"effort":null,"collaborationMode":null,
            "title":"Provider title"
        }))
        .unwrap();
        database.append(pinned).await.unwrap();
        let session = database
            .get_session("chat-1".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(session.title.as_deref(), Some("Provider title"));
        assert_eq!(session.model.as_deref(), Some("gpt-5"));
        assert_eq!(session.permission_mode, "on-request");
        assert_eq!(session.effort.as_deref(), Some("high"));
        assert_eq!(session.collaboration_mode.as_deref(), Some("default"));
    }

    #[tokio::test]
    async fn explicit_rename_survives_a_later_provider_title_and_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        let database = ChatDb::open(&path).unwrap();
        database.create_session(Session {
            id: "chat-1".into(), provider: "codex".into(), external_id: Some("thread-1".into()),
            project_id: "project-1".into(), project_path: "/project".into(), cwd: "/project".into(),
            model: Some("gpt-5".into()), permission_mode: "on-request".into(), effort: Some("high".into()),
            collaboration_mode: Some("default".into()), profile: None, title: Some("Generated title".into()),
            state: "idle".into(), origin: "app".into(), created_at: "now".into(), last_active_at: "now".into(),
            last_spoke_at: None, begun_by: None, named_by_owner: false, auto_approve: false,
            parent_session_id: None,
            workers: None,
        }).await.unwrap();
        for value in [
            json!({
                "type":"session.pinned","sessionId":"chat-1","seq":0,"at":"later",
                "permissionMode":null,"model":null,"effort":null,"collaborationMode":null,
                "title":"My title","titleSource":"user"
            }),
            json!({
                "type":"session.pinned","sessionId":"chat-1","seq":0,"at":"latest",
                "permissionMode":null,"model":null,"effort":null,"collaborationMode":null,
                "title":"Generated title","acp":{"sessionUpdate":"session_info_update"}
            }),
        ] {
            database.append(serde_json::from_value(value).unwrap()).await.unwrap();
        }

        assert_eq!(database.get_session("chat-1".into()).await.unwrap().unwrap().title.as_deref(), Some("My title"));
        assert_eq!(database.steering_menu("chat-1".into()).await.unwrap()["title"], "My title");
        drop(database);
        assert_eq!(ChatDb::open(&path).unwrap().get_session("chat-1".into()).await.unwrap().unwrap().title.as_deref(), Some("My title"));
    }

    #[tokio::test]
    async fn workbench_core_actor_last_handle_joins_its_owned_worker() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&directory);
        let stopped = database.stopped_flag();
        let clone = database.clone();
        drop(database);
        assert!(!stopped.load(Ordering::SeqCst));
        drop(clone);
        assert!(stopped.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn workbench_core_actor_keeps_agent_tombstones_across_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        {
            let database = ChatDb::open(&path).unwrap();
            for value in [
                json!({"type":"agent.started","sessionId":"chat","seq":0,"at":"now","agentId":"a","toolCallId":"t","kind":"subagent","what":"Inspect","agentType":null,"model":null}),
                json!({"type":"agent.finished","sessionId":"chat","seq":0,"at":"now","agentId":"a","state":"done","seconds":1,"tokens":2,"calls":3,"model":null,"result":"done"}),
            ] {
                database
                    .append(serde_json::from_value(value).unwrap())
                    .await
                    .unwrap();
            }
        }
        let database = ChatDb::open(&path).unwrap();
        let late:Event=serde_json::from_value(json!({"type":"agent.started","sessionId":"chat","seq":0,"at":"later","agentId":"a","toolCallId":"t","kind":"subagent","what":"Late","agentType":null,"model":null})).unwrap();
        assert!(database.append(late).await.unwrap().is_none());
    }

    /// A chat as an older build left it: `turns` turns, each with a tool call
    /// whose output is `output_bytes` long, and no id rows.
    fn unfilled_big_chat(path: &std::path::Path, chat: &str, turns: usize, output_bytes: usize) {
        let store = Store::open(path).unwrap();
        let output = "x".repeat(output_bytes);
        let mut seq = 0;
        store.begin_event_batch().unwrap();
        let mut append = |body: serde_json::Value| {
            seq += 1;
            let mut object = body.as_object().unwrap().clone();
            object.insert("sessionId".into(), json!(chat));
            object.insert("seq".into(), json!(seq));
            object.insert("at".into(), json!("2026-11-18T00:00:00Z"));
            assert!(store
                .append_event(&serde_json::from_value(serde_json::Value::Object(object)).unwrap())
                .unwrap());
        };
        for turn in 0..turns {
            for (role, id) in [("user", format!("ask-{turn}")), ("assistant", format!("say-{turn}"))] {
                append(json!({"type":"message.started","messageId":id,"role":role}));
                append(json!({"type":"text.delta","messageId":id,"text":format!("turn {turn}")}));
                append(json!({"type":"message.completed","messageId":id}));
            }
            let call = format!("call-{turn}");
            append(json!({"type":"tool.started","toolCallId":call,"name":"Bash","input":{"command":"ls"}}));
            append(json!({"type":"tool.completed","toolCallId":call,"status":"completed","output":output}));
        }
        store.commit_event_batch().unwrap();
    }

    /// Benchmark: the first open (snapshot) of a big chat with no id rows.
    /// One measured run; prints `open_ms=`.
    #[test]
    #[ignore]
    fn bench_first_open_of_an_unfilled_big_chat() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        unfilled_big_chat(&path, "big", 4_000, 16 * 1024);
        let reader = Store::open_reader(&path, Default::default()).unwrap();
        let menus: LiveMenus = Default::default();
        let started = std::time::Instant::now();
        let parts = snapshot(&reader, &menus, "big").unwrap();
        let took = started.elapsed();
        assert!(!parts.page.items.is_empty());
        println!("open_ms={:.1}", took.as_secs_f64() * 1000.0);
    }

    /// Thousands of chats, each still thinking after a long run of states, so
    /// the chat list's activity query has real work to do.
    fn many_busy_chats(path: &std::path::Path, chats: usize, states: usize) {
        let store = Store::open(path).unwrap();
        let detail = "d".repeat(512);
        store.begin_event_batch().unwrap();
        for chat in 0..chats {
            let id = format!("chat-{chat}");
            store
                .create_session(&Session {
                    id: id.clone(), provider: "claude".into(), external_id: Some(format!("thread-{id}")),
                    project_id: "here".into(), project_path: "/here".into(), cwd: "/here".into(),
                    model: None, permission_mode: "default".into(), effort: None,
                    collaboration_mode: None, profile: None, title: None, state: "dormant".into(),
                    origin: "app".into(), created_at: "2026-11-18T00:00:00Z".into(),
                    last_active_at: "2026-11-18T00:00:00Z".into(), last_spoke_at: None, begun_by: None,
                    named_by_owner: false, auto_approve: false, parent_session_id: None, workers: None,
                })
                .unwrap();
            for seq in 1..=states {
                let event: Event = serde_json::from_value(json!({
                    "type":"session.state","sessionId":format!("chat-{chat}"),"seq":seq,
                    "at":format!("2026-11-18T00:{:02}:00Z", seq % 60),
                    "state":"thinking","label":"Thinking","detail":detail
                }))
                .unwrap();
                assert!(store.append_event(&event).unwrap());
            }
        }
        store.commit_event_batch().unwrap();
    }

    /// A long read runs beside the writer: a send made while it runs comes
    /// back in a fraction of its time. The chat list's activity was once such
    /// a read and ran on the writer, so creating a chat, sending and stopping
    /// queued behind it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_send_made_while_a_long_read_runs_does_not_wait_for_it() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("workbench.db");
        many_busy_chats(&path, 6_000, 30);
        let database = ChatDb::open(&path).unwrap();
        let said = |id: &str| -> Event {
            serde_json::from_value(json!({
                "type":"message.started","sessionId":"fresh","seq":0,"at":"now",
                "messageId":id,"role":"user"
            }))
            .unwrap()
        };
        // The writer's first write may pay for work an open leaves it; pay
        // it before the timed send.
        let first = std::time::Instant::now();
        assert!(database.append(said("m0")).await.unwrap().is_some());
        println!("first_append_ms={:.1}", first.elapsed().as_secs_f64() * 1000.0);
        // Every state event's json, parsed: the read the list once was.
        let long_read = |database: ChatDb| async move {
            database
                .read(|store, _| {
                    store.connection().query_row(
                        "SELECT COUNT(json_extract(json,'$.detail')) FROM recorded_event
                          WHERE json_extract(json,'$.type')='session.state'",
                        [],
                        |row| row.get::<_, i64>(0),
                    )
                })
                .await
                .unwrap()
        };
        // Warm the cache so the timed run is the query, not the disk.
        let warm = std::time::Instant::now();
        assert_eq!(long_read(database.clone()).await, 180_000);
        let list_ms = warm.elapsed().as_secs_f64() * 1000.0;

        let list = tokio::spawn(long_read(database.clone()));
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        let submitted = std::time::Instant::now();
        assert!(database.append(said("m1")).await.unwrap().is_some());
        let append_ms = submitted.elapsed().as_secs_f64() * 1000.0;
        list.await.unwrap();
        println!("list_ms={list_ms:.1} append_ms={append_ms:.1}");
        assert!(
            list_ms > 50.0,
            "the read took only {list_ms:.1} ms, too fast to show anything waiting on it"
        );
        // When the send queues behind the list both replies leave within
        // microseconds of each other, so which future wakes first says
        // nothing; how long the send took does.
        assert!(
            append_ms < list_ms / 4.0,
            "the send waited {append_ms:.1} ms for a read of {list_ms:.1} ms"
        );
    }
}

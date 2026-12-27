//! Production provider factory and supervised native driver adapters.

use super::actor::ChatDb;
use super::codex::transport::CodexTransportConfig;
use super::metadata::conversation_title;
use super::protocol::{Command, CommandKind, Event};
use super::registry::{LaunchFuture, LaunchedSession, ProviderDriver, SessionFactory};
use super::store::{Session, SessionPatch};
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

#[derive(Clone)]
pub struct NativeProviderFactory {
    claude_config: PathBuf,
    /// Every account a chat can start on, which is where its starting model,
    /// effort and permission mode are read from.
    accounts: super::profiles::Profiles,
    imports: Arc<Mutex<HashMap<String, JoinHandle<()>>>>,
}

impl NativeProviderFactory {
    pub fn new(accounts: super::profiles::Profiles) -> Self {
        Self {
            claude_config: accounts.chat_dir("claude", None),
            accounts,
            imports: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    async fn schedule_import(&self, database: ChatDb, session: Session) {
        let mut imports = self.imports.lock().await;
        if imports
            .get(&session.id)
            .is_some_and(|task| !task.is_finished())
        {
            return;
        }
        imports.remove(&session.id);
        let session_id = session.id.clone();
        let claude_config = self.claude_config.clone();
        imports.insert(
            session_id,
            tokio::spawn(async move {
                if matches!(session.provider.as_str(), "claude" | "codex") {
                    let delegated = {
                        let (config, session) = (claude_config.clone(), session.clone());
                        tokio::task::spawn_blocking(move || delegated_claude_chat(&config, &session))
                            .await
                            .unwrap_or(false)
                    };
                    if delegated {
                        // The adapter's replay drops subagents entirely; see
                        // `claude::history::delegates_work`.
                        let _ = import_claude_history(&database, &claude_config, &session).await;
                    } else {
                        // A chat already read in is not asked for again, and
                        // the call times below parse its whole record.
                        if super::provider_reconciliation::complete_history_choice(
                            &database, &session.id,
                        )
                        .await
                            == Ok(super::provider_reconciliation::HistoryChoice::Leave)
                        {
                            return;
                        }
                        let asked = std::time::Instant::now();
                        let times = claude_call_times(&claude_config, &session);
                        let external = open_elsewhere(&claude_config, &session);
                        let loaded =
                            ask_provider_to_load(&database, &session, &times, external).await;
                        let acp_ms = asked.elapsed().as_millis();
                        if let Err(error) = loaded {
                            let fell_back = std::time::Instant::now();
                            if session.provider == "claude" {
                                let _ =
                                    import_claude_history(&database, &claude_config, &session).await;
                            } else {
                                let _ = import_codex_history(&database, &session).await;
                            }
                            tracing::warn!(
                                provider = %session.provider, %error, acp_ms,
                                record_ms = fell_back.elapsed().as_millis(),
                                "ACP session/load unavailable; using compatibility history reader"
                            );
                        }
                    }
                } else if session.provider == crate::provider_cli::adapters::local::PROVIDER {
                    let models = json!(crate::provider_cli::adapters::local::catalog().await);
                    if let Ok(menu) = database.steering_menu(session.id.clone()).await {
                        if let Some(event) = refreshed_local_menu(menu, &session.id, models) {
                            let _ = database.append(event).await;
                        }
                    }
                }
            }),
        );
    }

    /// A live provider must never race the detached cold-read reconciliation.
    /// Joining here keeps transcript.reset/import batches strictly before the
    /// first new prompt and lets the live driver become the sole event source.
    async fn finish_import(&self, session_id: &str) {
        let task = self.imports.lock().await.remove(session_id);
        if let Some(task) = task {
            let _ = task.await;
        }
    }
}

/// Ask one provider to replay a saved chat, unless its adapter has just
/// refused this app — on this endpoint or on any other. The refusal memo lives
/// with the adapter (`acp::client::adapter_refused_recently`), because the
/// discovery that fills the chat list runs a moment before the click that opens
/// one, and paying twice for the same "Authentication required" was most of an
/// 800ms click-to-transcript against a 500ms budget (bw-t26l.20).
async fn ask_provider_to_load(
    database: &ChatDb,
    session: &Session,
    times: &super::acp::client::CallTimes,
    external_session: bool,
) -> Result<(), String> {
    if super::acp::client::adapter_refused_recently(&session.provider).await {
        return Err(format!("{} rejected the connection. Try again in a moment.", session.provider));
    }
    let loaded = super::acp::client::load_history(database, session, times, external_session).await;
    super::acp::client::note_adapter_answer(&session.provider, super::acp::client::is_refusal(&loaded)).await;
    loaded
}

/// When each call in a saved Claude chat began and ended, read off its record;
/// empty for any other provider or when the record cannot be found.
fn claude_call_times(config: &Path, session: &Session) -> super::acp::client::CallTimes {
    if session.provider != "claude" {
        return Default::default();
    }
    let config = super::profiles::chat_dir("claude", session.profile.as_deref(), config);
    session
        .external_id
        .as_deref()
        .and_then(|external_id| super::claude::history::find_record(&config, external_id))
        .map(|record| super::claude::history::call_times(&record))
        .unwrap_or_default()
}

/// Whether the chat is an external session (open in a live Claude process
/// outside this app), so a call with no recorded result yet is still running
/// rather than over.
fn open_elsewhere(config: &Path, session: &Session) -> bool {
    let Some(external_id) = session.external_id.as_deref() else {
        return false;
    };
    if session.provider != "claude" {
        return false;
    }
    let config = super::profiles::chat_dir("claude", session.profile.as_deref(), config);
    super::external::claude_external_sessions(&config, Path::new("/proc"), Utc::now().timestamp_millis(),
    )
        .iter()
        .any(|hold| hold.id.eq_ignore_ascii_case(external_id))
}

/// A saved Claude chat that sent work off to a subagent, which ACP `session/load`
/// cannot replay. Anything else — every Codex chat, and every Claude chat that
/// worked alone — goes through ACP.
fn delegated_claude_chat(config: &Path, session: &Session) -> bool {
    if session.provider != "claude" {
        return false;
    }
    let config = super::profiles::chat_dir("claude", session.profile.as_deref(), config);
    session
        .external_id
        .as_deref()
        .and_then(|external_id| super::claude::history::find_record(&config, external_id))
        .is_some_and(|record| super::claude::history::delegates_work(&record))
}

fn field<'a>(command: &'a Command, name: &str) -> Option<&'a str> {
    command
        .fields
        .get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

fn required<'a>(command: &'a Command, name: &str) -> Result<&'a str, String> {
    field(command, name).ok_or_else(|| format!("{name} is required"))
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn refreshed_local_menu(mut menu: Value, session_id: &str, models: Value) -> Option<Event> {
    if models.as_array().is_none_or(|models| models.is_empty()) || menu["models"] == models {
        return None;
    }
    menu["models"] = models;
    menu["type"] = json!("session.menu");
    menu["sessionId"] = json!(session_id);
    menu["seq"] = json!(0);
    menu["at"] = json!(now());
    serde_json::from_value(menu).ok()
}

/// Every checkout git knows this project by: the main one and every worktree
/// standing beside it, each as the real path on disk.
///
/// Read from git rather than guessed from a layout, because a project may keep
/// its worktrees anywhere — inside the checkout, beside it, or somewhere else
/// entirely — and only git knows which of those directories are really this
/// project's. A project git cannot answer for still offers its own root, so a
/// directory that is not a repository at all is not made unusable by this.
fn checkouts_of(project: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if let Ok(real) = project.canonicalize() {
        found.push(real);
    }
    let Ok(said) = crate::routes::git_command_blocking(project).and_then(|mut git| {
        git.args(["worktree", "list", "--porcelain"]).output()
    })
    else {
        return found;
    };
    if !said.status.success() {
        return found;
    }
    for line in String::from_utf8_lossy(&said.stdout).lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            if let Ok(real) = Path::new(path).canonicalize() {
                if !found.contains(&real) {
                    found.push(real);
                }
            }
        }
    }
    found
}

/// Every folder a chat of this project can be located in: the project as it was
/// named, and every checkout git knows it by.
///
/// The name as given is kept beside the real path, because a saved chat and a
/// provider's record write a folder the way they were handed it, and a project
/// opened through a symlink would otherwise disown its own root. A worktree
/// git keeps outside the project's folder — `~/dev/worktrees/keystone/…` for
/// `~/dev/keystone` — is the project's all the same (bw-ggbj.1).
pub(crate) fn folders_of(project: &Path) -> Vec<PathBuf> {
    let mut folders = vec![project.to_path_buf()];
    for checkout in checkouts_of(project) {
        if !folders.contains(&checkout) {
            folders.push(checkout);
        }
    }
    folders
}

/// Whether `cwd` is one of `folders`, or somewhere inside one of them, and
/// not inside another project on the way down.
///
/// A project nested in this one keeps its own chats: the home folder's list
/// does not hold a project inside it's. A folder is another project when it is
/// one of `others` — the roots of the registered projects — or carries its own
/// `.atelier`. Only the folders between the chat and the nearest of this
/// project's own checkouts are asked, so a worktree of this project that
/// carries `.atelier` is still this project's.
pub(crate) fn belongs_to_project(cwd: &Path, folders: &[PathBuf], others: &[PathBuf]) -> bool {
    let Some(nearest) = folders
        .iter()
        .filter(|folder| cwd.starts_with(folder))
        .max_by_key(|folder| folder.components().count())
    else {
        return false;
    };
    !cwd.ancestors()
        .take_while(|dir| *dir != nearest.as_path())
        .any(|dir| others.iter().any(|other| other == dir) || dir.join(".atelier").is_dir())
}

/// The roots of the registered projects, each as it was named and as it
/// really is on disk, for [`belongs_to_project`] to leave to themselves.
pub(crate) fn project_roots<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for path in paths.into_iter().filter(|path| !path.is_empty()) {
        let named = PathBuf::from(path);
        if let Ok(real) = named.canonicalize() {
            if !roots.contains(&real) {
                roots.push(real);
            }
        }
        if !roots.contains(&named) {
            roots.push(named);
        }
    }
    roots
}

/// Where a chat the app starts is allowed to work.
///
/// The browser sends the directory the user picked, and it has to be the
/// project or one of its worktrees — or somewhere inside one of them, since a
/// chat that opens in a worktree's `server/` is still working in that
/// worktree. Anything else is refused rather than started: this is the one
/// field on `session.start` that says where an agent will be able to write,
/// and it arrives from a browser.
///
/// The answer is the real path on disk, so that everything downstream — the
/// chip that names the worktree most of all — compares one spelling of a
/// directory rather than three.
fn a_place_to_work(project_path: &str, asked: &str) -> Result<String, String> {
    let real = Path::new(asked)
        .canonicalize()
        .map_err(|_| format!("directory not found: {asked}"))?;
    if !real.is_dir() {
        return Err(format!("{asked} is not a directory"));
    }
    for checkout in checkouts_of(Path::new(project_path)) {
        if real.starts_with(&checkout) {
            return Ok(real.display().to_string());
        }
    }
    Err(format!(
        "{asked} is neither {project_path} nor one of its worktrees"
    ))
}

pub(super) fn new_session(
    command: &Command,
    id: String,
    external_id: Option<String>,
    accounts: &super::profiles::Profiles,
) -> Result<Session, String> {
    let provider = required(command, "provider")?.to_string();
    if provider != "claude" && provider != "codex" && provider != crate::provider_cli::adapters::local::PROVIDER {
        return Err(format!("unknown provider {provider}"));
    }
    let project_path = required(command, "projectPath")?.to_string();
    let profile = field(command, "profileId").filter(|id| *id != super::profiles::SYSTEM);
    let at = field(command, "lastActiveAt")
        .map(str::to_string)
        .unwrap_or_else(now);
    // What was starred on the account the chat runs on, read from the same
    // files the star writes (`Profiles::default_files`). A saved model is
    // resolved against the account's model list when the chat connects.
    let adapter = crate::provider_cli::find(&provider);
    let owner = adapter.map(|adapter| adapter.settings_for_chat(&accounts.chat_dir(&provider, profile), Path::new(&project_path)));
    Ok(Session {
        id,
        provider: provider.clone(),
        external_id,
        project_id: required(command, "projectId")?.to_string(),
        project_path: project_path.clone(),
        // A chat the app starts works where the user said, once that place
        // has been shown to be this project's (`a_place_to_work`). A chat
        // being imported keeps the directory recorded in the provider's own
        // transcript. That records what already happened, not a choice being
        // made now, and applying the same rule to it would drop chats whose
        // worktree has since been removed.
        cwd: match field(command, "cwd") {
            Some(asked) if command.kind == CommandKind::SessionStart => {
                a_place_to_work(&project_path, asked)?
            }
            Some(asked) => asked.to_string(),
            None => project_path,
        },
        model: field(command, "model")
            .filter(|model| *model != "default")
            .map(str::to_string)
            .or_else(|| owner.as_ref().and_then(|settings| settings.model.clone())),
        permission_mode: field(command, "permissionMode")
            .map(str::to_string)
            .or_else(|| {
                owner
                    .as_ref()
                    .and_then(|settings| settings.permission_mode.clone())
            })
            .unwrap_or_else(|| adapter.map_or("on-request", |adapter| adapter.permission_mode()).to_string()),
        effort: field(command, "effort")
            .map(str::to_string)
            .or_else(|| owner.as_ref().and_then(|settings| settings.effort.clone())),
        collaboration_mode: field(command, "collaborationMode").map(str::to_string),
        // Only a named profile is stored. `None` means the system profile, so
        // a chat started before profiles existed keeps working on the account
        // it already had.
        profile: profile.map(str::to_string),
        title: field(command, "title").map(str::to_string),
        state: if command.kind == CommandKind::SessionOpen {
            "dormant"
        } else {
            "starting"
        }
        .to_string(),
        // A watcher's own chat says so, so it is never taken for a worker.
        origin: if command.kind == CommandKind::SessionStart && field(command, "origin") == Some("watcher") {
            "watcher"
        } else if command.kind == CommandKind::SessionStart {
            "app"
        } else {
            "terminal"
        }
        .to_string(),
        created_at: at.clone(),
        last_active_at: at,
        last_spoke_at: field(command, "lastSpokeAt").map(str::to_string),
        // Starting a chat here is a person's act; a chat opened from outside
        // is placed by its own record on the next listing (bw-p61.17).
        begun_by: (command.kind == CommandKind::SessionStart).then(|| "person".to_string()),
        named_by_owner: false,
        auto_approve: command
            .fields
            .get("autoApprove")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        // Set by the app when it starts a chat: a worker names the
        // orchestrator that started it, and an orchestrator carries the
        // owner's choice of where its workers run.
        parent_session_id: field(command, "parentSessionId").map(str::to_string),
        workers: command
            .fields
            .get("workers")
            .filter(|choice| !choice.is_null())
            .and_then(|choice| serde_json::from_value(choice.clone()).ok())
            .filter(|choice: &super::store::WorkersChoice| !choice.provider.is_empty()),
    })
}

async fn existing(database: &ChatDb, command: &Command) -> Result<Option<Session>, String> {
    if let Some(id) = field(command, "sessionId") {
        if let Some(session) = database.get_session(id.to_string()).await? {
            return Ok(Some(session));
        }
    }
    if let Some(id) = field(command, "externalId") {
        return database.session_by_external_id(id.to_string()).await;
    }
    Ok(None)
}

fn reply(session: &Session) -> Result<Value, String> {
    serde_json::to_value(session).map_err(|error| error.to_string())
}

async fn append_state(
    database: &ChatDb,
    session_id: &str,
    state: &str,
    label: &str,
) -> Result<(), String> {
    let event: Event = serde_json::from_value(json!({
        "type":"session.state", "sessionId":session_id, "seq":0, "at":now(),
        "state":state, "label":label
    }))
    .map_err(|error| error.to_string())?;
    database.append(event).await?;
    Ok(())
}

pub(super) async fn append_notice(database: &ChatDb, session_id: &str, text: &str) -> Result<(), String> {
    database.append(notice_event(session_id, text)?).await?;
    Ok(())
}

pub(super) fn notice_event(session_id: &str, text: &str) -> Result<Event, String> {
    serde_json::from_value(json!({
        "type":"notice", "sessionId":session_id, "seq":0, "at":now(), "text":text
    }))
    .map_err(|error| error.to_string())
}

pub(super) fn reset_event(session_id: &str) -> Result<Event, String> {
    serde_json::from_value(json!({
        "type":"transcript.reset", "sessionId":session_id, "seq":0, "at":now()
    }))
    .map_err(|error| error.to_string())
}

pub(super) async fn append_started(
    database: &ChatDb,
    session: &Session,
    read_only: bool,
) -> Result<(), String> {
    database.append(started_event(session, read_only)?).await?;
    Ok(())
}

pub(super) fn started_event(session: &Session, read_only: bool) -> Result<Event, String> {
    serde_json::from_value(json!({
        "type":"session.started","sessionId":session.id,"seq":0,"at":now(),
        "provider":session.provider,"externalId":session.external_id,"model":session.model,
        "cwd":session.cwd,"permissionMode":session.permission_mode,"effort":session.effort,
        "collaborationMode":session.collaboration_mode,"profile":session.profile,
        "autoApprove":session.auto_approve,"readOnly":read_only
    }))
    .map_err(|error| error.to_string())
}

async fn append_import_menu(
    database: &ChatDb,
    session: &Session,
    provider: &str,
    value: Value,
) -> Result<(), String> {
    let mut event = import_event(session, provider, value)?;
    // A menu read off a saved chat is that chat's menu until it wakes, so it
    // lists Atelier's commands beside the provider's, as a woken one does
    // (bw-zldt.2). Added after the record's identity is taken: the library
    // changing is not a different record.
    let root = std::path::PathBuf::from(&session.cwd);
    let shared = tokio::task::spawn_blocking(move || super::library::commands_for(&root))
        .await
        .map_err(|error| error.to_string())?;
    if !shared.is_empty() {
        let mut commands = event.fields.get("commands").and_then(Value::as_array).cloned().unwrap_or_default();
        commands.retain(|command| command["execution"] != "shared");
        commands.extend(shared);
        event.fields.insert("commands".into(), json!(commands));
    }
    database.append(event).await?;
    Ok(())
}

fn import_event(session: &Session, provider: &str, mut value: Value) -> Result<Event, String> {
    let event_id =
        super::protocol::record_event_id_at(&value, super::store::import_recipe(provider));
    let object = value
        .as_object_mut()
        .ok_or_else(|| "provider menu was not an object".to_string())?;
    object.insert(
        "providerEvent".into(),
        json!({"provider":provider,"threadId":session.external_id,"eventId":event_id,"delivery":"replay"}),
    );
    object.insert("sessionId".into(), json!(session.id));
    object.insert("seq".into(), json!(0));
    object.insert("at".into(), json!(session.last_active_at));
    serde_json::from_value(value).map_err(|error| error.to_string())
}

async fn append_import_pinned(
    database: &ChatDb,
    session: &Session,
    provider: &str,
    fields: impl IntoIterator<Item = (&'static str, Value)>,
) -> Result<(), String> {
    let mut value = json!({"type":"session.pinned"});
    let object = value.as_object_mut().expect("pin is an object");
    for (field, setting) in fields {
        object.insert(field.into(), setting);
    }
    append_import_menu(database, session, provider, value).await
}

/// The controls a chat read off a Claude record is drawn with.
///
/// It offers no models and no efforts. It used to offer one of each, built out
/// of what the chat was already pinned to and labelled with the wire's own
/// spelling — so an imported chat's effort picker contained a single lowercase
/// `high` and the chip beside it read `high` too, going around the one place
/// this app puts a level into words. A chat is not offered a choice by being
/// on it (bw-l4fr.5).
///
/// The permission modes stay, because they are not a catalog read off a
/// provider: they are this app's own vocabulary for Claude, the same list
/// whatever is installed.
fn claude_import_menu(_session: &Session) -> Value {
    json!({
        "type":"session.menu",
        "commands":[],
        "skills":[],
        "models":[],
        "permissionModes":["default","acceptEdits","bypassPermissions","plan","dontAsk","auto"],
        "efforts":[],
        "agentDefinitions":[],
        "agentControls":["stop","park","say"]
    })
}

async fn import_claude_history(
    database: &ChatDb,
    config: &Path,
    session: &Session,
) -> Result<(), String> {
    let Some(external_id) = session.external_id.as_deref() else {
        return Ok(());
    };
    let config = super::profiles::chat_dir("claude", session.profile.as_deref(), config);
    let Some(record) = super::claude::history::find_record(&config, external_id) else {
        return Ok(());
    };
    let choice =
        super::provider_reconciliation::complete_history_choice(database, &session.id).await?;
    if choice != super::provider_reconciliation::HistoryChoice::Read {
        // Controls are useful even when the transcript is already durable.
        // Build them from the stored pins without reparsing the whole record.
        let menu = claude_import_menu(session);
        append_import_menu(database, session, "claude", menu).await?;
        if choice == super::provider_reconciliation::HistoryChoice::KeepLocal {
            database.mark_imported(session.id.clone()).await?;
            if let Ok(size) = std::fs::metadata(&record).map(|meta| meta.len() as i64) {
                database.remember_followed(session.id.clone(), size).await?;
            }
        }
        return Ok(());
    }
    // The follower resumes from where the record stood before this read. A
    // writer may append while normalization and storage run; marking the size
    // afterwards would skip those new lines permanently.
    let followed_from = std::fs::metadata(&record)
        .ok()
        .map(|meta| meta.len() as i64);
    let opened = std::time::Instant::now();
    let history = super::claude::history::read_history(&record);
    let read_ms = opened.elapsed().as_millis();
    // A record that names no model or effort is not a record saying the chat
    // has none; it is a record that does not say. Reading it as a clearing
    // wiped whatever the chat had been set to, and took the effort menu with it
    // — the menu's efforts are built from this one value, so an emptied effort
    // leaves no picker to put it back with. The permission mode has always been
    // read this way, as an Option that patches nothing when the record is
    // silent; the other two now are too (bw-l4fr.2).
    let imported_model = history
        .settings
        .model
        .clone()
        .or_else(|| session.model.clone());
    let imported_effort = history
        .settings
        .effort
        .clone()
        .or_else(|| session.effort.clone());
    let mut historical_session = session.clone();
    historical_session.model = imported_model.clone();
    historical_session.effort = imported_effort.clone();
    let menu = claude_import_menu(&historical_session);
    let reset =
        !history.events.is_empty() && database.timeline_count(session.id.clone()).await? > 0;
    database
        .update_session(
            session.id.clone(),
            SessionPatch {
                model: Some(imported_model.clone()),
                permission_mode: history.settings.permission_mode.clone(),
                effort: Some(imported_effort.clone()),
                ..SessionPatch::default()
            },
            None,
        )
        .await?;
    let mut pinned = json!({"type":"session.pinned"});
    let pinned_fields = [
        ("model", json!(imported_model)),
        ("effort", json!(imported_effort)),
    ]
    .into_iter()
    .chain(
        history
            .settings
            .permission_mode
            .clone()
            .map(|mode| ("permissionMode", json!(mode))),
    );
    pinned
        .as_object_mut()
        .expect("pin is an object")
        .extend(pinned_fields.map(|(key, value)| (key.into(), value)));
    let identified = super::claude::history::identified_replay(history.events, external_id);
    let mut imported = Vec::with_capacity(identified.len() + 3);
    imported.push(import_event(session, "claude", menu)?);
    if reset {
        imported.push(reset_event(&session.id)?);
    }
    imported.push(import_event(session, "claude", pinned)?);
    // Several at a time. A saved chat of the manager's normalizes 4,717 events
    // here, and each one is an independent addressing-and-typing of one value
    // — work with nothing to share and nothing to order (bw-t26l.20).
    let stamp = |mut value: Value| -> Option<Result<Event, String>> {
        let object = value.as_object_mut()?;
        object.insert("sessionId".into(), json!(session.id));
        object.insert("seq".into(), json!(0));
        object
            .entry("at")
            .or_insert_with(|| json!(session.last_active_at));
        Some(serde_json::from_value(value).map_err(|error| error.to_string()))
    };
    let hands = std::thread::available_parallelism()
        .map(|hands| hands.get())
        .unwrap_or(1)
        .clamp(1, 8);
    let typed: Vec<Result<Event, String>> = if hands <= 1 || identified.len() < 512 {
        identified.into_iter().filter_map(stamp).collect()
    } else {
        let chunk = identified.len().div_ceil(hands).max(1);
        // Split, never copied: these values carry whole messages.
        let mut rest = identified;
        let mut chunks: Vec<Vec<Value>> = Vec::with_capacity(hands);
        while !rest.is_empty() {
            let keep = rest.split_off(chunk.min(rest.len()));
            chunks.push(rest);
            rest = keep;
        }
        std::thread::scope(|scope| {
            let hands: Vec<_> = chunks
                .into_iter()
                .map(|slice| {
                    let stamp = &stamp;
                    scope.spawn(move || slice.into_iter().filter_map(stamp).collect::<Vec<_>>())
                })
                .collect();
            hands
                .into_iter()
                .filter_map(|hand| hand.join().ok())
                .flatten()
                .collect()
        })
    };
    for event in typed {
        imported.push(event?);
    }
    let normalized = opened.elapsed().as_millis();
    let count = imported.len();
    database.append_replay(imported).await?;
    tracing::info!(
        session_id = %session.id, read_ms, events = count,
        normalize_ms = normalized - read_ms,
        store_ms = opened.elapsed().as_millis() - normalized,
        "read a saved Claude record"
    );
    // Said once it is read, or the next open reads the whole record again: a
    // reset, then every row dropped as one already stored, and the reset left
    // hiding the only copy — a chat that went blank on its second open. Before
    // `remember_followed`, which this clears.
    database.mark_imported(session.id.clone()).await?;
    if let Some(at) = followed_from {
        database.remember_followed(session.id.clone(), at).await?;
    }
    Ok(())
}

async fn import_codex_history(database: &ChatDb, session: &Session) -> Result<(), String> {
    let Some(external_id) = session.external_id.as_deref() else {
        return Ok(());
    };
    let choice =
        super::provider_reconciliation::complete_history_choice(database, &session.id).await?;
    let mut config = CodexTransportConfig::app_server(Path::new(&session.cwd));
    if let Some(executable) = crate::routes::find_tool("codex", &[]) {
        config.executable = executable;
    }
    let transport = super::codex::transport::CodexTransport::start(config)
        .await
        .map_err(|error| error.to_string())?;
    let (thread, mut menu) = if choice == super::provider_reconciliation::HistoryChoice::Read {
        let (thread, menu) = tokio::join!(
            super::codex::history::read_thread(&transport, external_id),
            super::codex::history::menu(
                &transport,
                Path::new(&session.cwd),
                session.model.as_deref(),
                session.profile.as_deref(),
            ),
        );
        (Some(thread), menu)
    } else {
        (
            None,
            super::codex::history::menu(
                &transport,
                Path::new(&session.cwd),
                session.model.as_deref(),
                session.profile.as_deref(),
            )
            .await,
        )
    };
    transport.close().await;
    if let Some(object) = menu.as_object_mut() {
        object.remove("skillPaths");
        object.remove("collaborationPresets");
        object.remove("defaultEffort");
        object.insert("type".into(), json!("session.menu"));
    }
    append_import_menu(database, session, "codex", menu).await?;
    if choice == super::provider_reconciliation::HistoryChoice::Leave {
        return Ok(());
    }
    if choice == super::provider_reconciliation::HistoryChoice::KeepLocal {
        database.mark_imported(session.id.clone()).await?;
        return Ok(());
    }
    let thread = thread
        .expect("read choice has a thread")
        .map_err(|error| error.to_string())?;
    // `thread/read` omits the settings that owned the latest turn. The rollout
    // is their durable source, just as it was in the final Node implementation.
    // Reading only its bounded tail keeps a large external chat off the open
    // path while restoring the exact model, approval and collaboration pins.
    let settings = super::codex::history::thread_settings(thread["path"].as_str().map(Path::new));
    database
        .update_session(
            session.id.clone(),
            SessionPatch {
                model: Some(Some(settings.model.clone())),
                permission_mode: Some(settings.permission_mode.clone()),
                collaboration_mode: Some(settings.collaboration_mode.clone()),
                ..SessionPatch::default()
            },
            None,
        )
        .await?;
    append_import_pinned(
        database,
        session,
        "codex",
        [
            ("model", json!(settings.model)),
            ("permissionMode", json!(settings.permission_mode)),
            ("collaborationMode", json!(settings.collaboration_mode)),
        ],
    )
    .await?;
    let mut normalizer = super::codex::normalize::CodexNormalizer::default();
    let replay = normalizer.replay_thread(&thread);
    let mut imported = Vec::with_capacity(replay.len() + 1);
    if !replay.is_empty() && database.timeline_count(session.id.clone()).await? > 0 {
        imported.push(reset_event(&session.id)?);
    }
    for mut value in replay {
        let event_id = super::protocol::provider_record_event_id("codex", &value);
        let Some(object) = value.as_object_mut() else {
            continue;
        };
        object.insert("providerEvent".into(),json!({"provider":"codex","threadId":external_id,"eventId":event_id,"delivery":"replay"}));
        object.insert("sessionId".into(), json!(session.id));
        object.insert("seq".into(), json!(0));
        object
            .entry("at")
            .or_insert_with(|| json!(session.last_active_at));
        imported.push(serde_json::from_value(value).map_err(|error| error.to_string())?);
    }
    database.append_replay(imported).await?;
    // Read, whether or not there is a file to follow; see `import_claude_history`.
    database.mark_imported(session.id.clone()).await?;
    if let Some(path) = thread["path"].as_str() {
        if let Ok(size) = std::fs::metadata(path).map(|meta| meta.len() as i64) {
            database.remember_followed(session.id.clone(), size).await?;
        }
    }
    Ok(())
}

impl SessionFactory for NativeProviderFactory {
    fn create_held<'a>(&'a self, database: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
        Box::pin(async move {
            let id = field(command, "sessionId")
                .map(str::to_string)
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let mut session = new_session(command, id, None, &self.accounts)?;
            session.state = "idle".into();
            database.create_session(session.clone()).await?;
            append_started(&database, &session, false).await?;
            append_state(&database, &session.id, "idle", "Usage limit").await?;
            let stored = database.get_session(session.id.clone()).await?.unwrap_or(session);
            Ok(LaunchedSession {
                session_id: stored.id.clone(),
                reply: reply(&stored)?,
                driver: None,
            })
        })
    }

    fn launch<'a>(&'a self, database: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
        Box::pin(async move {
            let found = existing(&database, command).await?;
            if command.kind == CommandKind::SessionOpen {
                let session = match found {
                    Some(mut session) => {
                        // A detached transport does not erase the turn's outcome.
                        // Only an unfinished/idle attachment becomes asleep on open.
                        if !matches!(session.state.as_str(), "stopped" | "errored" | "dormant") {
                            session.state = "dormant".into();
                            append_state(&database, &session.id, "dormant", "Asleep").await?;
                        }
                        session
                    }
                    None => {
                        let id = field(command, "sessionId")
                            .map(str::to_string)
                            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                        let session = new_session(
                            command,
                            id,
                            field(command, "externalId").map(str::to_string),
                            &self.accounts,
                        )?;
                        database.create_session(session.clone()).await?;
                        append_state(&database, &session.id, "dormant", "Asleep").await?;
                        session
                    }
                };
                append_started(&database, &session, true).await?;
                // Opening is a read-only UI operation. Return immediately and
                // stream the one-time import into the event log; awaiting file
                // parsing or a Codex app-server here regresses open latency.
                self.schedule_import(database.clone(), session.clone())
                    .await;
                return Ok(LaunchedSession {
                    session_id: session.id.clone(),
                    reply: reply(&session)?,
                    driver: None,
                });
            }

            let (mut session, create) = match found {
                Some(mut session) => {
                    session.state = "starting".into();
                    (session, false)
                }
                None => {
                    let id = field(command, "sessionId")
                        .map(str::to_string)
                        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                    (
                        new_session(
                            command,
                            id,
                            field(command, "externalId").map(str::to_string),
                            &self.accounts,
                        )?,
                        true,
                    )
                }
            };
            if !create {
                self.finish_import(&session.id).await;
            }
            // A new local chat that names no model is not a chat waiting on a
            // question we have to ask. We can see what the runtime has loaded
            // and what the user last used, and one of those is nearly always
            // the answer — so pick it, and keep the menu for the case where the
            // runtime offers nothing at all (bw-u6cl.7).
            let offered = if create
                && session.provider == crate::provider_cli::adapters::local::PROVIDER
                && session.model.is_none()
            {
                let models = crate::provider_cli::adapters::local::catalog().await;
                let remembered = database
                    .last_model_for_provider(crate::provider_cli::adapters::local::PROVIDER.to_string())
                    .await?;
                session.model = crate::provider_cli::adapters::local::preferred_model(&models, remembered.as_deref());
                Some(models)
            } else {
                None
            };
            let provider = session.provider.clone();
            if let Some(models) = offered.filter(|_| session.model.is_none()) {
                database.create_session(session.clone()).await?;
                append_started(&database, &session, false).await?;
                let menu: Event = serde_json::from_value(json!({
                    "type":"session.menu", "sessionId":session.id, "seq":0, "at":now(),
                    "commands":[], "skills":[], "agentDefinitions":[], "agentControls":[],
                    "permissionModes":["on-request","never"], "currentMode":"on-request",
                    "models":models, "currentModel":Value::Null, "efforts":[],
                    "currentEffort":Value::Null, "collaborationModes":[],
                    "currentCollaborationMode":Value::Null, "configOptions":[], "transport":"acp"
                }))
                .map_err(|error| error.to_string())?;
                database.append(menu).await?;
                append_state(&database, &session.id, "idle", "Choose a model").await?;
                let stored = database
                    .get_session(session.id.clone())
                    .await?
                    .unwrap_or(session);
                return Ok(LaunchedSession {
                    session_id: stored.id.clone(),
                    reply: reply(&stored)?,
                    driver: None,
                });
            }
            let mut driver: Box<dyn ProviderDriver> = match provider.as_str() {
                "claude" | "codex" | crate::provider_cli::adapters::local::PROVIDER => Box::new(
                    super::acp::client::AcpDriver::connect(
                        database.clone(),
                        session.clone(),
                        create,
                    )
                    .await?,
                ),
                _ => return Err(format!("unknown provider {provider}")),
            };
            if !create && command.at("reload") != true {
                append_notice(&database, &session.id, "Continuing this chat.").await?;
            }
            let stored = database
                .get_session(session.id.clone())
                .await?
                .unwrap_or(session);
            if let Some(brief) = command
                .fields
                .get("brief")
                .filter(|brief| brief.is_object())
            {
                if let Some(text) = brief["text"].as_str().filter(|text| !text.is_empty()) {
                    let prompt = Command {
                        kind: CommandKind::PromptSend,
                        fields: serde_json::Map::from_iter([
                            ("sessionId".into(), json!(stored.id)),
                            ("text".into(), json!(text)),
                        ]),
                    };
                    driver.command(&prompt).await?;
                }
            }
            Ok(LaunchedSession {
                session_id: stored.id.clone(),
                reply: reply(&stored)?,
                driver: Some(driver),
            })
        })
    }
}

/// Record the user message that is about to go to the agent. `written_at` is
/// when one that waited in the queue was written, in milliseconds.
pub(super) async fn record_user_for_transport(
    database: &ChatDb,
    session: &Session,
    id: String,
    text: &str,
    images: &[Value],
    from: Option<&Value>,
    written_at: Option<i64>,
) -> Result<String, String> {
    // Sent again after a send that failed: it is in the transcript already.
    if database.has_message(session.id.clone(), id.clone()).await? {
        return Ok(id);
    }
    let at = now();
    let mut started = json!({"type":"message.started","sessionId":session.id,"seq":0,"at":at,"messageId":id,"role":"user","composedHere":true});
    // A line Atelier sent on its own (`tell_chat`) says where it came from, so
    // the chat draws it as an automated message, not as one the user typed.
    if let Some(from) = from.filter(|from| from.is_object()) {
        started["from"] = from.clone();
    }
    if let Some(written_at) = written_at {
        started["writtenAt"] = json!(written_at);
    }
    let mut values = vec![started];
    values.extend(images.iter().map(|image| {
        json!({
            "type":"image", "sessionId":session.id, "seq":0, "at":at,
            "messageId":id, "image":image
        })
    }));
    values.extend([
        json!({"type":"text.delta","sessionId":session.id,"seq":0,"at":at,"messageId":id,"text":text}),
        json!({"type":"message.completed","sessionId":session.id,"seq":0,"at":at,"messageId":id}),
    ]);
    for value in values {
        let event = serde_json::from_value(value).map_err(|error| error.to_string())?;
        database.append(event).await?;
    }
    if session.title.is_none() {
        database
            .update_session(
                session.id.clone(),
                SessionPatch {
                    title: Some(conversation_title(text)),
                    ..SessionPatch::default()
                },
                Some(at.clone()),
            )
            .await?;
    }
    database.mark_spoke(session.id.clone(), at).await?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Accounts for a test that starts on none of them.
    fn unused_accounts() -> crate::workbench::profiles::Profiles {
        crate::workbench::profiles::Profiles::new("/unused/profiles".into(), "/unused/claude".into(), "/unused/codex".into())
    }

    fn a_codex_chat() -> Session {
        Session {
            id: "chat-1".into(),
            provider: "codex".into(),
            external_id: Some("thread-1".into()),
            project_id: "project".into(),
            project_path: "/project".into(),
            cwd: "/project".into(),
            model: None,
            permission_mode: "on-request".into(),
            effort: None,
            collaboration_mode: None,
            profile: None,
            title: Some("Images".into()),
            state: "idle".into(),
            origin: "app".into(),
            created_at: "2026-09-02T00:00:00Z".into(),
            last_active_at: "2026-09-02T00:00:00Z".into(),
            last_spoke_at: None,
            begun_by: None,
            named_by_owner: false,
            auto_approve: false,
            parent_session_id: None,
            workers: None,
        }
    }

    #[tokio::test]
    async fn locally_sent_images_are_durable_parts_of_the_user_turn() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let session = a_codex_chat();
        database.create_session(session.clone()).await.unwrap();
        record_user_for_transport(
            &database,
            &session,
            "user-line-1".into(),
            "What is shown?",
            &[json!({"mimeType":"image/png","data":"aGVsbG8="})],
            None,
            None,
        )
        .await
        .unwrap();

        let events = database.events_since("chat-1".into(), 0).await.unwrap();
        let image = events
            .iter()
            .find(|event| event.kind == crate::workbench::protocol::EventKind::Image)
            .expect("the attachment is part of the durable transcript");
        assert_eq!(image.fields["image"]["mimeType"], "image/png");
        assert_eq!(image.fields["image"]["data"], "aGVsbG8=");
        assert_eq!(
            image.fields["messageId"],
            events
                .iter()
                .find(|event| event.kind == crate::workbench::protocol::EventKind::MessageStarted)
                .unwrap()
                .fields["messageId"]
        );
    }

    /// A message tried on an agent that ended is sent again by the agent
    /// started in its place, under the same id.
    #[tokio::test]
    async fn a_message_sent_twice_under_one_id_is_in_the_transcript_once() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let session = a_codex_chat();
        database.create_session(session.clone()).await.unwrap();
        for _ in 0..2 {
            let id = record_user_for_transport(&database, &session, "answer-1".into(), "Postgres", &[], None, None).await.unwrap();
            assert_eq!(id, "answer-1");
        }
        // What a page rebuilds the chat from, and what the search reads.
        let events = database.events_since("chat-1".into(), 0).await.unwrap();
        let said = events.iter().filter(|event| event.fields.get("text").is_some_and(|text| text == "Postgres")).count();
        assert_eq!(said, 1, "the text was recorded {said} times");
        let text = database.chat_text("chat-1".into()).await.unwrap();
        assert_eq!(text.matches("Postgres").count(), 1, "the text was stored twice: {text}");
    }

    #[tokio::test]
    async fn live_attach_waits_for_cold_history_reconciliation() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let factory = NativeProviderFactory::new(unused_accounts());
        let completed = Arc::new(AtomicBool::new(false));
        let task_completed = completed.clone();
        factory.imports.lock().await.insert(
            "chat-1".into(),
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                task_completed.store(true, Ordering::SeqCst);
            }),
        );

        factory.finish_import("chat-1").await;

        assert!(completed.load(Ordering::SeqCst));
        assert!(!factory.imports.lock().await.contains_key("chat-1"));
    }

    #[test]
    fn a_reopened_local_chat_refreshes_only_a_changed_nonempty_catalog() {
        let menu = json!({
            "models":[{"value":"ollama::old","displayName":"old"}],
            "permissionModes":["on-request"], "currentMode":"on-request",
            "commands":[], "skills":[], "agentDefinitions":[], "agentControls":[],
            "efforts":[], "collaborationModes":[], "configOptions":[]
        });
        assert!(refreshed_local_menu(menu.clone(), "local-1", json!([])).is_none());
        assert!(refreshed_local_menu(menu.clone(), "local-1", menu["models"].clone()).is_none());
        let event = refreshed_local_menu(
            menu,
            "local-1",
            json!([{"value":"ollama::new","displayName":"new"}]),
        )
        .unwrap();
        assert_eq!(event.fields["models"][0]["value"], "ollama::new");
    }

    /// A project with one commit and one worktree beside it, as a person who
    /// works in worktrees really has.
    fn a_project_with_a_worktree() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .args(args)
                .current_dir(&project)
                .output()
                .expect("git is on the path");
            assert!(
                done.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&done.stderr)
            );
        };
        git(&["init", "-q", "-b", "main", "."]);
        git(&["config", "user.name", "Atelier Tester"]);
        git(&["config", "user.email", "tester@atelier.test"]);
        git(&["config", "commit.gpgsign", "false"]);
        std::fs::write(project.join("kept.txt"), "one\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-qm", "seed"]);
        let tree = project.join("worktrees").join("bw-1");
        git(&["worktree", "add", "-q", &tree.display().to_string(), "-b", "bw-1"]);
        (root, project)
    }

    fn started_at(project: &Path, cwd: &str) -> Result<Session, String> {
        let command: Command = serde_json::from_value(json!({
            "type":"session.start", "provider":"claude", "projectId":"p1",
            "projectPath": project.display().to_string(), "cwd": cwd,
        }))
        .unwrap();
        new_session(&command, "chat-1".into(), None, &unused_accounts())
    }

    /// The whole point of the field: a chat that opens in a worktree, and one
    /// that opens in a folder inside that worktree, both work there.
    #[test]
    fn a_chat_can_be_started_in_a_worktree_of_its_project() {
        let (_root, project) = a_project_with_a_worktree();
        let tree = project.join("worktrees").join("bw-1");
        std::fs::create_dir(tree.join("server")).unwrap();

        let session = started_at(&project, &tree.display().to_string()).unwrap();
        assert_eq!(session.cwd, tree.canonicalize().unwrap().display().to_string());
        assert_eq!(
            session.project_path,
            project.display().to_string(),
            "the project it belongs to is unchanged by where it works"
        );

        let inside = started_at(&project, &tree.join("server").display().to_string()).unwrap();
        assert_eq!(
            inside.cwd,
            tree.join("server").canonicalize().unwrap().display().to_string(),
        );

        let root = started_at(&project, &project.display().to_string()).unwrap();
        assert_eq!(root.cwd, project.canonicalize().unwrap().display().to_string());
    }

    /// The field says where an agent will be able to write and it comes from a
    /// browser, so anything that is not this project's is refused outright.
    #[test]
    fn a_chat_cannot_be_started_somewhere_that_is_not_the_projects() {
        let (root, project) = a_project_with_a_worktree();
        let elsewhere = root.path().join("not-the-project");
        std::fs::create_dir(&elsewhere).unwrap();

        let refused = started_at(&project, &elsewhere.display().to_string()).unwrap_err();
        assert!(refused.contains("neither"), "{refused}");

        let missing = started_at(&project, &project.join("no-such-tree").display().to_string())
            .unwrap_err();
        assert!(missing.contains("directory not found"), "{missing}");

        let a_file = started_at(&project, &project.join("kept.txt").display().to_string())
            .unwrap_err();
        assert!(a_file.contains("is not a directory"), "{a_file}");
    }

    /// A chat being read back out of a tool's own record is not somebody
    /// choosing a place now — and its worktree may well be gone.
    /// A project inside another keeps its own chats: the home folder's list
    /// leaves out a registered project and a folder with its own `.atelier`,
    /// and a chat above the project is never the project's (bw-6twt.1).
    #[test]
    fn a_nested_project_keeps_its_own_chats() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let registered = home.join("dev").join("keystone");
        let marked = home.join("dev").join("marked");
        std::fs::create_dir_all(registered.join("server")).unwrap();
        std::fs::create_dir_all(marked.join(".atelier")).unwrap();
        std::fs::create_dir_all(home.join("notes")).unwrap();
        let others = project_roots([registered.to_str().unwrap()]);
        let belongs = |cwd: &Path| belongs_to_project(cwd, &[home.clone()], &others);
        assert!(belongs(&home));
        assert!(belongs(&home.join("notes")));
        assert!(belongs(&home.join("dev")));
        assert!(!belongs(&registered));
        assert!(!belongs(&registered.join("server")));
        assert!(!belongs(&marked));
        assert!(!belongs(&marked.join("src")));
        // Each nested project lists its own, even though the home folder is
        // registered too and is above it.
        let everyone = project_roots([home.to_str().unwrap(), registered.to_str().unwrap()]);
        assert!(belongs_to_project(&registered.join("server"), &[registered.clone()], &everyone));
        assert!(belongs_to_project(&marked, &[marked.clone()], &everyone));
        // A chat begun above a project is never that project's.
        assert!(!belongs_to_project(&home, &[registered.clone()], &everyone));
    }

    /// A worktree of the project that carries its own `.atelier` is still one
    /// of the project's checkouts, so its chats stay on the project's list.
    #[test]
    fn a_worktree_carrying_atelier_is_still_the_projects() {
        let (_root, project) = a_project_with_a_worktree();
        let tree = project.join("worktrees").join("bw-1");
        std::fs::create_dir_all(tree.join(".atelier")).unwrap();
        std::fs::create_dir_all(project.join(".atelier")).unwrap();
        let folders = folders_of(&project);
        let others = project_roots([project.to_str().unwrap()]);
        assert!(belongs_to_project(&tree.canonicalize().unwrap(), &folders, &others));
        assert!(belongs_to_project(&tree.join("src"), &folders, &others));
    }

    #[test]
    fn a_chat_being_imported_keeps_the_folder_its_own_record_carries() {
        let (root, project) = a_project_with_a_worktree();
        let gone = root.path().join("a-worktree-that-was-removed");
        let command: Command = serde_json::from_value(json!({
            "type":"session.open", "provider":"claude", "projectId":"p1",
            "projectPath": project.display().to_string(),
            "cwd": gone.display().to_string(),
        }))
        .unwrap();
        let session =
            new_session(&command, "chat-1".into(), None, &unused_accounts()).unwrap();
        assert_eq!(session.cwd, gone.display().to_string());
    }

    /// A new chat starts on the defaults starred on the account it runs on.
    ///
    /// The star and a new chat once read different folders: a Claude chat on
    /// a named account showed the star from that account's folder, then
    /// started on the computer's own `~/.claude`, so its starred model, effort
    /// and mode never reached a new chat. Both now go through
    /// `Profiles::default_files`, for every setting and both providers.
    /// Auto-approve is not among them: it is the app's own setting, filled in
    /// by the registry from `routes::new_chat`, never read from an account.
    #[test]
    fn a_new_chat_starts_on_the_defaults_starred_on_its_account() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let profiles = crate::workbench::profiles::Profiles::new(
            root.path().join("profiles"),
            root.path().join("system-claude"),
            root.path().join("system-codex"),
        );
        for (provider, permission) in [("claude", "acceptEdits"), ("codex", "never")] {
            let work = profiles.create(provider, "Work").unwrap();
            let files = profiles.default_files(provider, Some(&work.id));
            for (kind, value) in [
                ("model", "model-starred-on-work"),
                ("effort", "high"),
                ("permission", permission),
            ] {
                files.write(provider, kind, value).unwrap();
            }
            let start = |profile: Option<&str>| {
                let command: Command = serde_json::from_value(json!({
                    "type":"session.start", "provider":provider, "projectId":"p1",
                    "projectPath": project.display().to_string(),
                    "profileId": profile,
                }))
                .unwrap();
                new_session(&command, "chat-1".into(), None, &profiles).unwrap()
            };

            let on_work = start(Some(&work.id));
            assert_eq!(on_work.model.as_deref(), Some("model-starred-on-work"), "{provider}");
            assert_eq!(on_work.effort.as_deref(), Some("high"), "{provider}");
            assert_eq!(on_work.permission_mode, permission, "{provider}");
            assert!(!on_work.auto_approve, "{provider}: auto-approve is not an account's");

            // The computer's own account was starred nothing.
            let on_system = start(None);
            assert_eq!(on_system.model, None, "{provider}");
            assert!(!on_system.auto_approve, "{provider}");
        }

        // A project's own Claude settings still win over the account's.
        std::fs::create_dir_all(project.join(".claude")).unwrap();
        std::fs::write(
            project.join(".claude/settings.json"),
            json!({"model":"model-the-project-pins"}).to_string(),
        )
        .unwrap();
        let work = profiles.list("claude").into_iter().find(|p| !p.system).unwrap();
        let command: Command = serde_json::from_value(json!({
            "type":"session.start", "provider":"claude", "projectId":"p1",
            "projectPath": project.display().to_string(), "profileId": work.id,
        }))
        .unwrap();
        let session = new_session(&command, "chat-1".into(), None, &profiles).unwrap();
        assert_eq!(session.model.as_deref(), Some("model-the-project-pins"));
        assert_eq!(session.effort.as_deref(), Some("high"));
    }

    /// Saying nothing still means the project itself, which is every chat
    /// started before there was anywhere else to start one.
    #[test]
    fn a_chat_that_names_no_folder_works_in_the_project() {
        let command: Command = serde_json::from_value(json!({
            "type":"session.start", "provider":"claude", "projectId":"p1",
            "projectPath":"/project",
        }))
        .unwrap();
        let session =
            new_session(&command, "chat-1".into(), None, &unused_accounts()).unwrap();
        assert_eq!(session.cwd, "/project");
    }

    #[test]
    fn imported_session_keeps_provider_human_clock_separate_from_activity() {
        let command: Command = serde_json::from_value(json!({
            "type":"session.open", "provider":"codex", "projectId":"p1",
            "projectPath":"/project", "externalId":"thread-1",
            "lastActiveAt":"2026-09-01T09:50:00Z",
            "lastSpokeAt":"2026-08-30T22:05:00Z"
        }))
        .unwrap();
        let session = new_session(
            &command,
            "chat-1".into(),
            Some("thread-1".into()),
            &unused_accounts(),
        )
        .unwrap();

        assert_eq!(session.last_active_at, "2026-09-01T09:50:00Z");
        assert_eq!(
            session.last_spoke_at.as_deref(),
            Some("2026-08-30T22:05:00Z")
        );
    }

    fn imported_session() -> Session {
        Session {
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
            title: Some("Imported chat".into()),
            state: "idle".into(),
            origin: "terminal".into(),
            created_at: "2026-08-31T00:00:00Z".into(),
            last_active_at: "2026-08-31T00:00:00Z".into(),
            last_spoke_at: None,
            begun_by: None,
            named_by_owner: false,
            auto_approve: false,
            parent_session_id: None,
            workers: None,
        }
    }

    /// A record that says nothing about the effort is not a record saying there
    /// is none.
    ///
    /// Reading its silence as a clearing wiped what the chat had been set to,
    /// and emptied the effort menu with it — the menu's efforts are built from
    /// that one value, so there was no picker left to put it back with. The
    /// permission mode was always read the other way; this proves the effort
    /// and the model are too (bw-l4fr.2).
    #[tokio::test]
    async fn a_silent_record_does_not_clear_what_the_chat_was_set_to() {
        let root = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();

        let external = "11111111-2222-3333-4444-555555555555";
        let project = config.path().join("projects").join("a-project");
        std::fs::create_dir_all(&project).unwrap();
        // One ordinary turn. It names a model, because a record always does,
        // and says nothing at all about the effort or the permission mode.
        std::fs::write(
            project.join(format!("{external}.jsonl")),
            format!(
                "{}\n{}\n",
                json!({"type":"user","uuid":"u1","parentUuid":null,"message":{"role":"user","content":"What is the effort here?"}}),
                json!({"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"id":"turn-1","model":"claude-from-the-record","content":[{"type":"text","text":"It is whatever you set."}]}}),
            ),
        )
        .unwrap();

        let mut session = imported_session();
        session.provider = "claude".into();
        session.external_id = Some(external.into());
        session.permission_mode = "bypassPermissions".into();
        session.effort = Some("high".into());
        session.model = Some("a-model-the-user-picked".into());
        database.create_session(session.clone()).await.unwrap();

        import_claude_history(&database, config.path(), &session)
            .await
            .unwrap();

        let after = database
            .get_session(session.id.clone())
            .await
            .unwrap()
            .expect("the chat is still there after its record is read");
        assert_eq!(
            after.effort.as_deref(),
            Some("high"),
            "a record that names no effort cleared the one the chat was set to"
        );
        assert_eq!(
            after.permission_mode, "bypassPermissions",
            "a record that names no mode cleared the one the chat was set to"
        );
        // The record does name a model, and that is the one thing here it is
        // entitled to have the last word on.
        assert_eq!(after.model.as_deref(), Some("claude-from-the-record"));

        // And the chips are told the same, rather than being sent a null that
        // leaves them reading the default until something else corrects them.
        let events = database.events_since(session.id.clone(), 0).await.unwrap();
        let pinned = events
            .iter()
            .find(|event| event.kind == crate::workbench::protocol::EventKind::SessionPinned)
            .expect("reading a record pins what the chat runs as");
        assert_eq!(pinned.fields["effort"], "high");
    }

    /// A saved Claude chat is read once, not on every open.
    ///
    /// Reading never said it had read, so each open read the record again: a
    /// reset, then every row dropped as one already stored, and the reset left
    /// hiding the only copy. The chat went blank on its second open.
    #[tokio::test]
    async fn a_saved_claude_chat_opened_twice_is_read_once_and_stays_drawn() {
        use crate::workbench::protocol::EventKind;
        let root = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();

        let external = "22222222-3333-4444-5555-666666666666";
        let project = config.path().join("projects").join("a-project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(
            project.join(format!("{external}.jsonl")),
            format!(
                "{}\n{}\n",
                json!({"type":"user","uuid":"u1","parentUuid":null,"message":{"role":"user","content":"Hello"}}),
                json!({"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"id":"turn-1","model":"m","content":[{"type":"text","text":"Hi there."}]}}),
            ),
        )
        .unwrap();

        let mut session = imported_session();
        session.provider = "claude".into();
        session.external_id = Some(external.into());
        database.create_session(session.clone()).await.unwrap();

        for _ in 0..2 {
            import_claude_history(&database, config.path(), &session)
                .await
                .unwrap();
        }

        assert!(
            database
                .imported_by(session.id.clone())
                .await
                .unwrap()
                .is_some(),
            "reading the record did not say it was read"
        );
        let events = database.events_since(session.id.clone(), 0).await.unwrap();
        assert!(
            !events
                .iter()
                .any(|event| event.kind == EventKind::TranscriptReset),
            "the second open read the record again and reset the chat"
        );
        assert!(
            events
                .iter()
                .any(|event| event.kind == EventKind::MessageCompleted),
            "the chat's messages are not there after two opens"
        );
    }

    /// Being on a setting is not being offered it.
    ///
    /// This menu used to carry one model and one effort, both copied off the
    /// chat's own pins and labelled with the wire's spelling, which put a
    /// lowercase `high` in the picker and on the chip (bw-l4fr.5).
    #[test]
    fn archived_claude_menu_offers_no_catalog_of_its_own() {
        let mut session = imported_session();
        session.provider = "claude".into();
        session.model = Some("provider-model".into());
        session.effort = Some("provider-effort".into());

        let menu = claude_import_menu(&session);
        assert_eq!(menu["models"], json!([]));
        assert_eq!(menu["efforts"], json!([]));
        // This app's own vocabulary for Claude, which is not read off any
        // installed provider, is still offered.
        assert_eq!(menu["permissionModes"][0], "default");
    }

    #[tokio::test]
    async fn imported_menu_is_live_and_refreshable() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
        let session = imported_session();
        database.create_session(session.clone()).await.unwrap();
        let menu = json!({
            "type": "session.menu",
            "models": [{"id": "gpt-5", "label": "GPT-5"}],
            "permissionModes": [{"id": "on-request", "label": "Ask"}],
            "efforts": [{"id": "high", "label": "High"}]
        });

        append_import_menu(&database, &session, "codex", menu.clone())
            .await
            .unwrap();
        append_import_menu(&database, &session, "codex", menu)
            .await
            .unwrap();
        assert_eq!(
            database
                .events_since(session.id.clone(), 0)
                .await
                .unwrap()
                .len(),
            1
        );
        append_import_menu(
            &database,
            &session,
            "codex",
            json!({
                "type": "session.menu",
                "models": [{"id": "gpt-6", "label": "GPT-6"}]
            }),
        )
        .await
        .unwrap();
        let events = database.events_since(session.id.clone(), 0).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].fields["models"][0]["id"], "gpt-6");
    }

    #[tokio::test]
    async fn imported_settings_are_durable_visible_and_deduplicated() {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
        let session = imported_session();
        database.create_session(session.clone()).await.unwrap();
        let settings = [
            ("model", json!("gpt-5.4")),
            ("permissionMode", json!("never")),
            ("collaborationMode", json!("plan")),
        ];

        append_import_pinned(&database, &session, "codex", settings.clone())
            .await
            .unwrap();
        append_import_pinned(&database, &session, "codex", settings)
            .await
            .unwrap();

        let events = database.events_since(session.id, 0).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            super::super::protocol::EventKind::SessionPinned
        );
        assert_eq!(events[0].fields["model"], "gpt-5.4");
        assert_eq!(events[0].fields["permissionMode"], "never");
        assert_eq!(events[0].fields["collaborationMode"], "plan");
        let view = super::super::projection::fold_all(&events).view;
        assert_eq!(view["model"], "gpt-5.4");
        assert_eq!(view["permissionMode"], "never");
        assert_eq!(view["collaborationMode"], "plan");
    }
}

//! Production provider factory and supervised native driver adapters.

use super::actor::ChatDb;
use super::metadata::conversation_title;
use super::protocol::{Command, CommandKind, Event};
use super::registry::{leave_queued, LaunchFuture, LaunchedSession, ProviderDriver, SessionFactory};
use super::repository_trust::{self, question::Unstarted, TrustCheck};
use super::store::Session;
use crate::provider_cli::{self, ProviderId};
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;

#[derive(Clone)]
pub struct NativeProviderFactory {
    /// Every account a chat can start on, which is where its starting model,
    /// effort and permission mode are read from.
    accounts: super::profiles::Profiles,
    /// One lock for each chat, held by its history import while it runs.
    imports: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}

impl NativeProviderFactory {
    pub fn new(accounts: super::profiles::Profiles) -> Self {
        Self {
            accounts,
            imports: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    async fn schedule_import(&self, database: ChatDb, session: Session) {
        let import = self.imports.lock().await.entry(session.id.clone()).or_default().clone();
        let Ok(running) = import.try_lock_owned() else { return };
        let account = self.accounts.chat_dir(&session.provider, session.profile.as_deref());
        tokio::spawn(async move {
            let _running = running;
            super::import::fill(database, session, account).await;
        });
    }

    /// A live provider must never race the detached cold-read reconciliation.
    /// Joining here keeps transcript.reset/import batches strictly before the
    /// first new prompt and lets the live driver become the sole event source.
    /// The import can also run an agent on the chat's conversation, and a
    /// provider can allow only one. A start that is stopped while it waits
    /// here leaves the import in place for the next start to wait for.
    async fn finish_import(&self, session_id: &str) {
        let Some(import) = self.imports.lock().await.get(session_id).cloned() else { return };
        let _finished = import.lock().await;
        self.imports.lock().await.remove(session_id);
    }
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

pub(super) fn now() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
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
    let cli = crate::provider_cli::find(&ProviderId::stored(&provider))?;
    let project_path = required(command, "projectPath")?.to_string();
    let profile = field(command, "profileId").filter(|id| *id != super::profiles::SYSTEM);
    let at = field(command, "lastActiveAt")
        .map(str::to_string)
        .unwrap_or_else(now);
    // What was starred on the account the chat runs on, read from the same
    // files the star writes (`Profiles::default_files`). A saved model is
    // resolved against the account's model list when the chat connects.
    let account = accounts.chat_dir(&provider, profile);
    let owner = cli.defaults().yes().map(|defaults| defaults.for_chat(&account, Path::new(&project_path)));
    let model = field(command, "model").and_then(|model| super::model_rows::chosen(&provider, model));
    if let (CommandKind::SessionStart, Some(model)) = (command.kind, model) {
        cli.models().switch(&account, None, model)?;
    }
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
        model: model
            .map(str::to_string)
            .or_else(|| owner.as_ref().and_then(|settings| settings.model.clone())),
        permission_mode: field(command, "permissionMode")
            .map(str::to_string)
            .or_else(|| {
                owner
                    .as_ref()
                    .and_then(|settings| settings.permission_mode.clone())
            })
            .unwrap_or_else(|| cli.modes().start.to_string()),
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

pub(super) async fn existing(database: &ChatDb, command: &Command) -> Result<Option<Session>, String> {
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

pub(super) async fn append_state(
    database: &ChatDb,
    session_id: &str,
    state: &str,
    label: &str,
    detail: Option<&str>,
) -> Result<(), String> {
    let event: Event = serde_json::from_value(json!({
        "type":"session.state", "sessionId":session_id, "seq":0, "at":now(),
        "state":state, "label":label, "detail":detail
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

pub(crate) fn reset_event(session_id: &str) -> Result<Event, String> {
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
            append_state(&database, &session.id, "idle", "Usage limit", None).await?;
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
                            append_state(&database, &session.id, "dormant", "Asleep", None).await?;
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
                        append_state(&database, &session.id, "dormant", "Asleep", None).await?;
                        session
                    }
                };
                append_started(&database, &session, true).await?;
                // Opening is a read-only UI operation. Return immediately and
                // stream the one-time import into the event log; awaiting file
                // parsing or a provider's program here regresses open latency.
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
                    // Another agent for a turn that has begun: it goes on.
                    if command.at("midTurn") != true {
                        session.state = "starting".into();
                    }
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
            // A new chat that needs a model and names none is not a chat
            // waiting on a question we have to ask. We can see what the
            // provider has loaded and what the user last used, and one of those
            // is nearly always the answer — so pick it, and keep the menu for
            // the case where nothing at all is served (bw-u6cl.7).
            let cli = provider_cli::find(&ProviderId::stored(&session.provider))?;
            if create && super::model_rows::waits_for_one(&session) {
                let served = cli.availability().await;
                let last = database.last_model_for_provider(session.provider.clone()).await?;
                session.model = super::model_rows::to_start_on(&served.models, last.as_deref());
                // The chat would be made and its first message lost.
                if session.model.is_none() && command.at("brief")["text"].as_str().is_some_and(|text| !text.is_empty()) {
                    return Err(super::model_rows::none_chosen(&served));
                }
            }
            if create && super::model_rows::waits_for_one(&session) {
                database.create_session(session.clone()).await?;
                append_started(&database, &session, false).await?;
                let menu: Event = serde_json::from_value(json!({
                    "type":"session.menu", "sessionId":session.id, "seq":0, "at":now(),
                    "commands":[], "skills":[], "agentDefinitions":[], "agentControls":[],
                    "permissionModes":cli.modes().known.iter().map(|mode| mode.id).collect::<Vec<_>>(),
                    "currentMode":cli.modes().start,
                    "models":[], "currentModel":Value::Null, "efforts":[],
                    "currentEffort":Value::Null, "collaborationModes":[],
                    "currentCollaborationMode":Value::Null, "configOptions":[], "transport":"acp"
                }))
                .map_err(|error| error.to_string())?;
                database.append(menu).await?;
                append_state(&database, &session.id, "idle", "Choose a model", None).await?;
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
            let notice = (!create && command.at("reload") != true).then_some("Continuing this chat.");
            let brief = command.at("brief")["text"].as_str().filter(|text| !text.is_empty());
            let trust = repository_trust::look(&database, cli, Path::new(&session.cwd)).await?;
            let mut sign_in = None;
            let mut driver: Option<Box<dyn ProviderDriver>> = match trust {
                TrustCheck::Cleared(cleared) if provider_cli::to_fetch(cli).is_none() => match super::acp::client::AcpDriver::connect(database.clone(), session.clone(), create, &cleared).await {
                    Ok(driver) => {
                        if let Some(notice) = notice {
                            append_notice(&database, &session.id, notice).await?;
                        }
                        Some(Box::new(driver))
                    }
                    // The chat is made and asks to sign in. Its first message
                    // after that starts its agent.
                    Err(refusal) if create && refusal.sign_in => {
                        sign_in = Some(refusal.message);
                        None
                    }
                    Err(refusal) => return Err(refusal.message),
                },
                trust => {
                    if create {
                        database.create_session(session.clone()).await?;
                        append_started(&database, &session, false).await?;
                    }
                    Some(Box::new(Unstarted::begin(database.clone(), session.id.clone(), cli, trust, notice).await?))
                }
            };
            let stored = database
                .get_session(session.id.clone())
                .await?
                .unwrap_or(session);
            match (brief, driver.as_mut().filter(|driver| driver.has_agent())) {
                (Some(text), Some(driver)) => {
                    let prompt = Command {
                        kind: CommandKind::PromptSend,
                        fields: serde_json::Map::from_iter([
                            ("sessionId".into(), json!(stored.id)),
                            ("text".into(), json!(text)),
                        ]),
                    };
                    driver.command(&prompt).await?;
                }
                (Some(text), None) => leave_queued(&database, &stored.id, text, Value::Null).await?,
                (None, _) => {}
            }
            let mut reply = reply(&stored)?;
            if driver.as_ref().is_some_and(|driver| !driver.has_agent()) {
                reply["waits"] = json!(true);
            }
            if let Some(why) = sign_in {
                reply["signIn"] = json!(why);
            }
            Ok(LaunchedSession { session_id: stored.id.clone(), reply, driver })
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
    // Asked of the database: the agent may have named the chat since `session`
    // was read.
    let unnamed = database.get_session(session.id.clone()).await?.is_some_and(|now| now.title.is_none());
    if let Some(title) = unnamed.then(|| conversation_title(text)).flatten() {
        let event = json!({
            "type":"session.pinned", "sessionId":session.id, "seq":0, "at":at, "title":title, "titleSource":"prompt",
            "permissionMode":null, "model":null, "effort":null, "collaborationMode":null
        });
        database.append(serde_json::from_value(event).map_err(|error| error.to_string())?).await?;
    }
    database.mark_spoke(session.id.clone(), at).await?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Accounts for a test that starts on none of them.
    fn unused_accounts() -> crate::workbench::profiles::Profiles {
        crate::workbench::profiles::Profiles::new("/unused/profiles".into(), crate::provider_cli::SystemFolders::new())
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

    /// The driver keeps the chat as it was when it started.
    #[tokio::test]
    async fn a_chat_is_named_after_its_first_message_and_keeps_a_later_title() {
        use crate::workbench::protocol::EventKind;
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&root.path().join("workbench.db")).unwrap();
        let session = Session { title: None, ..a_codex_chat() };
        database.create_session(session.clone()).await.unwrap();
        let title = async || database.get_session("chat-1".into()).await.unwrap().unwrap().title;
        let mut heard = database.subscribe_all();

        record_user_for_transport(&database, &session, "one".into(), "Fix the export button", &[], None, None).await.unwrap();
        let first = title().await.expect("a title from the message");
        let mut told = Vec::new();
        while let Ok(update) = heard.try_recv() {
            told.extend(update.event.fields.get("title").cloned());
        }
        assert_eq!(told, [json!(first)], "the windows hear it");

        let event = json!({"type":"session.pinned","sessionId":"chat-1","seq":0,"at":now(),"title":"Export button","permissionMode":null,"model":null,"acp":{}});
        database.append(serde_json::from_value(event).unwrap()).await.unwrap();
        record_user_for_transport(&database, &session, "two".into(), "Now the import dialog", &[], None, None).await.unwrap();
        assert_eq!(title().await.as_deref(), Some("Export button"));
        let pins = database.events_since("chat-1".into(), 0).await.unwrap();
        assert_eq!(pins.iter().filter(|event| event.kind == EventKind::SessionPinned).count(), 2);
    }

    /// What an import of `chat-1` holds while it runs.
    async fn running_import(factory: &NativeProviderFactory) -> tokio::sync::OwnedMutexGuard<()> {
        let import = factory.imports.lock().await.entry("chat-1".into()).or_default().clone();
        import.lock_owned().await
    }

    #[tokio::test]
    async fn live_attach_waits_for_cold_history_reconciliation() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let factory = NativeProviderFactory::new(unused_accounts());
        let completed = Arc::new(AtomicBool::new(false));
        let task_completed = completed.clone();
        let running = running_import(&factory).await;
        tokio::spawn(async move {
            let _running = running;
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            task_completed.store(true, Ordering::SeqCst);
        });

        factory.finish_import("chat-1").await;

        assert!(completed.load(Ordering::SeqCst));
        assert!(!factory.imports.lock().await.contains_key("chat-1"));
    }

    /// The import runs an agent of its own on the chat's conversation, and a
    /// provider can allow only one.
    #[tokio::test]
    async fn a_start_after_one_that_was_stopped_still_waits_for_the_import() {
        let factory = NativeProviderFactory::new(unused_accounts());
        let running = running_import(&factory).await;
        let soon = std::time::Duration::from_millis(50);

        let stopped = tokio::time::timeout(soon, factory.finish_import("chat-1")).await;
        assert!(stopped.is_err(), "the first start did not wait for the import");
        let next = tokio::time::timeout(soon, factory.finish_import("chat-1")).await;
        assert!(next.is_err(), "the next start did not wait for the import");

        drop(running);
        tokio::time::timeout(std::time::Duration::from_secs(5), factory.finish_import("chat-1")).await.unwrap();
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
            std::collections::BTreeMap::from([("claude", root.path().join("system-claude")), ("codex", root.path().join("system-codex"))]),
        );
        for (provider, permission) in [("claude", "acceptEdits"), ("codex", "never")] {
            let work = profiles.create(provider, "Work").unwrap();
            let files = profiles.default_files(provider, Some(&work.id));
            for (kind, value) in [
                ("model", "model-starred-on-work"),
                ("effort", "high"),
                ("permission", permission),
            ] {
                files.write(provider, kind, value, &[]).unwrap();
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
}

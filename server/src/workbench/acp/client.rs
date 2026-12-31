//! Supervised ACP client driver backed by the official Rust SDK.

use super::super::{model_rows, store::CATALOGUE_BUILD};
use super::adapter;
use super::client_io::ClientIo;
use super::normalize::{AcpNormalizer, Asking};
use super::plans::PlanAnswer;
use crate::provider_cli::about::{Asks, Modes};
use crate::provider_cli::capabilities::{AlwaysAllow, ContextBreakdown, Controls, KeptRules, Rule, Steer, StopSubagent};
use crate::provider_cli::guidance::Guidance;
use crate::provider_cli::failure::Kind;
use crate::provider_cli::mcp::{Served, ServedServer};
use crate::provider_cli::models::{AsOffered, Models};
use crate::provider_cli::reader::{Form, Working};
use crate::provider_cli::tasks::SubagentSettings;
use crate::provider_cli::{self, Account, CliAdapter, Failure, ProviderId, Refusal, Support};
use crate::connectors;
use crate::workbench::actor::ChatDb;
use crate::workbench::protocol::{Command, CommandKind, Event, EventKind};
use crate::workbench::provider_settings::merge;
use crate::workbench::registry::{DriverFuture, ProviderDriver};
use crate::workbench::repository_trust::{self, Cleared};
use crate::workbench::session_policy;
use crate::workbench::handoff;
use crate::workbench::metadata::{added_by_atelier, GUIDANCE, PAGE};
use crate::workbench::store::{Session, SessionPatch};
use agent_client_protocol::schema::v1::{
    AudioContent, CancelNotification, CloseSessionRequest, ContentBlock,
    CreateElicitationRequest, CreateElicitationResponse, CreateTerminalRequest, ElicitationMode,
    EmbeddedResource, EmbeddedResourceResource, ImageContent, KillTerminalRequest,
    ListSessionsRequest, LoadSessionRequest, Meta, NewSessionRequest,
    PromptRequest, ReadTextFileRequest, ReleaseTerminalRequest, RequestPermissionOutcome,
    RequestPermissionRequest, RequestPermissionResponse, ResumeSessionRequest,
    SelectedPermissionOutcome, SessionConfigOptionValue, SetSessionConfigOptionRequest,
    ResourceLink, SetSessionModeRequest, TerminalOutputRequest, TextContent, TextResourceContents,
    WaitForTerminalExitRequest, WriteTextFileRequest,
};
use agent_client_protocol::{Agent, ConnectionTo, UntypedMessage};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, LazyLock};
use tokio::sync::{mpsc, oneshot, Mutex};

type Reply = oneshot::Sender<Result<Value, String>>;

const MAX_SESSION_LIST_PAGES: usize = 100;

/// The provider no longer has the session this chat was given.
///
/// A chat holds an id the provider handed out, and the provider is free to
/// forget it: an agent may never write down a session nobody prompted, and a
/// session whose record was removed cannot be resumed either. Reattaching to a
/// forgotten id fails, and the next message has nowhere to go.
///
/// ACP has one code for this, `ResourceNotFound`, and it is read first. An
/// agent that answers with a plain internal error still says which thing it
/// could not find: in common words, which are read here, or in its own, which
/// its adapter reads (bw-m15v.1).
fn remote_session_is_gone(provider: &str, error: &agent_client_protocol::Error, remote_id: &str) -> bool {
    if i32::from(error.code) == crate::workbench::provider_messages::RESOURCE_NOT_FOUND {
        return true;
    }
    let said = error.to_string();
    if crate::provider_cli::reader_of(provider).failure(&said).is_some_and(|failure| failure.kind == Kind::ConversationGone) {
        return true;
    }
    let said = said.to_ascii_lowercase();
    let names_the_session = said.contains("session")
        || said.contains("thread")
        || (!remote_id.is_empty() && said.contains(&remote_id.to_ascii_lowercase()));
    let says_it_is_absent = ["not found", "no such", "does not exist", "unknown", "missing"]
        .iter()
        .any(|phrase| said.contains(phrase));
    names_the_session && says_it_is_absent
}

/// How long a chat must be silent before its open turn is treated as stalled
/// rather than working. A working chat emits events well within this window:
/// model output, tool progress, a subagent's output.
const STALLED_TURN_GRACE: u64 = 25;

/// How long a call that starts a subagent may take until the subagent works
/// and can be stopped, and how often that is looked at.
const SUBAGENT_BEGINS_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);
const SUBAGENT_LOOK_EVERY: std::time::Duration = std::time::Duration::from_millis(200);

/// How often Stop looks whether everything has ended.
const STOP_LOOK_EVERY: std::time::Duration = std::time::Duration::from_millis(50);

/// How often the progress of a workflow is looked up that the agent does not
/// tell by itself.
const WORKFLOW_LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// How often the watcher started by a stop polls, and for how long. The stall
/// it clears starts at the stop; a chat still working minutes later is past it,
/// and a turn that stalls after that has a different cause.
const STALLED_TURN_TICK: u64 = 5;
const STALLED_TURN_WATCH: u64 = 300;

/// Provider-neutral metadata returned by ACP `session/list`.
///
/// This is deliberately the only discovery shape the workbench consumes. An
/// adapter's `_meta` remains intact for future standardized or extension
/// fields; nothing one provider alone knows belongs in the discovery layer.
#[derive(Clone, Debug, PartialEq)]
pub struct ListedSession {
    pub session_id: String,
    pub cwd: PathBuf,
    pub title: Option<String>,
    pub updated_at: Option<String>,
    pub meta: Value,
}

/// How this client introduces itself.
///
/// `live` says whether an agent it sends work off to may be handed over as a
/// session of its own. That is worth having on a chat being driven — a subagent
/// gets its own transcript, its own clock and its own bill — but it is a
/// promise about a running agent, and a replay has none: a bundled agent, told
/// this client takes native subagent sessions, withholds every subagent's call
/// from a `session/load` and sends nothing in its place, so the subagent
/// vanishes from a chat read back. The same load answers with the call and its
/// result once the promise is dropped.
/// The seven `fs/*` and `terminal/*` handlers, attached to a builder.
///
/// Every handshake this app makes says `fs` and `terminal` are supported, and
/// only the live one had the handlers behind that claim. A replay or a
/// discovery client that an agent took at its word got `method_not_found` back
/// for a capability it had just been promised. A macro rather than a function
/// because a builder's type is the whole chain built so far (bw-t26l.20).
macro_rules! serving_client_io {
    ($builder:expr, $io:expr) => {{
        let read_io = $io.clone();
        let write_io = $io.clone();
        let create_terminal_io = $io.clone();
        let terminal_output_io = $io.clone();
        let release_terminal_io = $io.clone();
        let wait_terminal_io = $io.clone();
        let kill_terminal_io = $io.clone();
        $builder
            .on_receive_request(
                async move |request: ReadTextFileRequest, responder, _connection| {
                    responder.respond(read_io.read(request).await?)
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: WriteTextFileRequest, responder, _connection| {
                    responder.respond(write_io.write(request).await?)
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: CreateTerminalRequest, responder, _connection| {
                    responder.respond(create_terminal_io.create_terminal(request).await?)
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: TerminalOutputRequest, responder, _connection| {
                    responder.respond(terminal_output_io.terminal_output(request).await?)
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: ReleaseTerminalRequest, responder, _connection| {
                    responder.respond(release_terminal_io.release_terminal(request).await?)
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                // In a task of its own: a command may run for hours, and no other
                // message of the agent is read before this returns.
                async move |request: WaitForTerminalExitRequest, responder, connection| {
                    let io = wait_terminal_io.clone();
                    connection.spawn(async move { responder.respond_with_result(io.wait_terminal(request).await) })
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: KillTerminalRequest, responder, _connection| {
                    responder.respond(kill_terminal_io.kill_terminal(request).await?)
                },
                agent_client_protocol::on_receive_request!(),
            )
    }};
}

/// Answer the two questions an agent can ask, on a connection where nobody is
/// there to answer them.
///
/// A listing and a history replay are connections like any other: the handshake
/// promises `fs`, `terminal` and `elicitation`, and an agent that takes the
/// client at its word may ask any of them at any point. An agent that needs to
/// be signed in asks exactly there — before it can hand over a single line of
/// history.
///
/// Unserved, that request got no reply at all. Not a refusal: nothing. The
/// agent waited on an answer that was never coming, the load never finished,
/// and the chat sat blank on screen forever — an external chat that is
/// "completely broken" with no error anywhere to say why.
///
/// Neither of these connections has a person on the other end of it: a replay
/// is not a place anyone can be asked anything, and there is no live chat to
/// draw the question in. So say so, in the words ACP has for it — `decline` for
/// an elicitation, `cancelled` for a permission — and let the agent do whatever
/// it does when the answer is no. Whatever that is, it is an answer, and the
/// chat either loads or fails out loud (bw-t26l.22).
macro_rules! declining_prompts {
    ($builder:expr) => {{
        $builder
            .on_receive_request(
                async move |_request: CreateElicitationRequest, responder, _connection| {
                    responder.respond(
                        serde_json::from_value(json!({"action":"decline"})).map_err(acp_error)?,
                    )
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |_request: RequestPermissionRequest, responder, _connection| {
                    responder.respond(RequestPermissionResponse::new(
                        RequestPermissionOutcome::Cancelled,
                    ))
                },
                agent_client_protocol::on_receive_request!(),
            )
    }};
}

/// The one version of ACP this client speaks.
///
/// Sent on every handshake and checked against what comes back: the agent
/// answers with the version it will actually use, which is not always the one
/// it was asked for.
const SPEAKS: u64 = 1;

/// Whether the version the agent came back with is one this client can speak.
///
/// The handshake negotiates: the agent replies with the version it will use,
/// and a client that cannot speak it is told to stop there rather than talk
/// past it. Nothing read this, so an agent that answered "0" -- the pre-release
/// version, which this app has never spoken -- was carried on with, and the
/// failure surfaced later as unexplained nonsense somewhere in the middle of a
/// turn instead of as one sentence at the door (bw-t26l.20).
///
/// Only a STATED mismatch refuses. An adapter that omits the field has not said
/// it is speaking something else, and the ones this app bundles all speak 1.
fn agreed_version(initialized: &Value) -> Result<(), agent_client_protocol::Error> {
    match initialized["protocolVersion"].as_u64() {
        Some(agreed) if agreed != SPEAKS => Err(acp_error(format!(
            "ACP version mismatch: agent uses {agreed}, Atelier supports {SPEAKS}"
        ))),
        _ => Ok(()),
    }
}

fn initialize_request(live: bool) -> Result<UntypedMessage, agent_client_protocol::Error> {
    // `subagent-transcript` and `jetbrains` are extensions, and ACP puts an
    // extension under `_meta`. `subagents` is one too -- there is no such field
    // in the spec -- but the adapters this app ships read it off the top level,
    // so it is stated in both places: under `_meta` where the protocol says an
    // extension lives, and beside the real capabilities where the shipped
    // adapter looks for it (bw-t26l.20).
    // `terminal_output` is the other half of ACP's own terminals, for a
    // provider that runs the shell itself rather than asking this client to.
    // Said, a command's tool call arrives as `{"type":"terminal"}` with the
    // bytes and the exit code beside it under `_meta`; unsaid, it arrives as a
    // paragraph of text with no exit code in it, which is what the screen used
    // to draw a shell from (bw-t26l.20).
    let mut meta =
        json!({"subagent-transcript": true, "subagents": {}, "terminal_output": true});
    if live {
        meta["jetbrains"] =
            json!({"air": {"version":1,"capabilities":["nativeSubagentSessions"]}});
    }
    UntypedMessage::new(
        "initialize",
        json!({
            "protocolVersion": SPEAKS,
            "clientInfo": {
                "name":"atelier", "title":"Atelier",
                "version":env!("CARGO_PKG_VERSION")
            },
            "clientCapabilities": {
                "fs": {"readTextFile":true,"writeTextFile":true},
                "terminal": true,
                "subagents": {},
                "plan": {},
                "elicitation": {"form":{},"url":{}},
                "session": {"configOptions":{"boolean":{}}},
                "_meta": meta
            }
        }),
    )
}

/// Enumerate every session an ACP agent knows, following its opaque cursors.
/// A caller may fall back to legacy discovery only when this returns an error
/// (adapter unavailable, capability absent, authentication, or bad peer).
pub async fn list_sessions(
    provider: &str,
    cwd: Option<&Path>,
    account: &Account,
) -> Result<Vec<ListedSession>, String> {
    let cleared = repository_trust::outside_a_project(provider_cli::find(&ProviderId::stored(provider))?)?;
    let agent = adapter::agent(&cleared, None, None, account, &[]).await?;
    let filter = cwd.map(Path::to_path_buf);
    let client = declining_prompts!(agent_client_protocol::Client.builder());
    client
        .connect_with(
            agent,
            async move |connection: ConnectionTo<Agent>| {
                let initialized = connection
                    .send_request(initialize_request(false)?)
                    .block_task()
                    .await?;
                agreed_version(&initialized)?;
                if initialized
                    .pointer("/agentCapabilities/sessionCapabilities/list")
                    .is_none()
                {
                    return Err(acp_error(format!("{NOT_ADVERTISED} session/list")));
                }

                let mut listed = Vec::new();
                let mut cursor: Option<String> = None;
                let mut seen = HashSet::new();
                for _ in 0..MAX_SESSION_LIST_PAGES {
                    let response = connection
                        .send_request(
                            ListSessionsRequest::new()
                                .cwd(filter.clone())
                                .cursor(cursor.clone()),
                        )
                        .block_task()
                        .await?;
                    listed.extend(response.sessions.into_iter().map(|session| ListedSession {
                        session_id: session.session_id.to_string(),
                        cwd: session.cwd,
                        title: session.title,
                        updated_at: session.updated_at,
                        meta: serde_json::to_value(session.meta).unwrap_or(Value::Null),
                    }));
                    let Some(next) = response.next_cursor else {
                        return Ok(listed);
                    };
                    if !seen.insert(next.clone()) {
                        return Err(acp_error("agent repeated a session/list cursor"));
                    }
                    cursor = Some(next);
                }
                Err(acp_error(
                    "agent exceeded the session/list page safety bound",
                ))
            },
        )
        .await
        .map_err(|error| error.to_string())
}

/// One request to a provider started for it, with the provider's refusal
/// still whole: its code and data say what it was, which text no longer can.
/// The outer error is this app's own: no adapter to start.
async fn one_shot_call(
    cleared: Cleared,
    model: Option<&str>,
    account: &Account,
    capability: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Result<Value, agent_client_protocol::Error>, String> {
    let agent = adapter::agent(&cleared, model, None, account, &[]).await?;
    let capability = capability.map(str::to_string);
    let method = method.to_string();
    Ok(agent_client_protocol::Client
        .builder()
        .connect_with(agent, async move |connection: ConnectionTo<Agent>| {
            let initialized = connection.send_request(initialize_request(false)?).block_task().await?;
            agreed_version(&initialized)?;
            if capability
                .as_deref()
                .is_some_and(|path| initialized.pointer(path).is_none())
            {
                return Err(acp_error(format!("{NOT_ADVERTISED} {method}")));
            }
            if method == "authenticate" {
                let requested = params["methodId"].as_str().unwrap_or_default();
                let offered = initialized["authMethods"]
                    .as_array()
                    .is_some_and(|methods| methods.iter().any(|entry| entry["id"] == requested));
                if !offered {
                    return Err(acp_error("agent did not advertise that authentication method"));
                }
            }
            connection
                .send_request(UntypedMessage::new(&method, params)?)
                .block_task()
                .await
        })
        .await)
}

pub async fn authenticate(provider: &str, method_id: &str) -> Result<Value, String> {
    let cleared = repository_trust::outside_a_project(provider_cli::find(&ProviderId::stored(provider))?)?;
    one_shot_call(cleared, None, &Account::System, None, "authenticate", json!({"methodId":method_id}))
        .await?
        .map_err(|error| error.to_string())
}

pub async fn delete_session(session: &Session) -> Result<Value, String> {
    let external_id = session
        .external_id
        .as_deref()
        .ok_or_else(|| "saved session has no provider id".to_string())?;
    let outcome = one_shot_call(
        repository_trust::outside_a_project(provider_cli::find(&ProviderId::stored(&session.provider))?)?,
        session.model.as_deref(),
        &super::super::profiles::account(&session.provider, session.profile.as_deref())?,
        Some("/agentCapabilities/sessionCapabilities/delete"),
        "session/delete",
        json!({"sessionId":external_id}),
    )
    .await?;
    provider_delete_outcome(&session.provider, outcome, external_id).map(|()| Value::Null)
}

/// What a provider's answer to `session/delete` means for the chat's delete.
///
/// A provider is free to forget a session on its own, by removing old records
/// after some time. Nothing of it is left to delete, so the delete is done;
/// refusing it kept the app's copy for good and stalled every cleanup on the
/// same chats. Read as a forgotten session is read everywhere else
/// (`remote_session_is_gone`).
fn provider_delete_outcome(
    provider: &str,
    outcome: Result<Value, agent_client_protocol::Error>,
    remote_id: &str,
) -> Result<(), String> {
    match outcome {
        Ok(_) => Ok(()),
        Err(error) if remote_session_is_gone(provider, &error, remote_id) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

pub async fn fork_session(database: &ChatDb, session: &Session) -> Result<Value, String> {
    let external_id = session
        .external_id
        .as_deref()
        .ok_or_else(|| "saved session has no provider id".to_string())?;
    let cli = provider_cli::find(&ProviderId::stored(&session.provider))?;
    one_shot_call(
        repository_trust::look(database, cli, Path::new(&session.cwd)).await?.cleared()?,
        session.model.as_deref(),
        &super::super::profiles::account(&session.provider, session.profile.as_deref())?,
        Some("/agentCapabilities/sessionCapabilities/fork"),
        "session/fork",
        json!({"sessionId":external_id,"cwd":session.cwd,"mcpServers":[]}),
    )
    .await?
    .map_err(|error| error.to_string())
}

/// The answer to `providers/list`, with what the provider says of the API in
/// use: whether every chat uses it unless the user changed it, and whether it
/// is the provider's own kind.
fn with_apis_named(provider: &str, mut providers: Value) -> Value {
    let Some(apis) = provider_cli::find(&ProviderId::stored(provider)).ok().and_then(|cli| cli.apis().yes()) else {
        return providers;
    };
    for current in providers.as_array_mut().into_iter().flatten().filter_map(|entry| entry["current"].as_object_mut()) {
        let text = |name: &str| current.get(name).and_then(Value::as_str).unwrap_or_default();
        let (ordinary, own) = (apis.ordinary(text("apiType"), text("baseUrl")), apis.own(text("apiType")));
        current.insert("ordinary".into(), json!(ordinary));
        current.insert("ownApi".into(), json!(own));
    }
    providers
}

fn replay_delivery(event: Event) -> Event {
    let mut value = serde_json::to_value(event).expect("canonical ACP event serializes");
    if let Some(provider) = value["providerEvent"].as_object_mut() {
        provider.insert("delivery".into(), json!("replay"));
    }
    serde_json::from_value(value).expect("delivery does not change the event shape")
}

/// Load a saved provider session through ACP and materialize the replay through
/// the same normalizer used for live `session/update` notifications.
pub async fn load_history(
    database: &ChatDb,
    session: &Session,
    times: &crate::provider_cli::records::CallTimes,
    external_session: bool,
    cleared: &Cleared,
) -> Result<(), String> {
    match super::super::provider_reconciliation::complete_history_choice(database, &session.id)
        .await?
    {
        super::super::provider_reconciliation::HistoryChoice::Leave => return Ok(()),
        super::super::provider_reconciliation::HistoryChoice::KeepLocal => {
            database.mark_imported(session.id.clone()).await?;
            return Ok(());
        }
        super::super::provider_reconciliation::HistoryChoice::Read => {}
    }
    let remote_id = session
        .external_id
        .clone()
        .ok_or_else(|| "saved session has no provider id".to_string())?;
    let account = super::super::profiles::account(&session.provider, session.profile.as_deref())?;
    let agent = adapter::agent(cleared, session.model.as_deref(), None, &account, &[]).await?;
    let shared_library = super::super::library::snapshot(Path::new(&session.cwd))?;
    let policy = session_policy::build_with_library(Path::new(&session.cwd), &shared_library);
    let shared_servers = session_servers(&shared_library, Path::new(&session.cwd), true)?;
    let folder = account_folder(&session.provider, session.profile.as_deref());
    let meta = session_meta(cleared.cli(), &policy, &folder);
    let local_id = session.id.clone();
    let provider = session.provider.clone();
    let cwd = PathBuf::from(&session.cwd);
    let mut history_normalizer = AcpNormalizer::new(cwd.clone());
    history_normalizer.on_account(folder.clone());
    history_normalizer.shared_library(&shared_library);
    let normalizer = Arc::new(Mutex::new(history_normalizer));
    let collected = Arc::new(Mutex::new(Vec::<Event>::new()));
    let update_normalizer = normalizer.clone();
    let update_events = collected.clone();
    let update_session = local_id.clone();
    let update_provider = provider.clone();
    // A replay serves the same `fs/*` and `terminal/*` calls a live chat does.
    // It advertises them either way -- the handshake is the same one -- and
    // until now there was nothing behind that claim here: an agent that took
    // the client at its word mid-load got `method_not_found` for a capability
    // it had just been promised (bw-t26l.20).
    let io = ClientIo::new(&local_id, cwd.clone())?;
    let updates_io = io.clone();
    let client = agent_client_protocol::Client
        .builder()
        .on_receive_notification(
            async move |notification: UntypedMessage, _connection| {
                if notification.method() != "session/update" {
                    return Ok(());
                }
                let raw =
                    super::client_io::with_terminal_output(&updates_io, notification.params()).await;
                let events = update_normalizer
                    .lock()
                    .await
                    .update(&update_session, &update_provider, &raw)
                    .into_iter()
                    .map(replay_delivery);
                update_events.lock().await.extend(events);
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        );
    let client = declining_prompts!(serving_client_io!(client, io));
    let finish_normalizer = normalizer.clone();
    let finish_events = collected.clone();
    let finish_session = local_id.clone();
    let finish_provider = provider.clone();
    let (modes, config_options, agent_controls) = client
        .connect_with(
            agent,
            async move |connection: ConnectionTo<Agent>| {
                let initialized = connection
                    .send_request(initialize_request(false)?)
                    .block_task()
                    .await?;
                agreed_version(&initialized)?;
                if initialized.pointer("/agentCapabilities/loadSession") != Some(&Value::Bool(true))
                {
                    return Err(acp_error(format!("{NOT_ADVERTISED} session/load")));
                }
                let agent_controls = agent_controls(cleared.cli(), &initialized);
                let response = connection
                    .send_request(LoadSessionRequest::new(remote_id.clone(), cwd).mcp_servers(shared_servers).meta(meta))
                    .block_task()
                    .await?;
                let end = json!({"sessionId":remote_id,"stopReason":"end_turn"});
                let closing = finish_normalizer
                    .lock()
                    .await
                    .finish_turn(&finish_session, &finish_provider, &end)
                    .into_iter()
                    .map(replay_delivery);
                finish_events.lock().await.extend(closing);
                Ok((
                    serde_json::to_value(response.modes).map_err(acp_error)?,
                    serde_json::to_value(response.config_options).map_err(acp_error)?,
                    agent_controls,
                ))
            },
        )
        .await
        .map_err(|error| error.to_string())?;

    let mut events = std::mem::take(&mut *collected.lock().await);
    // A replay closes every call it left open, because a replay is over. In an
    // external session (a chat open in another live process), a call with no
    // recorded result is not over: it is the command that process is running
    // now, and the transcript follower completes it when the result is written
    // (bw-iavgo.2).
    if external_session {
        events.retain(|event| {
            event.kind != EventKind::ToolCompleted
                || event
                    .fields
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .and_then(|id| times.get(id))
                    .is_none_or(|time| time.0.is_none() || time.1.is_some())
        });
    }
    let menu = menu_fields(
        &session.provider,
        &folder,
        session.model.as_deref(),
        &modes,
        &config_options,
        &agent_controls,
        &json!([]),
    );
    let pinned_model = exact_current_model(&session.provider, &menu).as_str().map(str::to_string);
    let pinned_mode = menu["currentMode"].as_str().map(str::to_string);
    let pinned_effort = menu["currentEffort"].as_str().map(str::to_string);
    let pinned_collaboration = menu["currentCollaborationMode"]
        .as_str()
        .map(str::to_string);
    let mut replay = Vec::with_capacity(events.len() + 1);
    replay.push(menu_event(&session.id, menu)?);
    if !events.is_empty() && database.timeline_count(session.id.clone()).await? > 0 {
        replay.push(super::super::provider::reset_event(&session.id)?);
    }
    replay.append(&mut events);
    // ACP session/update carries no event timestamp. A historical load must
    // never make an old chat look newly active merely because it was opened.
    // Use the authoritative session/list clock for the entire replay batch.
    for event in &mut replay {
        event
            .fields
            .insert("at".into(), json!(session.last_active_at));
        // Except a call the transcript dates: dated by the batch, every call in
        // it would start and end at the same instant (bw-iavgo.1).
        let call = event.fields.get("toolCallId").and_then(Value::as_str);
        let dated = match (&event.kind, call) {
            (EventKind::ToolStarted, Some(id)) => times.get(id).and_then(|time| time.0.clone()),
            (EventKind::ToolCompleted, Some(id)) => times.get(id).and_then(|time| time.1.clone()),
            _ => None,
        };
        if let Some(at) = dated {
            event.fields.insert("at".into(), json!(at));
        }
    }
    database.append_replay(replay).await?;
    database
        .update_session(
            session.id.clone(),
            SessionPatch {
                model: Some(pinned_model),
                permission_mode: pinned_mode,
                effort: Some(pinned_effort),
                collaboration_mode: Some(pinned_collaboration),
                ..SessionPatch::default()
            },
            None,
        )
        .await?;
    database.mark_imported(session.id.clone()).await
}

/// Ask a provider what it offers, on behalf of a chat that is not awake.
///
/// A stopped chat lists the commands its provider last announced, kept beside
/// the provider's catalogue; one whose provider has never announced any under
/// this build (a catalogue kept before commands were) listed none until a chat
/// woke. This opens a throwaway session in the chat's folder, or in an empty
/// one where the agent would run a repository's code, keeps what the adapter
/// announces, and closes it. The chat itself is not touched: its own
/// conversation is neither loaded nor resumed, and no prompt is sent. An
/// adapter that names no commands in time is an error, so it is asked again
/// later (bw-zldt.2).
///
/// The efforts are those of the model the session starts on, or of `on`.
pub async fn ask_provider_catalogue(session: &Session, on: Option<&str>) -> Result<(Value, Vec<Value>), String> {
    if adapter_refused_recently(&session.provider, session.profile.as_deref()).await {
        return Err(format!("{} rejected the connection. Try again in a moment.", provider_cli::name_of(&session.provider)));
    }
    let cli_build = super::super::provider_build::current(&session.provider);
    let account = super::super::profiles::account(&session.provider, session.profile.as_deref())?;
    let cli = provider_cli::find(&ProviderId::stored(&session.provider))?;
    if let Some(why) = provider_cli::not_downloaded(cli) {
        return Err(why);
    }
    let cleared = repository_trust::outside_a_project(cli)?;
    let agent = adapter::agent(&cleared, session.model.as_deref(), None, &account, &[]).await?;
    let shared_library = super::super::library::snapshot(Path::new(&session.cwd))?;
    let policy = session_policy::build_with_library(Path::new(&session.cwd), &shared_library);
    let meta = session_meta(cli, &policy, &account_folder(&session.provider, session.profile.as_deref()));
    let cwd = cleared.folder().unwrap_or(Path::new(&session.cwd)).to_path_buf();
    let announced = Arc::new(Mutex::new(Value::Null));
    let heard = Arc::new(tokio::sync::Notify::new());
    let (update_announced, update_heard) = (announced.clone(), heard.clone());
    let io = ClientIo::new(&session.id, cwd.clone())?;
    let signed_in = account.clone();
    let folder = account_folder(&session.provider, session.profile.as_deref());
    let settings = folder.clone();
    let client = agent_client_protocol::Client
        .builder()
        .on_receive_notification(
            async move |notification: UntypedMessage, _connection| {
                let raw = notification.params();
                if notification.method() == "session/update"
                    && raw.pointer("/update/sessionUpdate") == Some(&json!("available_commands_update"))
                {
                    *update_announced.lock().await = raw["update"]["availableCommands"].clone();
                    update_heard.notify_one();
                }
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        );
    let client = declining_prompts!(serving_client_io!(client, io));
    let answered = client
        .connect_with(agent, async move |connection: ConnectionTo<Agent>| {
            let initialized = connection.send_request(initialize_request(false)?).block_task().await?;
            agreed_version(&initialized)?;
            let agent_controls = agent_controls(cli, &initialized);
            let response = connection
                .send_request(NewSessionRequest::new(cwd).meta(meta))
                .block_task()
                .await?;
            keep_plan(cli, &signed_in, response.meta.as_ref());
            // The adapters announce their commands a beat after the session
            // exists; one that says nothing in this time has nothing to add.
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), heard.notified()).await;
            let mut config_options = serde_json::to_value(response.config_options).map_err(acp_error)?;
            if let Some(model) = on {
                let from = current_option(&config_options, &["model"]).as_str().map(str::to_string);
                let switch = cli.models().switch(&settings, from.as_deref(), model).map_err(acp_error)?;
                let first = switch.first.map(|(option, value)| (ConfigTarget::Exact(option.into()), value.to_string()));
                for (target, value) in first.into_iter().chain([(ConfigTarget::Model, switch.model)]) {
                    let key = config_option_id(&config_options, &target).ok_or_else(|| acp_error("the agent cannot change its model"))?;
                    let changed = connection.send_request(SetSessionConfigOptionRequest::new(response.session_id.clone(), key, value.as_str())).block_task().await?;
                    config_options = serde_json::to_value(changed.config_options).map_err(acp_error)?;
                }
            }
            if initialized.pointer("/agentCapabilities/sessionCapabilities/close").is_some() {
                let _ = connection
                    .send_request(CloseSessionRequest::new(response.session_id.clone()))
                    .block_task()
                    .await;
            }
            Ok((
                serde_json::to_value(response.modes).map_err(acp_error)?,
                config_options,
                agent_controls,
                response.session_id.to_string(),
            ))
        })
        .await
        .map_err(|error| error.to_string());
    note_adapter_answer(&session.provider, session.profile.as_deref(), is_refusal(&answered)).await;
    let (modes, config_options, agent_controls, opened) = answered?;
    if let Some(one_shot) = cli.one_shot().yes() {
        one_shot.forget(account, opened).await;
    }
    let mut menu = menu_fields(&session.provider, &folder, session.model.as_deref(), &modes, &config_options, &agent_controls, &json!([]));
    let commands = std::mem::take(&mut *announced.lock().await);
    if commands.as_array().is_none_or(|list| list.is_empty()) {
        return Err(format!("{} didn't list its commands before the timeout", provider_cli::name_of(&session.provider)));
    }
    menu["commands"] = commands;
    menu[CATALOGUE_BUILD] = json!(cli_build);
    Ok((menu, shared_library.commands()))
}

/// Gives one stopped chat the catalogue a provider answered with; see
/// [`ask_provider_catalogue`].
pub async fn offer_provider_catalogue(
    database: &ChatDb,
    session_id: &str,
    menu: Value,
    shared: Vec<Value>,
) -> Result<(), String> {
    database
        .offer_catalogue(session_id.to_string(), menu_event(session_id, menu)?, shared)
        .await
}

/// Whether the agent has asked the user something and waits for the answer.
async fn waits_for_the_user(permissions: &PermissionBroker, elicitations: &ElicitationBroker) -> bool {
    permissions.pending.lock().await.values().any(|ask| !ask.answer.is_closed())
        || elicitations.pending.lock().await.values().any(|ask| !ask.answer.is_closed())
}

/// Keep the plan of `account`, where the agent names it in the `_meta` of its
/// answer when a session is opened.
fn keep_plan(cli: &dyn CliAdapter, account: &Account, meta: Option<&Meta>) {
    let Some(plan) = meta
        .and_then(|meta| cli.accounts().yes()?.plan(&Value::Object(meta.clone())))
    else {
        return;
    };
    super::super::profiles::keep_plan(cli, account, Some(&plan));
}

/// Send `content` into the running turn the way this provider's agent takes it.
fn steering(provider: &str, content: Vec<ContentBlock>, reply: Reply) -> Result<Control, String> {
    Ok(match controls_of(provider)?.steer.or_refuse()? {
        Steer::Method(method) => Control::Steer { method, content, reply },
        Steer::SecondPrompt => Control::Prompt { content, command: None, reply },
    })
}

/// How long an agent may take to end its commands before its process is ended.
/// A command that ignores a first signal is given 3 seconds by the agent. Stop,
/// which waits for this, is itself given up after 5.
const LETS_GO_WITHIN: std::time::Duration = std::time::Duration::from_secs(4);

/// Have an agent end what it runs, because its process is about to be ended.
async fn let_go(connection: &ConnectionTo<Agent>, remote_id: &str) {
    let closed = connection.send_request(CloseSessionRequest::new(remote_id.to_string())).block_task();
    match tokio::time::timeout(LETS_GO_WITHIN, closed).await {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => tracing::warn!(remote_id, %error, "the agent did not close its session"),
        Err(_) => tracing::warn!(remote_id, "the agent did not close its session in time"),
    }
}

fn controls_of(provider: &str) -> Result<Controls, String> {
    Ok(provider_cli::find(&ProviderId::stored(provider))?.controls())
}

/// What the user can do with one running subagent, as the menu lists it.
fn agent_controls(cli: &dyn CliAdapter, initialized: &Value) -> Value {
    if matches!(cli.controls().stop_subagent, Support::Yes(StopSubagent::Cancel)) {
        return json!(["stop", "say"]);
    }
    let told = initialized.pointer("/_meta/atelier/subagentControls").filter(|controls| controls.is_array());
    told.cloned().unwrap_or_else(|| json!([]))
}

enum Control {
    /// Sent during a turn, it is where the turn goes on.
    Prompt {
        content: Vec<ContentBlock>,
        /// The message this was made from, to give to another agent if this
        /// one turns out to have lost the session. `None` when it is not to be
        /// sent a second time.
        command: Option<Command>,
        reply: Reply,
    },
    Steer {
        method: &'static str,
        content: Vec<ContentBlock>,
        reply: Reply,
    },
    Subagent {
        action: String,
        agent_id: String,
        reply: Reply,
    },
    /// End the work of these conversations, which the agent runs beside the
    /// chat's own: ACP's `session/cancel` for each.
    CancelSubagents {
        conversations: Vec<String>,
        reply: Reply,
    },
    /// End the turn and the agent's process, for an agent that does not end
    /// its turn when it is asked to.
    Cancel {
        reply: Reply,
    },
    /// End everything the agent does and keep its process. `whole` is
    /// Atelier's own request, which answers when it is done; without it this
    /// is the protocol's `session/cancel`, which ends the main agent's turn.
    StopAll {
        whole: bool,
        reply: Reply,
    },
    /// End the running turn and keep the agent: the protocol's own
    /// `session/cancel`, without the connection going with it.
    Interrupt {
        reply: Reply,
    },
    /// Stop the tools the main agent is running and none of its subagents:
    /// Atelier's own `_atelier/session/stop-main` (bw-pnhyd.1).
    StopMain {
        reply: Reply,
    },
    Mode {
        /// The mode the agent is told to enter, in its own word.
        value: String,
        /// The mode the user picked, in the app's word. It is what the chat
        /// is pinned to and what the chips draw.
        selected: String,
        reply: Reply,
    },
    Config {
        target: ConfigTarget,
        value: Value,
        reply: Reply,
    },
    WindowNow {
        reply: Reply,
    },
    Close {
        reply: Reply,
    },
    Disconnect {
        reply: Reply,
    },
}

enum ConfigTarget {
    Model,
    Effort,
    Collaboration,
    Exact(String),
}

#[derive(Default)]
struct PermissionBroker {
    pending: Mutex<HashMap<String, PendingPermission>>,
    plan_options: Mutex<HashMap<String, (String, String)>>,
    /// Whether the chat has auto-approve on, in which the app presses the
    /// allow option instead of drawing a card and waiting.
    ///
    /// Kept here rather than read from the chat record on each question: the
    /// question is answered on the reading loop, the record is behind the
    /// database, and the one thing that has to be known is a single bit that
    /// changes only when the user flips the setting.
    answers_itself: std::sync::atomic::AtomicBool,
    /// Where Atelier has to remember what the user always allows.
    rules: Option<RulesHere>,
}

/// The rules Atelier keeps for the agent of one chat.
struct RulesHere {
    of: &'static dyn KeptRules,
    /// The folder of the account the chat runs as.
    account: Option<PathBuf>,
    /// The ones the user made since the agent started, which it has not read.
    made: std::sync::Mutex<HashSet<String>>,
}

impl RulesHere {
    fn allows(&self, rule: &Rule) -> bool {
        self.made.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&rule.kept)
    }

    /// Hold to a rule for the rest of this chat, and keep it for later ones.
    async fn make(&self, rule: Rule) -> Result<(), String> {
        self.made.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(rule.kept.clone());
        let (of, account) = (self.of, self.account.clone().ok_or("this computer has no home folder")?);
        tokio::task::spawn_blocking(move || of.keep(&account, &rule.kept)).await.map_err(|error| error.to_string())?
    }
}

/// The option Atelier adds to a permission request to make a rule of it.
const ALWAYS: &str = "atelier-always-allow";

struct PendingPermission {
    answer: oneshot::Sender<PermissionAnswer>,
    /// The row of the subagent that asks. None for the chat's own agent.
    sent_by: Option<String>,
}

/// What a permission card was settled by.
///
/// A stopped turn is not a refusal. ACP is explicit that a client sending
/// `session/cancel` "MUST respond to all pending `session/request_permission`
/// requests with this `Cancelled` outcome"
/// (agent-client-protocol-schema, `v1/client.rs`, `RequestPermissionOutcome`).
/// This used to answer them with the agent's own rejection option instead, so
/// pressing Stop while a card was up was recorded by the agent as the user
/// refusing that tool — and an agent that remembers refusals carried a "no"
/// the user never said into every turn after it (bw-t26l.20).
enum PermissionAnswer {
    /// The user pressed one of the options the agent offered, with the
    /// changes they asked for when it was a plan sent back.
    Chose(String, Option<String>),
    /// The turn was stopped before they pressed anything.
    Cancelled,
}

#[derive(Default)]
struct ElicitationBroker {
    pending: Mutex<HashMap<String, PendingElicitation>>,
}

/// An answer on its way to the agent, and the sender that says it is in the
/// transcript. It is dropped unsent when the agent did not get the answer.
type Answered = (Value, oneshot::Sender<()>);

struct PendingElicitation {
    answer: oneshot::Sender<Answered>,
    /// When the agent asked, in milliseconds.
    asked_at: i64,
    schema: Option<Value>,
    form: Form,
}

impl PendingElicitation {
    /// The agent waits no longer. A question stays open for the user, who can
    /// still answer it (`WorkbenchRegistry::answer_question`); a sign-in link
    /// closes, since only the agent that sent it can use it.
    fn end(self) {
        let ended = if self.schema.is_some() {
            json!({"action":"decline","staysOpen":true})
        } else {
            json!({"action":"decline"})
        };
        let _ = self.answer.send((ended, oneshot::channel().0));
    }
}

impl PermissionBroker {
    fn of(always_allow: Support<AlwaysAllow>, account: Option<PathBuf>) -> Self {
        let rules = match always_allow {
            Support::Yes(AlwaysAllow::Kept(of)) => Some(RulesHere { of: *of, account, made: Default::default() }),
            _ => None,
        };
        Self { rules, ..Self::default() }
    }

    /// Record whether the user has auto-approve on for this chat. It is
    /// independent of the permission mode, so it holds in plan mode too.
    fn set_auto_approve(&self, on: bool) {
        self.answers_itself
            .store(on, std::sync::atomic::Ordering::Relaxed);
    }

    fn answers_itself(&self) -> bool {
        self.answers_itself
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    async fn is_pending(&self, id: &str) -> bool {
        self.pending.lock().await.contains_key(id)
    }

    async fn answer(&self, id: &str, option: &str) -> Result<(), String> {
        self.settle(id, PermissionAnswer::Chose(option.to_string(), None)).await
    }

    async fn settle(&self, id: &str, answer: PermissionAnswer) -> Result<(), String> {
        self.pending
            .lock()
            .await
            .remove(id)
            .ok_or_else(|| format!("permission request {id} is no longer pending"))?
            .answer
            .send(answer)
            .map_err(|_| format!("permission request {id} closed"))
    }

    /// The feedback rides with the answer so the card that closes says what
    /// was sent back, not only that changes were asked for.
    async fn answer_plan(
        &self,
        id: &str,
        action: &str,
        feedback: Option<String>,
    ) -> Result<(), String> {
        let options = self
            .plan_options
            .lock()
            .await
            .remove(id)
            .ok_or_else(|| format!("plan {id} is no longer pending"))?;
        let option = if action == "approve" {
            options.0
        } else {
            options.1
        };
        self.settle(id, PermissionAnswer::Chose(option, feedback)).await
    }

    /// The agent waits no longer for the answer to `id`.
    async fn forget(&self, id: &str) {
        self.plan_options.lock().await.remove(id);
        self.pending.lock().await.remove(id);
    }

    async fn cancel_all(&self) {
        self.plan_options.lock().await.clear();
        let pending = std::mem::take(&mut *self.pending.lock().await);
        for (_, permission) in pending {
            let _ = permission.answer.send(PermissionAnswer::Cancelled);
        }
    }

    /// Answer what the subagents of these rows ask, which are stopped.
    async fn cancel_of(&self, rows: &[String]) {
        let mut pending = self.pending.lock().await;
        let of_them = |asked: &PendingPermission| asked.sent_by.as_ref().is_some_and(|row| rows.contains(row));
        let ids: Vec<String> = pending.iter().filter(|(_, asked)| of_them(asked)).map(|(id, _)| id.clone()).collect();
        for id in ids {
            if let Some(asked) = pending.remove(&id) {
                let _ = asked.answer.send(PermissionAnswer::Cancelled);
            }
        }
    }
}

impl ElicitationBroker {
    /// Whether the agent still waits for the answer to `id`.
    async fn is_pending(&self, id: &str) -> bool {
        self.pending.lock().await.get(id).is_some_and(|question| !question.answer.is_closed())
    }

    /// Give the agent the answer to `id`. The receiver says when the answer is
    /// in the transcript.
    async fn answer(&self, id: &str, value: Value) -> Result<oneshot::Receiver<()>, String> {
        let mut pending = self.pending.lock().await;
        let question = pending
            .get(id)
            .ok_or_else(|| format!("question {id} is no longer pending"))?;
        if value["action"] == "accept" {
            if let Some(schema) = &question.schema {
                let content = value["content"]
                    .as_object()
                    .ok_or_else(|| "question answers are required".to_string())?;
                for field in schema["required"].as_array().into_iter().flatten() {
                    let Some(field) = field.as_str() else {
                        continue;
                    };
                    if !content.contains_key(field) {
                        return Err(format!("no answer was supplied for {field}"));
                    }
                }
            }
        }
        let (stored, in_transcript) = oneshot::channel();
        pending
            .remove(id)
            .expect("pending elicitation was checked")
            .answer
            .send((value, stored))
            .map_err(|_| format!("question {id} closed"))?;
        Ok(in_transcript)
    }

    /// The form a waiting question came with, and what its agent says of it.
    async fn question_form(&self, id: &str) -> Result<(Value, Form), String> {
        let pending = self.pending.lock().await;
        let question = pending
            .get(id)
            .ok_or_else(|| format!("question {id} is no longer pending"))?;
        Ok((question.schema.clone().unwrap_or_default(), question.form.clone()))
    }

    /// End the agent's wait for every answer.
    async fn cancel_all(&self) {
        for (_, question) in std::mem::take(&mut *self.pending.lock().await) {
            question.end();
        }
    }

    async fn cancel(&self, id: &str) {
        if let Some(question) = self.pending.lock().await.remove(id) {
            question.end();
        }
    }

    /// Close every question asked before a message written at `written_at` as
    /// not answered, the way the agent's own terminal does when a message is
    /// sent instead of an answer. A sign-in link carries no form and stays
    /// open: sending a message is no word on whether the user signed in.
    async fn dismiss_questions(&self, written_at: i64) {
        let mut pending = self.pending.lock().await;
        let asked = pending
            .iter()
            .filter(|(_, question)| question.schema.is_some() && question.asked_at <= written_at)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in asked {
            if let Some(question) = pending.remove(&id) {
                let _ = question.answer.send((json!({"action":"decline"}), oneshot::channel().0));
            }
        }
    }
}

/// The answers to `questions` as the transcript keeps them: a secret goes to
/// the agent alone.
fn without_secrets(questions: &[Value], answers: &Value) -> Value {
    let secret = |answer: &Value| questions.iter().any(|question| question["secret"] == true && question["id"] == answer["questionId"]);
    let Some(answers) = answers.as_array() else { return answers.clone() };
    let given = |answer: &Value| {
        answer["customText"].as_str().is_some_and(|text| !text.trim().is_empty())
            || answer["optionIds"].as_array().is_some_and(|chosen| !chosen.is_empty())
    };
    answers
        .iter()
        .map(|answer| match (secret(answer), given(answer)) {
            (false, _) => answer.clone(),
            (true, true) => json!({"questionId":answer["questionId"], "optionIds":[], "customText":"••••••••"}),
            (true, false) => json!({"questionId":answer["questionId"], "optionIds":[]}),
        })
        .collect()
}

/// What is left of a provider request once it is on screen: waiting for the
/// owner's answer and saying what it was.
///
/// Handed back rather than awaited, because a request handler runs inside the
/// connection's reading loop. Awaiting the user's answer there blocked that loop
/// until they answered, so a message sent instead of an answer waited on a reply the loop
/// could never read, and Stop queued behind that message (bw-1duw.1).
type Answering<T> = std::pin::Pin<
    Box<dyn Future<Output = Result<T, agent_client_protocol::Error>> + Send>,
>;

/// How a request fails when the agent lacks the method it needs.
const NOT_ADVERTISED: &str = "agent does not advertise";

fn acp_error(error: impl ToString) -> agent_client_protocol::Error {
    agent_client_protocol::Error::internal_error().data(error.to_string())
}

async fn append(database: &ChatDb, events: Vec<Event>) -> Result<(), agent_client_protocol::Error> {
    if events.is_empty() {
        return Ok(());
    }
    database
        .append_many(events)
        .await
        .map(|_| ())
        .map_err(acp_error)
}

/**
 * Tell the chat which model and effort its subagents run on, read from each
 * subagent's own record (bw-q2ldn).
 *
 * A reply is written to the record a moment after it is streamed, so a
 * subagent that has just answered may not be written down yet. It is asked
 * again a few times over the next half minute; a subagent still running is asked
 * again with its next report anyway.
 */
async fn tell_subagent_settings(
    settings: Arc<std::sync::Mutex<SubagentSettings>>,
    database: ChatDb,
    session: String,
    provider: String,
    config: std::path::PathBuf,
    remote: String,
    subagents: Vec<String>,
) {
    for wait in [0, 1, 3, 10, 20] {
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
        let (found, waiting) = {
            let mut settings = settings.lock().unwrap();
            let found = settings.poll(|| crate::workbench::records::find_lately(&provider, &config, &remote), &subagents);
            (found, settings.waiting(&subagents))
        };
        let found: Vec<Event> = found
            .into_iter()
            .filter_map(|mut value| {
                value["sessionId"] = json!(session);
                value["seq"] = json!(0);
                value["at"] = json!(now());
                serde_json::from_value(value).ok()
            })
            .collect();
        let _ = append(&database, found).await;
        if !waiting {
            return;
        }
    }
}

/// Tell the chat how far its workflows are, until they are over, where the
/// agent tells it only in its records.
async fn follow_workflows(
    normalizer: Arc<Mutex<AcpNormalizer>>,
    controls: mpsc::UnboundedSender<Control>,
    database: ChatDb,
    session: String,
    provider: &'static str,
) {
    while !controls.is_closed() {
        tokio::time::sleep(WORKFLOW_LOOK_EVERY).await;
        // Locked until it is written, so that no later event comes before it.
        let mut chat = normalizer.lock().await;
        let Some(events) = chat.follow(&session, provider) else { return };
        let _ = append(&database, withhold_standing(events).0).await;
    }
}

/// A live turn's standing, taken out of what the normalizer produced.
///
/// The standing is published by the one status decision (`status.rs`) and by
/// nothing else. A signal still counts: the normalizer keeps what it said as a
/// runtime fact, and the caller asks the decision straight after, so the
/// status follows the signal at once and can never be written over by a
/// second opinion (bw-1fw6). Says whether anything was taken out.
fn withhold_standing(events: Vec<Event>) -> (Vec<Event>, bool) {
    let before = events.len();
    let kept: Vec<Event> = events
        .into_iter()
        .filter(|event| event.kind != crate::workbench::protocol::EventKind::SessionState)
        .collect();
    let withheld = kept.len() != before;
    (kept, withheld)
}

fn event(value: Value) -> Result<Event, agent_client_protocol::Error> {
    serde_json::from_value(value).map_err(acp_error)
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// The MCP servers of Atelier's own: the shared skills, and with `chrome` the
/// server for this chat's own private Chrome when the computer can run it.
fn session_servers(
    library: &super::super::library::Snapshot,
    cwd: &Path,
    chrome: bool,
) -> Result<Vec<agent_client_protocol::schema::v1::McpServer>, String> {
    let mut servers = library.mcp_servers()?;
    if let Some(chrome) = chrome.then(|| super::super::chrome::session_server(cwd)).flatten() {
        servers.push(serde_json::from_value(chrome).map_err(|e| e.to_string())?);
    }
    Ok(servers)
}

/// Open the way to the connectors of a chat whose agent starts, and say what
/// else it is started with, and what it is told about them.
async fn connectors_of(session: &Session) -> Result<(connectors::chat::Plan, connectors::gateway::Opened, String), String> {
    let place = connectors::chat::Place::of(session);
    tokio::task::spawn_blocking(move || {
        let plan = connectors::chat::start(&place);
        let told = connectors::agent::guidance(&place);
        connectors::gateway::start(place, plan.clone()).map(|opened| (plan, opened, told))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Add the connectors to what the agent is opened with, and leave out the
/// servers of its own that they take the place of.
fn with_connectors(
    cli: &dyn CliAdapter,
    served: &[ServedServer],
    leave_out: Option<&Value>,
    servers: &mut Vec<agent_client_protocol::schema::v1::McpServer>,
    meta: Meta,
) -> Result<Meta, String> {
    let mut meta = Value::Object(meta);
    match cli.connectors() {
        Served::Request => {
            for server in served {
                let authorization = json!({"name": "Authorization", "value": format!("Bearer {}", server.token)});
                let entry = json!({"type": "http", "name": server.name, "url": server.url, "headers": [authorization]});
                servers.push(serde_json::from_value(entry).map_err(|error| error.to_string())?);
            }
        }
        Served::Meta(of) if !served.is_empty() => merge(&mut meta, &of(served)),
        Served::Meta(_) => {}
    }
    if let Some(leave_out) = leave_out {
        merge(&mut meta, leave_out);
    }
    Ok(meta.as_object().cloned().unwrap_or_default())
}

/// What `session_policy::with_open_tasks` adds for this chat: its open tasks
/// and pending proposals, or nothing (`tasks::open_section`).
async fn open_tasks_section(database: &ChatDb, session_id: &str) -> String {
    let session_id = session_id.to_string();
    database
        .read_tasks(move |store| crate::workbench::tasks::open_section(store.connection(), &session_id))
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "a chat's open tasks could not be loaded for its guidance");
            String::new()
        })
}

fn session_meta(cli: &dyn CliAdapter, policy: &str, account: &Path) -> Meta {
    match cli.guidance() {
        Guidance::SessionMeta(meta) => meta(policy, account).as_object().cloned().unwrap_or_default(),
        _ => Meta::new(),
    }
}

/// The message an ACP failure is recorded under, and the condition it names.
///
/// `Display` for the crate's error prints the message and drops the code, so
/// anything that stringifies first can no longer tell -32000 from a crash. Read
/// the error here, while it is still whole, and read it the way a failed turn
/// is read: a login that expired while the chat was closed is refused while the
/// chat is set up again, as `Internal error` with the reason in `data`, and it
/// must reach the user as the same sign-in a failed turn would raise.
fn transport_failure(provider: &str, error: &agent_client_protocol::Error) -> (String, Option<Failure>) {
    let code = i32::from(error.code);
    let wire = json!({"code":code, "message":error.message, "data":error.data});
    let failure = super::normalize::AcpNormalizer::refusal(provider, &wire);
    // Every refusal that reaches here answered an attempt to take up this
    // chat's own conversation, so the one thing the provider could not find is
    // the conversation. Elsewhere the same code can be about anything a turn
    // named, and the neutral wording says only that.
    let gone = failure.as_ref().is_some_and(|failure| failure.kind == Kind::ConversationGone);
    if gone || code == crate::workbench::provider_messages::RESOURCE_NOT_FOUND {
        return (crate::workbench::provider_messages::NO_SUCH_CONVERSATION.to_string(), None);
    }
    let said = match &failure {
        Some(failure) => failure.text.clone(),
        None => crate::workbench::provider_messages::in_plain_words(code, &error.message, error.data.as_ref()),
    };
    (said, failure)
}

/// A chat that could not go on, written as a failed turn is written: the
/// condition as a notice in the transcript, and the chat wearing that
/// condition's word. Only a failure nothing could name is a bare error.
pub(in crate::workbench) async fn record_failure(
    database: &ChatDb,
    session: &Session,
    message: &str,
    failure: Option<Failure>,
) {
    let signal = failure.map(|failure| failure.signal());
    let (state, label) = signal
        .as_ref()
        .map(crate::workbench::provider_messages::standing)
        .unwrap_or(("errored", "Provider unavailable"));
    let first = match signal {
        // A new chat that asks to sign in keeps its one card when the message
        // sent to it is refused for the same reason.
        Some(signal) if session.external_id.is_none() && says_already(database, &session.id, &signal).await => None,
        Some(signal) => Some(json!({"type":"provider.message", "sessionId":session.id, "seq":0, "at":now(), "signal":signal})),
        None => Some(json!({"type":"error", "sessionId":session.id, "seq":0, "at":now(), "message":message, "fatal":true, "source":"acp"})),
    };
    let events = [
        first,
        Some(json!({"type":"session.state", "sessionId":session.id, "seq":0, "at":now(), "state":state, "label":label})),
    ]
    .into_iter()
    .flatten()
    .filter_map(|value| serde_json::from_value(value).ok())
    .collect();
    let _ = database.append_many(events).await;
}

/// Whether this condition, in these words, stands in the chat now.
async fn says_already(database: &ChatDb, session_id: &str, signal: &Value) -> bool {
    let standing = database.current_notices(session_id.to_string()).await.unwrap_or_default();
    standing.iter().any(|notice| notice["id"] == signal["id"] && notice["detail"] == signal["detail"])
}

async fn permission(
    request: RequestPermissionRequest,
    database: ChatDb,
    provider: &str,
    local_session_id: String,
    broker: Arc<PermissionBroker>,
    normalizer: Arc<Mutex<AcpNormalizer>>,
    withdrawn: impl Future<Output = ()> + Send + 'static,
) -> Result<Answering<RequestPermissionResponse>, agent_client_protocol::Error> {
    let raw = serde_json::to_value(&request).map_err(acp_error)?;
    // A question a subagent raised is stamped with the call that sent it, in
    // the same place the subagent's work is. Without it every question read as
    // the chat's own, so a subagent's question was drawn with no word about who
    // was waiting on the answer, and the subagent's own pane — which finds its
    // rows by that call — never showed the question at all (measured
    // 2026-09-03).
    let Asking { sent_by, call, plan } = normalizer.lock().await.asking(provider, &raw);
    let ask_id = raw["toolCall"]["toolCallId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let mut options = raw["options"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|option| {
            json!({
                "id": option["optionId"],
                "label": option["name"],
                "kind": option["kind"]
            })
        })
        .collect::<Vec<_>>();
    let tool_title = call.as_ref().and_then(|call| call.title.as_deref()).or(raw["toolCall"]["title"].as_str()).unwrap_or("Provider tool");
    let tool_input = call
        .as_ref()
        .map_or(&raw["toolCall"]["rawInput"], |call| &call.input)
        .as_object()
        .cloned()
        .unwrap_or_default();
    // The option that lets this one call through, and the rule that lets it
    // through from now on.
    let allowed = super::super::answering::allow_option(&options);
    let rule = broker.rules.as_ref().filter(|_| plan.is_none() && allowed.is_some()).and_then(|rules| rules.of.rule(&raw["toolCall"]));
    if let Some(rule) = rule.as_ref().filter(|_| options.iter().all(|option| option["kind"] != "allow_always")) {
        let after = options.iter().position(|option| option["id"] == json!(allowed)).map_or(0, |at| at + 1);
        options.insert(after, json!({"id":ALWAYS, "label":format!("Always allow {}", rule.says), "description":rule.covers, "kind":"allow_always"}));
    }
    // An agent that keeps such a rule itself does not mention the call again.
    let made = rule.as_ref().is_some_and(|rule| broker.rules.as_ref().is_some_and(|rules| rules.allows(rule)));
    if let Some(allowed) = allowed.clone().filter(|_| made) {
        return Ok(Box::pin(std::future::ready(Ok(RequestPermissionResponse::new(
            RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(allowed)),
        )))));
    }
    let question = |ask_id: &str| {
        let mut asked = json!({
            "type":"ask.permission", "sessionId":local_session_id, "seq":0, "at":now(),
            "askId":ask_id, "toolName":tool_title,
            "title":tool_title, "input":tool_input,
            "parentToolCallId":sent_by,
            "options":options, "acp":raw
        });
        if let Some(reason) = raw["toolCall"].pointer("/_meta/atelier/reason").and_then(Value::as_str) {
            asked["reason"] = json!(reason);
        }
        if let Some(call) = &call {
            call.mark(&mut asked);
        }
        event(asked)
    };
    // With auto-approve on, the card is not put to the user: it is drawn
    // already answered, and the agent is told to go ahead before it has
    // stopped. A plan is not a tool call and is never answered this way — it
    // is the one question in the transcript that asks which direction the work
    // should take, and auto-approve is about not being asked to confirm work
    // that has already been decided (bw-0z25.1).
    let answered_by_app = allowed.clone().filter(|_| plan.is_none() && broker.answers_itself());
    if let Some(chosen) = answered_by_app {
        database
            .append_many(vec![
                question(&ask_id)?,
                event(json!({
                    "type":"ask.resolved", "sessionId":local_session_id, "seq":0, "at":now(),
                    "askId":ask_id, "chosen":chosen,
                    "by":super::super::answering::ANSWERED_BY_APP
                }))?,
            ])
            .await
            .map_err(acp_error)?;
        return Ok(Box::pin(async move {
            Ok(RequestPermissionResponse::new(
                RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(chosen)),
            ))
        }));
    }
    let (answer, receive) = oneshot::channel();
    broker
        .pending
        .lock()
        .await
        .insert(ask_id.clone(), PendingPermission { answer, sent_by: sent_by.clone() });
    let asked = if let Some(markdown) = &plan {
        let allowed = raw["options"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|option| {
                option["kind"]
                    .as_str()
                    .is_some_and(|kind| kind.starts_with("allow"))
            })
            .and_then(|option| option["optionId"].as_str())
            .unwrap_or("allow_once")
            .to_string();
        let denied = raw["options"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|option| option["kind"] == "reject_once" || option["kind"] == "deny")
            .and_then(|option| option["optionId"].as_str())
            .unwrap_or("reject_once")
            .to_string();
        broker
            .plan_options
            .lock()
            .await
            .insert(ask_id.clone(), (allowed, denied));
        event(json!({
            "type":"plan.proposed", "sessionId":local_session_id, "seq":0, "at":now(),
            "proposalId":ask_id, "markdown":markdown.trim(), "actions":super::plans::actions(), "acp":raw
        }))?
    } else {
        question(&ask_id)?
    };
    // Waiting for the answer is the status decision's to say: it counts the
    // open question, and the question being asked is what sets it deciding.
    if let Err(error) = database.append_many(vec![asked]).await {
        broker.pending.lock().await.remove(&ask_id);
        return Err(acp_error(error));
    }
    let is_plan = plan.is_some();
    Ok(Box::pin(async move {
        let answer = tokio::select! {
            biased;
            answer = receive => answer.map_err(acp_error)?,
            // The agent ended the call itself, as when it stops a subagent.
            () = withdrawn => {
                broker.forget(&ask_id).await;
                PermissionAnswer::Cancelled
            }
        };
        let (selected, feedback) = match answer {
            PermissionAnswer::Chose(option, feedback) => (option, feedback),
            // Stopped before they answered. The card is closed saying so rather than
            // left open forever, and the agent is told the turn was cancelled
            // rather than handed a refusal the user never made. No "Working"
            // state follows it: the turn is over, and the stop path has already
            // said where the chat came to rest.
            PermissionAnswer::Cancelled => {
                let resolved = if is_plan {
                    json!({"type":"plan.resolved", "sessionId":local_session_id, "seq":0, "at":now(),
                        "proposalId":ask_id, "status":"dismissed",
                        "actionId":crate::workbench::lifecycle::NOBODY_ANSWERED, "feedback":null})
                } else {
                    json!({"type":"ask.resolved", "sessionId":local_session_id, "seq":0, "at":now(),
                        "askId":ask_id, "chosen":crate::workbench::lifecycle::NOBODY_ANSWERED})
                };
                database
                    .append_many(vec![event(resolved)?])
                    .await
                    .map_err(acp_error)?;
                return Ok(RequestPermissionResponse::new(
                    RequestPermissionOutcome::Cancelled,
                ));
            }
        };
        // Whether the plan was approved is settled by the kind of the option
        // that was pressed. Its id is the agent's own word and says nothing.
        let resolved = if is_plan {
            let approved = raw["options"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|option| option["optionId"] == selected.as_str())
                .and_then(|option| option["kind"].as_str())
                .is_some_and(|kind| kind.starts_with("allow"));
            json!({"type":"plan.resolved", "sessionId":local_session_id, "seq":0, "at":now(),
                "proposalId":ask_id, "status":if approved{"approved"}else{"changes_requested"},
                "actionId":if approved{"approve"}else{"request_changes"},
                "feedback":if approved{None}else{feedback}})
        } else {
            json!({"type":"ask.resolved", "sessionId":local_session_id, "seq":0, "at":now(),
                "askId":ask_id, "chosen":selected})
        };
        let mut said = vec![event(resolved)?];
        let selected = match (&broker.rules, rule, allowed) {
            (Some(rules), Some(rule), Some(allowed)) if selected == ALWAYS => {
                if let Err(why) = rules.make(rule).await {
                    said.push(event(json!({
                        "type":"notice", "sessionId":local_session_id, "seq":0, "at":now(),
                        "text":format!("This is allowed for the rest of this chat only. It could not be saved for later chats: {why}"),
                        "family":"background", "audience":"you"
                    }))?);
                }
                allowed
            }
            _ => selected,
        };
        database.append_many(said).await.map_err(acp_error)?;
        Ok::<_, agent_client_protocol::Error>(RequestPermissionResponse::new(
            RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(selected)),
        ))
    }))
}

fn elicitation_fields(schema: &Value, form: &Form, message: Option<&str>) -> Vec<Value> {
    let visible = crate::provider_cli::reader::fields(schema)
        .filter(|(id, _)| form.own_words.values().all(|field| field != *id))
        .collect::<Vec<_>>();
    let one_question = visible.len() == 1;
    visible
        .into_iter()
        .map(|(id, property)| {
            // A question with several answers may list its choices under `items`.
            let multiple = property["type"] == "array";
            let lists_choices = |of: &Value| ["oneOf", "anyOf", "enum"].iter().any(|key| of[*key].is_array());
            let choices = if multiple && lists_choices(&property["items"]) { &property["items"] } else { property };
            let variants = choices["oneOf"].as_array().or_else(|| choices["anyOf"].as_array());
            let options = variants
                .into_iter()
                .flatten()
                .filter_map(|option| {
                    let value = option.get("const")?;
                    let id = value.as_str().map(str::to_string)
                        .unwrap_or_else(|| serde_json::to_string(value).unwrap_or_default());
                    Some(json!({
                        "id":id,
                        "label":option["title"].as_str().unwrap_or(&id),
                        "description":option["description"],
                        "preview":form.preview.and_then(|preview| option.pointer(preview))
                    }))
                })
                .chain(choices["enum"].as_array().into_iter().flatten().map(|value| {
                    let id = value.as_str().map(str::to_string)
                        .unwrap_or_else(|| serde_json::to_string(value).unwrap_or_default());
                    json!({"id":id,"label":id})
                }))
                .collect::<Vec<_>>();
            let options = if options.is_empty() && property["type"] == "boolean" {
                vec![json!({"id":"true","label":"Yes"}), json!({"id":"false","label":"No"})]
            } else {
                options
            };
            let prompt = property["title"]
                .as_str()
                .filter(|_| form.asks_in_titles)
                .or(message.filter(|_| one_question))
                .or_else(|| property["description"].as_str())
                .unwrap_or(id);
            json!({
                "id":id,
                "header":property["title"].as_str().unwrap_or(id),
                "prompt":prompt,
                "selection":if multiple {"multiple"} else if options.is_empty() {"text"} else {"single"},
                "options":options,
                "allowCustom":options.is_empty() || form.own_words.contains_key(id),
                "secret":property["format"] == "password" || form.secrets.contains(id)
            })
        })
        .collect()
}

fn typed_elicitation_value(property: &Value, value: &Value) -> Value {
    let choices = property["oneOf"]
        .as_array()
        .or_else(|| property["anyOf"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|choice| choice.get("const"))
        .chain(property["enum"].as_array().into_iter().flatten())
        .collect::<Vec<_>>();
    if let Some(selected) = value.as_str().and_then(|selected| {
        choices.iter().copied().find(|choice| {
            choice
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| serde_json::to_string(choice).unwrap_or_default())
                == selected
        })
    }) {
        return selected.clone();
    }
    match property["type"].as_str() {
        Some("boolean") => value
            .as_str()
            .and_then(|value| value.parse::<bool>().ok())
            .map(Value::Bool)
            .unwrap_or_else(|| value.clone()),
        Some("integer") => value
            .as_str()
            .and_then(|value| value.parse::<i64>().ok())
            .map(Value::from)
            .unwrap_or_else(|| value.clone()),
        Some("number") => value
            .as_str()
            .and_then(|value| value.parse::<f64>().ok())
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .unwrap_or_else(|| value.clone()),
        Some("array") => {
            let item = &property["items"];
            Value::Array(
                value
                    .as_array()
                    .cloned()
                    .unwrap_or_else(|| vec![value.clone()])
                    .iter()
                    .map(|value| typed_elicitation_value(item, value))
                    .collect(),
            )
        }
        _ => value.clone(),
    }
}

fn typed_elicitation_content(schema: &Value, content: &Value) -> Value {
    let mut content = content.as_object().cloned().unwrap_or_default();
    for (id, value) in &mut content {
        if let Some(property) = schema["properties"].get(id) {
            *value = typed_elicitation_value(property, value);
        }
    }
    Value::Object(content)
}

/// Whether a notification was the agent reporting that a URL elicitation is
/// over, and if so, closing it.
///
/// A URL elicitation finishes somewhere else entirely — the sign-in page in the
/// owner's browser — so the agent, watching for the callback, is the one who
/// knows it is done, and says so with `elicitation/complete`. Every notification
/// but `session/update` used to be dropped, which left the "Open sign-in link"
/// card standing after the sign-in had already succeeded and made the only way
/// past it a Continue click that told the agent nothing it did not already know
/// (bw-t26l.20).
///
/// Accepting is what that click would have done, so the card resolves and the
/// prompt goes on. A completion for an elicitation that is no longer pending is
/// not an error: the user may have clicked Continue first, and the agent is
/// entitled to say so anyway.
async fn elicitation_completed(broker: &ElicitationBroker, method: &str, params: &Value) -> bool {
    if method != "elicitation/complete" {
        return false;
    }
    if let Some(id) = params["elicitationId"].as_str() {
        let _ = broker.answer(id, json!({"action":"accept"})).await;
    }
    true
}

async fn elicitation(
    request: CreateElicitationRequest,
    database: ChatDb,
    provider: &str,
    local_session_id: String,
    broker: Arc<ElicitationBroker>,
    withdrawn: impl Future<Output = ()> + Send + 'static,
) -> Result<Answering<CreateElicitationResponse>, agent_client_protocol::Error> {
    let raw = serde_json::to_value(&request).map_err(acp_error)?;
    let request_id = raw["elicitationId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let (answer, mut receive) = oneshot::channel();
    let form = crate::provider_cli::reader_of(provider).form(&raw["requestedSchema"]);
    let questions = elicitation_fields(&raw["requestedSchema"], &form, Some(request.message.as_str()));
    broker.pending.lock().await.insert(
        request_id.clone(),
        PendingElicitation {
            answer,
            asked_at: chrono::Utc::now().timestamp_millis(),
            schema: (raw["mode"] == "form").then(|| raw["requestedSchema"].clone()),
            form,
        },
    );
    // A secret is never sent as a message, so nothing can answer a question
    // for one once the agent stops waiting.
    let secret = questions.iter().any(|question| question["secret"] == true);
    let asked = match request.mode {
        ElicitationMode::Form(_) => event(json!({
            "type":"question.requested", "sessionId":local_session_id, "seq":0, "at":now(),
            "requestId":request_id, "blocking":true,
            "questions":questions, "acp":raw
        }))?,
        ElicitationMode::Url(_) => event(json!({
            "type":"ask.permission", "sessionId":local_session_id, "seq":0, "at":now(),
            "askId":request_id, "toolName":"Open sign-in link", "title":request.message,
            "input":{"url":raw["url"]}, "href":raw["url"], "options":[
                {"id":"accept","label":"Continue","kind":"allow_once"},
                {"id":"decline","label":"Cancel","kind":"deny"}
            ], "acp":raw
        }))?,
        _ => {
            let declined = serde_json::from_value::<CreateElicitationResponse>(json!({"action":"decline"}))
                .map_err(acp_error);
            return Ok(Box::pin(std::future::ready(declined)));
        }
    };
    database.append(asked).await.map_err(acp_error)?;
    Ok(Box::pin(async move {
        let answer = tokio::select! {
            biased;
            answer = &mut receive => answer,
            () = withdrawn => {
                broker.cancel(&request_id).await;
                receive.await
            }
        };
        let (response, stored) = answer.map_err(acp_error)?;
        let accepted = response["action"] == "accept";
        let resolved_type = if raw["mode"] == "form" {
            "question.resolved"
        } else {
            "ask.resolved"
        };
        if secret || response["staysOpen"] != true {
            let resolution = vec![event(json!({
                "type":resolved_type, "sessionId":local_session_id, "seq":0, "at":now(),
                "requestId":request_id, "askId":request_id,
                "answers":without_secrets(&questions, &response["answers"]), "chosen":response["action"]
            }))?];
            database.append_many(resolution).await.map_err(acp_error)?;
        }
        let _ = stored.send(());
        let wire = if accepted {
            json!({"action":"accept","content":typed_elicitation_content(&raw["requestedSchema"], &response["content"])})
        } else {
            json!({"action":"decline"})
        };
        serde_json::from_value::<CreateElicitationResponse>(wire).map_err(acp_error)
    }))
}

/// The base64 payload and the media type of one attached image.
///
/// The app carries an image as `{mime, dataUrl}`: that is the shape the writing
/// box sends, the shape the transcript is drawn from, and the shape every other
/// reader of an image in this tree expects. ACP wants the two halves apart, so
/// the data URL has to be taken apart here — and reading `data`, `base64` and
/// `mimeType` keys that nothing in the app has ever set meant the payload came
/// back empty every time, the block was dropped by the emptiness guard, and the
/// prompt went out as text alone. The image sat in the user's own bubble
/// looking delivered while the agent answered "there was no image attached to
/// your message" and went looking for one on disk instead (bw-t26l.20).
///
/// The older key names are still read first, so a caller that already holds the
/// two halves apart does not have to build a data URL to hand them over.
/// The bytes of a file the store is keeping, base64'd as ACP wants them.
///
/// An attachment names its file rather than carrying it (bw-oamr.5), so when
/// the agent is to be handed the bytes themselves they are read back here. The
/// name is checked before anything is opened — it is a digest and one plain
/// word, with no separator in it to leave the store with.
fn kept_bytes(asset: &str) -> Option<String> {
    let bytes = std::fs::read(kept_file(asset)?).ok()?;
    use base64::Engine as _;
    Some(base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// Where the store is keeping one file, when it still has it.
fn kept_file(asset: &str) -> Option<PathBuf> {
    if !crate::routes::fs::valid_presentation_asset(asset) {
        return None;
    }
    // The name having passed the check above, it is one word: joining it on
    // cannot walk anywhere, so being a file is the only thing left to ask.
    let path = crate::identity::presentation_media_dir()?.join(asset);
    path.is_file().then_some(path)
}

/// The base64 of one attachment, wherever it is being kept.
fn attached_bytes(attachment: &Value) -> Option<String> {
    let encoded = attachment["dataUrl"]
        .as_str()
        .and_then(|url| url.strip_prefix("data:"))
        .and_then(|rest| rest.split_once(";base64,"))
        .map(|(_, payload)| payload);
    // A file the store is keeping has no bytes on the payload; they are read
    // back from it, which is the whole point of keeping them there.
    let stored = if encoded.is_none() && attachment["data"].as_str().is_none() {
        attachment["asset"].as_str().and_then(kept_bytes)
    } else {
        None
    };
    attachment["data"]
        .as_str()
        .or_else(|| attachment["base64"].as_str())
        .or(encoded)
        .or(stored.as_deref())
        .filter(|data| !data.is_empty())
        .map(str::to_string)
}

/// What one attachment is, as well as anything knows.
///
/// What the browser reported first, then what the data URL declared, then the
/// ending on the name. A file chosen from Android's Drive, Files or Downloads
/// provider arrives with an empty type (bw-ad3r.6), and a file the store kept
/// arrives with only the name it was kept under, so the name has to be able to
/// answer on its own. `fallback` is what is left when even that says nothing.
fn attachment_mime(attachment: &Value, fallback: &str) -> String {
    let declared = attachment["dataUrl"]
        .as_str()
        .and_then(|url| url.strip_prefix("data:"))
        .and_then(|rest| rest.split_once(";base64,"))
        .map(|(mime, _)| mime);
    if let Some(mime) = attachment["mimeType"]
        .as_str()
        .or_else(|| attachment["mime"].as_str())
        .or(declared)
        .filter(|mime| !mime.is_empty())
    {
        return mime.to_string();
    }
    match attachment["alt"].as_str() {
        Some(name) if !name.is_empty() => mime_guess::from_path(name)
            .first()
            .map_or_else(|| fallback.to_string(), |mime| mime.to_string()),
        _ => fallback.to_string(),
    }
}

/// What one agent said it can be handed in a prompt.
///
/// Read once off the initialize answer and passed around as three plain facts,
/// so nothing downstream has to know which agent it is talking to. This is the
/// whole of the provider question: there are no provider names below this line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Carries {
    /// `promptCapabilities.image`.
    pub images: bool,
    /// `promptCapabilities.audio`.
    pub audio: bool,
    /// `promptCapabilities.embeddedContext`.
    pub embedded: bool,
}

impl Default for Carries {
    /// What is assumed of an agent that has said nothing.
    ///
    /// Images yes, the other two no, and the asymmetry is deliberate. A block
    /// the agent cannot take fails the entire `session/prompt` and takes the
    /// sentence the user typed down with it (bw-t26l.20), so the only safe
    /// default is the one with a fallback behind it. Images have none — a
    /// screenshot is the thing being discussed, and every agent this app
    /// bundles can take one, so an agent that declares nothing is not thereby
    /// refusing. Audio and embedded context both fall back to a resource link,
    /// which every agent MUST support, so there is nothing to gain by guessing.
    fn default() -> Self {
        Self { images: true, audio: false, embedded: false }
    }
}

impl Carries {
    /// The three flags as one word, so a send reads them without a lock.
    pub(crate) fn packed(self) -> u8 {
        u8::from(self.images) | u8::from(self.audio) << 1 | u8::from(self.embedded) << 2
    }

    /// The three flags back out of that word.
    pub(crate) fn unpacked(word: u8) -> Self {
        Self {
            images: word & 1 != 0,
            audio: word & 2 != 0,
            embedded: word & 4 != 0,
        }
    }

    /// What the initialize answer said, over what was assumed.
    pub(crate) fn read(initialized: &Value) -> Self {
        let said = |what: &str| {
            initialized.pointer(&format!("/agentCapabilities/promptCapabilities/{what}"))
        };
        Self {
            images: said("image") != Some(&Value::Bool(false)),
            audio: said("audio") == Some(&Value::Bool(true)),
            embedded: said("embeddedContext") == Some(&Value::Bool(true)),
        }
    }
}

/// The most a file may weigh before it is linked rather than embedded.
///
/// An embedded resource is the whole file, base64'd, inside the prompt. That is
/// worth it for a page of notes — the agent has the contents without a round
/// trip — and ruinous for a video, which would arrive as a hundred megabytes of
/// text in one request and be counted against the turn. Past this the link is
/// better for both ends, and the file is on the same machine either way.
const EMBED_LIMIT: u64 = 256 * 1024;

/// How one attached file travels to the agent.
///
/// One path for every kind of file and every agent, which is the whole point:
/// what is sent follows what the file IS and what the agent SAID, never which
/// provider is on the other end.
///
/// An image goes as an image and a recording as a recording, where the agent
/// takes them, because that is the form a model can actually look at or listen
/// to. Everything else — a PDF, a spreadsheet, an archive, a page of notes —
/// goes as a resource link, which every agent MUST support: a name and a
/// `file://` URI pointing at the copy the store is already keeping, which the
/// agent can open with the tools it already has. A small file goes as an
/// embedded resource instead when the agent advertised embedded context, so it
/// arrives read rather than merely named.
///
/// `Err` is why one file could not go, in words meant for the user to read in
/// their own turn. Silence would have the agent answer about a file it never
/// received, which is the failure this replaced (bw-t26l.20).
fn carried_as(attachment: &Value, carries: Carries) -> Result<ContentBlock, String> {
    let name = attachment["alt"].as_str().unwrap_or("the attached file");
    let mime = attachment_mime(attachment, "application/octet-stream");

    if mime.starts_with("image/") && carries.images {
        if let Some(data) = attached_bytes(attachment) {
            return Ok(ContentBlock::Image(ImageContent::new(data, mime)));
        }
    }
    if mime.starts_with("audio/") && carries.audio {
        if let Some(data) = attached_bytes(attachment) {
            return Ok(ContentBlock::Audio(AudioContent::new(data, mime)));
        }
    }

    // Everything below needs the file itself, which only the store has. Without
    // it there is no URI to point the agent at, and the only thing left is to
    // say so — which is why the reason names the capability when there was one:
    // an image stopped here was stopped by what the agent said, not by us.
    let Some(path) = attachment["asset"].as_str().and_then(kept_file) else {
        return Err(if mime.starts_with("image/") && !carries.images {
            format!("{name} (this agent says it cannot be sent images, and the file was not kept)")
        } else if mime.starts_with("audio/") && !carries.audio {
            format!("{name} (this agent says it cannot be sent audio, and the file was not kept)")
        } else {
            format!("{name} (empty attachment)")
        });
    };
    let uri = format!("file://{}", path.display());
    let size = std::fs::metadata(&path).ok().map(|weighed| weighed.len());

    if carries.embedded && size.is_some_and(|bytes| bytes <= EMBED_LIMIT) {
        // Text goes as text. A page of notes read as a base64 blob is a page of
        // notes the model has to decode before it can read it, and half the
        // agents will not bother.
        let resource = if mime.starts_with("text/") || mime == "application/json" {
            std::fs::read_to_string(&path).ok().map(|words| {
                EmbeddedResourceResource::TextResourceContents(
                    TextResourceContents::new(words, uri.clone()).mime_type(mime.clone()),
                )
            })
        } else {
            // A binary file is linked, never embedded as a blob. ACP allows a
            // blob, but one of the bundled agents keeps only text resources
            // and drops a blob without a word, so it never got the file. A
            // link is the one carrier every agent must take.
            None
        };
        if let Some(resource) = resource {
            return Ok(ContentBlock::Resource(EmbeddedResource::new(resource)));
        }
    }

    Ok(ContentBlock::ResourceLink(
        ResourceLink::new(name, uri)
            .mime_type(mime)
            .size(size.and_then(|bytes| i64::try_from(bytes).ok())),
    ))
}

/// What is sent for a message, with the attachments the agent will take.
///
/// `carries` is what the agent said about its own `promptCapabilities`. Nothing
/// is handed a block it told us it will refuse: the refusal fails the entire
/// `session/prompt`, and what is lost with it is the sentence the user typed
/// (bw-t26l.20). Almost nothing has to be left off any more — a resource link
/// is the universal carrier and every agent MUST take one — so the only file
/// that still goes undelivered is one with no bytes and nothing on disk.
fn prompt_content(command: &Command, carries: Carries) -> Result<Vec<ContentBlock>, String> {
    let text = command
        .fields
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| "text is required".to_string())?;
    let mut content = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    let attachments = command
        .fields
        .get("images")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    // A part says where an image sits between the words; the image itself
    // rides once in `images`, which is also what the record is written from.
    // Pairing them here by id keeps one copy of the base64 in the request
    // instead of two (bw-ad3r.3). A part that still carries the whole image
    // inline is honoured as it always was, so a page that has not reloaded
    // since the change keeps working.
    let named = |part: &Value| -> Option<Value> {
        if part["image"].is_object() {
            return Some(part["image"].clone());
        }
        let wanted = part["id"].as_str()?;
        attachments
            .iter()
            .find(|image| image["id"].as_str() == Some(wanted))
            .cloned()
    };
    let parts = command.fields.get("parts").and_then(Value::as_array);
    if let Some(parts) = parts {
        for part in parts {
            match part["type"].as_str() {
                Some("text") => {
                    if let Some(words) = part["text"].as_str().filter(|words| !words.trim().is_empty()) {
                        content.push(ContentBlock::Text(TextContent::new(words)));
                    }
                }
                Some("image") => {
                    if let Some(attachment) = named(part) {
                        match carried_as(&attachment, carries) {
                            Ok(block) => content.push(block),
                            Err(why) => refused.push(why),
                        }
                    }
                }
                _ => {}
            }
        }
    } else {
        if !text.trim().is_empty() {
            content.push(ContentBlock::Text(TextContent::new(text)));
        }
        for image in command
            .fields
            .get("images")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            match carried_as(image, carries) {
                Ok(block) => content.push(block),
                Err(why) => refused.push(why),
            }
        }
    }
    if !refused.is_empty() {
        content.push(ContentBlock::Text(TextContent::new(format!(
            "[Left off: {}.]",
            refused.join("; ")
        ))));
    }
    // An agent may refuse an empty prompt in words the user cannot place; say
    // so here instead.
    if content.is_empty() {
        return Err("the message is empty".to_string());
    }
    Ok(content)
}

/// An agent takes a written answer in place of the choices. Where a question
/// takes several answers the user may give both, so the choices are written
/// before the text.
fn with_choices_written(schema: &Value, answers: &[Value]) -> Vec<Value> {
    let mut answers = answers.to_vec();
    for answer in &mut answers {
        let several = answer["questionId"].as_str().is_some_and(|id| schema["properties"][id]["type"] == "array");
        let Some(custom) = answer["customText"].as_str().map(str::trim).filter(|text| several && !text.is_empty()) else {
            continue;
        };
        let given = answer["optionIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .chain([custom])
            .collect::<Vec<_>>()
            .join(", ");
        answer["customText"] = json!(given);
    }
    answers
}

fn question_answer_content(
    answers: &[Value],
    form: &Form,
) -> serde_json::Map<String, Value> {
    let mut content = serde_json::Map::new();
    for answer in answers {
        let key = answer["questionId"].as_str().unwrap_or_default();
        let selected = answer["optionIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect::<Vec<_>>();
        let custom = answer["customText"]
            .as_str()
            .filter(|text| !text.trim().is_empty())
            .map(str::trim);
        if let Some(custom) = custom {
            content.insert(
                form.own_words
                    .get(key)
                    .cloned()
                    .unwrap_or_else(|| key.to_string()),
                json!(custom),
            );
        } else {
            content.insert(
                key.to_string(),
                if selected.len() == 1 {
                    json!(selected[0])
                } else {
                    json!(selected)
                },
            );
        }
        if form.notes {
            if let Some(note) = answer["note"]
                .as_str()
                .map(str::trim)
                .filter(|note| !note.is_empty())
            {
                content.insert(format!("__atelier_note_{key}"), json!(note));
            }
        }
    }
    content
}

pub(crate) fn slash_name(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    let command = trimmed.strip_prefix('/')?;
    let name = command.split_whitespace().next()?;
    (!name.is_empty() && !name.contains('/')).then_some(name)
}

fn command_is_offered(name: &str, commands: &[Value]) -> Result<(), String> {
    if commands.iter().any(|command| command["name"] == name) {
        return Ok(());
    }
    Err(format!(
        "/{name} is not available in this {}.",
        if commands.is_empty() {
            "provider"
        } else {
            "session"
        }
    ))
}

async fn validate_offered_command(
    database: &ChatDb,
    session_id: &str,
    text: &str,
) -> Result<(), String> {
    let Some(name) = slash_name(text) else {
        return Ok(());
    };
    // Some ACP adapters publish their command catalog immediately after the
    // session handshake. Give only that empty-catalog startup state a bounded
    // chance to settle; ordinary prompts and populated menus never wait.
    for attempt in 0..=25 {
        let menu = database.steering_menu(session_id.to_string()).await?;
        let commands = menu["commands"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if !commands.is_empty() || attempt == 25 {
            return command_is_offered(name, commands);
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    unreachable!("the bounded command-catalog wait always returns")
}

fn select_values(options: &Value, ids: &[&str]) -> Vec<Value> {
    options
        .as_array()
        .into_iter()
        .flatten()
        .filter(|option| {
            let id = option["id"].as_str().unwrap_or_default();
            let category = option["category"].as_str().unwrap_or_default();
            ids.contains(&id) || ids.contains(&category)
        })
        .flat_map(|option| option["options"].as_array().into_iter().flatten())
        .map(|choice| {
            json!({
                "value": choice["value"],
                "id": choice["value"],
                "displayName": choice["name"],
                "label": choice["name"],
                "description": choice["description"]
            })
        })
        .collect()
}

/// The effort choices. One the provider would not keep as an account's default
/// says why.
fn effort_values(provider: &str, options: &Value) -> Vec<Value> {
    let mut rows = select_values(options, &["effort", "reasoning_effort", "thought_level", "thinking_effort"]);
    let defaults = provider_cli::find(&ProviderId::stored(provider)).ok().and_then(|cli| cli.defaults().yes());
    for row in &mut rows {
        let why = defaults.zip(row["value"].as_str()).and_then(|(defaults, value)| defaults.refuses("effort", value));
        if let Some(why) = why {
            row["cannotBeDefault"] = why.into();
        }
    }
    rows
}

/// The model choices, each with the exact model it runs. An adapter names that
/// in `_meta` where the row is an alias; a row without it is its own model.
fn model_values(options: &Value) -> Vec<Value> {
    let mut rows = select_values(options, &["model"]);
    let choices = options
        .as_array()
        .into_iter()
        .flatten()
        .filter(|option| option["id"] == "model" || option["category"] == "model")
        .flat_map(|option| option["options"].as_array().into_iter().flatten());
    for (row, choice) in rows.iter_mut().zip(choices) {
        let resolved = &choice["_meta"]["resolvedModel"];
        row["resolvedModel"] = if resolved.is_string() { resolved.clone() } else { choice["value"].clone() };
    }
    rows
}

fn current_option(options: &Value, ids: &[&str]) -> Value {
    options
        .as_array()
        .into_iter()
        .flatten()
        .find(|option| {
            let id = option["id"].as_str().unwrap_or_default();
            let category = option["category"].as_str().unwrap_or_default();
            ids.contains(&id) || ids.contains(&category)
        })
        .map(|option| option["currentValue"].clone())
        .unwrap_or(Value::Null)
}

/// Whether a select option would take this value: one of its choices, grouped
/// or not, or the value it already holds.
fn offers_config_value(options: &Value, id: &str, value: &str) -> bool {
    let Some(option) = options.as_array().into_iter().flatten().find(|option| option["id"] == id) else {
        return false;
    };
    option["currentValue"] == value
        || option["options"].as_array().into_iter().flatten().any(|choice| {
            choice["value"] == value
                || choice["options"].as_array().into_iter().flatten().any(|inner| inner["value"] == value)
        })
}

/// The choices of a select option, grouped or not, as (value, name).
fn config_choices(options: &Value, id: &str) -> Vec<(String, String)> {
    let option = options.as_array().into_iter().flatten().find(|option| option["id"] == id);
    let mut choices = Vec::new();
    for choice in option.and_then(|option| option["options"].as_array()).into_iter().flatten() {
        let inner = choice["options"].as_array();
        for choice in inner.map(|inner| inner.iter().collect()).unwrap_or_else(|| vec![choice]) {
            if let Some(value) = choice["value"].as_str() {
                let name = choice["name"].as_str().filter(|name| !name.is_empty()).unwrap_or(value);
                choices.push((value.to_string(), name.to_string()));
            }
        }
    }
    choices
}

/// Whether a select option lists this value among its choices. Unlike
/// `offers_config_value`, the value it already holds does not count.
fn lists_config_choice(options: &Value, id: &str, value: &str) -> bool {
    config_choices(options, id).iter().any(|(choice, _)| choice == value)
}

fn config_choice_name(options: &Value, id: &str, value: &str) -> String {
    config_choices(options, id)
        .into_iter()
        .find(|(choice, _)| choice == value)
        .map(|(_, name)| name)
        .unwrap_or_else(|| value.to_string())
}

/// The model a chat moves to when its own is not listed for the account: the
/// one the starred default falls back to as well (`model_rows::fallback`), so
/// the star is always on what a new chat runs.
fn fallback_model(provider: &str, options: &Value, id: &str) -> Option<String> {
    let rows: Vec<Value> = config_choices(options, id).into_iter().map(|(value, _)| json!({"value": value})).collect();
    model_rows::fallback(provider, &rows).and_then(|row| row["value"].as_str()).map(str::to_string)
}

fn desired_is_offered(options: &Value, id: &str, value: &Value) -> bool {
    value.as_str().is_some_and(|value| offers_config_value(options, id, value))
}

fn extra_config_options(options: &Value) -> Vec<Value> {
    options
        .as_array()
        .into_iter()
        .flatten()
        .filter(|option| {
            let id = option["id"].as_str().unwrap_or_default();
            let category = option["category"].as_str().unwrap_or_default();
            !matches!(
                id,
                "mode"
                    | "model"
                    | "effort"
                    | "reasoning_effort"
                    | "thought_level"
                    | "thinking_effort"
                    | "collaboration_mode"
                    | "provider"
            ) && !matches!(
                category,
                "mode" | "model" | "thought_level" | "collaboration_mode"
            )
        })
        .cloned()
        .collect()
}

fn config_option_value(value: &Value) -> Option<SessionConfigOptionValue> {
    value
        .as_bool()
        .map(SessionConfigOptionValue::from)
        .or_else(|| value.as_str().map(SessionConfigOptionValue::from))
}

fn config_option_id(options: &Value, target: &ConfigTarget) -> Option<String> {
    options.as_array().into_iter().flatten().find_map(|option| {
        let id = option["id"].as_str()?;
        let category = option["category"].as_str().unwrap_or_default();
        let matches = match target {
            ConfigTarget::Model => category == "model" || id == "model",
            ConfigTarget::Effort => {
                category == "thought_level"
                    || matches!(
                        id,
                        "effort" | "reasoning_effort" | "thought_level" | "thinking_effort"
                    )
            }
            ConfigTarget::Collaboration => {
                category == "collaboration_mode" || id == "collaboration_mode"
            }
            ConfigTarget::Exact(exact) => id == exact,
        };
        matches.then(|| id.to_string())
    })
}

/// Whether the agent said it has this mode, in the one place ACP says so.
///
/// `session/set_mode` names one of the modes the agent listed in
/// `availableModes`, and an agent answers one it did not list with a fatal
/// `Invalid params`. So the list is read before the ask (bw-u6cl.11).
fn offers_mode(modes: &Value, mode: &str) -> bool {
    modes["availableModes"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|offered| offered["id"] == mode)
}

/// Said of a mode the agent does not offer.
pub(crate) fn mode_not_offered(cli: &dyn CliAdapter, mode: &str) -> String {
    format!("This chat can't use the permission mode \"{}\": {} doesn't offer it.", cli.modes().label(mode), cli.about().spoken)
}

/// What a chat is told when its agent lacks the mode it was saved in and is in
/// `current`. A mode that its adapter promised nothing about is not missed.
fn mode_lost(cli: &dyn CliAdapter, wanted: &str, current: &str) -> Option<String> {
    let modes = cli.modes();
    if modes.find(wanted).is_some_and(|mode| mode.asks == Asks::NotKnown) {
        return None;
    }
    Some(format!("{} The chat uses \"{}\".", mode_not_offered(cli, wanted), modes.label(modes.from_agent(current))))
}

/// Whether the chat was not told yet that its account's settings have its agent
/// ask less than its mode says. The agent of a chat starts many times.
fn asks_less_is_news(session_id: &str) -> bool {
    static TOLD: LazyLock<std::sync::Mutex<HashSet<String>>> = LazyLock::new(Default::default);
    TOLD.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(session_id.to_string())
}

/// The permission modes of this provider.
pub(super) fn modes_of(provider: &str) -> &'static Modes {
    static NONE: Modes = Modes { start: "", known: &[] };
    provider_cli::find(&ProviderId::stored(provider)).map_or(&NONE, |cli| cli.modes())
}

/// The folder of the account a chat runs on.
fn account_folder(provider: &str, profile: Option<&str>) -> PathBuf {
    super::super::profiles::ambient().map(|profiles| profiles.chat_dir(provider, profile)).unwrap_or_default()
}

/// How this provider's models are shown, stored and switched.
fn models_of(provider: &str) -> &'static dyn Models {
    provider_cli::find(&ProviderId::stored(provider)).map_or(&AsOffered { recommended: None } as &'static dyn Models, |cli| cli.models())
}

pub(super) fn menu_fields(
    provider: &str,
    account: &Path,
    seed_model: Option<&str>,
    modes: &Value,
    options: &Value,
    agent_controls: &Value,
    agent_definitions: &Value,
) -> Value {
    let options = models_of(provider).shown(account, options, seed_model);
    let table = modes_of(provider);
    let mut permission_modes = modes["availableModes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|mode| mode["id"].as_str())
        .map(|mode| table.from_agent(mode))
        .collect::<Vec<_>>();
    // Its agent does not list a mode it has to be started in.
    let started_in = table.known.iter().map(|mode| mode.id).filter(|mode| table.needs_restart(mode));
    let missing = started_in.filter(|mode| !permission_modes.contains(mode)).collect::<Vec<_>>();
    permission_modes.extend(missing);
    json!({
        "commands":[], "skills":[], "agentDefinitions":agent_definitions, "agentControls":agent_controls,
        "permissionModes":permission_modes,
        "currentMode":table.from_agent(modes["currentModeId"].as_str().unwrap_or_default()),
        "models":model_values(&options),
        "currentModel":current_option(&options, &["model"]),
        "efforts":effort_values(provider, &options),
        "currentEffort":current_option(&options, &["effort", "reasoning_effort", "thought_level", "thinking_effort"]),
        "collaborationModes":select_values(&options, &["collaboration_mode"]),
        "currentCollaborationMode":current_option(&options, &["collaboration_mode"]),
        "configOptions":extra_config_options(&options), "transport":"acp"
    })
}

/// The model a chat on this menu is kept on: the exact one its current row
/// runs, so a provider that moves an alias does not move the chat.
pub(super) fn exact_current_model(provider: &str, menu: &Value) -> Value {
    let rows = menu["models"].as_array().map(Vec::as_slice).unwrap_or_default();
    menu["currentModel"].as_str().map_or(Value::Null, |current| json!(model_rows::exact(provider, rows, current)))
}

fn menu_with_served_models(
    provider: &str,
    account: &Path,
    seed_model: Option<&str>,
    modes: &Value,
    options: &Value,
    served: &Value,
    agent_controls: &Value,
    agent_definitions: &Value,
    providers: &Value,
) -> Value {
    let mut menu = menu_fields(
        provider,
        account,
        seed_model,
        modes,
        options,
        agent_controls,
        agent_definitions,
    );
    // Its agent lists those of the runtime it is on, and the provider all.
    if served.as_array().is_some_and(|models| !models.is_empty()) {
        menu["models"] = served.clone();
    }
    // Asked for once, at the handshake, and carried on every menu after it: a
    // menu rebuilt for a model change that dropped the endpoint would take the
    // line off the screen for a reason that has nothing to do with it.
    menu["providers"] = providers.clone();
    menu
}

fn menu_event(session_id: &str, mut menu: Value) -> Result<Event, String> {
    let object = menu.as_object_mut().expect("ACP menu is an object");
    object.insert("type".into(), json!("session.menu"));
    object.insert("sessionId".into(), json!(session_id));
    object.insert("seq".into(), json!(0));
    object.insert("at".into(), json!(now()));
    serde_json::from_value(menu).map_err(|error| error.to_string())
}

pub struct AcpDriver {
    shared_library: super::super::library::Snapshot,
    /// Atelier's guidance while it still has to go in front of a message
    /// ([`Guidance::in_first_message`]). It never changes the user's stored
    /// message.
    pending_guidance: Option<String>,
    provider: &'static str,
    database: ChatDb,
    session: Session,
    controls: mpsc::UnboundedSender<Control>,
    /// What [`ProviderDriver::next`] answers: a message the agent could not
    /// take, or why the connection ended.
    ended: mpsc::UnboundedReceiver<Result<Value, String>>,
    permissions: Arc<PermissionBroker>,
    elicitations: Arc<ElicitationBroker>,
    /// What this agent said it can be handed in a prompt.
    ///
    /// ACP allows image, audio and embedded-resource blocks only when the matching
    /// `promptCapabilities` flag is set. We never read any of them and always sent the
    /// block, so attaching an image to a chat on an agent that cannot take one
    /// failed the whole `session/prompt` — losing what the user had typed along with
    /// the attachment, under a red error that named neither (bw-t26l.20). Set
    /// from the initialize answer; see `Carries::default` for what is assumed
    /// of an agent that said nothing.
    ///
    /// Three flags in one word, because they are read together on every send
    /// and an agent's answer never changes after initialize.
    carries: Arc<AtomicU8>,
    normalizer: Arc<Mutex<AcpNormalizer>>,
    reconcile: super::super::status::Reconciler,
    in_flight: super::super::status::Requests,
    _connection: Connection,
}

/// The task that runs the connection and owns the agent's process. Dropping
/// this ends both, also while the connection is still being made.
#[derive(Default)]
struct Connection(Option<tokio::task::JoinHandle<()>>);

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(task) = &self.0 {
            task.abort();
        }
    }
}

impl AcpDriver {
    async fn submit_user_turn(
        &self,
        message_id: String,
        text: &str,
        images: &[Value],
        content: Vec<ContentBlock>,
        from: Option<&Value>,
        written_at: Option<i64>,
        command: Option<&Command>,
    ) -> Result<Value, String> {
        let active = self.normalizer.lock().await.request_is_active(&self.in_flight);
        if active {
            controls_of(self.provider)?.steer.or_refuse()?;
        }
        // The id of the line just written is the only handle anyone has on it
        // afterwards. Dropping it here is what left the screen unable to say
        // which message to undo when the user recalls a prompt, and
        // unable to match its own drawn copy against the one the server sends
        // (bw-2c0x). It is carried out with the answer instead.
        let message_id = super::super::provider::record_user_for_transport(
            &self.database,
            &self.session,
            message_id,
            text,
            images,
            from,
            written_at,
        )
        .await?;
        // Sent instead of an answer: the question is closed as not answered
        // first, so the agent is not left asking it while the message waits
        // behind the answer it is owed (bw-1duw.1). Only the user's own message
        // is that; one Atelier or another chat sent (it carries `from`) leaves
        // the question open, and the agent reads it once the user has answered.
        if !from.is_some_and(Value::is_object) {
            let written_at = written_at.unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
            self.elicitations.dismiss_questions(written_at).await;
        }
        let mut accepted = if active {
            self.steer(content).await?
        } else {
            let command = command.filter(|command| command.at("resent") != true).cloned().map(|mut command| {
                command.fields.insert("messageId".into(), json!(message_id));
                command.fields.insert("resent".into(), json!(true));
                command
            });
            self.control(|reply| Control::Prompt { content, command, reply })
                .await?
        };
        (self.reconcile)().await?;
        // Both routes answer with an object; a driver that ever answered with
        // something else keeps its answer whole rather than having it replaced
        // by a bare id.
        if let Some(fields) = accepted.as_object_mut() {
            fields.insert("messageId".into(), json!(message_id));
        }
        Ok(accepted)
    }

    /**
     * Closes the turn a stopped subagent leaves open.
     *
     * The SDK keeps a turn's `session/prompt` open while the subagents that
     * turn spawned are still running, so their output, their questions and the
     * summary the model writes afterwards all land inside the turn. A subagent
     * the user stops never wakes the model: no summary is written, no idle
     * follows, and the adapter documents this as an accepted limitation. Only
     * a cancel or the next prompt ends such a stalled turn. Without this the
     * chat shows "Working" with nothing running until the user sends a message
     * (measured 2026-09-03: the last event of such a turn at 10:02:33, and
     * silence for the five minutes after it).
     *
     * Cancelling carries out the user's own action: they stopped the only
     * outstanding work. It is only sent when the chat is quiet
     * — no event of any kind for a while — still counted as working, and has
     * nothing of its own left running. A chat still doing something says so, in
     * events, and keeps its turn.
     *
     * The watch waits for that quiet rather than sampling for it once. A stop
     * usually wakes the model one last time (measured: the stop at 10:16:38,
     * the model's closing sentence at 10:16:42, then nothing), so a single look
     * a few seconds later finds the chat busy, walks away, and leaves the wedge
     * it was written to clear standing.
     */
    fn cancel_stalled_turn(&self) {
        let database = self.database.clone();
        let controls = self.controls.clone();
        let session_id = self.session.id.clone();
        let normalizer = self.normalizer.clone();
        tokio::spawn(async move {
            let tick = std::time::Duration::from_secs(STALLED_TURN_TICK);
            let grace = std::time::Duration::from_secs(STALLED_TURN_GRACE);
            let started = std::time::Instant::now();
            let mut quiet_since = started;
            let Ok(mut seen) = database.event_count(session_id.clone()).await else {
                return;
            };
            while started.elapsed() < std::time::Duration::from_secs(STALLED_TURN_WATCH) {
                tokio::time::sleep(tick).await;
                let Ok(count) = database.event_count(session_id.clone()).await else {
                    return;
                };
                if count != seen {
                    seen = count;
                    quiet_since = std::time::Instant::now();
                    continue;
                }
                if quiet_since.elapsed() < grace {
                    continue;
                }
                if !normalizer.lock().await.turn_is_open() {
                    return;
                }
                let Ok(agents) = database.projected_agents(session_id.clone()).await else {
                    return;
                };
                // A subagent still running, or parked (running in the
                // background), keeps the turn open legitimately. Keep waiting
                // rather than giving up: the user may stop that one too.
                if agents.iter().any(|agent| {
                    !matches!(agent["state"].as_str(), Some("done" | "failed" | "stopped"))
                }) {
                    quiet_since = std::time::Instant::now();
                    continue;
                }
                // It is asked to end the turn first, and ended if it does not.
                let (reply, _answer) = oneshot::channel();
                let _ = controls.send(Control::Interrupt { reply });
                tokio::time::sleep(grace).await;
                if normalizer.lock().await.turn_is_open() {
                    let (reply, _answer) = oneshot::channel();
                    let _ = controls.send(Control::Cancel { reply });
                }
                return;
            }
        });
    }

    /// End the turn, every subagent and every background command, and keep the
    /// agent's process. Answers once nothing runs any more; how long that may
    /// take is up to who asks for it (`place.rs`), who ends the process then.
    async fn stop_everything(&self) -> Result<(), String> {
        let id = &self.session.id;
        self.permissions.cancel_all().await;
        self.elicitations.cancel_all().await;
        self.normalizer.lock().await.halt();
        let whole = controls_of(self.provider)?.stop_all.yes().is_some();
        self.control(|reply| Control::StopAll { whole, reply }).await?;
        let mut cancelled = HashSet::new();
        loop {
            let open = self.database.open_agents(id.clone()).await?;
            let mut over = Vec::new();
            let mut conversations = Vec::new();
            {
                let mut normalizer = self.normalizer.lock().await;
                for row in open.iter().filter_map(|row| row["id"].as_str()) {
                    let at_work = normalizer.working(self.provider, row);
                    let found = whole || !at_work.conversations.is_empty();
                    // The run of a workflow tells its own end, with how far its
                    // agents came.
                    if found && !normalizer.runs_workflow(row) {
                        over.push(row.to_string());
                    }
                    let rows: Vec<String> = std::iter::once(row.to_string()).chain(at_work.below).collect();
                    normalizer.were_stopped(&rows);
                    conversations.extend(at_work.conversations.into_iter().filter(|one| cancelled.insert(one.clone())));
                }
            }
            if !conversations.is_empty() {
                self.control(|reply| Control::CancelSubagents { conversations, reply }).await?;
            }
            let running = super::super::status::background_running(&self.database, id, &open).await?;
            over.retain(|row| !running.contains(row));
            for row in &over {
                self.record_agent_control(row, "stopped").await?;
            }
            let mut normalizer = self.normalizer.lock().await;
            // The agent has stopped, and a turn it began itself has no request
            // whose answer would end it.
            if normalizer.turn_is_open() && !normalizer.request_is_active(&self.in_flight) {
                let ended = normalizer.finish_turn(id, self.provider, &json!({"stopReason":"cancelled"}));
                self.database.append_many(withhold_standing(ended).0).await?;
            }
            let turn_over = !normalizer.turn_is_open();
            drop(normalizer);
            if turn_over && open.len() == over.len() {
                (self.reconcile)().await?;
                return Ok(());
            }
            tokio::time::sleep(STOP_LOOK_EVERY).await;
        }
    }

    /// Stop one subagent or workflow whose agent has no request of its own for
    /// that.
    async fn cancel_subagent(&self, row: &str) -> Result<Value, String> {
        let since = std::time::Instant::now();
        let (rows, over, conversations) = loop {
            let mut normalizer = self.normalizer.lock().await;
            let Working { conversations, below } = normalizer.working(self.provider, row);
            // Between two of its agents nobody works for a workflow.
            if !conversations.is_empty() || normalizer.runs_workflow(row) {
                let rows: Vec<String> = std::iter::once(row.to_string()).chain(below).collect();
                normalizer.were_stopped(&rows);
                // The run of a workflow tells its own end, with how far its
                // agents came.
                let over: Vec<String> = rows.iter().filter(|row| !normalizer.runs_workflow(row)).cloned().collect();
                break (rows, over, conversations);
            }
            drop(normalizer);
            if since.elapsed() >= SUBAGENT_BEGINS_WITHIN {
                return Err("This subagent could not be stopped. Stop the answer instead.".into());
            }
            tokio::time::sleep(SUBAGENT_LOOK_EVERY).await;
        };
        self.permissions.cancel_of(&rows).await;
        self.control(|reply| Control::CancelSubagents { conversations: conversations.clone(), reply }).await?;
        for row in &over {
            self.record_agent_control(row, "stopped").await?;
        }
        self.stop_further_agents(row, conversations);
        Ok(json!({"ok":true}))
    }

    /// The script of a workflow that was stopped can go on without an agent and
    /// begin the next one. Stop those too until the script is over.
    fn stop_further_agents(&self, row: &str, mut stopped: Vec<String>) {
        let (row, provider) = (row.to_string(), self.provider);
        let (normalizer, controls) = (self.normalizer.clone(), self.controls.clone());
        tokio::spawn(async move {
            while !controls.is_closed() {
                let mut chat = normalizer.lock().await;
                if !chat.runs_workflow(&row) {
                    return;
                }
                let mut conversations = chat.working(provider, &row).conversations;
                drop(chat);
                conversations.retain(|conversation| !stopped.contains(conversation));
                if !conversations.is_empty() {
                    stopped.extend(conversations.iter().cloned());
                    let (reply, _) = oneshot::channel();
                    let _ = controls.send(Control::CancelSubagents { conversations, reply });
                }
                tokio::time::sleep(SUBAGENT_LOOK_EVERY).await;
            }
        });
    }

    async fn record_agent_control(&self, agent_id: &str, state: &str) -> Result<(), String> {
        let agents = self
            .database
            .projected_agents(self.session.id.clone())
            .await?;
        let Some(agent) = agents
            .iter()
            .find(|agent| agent["id"].as_str() == Some(agent_id))
        else {
            return Ok(());
        };
        if matches!(agent["state"].as_str(), Some("done" | "failed" | "stopped")) {
            return Ok(());
        }
        let shared = json!({
            "sessionId":self.session.id, "seq":0, "at":now(), "agentId":agent_id,
            "seconds":agent["seconds"].as_u64().unwrap_or_default(),
            "tokens":agent["tokens"].as_u64().unwrap_or_default(),
            "calls":agent["calls"].as_u64().unwrap_or_default(),
            "model":agent.get("model").cloned().unwrap_or(Value::Null)
        });
        let value = if state == "stopped" {
            let mut value = shared;
            value["type"] = json!("agent.finished");
            value["state"] = json!("stopped");
            value["result"] = Value::Null;
            value
        } else {
            let mut value = shared;
            value["type"] = json!("agent.progress");
            value["state"] = json!(state);
            value
        };
        self.database
            .append(serde_json::from_value(value).map_err(|error| error.to_string())?)
            .await?;
        Ok(())
    }

    /// Start the chat's agent. A refusal is in the chat already when it comes back.
    pub async fn connect(database: ChatDb, session: Session, create: bool, cleared: &Cleared) -> Result<Self, Refusal> {
        let cli = cleared.cli();
        let provider = cli.about().id;
        let launch_time = std::time::Instant::now();
        // Trust and account selection precede spawn. The provider can load
        // while we resolve guidance, but receives no requests until it is ready.
        // Read before the agent starts, so a CLI replaced meanwhile is seen as
        // newer than what this agent will offer.
        let cli_build = super::super::provider_build::current(provider);
        let mut environment = vec![(super::super::memory::CHAT_ENV, session.id.clone())];
        // Containers the chat creates are labelled with it on the way to the
        // daemon, so the memory report can charge them to it.
        environment.extend(super::super::docker::host_for(&session.id).map(|host| ("DOCKER_HOST", host)));
        let started = match super::super::profiles::account(provider, session.profile.as_deref()) {
            Ok(account) => adapter::agent(cleared, session.model.as_deref(), Some(session.permission_mode.as_str()).filter(|mode| !mode.is_empty()), &account, &environment).await
                .map(|agent| (agent.start(), account)),
            Err(why) => Err(why.into()),
        };
        let cwd = session.cwd.clone();
        let shared_library = tokio::task::spawn_blocking(move || super::super::library::snapshot(Path::new(&cwd)))
            .await.map_err(|error| error.to_string())??;
        // The chat's open tasks, read now: each connection is told them
        // afresh, so a chat picked up again knows what it still holds.
        // Where the user turned tasks off, the chat hears nothing of them.
        let open_tasks = if shared_library.tasks_off { String::new() } else { open_tasks_section(&database, &session.id).await };
        let (plan, opened, told) = connectors_of(&session).await?;
        // An orchestrator or worker chat is also told its role, beside its
        // tasks (docs/designs/orchestrator-workers.md), and every chat what
        // connectors it has.
        let open_tasks = [session_policy::role_section(&session, shared_library.tasks_off), told, open_tasks]
            .into_iter()
            .filter(|section| !section.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let task_policy = session_policy::with_open_tasks(
            session_policy::build_with_library(Path::new(&session.cwd), &shared_library),
            &open_tasks,
        );
        let mut shared_servers = session_servers(&shared_library, Path::new(&session.cwd), plan.chrome)?;
        // Switching accounts deliberately clears the old provider id: that id
        // belongs to the old account's record directory. The local chat stays
        // the same, but its replacement provider process needs a new remote
        // session just as a new chat does.
        let create_remote = create || session.external_id.is_none();
        if create {
            database.create_session(session.clone()).await?;
            super::super::provider::append_started(&database, &session, false).await?;
        }
        // A new row has no saved controls or usage to recover.
        let (saved_menu, saved_cost) = if create {
            (json!({}), None)
        } else {
            let (menu, stats) = tokio::join!(
                database.steering_menu(session.id.clone()),
                database.token_stats(session.id.clone()),
            );
            (menu.unwrap_or_else(|_| json!({})), stats.ok().and_then(|stats| stats.cost))
        };
        let setup_ms = launch_time.elapsed().as_millis() as u64;
        let (agent, signed_in) = match started {
            Ok(started) => started,
            Err(refusal) => {
                let failure = refusal.sign_in.then(|| Failure::new(Kind::SignIn, refusal.message.clone()).blocking());
                record_failure(&database, &session, &refusal.message, failure).await;
                return Err(refusal);
            }
        };
        let adapter = agent.adapter();
        let (controls, receiver) = mpsc::unbounded_channel();
        let (ended_send, ended) = mpsc::unbounded_channel();
        let (ready, initialized) = oneshot::channel();
        let closing = Arc::new(AtomicBool::new(false));
        let elicitations = Arc::new(ElicitationBroker::default());
        let carries = Arc::new(AtomicU8::new(Carries::default().packed()));
        let task_carries = carries.clone();
        let task_database = database.clone();
        let task_session = session.clone();
        let account = account_folder(provider, session.profile.as_deref());
        let permissions = Arc::new(PermissionBroker::of(
            cli.controls().always_allow,
            Some(account.clone()).filter(|folder| !folder.as_os_str().is_empty()),
        ));
        let task_agent_definitions = json!(cli.agent_files().yes()
            .map_or_else(Vec::new, |files| files.agents(&account, Path::new(&session.cwd))));
        let guidance = cli.guidance();
        let pending_guidance = guidance.in_first_message(create_remote).then(|| task_policy.clone());
        let task_session_meta = with_connectors(
            cli,
            opened.servers(),
            plan.leave_out.as_ref(),
            &mut shared_servers,
            session_meta(cli, &task_policy, &account),
        )?;
        let task_permissions = permissions.clone();
        let task_elicitations = elicitations.clone();
        let task_closing = closing.clone();
        let task_io = ClientIo::new(&task_session.id, PathBuf::from(&task_session.cwd))?;
        let task_saved_menu = saved_menu.clone();
        let task_saved_cost = saved_cost.clone();
        let models = cli.models();
        let mode_table = cli.modes();
        let served_models = match &saved_menu["models"] {
            _ if !models.one_to_start() => Value::Null,
            saved if saved.as_array().is_some_and(|models| !models.is_empty()) => saved.clone(),
            _ => json!(cli.availability().await.models),
        };
        let mut task_normalizer = AcpNormalizer::new(PathBuf::from(&task_session.cwd));
        task_normalizer.on_account(account.clone());
        task_normalizer.told_by(cli_build);
        task_normalizer.shared_library(&shared_library);
        task_normalizer.seed_usage(task_saved_cost.as_ref());
        match session.state.as_str() {
            "stopped" => task_normalizer.halt(),
            "errored" => {
                let failed = database.session_status(session.id.clone()).await?.unwrap_or_default();
                task_normalizer.failed_before(&failed["label"]);
            }
            _ => {}
        }
        let normalizer = Arc::new(Mutex::new(task_normalizer));
        let driver_normalizer = normalizer.clone();
        let chat_normalizer = normalizer.clone();
        let in_flight = super::super::status::Requests::default();
        let driver_in_flight = in_flight.clone();
        let status_in_flight = in_flight.clone();
        let status_normalizer = normalizer.clone();
        let status_database = database.clone();
        let status_session = session.id.clone();
        let status_controls = controls.clone();
        let status_permissions = permissions.clone();
        let status_elicitations = elicitations.clone();
        let reconcile: super::super::status::Reconciler = Arc::new(move || {
            let normalizer = status_normalizer.clone();
            let requests = status_in_flight.clone();
            let database = status_database.clone();
            let session_id = status_session.clone();
            let controls = status_controls.clone();
            let permissions = status_permissions.clone();
            let elicitations = status_elicitations.clone();
            Box::pin(async move {
                let mut activity = normalizer.lock().await;
                if waits_for_the_user(&permissions, &elicitations).await {
                    activity.waits_for_the_user();
                }
                if !controls.is_closed() && !activity.turn_is_owned(&requests) && activity.turn_is_open() {
                    permissions.cancel_all().await;
                    elicitations.cancel_all().await;
                    let (ended, _) = withhold_standing(activity.finish_turn(&session_id, provider, &json!({"stopReason":"end_turn"})));
                    if !ended.is_empty() {
                        database.append_many(ended).await?;
                    }
                }
                let pending = waits_for_the_user(&permissions, &elicitations).await;
                let facts = activity.runtime_facts(!controls.is_closed(), pending, &requests);
                super::super::status::reconcile(&database, &session_id, Some(&facts)).await
            })
        });
        let task_reconcile = reconcile.clone();
        let task_controls = controls.clone();
        // An agent that takes the place of one in the middle of a turn goes on
        // with that turn, so connecting it does not say that the chat is idle.
        let mid_turn = super::super::status::is_mid_turn(&session.state);
        let connection = Connection(Some(tokio::spawn(async move {
            // Its connectors are there for as long as the agent is.
            let _opened = opened;
            let replaying = Arc::new(AtomicBool::new(false));
            // Stop, or whoever else ends the connection, says how the chat
            // goes on. Only what the agent tells the user still counts then.
            let over = Arc::new(AtomicBool::new(false));
            let updates_over = over.clone();
            let updates_db = task_database.clone();
            let updates_session = task_session.id.clone();
            let updates_provider = provider;
            let updates_normalizer = normalizer.clone();
            let updates_controls = task_controls;
            let updates_reconcile = task_reconcile.clone();
            let ready_reconcile = task_reconcile.clone();
            let updates_io = task_io.clone();
            let updates_replaying = replaying.clone();
            // The subagents' own records, in this account's folder, say which
            // model and effort each subagent runs on.
            let subagent_settings = cli.records().yes().and_then(|records| records.subagent_settings())
                .map(|read| (Arc::new(std::sync::Mutex::new(SubagentSettings::new(read))), account.clone()));
            let permission_db = task_database.clone();
            let permission_session = task_session.id.clone();
            let permission_provider = task_session.provider.clone();
            let permission_broker = task_permissions.clone();
            let permission_normalizer = normalizer.clone();
            let elicitation_db = task_database.clone();
            let elicitation_session = task_session.id.clone();
            let elicitation_broker = task_elicitations.clone();
            let completed_elicitations = task_elicitations.clone();
            let stopped_database = task_database.clone();
            let stopped_session = task_session.clone();
            let stopped_closing = task_closing.clone();
            let client = agent_client_protocol::Client
                .builder()
                .on_receive_notification(
                    async move |notification: UntypedMessage, connection| {
                        if elicitation_completed(
                            &completed_elicitations,
                            notification.method(),
                            notification.params(),
                        )
                        .await
                        {
                            return Ok(());
                        }
                        if notification.method() != "session/update" {
                            return Ok(());
                        }
                        if updates_replaying.load(Ordering::Acquire) {
                            return Ok(());
                        }
                        if updates_over.load(Ordering::Acquire) {
                            let notice = updates_normalizer.lock().await.notice(&updates_session, updates_provider, notification.params());
                            return append(&updates_db, notice.into_iter().collect()).await;
                        }
                        let raw = super::client_io::with_terminal_output(
                            &updates_io,
                            notification.params(),
                        )
                        .await;
                        let (events, status_changed) = {
                            let mut normalizer = updates_normalizer.lock().await;
                            let was_open = normalizer.turn_is_open();
                            let (events, withheld) = withhold_standing(normalizer.update(
                                &updates_session,
                                updates_provider,
                                &raw,
                            ));
                            (events, withheld || normalizer.turn_is_open() != was_open)
                        };
                        let subagents: Vec<String> = events
                            .iter()
                            .filter(|event| matches!(
                                event.kind,
                                EventKind::AgentStarted | EventKind::AgentProgress | EventKind::AgentFinished | EventKind::AgentResumed
                            ))
                            .filter_map(|event| event.fields.get("agentId").and_then(Value::as_str))
                            .map(str::to_string)
                            .collect();
                        append(&updates_db, events).await?;
                        // The end of something that was stopped can wake the
                        // agent. A stopped chat goes on when the user says so.
                        if updates_normalizer.lock().await.woke_after_stop() {
                            if let Some(remote) = raw["sessionId"].as_str() {
                                connection.send_notification(CancelNotification::new(remote.to_string()))?;
                            }
                        }
                        if updates_normalizer.lock().await.begins_to_follow(updates_provider) {
                            tokio::spawn(follow_workflows(
                                updates_normalizer.clone(),
                                updates_controls.clone(),
                                updates_db.clone(),
                                updates_session.clone(),
                                updates_provider,
                            ));
                        }
                        if let (Some((settings, config)), Some(remote), false) =
                            (subagent_settings.clone(), raw["sessionId"].as_str(), subagents.is_empty())
                        {
                            tokio::spawn(tell_subagent_settings(
                                settings,
                                updates_db.clone(),
                                updates_session.clone(),
                                updates_provider.to_string(),
                                config,
                                remote.to_string(),
                                subagents,
                            ));
                        }
                        if status_changed {
                            updates_reconcile().await.map_err(acp_error)?;
                        }
                        Ok(())
                    },
                    agent_client_protocol::on_receive_notification!(),
                )
                .on_receive_request(
                    async move |request: RequestPermissionRequest, responder, connection| {
                        let cancellation = responder.cancellation();
                        let answering = permission(
                            request,
                            permission_db.clone(),
                            &permission_provider,
                            permission_session.clone(),
                            permission_broker.clone(),
                            permission_normalizer.clone(),
                            async move { cancellation.cancelled().await },
                        )
                        .await?;
                        // Waiting for the user happens off the reading loop;
                        // see `Answering`.
                        connection.spawn(async move {
                            let _ = match answering.await {
                                Ok(response) => responder.respond(response),
                                Err(error) => responder.respond_with_error(error),
                            };
                            Ok(())
                        })
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |request: CreateElicitationRequest, responder, connection| {
                        let cancellation = responder.cancellation();
                        let answering = elicitation(
                            request,
                            elicitation_db.clone(),
                            provider,
                            elicitation_session.clone(),
                            elicitation_broker.clone(),
                            async move { cancellation.cancelled().await },
                        )
                        .await?;
                        connection.spawn(async move {
                            let _ = match answering.await {
                                Ok(response) => responder.respond(response),
                                Err(error) => responder.respond_with_error(error),
                            };
                            Ok(())
                        })
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                ;
            let client = serving_client_io!(client, task_io);
            let ready = Arc::new(Mutex::new(Some(ready)));
            let connection_ready = ready.clone();
            let stop_reply = Arc::new(Mutex::new(None::<Reply>));
            let connection_stop_reply = stop_reply.clone();
            let connection_unsent = ended_send.clone();
            // Closing is answered once the connection has ended and dropping it
            // has killed the adapter's process group, not when the loop breaks:
            // the SDK keeps writing the end of its turn to the transcript until
            // then, and the caller that receives "closed" hands that transcript
            // back (bw-6n29).
            let close_reply = Arc::new(Mutex::new(None::<(Reply, Result<Value, String>)>));
            let connection_close_reply = close_reply.clone();
            let stopped_normalizer = normalizer.clone();
            let result = client
                .connect_with(agent, move |connection: ConnectionTo<Agent>| {
                    let task_database = task_database.clone();
                    let task_session = task_session.clone();
                    let task_policy = task_policy.clone();
                    let session_meta = task_session_meta.clone();
                    let normalizer = normalizer.clone();
                    let mut receiver = receiver;
                    let ready = connection_ready.clone();
                    let replaying = replaying.clone();
                    let closing = task_closing.clone();
                    let over = over.clone();
                    let stop_reply = connection_stop_reply.clone();
                    let unsent = connection_unsent.clone();
                    let close_reply = connection_close_reply.clone();
                    let saved_menu = task_saved_menu.clone();
                    let io = task_io.clone();
                    async move {
                        let initialized = connection
                            .send_request(initialize_request(true)?)
                            .block_task()
                            .await?;
                        agreed_version(&initialized)?;
                        let initialized_ms = launch_time.elapsed().as_millis() as u64;
                        let agent_controls = agent_controls(cli, &initialized);
                        let supports_close = initialized
                            .pointer("/agentCapabilities/sessionCapabilities/close")
                            .is_some();
                        // Its commands go on without it, so it is asked to end
                        // them before its process is ended.
                        let commands_outlive_it =
                            initialized.pointer("/_meta/atelier/commandsOutliveAgent") == Some(&json!(true));
                        task_carries.store(
                            Carries::read(&initialized).packed(),
                            Ordering::SeqCst,
                        );
                        // Which API the agent is actually talking to. An agent
                        // that says it has providers is asked; one that does
                        // not is not, and its chat says nothing about an
                        // endpoint it cannot report (bw-t26l.20).
                        // The endpoint catalogue depends only on initialization.
                        // It can be read while the agent opens the conversation.
                        let provider_list = async {
                            let providers = if initialized
                                .pointer("/agentCapabilities/providers")
                                .is_some()
                            {
                                connection
                                    .send_request(UntypedMessage::new("providers/list", json!({}))?)
                                    .block_task()
                                    .await
                                    .ok()
                                    .and_then(|answer| answer.get("providers").cloned())
                                    .filter(Value::is_array)
                                    .map(|providers| with_apis_named(provider, providers))
                                    .unwrap_or_else(|| json!([]))
                            } else {
                                json!([])
                            };
                            Ok::<_, agent_client_protocol::Error>(providers)
                        };
                        let session = async {
                            let opened = if create_remote {
                                let response = connection
                                    .send_request(NewSessionRequest::new(PathBuf::from(
                                        &task_session.cwd,
                                    )).mcp_servers(shared_servers.clone()).meta(session_meta.clone()))
                                    .block_task()
                                    .await?;
                                keep_plan(cli, &signed_in, response.meta.as_ref());
                                (
                                    response.session_id.to_string(),
                                    serde_json::to_value(response.modes).map_err(acp_error)?,
                                    serde_json::to_value(response.config_options).map_err(acp_error)?,
                                )
                            } else {
                                let remote = task_session
                                    .external_id
                                    .clone()
                                    .ok_or_else(|| acp_error("saved session has no provider id"))?;
                                // The transcript has ids from the agent's last
                                // process, which counted from one as well.
                                normalizer.lock().await.namespace_generated_ids();
                                // Reattaching is two methods and one outcome, so
                                // the answer is carried rather than acted on here:
                                // a provider that has forgotten the id refuses
                                // either method the same way, and the recovery
                                // below is written once for both (bw-m15v.1).
                                let reattached = if initialized.pointer("/agentCapabilities/sessionCapabilities/resume").is_some() {
                                    connection
                                        .send_request(ResumeSessionRequest::new(
                                            remote.clone(),
                                            PathBuf::from(&task_session.cwd),
                                        ).mcp_servers(shared_servers.clone()).meta(session_meta.clone()))
                                        .block_task()
                                        .await
                                        .and_then(|response| {
                                            keep_plan(cli, &signed_in, response.meta.as_ref());
                                            Ok((
                                                remote.clone(),
                                                serde_json::to_value(response.modes).map_err(acp_error)?,
                                                serde_json::to_value(response.config_options).map_err(acp_error)?,
                                            ))
                                        })
                                } else if initialized.pointer("/agentCapabilities/loadSession") == Some(&Value::Bool(true)) {
                                    replaying.store(true, Ordering::Release);
                                    let response = connection
                                        .send_request(LoadSessionRequest::new(
                                            remote.clone(),
                                            PathBuf::from(&task_session.cwd),
                                        ).mcp_servers(shared_servers.clone()).meta(session_meta.clone()))
                                        .block_task()
                                        .await;
                                    replaying.store(false, Ordering::Release);
                                    response.and_then(|response| {
                                        keep_plan(cli, &signed_in, response.meta.as_ref());
                                        Ok((
                                            remote.clone(),
                                            serde_json::to_value(response.modes).map_err(acp_error)?,
                                            serde_json::to_value(response.config_options).map_err(acp_error)?,
                                        ))
                                    })
                                } else {
                                    return Err(acp_error("agent supports neither session/resume nor session/load"));
                                };
                                match reattached {
                                    Ok(reattached) => reattached,
                                    Err(error) if remote_session_is_gone(provider, &error, &remote) => {
                                        let response = connection
                                            .send_request(NewSessionRequest::new(PathBuf::from(
                                                &task_session.cwd,
                                            )).mcp_servers(shared_servers.clone()).meta(session_meta.clone()))
                                            .block_task()
                                            .await?;
                                        keep_plan(cli, &signed_in, response.meta.as_ref());
                                        // The conversation it leaves is kept as
                                        // this chat's when the replacement's id
                                        // is saved below (`update_session`).
                                        // Said only where there is something to
                                        // lose. A chat that has drawn nothing yet
                                        // — one opened, left while a message was
                                        // typed, and asleep before it was sent —
                                        // loses nothing by starting again, and a
                                        // notice about it would be the first thing
                                        // in a chat that has not begun (bw-m15v.2).
                                        let drawn = task_database
                                            .timeline_count(task_session.id.clone())
                                            .await
                                            .unwrap_or(0);
                                        let past = task_database.account_handoff(task_session.id.clone()).await.map_err(acp_error)?;
                                        let restored = !past.is_empty();
                                        if restored {
                                            task_database.save_account_handoff(task_session.id.clone(), past).await.map_err(acp_error)?;
                                        }
                                        if drawn > 0 {
                                            let _ = super::super::provider::append_notice(
                                                &task_database,
                                                &task_session.id,
                                                if restored {
                                                    crate::workbench::provider_messages::CONVERSATION_IS_RESTORED
                                                } else {
                                                    crate::workbench::provider_messages::CONVERSATION_IS_GONE
                                                },
                                            )
                                            .await;
                                        }
                                        (
                                            response.session_id.to_string(),
                                            serde_json::to_value(response.modes).map_err(acp_error)?,
                                            serde_json::to_value(response.config_options).map_err(acp_error)?,
                                        )
                                    }
                                    Err(error) => return Err(error),
                                }
                            };
                            Ok::<_, agent_client_protocol::Error>(opened)
                        };
                        let (providers, (remote_id, mut modes, mut config_options)) =
                            tokio::try_join!(provider_list, session)?;
                        let session_ms = launch_time.elapsed().as_millis() as u64;
                        io.set_session(remote_id.clone()).await;
                        chat_normalizer.lock().await.in_chat(&task_session.provider, &remote_id);
                        match guidance {
                            Guidance::AfterConnect(method, asks) => {
                                connection.send_request(UntypedMessage::new(method, asks(&remote_id, &task_policy))?).block_task().await?;
                            }
                            Guidance::No(why) if create_remote => {
                                task_database.append(event(json!({
                                    "type":"notice", "sessionId":task_session.id, "seq":0, "at":now(),
                                    "text":why, "family":"background", "audience":"you"
                                }))?).await.map_err(acp_error)?;
                            }
                            _ => {}
                        }
                        let mut chat_model = task_session.model.clone();
                        // What the chat was pinned to is pushed to the agent
                        // whether the remote session is new or resumed. A
                        // resumed agent is a fresh process that comes up at
                        // its own defaults and knows nothing of the pins; the
                        // read-back below would then write those defaults over
                        // the pins and send them to the chips, which is how a
                        // mode and effort set before a message were lost by
                        // sending it (bw-l4fr.1).
                        let wanted_mode = task_session.permission_mode.as_str();
                        let desired_mode = mode_table.to_agent(wanted_mode).to_string();
                        if mode_table.needs_restart(wanted_mode) {
                            // It was started in this mode, and names another.
                            modes["currentModeId"] = json!(wanted_mode);
                        } else if !wanted_mode.is_empty()
                            && modes["currentModeId"] != desired_mode
                            && modes["availableModes"].as_array().is_some_and(|listed| !listed.is_empty())
                        {
                            let taken = offers_mode(&modes, &desired_mode)
                                && connection
                                    .send_request(SetSessionModeRequest::new(remote_id.clone(), desired_mode.clone()))
                                    .block_task()
                                    .await
                                    .inspect_err(|error| tracing::warn!(%error, mode = desired_mode, "the agent did not take a chat's permission mode"))
                                    .is_ok();
                            if taken {
                                modes["currentModeId"] = json!(desired_mode);
                            } else if let Some(text) = mode_lost(cli, wanted_mode, modes["currentModeId"].as_str().unwrap_or_default()) {
                                task_database.append(event(json!({
                                    "type":"notice", "sessionId":task_session.id, "seq":0, "at":now(),
                                    "text":text, "family":"background", "audience":"you"
                                }))?).await.map_err(acp_error)?;
                            }
                        }
                        let asks_less = cli.defaults().yes().and_then(|defaults| defaults.asks_less(&account, wanted_mode));
                        if let Some(text) = asks_less.filter(|_| asks_less_is_news(&task_session.id)) {
                            task_database.append(event(json!({
                                "type":"notice", "sessionId":task_session.id, "seq":0, "at":now(),
                                "text":text, "family":"background", "audience":"you"
                            }))?).await.map_err(acp_error)?;
                        }
                        // Which models a provider offers depends on the
                        // account. The chat's own model -- the user's
                        // default, or a pin it kept from another account --
                        // is still sent, since the adapter maps aliases and
                        // full IDs its list does not spell out. One it refuses
                        // or leaves unlisted moves this chat, and only this
                        // chat, to a model the account does list below; the
                        // saved default is left alone.
                        // A provider that serves models without a chat has
                        // checked its own already.
                        let checks_models = !models.one_to_start();
                        let mut refused_model = None;
                        for (target, desired) in [
                            (ConfigTarget::Model, task_session.model.as_deref()),
                            (ConfigTarget::Effort, task_session.effort.as_deref()),
                            (ConfigTarget::Collaboration, task_session.collaboration_mode.as_deref()),
                        ] {
                            if let Some(desired) = desired.filter(|value| !value.is_empty()) {
                                let Some(key) = config_option_id(&config_options, &target) else { continue };
                                // What the provider recommends is a row where it
                                // lists one, and a chat kept on it must not come
                                // back on the account's starred model instead.
                                if model_rows::is_recommended(provider, desired)
                                    && !(matches!(target, ConfigTarget::Model) && lists_config_choice(&config_options, &key, desired))
                                {
                                    continue;
                                }
                                // A stopped chat can be set from the menu its
                                // provider offered last time, and a level that
                                // model has since lost would otherwise refuse
                                // the very message waking it (bw-y5dc.1). The
                                // model is left to the adapter, which takes
                                // aliases its list does not spell out.
                                if !matches!(target, ConfigTarget::Model) && !offers_config_value(&config_options, &key, desired) { continue }
                                let desired = if matches!(target, ConfigTarget::Model) {
                                    // Kept as the exact model; the agent takes
                                    // the row that runs it.
                                    let rows = model_values(&models.shown(&account, &config_options, Some(desired)));
                                    let row = model_rows::find(provider, &rows, desired)
                                        .and_then(|row| row["value"].as_str())
                                        .unwrap_or(desired);
                                    match models.switch(&account, Some(desired), row) {
                                        Ok(switch) => switch.model,
                                        Err(why) => {
                                            refused_model = Some((desired.to_string(), Some(why)));
                                            continue;
                                        }
                                    }
                                } else { desired.to_string() };
                                let sent = connection.send_request(SetSessionConfigOptionRequest::new(remote_id.clone(), key, desired.as_str())).block_task().await;
                                let response = match sent {
                                    Err(_) if checks_models && matches!(target, ConfigTarget::Model) => {
                                        refused_model = Some((desired, None));
                                        continue;
                                    }
                                    sent => sent?,
                                };
                                config_options = serde_json::to_value(response.config_options).map_err(acp_error)?;
                            }
                        }
                        // The agent can also come up on an unlisted model by
                        // itself, from the account's own configuration, and on
                        // one Atelier does not show.
                        if let Some(key) = config_option_id(&config_options, &ConfigTarget::Model).filter(|_| checks_models) {
                            let shown = models.shown(&account, &config_options, chat_model.as_deref());
                            let current = current_option(&shown, &["model"]).as_str().map(str::to_string);
                            let stranded = current.as_deref().is_some_and(|model| !lists_config_choice(&shown, &key, model));
                            let missing = refused_model.or_else(|| Some((current.clone().filter(|_| stranded)?, None)));
                            let running = current_option(&config_options, &["model"]).as_str().map(str::to_string);
                            if let Some(to) = if missing.is_some() { fallback_model(provider, &shown, &key) } else { current.clone() }
                                .and_then(|model| models.switch(&account, current.as_deref(), &model).ok())
                                .map(|switch| switch.model)
                                .filter(|model| running.as_ref() != Some(model))
                            {
                                let response = connection.send_request(SetSessionConfigOptionRequest::new(remote_id.clone(), key.clone(), to.as_str())).block_task().await?;
                                config_options = serde_json::to_value(response.config_options).map_err(acp_error)?;
                            }
                            if let Some((missing, why)) = missing {
                                let shown = models.shown(&account, &config_options, chat_model.as_deref());
                                let now_on = current_option(&shown, &["model"]).as_str()
                                    .filter(|model| lists_config_choice(&shown, &key, model))
                                    .map(|model| config_choice_name(&shown, &key, model));
                                // Theirs to know, so drawn by default: an aside
                                // with no audience starts hidden.
                                if let Some(now_on) = now_on {
                                    let text = match why {
                                        Some(why) => format!("{why} This chat uses {now_on}."),
                                        None => format!("This account doesn't offer {missing}, so this chat uses {now_on}."),
                                    };
                                    task_database.append(event(json!({
                                        "type":"notice", "sessionId":task_session.id, "seq":0, "at":now(),
                                        "text":text,
                                        "family":"background", "audience":"you"
                                    }))?).await.map_err(acp_error)?;
                                }
                            }
                        }
                        for saved in extra_config_options(&saved_menu["configOptions"]) {
                            let Some(key) = saved["id"].as_str().map(str::to_string) else { continue };
                            let Some(remote) = config_options.as_array().into_iter().flatten().find(|option| option["id"] == key) else { continue };
                            if remote["currentValue"] == saved["currentValue"] { continue; }
                            let Some(desired) = config_option_value(&saved["currentValue"]) else { continue };
                            if remote["type"] == "select" && !desired_is_offered(&config_options, &key, &saved["currentValue"]) { continue }
                            let response = connection.send_request(SetSessionConfigOptionRequest::new(remote_id.clone(), key, desired)).block_task().await?;
                            config_options = serde_json::to_value(response.config_options).map_err(acp_error)?;
                        }
                        // An agent that names no mode leaves the one the user wants.
                        let pinned_mode = modes["currentModeId"]
                            .as_str()
                            .filter(|mode| !mode.is_empty())
                            .map_or(wanted_mode, |mode| mode_table.from_agent(mode))
                            .to_string();
                        task_permissions.set_auto_approve(task_session.auto_approve);
                        let shown = models.shown(&account, &config_options, chat_model.as_deref());
                        let pinned_model = current_option(&shown, &["model"]).as_str().map(|model| model_rows::exact(provider, &model_values(&shown), model));
                        chat_model = pinned_model.clone();
                        let pinned_effort = current_option(&config_options, &["effort", "reasoning_effort", "thought_level", "thinking_effort"]).as_str().map(str::to_string);
                        let pinned_collaboration = current_option(&config_options, &["collaboration_mode"]).as_str().map(str::to_string);
                        task_database
                            .update_session(
                                task_session.id.clone(),
                                SessionPatch {
                                    external_id: Some(Some(remote_id.clone())),
                                    permission_mode: Some(pinned_mode.clone()),
                                    model: Some(pinned_model.clone()),
                                    effort: Some(pinned_effort.clone()),
                                    collaboration_mode: Some(pinned_collaboration.clone()),
                                    ..SessionPatch::default()
                                },
                                None,
                            )
                            .await
                            .map_err(acp_error)?;
                        let menu = menu_with_served_models(
                            provider,
                            &account,
                            chat_model.as_deref(),
                            &modes,
                            &config_options,
                            &served_models,
                            &agent_controls,
                            &task_agent_definitions,
                            &providers,
                        );
                        // Recorded as the normalizer merged it, not as it was
                        // built: an `available_commands_update` that landed
                        // while the session was being set up is in the merge
                        // and in nothing else (bw-rwce.1).
                        let menu = normalizer.lock().await.set_menu(menu);
                        let menu = menu_event(&task_session.id, menu).map_err(acp_error)?;
                        let pinned = event(json!({
                            "type":"session.pinned", "sessionId":task_session.id, "seq":0, "at":now(),
                            "permissionMode":pinned_mode, "autoApprove":task_session.auto_approve,
                            "model":pinned_model,
                            "effort":pinned_effort, "collaborationMode":pinned_collaboration
                        }))?;
                        task_database.append_many(vec![menu, pinned]).await.map_err(acp_error)?;
                        if !mid_turn {
                            ready_reconcile().await.map_err(acp_error)?;
                        }
                        tracing::info!(provider, setup_ms, initialized_ms, session_ms, ready_ms = launch_time.elapsed().as_millis() as u64, "ACP launch");
                        if let Some(ready) = ready.lock().await.take() {
                            let _ = ready.send(Ok(remote_id.clone()));
                        }
                        // The connection ends with the agent, as it does with
                        // an agent that speaks for itself.
                        if let Some(adapter) = adapter {
                            connection.spawn(async move {
                                super::super::liveness::agent_ended(adapter).await;
                                Err(agent_client_protocol::Error::new(-32603, "The agent's process exited"))
                            })?;
                        }
                        // A message the running turn did not take, to send as
                        // the next prompt before anything else.
                        let mut handed_back: Option<Control> = None;
                        while let Some(control) = match handed_back.take() {
                            Some(control) => Some(control),
                            None => receiver.recv().await,
                        } {
                            match control {
                                Control::Prompt { content, command, reply } => {
                                    let (generation, request_lease) = {
                                        // A turn is never seen open without its request.
                                        let mut normalizer = normalizer.lock().await;
                                        let generation = normalizer.begin_prompt();
                                        (generation, super::super::status::RequestLease::new(in_flight.clone(), generation))
                                    };
                                    let prompt_connection = connection.clone();
                                    let database = task_database.clone();
                                    let local_id = task_session.id.clone();
                                    let remote_id = remote_id.clone();
                                    let normalizer = normalizer.clone();
                                    let prompt_reconcile = task_reconcile.clone();
                                    let chat_model = task_session.model.clone();
                                    let signed_in = signed_in.clone();
                                    let unsent = unsent.clone();
                                    let over = over.clone();
                                    let spawned = connection.spawn(async move {
                                        let _request_lease = request_lease;
                                        let result = prompt_connection
                                            .send_request(PromptRequest::new(remote_id.clone(), content))
                                            .block_task()
                                            .await;
                                        if over.load(Ordering::Acquire) {
                                            std::future::pending::<()>().await;
                                        }
                                        let events = match result {
                                            Ok(response) => {
                                                let raw = serde_json::to_value(response).map_err(acp_error)?;
                                                // The turn may go on in a later
                                                // prompt (`Steer::SecondPrompt`).
                                                let ended = {
                                                    let mut normalizer = normalizer.lock().await;
                                                    normalizer.owns_prompt(generation).then(|| normalizer.turn_failure(provider, &raw))
                                                };
                                                let failure = match ended {
                                                    Some(told) => cli.after_turn(&signed_in, chat_model.as_deref(), told).await,
                                                    None => None,
                                                };
                                                let mut normalizer = normalizer.lock().await;
                                                if !normalizer.owns_prompt(generation) {
                                                    normalizer.prompt_usage(&local_id, provider, &raw)
                                                } else {
                                                    normalizer.prompt_answered(&local_id, provider, &raw, failure)
                                                }
                                            }
                                            // The error whole — code, message
                                            // and data — rather than the
                                            // sentence `Display` makes of it.
                                            // Stringifying here is what left
                                            // every reader downstream matching
                                            // English to get the meaning back
                                            // (bw-d516).
                                            Err(error) => {
                                                let gone = remote_session_is_gone(provider, &error, &remote_id.to_string());
                                                if let Some(command) = command.filter(|_| gone) {
                                                    if normalizer.lock().await.owns_prompt(generation)
                                                        && unsent.send(Ok(json!({"unsent":command.fields}))).is_ok()
                                                    {
                                                        // The agent that takes this one's place
                                                        // goes on with the turn. It is open until
                                                        // this connection ends.
                                                        std::future::pending::<()>().await;
                                                    }
                                                }
                                                let failure = serde_json::to_value(&error)
                                                    .unwrap_or_else(|_| json!({
                                                        "code": i32::from(error.code),
                                                        "message": error.to_string(),
                                                    }));
                                                let mut normalizer = normalizer.lock().await;
                                                if normalizer.owns_prompt(generation) {
                                                    normalizer.fail_turn(&local_id, provider, &failure)
                                                } else {
                                                    Vec::new()
                                                }
                                            }
                                        };
                                        let (events, _) = withhold_standing(events);
                                        if !events.is_empty() {
                                            database.append_many(events).await.map_err(acp_error)?;
                                        }
                                        prompt_reconcile().await.map_err(acp_error)?;
                                        Ok(())
                                    });
                                    let answer = spawned
                                        .map(|_| json!({"ok":true,"accepted":true}))
                                        .map_err(|error| error.to_string());
                                    let _ = reply.send(answer);
                                }
                                Control::StopAll { whole, reply } => {
                                    let result = if whole {
                                        connection
                                            .send_request(UntypedMessage::new(
                                                "_atelier/session/stop-all",
                                                json!({"sessionId":remote_id}),
                                            )?)
                                            .block_task()
                                            .await
                                            .map_err(|error| error.to_string())
                                    } else {
                                        connection
                                            .send_notification(CancelNotification::new(remote_id.clone()))
                                            .map(|_| json!({"ok":true}))
                                            .map_err(|error| error.to_string())
                                    };
                                    let _ = reply.send(result);
                                }
                                Control::Cancel { reply } => {
                                    // This owns the connection's end; it never depends on
                                    // the outstanding prompt responding to cancellation,
                                    // and waits for an agent only as long as `let_go` does.
                                    // Dropping the ACP connection cancels its tasks and
                                    // terminates its owned process group. Resume already
                                    // attaches a fresh connection to this saved session.
                                    closing.store(true, Ordering::Release);
                                    over.store(true, Ordering::Release);
                                    *stop_reply.lock().await = Some(reply);
                                    let _ = connection.send_notification(
                                        CancelNotification::new(remote_id.clone()),
                                    );
                                    if commands_outlive_it {
                                        let_go(&connection, &remote_id.to_string()).await;
                                    }
                                    break;
                                }
                                Control::Interrupt { reply } => {
                                    // The agent answers the open
                                    // `session/prompt` with `cancelled`, the
                                    // turn settles as any other does, and the
                                    // same connection takes the next prompt.
                                    let sent = connection
                                        .send_notification(CancelNotification::new(remote_id.clone()))
                                        .map(|_| json!({"ok":true}))
                                        .map_err(|error| error.to_string());
                                    let _ = reply.send(sent);
                                }
                                Control::Steer { method, content, reply } => {
                                    normalizer.lock().await.begin_steer();
                                    // The turn can end while the message is on
                                    // its way. An agent that would begin another
                                    // for it, with no request whose answer ends
                                    // it or says why it failed, is asked to hand
                                    // the message back instead.
                                    let answer = connection
                                        .send_request(UntypedMessage::new(method, json!({
                                            "sessionId":remote_id, "prompt":content,
                                            "_meta":{"steering":{"idleBehavior":"promptRequired"}}
                                        }))?)
                                        .block_task()
                                        .await;
                                    if answer.as_ref().is_ok_and(|response| response["outcome"] == "promptRequired") {
                                        handed_back = Some(Control::Prompt { content, command: None, reply });
                                        continue;
                                    }
                                    let result = answer
                                        .map(|response| json!({"ok":true,"response":response}))
                                        .map_err(|error| error.to_string());
                                    let _ = reply.send(result);
                                }
                                Control::StopMain { reply } => {
                                    let result = connection
                                        .send_request(UntypedMessage::new(
                                            "_atelier/session/stop-main",
                                            json!({"sessionId":remote_id}),
                                        )?)
                                        .block_task()
                                        .await
                                        .map_err(|error| error.to_string());
                                    let _ = reply.send(result);
                                }
                                Control::Subagent { action, agent_id, reply } => {
                                    let result = connection
                                        .send_request(UntypedMessage::new(
                                            "_atelier/session/subagent-control",
                                            json!({
                                                "sessionId":remote_id,
                                                "agentId":agent_id,
                                                "action":action,
                                            }),
                                        )?)
                                        .block_task()
                                        .await
                                        .map_err(|error| error.to_string());
                                    let _ = reply.send(result);
                                }
                                Control::CancelSubagents { conversations, reply } => {
                                    let sent = conversations.into_iter().try_for_each(|conversation| {
                                        connection.send_notification(CancelNotification::new(conversation)).map(|_| ())
                                    });
                                    let _ = reply.send(sent.map(|_| json!({"ok":true})).map_err(|error| error.to_string()));
                                }
                                Control::Mode { value, selected, reply } => {
                                    let result = if offers_mode(&modes, &value) {
                                        connection
                                            .send_request(SetSessionModeRequest::new(remote_id.clone(), value))
                                            .block_task()
                                            .await
                                            .map_err(|error| error.to_string())
                                            .map(|_| ())
                                    } else {
                                        Err(mode_not_offered(cli, &selected))
                                    };
                                    let result = match result {
                                        Ok(_) => {
                                            task_database.append(serde_json::from_value(json!({
                                                "type":"session.pinned", "sessionId":task_session.id,
                                                "seq":0, "at":now(), "permissionMode":selected,
                                                "model":Value::Null, "effort":Value::Null,
                                                "collaborationMode":Value::Null
                                            })).map_err(acp_error)?).await.map_err(acp_error)?;
                                            Ok(json!({"ok":true}))
                                        }
                                        Err(error) => Err(error),
                                    };
                                    let _ = reply.send(result);
                                }
                                Control::Config { target, value, reply } => {
                                    let wanted = value.as_str().filter(|_| matches!(&target, ConfigTarget::Model));
                                    let mut option_value = config_option_value(&value);
                                    if let Some(wanted) = wanted {
                                        let switch = match models.switch(&account, chat_model.as_deref(), wanted) {
                                            Ok(switch) => switch,
                                            Err(why) => {
                                                let _ = reply.send(Err(why));
                                                continue;
                                            }
                                        };
                                        if let Some((option, first)) = switch.first {
                                            let Some(key) = config_option_id(&config_options, &ConfigTarget::Exact(option.into())) else {
                                                let _ = reply.send(Err("This chat's agent cannot change to that model.".into()));
                                                continue;
                                            };
                                            let response = connection
                                                .send_request(SetSessionConfigOptionRequest::new(remote_id.clone(), key, first))
                                                .block_task()
                                                .await;
                                            match response {
                                                Ok(response) => {
                                                    config_options = serde_json::to_value(response.config_options).map_err(acp_error)?;
                                                    chat_model = Some(wanted.to_string());
                                                    normalizer.lock().await.set_menu(menu_with_served_models(
                                                        provider,
                                                        &account,
                                                        chat_model.as_deref(),
                                                        &modes,
                                                        &config_options,
                                                        &served_models,
                                                        &agent_controls,
                                                        &task_agent_definitions,
                                                        &providers,
                                                    ));
                                                }
                                                Err(error) => {
                                                    let _ = reply.send(Err(error.to_string()));
                                                    continue;
                                                }
                                            }
                                        }
                                        option_value = Some(switch.model.as_str().into());
                                    }
                                    let Some(option_value) = option_value else {
                                        let _ = reply.send(Err("a session config value must be a boolean or string".into()));
                                        continue;
                                    };
                                    let Some(key) = config_option_id(&config_options, &target) else {
                                        let _ = reply.send(Err("the agent no longer advertises that session option".into()));
                                        continue;
                                    };
                                    let result = connection
                                        .send_request(SetSessionConfigOptionRequest::new(remote_id.clone(), key, option_value))
                                        .block_task()
                                        .await;
                                    let result = match result {
                                        Ok(response) => {
                                            config_options = serde_json::to_value(response.config_options).map_err(acp_error)?;
                                            if let Some(wanted) = wanted {
                                                chat_model = Some(wanted.to_string());
                                            }
                                            let menu = menu_with_served_models(
                                                provider,
                                                &account,
                                                chat_model.as_deref(),
                                                &modes,
                                                &config_options,
                                                &served_models,
                                                &agent_controls,
                                                &task_agent_definitions,
                                                &providers,
                                            );
                                            let menu = normalizer.lock().await.set_menu(menu);
                                            task_database.append(menu_event(
                                                &task_session.id,
                                                menu.clone(),
                                            ).map_err(acp_error)?).await.map_err(acp_error)?;
                                            let selected_options = menu["configOptions"].as_array().into_iter().flatten().map(|option| json!({
                                                "id":option["id"], "currentValue":option["currentValue"]
                                            })).collect::<Vec<_>>();
                                            task_database.append(serde_json::from_value(json!({
                                                "type":"session.pinned", "sessionId":task_session.id,
                                                "seq":0, "at":now(), "permissionMode":Value::Null,
                                                "model":exact_current_model(provider, &menu), "effort":menu["currentEffort"],
                                                "collaborationMode":menu["currentCollaborationMode"],
                                                "configOptions":selected_options
                                            })).map_err(acp_error)?).await.map_err(acp_error)?;
                                            Ok(json!({"ok":true,"configOptions":config_options}))
                                        }
                                        Err(error) => Err(error.to_string()),
                                    };
                                    let _ = reply.send(result);
                                }
                                Control::WindowNow { reply } => {
                                    let result = connection
                                        .send_request(UntypedMessage::new(
                                            "_atelier/session/context-breakdown",
                                            json!({"sessionId":&remote_id}),
                                        )?)
                                        .block_task()
                                        .await
                                        .map_err(|error| error.to_string());
                                    let _ = reply.send(result);
                                }
                                Control::Close { reply } => {
                                    closing.store(true, Ordering::Release);
                                    let result = if supports_close {
                                        connection
                                            .send_request(CloseSessionRequest::new(remote_id.clone()))
                                            .block_task()
                                            .await
                                            .map(|_| json!({"ok":true,"closed":true}))
                                            .map_err(|error| error.to_string())
                                    } else {
                                        connection
                                            .send_notification(CancelNotification::new(remote_id.clone()))
                                            .map(|_| json!({"ok":true,"closed":false}))
                                            .map_err(|error| error.to_string())
                                    };
                                    *close_reply.lock().await = Some((reply, result));
                                    break;
                                }
                                Control::Disconnect { reply } => {
                                    // Account switching replaces only the
                                    // local authenticated process. The remote
                                    // conversation stays available if the
                                    // person later switches back.
                                    closing.store(true, Ordering::Release);
                                    over.store(true, Ordering::Release);
                                    *close_reply.lock().await = Some((reply, Ok(json!({"ok":true}))));
                                    if commands_outlive_it {
                                        let_go(&connection, &remote_id.to_string()).await;
                                    }
                                    break;
                                }
                            }
                        }
                        io.shutdown().await;
                        Ok(())
                    }
                })
                .await;
            if let Some((reply, result)) = close_reply.lock().await.take() {
                let _ = reply.send(result);
                return;
            }
            // The connection and all its notification/prompt tasks have finished.
            // Persist the ending last, so no late result can overwrite it.
            if let Some(reply) = stop_reply.lock().await.take() {
                let (events, _) = withhold_standing(stopped_normalizer.lock().await.finish_turn(
                    &stopped_session.id, provider, &json!({"stopReason":"cancelled"}),
                ));
                let result = stopped_database.append_many(events).await
                    .map(|_| json!({"ok":true,"detached":true}));
                let _ = reply.send(result);
                let _ = ended_send.send(Ok(json!({"detached":true})));
                return;
            }
            // Read before it is stringified: `Display` for an ACP error prints
            // the message and drops the code, and -32000 is the difference
            // between "this is broken" and "sign in" (bw-t26l.20).
            let failure = result.as_ref().err().map(|error| transport_failure(provider, error));
            if let Some(ready) = ready.lock().await.take() {
                let _ = ready.send(Err(failure.unwrap_or_else(|| {
                    ("ACP adapter stopped during initialization".into(), None)
                })));
            } else if !stopped_closing.load(Ordering::Acquire) {
                let (message, failure) = failure
                    .unwrap_or_else(|| ("ACP adapter stopped unexpectedly".into(), None));
                let mut settled = stopped_normalizer.lock().await.finish_turn(
                    &stopped_session.id, provider, &json!({"stopReason":"cancelled"}),
                );
                // Cleanup is shared with Stop; the transport failure supplies
                // the terminal state instead of finish_turn's ordinary Ready.
                settled.pop();
                let _ = stopped_database.append_many(settled).await;
                record_failure(&stopped_database, &stopped_session, &message, failure).await;
                let _ = ended_send.send(Err(message));
            };
        })));
        let initialized = initialized
            .await
            .map_err(|_| ("ACP adapter stopped during initialization".to_string(), None))
            .and_then(|result| result);
        if let Err((message, failure)) = initialized {
            let sign_in = failure.as_ref().is_some_and(|failure| failure.kind == Kind::SignIn);
            record_failure(&database, &session, &message, failure).await;
            return Err(Refusal { message, sign_in });
        }
        let session = database
            .get_session(session.id.clone())
            .await?
            .unwrap_or(session);
        Ok(Self {
            // A conversation this connection begins already has the current
            // guidance: every adapter is handed it as the session policy it
            // starts on. Only a conversation picked up again holds guidance
            // from an earlier connection that this has to supersede. Sending
            // it into a new one as well spent its length a second time, and
            // made it the first thing the provider read as the user's
            // words, which is what it named the chat after (bw-8yln.1).
            pending_guidance,
            shared_library,
            provider,
            database,
            session,
            controls,
            ended,
            permissions,
            elicitations,
            carries,
            normalizer: driver_normalizer,
            reconcile,
            in_flight: driver_in_flight,
            _connection: connection,
        })
    }

    async fn control(&self, make: impl FnOnce(Reply) -> Control) -> Result<Value, String> {
        let (reply, receive) = oneshot::channel();
        self.hand_over(make(reply), receive).await
    }

    async fn hand_over(&self, control: Control, receive: oneshot::Receiver<Result<Value, String>>) -> Result<Value, String> {
        self.controls
            .send(control)
            .map_err(|_| "ACP adapter stopped".to_string())?;
        receive
            .await
            .map_err(|_| "ACP adapter stopped before replying".to_string())?
    }

    /// Say something in the turn that is running.
    async fn steer(&self, content: Vec<ContentBlock>) -> Result<Value, String> {
        let (reply, receive) = oneshot::channel();
        self.hand_over(steering(self.provider, content, reply)?, receive).await
    }

    /// What the chats, skills, diffs and tasks a message names are, looked up
    /// now (`references.rs`). Chats come from this app's own store; diffs from
    /// git in the chat's own checkout.
    ///
    /// `from` is who sent it, when not the user. A notice of Atelier's own may
    /// quote `@merge`, such as in a task's title, without anyone asking for a
    /// merge; only the user's words and requests passed on to the chat do.
    async fn references_block(&self, text: &str, from: &Value) -> Option<String> {
        use crate::workbench::references::{self, Kind, Looked};
        let mut found = references::find(text);
        if from.is_object() && from["asks"] != true {
            found.retain(|reference| reference.kind != Kind::Merge);
        }
        if found.iter().all(|reference| reference.run) {
            return None;
        }
        let mut looked = Looked::default();
        for id in references::wanted(&found, Kind::Chat) {
            let (chat_id, item_id) = references::chat_parts(&id);
            if let Some(item_id) = item_id {
                let item = self.database.linked_item(chat_id.to_string(), item_id.to_string()).await.ok().flatten();
                looked.items.push((id.clone(), item));
            }
            if looked.chats.iter().any(|(known, _)| known == chat_id) {
                continue;
            }
            let chat = self.database.get_session(chat_id.to_string()).await.ok().flatten().map(|session| {
                (crate::workbench::chat_name::name_session(&session), session.provider.clone())
            });
            looked.chats.push((chat_id.to_string(), chat));
        }
        for id in references::wanted(&found, Kind::Diff) {
            let file = match references::DiffRef::parse(&id) {
                Some(diff) => {
                    crate::routes::git::file_patch(std::path::Path::new(&self.session.cwd), diff.commit.as_deref(), &diff.path)
                        .await
                }
                None => None,
            };
            looked.diffs.push((id, file));
        }
        for id in references::wanted(&found, Kind::Task) {
            let Some(number) = references::task_number(&id) else { continue };
            let project = self.session.project_id.clone();
            let task = self
                .database
                .read_tasks(move |store| {
                    Ok(crate::workbench::tasks::get(store.connection(), &project, number)?
                        .map(|row| crate::workbench::tasks::to_json(store, &row)))
                })
                .await
                .ok()
                .flatten();
            looked.tasks.push((id, task));
        }
        let new_task = found.iter().any(|reference| reference.kind == Kind::Task && reference.id.is_empty() && !reference.run);
        for id in references::wanted(&found, Kind::Grid) {
            use crate::workbench::grids;
            let Some(selection) = grids::Selection::parse(&id) else {
                looked.grids.push((id.clone(), grids::describe(&id, None, &Default::default(), new_task)));
                continue;
            };
            let project = self.session.project_id.clone();
            let loaded = self
                .database
                .read_tasks(move |store| grids::load(store.connection(), &project, &selection.slug))
                .await
                .ok()
                .flatten();
            // Staleness is read in the project's folder.
            let mut prints = grids::Prints::new();
            if let Some(grid) = loaded.as_ref().filter(|grid| grid.grid.status == "approved") {
                let folder = Path::new(&self.session.project_path);
                if let Some(head) = grids::proof::head(folder).await {
                    for (row, paths) in grid.coverage() {
                        if let Some(print) = grids::proof::fingerprint(folder, &head, &paths).await {
                            prints.insert((grid.grid.slug.clone(), row), print);
                        }
                    }
                }
            }
            looked.grids.push((id.clone(), grids::describe(&id, loaded.as_ref(), &prints, new_task)));
        }
        if found.iter().any(|reference| reference.kind == Kind::Audit && !reference.run) {
            looked.audit_slugs = references::audit_slugs(text);
        }
        // Where tasks are off `@merge` is plain words (`references::block`).
        if !self.shared_library.tasks_off && found.iter().any(|reference| reference.kind == Kind::Merge && !reference.run) {
            let session = &self.session;
            looked.merge = Some(
                crate::workbench::merge_request::mentioned(
                    &self.database, &session.id, &session.project_id, Path::new(&session.project_path), Path::new(&session.cwd),
                )
                .await,
            );
        }
        references::block(&found, &looked, &self.shared_library)
    }

    async fn run(&mut self, command: &Command) -> Result<Value, String> {
        match command.kind {
            CommandKind::PromptSend => {
                let typed = command.at("text").as_str().unwrap_or_default();
                let skill_command = self.shared_library.command_block(typed)?;
                let native_command = skill_command.is_none() && slash_name(typed).is_some();
                if skill_command.is_none() {
                    validate_offered_command(&self.database, &self.session.id, typed).await?;
                }
                let mut content =
                    prompt_content(command, Carries::unpacked(self.carries.load(Ordering::SeqCst)))?;
                // What Atelier adds goes after everything the user sent, as
                // blocks of its own, whether the message went as one text or as
                // parts around attachments (bw-mi3s.2). A native command stays
                // the one text block its adapter recognizes.
                if let Some(block) = skill_command {
                    content.push(ContentBlock::Text(TextContent::new(block)));
                }
                if !native_command {
                    if let Some(block) = self.references_block(typed, command.at("from")).await {
                        content.push(ContentBlock::Text(TextContent::new(block)));
                    }
                    if let Some(block) = team_notes_block(command) {
                        content.push(ContentBlock::Text(TextContent::new(block)));
                    }
                    // The page the user wrote the message on. A part of the
                    // message, so it waits in the queue together with it.
                    for page in command.at("parts").as_array().into_iter().flatten().filter(|part| part["type"] == "page") {
                        if let Some(text) = page["text"].as_str() {
                            content.push(ContentBlock::Text(TextContent::new(added_by_atelier(PAGE, text))));
                        }
                    }
                    // The topic the chat was filed under before its first
                    // turn (`ledger::give_topic`), already one ledger block.
                    if let Some(block) = command.fields.get("ledgerFiling").and_then(Value::as_str).filter(|b| !b.is_empty()) {
                        content.push(ContentBlock::Text(TextContent::new(block.to_owned())));
                    }
                }
                // Native slash commands must remain the leading (and only
                // textual) command block for adapters to recognize them.
                // Keep guidance pending until a normal/shared-skill turn.
                if let Some(guidance) = self.pending_guidance.as_ref().filter(|_| !native_command) {
                    content.insert(0, ContentBlock::Text(TextContent::new(added_by_atelier(
                        GUIDANCE,
                        &format!("The user-configured shared guidance for this connection follows. It replaces earlier shared-library instructions, skill catalogs, and output-style selections in this conversation. Do not carry forward removed guidance or infer the current style from earlier responses. Provider safety rules and explicit user requests still apply.\n\n{guidance}"),
                    ))));
                }
                let past = if native_command { None } else { self.database.saved_account_handoff(self.session.id.clone()).await? };
                if let Some(context) = past.as_deref().filter(|context| !context.is_empty()) {
                    content.insert(0, ContentBlock::Text(TextContent::new(handoff::block(&self.session.id, context))));
                }
                let images = command
                    .fields
                    .get("images")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let accepted = self.submit_user_turn(
                    super::super::registry::message_id(command),
                    command.at("text").as_str().unwrap_or_default(),
                    images,
                    content,
                    command.fields.get("from"),
                    command.at("writtenAt").as_i64(),
                    Some(command),
                )
                .await?;
                if !native_command { self.pending_guidance = None; }
                if past.is_some() {
                    self.database.clear_account_handoff(self.session.id.clone()).await?;
                }
                Ok(accepted)
            }
            CommandKind::AskAnswer => {
                let id = command.at("askId").as_str().unwrap_or_default();
                let option = command.at("optionId").as_str().unwrap_or_default();
                if self.permissions.is_pending(id).await {
                    self.permissions.answer(id, option).await?;
                } else if self.elicitations.is_pending(id).await {
                    self.elicitations
                        .answer(
                            id,
                            json!({"action":if option=="accept"{"accept"}else{"decline"}}),
                        )
                        .await?;
                } else {
                    return Err(format!("request {id} is no longer pending"));
                }
                Ok(json!({"ok":true}))
            }
            CommandKind::QuestionAnswer => {
                let id = command.at("requestId").as_str().unwrap_or_default();
                // The agent stopped waiting for this answer. The registry sends
                // it as a message instead.
                if !self.elicitations.is_pending(id).await {
                    return Ok(json!({"ok":false,"pending":false}));
                }
                let (schema, form) = self.elicitations.question_form(id).await?;
                let answers = command
                    .fields
                    .get("response")
                    .and_then(|response| response["answers"].as_array())
                    .cloned()
                    .unwrap_or_default();
                let content = question_answer_content(&with_choices_written(&schema, &answers), &form);
                let in_transcript = self
                    .elicitations
                    .answer(
                        id,
                        json!({"action":"accept","content":content,"answers":answers}),
                    )
                    .await?;
                // Answered once the transcript says so, so a second answer
                // finds it closed. An agent that ended first did not get it.
                Ok(match in_transcript.await {
                    Ok(()) => json!({"ok":true}),
                    Err(_) => json!({"ok":false,"pending":false}),
                })
            }
            CommandKind::PlanRespond => {
                let id = command.at("proposalId").as_str().unwrap_or_default();
                let answer = PlanAnswer::of(command)?;
                // Release the adapter's blocked permission request before sending
                // any steering notification. Waiting for steering first deadlocks
                // adapters that serialize requests behind the plan response.
                self.permissions
                    .answer_plan(id, answer.action(), answer.feedback().map(str::to_owned))
                    .await?;
                if let PlanAnswer::Changes(feedback) = answer {
                    let revise = format!("Revise the plan with this feedback: {feedback}");
                    self.steer(vec![ContentBlock::Text(TextContent::new(revise))])
                        .await
                        .map_err(|why| format!("The plan was sent back, but your changes did not reach the agent: {why}"))?;
                }
                Ok(json!({"ok":true}))
            }
            // The spec has a pending question answered as cancelled when its
            // turn is, so the two brokers go first, exactly as for Stop.
            CommandKind::SessionInterrupt => {
                if command.at("stop").as_bool()==Some(true) {
                    self.normalizer.lock().await.halt();
                }
                self.permissions.cancel_all().await;
                self.elicitations.cancel_all().await;
                self.control(|reply| Control::Interrupt { reply }).await
            }
            CommandKind::SessionStopMain => {
                controls_of(self.provider)?.stop_main.or_refuse()?;
                self.control(|reply| Control::StopMain { reply }).await
            }
            CommandKind::SessionStop => {
                self.stop_everything().await?;
                if let Some(message_id) = command
                    .fields
                    .get("retractMessageId")
                    .and_then(Value::as_str)
                {
                    self.database
                        .append(
                            serde_json::from_value(json!({
                                "type":"message.retracted", "sessionId":self.session.id,
                                "seq":0, "at":now(), "messageId":message_id
                            }))
                            .map_err(|error| error.to_string())?,
                        )
                        .await?;
                }
                Ok(json!({"ok":true}))
            }
            CommandKind::SessionAutoApprove => {
                let on = command
                    .at("on")
                    .as_bool()
                    .ok_or_else(|| "on must be true or false".to_string())?;
                // The bit the question-answering path reads moves with the
                // pin, so enabling it mid-turn takes effect on the next
                // question, whatever mode the chat is in.
                self.permissions.set_auto_approve(on);
                self.database
                    .append(
                        serde_json::from_value(json!({
                            "type":"session.pinned", "sessionId":self.session.id,
                            "seq":0, "at":now(), "autoApprove":on,
                            "permissionMode":Value::Null, "model":Value::Null,
                            "effort":Value::Null, "collaborationMode":Value::Null
                        }))
                        .map_err(|error| error.to_string())?,
                    )
                    .await?;
                Ok(json!({"ok":true}))
            }
            CommandKind::SessionMode => {
                let selected = command.at("mode").as_str().unwrap_or_default().to_string();
                let value = modes_of(self.provider).to_agent(&selected).to_string();
                self.control(|reply| Control::Mode { value, selected, reply })
                    .await
            }
            CommandKind::SessionModel => {
                let value = command.at("model").clone();
                self.control(|reply| Control::Config {
                    target: ConfigTarget::Model,
                    value,
                    reply,
                })
                .await
            }
            CommandKind::SessionEffort => {
                let value = command.at("effort").clone();
                self.control(|reply| Control::Config {
                    target: ConfigTarget::Effort,
                    value,
                    reply,
                })
                .await
            }
            CommandKind::SessionCollaborationMode => {
                let value = command.at("mode").clone();
                self.control(|reply| Control::Config {
                    target: ConfigTarget::Collaboration,
                    value,
                    reply,
                })
                .await
            }
            CommandKind::SessionConfigOption => {
                let key = command.at("configId")
                    .as_str()
                    .filter(|key| !key.is_empty())
                    .ok_or_else(|| "configId is required".to_string())?
                    .to_string();
                let value = command
                    .fields
                    .get("value")
                    .cloned()
                    .ok_or_else(|| "value is required".to_string())?;
                self.control(|reply| Control::Config {
                    target: ConfigTarget::Exact(key),
                    value,
                    reply,
                })
                .await
            }
            CommandKind::AgentStop | CommandKind::AgentPark => {
                let agent_id = command.at("agentId").as_str().unwrap_or_default();
                if agent_id.is_empty() {
                    return Err("agentId is required".into());
                }
                let how = controls_of(self.provider)?.stop_subagent.or_refuse()?;
                if matches!(how, StopSubagent::Cancel) {
                    if matches!(command.kind, CommandKind::AgentPark) {
                        return Err("This subagent could not be moved to the background.".into());
                    }
                    let result = self.cancel_subagent(agent_id).await?;
                    self.cancel_stalled_turn();
                    return Ok(result);
                }
                let (action, state) = match command.kind {
                    CommandKind::AgentStop => ("stop", "stopped"),
                    CommandKind::AgentPark => ("park", "parked"),
                    _ => unreachable!(),
                };
                let result = self
                    .control(|reply| Control::Subagent {
                        action: action.to_string(),
                        agent_id: agent_id.to_string(),
                        reply,
                    })
                    .await?;
                // The agent answers a background request with whether it actually
                // moved the work; `parked: false` means it has no live background
                // task for this subagent. Recording the state anyway showed
                // "background" for a subagent still running in the foreground
                // (bw-t26l.20).
                if result["parked"] == Value::Bool(false) {
                    return Err("This subagent could not be moved to the background.".into());
                }
                self.record_agent_control(agent_id, state).await?;
                if matches!(command.kind, CommandKind::AgentStop) {
                    self.cancel_stalled_turn();
                }
                Ok(result)
            }
            CommandKind::AgentSay => {
                let agent_id = command.at("agentId").as_str().unwrap_or_default();
                let text = command.at("text").as_str().unwrap_or_default();
                if agent_id.is_empty() || text.trim().is_empty() {
                    return Err("agentId and text are required".into());
                }
                // The agent may know its subagent by another id than the row's.
                let known_as = self.normalizer.lock().await.working(self.provider, agent_id).conversations.into_iter().next();
                let known_as = known_as.as_deref().unwrap_or(agent_id);
                let instruction = format!(
                    "A message for your subagent (id {known_as}) from the user. It could not be delivered to the subagent directly, so it was sent to you:\n\n{text}"
                );
                let result = self
                    .submit_user_turn(
                        super::super::registry::message_id(command),
                        &instruction,
                        &[],
                        vec![ContentBlock::Text(TextContent::new(instruction.clone()))],
                        None,
                        None,
                        None,
                    )
                    .await?;
                self.database
                    .append(
                        serde_json::from_value(json!({
                            "type":"agent.relayed", "sessionId":self.session.id,
                            "seq":0, "at":now(), "agentId":agent_id, "text":text
                        }))
                        .map_err(|error| error.to_string())?,
                    )
                    .await?;
                Ok(result)
            }
            CommandKind::SessionClose => {
                self.permissions.cancel_all().await;
                self.elicitations.cancel_all().await;
                Ok(json!({"ok":true}))
            }
            _ => Err("command is not supported by the ACP transport".into()),
        }
    }
}

/// The notes about the project's other chats queued for this chat while it
/// was between turns (`WorkbenchRegistry::note`), as one block.
fn team_notes_block(command: &Command) -> Option<String> {
    let notes: Vec<&str> = command.fields.get("teamNotes")?.as_array()?.iter().filter_map(Value::as_str).collect();
    if notes.is_empty() {
        return None;
    }
    Some(added_by_atelier(
        crate::workbench::metadata::TEAM_NOTES,
        &format!("While you were between turns, Atelier noted about the other chats of this project:\n\n- {}", notes.join("\n- ")),
    ))
}

impl ProviderDriver for AcpDriver {
    fn prepare_reload(&self) {
        // Steering goes in after the current tool call. The tool may itself
        // be the reload command, so never wait for it to finish here.
        let (reply, _) = oneshot::channel();
        let content = vec![ContentBlock::Text(TextContent::new(
            "Atelier will reload your guidance and tools. Finish the current action and end this turn now. Atelier will resume unfinished work automatically.",
        ))];
        if let Ok(steering) = steering(self.provider, content, reply) {
            let _ = self.controls.send(steering);
        }
    }

    fn reconciler(&self) -> Option<super::super::status::Reconciler> {
        Some(self.reconcile.clone())
    }

    fn provider(&self) -> &'static str {
        self.provider
    }

    fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
        Box::pin(async move { self.run(command).await })
    }

    fn next<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async move {
            self.ended.recv().await.unwrap_or_else(|| Err("ACP adapter stopped unexpectedly".into()))
        })
    }

    fn window_now<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async move {
            let ContextBreakdown::Asked(read) = controls_of(self.provider)?.context_breakdown.or_refuse()? else { return Ok(Value::Null) };
            let said = self.control(|reply| Control::WindowNow { reply }).await?;
            Ok(read(&said).unwrap_or_default())
        })
    }

    fn close<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async move { self.control(|reply| Control::Close { reply }).await })
    }

    fn retire<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async move { self.control(|reply| Control::Disconnect { reply }).await })
    }
}

/// How long an adapter that turned this app away is left alone.
///
/// Starting an adapter to be told "Authentication required" costs what starting
/// one that answers costs, and an account that is not signed in says it to
/// every endpoint, not one. The refusal is therefore worth remembering across
/// endpoints: the chat list learns it first, on a timer, and the transcript
/// that opens a moment later would otherwise pay for the same discovery again.
///
/// Per account, because another account can be signed in. Short, and only for
/// the CLI build that refused: an update can be what ends the refusal, and the
/// new build's models are asked for at once.
/// A refusal that was really about one chat sends the
/// next minute's asks down the compatibility readers, which read the same
/// records and produce the same transcripts — a slower way to be right
/// (bw-t26l.20).
const ADAPTER_REFUSED_FOR: std::time::Duration = std::time::Duration::from_secs(60);

/// When each account refused, and the CLI build that did, by provider and
/// account id.
type Refusals = HashMap<(String, String), (std::time::Instant, Option<String>)>;

fn adapter_refusals() -> &'static Mutex<Refusals> {
    static REFUSALS: std::sync::OnceLock<Mutex<Refusals>> = std::sync::OnceLock::new();
    REFUSALS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn account_of(provider: &str, profile: Option<&str>) -> (String, String) {
    (provider.to_string(), profile.unwrap_or(super::super::profiles::SYSTEM).to_string())
}

/// Whether the adapter turned this account away a moment ago, whichever
/// endpoint found out.
pub async fn adapter_refused_recently(provider: &str, profile: Option<&str>) -> bool {
    build_refused_recently(provider, profile, super::super::provider_build::current(provider)).await
}

async fn build_refused_recently(provider: &str, profile: Option<&str>, installed: Option<String>) -> bool {
    adapter_refusals()
        .lock()
        .await
        .get(&account_of(provider, profile))
        .is_some_and(|(refused, build)| refused.elapsed() < ADAPTER_REFUSED_FOR && *build == installed)
}

/// Whether a failed request means the adapter would refuse the next one too.
/// One that only lacks the method asked for still answers every other.
pub fn is_refusal<T>(answered: &Result<T, String>) -> bool {
    answered.as_ref().is_err_and(|error| !error.contains(NOT_ADVERTISED))
}

/// Write down what an adapter just did, so the next endpoint need not find out.
pub async fn note_adapter_answer(provider: &str, profile: Option<&str>, refused: bool) {
    let build = super::super::provider_build::current(provider);
    let mut refusals = adapter_refusals().lock().await;
    if refused {
        refusals.insert(account_of(provider, profile), (std::time::Instant::now(), build));
    } else {
        refusals.remove(&account_of(provider, profile));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Which models a provider offers depends on the account, so a chat on a
    /// model its account does not list moves to one it does (bw-0a00g.1).
    #[test]
    fn a_model_the_account_does_not_list_falls_back_to_one_it_does() {
        let options = json!([{
            "id": "model", "category": "model", "type": "select",
            "currentValue": "gpt-6-astra",
            "options": [
                {"value": "default", "name": "Default"},
                {"group": "Recommended", "options": [
                    {"value": "gpt-5.6-terra", "name": "GPT-5.6 Terra"},
                    {"value": "gpt-5.5", "name": ""}
                ]}
            ]
        }]);

        // The value it holds is not a listed choice.
        assert!(offers_config_value(&options, "model", "gpt-6-astra"));
        assert!(!lists_config_choice(&options, "model", "gpt-6-astra"));
        assert!(lists_config_choice(&options, "model", "gpt-5.6-terra"));
        assert!(lists_config_choice(&options, "model", "default"));

        // The provider's recommended entry where it lists one, as the star.
        assert_eq!(fallback_model("codex", &options, "model").as_deref(), Some("default"));
        let named = json!([{"id": "model", "options": [{"value": "gpt-5.6-terra"}, {"value": "gpt-5.5"}]}]);
        assert_eq!(fallback_model("codex", &named, "model").as_deref(), Some("gpt-5.6-terra"));
        assert_eq!(config_choice_name(&options, "model", "gpt-5.6-terra"), "GPT-5.6 Terra");
        assert_eq!(config_choice_name(&options, "model", "gpt-5.5"), "gpt-5.5");

        // A list containing only the default entry falls back to it.
        let only_default = json!([{"id": "model", "options": [{"value": "default", "name": "Default"}]}]);
        assert_eq!(fallback_model("codex", &only_default, "model").as_deref(), Some("default"));
        assert_eq!(fallback_model("codex", &json!([]), "model"), None);
    }

    /// The star beside a level says why it cannot be put there, before anybody
    /// tries.
    #[test]
    fn an_effort_the_provider_keeps_for_one_chat_says_so_in_the_menu() {
        let options = json!([{"id": "effort", "category": "thought_level", "options": [
            {"value": "high", "name": "High"}, {"value": "max", "name": "Max"}
        ]}]);
        let efforts = |provider: &str| menu_fields(provider, Path::new(""), None, &json!({}), &options, &json!([]), &json!([]))["efforts"].clone();
        let claude = efforts("claude");
        assert!(claude[0].get("cannotBeDefault").is_none(), "{claude}");
        assert_eq!(claude[1]["cannotBeDefault"], "Claude supports Max for the current session only; it cannot be saved as the system default");
        assert!(efforts("codex")[1].get("cannotBeDefault").is_none());
    }

    /// The condition is the protocol's, so every provider recovers from it.
    ///
    /// This used to ask the provider first and only Codex could answer yes, which
    /// is why a Claude chat that went to sleep before its first message was
    /// sent drew the wire's refusal in red instead of sending (bw-m15v.1).
    #[test]
    fn a_forgotten_session_is_read_off_the_protocol_and_not_off_the_provider() {
        let gone = |error: agent_client_protocol::Error| {
            remote_session_is_gone("codex", &error, "a22f34ef-a523-4ad5-a87b-1db7aec91a41")
        };

        // What the bundled claude adapter answers for a session it never
        // wrote down: ACP's own code, whoever asked.
        assert!(gone(agent_client_protocol::Error::resource_not_found(Some(
            "a22f34ef-a523-4ad5-a87b-1db7aec91a41".into()
        ))));
        assert!(gone(agent_client_protocol::Error::resource_not_found(None)));

        // And what a provider that reaches for a plain internal error says
        // instead. It names what it could not find; that is what is read.
        assert!(gone(agent_client_protocol::Error::internal_error().data(
            r#"{"details":"no rollout found for thread id 01abc"}"#
        )));
        assert!(gone(agent_client_protocol::Error::internal_error()
            .data("unknown session a22f34ef-a523-4ad5-a87b-1db7aec91a41")));

        // Everything else is a refusal to be shown, not a session to replace.
        assert!(!gone(agent_client_protocol::Error::auth_required()));
        assert!(!gone(agent_client_protocol::Error::internal_error()));
        assert!(!gone(agent_client_protocol::Error::internal_error()
            .data("the model is overloaded, try again")));
    }

    /// A chat is deleted from its provider first. A provider that already
    /// forgot it (Claude prunes its own transcripts after
    /// `cleanupPeriodDays`) has nothing left to delete: that is a delete
    /// done, not a refusal that keeps the app's copy for good.
    #[test]
    fn a_provider_record_already_gone_counts_as_deleted() {
        let id = "08d617f5-db23-428c-973e-6cea7f9e8671";
        // What the bundled Claude adapter answered, measured.
        let claude = agent_client_protocol::Error::internal_error().data(serde_json::json!({
            "details": format!("Session {id} not found in any project directory")
        }));
        assert!(provider_delete_outcome("claude", Err(claude), id).is_ok());
        assert!(provider_delete_outcome("claude", Err(agent_client_protocol::Error::resource_not_found(None)), id).is_ok());
        assert!(provider_delete_outcome("claude", Ok(serde_json::json!({})), id).is_ok());

        // Anything else still stops the delete, so no provider record is left
        // behind without its chat.
        assert!(provider_delete_outcome("claude", Err(agent_client_protocol::Error::auth_required()), id).is_err());
        assert!(provider_delete_outcome("claude", Err(agent_client_protocol::Error::internal_error()), id).is_err());
    }

    /// A refusal is drawn in the chat, so it is written for the user.
    ///
    /// `Display` for the protocol's error prints the message and then the
    /// whole of `data`, pretty-printed. That is what put `Resource not found:
    /// a22f34ef-...: { "uri": "a22f34ef-..." }` on the screen (bw-m15v.3).
    #[test]
    fn a_refusal_reaches_the_reader_in_words_and_never_as_wire_text() {
        let (said, _) = transport_failure("claude", &agent_client_protocol::Error::resource_not_found(
            Some("a22f34ef-a523-4ad5-a87b-1db7aec91a41".into()),
        ));
        assert!(!said.contains("a22f34ef"), "an id nobody can use: {said}");
        assert!(!said.contains('{'), "structure is not a sentence: {said}");
        assert!(said.contains("could not find this conversation"), "{said}");

        // A provider with more to say puts a sentence in `data`, and that is
        // the one thing there the user is given.
        let (said, _) = transport_failure(
            "claude",
            &agent_client_protocol::Error::internal_error().data("the model is overloaded"),
        );
        assert!(said.contains("the model is overloaded"), "{said}");
        assert!(!said.contains('{'), "{said}");

        // The protocol's library wraps it when it ends one of its tasks.
        let (said, _) = transport_failure(
            "claude",
            &agent_client_protocol::Error::internal_error()
                .data(serde_json::json!({"spawned_at":"src/jsonrpc.rs:1732:39", "data":"Process exited with exit status: 1: no such file"})),
        );
        assert!(said.contains("no such file") && !said.contains("jsonrpc.rs"), "{said}");

        // An object is structure and stays out of it.
        let (said, _) = transport_failure(
            "claude",
            &agent_client_protocol::Error::internal_error()
                .data(serde_json::json!({"errorKind":"rate_limit"})),
        );
        assert!(!said.contains("errorKind"), "{said}");
        assert!(!said.is_empty());
    }

    /// Carrying on somewhere new is said only where something was lost.
    ///
    /// A chat that went to sleep before its first message was ever sent has
    /// nothing above it: telling that reader the provider forgot a
    /// conversation would be the first thing in a conversation that never
    /// began, and it would be about nothing. A chat that had already been
    /// answered has lost the provider's memory of it, and that is worth a
    /// sentence. The count the recovery reads is what tells the two apart
    /// (bw-m15v.2).
    #[tokio::test]
    async fn only_a_chat_with_something_above_it_is_told_the_provider_forgot() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("dormant");
        database.create_session(session.clone()).await.unwrap();

        // Opened, typed into, asleep before a word of it was sent.
        assert_eq!(
            database.timeline_count(session.id.clone()).await.unwrap(),
            0,
            "a chat nobody has been answered in draws nothing"
        );

        // Answered once, and now there is a conversation to lose.
        let said: Event = serde_json::from_value(json!({
            "type":"message.started", "sessionId":session.id, "seq":0, "at":now(),
            "role":"assistant", "messageId":"m1"
        }))
        .unwrap();
        database.append(said).await.unwrap();
        assert!(database.timeline_count(session.id.clone()).await.unwrap() > 0);

        // And what that reader is told is a sentence about their chat: no
        // provider's name in it, no id, no wire text.
        crate::workbench::provider::append_notice(
            &database,
            &session.id,
            crate::workbench::provider_messages::CONVERSATION_IS_GONE,
        )
        .await
        .unwrap();
        let drawn = database.events_since(session.id.clone(), 0).await.unwrap();
        let notice = drawn
            .iter()
            .find(|event| event.kind == crate::workbench::protocol::EventKind::Notice)
            .expect("the user is told");
        let text = notice.fields["text"].as_str().unwrap();
        assert!(text.contains("carries on in a fresh one"), "{text}");
        assert!(!text.contains('{') && !text.contains("session"), "{text}");
    }

    /// One refusal answers for every endpoint that would have found it out.
    ///
    /// The chat list asks first and the transcript opens a moment later; both
    /// used to start an adapter to hear the same "Authentication required"
    /// (bw-t26l.20).
    #[tokio::test]
    async fn an_adapter_that_refused_one_endpoint_is_left_alone_by_the_next() {
        let provider = "provider-that-refuses";
        assert!(!adapter_refused_recently(provider, None).await);
        note_adapter_answer(provider, None, true).await;
        assert!(adapter_refused_recently(provider, None).await);
        note_adapter_answer(provider, None, false).await;
        assert!(!adapter_refused_recently(provider, None).await);
    }

    #[tokio::test]
    async fn a_refusal_of_one_account_does_not_hold_back_another() {
        let provider = "provider-with-two-accounts";
        note_adapter_answer(provider, Some("work"), true).await;
        assert!(adapter_refused_recently(provider, Some("work")).await);
        assert!(!adapter_refused_recently(provider, None).await);
        assert!(!adapter_refused_recently(provider, Some("personal")).await);
        note_adapter_answer(provider, None, false).await;
        assert!(adapter_refused_recently(provider, Some("work")).await);
    }

    #[tokio::test]
    async fn a_refusal_does_not_outlive_the_cli_build_that_gave_it() {
        let provider = "provider-that-is-updated";
        note_adapter_answer(provider, None, true).await;
        assert!(build_refused_recently(provider, None, None).await);
        assert!(!build_refused_recently(provider, None, Some("the next build".into())).await);
    }

    #[test]
    fn an_adapter_without_one_method_has_not_refused_the_others() {
        assert!(!is_refusal::<()>(&Err(acp_error(format!("{NOT_ADVERTISED} session/list")).to_string())));
        assert!(is_refusal::<()>(&Err("Authentication required".into())));
        assert!(!is_refusal(&Ok(())));
    }

    fn test_session(state: &str) -> Session {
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
            title: Some("Steering".into()),
            state: state.into(),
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

    /// The store is chosen by one environment variable, which is the whole
    /// process's, so the tests that repoint it take turns.
    static THE_STORE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn prompt_with_images(images: Value) -> Command {
        let mut fields = serde_json::Map::new();
        fields.insert("text".into(), json!("what is in this image?"));
        fields.insert("images".into(), images);
        Command {
            kind: CommandKind::PromptSend,
            fields,
        }
    }

    /// The message input attaches an image as `{mime, dataUrl, alt}`, so that is
    /// the shape the prompt has to survive. It used to be read for `data` and
    /// `base64` keys that the app has never sent: the block was dropped, the
    /// prompt went out as text alone, and the agent — with the image sitting
    /// in the user's own bubble looking delivered — answered that no image
    /// had been attached (bw-t26l.20).
    #[test]
    fn an_attached_image_reaches_the_agent() {
        let command = prompt_with_images(json!([{
            "mime": "image/png",
            "dataUrl": "data:image/png;base64,iVBORw0KGgo=",
            "alt": "a screenshot",
        }]));
        let content = prompt_content(&command, Carries::default()).unwrap();
        assert_eq!(content.len(), 2, "the text and the image both go out");
        match &content[1] {
            ContentBlock::Image(image) => {
                assert_eq!(image.data, "iVBORw0KGgo=");
                assert_eq!(image.mime_type, "image/png");
            }
            other => panic!("the image must go as an image block, got {other:?}"),
        }
    }

    #[test]
    fn attached_images_keep_their_places_between_the_words() {
        let mut command = prompt_with_images(json!([]));
        command.fields.insert(
            "parts".into(),
            json!([
                {"type":"text", "text":"before "},
                {"type":"image", "image":{"mime":"image/png", "dataUrl":"data:image/png;base64,QUJD", "alt":"one.png"}},
                {"type":"text", "text":" between "},
                {"type":"image", "image":{"mime":"image/jpeg", "dataUrl":"data:image/jpeg;base64,REVG", "alt":"two.jpg"}},
                {"type":"text", "text":" after"}
            ]),
        );

        let content = prompt_content(&command, Carries::default()).unwrap();
        assert_eq!(content.len(), 5);
        assert!(matches!(&content[0], ContentBlock::Text(text) if text.text == "before "));
        assert!(matches!(&content[1], ContentBlock::Image(image) if image.data == "QUJD"));
        assert!(matches!(&content[2], ContentBlock::Text(text) if text.text == " between "));
        assert!(matches!(&content[3], ContentBlock::Image(image) if image.data == "REVG"));
        assert!(matches!(&content[4], ContentBlock::Text(text) if text.text == " after"));
    }

    /// The message input names each image in its parts and sends the image
    /// itself once, in `images`. Carrying the base64 in both put every
    /// attachment on the wire twice and halved what one message could hold
    /// before the request was refused (bw-ad3r.3).
    #[test]
    fn a_part_names_its_image_and_the_image_travels_once() {
        let mut command = prompt_with_images(json!([
            {"id":"two", "mime":"image/jpeg", "dataUrl":"data:image/jpeg;base64,REVG", "alt":"two.jpg"},
            {"id":"one", "mime":"image/png", "dataUrl":"data:image/png;base64,QUJD", "alt":"one.png"},
        ]));
        command.fields.insert(
            "parts".into(),
            json!([
                {"type":"image", "id":"one"},
                {"type":"text", "text":" then "},
                {"type":"image", "id":"two"},
            ]),
        );

        let content = prompt_content(&command, Carries::default()).unwrap();
        assert_eq!(content.len(), 3);
        assert!(matches!(&content[0], ContentBlock::Image(image) if image.data == "QUJD"));
        assert!(matches!(&content[1], ContentBlock::Text(text) if text.text == " then "));
        assert!(matches!(&content[2], ContentBlock::Image(image) if image.data == "REVG"));
    }

    /// A page open across the change still sends the whole image inside its
    /// parts. It keeps working rather than losing the attachment on reload.
    #[test]
    fn a_part_still_carrying_its_whole_image_is_honoured() {
        let mut command = prompt_with_images(json!([]));
        command.fields.insert(
            "parts".into(),
            json!([
                {"type":"image", "image":{"mime":"image/png", "dataUrl":"data:image/png;base64,QUJD", "alt":"one.png"}},
            ]),
        );

        let content = prompt_content(&command, Carries::default()).unwrap();
        assert_eq!(content.len(), 1);
        assert!(matches!(&content[0], ContentBlock::Image(image) if image.data == "QUJD"));
    }

    /// An image that names its file instead of carrying it still reaches the
    /// agent whole: the bytes are read back out of the store (bw-oamr.5).
    ///
    /// This is what makes it safe for the message — and so the event log — to
    /// hold only the name. If the read-back ever broke, the agent would be
    /// handed a message with the image silently missing from it.
    #[test]
    fn an_image_kept_in_the_store_is_read_back_for_the_agent() {
        let _turn = THE_STORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = tempfile::tempdir().unwrap();
        std::env::set_var("ATELIER_PRESENTATION_MEDIA_DIR", root.path());
        let bytes = b"ABC";
        let asset = crate::workbench::media::import_attachment(bytes, "one.png", root.path()).unwrap();

        let command = prompt_with_images(json!([
            {"id":"one", "mime":"image/png", "dataUrl":"", "alt":"one.png", "asset":asset},
        ]));
        let content = prompt_content(&command, Carries::default()).unwrap();
        assert!(
            content.iter().any(|block| matches!(block, ContentBlock::Image(image) if image.data == "QUJD")),
            "the image did not reach the agent: {content:?}",
        );

        // A name the store has nothing under is left out rather than sent as an
        // empty image.
        let missing = prompt_with_images(json!([
            {"id":"one", "mime":"image/png", "dataUrl":"", "alt":"one.png", "asset":format!("{}.png", "b".repeat(64))},
        ]));
        assert!(
            !prompt_content(&missing, Carries::default()).unwrap().iter().any(|block| matches!(block, ContentBlock::Image(_))),
            "an image the store does not have became a block anyway",
        );
        std::env::remove_var("ATELIER_PRESENTATION_MEDIA_DIR");
    }

    /// A part naming an image that is not in `images` leaves the sentence
    /// alone rather than becoming an empty block the agent has to puzzle over.
    #[test]
    fn a_part_naming_no_image_we_hold_is_dropped() {
        let mut command = prompt_with_images(json!([
            {"id":"one", "mime":"image/png", "dataUrl":"data:image/png;base64,QUJD", "alt":"one.png"},
        ]));
        command.fields.insert(
            "parts".into(),
            json!([
                {"type":"text", "text":"look"},
                {"type":"image", "id":"missing"},
            ]),
        );

        let content = prompt_content(&command, Carries::default()).unwrap();
        assert_eq!(content.len(), 1);
        assert!(matches!(&content[0], ContentBlock::Text(text) if text.text == "look"));
    }

    /// A caller that already holds the two halves apart does not have to build a
    /// data URL to hand them over, and one that sends neither is not turned into
    /// an empty image the agent has to make sense of.
    #[test]
    fn an_image_is_read_from_whichever_half_the_caller_holds() {
        let command = prompt_with_images(json!([
            {"base64": "QUJD", "mimeType": "image/jpeg"},
            {"mime": "image/gif", "dataUrl": "not-a-data-url"},
            {"alt": "nothing at all"},
        ]));
        let content = prompt_content(&command, Carries::default()).unwrap();
        match &content[1] {
            ContentBlock::Image(image) => {
                assert_eq!(image.data, "QUJD");
                assert_eq!(image.mime_type, "image/jpeg");
            }
            other => panic!("the image must go as an image block, got {other:?}"),
        }
        // The other two have neither bytes nor a file in the store, so there is
        // nothing to send. They are named in one closing line rather than
        // dropped in silence: the agent must not answer about what never came.
        assert_eq!(content.len(), 3, "the two empty images must be accounted for: {content:?}");
        match &content[2] {
            ContentBlock::Text(text) => {
                assert!(text.text.starts_with("[Left off: "), "{text:?}");
                assert!(text.text.contains("nothing at all"), "{text:?}");
            }
            other => panic!("the tally must go as words, got {other:?}"),
        }
    }

    /// An agent that says it cannot take images still gets the sentence.
    ///
    /// ACP allows an image block only with `promptCapabilities.image`, and an agent
    /// that has not advertised it refuses the whole `session/prompt` when one
    /// arrives. We sent it regardless, so attaching an image in such a chat
    /// lost the text the user had typed along with it, under an error that
    /// named neither. The image cannot be delivered either way; the user's turn can.
    #[test]
    fn an_image_an_agent_cannot_take_does_not_take_the_message_down_with_it() {
        let command = prompt_with_images(json!([{
            "mime": "image/png",
            "dataUrl": "data:image/png;base64,iVBORw0KGgo=",
            "alt": "a screenshot",
        }]));

        let content = prompt_content(&command, Carries { images: false, ..Carries::default() }).unwrap();
        let words = content
            .iter()
            .map(|block| match block {
                ContentBlock::Text(text) => text.text.clone(),
                other => panic!("nothing but words may go to an agent that takes no images, got {other:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(words[0], "what is in this image?");
        // And they are told, in the turn itself, why the thing they attached is not
        // in it. Silence would have the agent answer about an image it never
        // received, which is the failure this replaced.
        assert!(words[1].contains("cannot be sent images"), "{words:?}");

        // The same command to an agent that can take one is unchanged.
        let taken = prompt_content(&command, Carries::default()).unwrap();
        assert!(matches!(taken[1], ContentBlock::Image(_)), "{taken:?}");
        assert_eq!(taken.len(), 2);
    }

    /// Any file at all reaches the agent, as the richest block that agent said
    /// it takes (bw-oamr.3).
    ///
    /// The ladder is one path for every kind and every provider: bytes inline
    /// when the capability was advertised, and a resource link — which every
    /// agent MUST support — underneath everything else. There are no provider
    /// names in it, which is the point: a new agent is carried by what it says
    /// about itself, not by a branch somebody remembered to add.
    #[test]
    fn any_file_goes_as_the_richest_block_the_agent_takes() {
        let _turn = THE_STORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = tempfile::tempdir().unwrap();
        std::env::set_var("ATELIER_PRESENTATION_MEDIA_DIR", root.path());
        let keep = |bytes: &[u8], name: &str| {
            crate::workbench::media::import_attachment(bytes, name, root.path()).unwrap()
        };

        // A PDF: no agent takes one inline, so it goes as a link to the file,
        // named, typed and weighed so the agent can decide to open it.
        let paper = prompt_with_images(json!([
            {"alt":"the paper.pdf", "asset":keep(b"%PDF-1.7 ...", "the paper.pdf")},
        ]));
        let content = prompt_content(&paper, Carries::default()).unwrap();
        match &content[1] {
            ContentBlock::ResourceLink(link) => {
                assert_eq!(link.name, "the paper.pdf");
                assert!(link.uri.starts_with("file://"), "{link:?}");
                assert!(link.uri.ends_with(".pdf"), "{link:?}");
                assert_eq!(link.mime_type.as_deref(), Some("application/pdf"));
                assert_eq!(link.size, Some(12));
            }
            other => panic!("a pdf must go as a resource link, got {other:?}"),
        }

        // A recording: inline to an agent that said it takes audio, and the
        // same link to one that said nothing.
        let recording = prompt_with_images(json!([
            {"alt":"a note.wav", "asset":keep(b"ABC", "a note.wav")},
        ]));
        let heard = prompt_content(&recording, Carries { audio: true, ..Carries::default() }).unwrap();
        match &heard[1] {
            ContentBlock::Audio(audio) => {
                assert_eq!(audio.data, "QUJD");
                assert_eq!(audio.mime_type, "audio/wav");
            }
            other => panic!("an agent that takes audio must be given it, got {other:?}"),
        }
        let deaf = prompt_content(&recording, Carries::default()).unwrap();
        assert!(matches!(&deaf[1], ContentBlock::ResourceLink(_)), "{deaf:?}");

        // Words to an agent that takes embedded context go as words, not as a
        // base64 blob it would have to decode before it could read them.
        let notes = prompt_with_images(json!([
            {"alt":"notes.txt", "asset":keep(b"remember the milk", "notes.txt")},
        ]));
        let read = prompt_content(&notes, Carries { embedded: true, ..Carries::default() }).unwrap();
        match &read[1] {
            ContentBlock::Resource(embedded) => match &embedded.resource {
                EmbeddedResourceResource::TextResourceContents(words) => {
                    assert_eq!(words.text, "remember the milk");
                    assert_eq!(words.mime_type.as_deref(), Some("text/plain"));
                }
                other => panic!("text must be embedded as text, got {other:?}"),
            },
            other => panic!("an agent that takes embedded context must be given it, got {other:?}"),
        }
        // The same file to an agent that said nothing still arrives, as a link.
        let linked = prompt_content(&notes, Carries::default()).unwrap();
        assert!(matches!(&linked[1], ContentBlock::ResourceLink(_)), "{linked:?}");

        // A file too big to embed goes as a link even to an agent that takes
        // embedded context: a prompt is not a file transfer.
        let heavy = prompt_with_images(json!([
            {"alt":"a dump.txt", "asset":keep(&vec![b'x'; EMBED_LIMIT as usize + 1], "a dump.txt")},
        ]));
        let sent = prompt_content(&heavy, Carries { embedded: true, ..Carries::default() }).unwrap();
        match &sent[1] {
            ContentBlock::ResourceLink(link) => {
                assert_eq!(link.size, Some(EMBED_LIMIT as i64 + 1));
            }
            other => panic!("a file past the limit must go as a link, got {other:?}"),
        }

        std::env::remove_var("ATELIER_PRESENTATION_MEDIA_DIR");
    }

    /// A binary file goes as a link even to an agent that takes embedded
    /// context. ACP lets an embedded resource be a blob, but the bundled Claude
    /// adapter keeps only text resources and drops a blob without a word: a
    /// 215 KB PDF never reached the agent, and a message holding only that PDF
    /// reached Claude empty. A link is the one carrier every agent must take.
    #[test]
    fn a_binary_file_goes_as_a_link_even_to_an_agent_that_takes_embedded_context() {
        let _turn = THE_STORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = tempfile::tempdir().unwrap();
        std::env::set_var("ATELIER_PRESENTATION_MEDIA_DIR", root.path());
        let asset = crate::workbench::media::import_attachment(b"%PDF-1.7 ...", "statement.pdf", root.path()).unwrap();
        let statement = prompt_with_images(json!([{"alt":"statement.pdf", "asset":asset}]));
        let content = prompt_content(&statement, Carries { embedded: true, ..Carries::default() }).unwrap();
        std::env::remove_var("ATELIER_PRESENTATION_MEDIA_DIR");
        assert!(
            matches!(&content[1], ContentBlock::ResourceLink(link) if link.uri.ends_with(".pdf")),
            "a binary file must go as a link: {content:?}"
        );
    }

    /// A message with no words sends no empty text block, and a message that
    /// carries nothing at all is refused instead of reaching the provider as an
    /// empty user turn, which Claude answers with "This model does not support
    /// assistant message prefill".
    #[test]
    fn a_message_never_reaches_the_agent_empty() {
        let _turn = THE_STORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = tempfile::tempdir().unwrap();
        std::env::set_var("ATELIER_PRESENTATION_MEDIA_DIR", root.path());
        let asset = crate::workbench::media::import_attachment(b"%PDF-1.7 ...", "statement.pdf", root.path()).unwrap();
        let mut only_a_file = prompt_with_images(json!([{"alt":"statement.pdf", "asset":asset}]));
        only_a_file.fields.insert("text".into(), json!(""));
        let content = prompt_content(&only_a_file, Carries::default()).unwrap();
        std::env::remove_var("ATELIER_PRESENTATION_MEDIA_DIR");
        let empty_words = content.iter().any(|block| matches!(block, ContentBlock::Text(words) if words.text.trim().is_empty()));
        assert!(!empty_words, "an empty text block was sent: {content:?}");

        let mut nothing = prompt_with_images(json!([]));
        nothing.fields.insert("text".into(), json!("  "));
        let sent = prompt_content(&nothing, Carries::default());
        assert!(sent.is_err(), "a message with nothing in it was sent: {sent:?}");
    }

    /// What an agent takes is read off its own initialize answer, and an agent
    /// that said nothing is assumed to take an image and nothing else.
    #[test]
    fn what_an_agent_takes_is_read_off_its_own_answer() {
        let said = |capabilities: Value| Carries::read(&json!({"agentCapabilities":{"promptCapabilities":capabilities}}));

        assert_eq!(Carries::read(&json!({})), Carries::default());
        assert_eq!(said(json!({})), Carries::default());
        assert_eq!(
            said(json!({"image": false, "audio": false, "embeddedContext": false})),
            Carries { images: false, audio: false, embedded: false },
        );
        assert_eq!(
            said(json!({"image": true, "audio": true, "embeddedContext": true})),
            Carries { images: true, audio: true, embedded: true },
        );
        // Anything but a plain no leaves images on: they are the one kind
        // with no link to fall back to inside the conversation.
        assert!(said(json!({"image": "yes"})).images);

        // And the three facts survive the word they are carried in.
        for word in 0..8u8 {
            assert_eq!(Carries::unpacked(word).packed(), word);
        }
    }

    #[tokio::test]
    async fn a_provider_that_wants_signing_in_says_so_instead_of_reading_as_broken() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("idle");
        database.create_as_it_is(session.clone()).await;

        // What the adapter actually answers when nobody is signed in: the ACP
        // code for it, and a message too terse for any phrase-matcher to read.
        let refused = agent_client_protocol::Error::auth_required();
        let (message, signal) = transport_failure("claude", &refused);
        assert!(signal.is_some(), "-32000 is the sign-in code, not a crash");
        record_failure(&database, &session, &message, signal).await;

        let events = database.events_since(session.id.clone(), 0).await.unwrap();
        // The chat offers a way back in ...
        let signal = events
            .iter()
            .find(|event| event.kind == crate::workbench::protocol::EventKind::ProviderMessage)
            .expect("a signed-out provider raises the sign-in condition");
        assert_eq!(signal.fields["signal"]["kind"], "authentication");
        assert_eq!(signal.fields["signal"]["severity"], "blocking");
        // ... and the row says the same thing, rather than "Provider unavailable".
        let state = events
            .iter()
            .find(|event| event.kind == crate::workbench::protocol::EventKind::SessionState)
            .expect("the session is marked");
        assert_eq!(state.fields["label"], "Sign-in required");

        // A genuine crash is still a crash: no sign-in is offered for it.
        let broken = agent_client_protocol::Error::internal_error();
        let (_, crashed) = transport_failure("claude", &broken);
        assert!(crashed.is_none());
    }

    /// What the Claude adapter answers, measured, when a chat whose login
    /// expired while it was closed sets its model on the way back in: a bare
    /// `Internal error`, with the reason in `data.details`. It used to be drawn
    /// as exactly that, in red, with no way to sign in.
    #[tokio::test]
    async fn an_expired_login_refusing_the_chat_setup_asks_to_sign_in() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("idle");
        database.create_as_it_is(session.clone()).await;

        let refused = agent_client_protocol::Error::internal_error().data(serde_json::json!({
            "details":"Unable to validate model: OAuth refresh token is no longer valid; run /login to re-authenticate"
        }));
        let (message, signal) = transport_failure("claude", &refused);
        assert!(message.contains("re-authenticate"), "the reason reaches the user: {message}");
        record_failure(&database, &session, &message, signal).await;

        let events = database.events_since(session.id.clone(), 0).await.unwrap();
        let notice = events
            .iter()
            .find(|event| event.kind == crate::workbench::protocol::EventKind::ProviderMessage)
            .expect("the expired login is a sign-in notice in the transcript");
        assert_eq!(notice.fields["signal"]["kind"], "authentication");
        assert!(
            !events.iter().any(|event| event.kind == crate::workbench::protocol::EventKind::Error),
            "no bare error beside the notice"
        );
        let state = events
            .iter()
            .find(|event| event.kind == crate::workbench::protocol::EventKind::SessionState)
            .unwrap();
        assert_eq!(state.fields["label"], "Sign-in required");
        assert_eq!(
            database.current_notices(session.id.clone()).await.unwrap().len(),
            1,
            "the sidebar and the chat read the same current notice"
        );
    }

    #[tokio::test]
    async fn connection_guidance_retries_then_sends_once_for_every_provider_without_changing_user_text() {
        for provider in ["claude", "codex", "local"] {
            let root = tempfile::tempdir().unwrap();
            let database = ChatDb::fixture(&root);
            let session = test_session("idle");
            database.create_session(session.clone()).await.unwrap();
            let (controls, mut requests) = mpsc::unbounded_channel();
            let (_, ended) = mpsc::unbounded_channel();
            let mut driver = AcpDriver {
                shared_library: Default::default(),
                pending_guidance: Some("CURRENT instruction and style 日本語".into()),
                provider,
                database: database.clone(), session, controls, ended,
                permissions: Arc::new(PermissionBroker::default()),
                elicitations: Arc::new(ElicitationBroker::default()),
                carries: Arc::new(AtomicU8::new(Carries::default().packed())),
                normalizer: Arc::new(Mutex::new(AcpNormalizer::default())),
                reconcile: Arc::new(|| Box::pin(async { Ok(json!({})) })),
                in_flight: Default::default(),
                _connection: Default::default(),
            };
            let command = Command {
                kind: CommandKind::PromptSend,
                fields: serde_json::Map::from_iter([("text".into(), json!("User request"))]),
            };
            database.append(serde_json::from_value(json!({
                "type":"session.menu", "sessionId":"chat-1", "seq":0,
                "at":"2026-09-02T00:00:00Z", "commands":[{"name":"compact"}]
            })).unwrap()).await.unwrap();
            let native = Command {
                kind: CommandKind::PromptSend,
                fields: serde_json::Map::from_iter([("text".into(), json!("/compact"))]),
            };
            let (result, ()) = tokio::join!(driver.run(&native), async {
                let Control::Prompt { content, reply, .. } = requests.recv().await.unwrap() else {
                    panic!("expected native command");
                };
                assert_eq!(serde_json::to_value(content).unwrap(), json!([{"type":"text","text":"/compact"}]));
                reply.send(Ok(json!({"ok":true}))).unwrap();
            });
            result.unwrap();
            assert!(driver.pending_guidance.is_some());
            for attempt in 0..3 {
                let (result, ()) = tokio::join!(driver.run(&command), async {
                    let Control::Prompt { content, reply, .. } = requests.recv().await.unwrap() else {
                        panic!("expected prompt");
                    };
                    let wire = serde_json::to_value(content).unwrap();
                    if attempt < 2 {
                        assert_eq!(wire.as_array().unwrap().len(), 2, "{provider}");
                        assert!(wire[0]["text"].as_str().unwrap().contains("CURRENT instruction and style 日本語"));
                        assert_eq!(wire[1]["text"], "User request");
                    } else {
                        assert_eq!(wire, json!([{"type":"text","text":"User request"}]));
                    }
                    reply.send(if attempt == 0 { Err("retry".into()) } else { Ok(json!({"ok":true})) }).unwrap();
                });
                assert_eq!(result.is_ok(), attempt != 0);
                assert_eq!(driver.pending_guidance.is_some(), attempt == 0);
            }
            let events = database.events_since("chat-1".into(), 0).await.unwrap();
            let text: Vec<_> = events.iter().filter(|event| event.kind == crate::workbench::protocol::EventKind::TextDelta).collect();
            assert!(!text.is_empty());
            assert!(text.iter().all(|event| event.fields["text"] == "User request" || event.fields["text"] == "/compact"));
        }
    }

    #[tokio::test]
    async fn a_second_user_turn_steers_the_active_turn_and_stays_durable() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("thinking");
        database.create_session(session.clone()).await.unwrap();
        let (controls, mut requests) = mpsc::unbounded_channel();
        let (_, ended) = mpsc::unbounded_channel();
        let mut activity = AcpNormalizer::default();
        let generation = activity.begin_prompt();
        let in_flight = super::super::super::status::Requests::default();
        let _request = super::super::super::status::RequestLease::new(in_flight.clone(), generation);
        let driver = AcpDriver {
            shared_library: Default::default(),
            pending_guidance: None,
            provider: "codex",
            database: database.clone(),
            session,
            controls,
            ended,
            permissions: Arc::new(PermissionBroker::default()),
            elicitations: Arc::new(ElicitationBroker::default()),
            carries: Arc::new(AtomicU8::new(Carries::default().packed())),
            normalizer: Arc::new(Mutex::new(activity)),
            reconcile: Arc::new(|| Box::pin(async { Ok(json!({})) })),
            in_flight,
            _connection: Default::default(),
        };
        let sent = tokio::spawn(async move {
            driver
                .submit_user_turn(
                    uuid::Uuid::new_v4().to_string(),
                    "Use the safer route",
                    &[],
                    vec![ContentBlock::Text(TextContent::new("Use the safer route"))],
                    None,
                    None,
                    None,
                )
                .await
        });
        let control = requests.recv().await.unwrap();
        match control {
            Control::Steer { method, reply, .. } => {
                assert_eq!(method, "_session/steering");
                reply.send(Ok(json!({"ok":true}))).unwrap();
            }
            _ => panic!("an active turn must be steered, not queued as another prompt"),
        }
        let answer = sent.await.unwrap().unwrap();
        assert_eq!(answer["ok"], true);
        let events = database.events_since("chat-1".into(), 0).await.unwrap();
        assert!(events.iter().any(|event| {
            event.kind == crate::workbench::protocol::EventKind::TextDelta
                && event.fields["text"] == "Use the safer route"
        }));
        // The steered line is a message like any other, and the answer names it.
        assert_eq!(answer["messageId"], recorded_message(&events));
    }

    /// Sending into a turn ends the turn and keeps the agent: an interrupt is
    /// the protocol's cancel without Stop's disconnect (bw-fhyi).
    #[tokio::test]
    async fn an_interrupt_ends_the_turn_and_keeps_the_agent() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("running_tool");
        database.create_session(session.clone()).await.unwrap();
        let (controls, mut requests) = mpsc::unbounded_channel();
        let (_, ended) = mpsc::unbounded_channel();
        let mut driver = AcpDriver {
            shared_library: Default::default(),
            pending_guidance: None,
            provider: "claude",
            database,
            session,
            controls,
            ended,
            permissions: Arc::new(PermissionBroker::default()),
            elicitations: Arc::new(ElicitationBroker::default()),
            carries: Arc::new(AtomicU8::new(Carries::default().packed())),
            normalizer: Arc::new(Mutex::new(AcpNormalizer::default())),
            reconcile: Arc::new(|| Box::pin(async { Ok(json!({})) })),
            in_flight: Default::default(),
            _connection: Default::default(),
        };
        let interrupt = Command {
            kind: CommandKind::SessionInterrupt,
            fields: serde_json::Map::from_iter([("sessionId".into(), json!("chat-1"))]),
        };
        let answered = tokio::spawn(async move { driver.command(&interrupt).await });
        match requests.recv().await.unwrap() {
            Control::Interrupt { reply } => reply.send(Ok(json!({"ok":true}))).unwrap(),
            Control::Cancel { .. } => panic!("an interrupt must not end the agent the way Stop does"),
            _ => panic!("an interrupt must cancel the turn"),
        }
        assert_eq!(answered.await.unwrap().unwrap()["ok"], true);
    }

    /// Turning auto-approve on in a live chat answers the next question, and
    /// tells the agent nothing: its mode, plan mode included, is left as it
    /// was (bw-q8ehk.1).
    #[tokio::test]
    async fn auto_approve_turns_on_without_touching_the_agents_mode() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("idle");
        database.create_session(session.clone()).await.unwrap();
        let (controls, mut requests) = mpsc::unbounded_channel();
        let (_, ended) = mpsc::unbounded_channel();
        let permissions = Arc::new(PermissionBroker::default());
        let mut driver = AcpDriver {
            shared_library: Default::default(),
            pending_guidance: None,
            provider: "claude",
            database: database.clone(),
            session: session.clone(),
            controls,
            ended,
            permissions: permissions.clone(),
            elicitations: Arc::new(ElicitationBroker::default()),
            carries: Arc::new(AtomicU8::new(Carries::default().packed())),
            normalizer: Arc::new(Mutex::new(AcpNormalizer::default())),
            reconcile: Arc::new(|| Box::pin(async { Ok(json!({})) })),
            in_flight: Default::default(),
            _connection: Default::default(),
        };
        let on = Command {
            kind: CommandKind::SessionAutoApprove,
            fields: serde_json::Map::from_iter([
                ("sessionId".into(), json!("chat-1")),
                ("on".into(), json!(true)),
            ]),
        };
        assert_eq!(driver.command(&on).await.unwrap()["ok"], true);
        assert!(permissions.answers_itself());
        assert!(requests.try_recv().is_err(), "the agent was sent a control");
        let saved = database.get_session(session.id.clone()).await.unwrap().unwrap();
        assert!(saved.auto_approve);
        assert_eq!(saved.permission_mode, session.permission_mode);
    }

    /// A message sent while the agent is asking a question closes the question
    /// as not answered before the message is steered in. A sign-in link is not
    /// a question and stays open (bw-1duw.1).
    #[tokio::test]
    async fn a_message_sent_past_a_question_closes_it_as_not_answered() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("thinking");
        database.create_session(session.clone()).await.unwrap();
        let (controls, mut requests) = mpsc::unbounded_channel();
        let (_, ended) = mpsc::unbounded_channel();
        let mut activity = AcpNormalizer::default();
        let generation = activity.begin_prompt();
        let in_flight = super::super::super::status::Requests::default();
        let _request = super::super::super::status::RequestLease::new(in_flight.clone(), generation);
        let elicitations = Arc::new(ElicitationBroker::default());
        let (question_answer, question_result) = oneshot::channel();
        elicitations.pending.lock().await.insert(
            "question-1".into(),
            PendingElicitation {
                answer: question_answer,
                asked_at: 0,
                schema: Some(json!({"type":"object","properties":{},"required":[]})),
                form: Form { notes: true, ..Form::default() },
            },
        );
        let (sign_in_answer, _sign_in_result) = oneshot::channel();
        elicitations.pending.lock().await.insert(
            "sign-in-1".into(),
            PendingElicitation {
                answer: sign_in_answer,
                asked_at: 0,
                schema: None,
                form: Form::default(),
            },
        );
        let driver = AcpDriver {
            shared_library: Default::default(),
            pending_guidance: None,
            provider: "claude",
            database: database.clone(),
            session,
            controls,
            ended,
            permissions: Arc::new(PermissionBroker::default()),
            elicitations: elicitations.clone(),
            carries: Arc::new(AtomicU8::new(Carries::default().packed())),
            normalizer: Arc::new(Mutex::new(activity)),
            reconcile: Arc::new(|| Box::pin(async { Ok(json!({})) })),
            in_flight,
            _connection: Default::default(),
        };
        let sent = tokio::spawn(async move {
            driver
                .submit_user_turn(
                    uuid::Uuid::new_v4().to_string(),
                    "Never mind",
                    &[],
                    vec![ContentBlock::Text(TextContent::new("Never mind"))],
                    None,
                    None,
                    None,
                )
                .await
        });
        match requests.recv().await.unwrap() {
            Control::Steer { reply, .. } => {
                // Closed before the message goes in, not after it is answered.
                assert_eq!(question_result.await.unwrap().0, json!({"action":"decline"}));
                reply.send(Ok(json!({"ok":true}))).unwrap();
            }
            _ => panic!("an active turn must be steered"),
        }
        sent.await.unwrap().unwrap();
        assert!(!elicitations.is_pending("question-1").await);
        assert!(elicitations.is_pending("sign-in-1").await);
    }

    /// The id of the recorded user message, from the events it was written as.
    fn recorded_message(events: &[crate::workbench::protocol::Event]) -> Value {
        events
            .iter()
            .find(|event| {
                event.kind == crate::workbench::protocol::EventKind::MessageStarted
                    && event.fields["role"] == "user"
            })
            .expect("the user's line is recorded")
            .fields["messageId"]
            .clone()
    }

    /// The answer to a prompt names the line the prompt was written as.
    ///
    /// Without it the screen holds no handle on what it just sent: recalling a
    /// prompt sent `session.stop` with no `retractMessageId`, so the server's
    /// retraction never ran and the line the user had taken back stayed in
    /// the transcript (bw-2c0x).
    #[tokio::test]
    async fn a_sent_prompt_is_answered_with_the_id_of_the_line_it_became() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("streaming");
        database.create_session(session.clone()).await.unwrap();
        let (controls, mut requests) = mpsc::unbounded_channel();
        let (_, ended) = mpsc::unbounded_channel();
        let driver = AcpDriver {
            shared_library: Default::default(),
            pending_guidance: None,
            provider: "codex",
            database: database.clone(),
            session,
            controls,
            ended,
            permissions: Arc::new(PermissionBroker::default()),
            elicitations: Arc::new(ElicitationBroker::default()),
            carries: Arc::new(AtomicU8::new(Carries::default().packed())),
            normalizer: Arc::new(Mutex::new(AcpNormalizer::default())),
            reconcile: Arc::new(|| Box::pin(async { Ok(json!({})) })),
            in_flight: Default::default(),
            _connection: Default::default(),
        };
        let sent = tokio::spawn(async move {
            driver
                .submit_user_turn(
                    uuid::Uuid::new_v4().to_string(),
                    "Start here",
                    &[],
                    vec![ContentBlock::Text(TextContent::new("Start here"))],
                    None,
                    None,
                    None,
                )
                .await
        });
        match requests.recv().await.unwrap() {
            // An idle chat is prompted rather than steered, and the adapter's
            // own answer says nothing about any message.
            Control::Prompt { reply, .. } => {
                reply.send(Ok(json!({"ok":true,"accepted":true}))).unwrap()
            }
            _ => panic!("an idle turn must be prompted, not steered"),
        }
        let answer = sent.await.unwrap().unwrap();
        // What the adapter said is kept whole ...
        assert_eq!(answer["accepted"], true);
        // ... and the id is carried out beside it.
        let events = database.events_since("chat-1".into(), 0).await.unwrap();
        let recorded = recorded_message(&events);
        assert!(recorded.is_string(), "a line was written for the prompt");
        assert_eq!(answer["messageId"], recorded);
    }

    #[tokio::test]
    async fn an_immediate_slash_waits_for_the_adapters_initial_catalog() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        database.create_session(test_session("idle")).await.unwrap();
        let publication = database.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            publication
                .append(
                    serde_json::from_value(json!({
                        "type":"session.menu", "sessionId":"chat-1", "seq":0,
                        "at":"2026-09-02T00:00:00Z",
                        "commands":[{"name":"review","description":"Review the changes"}]
                    }))
                    .unwrap(),
                )
                .await
                .unwrap();
        });

        validate_offered_command(&database, "chat-1", "/review please")
            .await
            .unwrap();
    }

    /// The menu lists only the agent's own modes. Auto-approve is a setting
    /// beside them, not one of them, so plan mode and auto-approve can both
    /// be on (bw-q8ehk.1).
    #[test]
    fn auto_approve_is_not_offered_as_a_mode() {
        let menu = |modes: Value| {
            menu_fields("codex", Path::new(""), None, &modes, &json!([]), &json!([]), &json!([]))
                ["permissionModes"]
                .clone()
        };
        assert_eq!(
            menu(json!({"availableModes":[{"id":"read-only"},{"id":"agent"}]})),
            json!(["untrusted", "on-request"])
        );
        assert_eq!(menu(json!({"availableModes":[]})), json!([]));
    }

    /// The card the app answered for them.
    ///
    /// The agent is told to go ahead without anything being put to the user,
    /// and the transcript still carries both halves of the exchange — what was
    /// asked, and that it was the app rather than the user that answered.
    #[tokio::test]
    async fn auto_approve_answers_the_card_and_says_who_answered_it() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("working");
        database.create_session(session.clone()).await.unwrap();
        let broker = Arc::new(PermissionBroker::default());
        broker.set_auto_approve(true);

        let answering = permission(
            asking_to_run_a_tool(),
            database.clone(),
            &session.provider,
            session.id.clone(),
            broker.clone(),
            normalizer(),
            std::future::pending(),
        )
        .await
        .expect("the question is taken");
        let response = serde_json::to_value(answering.await.expect("it is answered")).unwrap();

        // The agent is let through, on the once-only option.
        assert_eq!(response["outcome"]["outcome"], "selected");
        assert_eq!(response["outcome"]["optionId"], "allow-once");
        // Nobody was left waiting on it.
        assert!(
            broker.pending.lock().await.is_empty(),
            "a card the app responded to was also parked for the user"
        );

        let events = database.events_since(session.id.clone(), 0).await.unwrap();
        let asked = events
            .iter()
            .find(|event| event.kind == crate::workbench::protocol::EventKind::AskPermission)
            .expect("what was asked is still written down");
        assert_eq!(asked.fields["toolName"], "Run a command");
        let resolved = events
            .iter()
            .find(|event| event.kind == crate::workbench::protocol::EventKind::AskResolved)
            .expect("and so is the answer");
        assert_eq!(resolved.fields["chosen"], "allow-once");
        assert_eq!(resolved.fields["by"], "atelier");
    }

    /// With auto-approve off, the card waits for the user.
    #[tokio::test]
    async fn a_chat_without_auto_approve_still_waits_for_the_owner() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("working");
        database.create_session(session.clone()).await.unwrap();
        let broker = Arc::new(PermissionBroker::default());
        broker.set_auto_approve(false);

        let _answering = permission(
            asking_to_run_a_tool(),
            database.clone(),
            &session.provider,
            session.id.clone(),
            broker.clone(),
            normalizer(),
            std::future::pending(),
        )
        .await
        .expect("the question is taken");

        assert!(
            broker.pending.lock().await.contains_key("call-1"),
            "the card was answered without anyone being asked"
        );
        let events = database.events_since(session.id.clone(), 0).await.unwrap();
        assert!(
            !events
                .iter()
                .any(|event| event.kind == crate::workbench::protocol::EventKind::AskResolved),
            "an unanswered card was recorded as settled"
        );
    }

    /// A card with no way to say yes is still the user's to answer.
    #[tokio::test]
    async fn the_app_only_presses_a_button_the_agent_offered() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("working");
        database.create_session(session.clone()).await.unwrap();
        let broker = Arc::new(PermissionBroker::default());
        broker.set_auto_approve(true);

        let request = serde_json::from_value(json!({
            "sessionId":"remote-1",
            "toolCall":{"toolCallId":"call-1","title":"Run a command","rawInput":{"command":"ls"}},
            "options":[{"optionId":"reject","name":"No","kind":"reject_once"}]
        }))
        .unwrap();
        let _answering = permission(request, database.clone(), &session.provider, session.id.clone(), broker.clone(), normalizer(), std::future::pending())
            .await
            .expect("the question is taken");

        assert!(
            broker.pending.lock().await.contains_key("call-1"),
            "a refuse-only card was settled by the app"
        );
    }

    /// The rules of an agent that offers no lasting answer.
    struct Notebook;

    impl KeptRules for Notebook {
        fn rule(&self, call: &Value) -> Option<Rule> {
            let command = call["rawInput"]["command"].as_str()?;
            Some(Rule { says: "this command", covers: format!("{command} here"), kept: format!("run {command}") })
        }

        fn keep(&self, account: &Path, rule: &str) -> Result<(), String> {
            std::fs::write(account.join("rules"), rule).map_err(|_| "its folder is gone".into())
        }
    }

    fn asks_about_one_command(call: &str, command: &str) -> RequestPermissionRequest {
        serde_json::from_value(json!({
            "sessionId":"remote-1",
            "toolCall":{"toolCallId":call,"title":"Run a command","rawInput":{"command":command}},
            "options":[{"optionId":"allow","name":"Allow","kind":"allow_once"}, {"optionId":"deny","name":"Deny","kind":"reject_once"}]
        }))
        .unwrap()
    }

    /// The agent is only ever told about the one call; the rest is Atelier's.
    #[tokio::test]
    async fn a_rule_the_agent_cannot_keep_is_kept_for_it() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("working");
        database.create_session(session.clone()).await.unwrap();
        let account = root.path().join("account");
        std::fs::create_dir(&account).unwrap();
        let broker = Arc::new(PermissionBroker::of(Support::Yes(&AlwaysAllow::Kept(&Notebook)), Some(account.clone())));
        let ask = |call: &'static str, command: &'static str| {
            permission(asks_about_one_command(call, command), database.clone(), &session.provider, session.id.clone(), broker.clone(), normalizer(), std::future::pending())
        };
        let chosen = |response: RequestPermissionResponse| serde_json::to_value(response).unwrap()["outcome"]["optionId"].clone();
        let events = async |kind: EventKind| {
            let events = database.events_since(session.id.clone(), 0).await.unwrap();
            events.into_iter().filter(|event| event.kind == kind).map(|event| event.fields).collect::<Vec<_>>()
        };

        let first = ask("call-1", "ls").await.unwrap();
        let options = events(EventKind::AskPermission).await[0]["options"].clone();
        assert_eq!(options[1], json!({"id":ALWAYS, "label":"Always allow this command", "description":"ls here", "kind":"allow_always"}), "{options}");
        broker.answer("call-1", ALWAYS).await.unwrap();
        assert_eq!(chosen(first.await.unwrap()), "allow", "the agent was given an answer it did not offer");
        assert_eq!(std::fs::read_to_string(account.join("rules")).unwrap(), "run ls", "later chats do not have the rule");

        assert_eq!(chosen(ask("call-2", "ls").await.unwrap().await.unwrap()), "allow");
        assert_eq!(events(EventKind::AskPermission).await.len(), 1, "the same command was asked about again");
        assert!(!broker.is_pending("call-2").await);

        std::fs::remove_dir_all(&account).unwrap();
        let other = ask("call-3", "pwd").await.unwrap();
        assert!(broker.is_pending("call-3").await, "a rule for one command allowed another");
        broker.answer("call-3", ALWAYS).await.unwrap();
        assert_eq!(chosen(other.await.unwrap()), "allow");
        let told = events(EventKind::Notice).await;
        assert!(told[0]["text"].as_str().unwrap().contains("its folder is gone"), "{told:?}");
    }

    /// `plan` among a tool's arguments is a plan to approve only where the
    /// agent's adapter says so.
    #[tokio::test]
    async fn a_plan_is_one_only_for_the_agent_that_asks_that_way() {
        for (provider, kind) in [("claude", EventKind::PlanProposed), ("codex", EventKind::AskPermission)] {
            let root = tempfile::tempdir().unwrap();
            let database = ChatDb::fixture(&root);
            let session = test_session("working");
            database.create_session(session.clone()).await.unwrap();
            let mut request = serde_json::to_value(asking_to_run_a_tool()).unwrap();
            request["toolCall"]["rawInput"] = json!({"plan":"1. Write it"});
            let broker = Arc::new(PermissionBroker::default());
            let _asked = permission(serde_json::from_value(request).unwrap(), database.clone(), provider, session.id.clone(), broker, normalizer(), std::future::pending()).await.unwrap();
            let events = database.events_since(session.id.clone(), 0).await.unwrap();
            assert!(events.iter().any(|event| event.kind == kind), "{provider}: {events:?}");
        }
    }

    fn normalizer() -> Arc<Mutex<AcpNormalizer>> {
        Arc::new(Mutex::new(AcpNormalizer::default()))
    }

    fn asking_to_run_a_tool() -> RequestPermissionRequest {
        serde_json::from_value(json!({
            "sessionId":"remote-1",
            "toolCall":{"toolCallId":"call-1","title":"Run a command","rawInput":{"command":"ls"}},
            "options":[
                {"optionId":"allow-always","name":"Yes, and do not ask again","kind":"allow_always"},
                {"optionId":"allow-once","name":"Yes","kind":"allow_once"},
                {"optionId":"reject","name":"No","kind":"reject_once"}
            ]
        }))
        .unwrap()
    }

    /// A plan sent back carries the changes asked for to the place that writes
    /// `plan.resolved`, so the closed card can say what was sent.
    #[tokio::test]
    async fn a_plan_sent_back_carries_its_feedback_to_the_resolution() {
        let permissions = PermissionBroker::default();
        let (answer, result) = oneshot::channel();
        permissions
            .pending
            .lock()
            .await
            .insert("plan-1".into(), PendingPermission { answer, sent_by: None });
        permissions.plan_options.lock().await.insert(
            "plan-1".into(),
            ("provider-allow".into(), "provider-deny".into()),
        );
        permissions
            .answer_plan("plan-1", "request_changes", Some("Add rollback steps".into()))
            .await
            .unwrap();
        match result.await.unwrap() {
            PermissionAnswer::Chose(option, feedback) => {
                assert_eq!(option, "provider-deny");
                assert_eq!(feedback.as_deref(), Some("Add rollback steps"));
            }
            PermissionAnswer::Cancelled => panic!("a plan sent back is not a cancel"),
        }
    }

    /// Stopping a turn cancels the cards it left open. It does not refuse them.
    ///
    /// This used to send the agent's own rejection option, which reads to the
    /// agent as the user saying no to that exact tool. ACP has a word for the
    /// other thing and requires it: a client that sends `session/cancel` MUST
    /// answer every pending `session/request_permission` with `Cancelled`.
    #[tokio::test]
    async fn interrupt_cancels_every_pending_provider_question_rather_than_refusing_it() {
        let permissions = PermissionBroker::default();
        let (permission_answer, permission_result) = oneshot::channel();
        permissions.pending.lock().await.insert(
            "permission-1".into(),
            PendingPermission {
                answer: permission_answer,
                sent_by: None,
            },
        );
        permissions.plan_options.lock().await.insert(
            "permission-1".into(),
            ("provider-allow".into(), "provider-deny".into()),
        );
        permissions.cancel_all().await;
        assert!(matches!(
            permission_result.await.unwrap(),
            PermissionAnswer::Cancelled
        ));
        assert!(permissions.pending.lock().await.is_empty());
        assert!(permissions.plan_options.lock().await.is_empty());

        let elicitations = ElicitationBroker::default();
        let (question_answer, question_result) = oneshot::channel();
        elicitations.pending.lock().await.insert(
            "question-1".into(),
            PendingElicitation {
                answer: question_answer,
                asked_at: 0,
                schema: None,
                form: Form::default(),
            },
        );
        elicitations.cancel_all().await;
        assert_eq!(question_result.await.unwrap().0, json!({"action":"decline"}));
        assert!(elicitations.pending.lock().await.is_empty());
    }

    #[tokio::test]
    async fn a_sign_in_finished_in_the_browser_closes_its_own_card() {
        let broker = ElicitationBroker::default();
        let (answer, received) = oneshot::channel();
        broker.pending.lock().await.insert(
            "sign-in-1".into(),
            PendingElicitation {
                answer,
                asked_at: 0,
                // No schema: a URL elicitation asks for no fields, only that the
                // owner goes and does the thing the link leads to.
                schema: None,
                form: Form::default(),
            },
        );

        // Anything else stays the update handler's business, untouched.
        assert!(
            !elicitation_completed(
                &broker,
                "session/update",
                &json!({"update":{"sessionUpdate":"agent_message_chunk"}}),
            )
            .await
        );
        assert!(broker.is_pending("sign-in-1").await);

        assert!(
            elicitation_completed(
                &broker,
                "elicitation/complete",
                &json!({"elicitationId":"sign-in-1"}),
            )
            .await
        );
        assert_eq!(received.await.unwrap().0, json!({"action":"accept"}));
        assert!(!broker.is_pending("sign-in-1").await);

        // Said twice, or said after the user already pressed Continue: still
        // ours to swallow, never an error thrown back at the agent.
        assert!(
            elicitation_completed(
                &broker,
                "elicitation/complete",
                &json!({"elicitationId":"sign-in-1"}),
            )
            .await
        );
    }

    #[tokio::test]
    async fn incomplete_question_answers_stay_pending_instead_of_disappearing() {
        let broker = ElicitationBroker::default();
        let (answer, received) = oneshot::channel();
        broker.pending.lock().await.insert(
            "question-1".into(),
            PendingElicitation {
                answer,
                asked_at: 0,
                schema: Some(json!({
                    "type":"object", "properties":{"choice":{"type":"string"}},
                    "required":["choice"]
                })),
                form: Form::default(),
            },
        );

        assert_eq!(
            broker
                .answer("question-1", json!({"action":"accept","content":{}}))
                .await
                .unwrap_err(),
            "no answer was supplied for choice"
        );
        assert!(broker.is_pending("question-1").await);
        broker
            .answer(
                "question-1",
                json!({"action":"accept","content":{"choice":"yes"}}),
            )
            .await
            .unwrap();
        assert_eq!(
            received.await.unwrap().0,
            json!({"action":"accept","content":{"choice":"yes"}})
        );
    }

    #[tokio::test]
    async fn native_agent_controls_persist_canonical_lifecycle_edges() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = Session {
            id: "chat-1".into(),
            provider: "claude".into(),
            external_id: Some("thread-1".into()),
            project_id: "project".into(),
            project_path: "/project".into(),
            cwd: "/project".into(),
            model: None,
            permission_mode: "default".into(),
            effort: None,
            collaboration_mode: None,
            profile: None,
            title: None,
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
        };
        database.create_session(session.clone()).await.unwrap();
        for (agent_id, tool_id) in [("stop-me", "tool-1"), ("park-me", "tool-2")] {
            for value in [
                json!({"type":"agent.started","sessionId":session.id,"seq":0,"at":"2026-09-02T00:00:00Z","agentId":agent_id,"toolCallId":tool_id,"kind":"task","what":"work"}),
                json!({"type":"agent.progress","sessionId":session.id,"seq":0,"at":"2026-09-02T00:00:01Z","agentId":agent_id,"seconds":9,"tokens":120,"calls":3,"model":"provider-model","state":"running"}),
            ] {
                database
                    .append(serde_json::from_value(value).unwrap())
                    .await
                    .unwrap();
            }
        }
        let (controls, _) = mpsc::unbounded_channel();
        let (_, ended) = mpsc::unbounded_channel();
        let driver = AcpDriver {
            shared_library: Default::default(),
            pending_guidance: None,
            provider: "claude",
            database: database.clone(),
            session,
            controls,
            ended,
            permissions: Arc::new(PermissionBroker::default()),
            elicitations: Arc::new(ElicitationBroker::default()),
            carries: Arc::new(AtomicU8::new(Carries::default().packed())),
            normalizer: Arc::new(Mutex::new(AcpNormalizer::default())),
            reconcile: Arc::new(|| Box::pin(async { Ok(json!({})) })),
            in_flight: Default::default(),
            _connection: Default::default(),
        };

        driver
            .record_agent_control("stop-me", "stopped")
            .await
            .unwrap();
        driver
            .record_agent_control("park-me", "parked")
            .await
            .unwrap();

        let agents = database.projected_agents("chat-1".into()).await.unwrap();
        let stopped = agents
            .iter()
            .find(|agent| agent["id"] == "stop-me")
            .unwrap();
        let parked = agents
            .iter()
            .find(|agent| agent["id"] == "park-me")
            .unwrap();
        assert_eq!(stopped["state"], "stopped");
        assert_eq!(parked["state"], "parked");
        for agent in [stopped, parked] {
            assert_eq!(agent["seconds"], 9);
            assert_eq!(agent["tokens"], 120);
            assert_eq!(agent["calls"], 3);
            assert_eq!(agent["model"], "provider-model");
        }
        let events = database.events_since("chat-1".into(), 0).await.unwrap();
        assert!(events.iter().any(|event| {
            event.kind == super::super::super::protocol::EventKind::AgentFinished
                && event.fields["agentId"] == "stop-me"
        }));
        assert!(events.iter().any(|event| {
            event.kind == super::super::super::protocol::EventKind::AgentProgress
                && event.fields["agentId"] == "park-me"
                && event.fields["state"] == "parked"
        }));
    }

    #[tokio::test]
    async fn a_chat_whose_agent_was_closed_reads_as_closed() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = Session {
            id: "chat-1".into(),
            provider: "claude".into(),
            external_id: Some("thread-1".into()),
            project_id: "project".into(),
            project_path: "/project".into(),
            cwd: "/project".into(),
            model: None,
            permission_mode: "default".into(),
            effort: None,
            collaboration_mode: None,
            profile: None,
            title: None,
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
        };
        database.create_session(session.clone()).await.unwrap();
        let (controls, _) = mpsc::unbounded_channel();
        let (_, ended) = mpsc::unbounded_channel();
        let mut driver = AcpDriver {
            shared_library: Default::default(),
            pending_guidance: None,
            provider: "claude",
            database: database.clone(),
            session,
            controls,
            ended,
            permissions: Arc::new(PermissionBroker::default()),
            elicitations: Arc::new(ElicitationBroker::default()),
            carries: Arc::new(AtomicU8::new(Carries::default().packed())),
            normalizer: Arc::new(Mutex::new(AcpNormalizer::default())),
            reconcile: Arc::new(|| Box::pin(async { Ok(json!({})) })),
            in_flight: Default::default(),
            _connection: Default::default(),
        };

        driver
            .run(&Command {
                kind: CommandKind::SessionClose,
                fields: serde_json::Map::from_iter([("sessionId".into(), json!("chat-1"))]),
            })
            .await
            .unwrap();

        assert_eq!(
            database
                .get_session("chat-1".into())
                .await
                .unwrap()
                .unwrap()
                .state,
            "dormant"
        );
        let status = database.session_status("chat-1".into()).await.unwrap().unwrap();
        assert_eq!((&status["state"], &status["label"]), (&json!("dormant"), &json!("Closed")));
    }

    #[test]
    fn a_mode_is_only_asked_for_when_the_agent_said_it_has_one() {
        let codex = json!({"currentModeId":"read-only","availableModes":[
            {"id":"read-only"},{"id":"agent"},{"id":"agent-full-access"}
        ]});
        assert!(offers_mode(&codex, modes_of("codex").to_agent("on-request")));
        assert!(!offers_mode(&codex, "shopping"));

        // goose answers session/new with no modes at all; there is nothing to
        // ask it for, and asking anyway is what killed the chat.
        let goose = json!({"currentModeId":Value::Null});
        assert!(!offers_mode(&goose, modes_of("local").to_agent("on-request")));
        assert!(!offers_mode(&json!({"availableModes":[]}), "on-request"));
    }

    /// Goose names modes of its own, and a new local chat is saved in neither.
    #[test]
    fn a_chat_is_told_of_a_lost_mode_only_where_its_adapter_said_what_the_mode_asks() {
        let (claude, local) = (provider_cli::adapter("claude"), provider_cli::adapter("local"));
        assert_eq!(mode_lost(local, "on-request", "auto"), None);
        assert_eq!(
            mode_lost(local, "approve", "auto").as_deref(),
            Some("This chat can't use the permission mode \"approve\": a local model doesn't offer it. The chat uses \"auto\".")
        );
        assert_eq!(
            mode_lost(claude, "auto", "default").as_deref(),
            Some("This chat can't use the permission mode \"Auto\": Claude doesn't offer it. The chat uses \"Default\".")
        );
    }

    #[test]
    fn acp_config_options_fill_the_existing_provider_neutral_menu() {
        let menu = menu_with_served_models(
            "codex",
            Path::new(""),
            None,
            &json!({
                "currentModeId":"agent", "availableModes":[
                    {"id":"read-only"},{"id":"agent"},{"id":"agent-full-access"}
                ]
            }),
            &json!([
                {"id":"model","category":"model","currentValue":"gpt-5.6-sol","options":[{"value":"gpt-5.6-sol","name":"GPT-5.6-Sol"}]},
                {"id":"reasoning_effort","category":"thought_level","currentValue":"high","options":[{"value":"high","name":"High"}]},
                {"id":"collaboration_mode","category":"collaboration_mode","currentValue":"plan","options":[{"value":"plan","name":"Plan"}]},
                {"id":"fast-mode","name":"Fast mode","description":"Run with lower latency","type":"boolean","currentValue":false}
            ]),
            &Value::Null,
            &json!(["stop", "say"]),
            &json!([{"name":"reviewer"}]),
            &json!([]),
        );
        let menu = menu_event("local", menu).unwrap();
        let menu = serde_json::to_value(menu).unwrap();
        assert_eq!(
            menu["permissionModes"],
            json!(["untrusted", "on-request", "never"])
        );
        assert_eq!(menu["models"][0]["value"], "gpt-5.6-sol");
        assert_eq!(menu["efforts"][0]["value"], "high");
        assert_eq!(menu["collaborationModes"][0]["value"], "plan");
        assert_eq!(menu["configOptions"][0]["id"], "fast-mode");
        assert_eq!(menu["configOptions"][0]["currentValue"], false);
        assert_eq!(menu["agentControls"], json!(["stop", "say"]));
        assert_eq!(menu["agentDefinitions"], json!([{"name":"reviewer"}]));
    }

    #[test]
    fn steering_uses_the_option_ids_the_agent_advertised() {
        let options = json!([
            {"id":"engine","category":"model","currentValue":"one"},
            {"id":"thinking_effort","category":"thought_level","currentValue":"high"},
            {"id":"teamwork","category":"collaboration_mode","currentValue":"solo"}
        ]);
        assert_eq!(
            config_option_id(&options, &ConfigTarget::Model).as_deref(),
            Some("engine")
        );
        assert_eq!(
            config_option_id(&options, &ConfigTarget::Effort).as_deref(),
            Some("thinking_effort")
        );
        assert_eq!(
            config_option_id(&options, &ConfigTarget::Collaboration).as_deref(),
            Some("teamwork")
        );
        assert_eq!(
            config_option_id(&options, &ConfigTarget::Exact("missing".into())),
            None
        );
    }

    #[test]
    fn slash_commands_are_validated_before_a_turn_is_persisted() {
        let commands = json!([
            {"name":"compact"},
            {"name":"$review","execution":"skill"}
        ]);
        let commands = commands.as_array().unwrap();
        assert_eq!(slash_name("  /compact  "), Some("compact"));
        assert_eq!(slash_name("/$review focus on safety"), Some("$review"));
        assert_eq!(slash_name("ordinary prose"), None);
        assert_eq!(slash_name("//not-a-command"), None);
        assert!(command_is_offered("compact", commands).is_ok());
        assert!(command_is_offered("$review", commands).is_ok());
        assert_eq!(
            command_is_offered("invented", commands).unwrap_err(),
            "/invented is not available in this session."
        );
        assert_eq!(
            command_is_offered("invented", &[]).unwrap_err(),
            "/invented is not available in this provider."
        );
    }

    #[test]
    fn a_menu_lists_every_model_the_provider_serves() {
        let menu = menu_with_served_models(
            "local",
            Path::new(""),
            Some("ollama::qwen3"),
            &json!({"currentModeId":"auto","availableModes":[{"id":"auto"}]}),
            &json!([
                {"id":"provider","currentValue":"ollama","options":[{"value":"ollama","name":"Ollama"},{"value":"openai","name":"OpenAI"}]},
                {"id":"model","category":"model","currentValue":"qwen3","options":[{"value":"qwen3","name":"qwen3"}]}
            ]),
            &json!([
                {"value":"ollama::qwen3","displayName":"qwen3","runtime":"ollama"},
                {"value":"openai-compatible::gemma","displayName":"gemma","runtime":"openai-compatible"}
            ]),
            &json!([]),
            &json!([]),
            &json!([]),
        );
        assert_eq!(menu["currentModel"], "ollama::qwen3");
        assert_eq!(menu["models"].as_array().unwrap().len(), 2);
        assert_eq!(menu["models"][1]["value"], "openai-compatible::gemma");
        assert!(menu["configOptions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|option| option["id"] != "provider"));
        assert_eq!(menu["agentControls"], json!([]));
    }

    fn form_of(provider: &str, schema: &Value) -> Form {
        crate::provider_cli::reader_of(provider).form(schema)
    }

    #[test]
    fn form_elicitation_schema_becomes_the_shared_question_contract() {
        let fields = elicitation_fields(
            &json!({"properties":{
                "choice":{"title":"Choice","description":"Pick one","oneOf":[
                    {"const":"a","title":"A"},{"const":"b","title":"B"}
                ]},
                "details":{"title":"Details","type":"string"}
            }}),
            &Form::default(),
            None,
        );
        assert_eq!(fields[0]["selection"], "single");
        assert_eq!(fields[0]["options"][1]["id"], "b");
        assert_eq!(fields[1]["selection"], "text");
        assert_eq!(fields[1]["allowCustom"], true);
    }

    /// Claude puts the choices of a question with several answers in `items`.
    #[test]
    fn a_question_with_several_answers_keeps_its_options() {
        let schema = json!({"properties":{
            "question_0":{"type":"array","title":"Checks","description":"Which checks?","items":{"anyOf":[
                {"const":"Unit tests","title":"Unit tests","description":"Fast",
                 "_meta":{"_claude/askUserQuestionOption":{"preview":"**Preview**"}}},
                {"const":"Browser tests","title":"Browser tests"}
            ]}},
            "levels":{"type":"array","title":"Levels","items":{"type":"integer","enum":[1,2]}}
        }});
        let fields = elicitation_fields(&schema, &form_of("claude", &schema), None);
        let options = |at: usize| fields[at]["options"].as_array().unwrap().iter().map(|option| option["id"].clone()).collect::<Vec<_>>();
        let checks = fields.iter().position(|field| field["id"] == "question_0").unwrap();
        assert_eq!(fields[checks]["selection"], "multiple");
        assert_eq!(options(checks), ["Unit tests", "Browser tests"], "OPTIONS MISSING from a question with several answers");
        assert_eq!(fields[checks]["options"][0]["description"], "Fast");
        assert_eq!(fields[checks]["options"][0]["preview"], "**Preview**");
        assert_eq!(fields[checks]["allowCustom"], false, "a free answer was offered that the agent does not take");
        assert_eq!(options(1 - checks), ["1", "2"]);
    }

    /// Stop and Interrupt end the agent's wait for an answer, not the question:
    /// the user can still answer it. A secret is never sent as a message, so a
    /// question for one closes with the agent's wait.
    #[tokio::test]
    async fn stopping_leaves_the_question_open_unless_it_is_for_a_secret() {
        // Codex marks a secret this way. The protocol takes no "password" format.
        for (meta, stays_open) in [(Value::Null, true), (json!({"codex":{"isSecret":true}}), false)] {
            let root = tempfile::tempdir().unwrap();
            let database = ChatDb::fixture(&root);
            let session = test_session("working");
            database.create_session(session.clone()).await.unwrap();
            let broker = Arc::new(ElicitationBroker::default());
            let mut field = json!({"type":"string","title":"Database"});
            if !meta.is_null() {
                field["_meta"] = meta;
            }
            let request = serde_json::from_value(json!({
                "sessionId":"remote-1", "mode":"form", "message":"Which database?",
                "requestedSchema":{"type":"object","properties":{"db":field},"required":["db"]}
            }))
            .unwrap();
            let answering = elicitation(request, database.clone(), "codex", session.id.clone(), broker.clone(), std::future::pending())
                .await
                .expect("the question is taken");
            broker.cancel_all().await;
            let reply = serde_json::to_value(answering.await.unwrap()).unwrap();
            assert_ne!(reply["action"], "accept", "the agent was told the question is answered");
            let page = database.transcript_items(session.id.clone(), None, 10).await.unwrap();
            let card = page.items.iter().find(|item| item["kind"] == "question").unwrap();
            assert!(card["answers"].is_null());
            if stays_open {
                assert_ne!(card["unanswered"], true, "QUESTION CLOSED by Stop");
            } else {
                assert_eq!(card["unanswered"], true, "a question for a secret is still open after Stop");
            }
        }
    }

    /// The id of the one question chat `session_id` has open.
    async fn asked_id(database: &ChatDb, session_id: &str) -> String {
        let open = database.open_questions(session_id.to_string()).await.unwrap();
        assert_eq!(open.len(), 1, "{open:?}");
        open[0]["id"].as_str().unwrap().to_string()
    }

    /// The agent gets the secret; the transcript only says one was given.
    #[tokio::test]
    async fn a_secret_answer_is_not_kept_in_the_transcript() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("working");
        database.create_session(session.clone()).await.unwrap();
        let broker = Arc::new(ElicitationBroker::default());
        let request = serde_json::from_value(json!({
            "sessionId":"remote-1", "mode":"form", "message":"Sign in to the registry",
            "requestedSchema":{"type":"object","properties":{
                "token":{"type":"string","title":"Token","_meta":{"codex":{"isSecret":true}}},
                "user":{"type":"string","title":"User"}
            }}
        }))
        .unwrap();
        let answering = elicitation(request, database.clone(), "codex", session.id.clone(), broker.clone(), std::future::pending()).await.expect("the question is taken");
        let id = asked_id(&database, &session.id).await;
        let in_transcript = broker
            .answer(&id, json!({"action":"accept","content":{"token":"hunter2","user":"sam"},"answers":[
                {"questionId":"token","optionIds":[],"customText":"hunter2","note":"hunter2 expires on Friday"},
                {"questionId":"user","optionIds":[],"customText":"sam"}
            ]}))
            .await
            .unwrap();
        let reply = serde_json::to_value(answering.await.unwrap()).unwrap();
        assert_eq!(reply["content"]["token"], "hunter2", "the agent did not get the secret");
        in_transcript.await.expect("the answer was not reported as stored");
        let events = serde_json::to_string(&database.events_since(session.id.clone(), 0).await.unwrap()).unwrap();
        assert!(!events.contains("hunter2"), "SECRET IN THE EVENTS: {events}");
        let page = database.transcript_items(session.id.clone(), None, 10).await.unwrap();
        let card = page.items.iter().find(|item| item["kind"] == "question").unwrap();
        assert!(!card.to_string().contains("hunter2"), "SECRET IN THE TRANSCRIPT: {card}");
        assert_eq!(card["answers"][0]["customText"], "••••••••", "the card does not say a secret was given: {card}");
        assert_eq!(card["answers"][1]["customText"], "sam");
    }

    /// An agent that ended before the answer reached it did not get the answer.
    #[tokio::test]
    async fn an_answer_the_agent_never_got_is_not_reported_as_stored() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("working");
        database.create_session(session.clone()).await.unwrap();
        let broker = Arc::new(ElicitationBroker::default());
        let request = serde_json::from_value(json!({
            "sessionId":"remote-1", "mode":"form", "message":"Which database?",
            "requestedSchema":{"type":"object","properties":{"db":{"type":"string","title":"Database"}}}
        }))
        .unwrap();
        let answering = elicitation(request, database.clone(), "codex", session.id.clone(), broker.clone(), std::future::pending()).await.expect("the question is taken");
        let id = asked_id(&database, &session.id).await;
        let in_transcript = broker.answer(&id, json!({"action":"accept","content":{"db":"pg"},"answers":[]})).await.unwrap();
        drop(answering);
        assert!(in_transcript.await.is_err(), "the answer was reported as stored");
        assert_eq!(database.open_questions(session.id.clone()).await.unwrap().len(), 1, "the question closed");
    }

    /// Nobody can answer a permission request the agent took back, and a
    /// question is then answered with a message.
    #[tokio::test]
    async fn a_request_the_agent_takes_back_waits_no_longer() {
        let root = tempfile::tempdir().unwrap();
        let database = ChatDb::fixture(&root);
        let session = test_session("working");
        database.create_session(session.clone()).await.unwrap();
        let broker = Arc::new(PermissionBroker::default());
        let taken_back = std::future::ready(());
        let answering = permission(asking_to_run_a_tool(), database.clone(), &session.provider, session.id.clone(), broker.clone(), normalizer(), taken_back)
            .await
            .unwrap();
        assert!(broker.is_pending("call-1").await);
        assert_eq!(serde_json::to_value(answering.await.unwrap()).unwrap()["outcome"]["outcome"], "cancelled");
        assert!(!broker.is_pending("call-1").await, "the request can still be answered");
        let events = database.events_since(session.id.clone(), 0).await.unwrap();
        let closed = events.iter().find(|event| event.kind == EventKind::AskResolved).expect("the card is closed");
        assert_eq!(closed.fields["chosen"], crate::workbench::lifecycle::NOBODY_ANSWERED);

        let broker = Arc::new(ElicitationBroker::default());
        let request = serde_json::from_value(json!({
            "sessionId":"remote-1", "mode":"form", "message":"Which database?",
            "requestedSchema":{"type":"object","properties":{"db":{"type":"string","title":"Database"}}}
        }))
        .unwrap();
        let answering = elicitation(request, database.clone(), "codex", session.id.clone(), broker.clone(), std::future::ready(())).await.unwrap();
        let id = asked_id(&database, &session.id).await;
        assert_eq!(serde_json::to_value(answering.await.unwrap()).unwrap()["action"], "decline");
        assert!(!broker.is_pending(&id).await, "the agent still waits");
        assert_eq!(asked_id(&database, &session.id).await, id, "the user can no longer answer the question");
    }

    /// A question asked while the user's message waited in the queue is not
    /// one they chose to pass over.
    #[tokio::test]
    async fn a_message_closes_only_the_questions_asked_before_it_was_written() {
        let broker = ElicitationBroker::default();
        let mut waits = Vec::new();
        for (id, asked_at) in [("before", 1_000), ("after", 3_000)] {
            let (answer, wait) = oneshot::channel();
            waits.push(wait);
            broker.pending.lock().await.insert(id.into(), PendingElicitation {
                answer,
                asked_at,
                schema: Some(json!({"type":"object"})),
                form: Form::default(),
            });
        }
        broker.dismiss_questions(2_000).await;
        assert!(!broker.is_pending("before").await, "the question asked before the message stayed open");
        assert!(broker.is_pending("after").await, "QUESTION CLOSED by a message older than it");
    }

    #[test]
    fn native_question_companions_fold_into_one_rich_shared_field() {
        let schema = json!({"properties":{
            "question_0":{
                "title":"Approach", "type":"string", "oneOf":[{
                    "const":"safe", "title":"Safe", "description":"Prefer safety",
                    "_meta":{"_claude/askUserQuestionOption":{"preview":"**Preview**"}}
                }]
            },
            "question_0_custom":{
                "type":"string", "title":"Other",
                "_meta":{"_askUserQuestionCustomAnswer":{
                    "questionId":"question_0", "isCustomAnswer":true
                }}
            }
        }});
        let form = form_of("claude", &schema);
        let fields = elicitation_fields(&schema, &form, Some("Which approach?"));
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0]["id"], "question_0");
        assert_eq!(fields[0]["prompt"], "Which approach?");
        assert_eq!(fields[0]["allowCustom"], true);
        assert_eq!(fields[0]["options"][0]["preview"], "**Preview**");

        assert!(form.notes);
        assert_eq!(form.own_words["question_0"], "question_0_custom");
        let content = question_answer_content(
            &[json!({
                "questionId":"question_0", "optionIds":["safe"],
                "customText":"A custom route", "note":"Keep the fallback"
            })],
            &form,
        );
        assert_eq!(content["question_0_custom"], "A custom route");
        assert_eq!(content["__atelier_note_question_0"], "Keep the fallback");
        assert!(!content.contains_key("question_0"));
    }

    #[test]
    fn a_written_answer_keeps_the_choices_ticked_beside_it() {
        let schema = json!({"properties":{
            "question_0":{"type":"array","items":{"anyOf":[{"const":"Unit tests"},{"const":"Browser tests"}]}},
            "question_1":{"type":"string","oneOf":[{"const":"Now"}]}
        }});
        let written = with_choices_written(&schema, &[
            json!({"questionId":"question_0", "optionIds":["Unit tests","Browser tests"], "customText":" Lint "}),
            json!({"questionId":"question_1", "optionIds":[], "customText":"Later"}),
        ]);
        assert_eq!(written[0]["customText"], "Unit tests, Browser tests, Lint");
        assert_eq!(written[1]["customText"], "Later");
        let ticked = json!({"questionId":"question_0", "optionIds":["Unit tests"]});
        assert_eq!(with_choices_written(&schema, std::slice::from_ref(&ticked)), [ticked]);
    }

    #[test]
    fn form_elicitation_preserves_typed_primitives_and_constants() {
        let schema = json!({"properties":{
            "enabled":{"title":"Enabled","type":"boolean"},
            "retries":{"title":"Retries","type":"integer"},
            "ratio":{"title":"Ratio","type":"number"},
            "levels":{"title":"Levels","type":"array","items":{"type":"integer"},"enum":[1,2]},
            "choice":{"title":"Choice","oneOf":[{"const":7,"title":"Seven"},{"const":"auto","title":"Automatic"}]}
        }});
        let fields = elicitation_fields(&schema, &Form::default(), None);
        let field = |id: &str| fields.iter().find(|field| field["id"] == id).unwrap();
        assert_eq!(
            field("enabled")["options"],
            json!([{"id":"true","label":"Yes"},{"id":"false","label":"No"}])
        );
        assert_eq!(field("levels")["selection"], "multiple");
        assert_eq!(field("levels")["options"][0]["id"], "1");
        assert_eq!(field("choice")["options"][0]["id"], "7");
        let typed = typed_elicitation_content(
            &schema,
            &json!({
                "enabled":"true", "retries":"3", "ratio":"0.5", "levels":["1","2"], "choice":"7"
            }),
        );
        assert_eq!(
            typed,
            json!({"enabled":true,"retries":3,"ratio":0.5,"levels":[1,2],"choice":7})
        );
    }

    #[test]
    fn codex_mode_names_round_trip_without_changing_the_frontend_contract() {
        let modes = modes_of("codex");
        for mode in ["untrusted", "on-request", "never"] {
            assert_eq!(modes.from_agent(modes.to_agent(mode)), mode);
        }
    }

    fn meta_of(provider: &str) -> Meta {
        session_meta(provider_cli::find(&ProviderId::stored(provider)).unwrap(), "shared policy", Path::new("/no-account"))
    }

    #[test]
    fn session_policy_metadata_keeps_a_provider_neutral_copy() {
        let codex = meta_of("codex");
        assert_eq!(codex["atelier"]["sessionPolicy"], "shared policy");
        assert!(!codex.contains_key("systemPrompt"));

        let claude = meta_of("claude");
        assert_eq!(claude["atelier"]["sessionPolicy"], "shared policy");
        assert_eq!(claude["systemPrompt"]["type"], "preset");
        assert_eq!(claude["systemPrompt"]["preset"], "claude_code");
        assert_eq!(claude["systemPrompt"]["append"], "shared policy");
    }

    #[test]
    fn acp_claude_uses_atelier_style_without_replacing_other_native_settings() {
        let claude = meta_of("claude");
        assert_eq!(claude["claudeCode"]["options"]["settings"]["outputStyle"], "default");
        assert_eq!(claude["systemPrompt"]["append"], "shared policy");
        for provider in ["codex", "local"] {
            assert!(!meta_of(provider).contains_key("claudeCode"));
        }
    }

    /// Measured against the pinned claude adapter (0.73.0): a `session/load`
    /// answers with the `Task` call and its result when this promise is
    /// absent, and drops both when it is there — so a replay must not make it.
    #[test]
    fn only_a_driven_chat_offers_to_host_a_subagent() {
        let live = initialize_request(true).expect("live handshake");
        let replay = initialize_request(false).expect("replay handshake");
        let air = "/clientCapabilities/_meta/jetbrains/air/capabilities";

        assert_eq!(
            live.params().pointer(air),
            Some(&json!(["nativeSubagentSessions"]))
        );
        assert!(replay.params().pointer(air).is_none());
        // Everything else a replay needs is unchanged, the
        // transcript of a subagent included.
        for handshake in [&live, &replay] {
            assert_eq!(
                handshake.params().pointer("/clientCapabilities/_meta/subagent-transcript"),
                Some(&json!(true))
            );
            // Beside the real capabilities, where the adapters this app ships
            // read it, AND under `_meta`, where the protocol says an extension
            // lives. `subagents` is not a field of the spec's client
            // capabilities (bw-t26l.20).
            assert_eq!(
                handshake.params().pointer("/clientCapabilities/subagents"),
                Some(&json!({}))
            );
            assert_eq!(
                handshake.params().pointer("/clientCapabilities/_meta/subagents"),
                Some(&json!({}))
            );
            assert_eq!(handshake.params()["protocolVersion"], json!(SPEAKS));
        }
    }

    /// The handshake NEGOTIATES: the agent answers with the version it will
    /// actually use, not necessarily the one it was asked for. Nothing read
    /// that answer, so an agent speaking something else was carried on with and
    /// the failure surfaced later as nonsense mid-turn (bw-t26l.20).
    #[test]
    fn an_agent_speaking_another_acp_is_stopped_at_the_door() {
        // The pre-release version, which this app has never spoken.
        let refused = agreed_version(&json!({"protocolVersion": 0}))
            .expect_err("version 0 is not version 1");
        let said = refused.to_string();
        assert!(said.contains("agent uses 0"), "{said}");
        assert!(said.contains("Atelier supports 1"), "{said}");

        agreed_version(&json!({"protocolVersion": 1})).expect("the ACP version Atelier supports");
        // Only a STATED mismatch refuses: an adapter that omits the field has
        // not said it is speaking something else.
        agreed_version(&json!({"agentCapabilities": {}})).expect("silence is not a mismatch");
    }
}

//! Where the agents of the chats reach the connectors: one MCP server for each
//! connector (the Streamable HTTP transport), at `/api/connectors/mcp/<id>`.
//!
//! A chat has a token of its own, which works while its agent runs. Who has a
//! connector, and what it may do, is read again for every request, so taking
//! one away works at once. The sign-in itself never leaves this program.

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::extract::Path;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::future::BoxFuture;
use futures::stream::{AbortHandle, Abortable};
use futures::{FutureExt, StreamExt};
use serde_json::{json, Value};

use super::chat::{Place, Plan};
use super::definitions::Server;
use super::store::{self, Access, Connector, Tools};
use super::upstream::{self, CallError, Upstream, VERSION};
use super::now_ms;
use crate::provider_cli::mcp::ServedServer;
use crate::search::agent::{tool_error, VERSIONS};

/// The largest call a tool takes, with a file in it.
pub const LARGEST: usize = 64 * 1024 * 1024;
/// How old a list of tools may be before it is read again.
const FRESH: Duration = Duration::from_secs(600);
/// The same for a server that is a program: it is started to be asked.
const FRESH_OF_PROGRAM: Duration = Duration::from_secs(24 * 60 * 60);
/// An answer that takes longer is streamed: some agents give up on a request
/// that has not begun to answer after a minute.
const SOON: Duration = Duration::from_secs(5);
/// How often a stream says that it is still there.
const ALIVE: Duration = Duration::from_secs(15);

/// A chat whose agent runs.
struct Open {
    /// Which of two agents of one chat started last.
    order: u64,
    place: Place,
    plan: Plan,
    upstreams: Mutex<HashMap<String, Arc<Upstream>>>,
    /// The requests being answered, to stop one the agent gives up.
    running: Mutex<HashMap<Request, AbortHandle>>,
}

/// A request of the agent: the connector, and the id the agent gave it.
type Request = (String, String);

/// A request while it is being answered.
struct Running {
    chat: Arc<Open>,
    request: Request,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.chat.running().remove(&self.request);
    }
}

impl Open {
    fn running(&self) -> MutexGuard<'_, HashMap<Request, AbortHandle>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The chat's own connection to a connector: a program starts in the
    /// chat's folder, and a service may keep something for each session.
    fn upstream(&self, id: &str) -> Arc<Upstream> {
        let place = upstream::Place { cwd: Some(PathBuf::from(&self.place.cwd)), chat: Some(self.place.session.clone()) };
        let mut upstreams = self.upstreams.lock().unwrap_or_else(PoisonError::into_inner);
        upstreams.entry(id.to_string()).or_insert_with(|| Arc::new(Upstream::new(id, place))).clone()
    }
}

/// By token.
fn open() -> MutexGuard<'static, HashMap<String, Arc<Open>>> {
    static OPEN: OnceLock<Mutex<HashMap<String, Arc<Open>>>> = OnceLock::new();
    OPEN.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

/// The way a chat's agent has to its connectors. It is closed when this is
/// dropped, and the programs started for the chat end.
pub struct Opened {
    token: String,
    file: PathBuf,
    servers: Vec<ServedServer>,
}

impl Opened {
    pub fn servers(&self) -> &[ServedServer] {
        &self.servers
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        // Dropped after the lock is let go of.
        let _closed = open().remove(&self.token);
        let _ = std::fs::remove_file(&self.file);
    }
}

/// Let the agent of a chat reach what it is given.
pub fn start(place: Place, plan: Plan) -> Result<Opened, String> {
    static ORDER: AtomicU64 = AtomicU64::new(0);
    let random = || uuid::Uuid::new_v4().simple().to_string();
    let token = format!("{}{}", random(), random());
    let file = store::tokens_folder()?.join(format!("{}.json", random()));
    if !plan.servers.is_empty() {
        store::write_private(&file, &json!({"Authorization": format!("Bearer {token}")}))?;
    }
    let served = |server: &super::chat::Given| ServedServer {
        name: server.name.clone(),
        url: format!("http://127.0.0.1:{}/api/connectors/mcp/{}", super::port(), server.id),
        token: token.clone(),
        token_file: file.clone(),
    };
    let servers = plan.servers.iter().map(served).collect();
    let order = ORDER.fetch_add(1, Ordering::Relaxed);
    let chat = Open { order, place, plan, upstreams: Mutex::default(), running: Mutex::default() };
    open().insert(token.clone(), Arc::new(chat));
    Ok(Opened { token, file, servers })
}

/// What an earlier run of the server left behind.
pub fn clear() {
    let files = store::tokens_folder().ok().and_then(|folder| std::fs::read_dir(folder).ok());
    for file in files.into_iter().flatten().flatten() {
        let _ = std::fs::remove_file(file.path());
    }
}

/// The chats with an agent, and what each was started with.
pub fn open_chats() -> Vec<(Place, Plan)> {
    let mut newest: HashMap<String, Arc<Open>> = HashMap::new();
    for chat in open().values() {
        let held = newest.entry(chat.place.session.clone()).or_insert_with(|| chat.clone());
        if held.order < chat.order {
            *held = chat.clone();
        }
    }
    newest.into_values().map(|chat| (chat.place.clone(), chat.plan.clone())).collect()
}

/// What the agent of a chat was started with, while it runs.
pub fn given(session: &str) -> Option<Plan> {
    open_chat(session).map(|(_, plan)| plan)
}

/// A chat with an agent, and what that was started with.
pub fn open_chat(session: &str) -> Option<(Place, Plan)> {
    let chats = open();
    let newest = chats.values().filter(|chat| chat.place.session == session).max_by_key(|chat| chat.order)?;
    Some((newest.place.clone(), newest.plan.clone()))
}

/// Whether a tool only reads: its server says so, or the definition does for a
/// server that does not say.
pub fn reads(connector: &Connector, tool: &Value) -> bool {
    let listed = || connector.definition().is_some_and(|service| service.read_tools.iter().any(|name| tool["name"] == json!(name)));
    tool["annotations"]["readOnlyHint"] == json!(true) || listed()
}

pub fn allowed(connector: &Connector, tool: &Value) -> bool {
    connector.access == Access::Write || reads(connector, tool)
}

/// A JSON-RPC error, or a refusal the agent reads.
enum Refusal {
    Error(Value),
    Said(String),
}

impl Refusal {
    fn of(error: CallError, connector: &Connector) -> Self {
        match error {
            CallError::Rpc(error) => Self::Error(error),
            CallError::SignedOut => Self::Said(format!(
                "{} is signed out. Run `atelier connector show {}`: the user can sign in right in this chat.",
                connector.said(),
                connector.agent_name
            )),
            CallError::Failed(why) => Self::Said(why),
        }
    }
}

fn error(code: i64, message: impl Into<String>) -> Refusal {
    Refusal::Error(json!({"code": code, "message": message.into()}))
}

/// The tools as they were read last, or as the server lists them now.
async fn tools(upstream: &Arc<Upstream>, connector: &Connector) -> Result<Tools, Refusal> {
    match store::tools(&connector.id) {
        Some(tools) => Ok(tools),
        None => upstream.read_tools().await.map_err(|error| Refusal::of(error, connector)),
    }
}

/// Read the tools again when the list is old, without waiting for it. A program
/// can have other tools in another folder, and all chats share the list, so it
/// is asked outside the chat.
fn refresh(upstream: &Arc<Upstream>, connector: &Connector, at: u64) {
    static READING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    fn reading() -> MutexGuard<'static, HashSet<String>> {
        READING.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
    }
    let (upstream, fresh) = match connector.server {
        Server::Remote { .. } => (upstream.clone(), FRESH),
        Server::Local { .. } => (Arc::new(Upstream::new(&connector.id, upstream::Place::default())), FRESH_OF_PROGRAM),
    };
    let is_old = now_ms().saturating_sub(at) > fresh.as_millis() as u64;
    let id = connector.id.clone();
    if !is_old || !reading().insert(id.clone()) {
        return;
    }
    tokio::spawn(async move {
        let _ = upstream.read_tools().await;
        reading().remove(&id);
    });
}

fn hello(connector: &Connector, tools: &Tools, asked: &Value) -> Value {
    let version = asked["protocolVersion"].as_str().filter(|asked| VERSIONS.contains(asked)).unwrap_or(VERSION);
    let mut capabilities = json!({"tools": {}});
    // What a server tells its client by itself has no way here, so nothing
    // that depends on it is offered.
    for name in ["resources", "prompts", "completions"] {
        if tools.capabilities[name].is_object() {
            capabilities[name] = json!({});
        }
    }
    let mut hello = json!({
        "protocolVersion": version,
        "capabilities": capabilities,
        "serverInfo": {"name": connector.agent_name, "title": connector.title(), "version": env!("CARGO_PKG_VERSION")},
    });
    if let Some(instructions) = &tools.instructions {
        hello["instructions"] = json!(instructions);
    }
    hello
}

async fn call(upstream: Arc<Upstream>, connector: Connector, mut params: Value) -> Result<Value, Refusal> {
    let name = params["name"].as_str().ok_or_else(|| error(-32602, "Name the tool."))?.to_string();
    let known = |tools: &Tools| tools.tools.iter().find(|tool| tool["name"] == json!(name)).cloned();
    let mut listed = tools(&upstream, &connector).await?;
    let mut tool = known(&listed);
    if connector.access == Access::Read {
        // One that was added since the list was read.
        if tool.is_none() {
            let read = match connector.server {
                Server::Remote { .. } => upstream.read_tools().await,
                Server::Local { .. } => upstream.list_tools().await,
            };
            listed = read.map_err(|error| Refusal::of(error, &connector))?;
            tool = known(&listed);
        }
        let tool = tool.ok_or_else(|| error(-32602, format!("Unknown tool: {name}")))?;
        if !allowed(&connector, &tool) {
            return Err(Refusal::Said(format!(
                "{} is read-only, and {name} can make changes. `atelier connector show {}` shows the user its access.",
                connector.said(),
                connector.agent_name
            )));
        }
    }
    // It names the chat to the agent's own client, not to a service.
    if let Some(params) = params.as_object_mut() {
        params.remove("_meta");
    }
    let answer = upstream.request("tools/call", params).await.map_err(|error| Refusal::of(error, &connector));
    refresh(&upstream, &connector, listed.at);
    answer
}

async fn answer(upstream: Arc<Upstream>, connector: Connector, method: String, mut params: Value) -> Result<Value, Refusal> {
    match method.as_str() {
        "initialize" => Ok(hello(&connector, &tools(&upstream, &connector).await?, &params)),
        "ping" => Ok(json!({})),
        "tools/list" => {
            let listed = tools(&upstream, &connector).await?;
            // A program is not started only to list its tools again.
            if matches!(connector.server, Server::Remote { .. }) {
                refresh(&upstream, &connector, listed.at);
            }
            let tools: Vec<Value> = listed.tools.into_iter().filter(|tool| allowed(&connector, tool)).collect();
            Ok(json!({"tools": tools}))
        }
        "tools/call" => call(upstream, connector, params).await,
        "resources/list" | "resources/templates/list" | "resources/read" | "prompts/list" | "prompts/get" | "completion/complete" => {
            if let Some(params) = params.as_object_mut() {
                params.remove("_meta");
            }
            upstream.request(&method, params).await.map_err(|error| Refusal::of(error, &connector))
        }
        _ => Err(error(-32601, format!("No method {method}"))),
    }
}

fn message(id: &Value, method: &str, answered: Result<Value, Refusal>) -> Value {
    match answered {
        Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
        Err(Refusal::Error(error)) => json!({"jsonrpc":"2.0","id":id,"error":error}),
        // The agent reads what a tool says. An error of the protocol may only
        // be logged.
        Err(Refusal::Said(why)) if method == "tools/call" => json!({"jsonrpc":"2.0","id":id,"result":tool_error(&why)}),
        Err(Refusal::Said(why)) => json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":why}}),
    }
}

/// Answer as JSON, or as a stream of events when that takes long.
async fn sent(mut work: BoxFuture<'static, Value>, streams: bool) -> Response {
    if !streams {
        return Json(work.await).into_response();
    }
    if let Ok(answer) = tokio::time::timeout(SOON, &mut work).await {
        return Json(answer).into_response();
    }
    let events = futures::stream::unfold(Some(work), |work| async move {
        let mut work = work?;
        Some(match tokio::time::timeout(ALIVE, &mut work).await {
            Ok(answer) => (format!("event: message\ndata: {answer}\n\n"), None),
            Err(_) => (": waiting\n\n".to_string(), Some(work)),
        })
    });
    let headers = [(header::CONTENT_TYPE, "text/event-stream"), (header::CACHE_CONTROL, "no-cache")];
    (headers, Body::from_stream(events.map(Ok::<_, Infallible>))).into_response()
}

/// POST /api/connectors/mcp/:id
pub async fn mcp(Path(id): Path<String>, headers: HeaderMap, Json(asked): Json<Value>) -> Response {
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default();
    let token = text(header::AUTHORIZATION).strip_prefix("Bearer ").unwrap_or_default().trim();
    let Some(chat) = open().get(token).cloned() else {
        return (StatusCode::UNAUTHORIZED, "No chat is open with this token.").into_response();
    };
    if asked.is_array() {
        return (StatusCode::BAD_REQUEST, "One message at a time.").into_response();
    }
    // A notification, or an answer to something never asked: nothing to say.
    let (Some(call), Some(method)) = (asked.get("id").cloned(), asked["method"].as_str().map(str::to_string)) else {
        if asked["method"] == "notifications/cancelled" {
            if let Some(running) = chat.running().get(&(id, asked["params"]["requestId"].to_string())) {
                running.abort();
            }
        }
        return StatusCode::ACCEPTED.into_response();
    };
    let saved = match store::read() {
        Ok(saved) => saved,
        Err(why) => return Json(message(&call, &method, Err(Refusal::Said(why)))).into_response(),
    };
    let refused = match saved.find(&id) {
        None => Some(store::gone()),
        Some(connector) if !connector.reach.has(&chat.place.account, &chat.place.project) => {
            Some(format!("{} was removed from this chat in Atelier.", connector.said()))
        }
        Some(_) => None,
    };
    let (None, Some(connector)) = (&refused, saved.find(&id).cloned()) else {
        return Json(message(&call, &method, Err(Refusal::Said(refused.unwrap_or_else(store::gone))))).into_response();
    };
    let streams = text(header::ACCEPT).contains("text/event-stream");
    let params = asked["params"].clone();
    let upstream = chat.upstream(&id);
    let params = if params.is_object() { params } else { json!({}) };
    let (stop, stopped) = AbortHandle::new_pair();
    let running = Running { chat: chat.clone(), request: (id, call.to_string()) };
    chat.running().insert(running.request.clone(), stop);
    let work = async move {
        let _running = running;
        let answered = Abortable::new(answer(upstream, connector, method.clone(), params), stopped).await;
        message(&call, &method, answered.unwrap_or_else(|_| Err(error(-32800, "The request was cancelled."))))
    };
    sent(work.boxed(), streams).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connector(access: Access) -> Connector {
        serde_json::from_value(json!({
            "id": "c", "name": "Notes", "agentName": "notes", "server": {"url": "https://notes.example/mcp"}, "access": access,
        }))
        .unwrap()
    }

    #[test]
    fn read_only_leaves_out_every_tool_that_does_not_say_it_reads() {
        let (search, archive) = (json!({"name":"search","annotations":{"readOnlyHint":true}}), json!({"name":"archive"}));
        let kept = |access| [&search, &archive].map(|tool| allowed(&connector(access), tool));
        assert_eq!(kept(Access::Read), [true, false]);
        assert_eq!(kept(Access::Write), [true, true]);
    }
}

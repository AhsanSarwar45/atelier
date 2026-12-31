//! A connection to one MCP server, for one chat: over HTTP to a service, or
//! over stdio to a program started here.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures::StreamExt;
use reqwest::header::{self, HeaderMap};
use reqwest::{Response, StatusCode, Url};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::ChildStdin;
use tokio::sync::oneshot;

use super::credentials::{self, Refused, Signed};
use super::definitions::Server;
use super::store::{self, Connector, State, Tools};
use super::{net, now_ms};
use crate::launch::{self, Group};

/// The revision of the protocol Atelier asks a server for.
pub const VERSION: &str = "2025-11-25";
pub const ACCEPT: &str = "application/json, text/event-stream";
/// How long a server has to say hello, or to list its tools.
const LIST_WITHIN: Duration = Duration::from_secs(45);
/// A program may have to be downloaded first (`npx`).
const START_WITHIN: Duration = Duration::from_secs(100);
/// How long one tool call may take.
const CALL_WITHIN: Duration = Duration::from_secs(15 * 60);
/// The longest wait a busy service is given before its call is tried again.
const LONGEST_WAIT: Duration = Duration::from_secs(10);
/// A list with more pages than this does not end.
const PAGES: usize = 50;
/// How much of what a program wrote to its error stream is kept.
const SAID: usize = 2000;

pub fn client_info() -> Value {
    json!({"name": "atelier", "title": "Atelier", "version": env!("CARGO_PKG_VERSION")})
}

#[derive(Clone, Debug)]
pub enum CallError {
    /// The server answered with a JSON-RPC error, which is passed on.
    Rpc(Value),
    SignedOut,
    Failed(String),
}

impl From<Refused> for CallError {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::SignedOut => Self::SignedOut,
            Refused::Failed(why) => Self::Failed(why),
        }
    }
}

/// Where a program is started, and for which chat.
#[derive(Clone, Debug, Default)]
pub struct Place {
    pub cwd: Option<PathBuf>,
    pub chat: Option<String>,
}

/// What a server said about itself.
#[derive(Clone, Debug, Default)]
struct Hello {
    capabilities: Value,
    instructions: Option<String>,
}

enum Session {
    Remote(Remote),
    Local(Local),
}

/// One connection. It is opened by its first request, and again when the
/// server has forgotten it.
pub struct Upstream {
    connector: String,
    /// The connector itself, with a sign-in that is being tried.
    draft: Option<Connector>,
    place: Place,
    session: tokio::sync::Mutex<Option<Arc<Session>>>,
}

impl Upstream {
    pub fn new(connector: &str, place: Place) -> Self {
        Self { connector: connector.into(), draft: None, place, session: Default::default() }
    }

    /// To a connector whose sign-in is being tried. Nothing is saved.
    pub fn draft(connector: Connector) -> Self {
        Self { connector: connector.id.clone(), draft: Some(connector), place: Place::default(), session: Default::default() }
    }

    fn connector(&self) -> Result<Connector, CallError> {
        if let Some(draft) = &self.draft {
            return Ok(draft.clone());
        }
        let saved = store::read().map_err(CallError::Failed)?;
        saved.find(&self.connector).cloned().ok_or_else(|| CallError::Failed(store::gone()))
    }

    /// Ask the server one thing. How it went is noted on a saved connector.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, CallError> {
        let connector = self.connector()?;
        let answer = self.ask(&connector, method, &params).await;
        if self.draft.is_some() {
            return answer;
        }
        match &answer {
            Ok(_) | Err(CallError::Rpc(_)) => store::note_state(&connector.id, State::Connected, None),
            Err(CallError::SignedOut) => store::note_state(&connector.id, State::SignedOut, None),
            Err(CallError::Failed(why)) => tracing::info!(connector = %connector.id, %method, %why, "A connector did not answer"),
        }
        answer
    }

    async fn ask(&self, connector: &Connector, method: &str, params: &Value) -> Result<Value, CallError> {
        let within = if method == "tools/call" { CALL_WITHIN } else { LIST_WITHIN };
        let mut again = true;
        loop {
            let session = self.open(connector).await?;
            let asked = match &*session {
                Session::Remote(remote) => remote.ask(connector, method, params, within).await,
                Session::Local(local) => local.ask(method, params, within).await,
            };
            match asked {
                Ok(answer) => return Ok(answer),
                Err(Trouble::Call(error)) => return Err(error),
                // The call was not run: the server does not know the session.
                Err(Trouble::Forgotten(_)) if again => {
                    again = false;
                    self.close(&session).await;
                }
                Err(Trouble::Forgotten(why)) => return Err(CallError::Failed(why)),
            }
        }
    }

    async fn close(&self, ended: &Arc<Session>) {
        let mut held = self.session.lock().await;
        if held.as_ref().is_some_and(|session| Arc::ptr_eq(session, ended)) {
            *held = None;
        }
    }

    async fn open(&self, connector: &Connector) -> Result<Arc<Session>, CallError> {
        let mut held = self.session.lock().await;
        if let Some(session) = held.as_ref() {
            let good = match &**session {
                Session::Remote(remote) => credentials::headers(connector, None).await?.sign_in == remote.sign_in,
                Session::Local(local) => !local.ended.load(Ordering::Relaxed),
            };
            if good {
                return Ok(session.clone());
            }
        }
        *held = None;
        let session = Arc::new(match &connector.server {
            Server::Remote { url } => Session::Remote(Remote::open(connector, url).await?),
            Server::Local { command, args } => Session::Local(Local::open(connector, command, args, &self.place).await?),
        });
        *held = Some(session.clone());
        Ok(session)
    }

    /// Read the server's tools, and save them for a saved connector.
    pub async fn read_tools(&self) -> Result<Tools, CallError> {
        let read = self.list_tools().await?;
        if self.draft.is_none() {
            store::save_tools(&self.connector, &read).map_err(CallError::Failed)?;
        }
        Ok(read)
    }

    /// Ask the server for its tools.
    pub async fn list_tools(&self) -> Result<Tools, CallError> {
        let mut tools: Vec<Value> = Vec::new();
        let mut params = json!({});
        for _ in 0..PAGES {
            let page = self.request("tools/list", params).await?;
            tools.extend(page["tools"].as_array().into_iter().flatten().filter(|tool| tool["name"].is_string()).cloned());
            match page["nextCursor"].as_str() {
                Some(next) if !next.is_empty() => params = json!({"cursor": next}),
                _ => break,
            }
        }
        let hello = match self.session.lock().await.as_deref() {
            Some(Session::Remote(remote)) => remote.hello.clone(),
            Some(Session::Local(local)) => local.hello.clone(),
            None => Hello::default(),
        };
        Ok(Tools { tools, capabilities: hello.capabilities, instructions: hello.instructions, at: now_ms() })
    }
}

/// Connect to a connector, outside any chat, and read its tools. How it went
/// is noted on the connector.
pub async fn check(id: &str) -> Result<Tools, CallError> {
    let checked = Upstream::new(id, Place::default()).read_tools().await;
    if let Err(CallError::Failed(why)) = &checked {
        store::note_state(id, State::Failed, Some(why.clone()));
    }
    checked
}

enum Trouble {
    Call(CallError),
    /// The server does not know the session, and what it or Atelier says of it.
    Forgotten(String),
}

impl From<CallError> for Trouble {
    fn from(error: CallError) -> Self {
        Self::Call(error)
    }
}

fn failed(why: impl Into<String>) -> Trouble {
    Trouble::Call(CallError::Failed(why.into()))
}

fn hello_params() -> Value {
    json!({"protocolVersion": VERSION, "capabilities": {}, "clientInfo": client_info()})
}

fn hello_of(answer: &Value) -> Hello {
    Hello { capabilities: answer["capabilities"].clone(), instructions: answer["instructions"].as_str().map(str::to_string) }
}

/// The result or the error of a JSON-RPC answer.
fn settled(mut message: Value) -> Result<Value, Trouble> {
    match message.get_mut("error").map(Value::take) {
        Some(error) if !error.is_null() => Err(Trouble::Call(CallError::Rpc(error))),
        _ => Ok(message["result"].take()),
    }
}

fn post(url: &str, session: &HeaderMap, signed: &HeaderMap, message: &Value) -> reqwest::RequestBuilder {
    net::client().post(url).header(header::ACCEPT, ACCEPT).headers(session.clone()).headers(signed.clone()).json(message)
}

/// A server at an address (the Streamable HTTP transport).
struct Remote {
    /// As it was when the session began, to sign the end of it.
    connector: Connector,
    url: String,
    name: String,
    /// The headers that go with every request of this session.
    session: HeaderMap,
    sign_in: String,
    hello: Hello,
    next: AtomicU64,
}

impl Remote {
    async fn open(connector: &Connector, url: &str) -> Result<Self, CallError> {
        let mut remote = Self {
            connector: connector.clone(),
            url: url.into(),
            name: connector.name.clone(),
            session: HeaderMap::new(),
            sign_in: String::new(),
            hello: Hello::default(),
            next: AtomicU64::new(1),
        };
        let opened = async {
            let id = remote.next.fetch_add(1, Ordering::Relaxed);
            let (signed, mut answer) = remote.send(connector, id, "initialize", &hello_params(), LIST_WITHIN).await?;
            let session = answer.headers_mut().remove("mcp-session-id");
            let said = settled(remote.message(answer, id).await?)?;
            Ok::<_, Trouble>((signed, session, said))
        };
        let (signed, session, said) = match tokio::time::timeout(LIST_WITHIN, opened).await {
            Err(_) => return Err(CallError::Failed(format!("{} did not answer in time.", connector.name))),
            Ok(Err(Trouble::Call(error))) => return Err(error),
            Ok(Err(Trouble::Forgotten(why))) => return Err(CallError::Failed(why)),
            Ok(Ok(opened)) => opened,
        };
        remote.sign_in = signed.sign_in;
        remote.hello = hello_of(&said);
        remote.session.extend(session.map(|session| (header::HeaderName::from_static("mcp-session-id"), session)));
        let version = said["protocolVersion"].as_str().unwrap_or(VERSION);
        if let Ok(version) = version.parse() {
            remote.session.insert("mcp-protocol-version", version);
        }
        // Some servers refuse every request until they have had this one.
        let ready = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
        let told = remote.post(&signed.headers, &ready).timeout(net::SHORT).send().await;
        if let Err(error) = told {
            return Err(CallError::Failed(net::unreachable(url, &error)));
        }
        Ok(remote)
    }

    fn post(&self, signed: &HeaderMap, message: &Value) -> reqwest::RequestBuilder {
        post(&self.url, &self.session, signed, message)
    }

    fn has_session(&self) -> bool {
        self.session.contains_key("mcp-session-id")
    }

    async fn ask(&self, connector: &Connector, method: &str, params: &Value, within: Duration) -> Result<Value, Trouble> {
        let asked = async {
            let id = self.next.fetch_add(1, Ordering::Relaxed);
            let mut given_up = GivenUp { remote: self, id, answered: false };
            let answer = match self.send(connector, id, method, params, within).await {
                Ok((_, answer)) => self.message(answer, id).await,
                Err(trouble) => Err(trouble),
            };
            given_up.answered = true;
            settled(answer?)
        };
        tokio::time::timeout(within, asked).await.unwrap_or_else(|_| Err(failed(format!("{} did not answer in time.", self.name))))
    }

    /// Send a request and hand back the answer, which may still be arriving. A
    /// refused token is renewed once, and a busy server is asked twice.
    async fn send(
        &self,
        connector: &Connector,
        id: u64,
        method: &str,
        params: &Value,
        within: Duration,
    ) -> Result<(Signed, Response), Trouble> {
        net::check(&self.url).map_err(failed)?;
        let message = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        let mut signed = credentials::headers(connector, None).await.map_err(CallError::from)?;
        let (mut renewed, mut waited) = (false, false);
        loop {
            let answer = self
                .post(&signed.headers, &message)
                .timeout(within)
                .send()
                .await
                .map_err(|error| failed(net::unreachable(&self.url, &error)))?;
            match answer.status() {
                status if status.is_success() => return Ok((signed, answer)),
                StatusCode::UNAUTHORIZED if !renewed => {
                    renewed = true;
                    signed = credentials::headers(connector, Some(&signed)).await.map_err(CallError::from)?;
                }
                StatusCode::UNAUTHORIZED => return Err(CallError::SignedOut.into()),
                StatusCode::NOT_FOUND if self.has_session() => return Err(Trouble::Forgotten(format!("{} ended the connection.", self.name))),
                StatusCode::TOO_MANY_REQUESTS if !waited => {
                    waited = true;
                    let wait = answer.headers().get(header::RETRY_AFTER).and_then(|value| value.to_str().ok()?.parse().ok());
                    let wait = Duration::from_secs(wait.unwrap_or(1));
                    if wait > LONGEST_WAIT {
                        return Err(failed(format!("{} takes no more requests for the next {} seconds.", self.name, wait.as_secs())));
                    }
                    tokio::time::sleep(wait).await;
                }
                status => return Err(self.refusal(status, answer).await),
            }
        }
    }

    async fn refusal(&self, status: StatusCode, answer: Response) -> Trouble {
        if status.is_redirection() {
            let to = answer.headers().get(header::LOCATION).and_then(|value| value.to_str().ok()).unwrap_or_default();
            let to = Url::parse(&self.url).and_then(|url| url.join(to)).map(String::from).unwrap_or_default();
            return failed(format!("{} has moved to {to}.", self.name));
        }
        let body = net::body(answer, 1024 * 1024).await.unwrap_or_default();
        // The answer for this is 404, and several servers give 400.
        let names_session = || String::from_utf8_lossy(&body).to_ascii_lowercase().contains("session");
        if status == StatusCode::BAD_REQUEST && self.has_session() && names_session() {
            return Trouble::Forgotten(format!("{} does not accept the session it gave.", self.name));
        }
        let said = serde_json::from_slice::<Value>(&body).unwrap_or_default();
        if said["error"]["message"].is_string() && said["jsonrpc"].is_string() {
            return Trouble::Call(CallError::Rpc(said["error"].clone()));
        }
        let text = ["error_description", "message", "detail", "error"].iter().find_map(|name| said[*name].as_str());
        let text = text.map(|text| text.chars().take(300).collect::<String>());
        failed(match text {
            Some(text) => format!("{} answered {}: {text}", self.name, status.as_u16()),
            None => format!("{} answered {status}.", self.name),
        })
    }

    /// The message that answers request `id`, from a JSON body or from a
    /// stream of events.
    async fn message(&self, answer: Response, id: u64) -> Result<Value, Trouble> {
        let of = answer.headers().get(header::CONTENT_TYPE).and_then(|value| value.to_str().ok()).unwrap_or_default();
        if !of.starts_with("text/event-stream") {
            let body = net::body(answer, net::MOST).await.map_err(failed)?;
            let message = serde_json::from_slice(&body).map_err(|_| failed(format!("{} is not an MCP server: its answer is not JSON.", self.url)))?;
            return Ok(match message {
                Value::Array(messages) => messages.into_iter().find(|message| is_answer(message, id)).unwrap_or_default(),
                message => message,
            });
        }
        let mut stream = answer.bytes_stream();
        let mut events = Events::default();
        while let Some(piece) = stream.next().await {
            let piece = piece.map_err(|error| failed(net::unreachable(&self.url, &error)))?;
            for message in events.read(&piece).map_err(failed)? {
                if is_answer(&message, id) {
                    return Ok(message);
                }
            }
        }
        Err(failed(format!("{} closed the connection before it answered.", self.name)))
    }
}

/// A call that was given up is cancelled at the server.
struct GivenUp<'a> {
    remote: &'a Remote,
    id: u64,
    answered: bool,
}

impl Drop for GivenUp<'_> {
    fn drop(&mut self) {
        let (false, Ok(runtime)) = (self.answered, tokio::runtime::Handle::try_current()) else { return };
        let (connector, url, session) = (self.remote.connector.clone(), self.remote.url.clone(), self.remote.session.clone());
        let cancelled = json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":self.id}});
        runtime.spawn(async move {
            if let Ok(signed) = credentials::headers(&connector, None).await {
                let _ = post(&url, &session, &signed.headers, &cancelled).timeout(net::SHORT).send().await;
            }
        });
    }
}

impl Drop for Remote {
    /// Tell the server that the session is over, so that it need not keep it.
    fn drop(&mut self) {
        let (true, Ok(runtime)) = (self.has_session(), tokio::runtime::Handle::try_current()) else { return };
        let (connector, url, session) = (self.connector.clone(), self.url.clone(), self.session.clone());
        runtime.spawn(async move {
            if let Ok(signed) = credentials::headers(&connector, None).await {
                let _ = net::client().delete(url).headers(session).headers(signed.headers).timeout(net::SHORT).send().await;
            }
        });
    }
}

fn is_answer(message: &Value, id: u64) -> bool {
    let answers = message.get("result").is_some() || message.get("error").is_some();
    answers && (message["id"] == json!(id) || message["id"].as_str().is_some_and(|text| text == id.to_string()))
}

/// The messages of an event stream, as its bytes arrive.
#[derive(Default)]
struct Events {
    held: Vec<u8>,
    data: String,
}

impl Events {
    fn read(&mut self, piece: &[u8]) -> Result<Vec<Value>, String> {
        // No line ends in what is held: it was looked through before.
        let mut from = self.held.len();
        self.held.extend_from_slice(piece);
        if self.held.len() + self.data.len() > net::MOST {
            return Err("The answer is too large.".into());
        }
        let mut messages = Vec::new();
        while let Some(end) = self.held[from..].iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.held.drain(..=from + end).collect();
            from = 0;
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            if let Some(data) = line.strip_prefix("data:") {
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(data.strip_prefix(' ').unwrap_or(data));
            } else if line.is_empty() && !self.data.is_empty() {
                match serde_json::from_str(&std::mem::take(&mut self.data)) {
                    Ok(Value::Array(several)) => messages.extend(several),
                    Ok(message) => messages.push(message),
                    Err(_) => {}
                }
            }
        }
        Ok(messages)
    }
}

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

/// A server that is a program on this computer (the stdio transport). It ends,
/// with all it started, when this is dropped.
struct Local {
    name: String,
    stdin: Arc<tokio::sync::Mutex<ChildStdin>>,
    waiting: Waiting,
    said: Arc<Mutex<String>>,
    ended: Arc<AtomicBool>,
    hello: Hello,
    next: AtomicU64,
    _group: Group,
}

async fn write(stdin: &tokio::sync::Mutex<ChildStdin>, message: &Value) -> std::io::Result<()> {
    let mut stdin = stdin.lock().await;
    stdin.write_all(format!("{message}\n").as_bytes()).await?;
    stdin.flush().await
}

/// A call that was given up is cancelled at the server.
struct Pending<'a> {
    local: &'a Local,
    id: u64,
    answered: bool,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.local.waiting.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.id);
        if self.answered || self.local.ended.load(Ordering::Relaxed) {
            return;
        }
        let (stdin, id) = (self.local.stdin.clone(), self.id);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = write(&stdin, &json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id}})).await;
            });
        }
    }
}

impl Local {
    async fn open(connector: &Connector, command: &str, args: &[String], place: &Place) -> Result<Self, CallError> {
        let secrets = connector.secrets().map_err(CallError::Failed)?;
        let mut run = launch::command(launch::Purpose::Tool, command);
        run.args(args).envs(&secrets.env).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        #[cfg(unix)]
        run.process_group(0);
        launch::first_to_stop(&mut run);
        match place.cwd.as_ref().filter(|cwd| cwd.is_dir()) {
            Some(cwd) => run.current_dir(cwd),
            None => run.current_dir(std::env::temp_dir()),
        };
        if let Some(chat) = &place.chat {
            run.env(crate::workbench::memory::CHAT_ENV, chat);
        }
        let mut group = Group(run.spawn().map_err(|error| {
            CallError::Failed(match error.kind() {
                std::io::ErrorKind::NotFound => format!("{command} is not installed on this computer."),
                _ => format!("Could not start {command}: {error}."),
            })
        })?);
        let (Some(stdin), Some(stdout), Some(mut stderr)) = (group.0.stdin.take(), group.0.stdout.take(), group.0.stderr.take()) else {
            return Err(CallError::Failed(format!("Could not start {command}.")));
        };
        let stdin = Arc::new(tokio::sync::Mutex::new(stdin));
        let waiting = Waiting::default();
        let said = Arc::new(Mutex::new(String::new()));
        let ended = Arc::new(AtomicBool::new(false));

        let kept = said.clone();
        tokio::spawn(async move {
            let mut piece = [0u8; 1024];
            while let Ok(read @ 1..) = stderr.read(&mut piece).await {
                let mut said = kept.lock().unwrap_or_else(PoisonError::into_inner);
                said.push_str(&String::from_utf8_lossy(&piece[..read]));
                if said.len() > SAID * 2 {
                    let mut from = said.len() - SAID;
                    while !said.is_char_boundary(from) {
                        from += 1;
                    }
                    said.drain(..from);
                }
            }
        });

        let (answers, to, over) = (waiting.clone(), stdin.clone(), ended.clone());
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
                if message["method"].is_string() {
                    if let Some(id) = message.get("id").filter(|id| !id.is_null()) {
                        let answer = if message["method"] == "ping" {
                            json!({"jsonrpc":"2.0","id":id,"result":{}})
                        } else {
                            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Atelier does not have this method."}})
                        };
                        let _ = write(&to, &answer).await;
                    }
                } else if let Some(id) = message["id"].as_u64() {
                    let waiter = answers.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
                    if let Some(waiter) = waiter {
                        let _ = waiter.send(message);
                    }
                }
            }
            over.store(true, Ordering::Relaxed);
            // Whoever still waits learns that no answer comes.
            answers.lock().unwrap_or_else(PoisonError::into_inner).clear();
        });

        let mut local = Self {
            name: connector.name.clone(),
            stdin,
            waiting,
            said,
            ended,
            hello: Hello::default(),
            next: AtomicU64::new(1),
            _group: group,
        };
        let answer = local.ask("initialize", &hello_params(), START_WITHIN).await.map_err(|trouble| match trouble {
            Trouble::Call(error) => error,
            Trouble::Forgotten(why) => CallError::Failed(why),
        })?;
        local.hello = hello_of(&answer);
        write(&local.stdin, &json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await
            .map_err(|_| CallError::Failed(local.why_ended()))?;
        Ok(local)
    }

    /// The last thing it wrote is usually the reason.
    fn why_ended(&self) -> String {
        let said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        let last: Vec<&str> = said.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        match last[last.len().saturating_sub(3)..].join(" ") {
            said if said.is_empty() => format!("{} stopped.", self.name),
            said => format!("{} stopped: {said}", self.name),
        }
    }

    async fn ask(&self, method: &str, params: &Value, within: Duration) -> Result<Value, Trouble> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tell, answer) = oneshot::channel();
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner).insert(id, tell);
        let mut pending = Pending { local: self, id, answered: false };
        let sent = write(&self.stdin, &json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})).await;
        // Closed before the request reached it: a new one can take it.
        if sent.is_err() || self.ended.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(50)).await;
            return Err(Trouble::Forgotten(self.why_ended()));
        }
        match tokio::time::timeout(within, answer).await {
            Err(_) => Err(failed(format!("{} did not answer in time.", self.name))),
            Ok(Err(_)) => Err(failed(self.why_ended())),
            Ok(Ok(message)) => {
                pending.answered = true;
                settled(message)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_put_together_from_pieces_of_a_stream() {
        let mut events = Events::default();
        assert!(events.read(b": hello\r\n\r\nevent: message\r\ndata: {\"jsonrpc\":\"2.0\",\"met").unwrap().is_empty());
        let first = events.read(b"hod\":\"notifications/progress\"}\r\n\r\ndata: {\"id\":3,\r\ndata: \"result\":{}}\r\n").unwrap();
        assert!(first.iter().all(|message| !is_answer(message, 3)));
        assert!(events.read(b"\r\n").unwrap().iter().any(|message| is_answer(message, 3)));
    }
}

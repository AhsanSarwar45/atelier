//! Connecting a connector and signing in to it again.
//!
//! A sign-in with a page is kept in memory while the user is on that page. A
//! new connector is saved only when its sign-in worked and its server answered,
//! so a sign-in that was given up leaves nothing behind.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::RawQuery;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::definitions::{Definition, Kind, SignIn};
use super::oauth::{self, AuthServer, Client};
use super::store::{self, App, Connector, Secrets, State, Trial};
use super::upstream::{CallError, Upstream};
use super::{credentials, net};

/// How long the user has to finish on the service's page.
const WITHIN: Duration = Duration::from_secs(15 * 60);
pub const CALLBACK: &str = "/api/connectors/callback";

/// What the user gave to sign in with.
#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Given {
    pub sign_in: Option<Kind>,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub key: Option<String>,
    /// The address the browser has the app at.
    pub origin: String,
    /// What the browser calls this attempt, to cancel it by.
    pub attempt: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Started {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Status {
    Waiting,
    Done { id: String },
    Failed { error: String },
}

/// A sign-in whose page is open.
struct Pending {
    connector: Connector,
    secrets: Secrets,
    new: bool,
    server: AuthServer,
    client: Client,
    resource: Option<String>,
    state: String,
    verifier: Option<String>,
    /// The client ID of an app the user made, saved once it worked.
    app: Option<(String, App)>,
}

struct Entry {
    at: Instant,
    attempt: String,
    /// The sign-in whose page is open. Taken by the first answer: a code works
    /// once.
    pending: Option<Box<Pending>>,
    status: Status,
}

/// By the connector's id: a sign-in that is started again replaces the first.
fn entries() -> MutexGuard<'static, HashMap<String, Entry>> {
    static ENTRIES: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    let mut entries = ENTRIES.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner);
    for entry in entries.values_mut().filter(|entry| entry.at.elapsed() > WITHIN) {
        entry.pending = None;
        if matches!(entry.status, Status::Waiting) {
            entry.status = Status::Failed { error: "The sign-in was not finished in time.".into() };
        }
    }
    entries.retain(|_, entry| entry.at.elapsed() < WITHIN * 2);
    entries
}

/// One try to sign in to a connector. It is over when it is cancelled, or when
/// another one is started for the same connector: nothing of it is saved then.
#[derive(Clone)]
struct Attempt {
    connector: String,
    name: String,
}

impl Attempt {
    fn start(connector: &str, name: Option<String>) -> Self {
        let attempt = Self { connector: connector.into(), name: filled(name).unwrap_or_else(oauth::random) };
        let entry = Entry { at: Instant::now(), attempt: attempt.name.clone(), pending: None, status: Status::Waiting };
        entries().insert(connector.into(), entry);
        attempt
    }

    /// Do something with its entry, while it is not over.
    fn with<T>(&self, use_it: impl FnOnce(&mut Entry) -> T) -> Result<T, String> {
        let mut entries = entries();
        let entry = entries.get_mut(&self.connector).filter(|entry| entry.attempt == self.name);
        entry.map(use_it).ok_or_else(|| "The sign-in was cancelled.".into())
    }

    /// It ended in the answer to what started it, so nobody asks after it.
    fn forget(&self) {
        let mut entries = entries();
        if entries.get(&self.connector).is_some_and(|entry| entry.attempt == self.name) {
            entries.remove(&self.connector);
        }
    }
}

fn filled(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_string()).filter(|text| !text.is_empty())
}

/// Why a connector was not connected.
enum Refusal {
    /// The server, by name, wants a sign-in or another one.
    SignedOut(String),
    Said(String),
}

impl From<String> for Refusal {
    fn from(text: String) -> Self {
        Self::Said(text)
    }
}

impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::SignedOut(name) => format!("{name} refused the sign-in."),
            Refusal::Said(text) => text,
        }
    }
}

/// Connect `connector`, which is not saved yet.
pub async fn connect(connector: Connector, secrets: Secrets, given: Given) -> Result<Started, String> {
    let attempt = Attempt::start(&connector.id, given.attempt.clone());
    super::to_end(async move { started(connect_now(connector, secrets, given, &attempt).await, &attempt) }).await?
}

/// Only an open page is waited for.
fn started(done: Result<Started, String>, attempt: &Attempt) -> Result<Started, String> {
    if !done.as_ref().is_ok_and(|started| started.url.is_some()) {
        attempt.forget();
    }
    done
}

async fn connect_now(connector: Connector, secrets: Secrets, given: Given, attempt: &Attempt) -> Result<Started, String> {
    let has_key = filled(given.key.clone()).is_some();
    let kind = match (given.sign_in, connector.definition()) {
        (Some(kind), _) => kind,
        (None, Some(definition)) => definition.sign_in.first().map(SignIn::kind).unwrap_or_default(),
        (None, None) if has_key => Kind::Key,
        (None, None) => Kind::None,
    };
    let asked = given.sign_in.is_some() || connector.service.is_some() || connector.url().is_none() || !secrets.headers.is_empty();
    match begin(connector.clone(), secrets.clone(), true, kind, &given, attempt).await {
        // Whether a custom server wants a sign-in is only known by asking it.
        Err(Refusal::SignedOut(_)) if !asked && !has_key => Ok(begin(connector, secrets, true, Kind::Oauth, &given, attempt).await?),
        done => Ok(done?),
    }
}

/// Sign in again to a connector that is saved.
pub async fn again(id: &str, given: Given) -> Result<Started, String> {
    let connector = store::read()?.find(id).cloned().ok_or_else(store::gone)?;
    let secrets = store::secrets(id)?;
    let kind = match (given.sign_in, connector.sign_in) {
        (Some(kind), _) => kind,
        // A custom server that has asked for a sign-in since it was added.
        (None, Kind::None) if filled(given.key.clone()).is_some() => Kind::Key,
        (None, Kind::None) if connector.url().is_some() => Kind::Oauth,
        (None, now) => now,
    };
    let attempt = Attempt::start(id, given.attempt.clone());
    super::to_end(async move {
        let done = begin(connector, secrets, false, kind, &given, &attempt).await;
        started(done.map_err(String::from), &attempt)
    })
    .await?
}

async fn begin(
    mut connector: Connector,
    mut secrets: Secrets,
    new: bool,
    kind: Kind,
    given: &Given,
    attempt: &Attempt,
) -> Result<Started, Refusal> {
    let definition = connector.definition();
    if definition.is_some_and(|definition| definition.way(kind).is_none()) {
        return Err(format!("{} has no such sign-in.", connector.name).into());
    }
    connector.sign_in = kind;
    secrets.signed_out = false;
    if kind == Kind::Oauth {
        return Ok(open_page(connector, secrets, new, given, attempt).await?);
    }
    // What it was signed in with another way is ended once this one works.
    (secrets.oauth, secrets.key) = (None, None);
    match kind {
        Kind::Key => {
            let key = filled(given.key.clone()).ok_or_else(|| "Enter the key.".to_string())?;
            secrets.key = Some(key);
        }
        Kind::Program => {
            if let Some(SignIn::Program { name, command }) = definition.and_then(|definition| definition.way(kind)) {
                credentials::printed(name, command, true).await?;
            }
        }
        Kind::Oauth | Kind::None => {}
    }
    settle(connector, secrets, new, &Value::Null, attempt).await.map(|id| Started { id, url: None })
}

/// Where a sign-in page sends the browser back to: the address the browser has
/// the app at, and this computer's own one. The first carries the sign-in, so
/// it is only used when it is a name of this computer.
pub(super) fn redirect(origin: &str) -> (String, String) {
    let loopback = format!("http://127.0.0.1:{}{CALLBACK}", super::port());
    let is_ours = |url: &Url| net::is_loopback(url) || (url.scheme() == "https" && crate::local_host::host_is_local(url.host_str().unwrap_or_default()));
    let own = Url::parse(origin).ok().filter(is_ours);
    (own.map_or_else(|| loopback.clone(), |url| format!("{}{CALLBACK}", url.origin().ascii_serialization())), loopback)
}

/// The address to enter as the redirect URL of an app the user makes.
pub fn app_redirect() -> String {
    redirect("").1
}

/// Prepare the service's own sign-in, and answer with its page.
async fn open_page(connector: Connector, secrets: Secrets, new: bool, given: &Given, attempt: &Attempt) -> Result<Started, String> {
    let address = connector.url().ok_or("A server on this computer has no page to sign in at.")?;
    let found = oauth::discover(address).await?;
    let definition = connector.definition();
    let way = definition.and_then(|definition| definition.way(Kind::Oauth));
    let none = BTreeMap::new();
    let (scopes, more, pkce, needs_app) = match way {
        Some(SignIn::Oauth { scopes, authorize_params, pkce, app }) => {
            (if scopes.is_empty() { found.scopes } else { scopes.clone() }, authorize_params, *pkce, app.is_some())
        }
        _ => (found.scopes, &none, true, false),
    };

    let (own, loopback) = redirect(&given.origin);
    let given_app = filled(given.client_id.clone()).map(|client_id| App { client_id, client_secret: filled(given.client_secret.clone()) });
    let key = definition.and_then(Definition::app_key).unwrap_or_else(|| connector.id.clone());
    let app = given_app.clone().or_else(|| store::app(&key));
    let client = match app {
        Some(app) => oauth::own_client(&found.server, &app.client_id, app.client_secret.as_deref(), &loopback),
        None if needs_app => return Err(format!("{} needs the client ID of an app you make there.", connector.name)),
        None => {
            let known = secrets.oauth.as_ref().filter(|now| now.server.issuer == found.server.issuer).map(|now| &now.client);
            // A service forgets the apps that registered themselves, and then
            // refuses them: one that signed Atelier out is registered with again.
            let works = |client: &&Client| connector.state != State::SignedOut && client.redirect == own && !client.is_over();
            match known.filter(works) {
                Some(client) => client.clone(),
                // Some services take only this computer's address.
                None => match oauth::register(&found.server, &own, &scopes).await {
                    Err(_) if own != loopback => oauth::register(&found.server, &loopback, &scopes).await?,
                    registered => registered?,
                },
            }
        }
    };

    let (state, verifier) = (oauth::random(), pkce.then(oauth::random));
    let resource = found.resource;
    let url = oauth::authorize_url(&found.server, &client, &state, verifier.as_deref(), &scopes, resource.as_deref(), more)?;
    let id = connector.id.clone();
    let pending =
        Pending { connector, secrets, new, server: found.server, client, resource, state, verifier, app: given_app.map(|app| (key, app)) };
    attempt.with(|entry| {
        entry.at = Instant::now();
        entry.pending = Some(Box::new(pending));
    })?;
    Ok(Started { id, url: Some(url) })
}

pub fn status(id: &str) -> Status {
    let gone = || Status::Failed { error: "This sign-in is over. Start it again.".into() };
    entries().get(id).map_or_else(gone, |entry| entry.status.clone())
}

/// Give up the sign-ins that wait for the user, to a connector or to a
/// service. Whether there were any.
pub fn cancel(id: &str) -> bool {
    let is_of = |key: &str, entry: &Entry| key == id || entry.pending.as_ref().is_some_and(|pending| pending.connector.service.as_deref() == Some(id));
    let mut entries = entries();
    let before = entries.len();
    entries.retain(|key, entry| !(matches!(entry.status, Status::Waiting) && is_of(key, entry)));
    entries.len() < before
}

/// Give up one attempt, by the name the browser gave it. The connector of one
/// that has not answered yet is not known there.
pub fn cancel_attempt(name: &str) {
    entries().retain(|_, entry| entry.attempt != name);
}

/// The address a sign-in ended on, copied from a browser on another device.
pub async fn paste(id: &str, address: &str) -> Result<(), String> {
    let query = Url::parse(address.trim()).ok().and_then(|url| url.query().map(str::to_string)).unwrap_or_default();
    let answer = Answer::read(&query);
    let waits = entries().get(id).and_then(|entry| Some(entry.pending.as_ref()?.state.clone()));
    match waits {
        Some(state) if answer.state.as_deref() == Some(state.as_str()) => finish(answer).await.map(|_| ()),
        Some(_) => Err("This is not the address the sign-in ended on.".into()),
        None => Err("This sign-in is over. Start it again.".into()),
    }
}

/// What a sign-in page sends the browser back with.
#[derive(Default)]
struct Answer {
    code: Option<String>,
    state: Option<String>,
    issuer: Option<String>,
    error: Option<String>,
    description: Option<String>,
}

impl Answer {
    fn read(query: &str) -> Self {
        let mut answer = Self::default();
        let Ok(url) = Url::parse(&format!("http://localhost/?{query}")) else { return answer };
        for (name, value) in url.query_pairs() {
            let value = Some(value.into_owned());
            match &*name {
                "code" => answer.code = value,
                "state" => answer.state = value,
                "iss" => answer.issuer = value,
                "error" => answer.error = value,
                "error_description" => answer.description = value,
                _ => {}
            }
        }
        answer
    }
}

/// End the sign-in this answers, and say which connector it was for.
async fn finish(answer: Answer) -> Result<String, String> {
    let taken = {
        let mut entries = entries();
        let state = answer.state.as_deref().unwrap_or_default();
        let entry = entries.iter_mut().find(|(_, entry)| entry.pending.as_ref().is_some_and(|pending| pending.state == state));
        entry.and_then(|(id, entry)| Some((Attempt { connector: id.clone(), name: entry.attempt.clone() }, entry.pending.take()?)))
    };
    let Some((attempt, pending)) = taken else { return Err("This sign-in is over. Start it again in Atelier.".into()) };
    // The code is spent now, so closing the tab must not stop it half way.
    super::to_end(async move {
        let name = pending.connector.name.clone();
        let done = exchange(*pending, answer, &attempt).await;
        let status = match &done {
            Ok(id) => Status::Done { id: id.clone() },
            Err(error) => Status::Failed { error: error.clone() },
        };
        // Nobody waits for one that was cancelled.
        let _ = attempt.with(|entry| entry.status = status);
        done.map(|_| name)
    })
    .await?
}

async fn exchange(pending: Pending, answer: Answer, attempt: &Attempt) -> Result<String, String> {
    let Pending { connector, mut secrets, new, server, client, resource, verifier, app, .. } = pending;
    // The answer of another server than the one asked (RFC 9207).
    let same = |issuer: &String| issuer.trim_end_matches('/') == server.issuer.trim_end_matches('/');
    if !answer.issuer.as_ref().map_or(!server.authorization_response_iss_parameter_supported, same) {
        return Err("The sign-in was answered by another service, so Atelier did not use it.".into());
    }
    if let Some(error) = answer.error {
        return Err(match (error.as_str(), answer.description) {
            ("access_denied", _) => "The sign-in was cancelled.".into(),
            (_, Some(description)) => format!("{} refused the sign-in: {description}", connector.name),
            (error, None) => format!("{} refused the sign-in: {error}", connector.name),
        });
    }
    let code = answer.code.ok_or("The sign-in page sent no code back.")?;
    let (signed_in, said) = oauth::exchange(&server, &client, &code, verifier.as_deref(), resource.as_deref()).await?;
    if let Some((key, app)) = app {
        store::save_app(&key, &app)?;
    }
    (secrets.oauth, secrets.key) = (Some(signed_in), None);
    Ok(settle(connector, secrets, new, &said, attempt).await?)
}

/// Save a connector that was signed in to, once its server has answered. One
/// that was signed in to before keeps that sign-in when this one fails. `said`
/// is what the token came with.
async fn settle(mut connector: Connector, secrets: Secrets, new: bool, said: &Value, attempt: &Attempt) -> Result<String, Refusal> {
    connector.trial = Some(Trial(secrets.clone()));
    let checked = Upstream::draft(connector.clone()).read_tools().await;
    let tools = match checked {
        Ok(tools) => tools,
        Err(error) => {
            if let Some(signed_in) = &secrets.oauth {
                credentials::end(signed_in).await;
            }
            return Err(match error {
                CallError::SignedOut if connector.sign_in == Kind::Key => Refusal::Said(format!("{} refused the key.", connector.name)),
                CallError::SignedOut => Refusal::SignedOut(connector.name),
                CallError::Failed(why) => Refusal::Said(why),
                CallError::Rpc(error) => Refusal::Said(format!(
                    "{} refused to list its tools: {}",
                    connector.name,
                    error["message"].as_str().unwrap_or("it gave no reason")
                )),
            });
        }
    };
    let (name, address) = who(&connector, &secrets, said).await;
    connector.address = address.or(connector.address);
    // Signed in to as someone else, it is named after them.
    connector.label = if connector.labelled { connector.label } else { name.or(connector.label) };
    connector.state = State::Connected;
    connector.problem = None;
    connector.trial = None;
    let id = connector.id.clone();
    let service = connector.definition().and_then(|definition| definition.agent_name.clone().or(Some(definition.id.clone())));
    let save = || {
        attempt.with(|_| ())?;
        store::save_tools(&id, &tools)?;
        store::change(|saved| {
            if new {
                let wanted = service.unwrap_or_else(|| connector.agent_name.clone());
                connector.label = saved.free_label(&connector);
                connector.agent_name = saved.free_agent_name(&wanted, connector.label.as_deref());
                saved.connectors.push(connector);
                return Ok(());
            }
            let now = saved.find_mut(&connector.id)?;
            now.sign_in = connector.sign_in;
            now.state = connector.state;
            now.problem = None;
            now.address = connector.address;
            let renamed = !now.labelled && now.label != connector.label;
            if renamed {
                saved.relabel(&connector.id, connector.label);
            }
            Ok(())
        })
    };
    credentials::replace(&id, &secrets, save).await?;
    Ok(id)
}

/// The name and the address of who signed in, as far as the service says.
async fn who(connector: &Connector, secrets: &Secrets, said: &Value) -> (Option<String>, Option<String>) {
    let text = |value: &Value, pointer: &str| {
        let found = value.pointer(pointer)?;
        found.as_str().map(str::to_string).or_else(|| found.as_i64().map(|number| number.to_string())).filter(|text| !text.is_empty())
    };
    let rule = connector.definition().and_then(|definition| definition.who.as_ref());
    let place = match rule {
        Some(rule) if rule.from.as_deref() == Some("token") => {
            return (text(said, &rule.name), rule.address.as_deref().and_then(|address| text(said, address)));
        }
        Some(rule) => rule.url.clone(),
        None => secrets.oauth.as_ref().and_then(|signed_in| signed_in.server.userinfo_endpoint.clone()),
    };
    let Some(place) = place.filter(|place| net::check(place).is_ok()) else { return (None, None) };
    let Ok(signed) = credentials::headers(connector, None).await else { return (None, None) };
    let asked = net::client().get(&place).header(header::ACCEPT, "application/json").headers(signed.headers).timeout(net::SHORT);
    let answer = match asked.send().await {
        Ok(answer) if answer.status().is_success() => net::body(answer, 1024 * 1024).await.ok(),
        _ => None,
    };
    let Some(answer) = answer.and_then(|body| serde_json::from_slice::<Value>(&body).ok()) else { return (None, None) };
    match rule {
        Some(rule) => (text(&answer, &rule.name), rule.address.as_deref().and_then(|address| text(&answer, address))),
        None => {
            let address = text(&answer, "/email");
            (address.clone().or_else(|| text(&answer, "/name")).or_else(|| text(&answer, "/preferred_username")), address)
        }
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// GET /api/connectors/callback, where a sign-in page sends the browser back.
/// The random `state` it was started with is what lets an answer in.
pub async fn callback(RawQuery(query): RawQuery) -> Response {
    let done = finish(Answer::read(&query.unwrap_or_default())).await;
    let (status, title, text) = match done {
        Ok(name) => (StatusCode::OK, format!("Signed in to {name}"), "You can close this tab.".to_string()),
        Err(error) => (StatusCode::BAD_REQUEST, "Not signed in".to_string(), error),
    };
    let page = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\">\
         <title>{title}</title><style>:root{{color-scheme:light dark}}body{{font:16px/1.5 system-ui,sans-serif;display:grid;\
         place-content:center;min-height:90vh;margin:0 24px;text-align:center}}h1{{font-size:20px;margin:0}}p{{margin:8px 0 0}}\
         </style><h1>{title}</h1><p>{text}</p></html>",
        title = escaped(&title),
        text = escaped(&text),
    );
    let headers = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'"),
    ];
    (status, headers, page).into_response()
}

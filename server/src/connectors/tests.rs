//! Sign-ins and calls against a service on this computer that signs in with
//! OAuth, as the ones in the list do.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::{Path, State as Has};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use super::chat::{self, Place};
use super::definitions::{Kind, Server};
use super::own::World;
use super::reach::{Account, Project, Reach};
use super::sign_in::{self, Given, Status};
use super::store::{self, Access, Connector, Secrets, State};
use super::upstream::Upstream;
use super::{credentials, gateway, oauth};
use crate::workbench::profiles::Profiles;

/// How the service behaves, and what it was asked.
#[derive(Default)]
struct Service {
    base: String,
    /// Changes to what it publishes about itself.
    resource: Option<Value>,
    metadata: Option<Value>,
    /// How long it takes to give tokens, and to list its tools.
    token_takes: Duration,
    list_takes: Duration,
    /// The status it gives for a session it does not know.
    unknown_session: u16,
    clients: usize,
    access: HashSet<String>,
    refresh: HashSet<String>,
    sessions: HashSet<String>,
    given: usize,
    asked: Vec<String>,
}

type Shared = Arc<Mutex<Service>>;

struct StandIn {
    service: Shared,
    _data: tempfile::TempDir,
}

impl StandIn {
    /// Start one, with a data folder of its own for this test.
    async fn start() -> Self {
        let data = tempfile::tempdir().unwrap();
        crate::identity::use_test_data_dir(data.path());
        Self { service: Self::another().await, _data: data }
    }

    async fn another() -> Shared {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let service = Shared::new(Mutex::new(Service { base, unknown_session: 404, ..Service::default() }));
        let app = Router::new()
            .route("/.well-known/oauth-protected-resource/mcp", get(resource))
            .route("/.well-known/oauth-authorization-server", get(metadata))
            .route("/register", post(register))
            .route("/token", post(token))
            .route("/:what", post(revoke))
            .route("/mcp", post(mcp))
            .with_state(service.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        service
    }

    fn set<T>(&self, change: impl FnOnce(&mut Service) -> T) -> T {
        change(&mut self.service.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn count(&self, what: &str) -> usize {
        self.set(|service| service.asked.iter().filter(|asked| asked.starts_with(what)).count())
    }

    fn connector(&self, id: &str) -> Connector {
        Connector {
            id: id.into(),
            service: None,
            name: "Notes".into(),
            label: None,
            labelled: false,
            address: None,
            agent_name: "notes".into(),
            server: Server::Remote { url: format!("{}/mcp", self.set(|service| service.base.clone())) },
            sign_in: Kind::Oauth,
            access: Access::Write,
            reach: Reach::everyone(),
            state: State::Connected,
            problem: None,
            created_at: String::new(),
            trial: None,
        }
    }


    /// Connect one and sign in to it.
    async fn connected(&self, id: &str) -> Connector {
        let started = sign_in::connect(self.connector(id), Secrets::default(), oauth_given("first")).await.unwrap();
        allow(id, started.url).await.unwrap();
        saved(id).unwrap()
    }
}

/// Allow Atelier on the page of a sign-in, and go back.
async fn allow(id: &str, page: Option<String>) -> Result<(), String> {
    let page = reqwest::Url::parse(&page.expect("a sign-in with a page")).unwrap();
    let asked: HashMap<String, String> = page.query_pairs().into_owned().collect();
    sign_in::paste(id, &format!("{}?code=code&state={}", asked["redirect_uri"], asked["state"])).await
}

fn saved(id: &str) -> Option<Connector> {
    store::read().unwrap().find(id).cloned()
}

fn oauth_given(attempt: &str) -> Given {
    Given { sign_in: Some(Kind::Oauth), attempt: Some(attempt.into()), ..Given::default() }
}

async fn resource(Has(service): Has<Shared>) -> Json<Value> {
    let service = service.lock().unwrap();
    Json(service.resource.clone().unwrap_or_else(|| json!({"resource": format!("{}/mcp", service.base), "authorization_servers": [service.base]})))
}

fn published(base: &str) -> Value {
    json!({
        "issuer": base, "authorization_endpoint": format!("{base}/authorize"), "token_endpoint": format!("{base}/token"),
        "registration_endpoint": format!("{base}/register"), "revocation_endpoint": format!("{base}/revoke"),
        "token_endpoint_auth_methods_supported": ["none"],
    })
}

async fn metadata(Has(service): Has<Shared>) -> Json<Value> {
    let service = service.lock().unwrap();
    Json(service.metadata.clone().unwrap_or_else(|| published(&service.base)))
}

async fn register(Has(service): Has<Shared>) -> Json<Value> {
    let mut service = service.lock().unwrap();
    service.clients += 1;
    Json(json!({"client_id": format!("client-{}", service.clients)}))
}

async fn token(Has(service): Has<Shared>, body: String) -> Response {
    let asked: HashMap<String, String> = reqwest::Url::parse(&format!("http://localhost/?{body}")).unwrap().query_pairs().into_owned().collect();
    let answer = {
        let mut service = service.lock().unwrap();
        service.asked.push(format!("token {} {}", asked["grant_type"], asked.get("resource").map_or("", String::as_str)));
        if asked["grant_type"] == "refresh_token" && !service.refresh.remove(&asked["refresh_token"]) {
            return (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid_grant"}))).into_response();
        }
        service.given += 1;
        let (access, refresh) = (format!("access-{}", service.given), format!("refresh-{}", service.given));
        service.access.insert(access.clone());
        service.refresh.insert(refresh.clone());
        json!({"access_token": access, "refresh_token": refresh, "expires_in": 3600})
    };
    // The old refresh token is spent by now.
    let takes = service.lock().unwrap().token_takes;
    tokio::time::sleep(takes).await;
    Json(answer).into_response()
}

async fn revoke(Has(service): Has<Shared>, Path(what): Path<String>, body: String) -> StatusCode {
    service.lock().unwrap().asked.push(format!("{what} {}", body.split('&').next().unwrap_or_default()));
    StatusCode::OK
}

async fn mcp(Has(service): Has<Shared>, headers: HeaderMap, Json(asked): Json<Value>) -> Response {
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default().to_string();
    let method = asked["method"].as_str().unwrap_or_default().to_string();
    let takes = {
        let mut service = service.lock().unwrap();
        service.asked.push(format!("{method} {}", asked["params"]["requestId"]));
        let token = text(header::AUTHORIZATION.as_str()).replace("Bearer ", "");
        if !service.access.contains(&token) && token != "key" {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        if method != "initialize" && !service.sessions.contains(&text("mcp-session-id")) {
            let status = StatusCode::from_u16(service.unknown_session).unwrap();
            return (status, Json(json!({"jsonrpc":"2.0","id":null,"error":{"code":-32000,"message":"Bad Request: No valid session ID provided"}}))).into_response();
        }
        if method == "tools/list" { service.list_takes } else { Duration::ZERO }
    };
    tokio::time::sleep(takes).await;
    let answer = |result: Value| Json(json!({"jsonrpc":"2.0","id":asked["id"],"result":result}));
    match method.as_str() {
        "initialize" => {
            let session = uuid::Uuid::new_v4().simple().to_string();
            service.lock().unwrap().sessions.insert(session.clone());
            ([("mcp-session-id", session)], answer(json!({"protocolVersion": "2025-11-25", "capabilities": {"tools": {}}}))).into_response()
        }
        "tools/list" => answer(json!({"tools": [{"name": "search"}, {"name": "wait"}]})).into_response(),
        "tools/call" if asked["params"]["name"] == "wait" => {
            tokio::time::sleep(Duration::from_secs(60)).await;
            StatusCode::OK.into_response()
        }
        "tools/call" => answer(json!({"content": []})).into_response(),
        _ => StatusCode::ACCEPTED.into_response(),
    }
}

async fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    for _ in 0..200 {
        if is_so() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{what} did not happen");
}

#[tokio::test]
async fn a_renewed_sign_in_is_saved_when_its_request_was_given_up() {
    let service = StandIn::start().await;
    let connector = service.connected("renewed").await;
    let mut secrets = store::secrets("renewed").unwrap();
    secrets.oauth.as_mut().unwrap().expires_at = Some(1);
    store::save_secrets("renewed", &secrets).unwrap();
    service.set(|service| service.token_takes = Duration::from_millis(100));

    let given_up = tokio::time::timeout(Duration::from_millis(30), credentials::headers(&connector, None)).await;
    assert!(given_up.is_err());
    assert!(credentials::headers(&connector, None).await.is_ok(), "the refresh token was spent and its successor lost");
    assert_eq!(service.count("token refresh_token"), 1);
}

#[tokio::test]
async fn a_key_ends_the_sign_in_it_takes_the_place_of() {
    let service = StandIn::start().await;
    service.connected("rekeyed").await;
    // One the service refuses leaves the sign-in as it was.
    let key = |key: &str| Given { sign_in: Some(Kind::Key), key: Some(key.into()), ..Given::default() };
    assert!(sign_in::again("rekeyed", key("wrong")).await.is_err());
    assert!(store::secrets("rekeyed").unwrap().oauth.is_some());
    assert_eq!(service.count("revoke"), 0);

    sign_in::again("rekeyed", key("key")).await.unwrap();
    let secrets = store::secrets("rekeyed").unwrap();
    assert!(secrets.oauth.is_none() && secrets.key.as_deref() == Some("key"));
    assert_eq!(service.count("revoke token=refresh-1"), 1);
}

#[tokio::test]
async fn a_cancelled_sign_in_leaves_nothing_behind() {
    let service = StandIn::start().await;
    let started = sign_in::connect(service.connector("cancelled"), Secrets::default(), oauth_given("a")).await.unwrap();
    service.set(|service| service.list_takes = Duration::from_millis(100));
    let finished = allow("cancelled", started.url);
    let cancelled = async {
        until("the tool list", || service.count("tools/list") > 0).await;
        sign_in::cancel_attempt("a");
    };
    let (finished, ()) = futures::join!(finished, cancelled);
    assert!(finished.is_err());
    assert!(saved("cancelled").is_none() && store::tools("cancelled").is_none());
    assert!(store::secrets("cancelled").unwrap().oauth.is_none());
    assert_eq!(service.count("revoke token=refresh-1"), 1);
}

/// An agent cancels by the connector or by its service, and is told the truth.
#[tokio::test]
async fn only_a_sign_in_that_waits_is_cancelled() {
    let service = StandIn::start().await;
    service.connected("waits").await;
    assert!(!sign_in::cancel("waits"), "it is signed in to, nothing waits");
    assert!(matches!(sign_in::status("waits"), Status::Done { .. }), "the page still learns that it is done");

    sign_in::again("waits", oauth_given("again")).await.unwrap();
    assert!(sign_in::cancel("waits") && !sign_in::cancel("waits"));

    let new = Connector { service: Some("waits-service".into()), ..service.connector("waits-new") };
    let page = sign_in::connect(new, Secrets::default(), oauth_given("new")).await.unwrap().url;
    assert!(sign_in::cancel("waits-service"));
    assert!(allow("waits-new", page).await.is_err() && saved("waits-new").is_none());
}

#[tokio::test]
async fn a_sign_in_is_ended_when_its_connector_was_disconnected_meanwhile() {
    let service = StandIn::start().await;
    service.connected("gone").await;
    let started = sign_in::again("gone", oauth_given("again")).await.unwrap();
    service.set(|service| service.list_takes = Duration::from_millis(100));
    let finished = allow("gone", started.url);
    let before = service.count("tools/list");
    let removed = async {
        until("the tool list", || service.count("tools/list") > before).await;
        credentials::disconnect("gone").await.unwrap();
    };
    let (finished, ()) = futures::join!(finished, removed);
    assert!(finished.is_err());
    assert!(store::secrets("gone").unwrap().oauth.is_none());
    assert_eq!((service.count("revoke token=refresh-1"), service.count("revoke token=refresh-2")), (1, 1));
}

#[tokio::test]
async fn an_attempt_does_not_answer_for_the_one_after_it() {
    let service = StandIn::start().await;
    service.connected("twice").await;
    let first = sign_in::again("twice", oauth_given("one")).await.unwrap().url;
    service.set(|service| service.list_takes = Duration::from_millis(100));
    let finished = allow("twice", first);
    let before = service.count("tools/list");
    let second = async {
        until("the tool list", || service.count("tools/list") > before).await;
        sign_in::again("twice", oauth_given("two")).await.unwrap();
        // The answer to the first one came late: it is not this one's.
        sign_in::cancel_attempt("one");
    };
    let (finished, ()) = futures::join!(finished, second);
    assert!(finished.is_err());
    assert!(matches!(sign_in::status("twice"), Status::Waiting));
}

#[tokio::test]
async fn a_service_that_signed_atelier_out_gets_a_new_registration() {
    let service = StandIn::start().await;
    service.connected("known").await;
    sign_in::again("known", oauth_given("while signed in")).await.unwrap();
    assert_eq!(service.set(|service| service.clients), 1);
    store::note_state("known", State::SignedOut, None);
    let url = sign_in::again("known", oauth_given("signed out")).await.unwrap().url.unwrap();
    assert!(url.contains("client_id=client-2"), "{url}");
}

#[tokio::test]
async fn a_token_is_always_asked_for_one_server() {
    let service = StandIn::start().await;
    let base = service.set(|service| {
        service.resource = Some(json!({"authorization_servers": [service.base]}));
        service.base.clone()
    });
    let connector = service.connected("unnamed").await;
    assert_eq!(service.count(&format!("token authorization_code {base}/mcp")), 1);
    assert_eq!(connector.state, State::Connected);
}

#[tokio::test]
async fn a_server_cannot_pass_off_the_sign_in_page_of_another() {
    let service = StandIn::start().await;
    let real = StandIn::another().await.lock().unwrap().base.clone();
    service.set(|service| {
        let mut lies = published(&service.base);
        lies["authorization_endpoint"] = json!(format!("{real}/authorize"));
        lies["registration_endpoint"] = json!(format!("{real}/register"));
        service.metadata = Some(lies);
    });
    let started = sign_in::connect(service.connector("lies"), Secrets::default(), oauth_given("a")).await;
    let refusal = started.err().unwrap_or_default();
    assert!(refusal.contains(&real), "{refusal:?}");
}

#[tokio::test]
async fn a_session_the_server_forgot_is_opened_again() {
    let service = StandIn::start().await;
    service.connected("forgotten").await;
    let upstream = Upstream::new("forgotten", Default::default());
    for status in [404, 400] {
        upstream.request("tools/call", json!({"name": "search"})).await.unwrap();
        service.set(|service| {
            service.unknown_session = status;
            service.sessions.clear();
        });
        let answer = upstream.request("tools/call", json!({"name": "search"})).await;
        assert!(answer.is_ok(), "{status}: {answer:?}");
    }
}

#[tokio::test]
async fn a_call_the_agent_gives_up_is_given_up_at_the_server() {
    let service = StandIn::start().await;
    service.connected("slow").await;
    let home = tempfile::tempdir().unwrap();
    let system = crate::provider_cli::system_folders(home.path());
    let world = World { profiles: Profiles::new(home.path().join("profiles"), system), home: home.path().into(), projects: Vec::new() };
    let place = Place {
        session: "chat".into(),
        account: Account::new("made-up", None),
        project: Project { id: "p".into(), path: String::new() },
        cwd: home.path().display().to_string(),
    };
    let plan = chat::plan(&store::read().unwrap(), &world, &place);
    let opened = gateway::start(place, plan).unwrap();
    let served = &opened.servers()[0];
    let mut headers = HeaderMap::new();
    headers.insert(header::AUTHORIZATION, format!("Bearer {}", served.token).parse().unwrap());
    let ask = |message: Value| gateway::mcp(Path("slow".to_string()), headers.clone(), Json(message));

    let call = ask(json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"wait"}}));
    let cancel = async {
        until("the call", || service.count("tools/call") > 0).await;
        ask(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":7}})).await
    };
    let (answer, cancelled) = futures::join!(tokio::time::timeout(Duration::from_secs(5), call), cancel);
    assert_eq!(cancelled.status(), StatusCode::ACCEPTED);
    let body = axum::body::to_bytes(answer.expect("the call went on").into_body(), 10_000).await.unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["error"]["code"], -32800);
    until("the cancellation at the server", || service.count("notifications/cancelled") == 1).await;
    // It is told by the id Atelier gave the call, not by the agent's.
    let told = service.set(|service| service.asked.iter().find(|asked| asked.starts_with("notifications/cancelled")).cloned());
    assert_ne!(told.as_deref(), Some("notifications/cancelled 7"));
}

#[tokio::test]
async fn a_call_that_ends_after_the_sign_out_does_not_undo_it() {
    let service = StandIn::start().await;
    service.connected("late").await;
    credentials::sign_out("late").await.unwrap();
    store::note_state("late", State::Connected, None);
    let connector = saved("late").unwrap();
    assert_eq!((connector.state, connector.problem.as_deref()), (State::SignedOut, Some("Signed out")));
}

#[test]
fn a_connector_is_named_after_who_is_signed_in_now() {
    let connector = |id: &str, label: &str, agent_name: &str| -> Connector {
        serde_json::from_value(json!({
            "id": id, "name": "Chat", "label": label, "agentName": agent_name, "server": {"url": "https://chat.example/mcp"},
        }))
        .unwrap()
    };
    let mut saved = store::Saved {
        connectors: vec![connector("a", "Studio", "chat"), connector("b", "Acme", "chat-acme")],
        ..store::Saved::default()
    };
    saved.relabel("b", Some("Beta".into()));
    saved.relabel("a", Some("Beta".into()));
    let names: Vec<_> = saved.connectors.iter().map(|one| (one.label.as_deref().unwrap(), one.agent_name.as_str())).collect();
    assert_eq!(names, [("Beta 2", "chat"), ("Beta", "chat-beta")]);
}

#[test]
fn the_same_tools_in_another_order_are_no_news() {
    let tools = |names: [&str; 2]| store::Tools { tools: names.map(|name| json!({"name": name})).into(), ..store::Tools::default() };
    assert_eq!(tools(["a", "b"]).names(), tools(["b", "a"]).names());
    assert_ne!(tools(["a", "b"]).names(), tools(["a", "c"]).names());
}

#[test]
fn only_this_computer_gets_the_answer_of_a_sign_in_page() {
    let back = |origin: &str| sign_in::redirect(origin).0;
    let here = sign_in::redirect("").1;
    for stranger in ["https://evil.example", "https://localhost@evil.example", "http://192.168.1.20:3008", "null", ""] {
        assert_eq!(back(stranger), here, "{stranger}");
    }
    assert_eq!(back("http://localhost:3008/settings"), format!("http://localhost:3008{}", sign_in::CALLBACK));
    assert_eq!(back("https://127.0.0.1:8443"), format!("https://127.0.0.1:8443{}", sign_in::CALLBACK));
}

#[test]
fn a_secret_that_ended_is_not_used() {
    let client = |ends| oauth::Client { secret_ends_at: ends, ..oauth::Client::default() };
    assert!(client(Some(1)).is_over());
    assert!(!client(None).is_over() && !client(Some(super::now_ms() + 60_000)).is_over());
}

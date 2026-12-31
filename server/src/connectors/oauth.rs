//! Signing in to a remote MCP server: the authorization part of the Model
//! Context Protocol (2025-11-25), which is OAuth 2.1 with discovery.
//!
//! [`discover`] finds the authorization server, [`register`] makes Atelier a
//! client of it, [`authorize_url`] is the page the user signs in at,
//! [`exchange`] turns what it answers into tokens, and [`renew`] gets new ones.

use std::collections::BTreeMap;
use std::time::Duration;

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use reqwest::{header, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::net;
use super::now_ms;

/// The most of a metadata document or a token answer that is read.
const MOST: usize = 1024 * 1024;
/// A token is renewed this long before it ends, so that it does not end on the
/// way.
const EARLY: Duration = Duration::from_secs(60);

/// What an authorization server publishes about itself (RFC 8414).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct AuthServer {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: Option<String>,
    pub revocation_endpoint: Option<String>,
    pub userinfo_endpoint: Option<String>,
    pub token_endpoint_auth_methods_supported: Vec<String>,
    pub scopes_supported: Vec<String>,
    pub authorization_response_iss_parameter_supported: bool,
}

/// Atelier as an authorization server knows it.
#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Client {
    pub id: String,
    pub secret: Option<String>,
    /// `none`, `client_secret_post` or `client_secret_basic`.
    pub auth_method: String,
    pub redirect: String,
    /// When its secret ends, in ms since the epoch.
    pub secret_ends_at: Option<u64>,
}

impl Client {
    /// Whether the server does not know it by its secret any more.
    pub fn is_over(&self) -> bool {
        self.secret_ends_at.is_some_and(|at| at <= now_ms())
    }
}

/// A sign-in that worked.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SignedIn {
    pub access: String,
    pub refresh: Option<String>,
    /// In ms since the epoch.
    pub expires_at: Option<u64>,
    pub client: Client,
    pub server: AuthServer,
    pub resource: Option<String>,
    /// When the user signed in, in ms since the epoch. A renewal keeps it.
    pub since: u64,
}

impl SignedIn {
    /// Whether the token has ended, or is about to.
    pub fn is_over(&self) -> bool {
        self.expires_at.is_some_and(|at| at <= now_ms() + EARLY.as_millis() as u64)
    }
}

/// What a server says about signing in to it.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub server: AuthServer,
    /// The server's name for itself, asked for with the token (RFC 8707).
    pub resource: Option<String>,
    /// The scopes it asks for, when the definition names none.
    pub scopes: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Resource {
    resource: Option<String>,
    authorization_servers: Vec<String>,
    scopes_supported: Vec<String>,
}

/// One `name="value"` of a `WWW-Authenticate` header.
fn challenge(header: &str, name: &str) -> Option<String> {
    let mut rest = header;
    while let Some(at) = rest.find(name) {
        let starts = rest[..at].chars().next_back().is_none_or(|before| before == ' ' || before == ',');
        let after = &rest[at + name.len()..];
        if let (true, Some(value)) = (starts, after.trim_start().strip_prefix('=')) {
            let value = value.trim_start();
            return Some(match value.strip_prefix('"') {
                Some(quoted) => quoted.split('"').next().unwrap_or_default().to_string(),
                None => value.split([',', ' ']).next().unwrap_or_default().to_string(),
            });
        }
        rest = after;
    }
    None
}

/// A document at an address that the server at `from` gave.
async fn document<T: for<'de> Deserialize<'de>>(from: &Url, url: &str) -> Option<T> {
    net::check_from(from, url).ok()?;
    let answer = net::reader().get(url).header(header::ACCEPT, "application/json").timeout(net::SHORT).send().await.ok()?;
    if !answer.status().is_success() {
        return None;
    }
    serde_json::from_slice(&net::body(answer, MOST).await.ok()?).ok()
}

fn origin(url: &Url) -> String {
    url.origin().ascii_serialization()
}

/// Where a document about `url` can be: with its path after the well-known
/// name, then without it.
fn well_known(url: &Url, name: &str) -> Vec<String> {
    let origin = origin(url);
    let path = url.path().trim_end_matches('/');
    let mut places = vec![format!("{origin}/.well-known/{name}{path}")];
    if !path.is_empty() {
        places.push(format!("{origin}/.well-known/{name}"));
    }
    places
}

/// The name of the server at `url` when it gives none: its address (RFC 8707).
fn own_name(url: &Url) -> String {
    let mut name = url.clone();
    name.set_fragment(None);
    name.set_query(None);
    name.into()
}

/// Whether a server that calls itself `named` is the one at `url`: the same
/// origin, and all or the start of its path (RFC 9728). Another server's name
/// would get that server's tokens sent to this one.
fn is_named(named: &str, url: &Url) -> bool {
    let path = |url: &Url| format!("{}/", url.path().trim_end_matches('/'));
    Url::parse(named).is_ok_and(|named| named.origin() == url.origin() && path(url).starts_with(&path(&named)))
}

/// An address of `server` that another authorization server says is its own.
/// Signing in there would send the other one's answer to this one: what it says
/// of itself is not enough, so the other one is asked too.
async fn lent(from: &Url, server: &AuthServer) -> Option<String> {
    let issuer = Url::parse(&server.issuer).ok()?;
    for end in [Some(&server.authorization_endpoint), server.registration_endpoint.as_ref()].into_iter().flatten() {
        let Some(at) = Url::parse(end).ok().filter(|at| at.origin() != issuer.origin()) else { continue };
        for name in ["oauth-authorization-server", "openid-configuration"] {
            let Some(owner) = document::<AuthServer>(from, &format!("{}/.well-known/{name}", origin(&at))).await else { continue };
            let is_same = owner.issuer.trim_end_matches('/') == server.issuer.trim_end_matches('/');
            if !is_same && (owner.authorization_endpoint == *end || owner.registration_endpoint.as_ref() == Some(end)) {
                return Some(owner.issuer);
            }
        }
    }
    None
}

/// The authorization server that the MCP server at `from` named.
async fn auth_server(from: &Url, issuer: &str) -> Result<Option<AuthServer>, String> {
    let Ok(url) = net::check_from(from, issuer) else { return Ok(None) };
    let path = url.path().trim_end_matches('/');
    let mut places = well_known(&url, "oauth-authorization-server");
    places.truncate(1);
    places.push(format!("{}/.well-known/openid-configuration{path}", origin(&url)));
    if !path.is_empty() {
        places.push(format!("{}{path}/.well-known/openid-configuration", origin(&url)));
    }
    for place in places {
        let Some(mut found) = document::<AuthServer>(from, &place).await else { continue };
        // A document that names another server could send the sign-in of that
        // one to this one's addresses.
        if found.issuer.trim_end_matches('/') != issuer.trim_end_matches('/') {
            tracing::warn!(%place, issuer = %found.issuer, "An authorization server's metadata names another server");
            continue;
        }
        let ends = [Some(&found.authorization_endpoint), Some(&found.token_endpoint), found.registration_endpoint.as_ref()];
        let allowed = |end: &String| net::check_from(from, end).is_ok();
        if ends.into_iter().flatten().all(allowed) {
            if let Some(owner) = lent(from, &found).await {
                let host = from.host_str().unwrap_or(issuer);
                return Err(format!("{host} asks for a sign-in at another server, {owner}, so Atelier did not start it."));
            }
            found.revocation_endpoint = found.revocation_endpoint.filter(allowed);
            found.userinfo_endpoint = found.userinfo_endpoint.filter(allowed);
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// Ask an MCP server how to sign in to it.
pub async fn discover(address: &str) -> Result<Found, String> {
    let url = net::check(address)?;
    let hello = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion": super::upstream::VERSION, "capabilities": {}, "clientInfo": super::upstream::client_info(),
    }});
    let answer = net::client()
        .post(url.clone())
        .header(header::ACCEPT, super::upstream::ACCEPT)
        .timeout(net::SHORT)
        .json(&hello)
        .send()
        .await
        .map_err(|error| net::unreachable(address, &error))?;
    let asked = answer.headers().get(header::WWW_AUTHENTICATE).and_then(|value| value.to_str().ok()).unwrap_or_default().to_string();

    let host = url.host_str().unwrap_or(address);
    let (mut resource, mut other) = (None, None);
    for place in challenge(&asked, "resource_metadata").into_iter().chain(well_known(&url, "oauth-protected-resource")) {
        let Some(found) = document::<Resource>(&url, &place).await else { continue };
        if found.resource.as_ref().is_some_and(|named| !is_named(named, &url)) {
            other = found.resource;
        } else if found.resource.is_some() || !found.authorization_servers.is_empty() {
            // The token is asked for this server, also when it left out its
            // name: one without it could be used at another server.
            resource = Some(Resource { resource: found.resource.or_else(|| Some(own_name(&url))), ..found });
            break;
        }
    }
    let resource = match (resource, other) {
        (None, Some(other)) => return Err(format!("{host} asks for a sign-in to another server, {other}, so Atelier did not start it.")),
        (found, _) => found.unwrap_or_default(),
    };
    let own = origin(&url);
    let issuers = if resource.authorization_servers.is_empty() { vec![own.clone()] } else { resource.authorization_servers };
    let mut server = None;
    for issuer in &issuers {
        server = auth_server(&url, issuer).await?;
        if server.is_some() {
            break;
        }
    }
    let server = match server {
        Some(server) => server,
        // The addresses of the protocol's first revision, on a server that
        // asked for a sign-in and publishes nothing.
        None if answer.status() == StatusCode::UNAUTHORIZED && issuers == [own.clone()] => AuthServer {
            issuer: own.clone(),
            authorization_endpoint: format!("{own}/authorize"),
            token_endpoint: format!("{own}/token"),
            registration_endpoint: Some(format!("{own}/register")),
            ..AuthServer::default()
        },
        None => return Err(format!("{host} does not say how to sign in to it.")),
    };
    let mut scopes: Vec<String> = match challenge(&asked, "scope") {
        Some(scopes) => scopes.split_whitespace().map(str::to_string).collect(),
        None => resource.scopes_supported,
    };
    // Without it such a server gives no refresh token, and the sign-in would
    // last an hour.
    let offline = "offline_access".to_string();
    if server.scopes_supported.contains(&offline) && !scopes.contains(&offline) {
        scopes.push(offline);
    }
    Ok(Found { server, resource: resource.resource, scopes })
}

fn auth_method(server: &AuthServer, has_secret: bool) -> String {
    let methods = &server.token_endpoint_auth_methods_supported;
    let takes = |method: &str| methods.iter().any(|one| one == method);
    let method = if !has_secret && (methods.is_empty() || takes("none")) {
        "none"
    } else if methods.is_empty() || takes("client_secret_post") {
        "client_secret_post"
    } else if takes("client_secret_basic") {
        "client_secret_basic"
    } else {
        "none"
    };
    method.into()
}

/// The client of an app the user made.
pub fn own_client(server: &AuthServer, id: &str, secret: Option<&str>, redirect: &str) -> Client {
    Client {
        id: id.into(),
        secret: secret.map(str::to_string),
        auth_method: auth_method(server, secret.is_some()),
        redirect: redirect.into(),
        secret_ends_at: None,
    }
}

/// Make Atelier a client of `server` (RFC 7591).
pub async fn register(server: &AuthServer, redirect: &str, scopes: &[String]) -> Result<Client, String> {
    let Some(place) = &server.registration_endpoint else {
        return Err("This server does not let a new app sign in by itself. It needs the client ID of an app you make there.".into());
    };
    let mut asked = json!({
        "client_name": "Atelier",
        "redirect_uris": [redirect],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": auth_method(server, false),
    });
    if !scopes.is_empty() {
        asked["scope"] = json!(scopes.join(" "));
    }
    net::check(place)?;
    let answer = net::client()
        .post(place)
        .header(header::ACCEPT, "application/json")
        .timeout(net::SHORT)
        .json(&asked)
        .send()
        .await
        .map_err(|error| net::unreachable(place, &error))?;
    let answer = read(answer).await.map_err(|refusal| refusal.said("did not accept Atelier as an app"))?;
    let text = |name: &str| answer[name].as_str().filter(|text| !text.is_empty()).map(str::to_string);
    let id = text("client_id").ok_or("The server registered Atelier and gave no client ID.")?;
    let secret = text("client_secret");
    let auth_method = text("token_endpoint_auth_method").unwrap_or_else(|| auth_method(server, secret.is_some()));
    // 0 is a secret that does not end.
    let ends = answer["client_secret_expires_at"].as_u64().filter(|at| *at > 0 && secret.is_some());
    Ok(Client { id, secret, auth_method, redirect: redirect.into(), secret_ends_at: ends.map(|at| at * 1000) })
}

/// 256 random bits, in the letters a code verifier may have.
pub fn random() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// The page to sign in at. `verifier` is none for a service that refuses PKCE.
pub fn authorize_url(
    server: &AuthServer,
    client: &Client,
    state: &str,
    verifier: Option<&str>,
    scopes: &[String],
    resource: Option<&str>,
    more: &BTreeMap<String, String>,
) -> Result<String, String> {
    let mut url = net::check(&server.authorization_endpoint)?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("response_type", "code");
        query.append_pair("client_id", &client.id);
        query.append_pair("redirect_uri", &client.redirect);
        query.append_pair("state", state);
        if let Some(verifier) = verifier {
            query.append_pair("code_challenge", &URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())));
            query.append_pair("code_challenge_method", "S256");
        }
        if !scopes.is_empty() {
            query.append_pair("scope", &scopes.join(" "));
        }
        if scopes.iter().any(|scope| scope == "offline_access") && !more.contains_key("prompt") {
            query.append_pair("prompt", "consent");
        }
        if let Some(resource) = resource {
            query.append_pair("resource", resource);
        }
        for (name, value) in more {
            query.append_pair(name, value);
        }
    }
    Ok(url.into())
}

/// Why a server gave no tokens.
#[derive(Debug)]
pub struct Refusal {
    /// The OAuth error code, or none when it did not answer as OAuth does.
    pub code: Option<String>,
    status: Option<StatusCode>,
    text: String,
}

impl Refusal {
    fn unreachable(text: String) -> Self {
        Self { code: None, status: None, text }
    }

    /// Whether asking again with the same token cannot work.
    pub fn is_final(&self) -> bool {
        let passing = self.code.as_deref().is_some_and(|code| matches!(code, "temporarily_unavailable" | "server_error" | "slow_down"));
        !passing && self.status.is_some_and(|status| status.is_success() || matches!(status.as_u16(), 400 | 401 | 403))
    }

    pub fn said(&self, what: &str) -> String {
        if self.status.is_none() && self.code.is_none() {
            return self.text.clone();
        }
        format!("The service {what}: {}", self.text)
    }
}

/// A JSON answer, or the refusal it holds. Some services answer 200 with an
/// error inside.
async fn read(answer: reqwest::Response) -> Result<Value, Refusal> {
    let status = answer.status();
    let body = net::body(answer, MOST).await.map_err(Refusal::unreachable)?;
    let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let code = value["error"].as_str().or_else(|| value["error"]["code"].as_str());
    if status.is_success() && code.is_none() && value["ok"] != json!(false) && value.is_object() {
        return Ok(value);
    }
    let text = ["error_description", "message"].iter().find_map(|name| value[*name].as_str()).or(code);
    Err(Refusal {
        code: code.map(str::to_string),
        status: Some(status),
        text: text.map_or_else(|| status.to_string(), |text| text.chars().take(300).collect()),
    })
}

/// As `application/x-www-form-urlencoded` writes it.
fn encoded(text: &str) -> String {
    let mut url = Url::parse("http://localhost/").expect("a fixed address");
    url.query_pairs_mut().append_key_only(text);
    url.query().unwrap_or_default().to_string()
}

async fn ask(place: &str, client: &Client, mut fields: Vec<(&str, String)>) -> Result<Value, Refusal> {
    net::check(place).map_err(Refusal::unreachable)?;
    let mut request = net::client().post(place).header(header::ACCEPT, "application/json").timeout(net::SHORT);
    match (&client.secret, client.auth_method.as_str()) {
        (Some(secret), "client_secret_basic") => {
            let pair = STANDARD.encode(format!("{}:{}", encoded(&client.id), encoded(secret)));
            request = request.header(header::AUTHORIZATION, format!("Basic {pair}"));
        }
        (secret, _) => {
            fields.push(("client_id", client.id.clone()));
            fields.extend(secret.iter().map(|secret| ("client_secret", secret.clone())));
        }
    }
    let answer = request.form(&fields).send().await.map_err(|error| Refusal::unreachable(net::unreachable(place, &error)))?;
    read(answer).await
}

/// The tokens of an answer: at its top, or under the user it is for (Slack).
fn tokens(answer: &Value) -> Option<(String, Option<String>, Option<u64>)> {
    let holder = [answer, &answer["authed_user"]].into_iter().find(|holder| holder["access_token"].is_string())?;
    let seconds = holder["expires_in"].as_u64().or_else(|| holder["expires_in"].as_str()?.parse().ok());
    Some((
        holder["access_token"].as_str()?.to_string(),
        holder["refresh_token"].as_str().map(str::to_string),
        seconds.filter(|seconds| *seconds > 0).map(|seconds| now_ms() + seconds * 1000),
    ))
}

/// Turn the code the sign-in page answered into tokens. The answer comes with
/// them, for what it says about who signed in.
pub async fn exchange(
    server: &AuthServer,
    client: &Client,
    code: &str,
    verifier: Option<&str>,
    resource: Option<&str>,
) -> Result<(SignedIn, Value), String> {
    let mut fields = vec![("grant_type", "authorization_code".to_string()), ("code", code.into()), ("redirect_uri", client.redirect.clone())];
    fields.extend(verifier.map(|verifier| ("code_verifier", verifier.to_string())));
    fields.extend(resource.map(|resource| ("resource", resource.to_string())));
    let answer = ask(&server.token_endpoint, client, fields).await.map_err(|refusal| refusal.said("did not finish the sign-in"))?;
    let (access, refresh, expires_at) = tokens(&answer).ok_or("The service finished the sign-in and gave no token.")?;
    let signed_in =
        SignedIn { access, refresh, expires_at, client: client.clone(), server: server.clone(), resource: resource.map(str::to_string), since: now_ms() };
    Ok((signed_in, answer))
}

/// New tokens for a sign-in. `None` when there is nothing to renew them with.
pub async fn renew(now: &SignedIn) -> Option<Result<SignedIn, Refusal>> {
    let refresh = now.refresh.clone()?;
    let mut fields = vec![("grant_type", "refresh_token".to_string()), ("refresh_token", refresh)];
    fields.extend(now.resource.iter().map(|resource| ("resource", resource.clone())));
    let answer = match ask(&now.server.token_endpoint, &now.client, fields).await {
        Ok(answer) => answer,
        Err(refusal) => return Some(Err(refusal)),
    };
    let Some((access, refresh, expires_at)) = tokens(&answer) else {
        return Some(Err(Refusal::unreachable("The service renewed the sign-in and gave no token.".into())));
    };
    Some(Ok(SignedIn { access, refresh: refresh.or_else(|| now.refresh.clone()), expires_at, ..now.clone() }))
}

/// End the tokens at the service (RFC 7009). It may have no way to, and the
/// tokens are deleted here in any case, so a failure is not the user's.
pub async fn revoke(signed_in: &SignedIn) {
    let Some(place) = &signed_in.server.revocation_endpoint else { return };
    let (token, hint) = match &signed_in.refresh {
        Some(refresh) => (refresh, "refresh_token"),
        None => (&signed_in.access, "access_token"),
    };
    if let Err(refusal) = ask(place, &signed_in.client, vec![("token", token.clone()), ("token_type_hint", hint.into())]).await {
        // An empty 200 is a revocation that worked.
        if refusal.status.is_none_or(|status| !status.is_success()) {
            tracing::info!(%place, reason = %refusal.text, "A sign-in was not ended at the service");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_challenge_is_read_by_its_whole_name() {
        let header = r#"Bearer error="invalid_token", resource_metadata="https://a.example/x, y", scope="read write""#;
        assert_eq!(challenge(header, "resource_metadata").as_deref(), Some("https://a.example/x, y"));
        assert_eq!(challenge(header, "scope").as_deref(), Some("read write"));
        assert_eq!(challenge("Bearer my_scope=no", "scope"), None);
    }

    #[test]
    fn a_server_is_known_by_its_own_name_only() {
        let url = Url::parse("https://notes.example/mcp/v1").unwrap();
        for own in ["https://notes.example/mcp/v1", "https://notes.example/mcp/v1/", "https://notes.example/mcp", "https://notes.example"] {
            assert!(is_named(own, &url), "{own}");
        }
        for other in ["https://mcp.slack.com/mcp", "http://notes.example/mcp/v1", "https://notes.example/mc", "https://notes.example/other", "notes"] {
            assert!(!is_named(other, &url), "{other}");
        }
    }

    #[test]
    fn tokens_are_found_where_each_service_puts_them() {
        let slack = json!({"ok": true, "authed_user": {"access_token": "u"}, "team": {"name": "Acme"}});
        assert_eq!(tokens(&slack).map(|found| found.0).as_deref(), Some("u"));
        let (_, refresh, ends) = tokens(&json!({"access_token": "a", "refresh_token": "r", "expires_in": "3600"})).unwrap();
        assert_eq!(refresh.as_deref(), Some("r"));
        assert!(ends.is_some_and(|at| at > now_ms()));
    }
}

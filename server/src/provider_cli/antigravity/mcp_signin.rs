//! Signing in to an MCP server. `agy` has no command for it: a local server of
//! its own hands out the page and takes the code. It knows no project and
//! starts every MCP server it knows, so it is given only the one. The sign-in
//! is kept by the server's address, which works for all that have it.

use std::path::Path;
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, Utc};
use futures::future::BoxFuture;
use serde_json::{json, Map, Value};

use super::local::{Config, Server, Unanswered, MCP_TOKENS};
use super::Antigravity;
use crate::provider_cli::mcp::{self, read_credentials, Auth, AwaitsCode, CodeError, Mcp, SignInByCode};
use crate::provider_cli::usage::text;
use crate::provider_cli::Site;

/// It must have been refused by the MCP server before it can sign in to it.
const CONNECT: Duration = Duration::from_secs(20);
const LOOK_AGAIN: Duration = Duration::from_millis(50);

struct Waiting {
    server: Server,
    id: String,
    page: String,
}

impl SignInByCode for Antigravity {
    fn start<'a>(&'a self, site: &'a Site, id: &'a str) -> BoxFuture<'a, Result<Box<dyn AwaitsCode>, String>> {
        Box::pin(async move {
            let server = open(site, id).await?;
            match page(&server, id).await {
                Ok(page) => Ok(Box::new(Waiting { server, id: id.into(), page }) as Box<dyn AwaitsCode>),
                Err(why) => {
                    server.close().await;
                    Err(why)
                }
            }
        })
    }

    fn sign_out<'a>(&'a self, site: &'a Site, id: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let server = open(site, id).await?;
            let answer = sign_out(&server, id).await;
            server.close().await;
            answer
        })
    }
}

impl AwaitsCode for Waiting {
    fn page(&self) -> &str {
        &self.page
    }

    fn enter<'a>(&'a self, code: &'a str) -> BoxFuture<'a, Result<(), CodeError>> {
        Box::pin(async move {
            let code = code_in(code).map_err(CodeError::Refused)?;
            let answer = self.server.ask("CompleteMcpOAuth", &json!({"serverName": self.id, "authorizationCode": code})).await;
            answer.map(drop).map_err(|why| match why {
                Unanswered::Refused { ref why, .. } if !why.contains("no pending auth state") => CodeError::Refused(why.clone()),
                Unanswered::Refused { .. } => CodeError::Over("The sign-in page is no longer valid. Start the sign-in again.".into()),
                Unanswered::Lost(why) => CodeError::Over(format!("{why} Start the sign-in again.")),
            })
        })
    }

    fn close(self: Box<Self>) -> BoxFuture<'static, ()> {
        Box::pin(self.server.close())
    }
}

/// A local server that knows only this MCP server.
async fn open(site: &Site, id: &str) -> Result<Server, String> {
    let known = Antigravity.list(site)?.into_iter().find(|server| server.id == id);
    let mut entry = known.ok_or_else(|| format!("There is no MCP server called {id}."))?.config;
    if let Some(entry) = entry.as_object_mut() {
        entry.shift_remove("disabled");
    }
    let servers = Value::Object(Map::from_iter([(id.to_string(), entry)]));
    Server::open(&site.account, Config::Servers(json!({ "mcpServers": servers }))).await.map_err(|refusal| refusal.message)
}

/// Wait until its MCP server has come so far. It answers before it has read
/// its configuration, and knows no server until then.
async fn wait_until(server: &Server, reached: fn(&Value) -> bool) -> Result<(), String> {
    let begun = Instant::now();
    loop {
        let states = server.ask("GetMcpServerStates", &json!({})).await?;
        if states["states"].as_array().is_some_and(|states| states.iter().any(reached)) || begun.elapsed() > CONNECT {
            return Ok(());
        }
        tokio::time::sleep(LOOK_AGAIN).await;
    }
}

async fn sign_out(server: &Server, id: &str) -> Result<(), String> {
    // It need not be connected, so one that is out of reach can be signed out of.
    wait_until(server, |_| true).await?;
    server.ask("DisconnectMcpOAuth", &json!({"serverName": id})).await.map(drop).map_err(told)
}

async fn page(server: &Server, id: &str) -> Result<String, String> {
    wait_until(server, |state| state["status"] != "MCP_SERVER_STATUS_PENDING").await?;
    // In this mode the page shows the code instead of sending it to a port of
    // this computer, which the browser may not be on.
    let started = server.ask("StartMcpOAuthSignIn", &json!({"serverName": id, "mode": "PLUGIN_AUTH_SIGN_IN_MODE_PASTE"})).await.map_err(told)?;
    text(&started["authUrl"]).filter(|page| page.starts_with("https://") || page.starts_with("http://")).ok_or_else(|| format!("{id} has no sign-in page."))
}

fn told(why: Unanswered) -> String {
    let why = String::from(why);
    why.strip_prefix("MCP server ").map(str::to_string).unwrap_or(why)
}

/// The code in what the user entered, which may be the whole address the
/// browser was sent back to.
fn code_in(entered: &str) -> Result<String, String> {
    let entered = entered.trim();
    let Some(address) = reqwest::Url::parse(entered).ok().filter(|address| address.has_host()) else { return Ok(entered.into()) };
    let given = |name: &str| address.query_pairs().find(|(given, _)| given == name).map(|(_, value)| value.into_owned()).filter(|value| !value.is_empty());
    if let Some(why) = given("error_description").or_else(|| given("error")) {
        return Err(format!("The sign-in was refused: {why}"));
    }
    given("code").ok_or_else(|| "This address has no sign-in code.".into())
}

/// The addresses an account is signed in to, and whether each sign-in is still
/// good.
pub struct SignIns(Map<String, Value>);

impl SignIns {
    /// `account` is its folder.
    pub fn of(account: &Path) -> Self {
        Self(read_credentials(&account.join("antigravity-cli").join(MCP_TOKENS)))
    }

    /// Whether a server needs a sign-in is not known before the agent connects
    /// to it, so without one there is no answer.
    fn auth(&self, server: &mcp::Server, now: DateTime<Utc>) -> Option<Auth> {
        let token = &self.0.get(server.url.as_deref()?)?["token"];
        text(&token["access_token"])?;
        let ends = token["expiry"].as_str().and_then(|ends| DateTime::parse_from_rfc3339(ends).ok());
        // The first year stands for never.
        let over = ends.is_some_and(|ends| ends.year() > 1 && ends < now) && text(&token["refresh_token"]).is_none();
        Some(if over { Auth::Expired } else { Auth::SignedIn })
    }

    /// Say whether the account is signed in to a server.
    pub fn note(&self, server: &mut mcp::Server) {
        server.auth = self.auth(server, Utc::now());
    }

    /// Say whether the account is signed in to a server, and offer the sign-in
    /// unless its entry has the authorization already.
    pub fn offer(&self, server: &mut mcp::Server) {
        self.note(server);
        let authorized = server.headers.iter().flat_map(Map::keys).any(|name| name.eq_ignore_ascii_case("authorization"));
        if !authorized {
            server.offer_sign_in();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_cli::mcp::{Action, McpPlace};

    #[test]
    fn the_code_is_taken_out_of_an_address() {
        assert_eq!(code_in(" 4/0AX4 "), Ok("4/0AX4".into()));
        assert_eq!(code_in("http://127.0.0.1:41999/callback?state=abc&code=4%2F0AX4&scope=read"), Ok("4/0AX4".into()));
        assert_eq!(code_in("part:with-a-colon"), Ok("part:with-a-colon".into()), "a code may look like an address without a host");
        assert_eq!(code_in("https://x.example/callback?error=access_denied&error_description=You+said+no"), Err("The sign-in was refused: You said no".into()));
        assert_eq!(code_in("https://x.example/authorize?client_id=1"), Err("This address has no sign-in code.".into()));
    }

    fn offered(config: Value, tokens: Value) -> (Option<Auth>, Vec<Action>) {
        let place = McpPlace { source: "user", label: "Account" };
        let mut server = super::super::mcp::server("notes", place, Path::new("/x"), &config);
        SignIns(tokens.as_object().unwrap().clone()).offer(&mut server);
        (server.auth, server.actions)
    }

    #[test]
    fn a_sign_in_that_ended_can_be_renewed() {
        let at = |token: Value| offered(json!({"serverUrl": "https://a/mcp"}), json!({"https://a/mcp": {"token": token}}));
        let old = "2020-01-01T00:00:00Z";
        assert_eq!(at(json!({"access_token": "t", "expiry": old})), (Some(Auth::Expired), vec![Action::SignIn]));
        assert_eq!(at(json!({"access_token": "t", "expiry": old, "refresh_token": "r"})), (Some(Auth::SignedIn), vec![Action::SignOut]));
        assert_eq!(at(json!({"access_token": "t", "expiry": "0001-01-01T00:00:00Z"})), (Some(Auth::SignedIn), vec![Action::SignOut]));
        assert_eq!(at(json!({})), (None, vec![Action::SignIn]));
    }

    #[test]
    fn a_server_with_its_own_key_or_on_this_computer_has_no_sign_in() {
        assert_eq!(offered(json!({"serverUrl": "https://a/mcp", "headers": {"authorization": "Bearer x"}}), json!({})), (None, vec![]));
        assert_eq!(offered(json!({"command": "true"}), json!({})), (None, vec![]));
    }
}

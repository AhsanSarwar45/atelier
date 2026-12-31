//! What signs a request to a connector in. Asked for on every request: the
//! tokens are renewed here, by one request at a time, because many services end
//! a refresh token the moment it is used.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, AUTHORIZATION};

use super::definitions::{Kind, SignIn};
use super::store::{self, Connector, Secrets, State};
use super::oauth;
use crate::launch;

/// How long the token a program printed is used before it is asked again.
const ASK_AGAIN: Duration = Duration::from_secs(300);
/// How long a program may take to print its token.
const PRINT_WITHIN: Duration = Duration::from_secs(20);

#[derive(Clone, Debug)]
pub enum Refused {
    /// It has to be signed in to again.
    SignedOut,
    Failed(String),
}

/// The headers of a signed-in request.
#[derive(Clone, Default)]
pub struct Signed {
    pub headers: HeaderMap,
    /// What was sent, to tell a new token from the one that was refused.
    token: String,
    /// Which sign-in it is. A renewed token is of the same one.
    pub sign_in: String,
}

impl Signed {
    fn new(header: HeaderName, prefix: &str, token: &str, sign_in: String) -> Result<Self, Refused> {
        let mut value = HeaderValue::from_str(&format!("{prefix}{token}"))
            .map_err(|_| Refused::Failed("The key has a character that cannot be sent.".into()))?;
        value.set_sensitive(true);
        Ok(Self { headers: HeaderMap::from_iter([(header, value)]), token: token.into(), sign_in })
    }
}

/// One lock for each sign-in that is being renewed.
async fn turn(id: &str) -> tokio::sync::OwnedMutexGuard<()> {
    static TURNS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    let turn = {
        let mut turns = TURNS.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner);
        turns.entry(id.to_string()).or_default().clone()
    };
    turn.lock_owned().await
}

/// The headers for a request to `connector`. `refused` are those the service
/// has just refused: they are renewed, or it is signed out.
pub async fn headers(connector: &Connector, refused: Option<&Signed>) -> Result<Signed, Refused> {
    let secrets = connector.secrets().map_err(Refused::Failed)?;
    if secrets.signed_out {
        return Err(Refused::SignedOut);
    }
    match connector.sign_in {
        Kind::Oauth => oauth_headers(connector, secrets, refused).await,
        Kind::Key => {
            let signed = key(connector, &secrets)?;
            if refused.is_some_and(|refused| refused.token == signed.token) { Err(Refused::SignedOut) } else { Ok(signed) }
        }
        Kind::Program => {
            let signed = program(connector, refused.is_some()).await?;
            if refused.is_some_and(|refused| refused.token == signed.token) { Err(Refused::SignedOut) } else { Ok(signed) }
        }
        Kind::None => {
            if refused.is_some() {
                return Err(Refused::SignedOut);
            }
            custom(&secrets)
        }
    }
}

async fn oauth_headers(connector: &Connector, secrets: Secrets, refused: Option<&Signed>) -> Result<Signed, Refused> {
    let bearer = |signed_in: &oauth::SignedIn| Signed::new(AUTHORIZATION, "Bearer ", &signed_in.access, signed_in.since.to_string());
    let refused = refused.map(|refused| refused.token.clone());
    let signed_in = secrets.oauth.ok_or(Refused::SignedOut)?;
    if !is_stale(&signed_in, refused.as_deref()) {
        return bearer(&signed_in);
    }
    if connector.trial.is_some() {
        return if refused.is_some() { Err(Refused::SignedOut) } else { bearer(&signed_in) };
    }
    // The service ends the old refresh token when it gives the new one, so the
    // new one is saved also when the agent has given up its request by then.
    let renewed = super::to_end(renewed(connector.id.clone(), refused)).await.map_err(Refused::Failed)??;
    bearer(&renewed)
}

/// Whether it has ended, or is the one that was `refused`.
fn is_stale(signed_in: &oauth::SignedIn, refused: Option<&str>) -> bool {
    signed_in.is_over() || refused == Some(signed_in.access.as_str())
}

/// The sign-in of a saved connector, renewed when it still has to be.
async fn renewed(id: String, refused: Option<String>) -> Result<oauth::SignedIn, Refused> {
    let _turn = turn(&id).await;
    // Another request may have renewed it while this one waited.
    let mut secrets = store::secrets(&id).map_err(Refused::Failed)?;
    let signed_in = secrets.oauth.clone().ok_or(Refused::SignedOut)?;
    if !is_stale(&signed_in, refused.as_deref()) {
        return Ok(signed_in);
    }
    let renewed = match oauth::renew(&signed_in).await {
        Some(Ok(renewed)) => renewed,
        // Its end is a guess of this computer's clock: the service decides.
        None if refused.is_none() => return Ok(signed_in),
        None => return Err(Refused::SignedOut),
        Some(Err(refusal)) if refusal.is_final() => {
            tracing::info!(connector = %id, code = ?refusal.code, "A connector has to be signed in to again");
            return Err(Refused::SignedOut);
        }
        Some(Err(refusal)) => return Err(Refused::Failed(refusal.said("did not renew the sign-in"))),
    };
    secrets.oauth = Some(renewed.clone());
    // One that cannot be saved is lost at the next start, and the user is told
    // so then.
    if let Err(error) = store::save_secrets(&id, &secrets) {
        tracing::error!(connector = %id, %error, "Could not save a renewed sign-in");
    }
    Ok(renewed)
}

fn way(connector: &Connector, kind: Kind) -> Option<&'static SignIn> {
    connector.definition()?.way(kind)
}

fn key(connector: &Connector, secrets: &Secrets) -> Result<Signed, Refused> {
    let key = secrets.key.as_deref().ok_or(Refused::SignedOut)?;
    let (header, prefix) = match way(connector, Kind::Key) {
        Some(SignIn::Key { header, prefix, .. }) => (header.as_str(), prefix.as_str()),
        _ => ("authorization", "Bearer "),
    };
    let header = HeaderName::try_from(header).map_err(|error| Refused::Failed(error.to_string()))?;
    Signed::new(header, prefix, key, key.into())
}

fn custom(secrets: &Secrets) -> Result<Signed, Refused> {
    let mut headers = HeaderMap::new();
    for (name, value) in &secrets.headers {
        let name = HeaderName::try_from(name).map_err(|_| Refused::Failed(format!("\"{name}\" is not a header's name.")))?;
        let mut value = HeaderValue::from_str(value).map_err(|_| Refused::Failed(format!("The value of {name} cannot be sent.")))?;
        value.set_sensitive(true);
        headers.insert(name, value);
    }
    Ok(Signed { headers, ..Signed::default() })
}

async fn program(connector: &Connector, again: bool) -> Result<Signed, Refused> {
    let Some(SignIn::Program { name, command }) = way(connector, Kind::Program) else { return Err(Refused::SignedOut) };
    let token = printed(name, command, again).await.map_err(|_| Refused::SignedOut)?;
    Signed::new(AUTHORIZATION, "Bearer ", &token, String::new())
}

/// The token `command` prints, kept for a while.
pub async fn printed(name: &str, command: &[String], again: bool) -> Result<String, String> {
    static PRINTED: OnceLock<Mutex<HashMap<Vec<String>, (String, Instant)>>> = OnceLock::new();
    let kept = PRINTED.get_or_init(Mutex::default);
    if !again {
        if let Some((token, at)) = kept.lock().unwrap_or_else(PoisonError::into_inner).get(command) {
            if at.elapsed() < ASK_AGAIN {
                return Ok(token.clone());
            }
        }
    }
    let (program, args) = command.split_first().ok_or("The definition has no command.")?;
    let mut run = launch::command(launch::Purpose::Tool, program);
    run.args(args).stdin(std::process::Stdio::null()).kill_on_drop(true);
    let output = tokio::time::timeout(PRINT_WITHIN, run.output())
        .await
        .map_err(|_| format!("{name} did not answer in time."))?
        .map_err(|_| format!("{name} is not installed on this computer."))?;
    let token = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() || token.is_empty() || token.contains(char::is_whitespace) {
        return Err(format!("{name} is not signed in on this computer."));
    }
    kept.lock().unwrap_or_else(PoisonError::into_inner).insert(command.to_vec(), (token.clone(), Instant::now()));
    Ok(token)
}

/// Save a sign-in that worked, with what `save` saves of its connector. The one
/// it takes the place of is ended, or this one when it could not be saved.
pub async fn replace(id: &str, secrets: &Secrets, save: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let turn = turn(id).await;
    let before = store::secrets(id)?;
    let saved = store::save_secrets(id, secrets).and_then(|()| save());
    if saved.is_err() {
        // A connector that is not there, or not any more, leaves no sign-in.
        let is_there = store::read()?.find(id).is_some();
        if is_there { store::save_secrets(id, &before)? } else { store::remove_files(id)? }
    }
    drop(turn);
    if let Some(ended) = if saved.is_ok() { &before.oauth } else { &secrets.oauth } {
        end(ended).await;
    }
    saved
}

/// End the sign-in at the service and delete it here.
pub async fn sign_out(id: &str) -> Result<(), String> {
    let turn = turn(id).await;
    let mut secrets = store::secrets(id)?;
    let ended = secrets.oauth.take();
    secrets.key = None;
    secrets.signed_out = true;
    store::save_secrets(id, &secrets)?;
    store::note_state(id, State::SignedOut, Some("Signed out".into()));
    drop(turn);
    if let Some(ended) = ended {
        end(&ended).await;
    }
    Ok(())
}

/// Remove a connector, and end its sign-in at the service.
pub async fn disconnect(id: &str) -> Result<(), String> {
    let turn = turn(id).await;
    let ended = store::secrets(id)?.oauth;
    store::remove(id)?;
    drop(turn);
    if let Some(ended) = ended {
        end(&ended).await;
    }
    Ok(())
}

/// End a sign-in that is not used here any more at the service too. Google and
/// others end every sign-in of the same app with it, so it is left to run out
/// while a connector still uses that app.
pub async fn end(signed_in: &oauth::SignedIn) {
    let of = |one: &oauth::SignedIn| (one.server.issuer.clone(), one.client.id.clone());
    let others = store::read().map(|saved| saved.connectors).unwrap_or_default();
    let mut used = others.iter().filter_map(|connector| store::secrets(&connector.id).ok()?.oauth);
    if !used.any(|one| of(&one) == of(signed_in)) {
        oauth::revoke(signed_in).await;
    }
}

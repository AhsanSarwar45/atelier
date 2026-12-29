//! Signing a device up to be pushed to, and telling it which key to use.
//!
//! Stored by the server rather than the browser for the same reason the search
//! settings are: the thing that sends the notification is the server, and it
//! has to still know where to send when no browser is running (bw-ndlu.3).

use std::convert::Infallible;
use std::time::Duration;

use axum::{
    extract::{Query, State},
    http::StatusCode,
    middleware,
    response::sse::{Event, KeepAlive, Sse},
    routing::{get, post},
    Json, Router,
};
use futures::{stream, Stream, StreamExt};
use serde::{Deserialize, Serialize};
use tokio_stream::wrappers::ReceiverStream;

use crate::push::{self, Note, Registration, Wants};
use crate::routes::projects::AppState;
use crate::routes::workbench::WorkbenchState;
use crate::workbench::notice;

type Refusal = (StatusCode, String);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublicKey {
    /// `null` when this copy cannot make a key at all, which the settings
    /// screen reads as "notifications work only while a window is open".
    key: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Leaving {
    endpoint: String,
}

/// GET /api/push/key
async fn key(State(db): State<AppState>) -> Json<PublicKey> {
    match push::public_key(&db) {
        Ok(key) => Json(PublicKey { key: Some(key) }),
        Err(why) => {
            tracing::warn!("no push key could be made: {why}");
            Json(PublicKey { key: None })
        }
    }
}

/// POST /api/push/subscribe
///
/// Sent again whenever the preferences change, so the same endpoint arriving
/// twice replaces the earlier record rather than adding a second one.
async fn subscribe(
    State(db): State<AppState>,
    Json(device): Json<Registration>,
) -> Result<StatusCode, Refusal> {
    if device.endpoint.trim().is_empty() || device.p256dh.trim().is_empty() || device.auth.trim().is_empty() {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Push subscription requires an endpoint and keys.".into(),
        ));
    }
    push::remember(&db, device)
        .map(|()| StatusCode::NO_CONTENT)
        .map_err(|why| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("This device could not be saved: {why}"),
            )
        })
}

/// DELETE /api/push/subscribe
async fn unsubscribe(
    State(db): State<AppState>,
    Json(leaving): Json<Leaving>,
) -> Result<StatusCode, Refusal> {
    push::forget(&db, &leaving.endpoint)
        .map(|()| StatusCode::NO_CONTENT)
        .map_err(|why| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("This device could not be removed: {why}"),
            )
        })
}

#[derive(Serialize)]
struct Sent {
    sent: usize,
}

/// POST /api/push/test
async fn test(State(db): State<AppState>) -> Result<Json<Sent>, Refusal> {
    push::send_test(&db, &reqwest::Client::new())
        .await
        .map(|sent| Json(Sent { sent }))
        .map_err(|why| (StatusCode::INTERNAL_SERVER_ERROR, format!("The test notification could not be sent: {why}")))
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listening {
    /// The `at` of the last note this phone has; without it, only new notes.
    after: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default = "yes")]
    needs_action: bool,
    #[serde(default = "yes")]
    updates: bool,
    /// The kinds that are off, separated by commas; empty when every kind is
    /// on. An app from before there were kinds does not send it.
    off: Option<String>,
}

/// How often an idle connection says it is still there, which is what tells a
/// phone that it has lost the server. Each one wakes a sleeping phone, so it is
/// no more often than needed. `SILENCE_MS` in the app's NotificationService.kt
/// is more than twice this.
const KEEP_ALIVE: Duration = Duration::from_secs(60);

/// GET /api/push/listen
///
/// The Android app's connection: `ready` once it is connected, with the
/// server's time, then a `note` for each notification.
async fn listen(
    State(workbench): State<WorkbenchState>,
    Query(asked): Query<Listening>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, Refusal> {
    let failed = |why: String| (StatusCode::INTERNAL_SERVER_ERROR, why);
    let projects = workbench.projects().ok_or_else(|| failed("the projects are not open yet".into()))?;
    let off = asked.off.map(|off| off.split(',').filter(|kind| !kind.is_empty()).map(str::to_string).collect());
    let wants = Wants { needs_action: asked.needs_action, updates: asked.updates, off };
    let ready = serde_json::json!({ "at": chrono::Utc::now().to_rfc3339() });
    // Listening starts before the tray is read, so nothing falls between them.
    let new = projects.phones.listen(wants.clone());
    let missed = match asked.after {
        Some(after) => missed(&workbench, projects, &wants, after).await.map_err(failed)?,
        None => Vec::new(),
    };
    let told: Vec<_> = missed.iter().map(|note| (note.tag().to_string(), note.at.clone())).collect();
    let new = ReceiverStream::new(new)
        .filter(move |note| std::future::ready(!told.iter().any(|(tag, at)| tag == note.tag() && *at == note.at)));

    let frame = |event: &str, data: serde_json::Value| Ok(Event::default().event(event).data(data.to_string()));
    let frames = stream::iter([frame("ready", ready)])
        .chain(stream::iter(missed).chain(new).map(move |note| frame("note", note.phone_json())));
    Ok(Sse::new(frames).keep_alive(KeepAlive::new().interval(KEEP_ALIVE)))
}

/// What happened while a phone was away and is still unread, the oldest first.
async fn missed(
    workbench: &WorkbenchState,
    projects: &crate::db::Database,
    wants: &Wants,
    after: chrono::DateTime<chrono::Utc>,
) -> Result<Vec<Note>, String> {
    let rows = notice::worth_saying(workbench.database(), projects, false).await?;
    let mut notes: Vec<_> = rows
        .into_iter()
        .filter(|row| !row.silent)
        .map(push::note_for)
        .chain(projects.phones.kept())
        .filter(|note| wants.wants(note))
        .filter_map(|note| Some((chrono::DateTime::parse_from_rfc3339(&note.at).ok()?, note)))
        .filter(|(at, _)| *at > after)
        .collect();
    notes.sort_by_key(|(at, _)| *at);
    Ok(notes.into_iter().map(|(_, note)| note).collect())
}

/// The routes, behind the guard the settings next door wear.
pub fn push_routes() -> Router<AppState> {
    Router::new()
        .route("/push/key", get(key))
        .route("/push/subscribe", post(subscribe).delete(unsubscribe))
        .route("/push/test", post(test))
        .layer(middleware::from_fn(crate::local_host::require_local_host))
}

/// The Android app's connection, which reads the chats as well.
pub fn phone_routes() -> Router<WorkbenchState> {
    Router::new()
        .route("/push/listen", get(listen))
        .layer(middleware::from_fn(crate::local_host::require_local_host))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use axum::body::Body;
    use axum::http::{header, Method, Request};
    use serde_json::{json, Value};
    use std::sync::Arc;
    use tower::ServiceExt;

    fn app(db: &AppState) -> Router {
        Router::new().nest("/api", push_routes().with_state(Arc::clone(db)))
    }

    async fn call(db: &AppState, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Vec<u8>) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "localhost")
            .header(header::CONTENT_TYPE, "application/json");
        let request = match body {
            Some(value) => request.body(Body::from(value.to_string())).unwrap(),
            None => request.body(Body::empty()).unwrap(),
        };
        let answer = app(db).oneshot(request).await.unwrap();
        let status = answer.status();
        let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap();
        (status, bytes.to_vec())
    }

    fn a_db() -> AppState {
        Arc::new(Database::new_in_memory().expect("an in-memory database"))
    }

    #[tokio::test]
    async fn the_key_is_offered_and_is_the_same_one_next_time() {
        let db = a_db();
        let (status, body) = call(&db, Method::GET, "/api/push/key", None).await;
        assert_eq!(status, StatusCode::OK);
        let first: Value = serde_json::from_slice(&body).unwrap();
        let key = first["key"].as_str().expect("a key").to_string();
        assert!(!key.is_empty());

        let (_, body) = call(&db, Method::GET, "/api/push/key", None).await;
        let again: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            again["key"].as_str().unwrap(),
            key,
            "a second visit made a new key, which would strand every device already subscribed"
        );
    }

    #[tokio::test]
    async fn a_device_is_remembered_once_however_often_it_registers() {
        let db = a_db();
        let device = json!({
            "endpoint": "https://push.example.com/one",
            "p256dh": "BLMbF9ffKBiWQLCKvTHb6LO8Nb6dcUh6TItC455vu2kElga6PQvUmaFyCdykxY2nOSSL3yKgfbmFLRTUaGv4yV8",
            "auth": "xS03Fi5ErfTNH_l9WHE9Ig",
            "needsAction": true,
            "updates": true,
        });
        let (status, _) = call(&db, Method::POST, "/api/push/subscribe", Some(device.clone())).await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let mut changed = device.clone();
        changed["updates"] = json!(false);
        let (status, _) = call(&db, Method::POST, "/api/push/subscribe", Some(changed)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let devices = push::registrations(&db).unwrap();
        assert_eq!(devices.len(), 1, "the same endpoint was stored twice");
        assert!(!devices[0].wants.updates, "the second registration did not replace the first");
    }

    #[tokio::test]
    async fn a_device_that_leaves_is_forgotten() {
        let db = a_db();
        let device = json!({
            "endpoint": "https://push.example.com/one",
            "p256dh": "BLMbF9ffKBiWQLCKvTHb6LO8Nb6dcUh6TItC455vu2kElga6PQvUmaFyCdykxY2nOSSL3yKgfbmFLRTUaGv4yV8",
            "auth": "xS03Fi5ErfTNH_l9WHE9Ig",
            "needsAction": true,
            "updates": true,
        });
        call(&db, Method::POST, "/api/push/subscribe", Some(device)).await;
        let (status, _) = call(
            &db,
            Method::DELETE,
            "/api/push/subscribe",
            Some(json!({ "endpoint": "https://push.example.com/one" })),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(push::registrations(&db).unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_device_with_no_keys_is_refused_rather_than_stored() {
        let db = a_db();
        let (status, _) = call(
            &db,
            Method::POST,
            "/api/push/subscribe",
            Some(json!({ "endpoint": "https://push.example.com/one", "p256dh": "", "auth": "" })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(push::registrations(&db).unwrap().is_empty());
    }
}

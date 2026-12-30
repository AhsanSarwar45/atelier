//! What the pages ask Sift.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post, put};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use super::store::CLOSED;
use super::settings::{offered, Part};
use super::sources::{Site, Trouble};
use super::{accounts, chats, english, import, library, pages, player, topics, translation, Sift, Switch, What};

/// Why a request was not answered.
#[derive(Debug)]
pub struct Refused {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl Refused {
    pub fn bad(message: impl Into<String>) -> Self {
        Self { status: StatusCode::BAD_REQUEST, code: "invalid", message: message.into() }
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self { status: StatusCode::CONFLICT, code: "conflict", message: message.into() }
    }

    pub fn missing(what: &str) -> Self {
        Self { status: StatusCode::NOT_FOUND, code: "not_found", message: format!("{what} does not exist") }
    }

    fn disabled() -> Self {
        Self { status: StatusCode::NOT_FOUND, code: "sift_disabled", message: CLOSED.into() }
    }
}

impl From<String> for Refused {
    fn from(message: String) -> Self {
        match message == CLOSED {
            true => Self::disabled(),
            false => Self { status: StatusCode::INTERNAL_SERVER_ERROR, code: "failed", message },
        }
    }
}

/// A video's site did not give what was asked for.
impl From<Trouble> for Refused {
    fn from(trouble: Trouble) -> Self {
        let code = match trouble {
            Trouble::Refused(_) => "refused",
            Trouble::Unreadable(_) => "unreadable",
            Trouble::Offline(_) => "offline",
            Trouble::Video(_) => "unavailable",
        };
        Self { status: StatusCode::BAD_GATEWAY, code, message: trouble.text().into() }
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        (self.status, Json(json!({"error": self.message, "code": self.code}))).into_response()
    }
}

pub type Answer = Result<Json<Value>, Refused>;
pub type On = Extension<Arc<Sift>>;

/// Sift's switch and everything behind it, to be mounted at `/api`.
pub fn routes(switch: Arc<Switch>) -> Router {
    let settings = Router::new()
        .route("/settings/sift", get(switch_state).put(change_switch).delete(delete_data))
        .route("/settings/sift/enabled", get(|State(switch): State<Arc<Switch>>| async move { Json(switch.brief()) }))
        .route("/settings/sift/retry", post(try_again))
        .with_state(switch.clone());
    let pages = Router::new()
        .route("/status", get(status))
        .route("/settings", get(read_settings).put(change_settings))
        .route("/topics", get(topics::list).post(topics::add))
        .route("/topics/:id", put(topics::change).delete(topics::delete))
        .route("/search", post(topics::search_now))
        .route("/videos", get(library::list))
        .route("/videos/:id", get(pages::video).patch(pages::mark))
        .route("/videos/:id/position", post(pages::position))
        .route("/videos/:id/score", post(pages::score_now))
        .route("/videos/:id/prepare", post(player::prepare))
        .route("/videos/:id/manifest", get(player::manifest))
        .route("/videos/:id/media/:part/:track", get(player::media))
        .route("/videos/:id/media/:part/:track/:piece", get(player::piece))
        .route("/videos/:id/english/:part/:piece", get(english::piece))
        .route("/videos/:id/captions", get(player::captions))
        .route("/videos/:id/segments", get(player::segments))
        .route("/videos/:id/translate", post(translation::again))
        .route("/videos/:id/chats", get(chats::list).post(chats::start))
        .route("/videos/:id/chats/:chat", post(chats::send))
        .route("/creators", get(pages::creators))
        .route("/creators/:key", get(pages::creator))
        .route("/accounts", get(accounts::list))
        .route("/accounts/:site", put(accounts::add).delete(accounts::remove))
        .route("/criteria", post(pages::add_criterion))
        .route("/criteria/:id", put(pages::change_criterion).delete(pages::delete_criterion))
        .route("/notifications", get(pages::notifications))
        .route("/import", post(import::import))
        .route("/*other", any(|| async { Refused::missing("This address") }))
        .layer(middleware::from_fn_with_state(switch, while_enabled));
    settings.nest("/sift", pages)
        .layer(middleware::from_fn(from_atelier_only))
        .layer(middleware::from_fn(crate::local_host::require_local_host))
}

/// Refuse what another website asks: the browser says where a request is from.
async fn from_atelier_only(request: Request, next: Next) -> Response {
    let headers = request.headers();
    let text = |headers: &HeaderMap, name: header::HeaderName| headers.get(name).and_then(|value| value.to_str().ok()).map(str::to_string);
    let site = headers.get("sec-fetch-site").and_then(|value| value.to_str().ok());
    let foreign_site = site.is_some_and(|site| site != "same-origin" && site != "none");
    let foreign_origin = text(headers, header::ORIGIN).is_some_and(|origin| {
        origin.split_once("://").map(|(_, host)| host.to_string()) != text(headers, header::HOST)
    });
    if foreign_site || foreign_origin {
        return Refused { status: StatusCode::FORBIDDEN, code: "forbidden", message: "Only Atelier's own pages can use Sift".into() }.into_response();
    }
    next.run(request).await
}

/// Everything behind the switch does not exist while it is off.
async fn while_enabled(State(switch): State<Arc<Switch>>, mut request: Request, next: Next) -> Response {
    let Some(sift) = switch.started().await else {
        return Refused::disabled().into_response();
    };
    request.extensions_mut().insert(sift);
    next.run(request).await
}

async fn switch_state(State(switch): State<Arc<Switch>>) -> Answer {
    switch.state().await.map(Json)
}

#[derive(Deserialize)]
struct Wanted {
    enabled: bool,
    /// The scoring AI chosen in the enabling dialog.
    scoring: Option<Value>,
}

async fn change_switch(State(switch): State<Arc<Switch>>, Json(wanted): Json<Wanted>) -> Answer {
    // The change goes on when the page that asked for it is closed.
    let changing = tokio::spawn({
        let switch = switch.clone();
        async move { switch.set(wanted.enabled, wanted.scoring).await }
    });
    changing.await.map_err(|error| error.to_string())??;
    switch.state().await.map(Json)
}

async fn delete_data(State(switch): State<Arc<Switch>>) -> Answer {
    switch.delete().await?;
    switch.state().await.map(Json)
}

async fn try_again(State(switch): State<Arc<Switch>>) -> Answer {
    switch.started().await.ok_or_else(Refused::disabled)?.downloads.try_again();
    Ok(Json(json!({})))
}

async fn status(Extension(sift): On) -> Answer {
    let now = sift.clock.now();
    let count = |status: &str| sift.store.read(|db| db.query_row("SELECT ifnull(sum(count), 0) FROM tally WHERE status = ?1", [status], |row| row.get::<_, i64>(0)));
    let settings = sift.settings.now();
    let working = sift.store.read(|db| {
        db.prepare_cached("SELECT video.id, title, title_en, language FROM job JOIN video ON video.id = job.subject WHERE kind = 'score' AND state = 'running' ORDER BY job.subject")?
            .query_map([], |row| Ok(json!({"id": row.get::<_, String>(0)?, "title": library::title_for(&settings, row.get(1)?, row.get(2)?, row.get::<_, Option<String>>(3)?.as_deref())})))?.collect::<rusqlite::Result<Vec<Value>>>()
    })?;
    let sources: serde_json::Map<String, Value> = Site::ALL.iter().map(|site| (site.name().to_string(), sift.limiter(*site).status(now))).collect();
    Ok(Json(json!({
        "install": sift.downloads.status(), "ytDlp": sift.downloads.yt_dlp_version(), "sources": sources, "notice": sift.notice(),
        "scoring": working, "queued": count("queued")?, "scored": count("scored")?, "failed": count("failed")?,
        "ready": settings.agent(super::settings::Part::Scoring).is_some(), "paused": settings.paused,
        "project": {"id": sift.project, "path": sift.folder.join("chats").to_string_lossy()},
    })))
}

async fn read_settings(Extension(sift): On) -> Answer {
    settings_answer(&sift)
}

fn settings_answer(sift: &Arc<Sift>) -> Answer {
    let settings = sift.settings.now();
    let mut answer = serde_json::to_value(&*settings).map_err(|error| error.to_string())?;
    for (name, part) in [("scoring", Part::Scoring), ("sorting", Part::Sorting), ("translation", Part::Translation)] {
        answer["ai"][name]["offered"] = json!(offered(part));
        answer["ai"][name]["used"] = json!(settings.agent(part));
    }
    answer["custom"] = json!(sift.own_criteria()?);
    answer["usage"] = sift.usage();
    answer["defaults"] = json!(super::points::defaults());
    answer["knownLanguages"] = json!(known_languages(sift)?);
    Ok(Json(answer))
}

/// The languages to choose from: common ones, the chosen ones and every one a
/// video has.
fn known_languages(sift: &Sift) -> Result<Vec<String>, String> {
    let found: Vec<String> = sift.store.read(|db| db.prepare_cached("SELECT DISTINCT language FROM transcript WHERE language IS NOT NULL")?.query_map([], |row| row.get(0))?.collect())?;
    let base = |code: &str| code.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    let all = ["en", "ur", "hi", "pa"].map(String::from).into_iter().chain(sift.settings.now().languages.clone()).chain(found);
    Ok(all.map(|code| base(&code)).collect::<std::collections::BTreeSet<_>>().into_iter().collect())
}

async fn change_settings(Extension(sift): On, Json(changes): Json<Value>) -> Answer {
    let before = sift.settings.now();
    let now = sift.settings.change(&sift.store, &changes).map_err(|error| if error == CLOSED { Refused::disabled() } else { Refused::bad(error) })?;
    if now.criteria != before.criteria {
        sift.refresh_points()?;
    }
    if now.languages != before.languages {
        languages_changed(&sift, &now)?;
        sift.tell(What::Videos);
    }
    sift.tell(What::Settings);
    sift.tell(What::Status);
    sift.stir();
    settings_answer(&sift)
}

/// Translate what the user does not understand now, and stop translating what
/// they do.
fn languages_changed(sift: &Sift, settings: &super::settings::Settings) -> Result<(), String> {
    sift.store.write(|db| {
        let languages: Vec<String> = db.prepare("SELECT DISTINCT language FROM video WHERE language IS NOT NULL")?.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
        for language in languages {
            match settings.understands(&language) {
                true => db.execute("UPDATE video SET subtitle_status = NULL, subtitle_error = NULL WHERE subtitle_status <> 'done' AND language = ?1", [&language])?,
                false => db.execute("UPDATE video SET subtitle_status = 'waiting' WHERE subtitle_status IS NULL AND status = 'scored' AND language = ?1 AND id IN (SELECT video FROM transcript WHERE lines <> '[]')", [&language])?,
            };
        }
        Ok(())
    })
}

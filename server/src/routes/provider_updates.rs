//! What the screens ask about one provider: the versions and updates of its
//! CLI, for the notice and for the Dependencies settings, and what is on its
//! settings page. The work is `provider_cli`'s; this answers for it.

use axum::{
    extract::{Path, Query, State},
    http::{header, StatusCode},
    middleware,
    response::IntoResponse,
    routing::{any, get, post, put},
    Json, Router,
};
use serde::Deserialize;

use crate::provider_cli::capabilities::Releases;
use crate::provider_cli::releases::{self, Refused, Standing};
use crate::provider_cli::{self, CliAdapter, ProviderId};
use crate::routes::projects::AppState;

/// A refusal in the words the user should see, rather than a code alone.
type Refusal = (StatusCode, String);

/// Where the version the user skipped is kept, one setting for each provider.
fn skipped_key(provider: &str) -> String {
    format!("workbench.update.skipped-provider-version.{provider}")
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Asking {
    /// Read both versions again rather than answer from what is kept.
    refresh: bool,
}

#[derive(Deserialize)]
struct Skipping {
    version: Option<String>,
}

fn adapter(provider: &str) -> Result<&'static dyn CliAdapter, Refusal> {
    provider_cli::find(&ProviderId::stored(provider)).map_err(|unknown| (StatusCode::NOT_FOUND, unknown.to_string()))
}

/// How the provider is updated, or why Atelier does not update it.
fn updated(cli: &'static dyn CliAdapter) -> Result<&'static dyn Releases, Refusal> {
    cli.releases().or_refuse().map_err(|why| (StatusCode::UNPROCESSABLE_ENTITY, why))
}

async fn list(State(db): State<AppState>, Query(asked): Query<Asking>) -> Result<Json<Vec<Standing>>, Refusal> {
    let with_releases = provider_cli::all().iter().filter_map(|cli| Some((*cli, cli.releases().yes()?)));
    let mut rows = futures::future::join_all(with_releases.map(|(cli, of)| releases::standing(cli, of, asked.refresh))).await;
    for row in &mut rows {
        row.skipped_version = db
            .setting(&skipped_key(row.provider))
            .map_err(|why| (StatusCode::INTERNAL_SERVER_ERROR, format!("The update settings could not be loaded: {why}")))?;
    }
    Ok(Json(rows))
}

async fn start(Path(provider): Path<String>) -> Result<StatusCode, Refusal> {
    let cli = adapter(&provider)?;
    match releases::start_update(cli, updated(cli)?) {
        Ok(()) => Ok(StatusCode::ACCEPTED),
        Err(Refused::AlreadyRunning) => Err((StatusCode::CONFLICT, format!("{} is already updating.", cli.about().cli_name))),
        Err(Refused::NotInstalled) => Err((StatusCode::CONFLICT, format!("{} isn't installed.", cli.about().cli_name))),
    }
}

async fn skip(State(db): State<AppState>, Path(provider): Path<String>, Json(asked): Json<Skipping>) -> Result<StatusCode, Refusal> {
    let cli = adapter(&provider)?;
    updated(cli)?;
    let version = asked.version.as_deref().map(str::trim).filter(|version| !version.is_empty());
    // Anything but a version would match no release, and hide nothing.
    if let Some(version) = version.filter(|version| !releases::is_version(version)) {
        return Err((StatusCode::UNPROCESSABLE_ENTITY, format!("Enter a version like 1.2.3, not {version:?}.")));
    }
    db.set_setting(&skipped_key(cli.about().id), version)
        .map_err(|why| (StatusCode::INTERNAL_SERVER_ERROR, format!("The update settings could not be saved: {why}")))?;
    Ok(StatusCode::OK)
}

/// What is on the provider's settings page, as its adapter describes it.
async fn settings_schema(Path(provider): Path<String>) -> Result<impl IntoResponse, Refusal> {
    let settings = adapter(&provider)?.settings().or_refuse().map_err(|why| (StatusCode::UNPROCESSABLE_ENTITY, why))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], settings.pages()))
}

/// A page no provider has. An unknown provider is refused by its name first,
/// as on the pages there are.
async fn no_such_page(Path((provider, _)): Path<(String, String)>) -> Refusal {
    match adapter(&provider) {
        Ok(_) => (StatusCode::NOT_FOUND, "Not Found".into()),
        Err(refusal) => refusal,
    }
}

/// The routes, behind the guard the app's own update settings wear: updating
/// runs a program on this computer.
pub fn provider_update_routes() -> Router<AppState> {
    Router::new()
        .route("/providers/updates", get(list))
        .route("/providers/:provider/update", post(start))
        .route("/providers/:provider/update/skip", put(skip))
        .route("/providers/:provider/settings-schema", get(settings_schema))
        .route("/providers/:provider/:page", any(no_such_page))
        .layer(middleware::from_fn(crate::local_host::require_local_host))
}

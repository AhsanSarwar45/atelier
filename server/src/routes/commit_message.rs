//! A commit message written from what is staged, and the setting for which
//! agent writes it.
//!
//! One short AI run with no tools at all: the staged diff goes in and the
//! message comes back as text. Nothing is committed here — the panel puts the
//! answer in the message box, where it can be read and changed before anything
//! is saved.

use std::sync::Arc;

use axum::{
    extract::State,
    http::StatusCode,
    middleware,
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use serde::{Deserialize, Serialize};

use crate::ai_run::{self, FailureKind, Request};
use crate::db::Database;
use crate::provider_cli::one_shot_providers;
use crate::routes::git::{checked_repo, run_git, spoke_or_refused, GitJson, Refused};
use crate::routes::projects::AppState;

type Refusal = (StatusCode, String);

const PROVIDER: &str = "workbench.commit-message.provider";
const PROFILE: &str = "workbench.commit-message.profile";
const MODEL: &str = "workbench.commit-message.model";
const EFFORT: &str = "workbench.commit-message.effort";

/// How much of the diff the agent is shown. A commit larger than this is
/// summarised from its file list and the first part of its changes.
const MOST_DIFF_BYTES: usize = 60_000;

/// Which agent writes commit messages. Every field unset means the first
/// installed agent with its own defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitMessageSettings {
    pub provider: Option<String>,
    pub profile: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl CommitMessageSettings {
    /// `prompt` for `feature`, on the agent chosen here.
    pub(crate) fn request(self, feature: &'static str, prompt: impl Into<String>) -> Request {
        Request {
            provider: self.provider,
            profile: self.profile,
            model: self.model,
            effort: self.effort,
            ..Request::new(feature, prompt)
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Choosing {
    provider: Option<String>,
    profile: Option<String>,
    model: Option<String>,
    effort: Option<String>,
}

pub fn commit_message_settings(db: &crate::db::Database) -> Result<CommitMessageSettings, String> {
    let read = |key: &str| db.setting(key).map_err(|why| why.to_string());
    Ok(CommitMessageSettings {
        provider: read(PROVIDER)?,
        profile: read(PROFILE)?,
        model: read(MODEL)?,
        effort: read(EFFORT)?,
    })
}

async fn read(State(db): State<AppState>) -> Result<Json<CommitMessageSettings>, Refusal> {
    commit_message_settings(&db)
        .map(Json)
        .map_err(|why| unreadable("The commit message settings could not be loaded", why))
}

async fn write(
    State(db): State<AppState>,
    Json(asked): Json<Choosing>,
) -> Result<Json<CommitMessageSettings>, Refusal> {
    let provider = trimmed(asked.provider.as_deref());
    if let Some(named) = provider {
        if !can_write(named) {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("Commit messages cannot be generated with {named}."),
            ));
        }
    }
    for (key, value) in [
        (PROVIDER, provider),
        (PROFILE, trimmed(asked.profile.as_deref())),
        (MODEL, trimmed(asked.model.as_deref())),
        (EFFORT, trimmed(asked.effort.as_deref())),
    ] {
        db.set_setting(key, value)
            .map_err(|why| unreadable("The commit message settings could not be saved", why))?;
    }
    read(State(db)).await
}

fn can_write(provider: &str) -> bool {
    one_shot_providers().any(|name| name == provider)
}

fn trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn unreadable(what: &str, why: impl std::fmt::Display) -> Refusal {
    (StatusCode::INTERNAL_SERVER_ERROR, format!("{what}: {why}"))
}

/// `GET`/`PUT /api/settings/commit-message`, from this computer only.
pub fn commit_message_settings_routes() -> Router<AppState> {
    Router::new()
        .route("/settings/commit-message", get(read).put(write))
        .layer(middleware::from_fn(crate::local_host::require_local_host))
}

/// Request body for writing a message.
#[derive(Deserialize)]
pub struct GenerateRequest {
    /// Absolute working directory of the repository.
    pub path: String,
}

/// Cut `text` to at most `most` bytes without splitting a character.
fn cut_to(text: &str, most: usize) -> &str {
    if text.len() <= most {
        return text;
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// What the agent is asked, with the staged changes under it.
fn prompt_for(files: &str, recent: &str, diff: &str) -> String {
    let shown = cut_to(diff, MOST_DIFF_BYTES);
    let cut = if shown.len() < diff.len() {
        "\n[The diff is truncated here. The file list above is complete.]\n"
    } else {
        ""
    };
    let recent = if recent.trim().is_empty() {
        String::new()
    } else {
        format!("Recent commit subjects in this repo, for style:\n{recent}\n\n")
    };
    format!(
        "Write a Git commit message for the staged changes below.\n\
         Rules:\n\
         - First line: a summary of at most 72 characters, in the imperative mood, with no period at the end.\n\
         - Follow the style of the recent commit subjects when there are any.\n\
         - Add a blank line and a short body only when the change needs explaining.\n\
         - Output the commit message and nothing else: no preamble, no quotes, no code fence.\n\
         - Do not use any tools. Everything you need is below.\n\n\
         {recent}Staged files:\n{files}\n\nStaged diff:\n{shown}{cut}"
    )
}

/// The message out of what the agent printed: no code fence, no quotes round
/// the whole of it, no trailing space.
fn message_from(said: &str) -> String {
    let mut text = said.trim();
    if let Some(inside) = text.strip_prefix("```") {
        let inside = inside.strip_suffix("```").unwrap_or(inside);
        // The fence may name a language on its own first line.
        text = match inside.split_once('\n') {
            Some((first, rest)) if !first.trim().contains(' ') && first.trim().len() < 12 => rest,
            _ => inside,
        }
        .trim();
    }
    text.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// Write a commit message for what is staged.
///
/// # Endpoint
///
/// `POST /api/git/commit-message` — `{ path }` → `{ message }`
pub async fn generate(
    Extension(db): Extension<Arc<Database>>,
    GitJson(body): GitJson<GenerateRequest>,
) -> Result<Response, Refused> {
    let repo = checked_repo(&body.path)?;

    let files = spoke_or_refused(
        run_git(&repo, &["diff", "--cached", "--no-color", "--stat=200"]).await?,
    )?;
    let files = String::from_utf8_lossy(&files.stdout).into_owned();
    if files.trim().is_empty() {
        return Err(Refused::new(StatusCode::CONFLICT, "Stage changes first."));
    }
    let diff = spoke_or_refused(
        run_git(&repo, &["diff", "--cached", "--no-color", "--no-ext-diff"]).await?,
    )?;
    let diff = String::from_utf8_lossy(&diff.stdout).into_owned();
    // A repository with nothing committed has no log, and that is no failure.
    let recent = match run_git(&repo, &["log", "-8", "--format=%s"]).await {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
        _ => String::new(),
    };

    let settings = commit_message_settings(&db)
        .map_err(|why| Refused::new(StatusCode::INTERNAL_SERVER_ERROR, why))?;
    if settings.provider.as_deref().is_some_and(|provider| !can_write(provider)) {
        let able: Vec<String> = one_shot_providers().map(capitalised).collect();
        return Err(Refused::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("Commit messages are generated with {}. Choose one in Settings.", able.join(" or ")),
        ));
    }
    let request = Request { waited_for: true, ..settings.request("commit-message", prompt_for(&files, &recent, &diff)) };
    let reply = ai_run::run(Some(db), request).await.map_err(|failure| match failure.kind {
        FailureKind::StopLevel => Refused::new(StatusCode::TOO_MANY_REQUESTS, failure.message),
        FailureKind::Unavailable => Refused::new(StatusCode::UNPROCESSABLE_ENTITY, failure.message),
        FailureKind::TimedOut => Refused::new(StatusCode::GATEWAY_TIMEOUT, "Generating the message took too long."),
        _ => Refused::new(StatusCode::BAD_GATEWAY, failure.message),
    })?;
    let message = message_from(&reply.text);
    if message.is_empty() {
        return Err(Refused::new(StatusCode::BAD_GATEWAY, format!("{} returned an empty message.", reply.provider)));
    }
    Ok(Json(serde_json::json!({ "message": message })).into_response())
}

fn capitalised(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fenced_answer_loses_its_fence() {
        assert_eq!(message_from("```\nFix the thing\n\nBody.\n```"), "Fix the thing\n\nBody.");
        assert_eq!(message_from("```text\nFix the thing\n```"), "Fix the thing");
    }

    #[test]
    fn a_plain_answer_is_kept_as_written() {
        assert_eq!(message_from("  Add remote button  \n\nWhy it matters.  \n"), "Add remote button\n\nWhy it matters.");
    }

    #[test]
    fn a_long_diff_is_cut_and_says_so() {
        let diff = "é".repeat(MOST_DIFF_BYTES);
        let prompt = prompt_for(" a.txt | 1 +\n", "", &diff);
        assert!(prompt.contains("The diff is truncated here"));
        assert!(prompt.len() < diff.len());
    }

    #[test]
    fn a_short_diff_is_sent_whole() {
        let prompt = prompt_for(" a.txt | 1 +\n", "Add the panel\n", "+hello\n");
        assert!(prompt.contains("+hello"));
        assert!(prompt.contains("Add the panel"));
        assert!(!prompt.contains("truncated"));
    }
}

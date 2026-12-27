//! Short AI runs (docs/designs/sift.md, "AI run service"): one prompt to
//! one of the providers, with no chat, and one answer back.
//!
//! Dropping the future [`run`] returns cancels the run: its processes end and
//! its record says `cancelled`.

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::db::Database;

/// How many runs one account has at once. Others wait for a place, and those
/// the user is waiting for go first.
pub const MOST_AT_ONCE: usize = 8;

/// What a run is asked, and which agent it runs on.
#[derive(Clone, Debug)]
pub struct Request {
    /// The feature that asks, as its record names it: `commit-message`.
    pub feature: &'static str,
    /// The provider's name; the first installed when unset.
    pub provider: Option<String>,
    /// The account; the computer's own when unset.
    pub profile: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub system: Option<String>,
    pub prompt: String,
    pub images: Vec<Image>,
    /// The JSON Schema the answer must match.
    pub schema: Option<Value>,
    pub tools: Tools,
    pub time_limit: Duration,
    /// The user is waiting for the answer.
    pub waited_for: bool,
}

impl Request {
    /// `prompt` for `feature`, with no tools, on the first installed agent.
    pub fn new(feature: &'static str, prompt: impl Into<String>) -> Self {
        Self {
            feature,
            provider: None,
            profile: None,
            model: None,
            effort: None,
            system: None,
            prompt: prompt.into(),
            images: Vec::new(),
            schema: None,
            tools: Tools::None,
            time_limit: Duration::from_secs(120),
            waited_for: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Image {
    /// `image/jpeg`, `image/png`, `image/webp` or `image/gif`.
    pub media_type: String,
    pub bytes: Vec<u8>,
}

/// What a run may use besides its prompt.
#[derive(Clone, Debug)]
pub enum Tools {
    None,
    /// Web search and reading web pages.
    Web,
    /// One of Atelier's own MCP servers.
    Server { name: String, url: String, token: String },
}

#[derive(Clone, Debug)]
pub struct Reply {
    pub provider: String,
    pub text: String,
    /// The answer, checked against the request's schema.
    pub answer: Option<Value>,
    /// The web pages the run found or read.
    pub sources: Vec<Source>,
    pub tokens: Option<Tokens>,
    /// In dollars; `None` when the provider does not state it.
    pub cost: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub title: Option<String>,
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
}

#[derive(Clone, Debug)]
pub struct Failure {
    pub kind: FailureKind,
    /// The reason, for the user.
    pub message: String,
    /// When a usage limit resets, in the provider's words.
    pub resets: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    UsageLimit,
    /// The account is at the stop level the user set for it.
    StopLevel,
    SignedOut,
    ModelUnavailable,
    Offline,
    TimedOut,
    WrongFormat,
    Refused,
    /// The agent is not installed, or cannot do what was asked.
    Unavailable,
    Failed,
}

/// A run as Atelier's database keeps it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub feature: String,
    pub provider: String,
    /// The account: a profile, or `system` for the computer's own.
    pub account: String,
    /// `None` when none was chosen and the provider did not name the one it used.
    pub model: Option<String>,
    /// `running`, `done`, `cancelled`, or what it failed on: `usage-limit`,
    /// `stop-level`, `signed-out`, `model-unavailable`, `offline`,
    /// `timed-out`, `wrong-format`, `refused`, `failed`.
    pub outcome: String,
    pub tokens: Option<Tokens>,
    pub cost: Option<f64>,
}

/// Run `request` and keep its record in `records`.
pub async fn run(_records: Option<Arc<Database>>, _request: Request) -> Result<Reply, Failure> {
    Err(Failure {
        kind: FailureKind::Unavailable,
        message: "The AI run service is not built yet.".into(),
        resets: None,
    })
}

/// The latest runs, newest first, at most `most`.
pub fn records(_db: &Database, _most: usize) -> Result<Vec<Record>, String> {
    Ok(Vec::new())
}

/// Record the runs still `running` as `cancelled`: they ended with the app
/// that started them. For the app's start, before any run.
pub fn mark_interrupted(_db: &Database) -> Result<usize, String> {
    Ok(0)
}

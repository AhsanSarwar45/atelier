//! How much of an account's plan is used, in one shape for every provider.
//! `workbench/usage.rs` decides when an account is read and what is shown when
//! it cannot be; an adapter only reads.

use std::path::Path;
use std::time::Duration;

use futures::future::BoxFuture;
use serde::Serialize;
use serde_json::Value;

use super::support::Support;
use super::{Account, Refusal};

/// How much of the account's plan is used. `folder` is the account's folder.
pub trait Usage: Send + Sync {
    /// How long a reading stands before the account is read again.
    fn max_age(&self) -> Duration;
    /// Read the account now. An account with no plan to read is a reading that
    /// is not `available`; a provider that gave no figures this time is a
    /// [`Miss`].
    fn read<'a>(&'a self, account: &'a Account, folder: &'a Path) -> BoxFuture<'a, Result<PlanUsage, Miss>>;
    /// The last reading the provider's own program saved, while it is recent
    /// enough to show. Its `at` is when the program took it.
    fn saved(&self, folder: &Path) -> Option<PlanUsage>;
    /// Whether an account has limits that it can be stopped before.
    fn limits(&self) -> Support<()>;
    /// What the usage was spent on.
    fn breakdown(&self) -> Support<dyn Breakdown>;
    /// Using a reset the account holds.
    fn reset(&self) -> Support<dyn Resets>;
}

/// A reading that also says what the usage was spent on. It may take long, so
/// it is asked for only while the user looks at it.
pub trait Breakdown: Send + Sync {
    fn read<'a>(&'a self, account: &'a Account) -> BoxFuture<'a, Result<PlanUsage, String>>;
}

pub trait Resets: Send + Sync {
    /// Use the reset with this id. An empty id means the next one the provider
    /// chooses. `attempt` identifies the attempt, so a retry of the same one
    /// cannot use a second reset.
    fn use_one<'a>(
        &'a self,
        account: &'a Account,
        folder: &'a Path,
        id: &'a str,
        attempt: &'a str,
    ) -> BoxFuture<'a, Result<ResetOutcome, String>>;
}

/// Why there are no figures this time, in a sentence for the user.
#[derive(Debug, PartialEq)]
pub enum Miss {
    /// The provider asked not to be read again yet, for this long where it
    /// said how long.
    Wait { after: Option<Duration>, why: String },
    Failed(String),
}

impl From<String> for Miss {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

impl From<Refusal> for Miss {
    fn from(refusal: Refusal) -> Self {
        Self::Failed(refusal.message)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanUsage {
    pub available: bool,
    pub plan: Option<String>,
    /// The limits the plan has, in the order they are shown.
    pub windows: Vec<PlanWindow>,
    pub credits: Option<PlanCredits>,
    /// The money an account that pays for what it uses has left, one for each
    /// currency.
    pub balances: Vec<Balance>,
    /// The page where the user adds money to the balance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_up: Option<&'static str>,
    pub driving: Vec<Driving>,
    /// Usage resets the account holds, or `None` when the provider did not say.
    pub resets: Option<PlanResets>,
    /// When it was read, ISO 8601.
    pub at: String,
}

impl PlanUsage {
    /// An account without a plan to read.
    pub fn none(plan: Option<String>, at: String) -> Self {
        Self { available: false, plan, windows: vec![], credits: None, balances: vec![], top_up: None, driving: vec![], resets: None, at }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Balance {
    pub left: f64,
    /// ISO 4217, such as `USD`.
    pub currency: String,
}

/// One limit: how much of it is used, and when it starts again.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanWindow {
    pub key: String,
    pub label: String,
    /// The short name it has in a chat's header. A window without one is shown
    /// only among all the limits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chip: Option<&'static str>,
    pub percent: Option<f64>,
    /// ISO 8601.
    pub resets_at: Option<String>,
    pub severity: Severity,
    /// How long the window is, where it is known.
    pub span_seconds: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Normal,
    Warning,
    Critical,
}

impl Severity {
    /// From the percent used, with the percents a warning and a critical state
    /// start at.
    pub fn of(percent: Option<f64>, warning: f64, critical: f64) -> Self {
        match percent {
            Some(percent) if percent >= critical => Self::Critical,
            Some(percent) if percent >= warning => Self::Warning,
            _ => Self::Normal,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PlanCredits {
    pub enabled: bool,
    pub percent: Option<f64>,
    pub used: Option<f64>,
    pub limit: Option<f64>,
    pub currency: Option<String>,
    /// How many are left, where they are counted and not spent as money.
    pub remaining: Option<f64>,
}

/// What the usage of one span was spent on.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Driving {
    pub span: &'static str,
    pub requests: i64,
    pub sessions: i64,
    pub traits: Vec<UsageTrait>,
    pub agents: Vec<NamedShare>,
    pub skills: Vec<NamedShare>,
    pub plugins: Vec<NamedShare>,
    pub servers: Vec<NamedShare>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UsageTrait {
    pub key: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<&'static str>,
    pub pct: f64,
}

impl UsageTrait {
    /// A share of the requests, with the words the user reads for its key.
    pub fn new(key: String, pct: f64) -> Self {
        let known = match key.as_str() {
            "cache_miss" => Some(("Requests without cached context", "Requests that could not reuse cached conversation context.")),
            "long_context" => Some(("Long context requests", "Requests from conversations with a large amount of prior context.")),
            "subagent_heavy" => Some(("Requests using subagents", "Requests from sessions that delegated work to subagents.")),
            "high_parallel" => Some(("Parallel agent tasks", "Requests from sessions that ran several agent tasks at the same time.")),
            "cron" => Some(("Scheduled task requests", "Requests started by scheduled tasks.")),
            _ => None,
        };
        Self { label: known.map_or_else(|| key.clone(), |(label, _)| label.into()), detail: known.map(|(_, detail)| detail), key, pct }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NamedShare {
    pub name: String,
    pub pct: f64,
}

/// The usage resets of an account: earned or granted, each refills the
/// current windows early, and may expire.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanResets {
    /// How many the account holds. Can exceed `items` when the provider lists
    /// only some of them.
    pub available: i64,
    pub items: Vec<PlanReset>,
    /// Why none of them can be used right now, when the provider says.
    pub blocked: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanReset {
    /// The provider's own id, handed back unchanged when the reset is used.
    pub id: String,
    pub title: String,
    pub detail: Option<String>,
    /// ISO 8601.
    pub granted_at: Option<String>,
    /// ISO 8601, or `None` when it never expires.
    pub expires_at: Option<String>,
    /// Whether it can be used now.
    pub usable: bool,
    /// Uses left in this reset, when one reset can be used more than once.
    pub left: Option<i64>,
    /// The windows it resets, as [`PlanWindow::key`] values. Empty when the
    /// provider does not say.
    pub clears: Vec<String>,
}

/// What happened when a reset was used, in one set of words for every provider.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ResetOutcome {
    pub outcome: Reset,
    /// A sentence for the user.
    pub message: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reset {
    Reset,
    NothingToReset,
    NoReset,
    AlreadyUsed,
    Cooldown,
    /// It was not used.
    Unavailable,
    /// It may have been used.
    Unconfirmed,
}

impl From<Reset> for ResetOutcome {
    fn from(outcome: Reset) -> Self {
        let message = match outcome {
            Reset::Reset => "Usage limits reset.",
            Reset::NothingToReset => "Nothing to reset. No limit is in use yet, so the reset was kept.",
            Reset::NoReset => "No reset is available on this account.",
            Reset::AlreadyUsed => "This reset was already used.",
            Reset::Cooldown => "A reset was used recently. Try again later.",
            Reset::Unconfirmed => "Could not confirm the reset. Check your usage in a moment before trying again.",
            Reset::Unavailable => "Couldn't reset your limits. Your reset wasn't used.",
        };
        Self { outcome, message }
    }
}

/// A text in a provider's answer, if it says anything.
pub fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::trim).filter(|said| !said.is_empty()).map(str::to_string)
}

/// A number in a provider's answer.
pub fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

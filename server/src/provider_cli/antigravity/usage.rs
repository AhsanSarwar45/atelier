//! What is left of an account's plan, as `agy usage --json` answers. It has one
//! group of limits for the Gemini models and one for other companies' models.
//! Atelier offers only the Gemini models, so it shows only their limits. The
//! credits beyond the plan are another question, which only a headless run
//! answers.

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use serde_json::Value;

use super::settings::saved_settings;
use super::{run, Antigravity};
use crate::provider_cli::failure::{self, Failure, Kind};
use crate::provider_cli::support::Support;
use crate::provider_cli::usage::{number, text, Breakdown, Miss, PlanCredits, PlanUsage, PlanWindow, Resets, Severity, Usage};
use crate::provider_cli::{plain, Account};

const GROUP: &str = "Gemini Models";
const WITHIN: Duration = Duration::from_secs(30);

/// The setting that has the agent spend credits once the plan is used up.
const USES_CREDITS: &str = "useG1Credits";

/// What it says of an account that pays for each request instead of a plan.
const NO_PLAN: &str = "usage is not available";

impl Usage for Antigravity {
    /// Each reading starts the program twice.
    fn max_age(&self) -> Duration {
        Duration::from_secs(60)
    }

    fn read<'a>(&'a self, account: &'a Account, folder: &'a Path) -> BoxFuture<'a, Result<PlanUsage, Miss>> {
        Box::pin(async move {
            let (limits, credits) = tokio::join!(limits(account), credits(account, folder));
            let limits = limits?;
            Ok(PlanUsage { credits: credits.filter(|_| limits.available), ..limits })
        })
    }

    fn saved(&self, _folder: &Path) -> Option<PlanUsage> {
        None
    }

    fn breakdown(&self) -> Support<dyn Breakdown> {
        Support::No("Antigravity does not say what the usage was spent on.")
    }

    fn reset(&self) -> Support<dyn Resets> {
        Support::No("Saved resets can only be used in Antigravity's terminal.")
    }
}

/// The limits of an account's plan. Not available for an account without one.
async fn limits(account: &Account) -> Result<PlanUsage, Miss> {
    let at = Utc::now().to_rfc3339();
    let ready = match run(&["usage", "--json"])?.on(account).await {
        Err(refusal) if refusal.sign_in => return Ok(PlanUsage::none(None, at)),
        ready => ready?,
    };
    let ended = plain::output(&ready, &crate::workbench::profiles::account_folder(), WITHIN).await?;
    if ended.status.success() {
        let answer = serde_json::from_slice(&ended.stdout).map_err(|_| "Couldn't load Antigravity's usage.".to_string())?;
        return Ok(usage(&answer, at));
    }
    if String::from_utf8_lossy(&ended.stderr).contains(NO_PLAN) { Ok(PlanUsage::none(None, at)) } else { Err(Miss::Failed(plain::failure(&ready, &ended))) }
}

/// The credits an account can go on with once its plan is used up. None for an
/// account without any, such as one of a company.
async fn credits(account: &Account, folder: &Path) -> Option<PlanCredits> {
    let ready = run(&["-p", "/credits", "--output-format", "json"]).ok()?.on(account).await.ok()?;
    let ended = plain::output(&ready, &crate::workbench::profiles::account_folder(), WITHIN).await.ok()?;
    let left = left_of(&serde_json::from_slice(&ended.stdout).ok()?)?;
    let enabled = saved_settings(folder).is_ok_and(|settings| settings.get(USES_CREDITS) == Some(&Value::Bool(true)));
    Some(PlanCredits { enabled, percent: None, used: None, limit: None, currency: None, left: Some(left) })
}

fn left_of(answer: &Value) -> Option<f64> {
    number(&answer["command"]["data"]["remaining_credits"])
}

/// How long the end of a turn waits for the time a limit resets.
const SOON: Duration = Duration::from_secs(10);

/// The failure with the time its limit resets, which the agent does not say.
pub async fn with_the_reset(account: &Account, told: Option<Failure>) -> Option<Failure> {
    let mut failure = told?;
    if failure.kind != Kind::Limit || failure.resets.is_some() {
        return Some(failure);
    }
    if let Ok(Ok(left)) = tokio::time::timeout(SOON, limits(account)).await {
        if let Some((window, at)) = used_up(&left) {
            failure.window = Some(window.into());
            failure.resets = Some(failure::Resets::At(at));
        }
    }
    Some(failure)
}

/// The limit that is used up, and the time it resets. Of two it is the one
/// that resets last.
fn used_up(usage: &PlanUsage) -> Option<(&str, DateTime<Utc>)> {
    let empty = usage.windows.iter().filter(|window| window.percent.is_some_and(|percent| percent >= 100.0));
    let resets = empty.filter_map(|window| Some((window.key.as_str(), window.resets_at.as_deref()?.parse::<DateTime<Utc>>().ok()?)));
    resets.max_by_key(|(_, at)| *at).map(|(key, at)| (if key == "week" { "weekly" } else { key }, at))
}

fn usage(answer: &Value, at: String) -> PlanUsage {
    let groups = answer["command"]["data"]["groups"].as_array().into_iter().flatten();
    let buckets = groups.filter(|group| group["name"] == GROUP).flat_map(|group| group["buckets"].as_array().into_iter().flatten());
    let mut windows: Vec<PlanWindow> = buckets.filter(|bucket| bucket["disabled"] != true).filter_map(window).collect();
    if windows.is_empty() {
        return PlanUsage::none(None, at);
    }
    windows.sort_by_key(|window| window.span_seconds);
    PlanUsage { available: true, windows, ..PlanUsage::none(None, at) }
}

fn window(bucket: &Value) -> Option<PlanWindow> {
    const HOUR: u64 = 60 * 60;
    let length = text(&bucket["window"])?;
    let (key, label, chip, span) = match length.as_str() {
        "5h" => ("session", "This session".to_string(), Some("5h"), Some(5 * HOUR)),
        "weekly" => ("week", "This week".to_string(), Some("wk"), Some(7 * 24 * HOUR)),
        other => (other, format!("Every {other}"), None, None),
    };
    // An amount has no size to compare it with, but none left is all used.
    let none_left = || number(&bucket["remaining_amount"]).filter(|left| *left <= 0.0);
    let percent = number(&bucket["remaining_fraction"]).or_else(none_left).map(|left| ((1.0 - left) * 100.0).clamp(0.0, 100.0));
    Some(PlanWindow {
        key: key.into(),
        label,
        chip,
        percent,
        resets_at: text(&bucket["reset_time"]),
        severity: Severity::of(percent, 75.0, 90.0),
        span_seconds: span,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(buckets: Value) -> PlanUsage {
        let groups = json!([
            {"name": "Gemini Models", "buckets": buckets},
            {"name": "Claude and GPT models", "buckets": [{"id": "3p-weekly", "window": "weekly", "remaining_fraction": 0.0}]},
        ]);
        usage(&json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": groups}}}), "now".into())
    }

    #[test]
    fn the_shortest_limit_is_first_and_other_companies_models_have_none() {
        let read = read(json!([
            {"id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.75, "reset_time": "2099-01-07T00:00:00Z"},
            {"id": "gemini-5h", "window": "5h", "remaining_fraction": 0.05},
        ]));
        let shown: Vec<_> = read.windows.iter().map(|window| (window.key.as_str(), window.percent.map(f64::round), window.severity)).collect();
        assert_eq!(shown, [("session", Some(95.0), Severity::Critical), ("week", Some(25.0), Severity::Normal)]);
        assert_eq!((read.windows[0].resets_at.as_deref(), read.windows[1].resets_at.as_deref()), (None, Some("2099-01-07T00:00:00Z")));
    }

    #[test]
    fn the_limit_that_is_used_up_says_when_it_resets() {
        let left = read(json!([
            {"window": "5h", "remaining_fraction": 0.0, "reset_time": "2099-01-01T05:00:00Z"},
            {"window": "weekly", "remaining_fraction": 0.4, "reset_time": "2099-01-07T00:00:00Z"},
        ]));
        assert_eq!(used_up(&left).map(|(window, at)| (window, at.to_rfc3339())), Some(("session", "2099-01-01T05:00:00+00:00".into())));
        assert_eq!(used_up(&read(json!([{"window": "weekly", "remaining_fraction": 0.4, "reset_time": "2099-01-07T00:00:00Z"}]))), None);
    }

    #[test]
    fn a_limit_without_a_figure_is_not_shown_as_unused() {
        let read = read(json!([{"id": "gemini-5h", "window": "5h"}, {"id": "gemini-weekly", "window": "weekly", "disabled": true}]));
        assert_eq!(read.windows.len(), 1);
        assert_eq!((read.windows[0].percent, read.windows[0].severity), (None, Severity::Normal));
    }

    #[test]
    fn an_amount_says_only_whether_the_limit_is_used_up() {
        let percent = |amount: f64| read(json!([{"window": "5h", "remaining_amount": amount}])).windows[0].percent;
        assert_eq!((percent(0.0), percent(12.0)), (Some(100.0), None));
    }

    /// As Antigravity CLI 1.6.4 answered an account with 1234 credits, and one
    /// with an API key.
    #[test]
    fn the_credits_are_those_the_program_counts() {
        let of_a_plan = json!({"status": "SUCCESS", "response": "Remaining credits\t1234\n", "command": {"name": "credits", "data": {"remaining_credits": 1234}}});
        assert_eq!(left_of(&of_a_plan), Some(1234.0));
        assert_eq!(left_of(&json!({"status": "ERROR", "error": "/credits failed: not available with a Gemini API key"})), None);
    }

    #[test]
    fn an_answer_without_limits_is_an_account_without_a_plan() {
        assert!(!usage(&json!({"command": {"data": {}}}), "now".into()).available);
        assert!(!read(json!([])).available);
    }
}

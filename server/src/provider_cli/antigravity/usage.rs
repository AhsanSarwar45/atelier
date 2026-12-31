//! What is left of an account's plan, as `agy usage --json` answers. It has one
//! group of limits for the Gemini models and one for other companies' models.
//! Atelier offers only the Gemini models, so it shows only their limits. The
//! saved resets and the credits beyond the plan are told only by the program's
//! local server.

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use serde_json::{json, Value};

use super::local::{Config, Server, Unanswered};
use super::settings::saved_settings;
use super::{driving, failure as told_by, run, signin, Antigravity};
use crate::provider_cli::failure::{self, Failure, Kind};
use crate::provider_cli::support::Support;
use crate::provider_cli::usage::{
    number, text, Breakdown, Miss, PlanCredits, PlanReset, PlanResets, PlanUsage, PlanWindow, Reset, ResetOutcome, Resets, Severity, Usage,
};
use crate::provider_cli::{plain, Account, Refusal};

const GROUP: &str = "Gemini Models";
const WITHIN: Duration = Duration::from_secs(30);

/// What it says of an account that pays for each request instead of a plan.
const NO_PLAN: &str = "usage is not available";

impl Usage for Antigravity {
    /// Each reading starts the program.
    fn max_age(&self) -> Duration {
        Duration::from_secs(300)
    }

    fn read<'a>(&'a self, account: &'a Account, _: &'a Path) -> BoxFuture<'a, Result<PlanUsage, Miss>> {
        Box::pin(async {
            let limits = limits(account).await?;
            if !limits.available {
                return Ok(limits);
            }
            let (resets, credits) = beyond_the_limits(account, server(account).await).await;
            Ok(PlanUsage { resets, credits, ..limits })
        })
    }

    fn saved(&self, _folder: &Path) -> Option<PlanUsage> {
        None
    }

    fn limits(&self) -> Support<()> {
        Support::Yes(&())
    }

    fn breakdown(&self) -> Support<dyn Breakdown> {
        Support::Yes(&Antigravity)
    }

    fn reset(&self) -> Support<dyn Resets> {
        Support::Yes(&Antigravity)
    }
}

impl Breakdown for Antigravity {
    /// Without figures when there are no limits to show with it. The ordinary
    /// reading then says why.
    fn read<'a>(&'a self, account: &'a Account) -> BoxFuture<'a, Result<PlanUsage, String>> {
        Box::pin(async {
            let none = || PlanUsage::none(None, Utc::now().to_rfc3339());
            let server = server(account).await;
            if server.as_ref().is_err_and(|refusal| refusal.sign_in) {
                return Ok(none());
            }
            let folder = signin::folder_of(account);
            let driving = tokio::task::spawn_blocking(move || driving::of(&folder, Utc::now()));
            let (limits, (resets, credits), driving) = tokio::join!(limits(account), beyond_the_limits(account, server), driving);
            Ok(match limits {
                Ok(limits) if limits.available => PlanUsage { resets, credits, driving: driving.map_err(|error| error.to_string())?, ..limits },
                _ => none(),
            })
        })
    }
}

impl Resets for Antigravity {
    fn use_one<'a>(&'a self, account: &'a Account, _: &'a Path, id: &'a str, attempt: &'a str) -> BoxFuture<'a, Result<ResetOutcome, String>> {
        Box::pin(async move {
            let server = match server(account).await {
                Ok(server) => server,
                Err(refusal) => {
                    tracing::warn!(%refusal, "Antigravity CLI's local server did not start, so no reset was used");
                    return Ok(Reset::Unavailable.into());
                }
            };
            let answer = server.ask("ClaimBankedQuotaReset", &json!({"resetId": id, "requestId": attempt})).await;
            server.close().await;
            Ok(claimed(answer.map(drop)).into())
        })
    }
}

/// A server for the questions about the account, without its MCP servers.
async fn server(account: &Account) -> Result<Server, Refusal> {
    Server::open(account, Config::Servers(json!({"mcpServers": {}}))).await
}

/// The saved resets and the credits, as far as the server tells them. The
/// limits are shown without them.
async fn beyond_the_limits(account: &Account, server: Result<Server, Refusal>) -> (Option<PlanResets>, Option<PlanCredits>) {
    let server = match server {
        Ok(server) => server,
        Err(refusal) => {
            tracing::warn!(%refusal, "could not read Antigravity CLI's resets and credits");
            return (None, None);
        }
    };
    let nothing = json!({});
    let (quota, status) = tokio::join!(server.ask("RetrieveUserQuotaSummary", &nothing), server.ask("GetUserStatus", &nothing));
    server.close().await;
    let told = |answer: Result<Value, Unanswered>| answer.inspect_err(|error| tracing::warn!(%error, "could not read Antigravity CLI's resets or credits")).ok();
    (told(quota).map(|quota| resets(&quota["response"])), told(status).and_then(|status| credits(account, &status["userStatus"]["userTier"])))
}

/// A reset is used at most once for each attempt, also when it is tried again.
fn claimed(answer: Result<(), Unanswered>) -> Reset {
    match answer {
        Ok(()) => Reset::Reset,
        Err(Unanswered::Refused { status, why }) if status < 500 => {
            tracing::warn!(why, "Antigravity CLI did not use the reset");
            Reset::Unavailable
        }
        Err(error) => {
            tracing::warn!(%error, "it is not known whether Antigravity CLI used the reset");
            Reset::Unconfirmed
        }
    }
}

/// The saved resets that reset a limit of the Gemini models.
fn resets(quota: &Value) -> PlanResets {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let of_gemini = list(&quota["groups"]).into_iter().filter(|group| group["displayName"] == GROUP).flat_map(|group| list(&group["buckets"]));
    let windows: Vec<(String, String)> = of_gemini.filter_map(|bucket| Some((text(&bucket["bucketId"])?, key(&text(&bucket["window"])?).to_string()))).collect();
    let mut items = Vec::new();
    let mut reasons = Vec::new();
    for reset in list(&quota["bankedResets"]) {
        let limits: Vec<String> = list(&reset["bucketIds"]).iter().filter_map(text).collect();
        let mut clears: Vec<String> = windows.iter().filter(|(id, _)| limits.contains(id)).map(|(_, key)| key.clone()).collect();
        clears.dedup();
        let left = count(&reset["remainingCount"]).unwrap_or(1.0) as i64;
        let Some(id) = text(&reset["resetId"]).filter(|_| left > 0 && (limits.is_empty() || !clears.is_empty())) else { continue };
        let usable = reset["claimable"] == true;
        reasons.push((!usable).then(|| not_yet(reset["ineligibleReason"].as_str().unwrap_or_default())));
        let title = text(&reset["displayLabel"]).unwrap_or_else(|| "Usage limit reset".into());
        items.push(PlanReset { id, title, detail: None, granted_at: None, expires_at: text(&reset["expireTime"]), usable, left: Some(left), clears });
    }
    // Said once when none can be used, and else beside the one it is about.
    let blocked = if items.iter().any(|item| item.usable) { None } else { reasons.first().copied().flatten().map(str::to_string) };
    if blocked.is_none() {
        for (item, reason) in items.iter_mut().zip(reasons) {
            item.detail = reason.map(str::to_string);
        }
    }
    PlanResets { available: items.iter().filter_map(|item| item.left).sum(), items, blocked }
}

/// Why a reset cannot be used now.
fn not_yet(reason: &str) -> &'static str {
    match reason.trim_start_matches("QUOTA_SUMMARY_BANKED_RESET_INELIGIBLE_REASON_") {
        "USAGE_BELOW_THRESHOLD" => "Your usage is too low to use a reset yet.",
        "PLAN_MANAGER_ONLY" => "Only the plan manager of your Google One family can use resets.",
        _ => "Resets are not available on this account right now.",
    }
}

/// The AI credits left, which are used beyond the limits where the account's
/// setting for it is on.
fn credits(account: &Account, tier: &Value) -> Option<PlanCredits> {
    let mut left = tier["availableCredits"].as_array()?.iter().filter(|credit| credit["creditType"] == "GOOGLE_ONE_AI").filter_map(|credit| count(&credit["creditAmount"])).peekable();
    left.peek()?;
    let settings = saved_settings(&signin::folder_of(account)).unwrap_or_default();
    Some(PlanCredits { enabled: settings.get("useG1Credits") == Some(&Value::Bool(true)), remaining: Some(left.sum()), ..PlanCredits::default() })
}

/// A count, which is a number or has it as text.
fn count(value: &Value) -> Option<f64> {
    number(value).or_else(|| text(value)?.parse().ok()).filter(|count: &f64| count.is_finite())
}

/// What a limit is called here, by the length of its window.
fn key(window: &str) -> &str {
    match window {
        "5h" => "session",
        "weekly" => "week",
        other => other,
    }
}

/// The limits of an account's plan. Not available for an account without one,
/// or one that is signed out.
async fn limits(account: &Account) -> Result<PlanUsage, Miss> {
    let at = Utc::now().to_rfc3339();
    let ready = match run(&["usage", "--json"])?.on(account).await {
        Err(refusal) if refusal.sign_in => return Ok(PlanUsage::none(None, at)),
        ready => ready?,
    };
    let ended = plain::output(&ready, &crate::workbench::profiles::account_folder(), WITHIN).await?;
    if ended.status.success() {
        let answer = serde_json::from_slice(&ended.stdout).map_err(|_| "Couldn't load Gemini's usage.".to_string())?;
        return Ok(usage(&answer, at));
    }
    let said = String::from_utf8_lossy(&ended.stderr);
    let signed_out = || told_by::read(&said).is_some_and(|failure| failure.kind == Kind::SignIn);
    if said.contains(NO_PLAN) || signed_out() { Ok(PlanUsage::none(None, at)) } else { Err(Miss::Failed(plain::failure(&ready, &ended))) }
}

/// How long the end of a turn waits for the time a limit resets.
const SOON: Duration = Duration::from_secs(10);

/// The failure with the limit that was reached and the exact time it resets.
/// The agent says neither, or only about how long to wait. Usage has no figures
/// for the models of other companies.
pub async fn with_the_reset(account: &Account, told: Option<Failure>) -> Option<Failure> {
    let mut failure = told?;
    if failure.kind != Kind::Limit || failure.text.to_lowercase().contains("third-party") {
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
    let key = key(&length);
    let (label, chip, span) = match key {
        "session" => ("This session".to_string(), Some("5h"), Some(5 * HOUR)),
        "week" => ("This week".to_string(), Some("wk"), Some(7 * 24 * HOUR)),
        other => (format!("Every {other}"), None, None),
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

    #[test]
    fn an_answer_without_limits_is_an_account_without_a_plan() {
        assert!(!usage(&json!({"command": {"data": {}}}), "now".into()).available);
        assert!(!read(json!([])).available);
    }
}

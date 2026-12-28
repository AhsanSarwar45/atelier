//! A Claude account's plan: read from the account API with the login Claude
//! Code keeps, with Claude itself started only where the API is not enough.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use serde_json::{json, Value};

use super::transport::{ClaudeSessionOptions, ClaudeTransport, ClaudeTransportConfig};
use super::Claude;
use crate::launch::Purpose;
use crate::provider_cli::support::Support;
use crate::provider_cli::usage::{
    number, text, Breakdown, Driving, Miss, NamedShare, PlanCredits, PlanReset, PlanResets, PlanUsage, PlanWindow, Reset, ResetOutcome, Resets,
    Severity, Usage, UsageTrait,
};
use crate::provider_cli::{self, Account};

/// The key, chip and length of the two windows every plan has.
const SESSION: (&str, &str, u64) = ("session", "5h", 5 * 60 * 60);
const WEEK: (&str, &str, u64) = ("week", "wk", 7 * 24 * 60 * 60);

impl Usage for Claude {
    /// The API allows few questions, and a plan's percentage moves slowly.
    fn max_age(&self) -> Duration {
        Duration::from_secs(300)
    }

    /// From the account API, with Claude started for one reading when the
    /// login has run out: only Claude may renew it.
    fn read<'a>(&'a self, account: &'a Account, folder: &'a Path) -> BoxFuture<'a, Result<PlanUsage, Miss>> {
        Box::pin(async move {
            match read_directly(folder).await {
                Err(Unread::Expired) => {
                    let mut usage = with_figures(ask_claude(session(account).await?, false).await?)?;
                    // The login is fresh again, so the resets can be read.
                    usage.resets = read_resets(folder).await.ok().flatten();
                    Ok(usage)
                }
                Err(Unread::Miss(miss)) => Err(miss),
                Ok(usage) => Ok(usage),
            }
        })
    }

    fn saved(&self, folder: &Path) -> Option<PlanUsage> {
        let plan = std::fs::read_to_string(folder.join(".credentials.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|credentials| text(&credentials["claudeAiOauth"]["subscriptionType"]));
        snapshot(&config(folder)?, plan, Utc::now().timestamp_millis())
    }

    fn breakdown(&self) -> Support<dyn Breakdown> {
        Support::Yes(&Claude)
    }

    fn reset(&self) -> Support<dyn Resets> {
        Support::Yes(&Claude)
    }
}

impl Breakdown for Claude {
    /// Claude builds it by reading every transcript the account touched in the
    /// last seven days: 1.6 GB for one account, measured. It reads the plan as
    /// well, so the API is not asked.
    fn read<'a>(&'a self, account: &'a Account) -> BoxFuture<'a, Result<PlanUsage, String>> {
        Box::pin(async move { ask_claude(session(account).await?, true).await })
    }
}

impl Resets for Claude {
    fn use_one<'a>(
        &'a self,
        _account: &'a Account,
        folder: &'a Path,
        id: &'a str,
        attempt: &'a str,
    ) -> BoxFuture<'a, Result<ResetOutcome, String>> {
        Box::pin(async move { Ok(use_reset(folder, id, attempt).await.into()) })
    }
}

/// Claude's own word for it, unless the percent is worse.
fn severity(percent: Option<f64>, said: Option<&str>) -> Severity {
    let said = match said {
        Some("critical" | "exceeded" | "rejected") => Severity::Critical,
        Some("warning") => Severity::Warning,
        _ => Severity::Normal,
    };
    said.max(Severity::of(percent, 80.0, 95.0))
}

fn named(raw: &Value, key: &str) -> Vec<NamedShare> {
    raw[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            Some(NamedShare {
                name: text(&row["name"])?,
                pct: number(&row["pct"]).unwrap_or_default(),
            })
        })
        .collect()
}

fn driving(span: &'static str, raw: Option<&Value>) -> Option<Driving> {
    let raw = raw.filter(|raw| raw.is_object())?;
    let traits = raw["behaviors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let key = text(&row["key"])?;
            let known = match key.as_str() {
                "cache_miss" => Some(("Requests without cached context", "Requests that could not reuse cached conversation context.")),
                "long_context" => Some(("Long context requests", "Requests from conversations with a large amount of prior context.")),
                "subagent_heavy" => Some(("Requests using subagents", "Requests from sessions that delegated work to subagents.")),
                "high_parallel" => Some(("Parallel agent tasks", "Requests from sessions that ran several agent tasks at the same time.")),
                "cron" => Some(("Scheduled task requests", "Requests started by scheduled tasks.")),
                _ => None,
            };
            Some(UsageTrait {
                label: known.map_or_else(|| key.clone(), |(label, _)| label.into()),
                detail: known.map(|(_, detail)| detail),
                key,
                pct: number(&row["pct"]).unwrap_or_default(),
            })
        })
        .collect();
    Some(Driving {
        span,
        requests: raw["request_count"].as_i64().unwrap_or_default(),
        sessions: raw["session_count"].as_i64().unwrap_or_default(),
        traits,
        agents: named(raw, "agents"),
        skills: named(raw, "skills"),
        plugins: named(raw, "plugins"),
        servers: named(raw, "mcp_servers"),
    })
}

/// One window. `limit` is its row of the answer's list of limits, and `named`
/// the field older answers have instead.
fn window(key: &str, label: &str, limit: Option<&Value>, named: Option<&Value>) -> Option<PlanWindow> {
    let percent = limit
        .and_then(|v| number(&v["percent"]))
        .or_else(|| named.and_then(|v| number(&v["utilization"])));
    let resets_at = limit
        .and_then(|v| text(&v["resets_at"]))
        .or_else(|| named.and_then(|v| text(&v["resets_at"])));
    let main = [SESSION, WEEK].into_iter().find(|(main, ..)| *main == key);
    (percent.is_some() || resets_at.is_some()).then(|| PlanWindow {
        key: key.into(),
        label: label.into(),
        chip: main.map(|(_, chip, _)| chip),
        percent,
        resets_at,
        severity: severity(percent, limit.and_then(|v| v["severity"].as_str())),
        // A model's own limit is a weekly one.
        span_seconds: Some(main.map_or(WEEK.2, |(.., span)| span)),
    })
}

/// What Claude answers when it is asked for the plan.
fn usage(raw: &Value, at: String) -> PlanUsage {
    let plan = text(&raw["subscription_type"]);
    if raw["rate_limits_available"] != true || !raw["rate_limits"].is_object() {
        return PlanUsage::none(plan, at);
    }
    let rate = &raw["rate_limits"];
    let limits = rate["limits"].as_array().map(Vec::as_slice).unwrap_or_default();
    let of = |kind: &str| limits.iter().find(|limit| limit["kind"] == kind);
    let mut windows = vec![
        window(SESSION.0, "This session", of("session"), rate.get("five_hour")),
        window(WEEK.0, "This week", of("weekly_all"), rate.get("seven_day")),
    ];
    let model = |index: usize, name: &Value, limit, named| {
        let name = text(name).unwrap_or_else(|| "this model".into());
        window(&format!("model:{name}:{index}"), &format!("This week · {name}"), limit, named)
    };
    let scoped: Vec<_> = limits.iter().filter(|limit| limit["kind"] == "weekly_scoped").collect();
    if scoped.is_empty() {
        let named = rate["model_scoped"].as_array().into_iter().flatten().enumerate();
        windows.extend(named.map(|(index, row)| model(index, &row["display_name"], None, Some(row))));
    } else {
        let limits = scoped.into_iter().enumerate();
        windows.extend(limits.map(|(index, limit)| model(index, &limit["scope"]["model"]["display_name"], Some(limit), None)));
    }
    let credits = rate
        .get("extra_usage")
        .filter(|v| v.is_object())
        .map(|extra| {
            // Amounts come in minor units (cents); `decimal_places` says how
            // many, and is 2 when it is missing.
            let scale = 10f64.powi(extra["decimal_places"].as_i64().unwrap_or(2).clamp(0, 6) as i32);
            PlanCredits {
                enabled: extra["is_enabled"] == true,
                percent: number(&extra["utilization"]),
                used: number(&extra["used_credits"]).map(|n| n / scale),
                limit: number(&extra["monthly_limit"]).map(|n| n / scale),
                currency: text(&extra["currency"]),
                left: None,
            }
        });
    PlanUsage {
        available: true,
        plan,
        windows: windows.into_iter().flatten().collect(),
        credits,
        driving: ["day", "week"].into_iter().filter_map(|span| driving(span, raw["behaviors"].get(span))).collect(),
        resets: None,
        at,
    }
}

/// The windows a grant names, as [`PlanWindow::key`] values.
fn clears(raw: &Value) -> Vec<String> {
    let mut keys = Vec::new();
    for name in raw.as_array().into_iter().flatten().filter_map(Value::as_str) {
        let key = match name {
            "five_hour" => SESSION.0,
            "seven_day" | "seven_day_overage_included" => WEEK.0,
            _ => continue,
        };
        if !keys.iter().any(|k| k == key) {
            keys.push(key.to_string());
        }
    }
    keys
}

/// The resets an account holds: the `cedar_ember` block of the account usage read.
///
/// Claude Code offers only `next_grant_id`, and only while it is usable, not
/// paused and not past `ends_at`. The same rule decides `usable` here, so the
/// user is never offered a reset Claude would refuse.
fn resets(raw: &Value, now: DateTime<Utc>) -> Option<PlanResets> {
    if !raw.is_object() {
        return None;
    }
    let parse = |value: &Value| {
        text(value)
            .and_then(|at| DateTime::parse_from_rfc3339(&at).ok())
            .map(|at| at.with_timezone(&Utc))
    };
    let iso = |at: DateTime<Utc>| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let next = text(&raw["next_grant_id"]);
    let cooling = parse(&raw["cooldown_until"]).filter(|until| *until > now);
    let blocked = if raw["eligible"] == false {
        Some(match raw["ineligible_reason"].as_str() {
            Some("tier" | "seat") => "Resets are not offered on this plan.".to_string(),
            Some("cli_version") => "Update Claude Code to use resets.".to_string(),
            Some("no_grant") => "This account has no resets.".to_string(),
            _ => "Resets are not available on this account right now.".to_string(),
        })
    } else {
        cooling.map(|until| format!("A reset was used recently. The next one can be used after {}.", iso(until)))
    };
    let items: Vec<PlanReset> = raw["grants"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|grant| {
            let id = text(&grant["id"])?;
            let ends = parse(&grant["ends_at"]);
            if ends.is_some_and(|ends| ends <= now) {
                return None;
            }
            let left = grant["resets_left"].as_i64();
            if left.is_some_and(|left| left <= 0) {
                return None;
            }
            let waits_for: Vec<String> = clears(&grant["blocking"]);
            let detail = (!waits_for.is_empty()).then(|| {
                format!(
                    "Can be used after your {} limit resets.",
                    waits_for.iter().map(|k| if k == SESSION.0 { "session" } else { "weekly" }).collect::<Vec<_>>().join(" and ")
                )
            });
            Some(PlanReset {
                usable: blocked.is_none()
                    && grant["usable_now"] == true
                    && grant["paused"] != true
                    && next.as_deref() == Some(id.as_str()),
                title: text(&grant["label"]).unwrap_or_else(|| "Usage limit reset".into()),
                detail,
                granted_at: parse(&grant["starts_at"]).map(iso),
                expires_at: ends.map(iso),
                left,
                clears: clears(&grant["clears"]),
                id,
            })
        })
        .collect();
    Some(PlanResets {
        available: items.iter().map(|item| item.left.unwrap_or(1)).sum(),
        items,
        blocked,
    })
}

/// The answer to `POST /api/organizations/{org}/reset_rate_limits`.
fn reset_outcome(raw: &Value) -> Reset {
    match raw["result"].as_str() {
        Some("reset") => Reset::Reset,
        Some("already_used") => Reset::AlreadyUsed,
        Some("not_limited") => Reset::NothingToReset,
        Some("cooldown") => Reset::Cooldown,
        Some("ineligible") => Reset::NoReset,
        _ if raw["reason"] == "reset_unconfirmed" => Reset::Unconfirmed,
        _ => Reset::Unavailable,
    }
}

/// What the account API needs: the claude.ai login and its organisation.
///
/// Read from the account's own files, the way Claude Code keeps them. The
/// token is never refreshed here: refreshing rotates it, and the CLI that owns
/// the file would then hold a dead one. A login found out of date is renewed
/// by starting Claude itself for one reading ([`Unread::Expired`]).
struct Login {
    token: String,
    /// Needed only to use a reset, never to read them.
    organization: Option<String>,
    /// The plan Claude Code recorded with the login (`team`, `max`, ...).
    plan: Option<String>,
}

/// Why an account has no login to read with.
enum LoginProblem {
    /// Never signed in to claude.ai, or signed out.
    Missing(&'static str),
    /// Signed in, but the access token has run out.
    Expired,
}

fn config(directory: &Path) -> Option<Value> {
    let read = |path: PathBuf| -> Option<Value> {
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    };
    // `.claude.json` sits inside a relocated config directory, and beside the
    // default `~/.claude` directory otherwise.
    let beside = directory
        .parent()
        .filter(|_| directory.file_name().is_some_and(|name| name == ".claude"))
        .map(|home| home.join(".claude.json"));
    [Some(directory.join(".claude.json")), beside]
        .into_iter()
        .flatten()
        .find_map(read)
}

fn stored_login(directory: &Path) -> Result<Login, LoginProblem> {
    let credentials: Value = std::fs::read_to_string(directory.join(".credentials.json"))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .ok_or(LoginProblem::Missing("Claude login not found for this account"))?;
    let oauth = &credentials["claudeAiOauth"];
    let token = text(&oauth["accessToken"])
        .ok_or(LoginProblem::Missing("This account is not signed in to claude.ai"))?;
    // A minute's margin, so a token does not run out between here and the
    // request.
    if oauth["expiresAt"]
        .as_i64()
        .is_some_and(|ms| ms <= Utc::now().timestamp_millis() + 60_000)
    {
        return Err(LoginProblem::Expired);
    }
    let organization =
        config(directory).and_then(|config| text(&config["oauthAccount"]["organizationUuid"]));
    Ok(Login {
        token,
        organization,
        plan: text(&oauth["subscriptionType"]),
    })
}

fn login(directory: &Path) -> Result<Login, String> {
    stored_login(directory).map_err(|problem| match problem {
        LoginProblem::Missing(said) => said.to_string(),
        LoginProblem::Expired => {
            "The claude.ai login has expired. Open a Claude chat to renew it.".to_string()
        }
    })
}

const API: &str = "https://api.anthropic.com";

/// Where the account API is: `ATELIER_CLAUDE_API_URL` points it at a
/// stand-in, as the end-to-end tests do, otherwise Anthropic's.
fn api() -> String {
    std::env::var("ATELIER_CLAUDE_API_URL").unwrap_or_else(|_| API.to_string())
}

fn request(login: &Login, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    builder
        .bearer_auth(&login.token)
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("Content-Type", "application/json")
        .header("User-Agent", user_agent())
}

/// Claude Code's own User-Agent, with the installed version.
///
/// The account API offers resets only to a request that names itself as the
/// CLI (`claude-cli/<version> (external, cli)`); any other agent reads as
/// ineligible (measured 2026-09-24 against 2.1.280).
fn user_agent() -> &'static str {
    static AGENT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| {
        let version = provider_cli::installed_at(&Claude)
            .and_then(|program| provider_cli::releases::version_question(&Claude, &program).ok())
            .and_then(|asked| asked.blocking(Purpose::Probe).output().ok())
            .and_then(|out| {
                String::from_utf8(out.stdout)
                    .ok()?
                    .split_whitespace()
                    .next()
                    .filter(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()))
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "2.1.280".into());
        format!("claude-cli/{version} (external, cli)")
    })
}

/// Read only the resets the account holds.
async fn read_resets(directory: &Path) -> Result<Option<PlanResets>, String> {
    let login = login(directory)?;
    let raw: Value = request(
        &login,
        reqwest::Client::new().get(format!("{}/api/oauth/usage?cedar_ember=1&skip_spend=1", api())),
    )
    .timeout(Duration::from_secs(10))
    .send()
    .await
    .and_then(reqwest::Response::error_for_status)
    .map_err(|error| error.to_string())?
    .json()
    .await
    .map_err(|error| error.to_string())?;
    Ok(resets(&raw["cedar_ember"], Utc::now()))
}

/// Why the account API gave no reading.
#[derive(Debug, PartialEq)]
enum Unread {
    /// The login has run out. A renewal rotates the refresh token every chat
    /// on the account shares, so Claude is started to do it.
    Expired,
    Miss(Miss),
}

fn failed(why: impl ToString) -> Unread {
    Unread::Miss(Miss::Failed(why.to_string()))
}

fn asked_to_wait(after: Option<Duration>) -> Unread {
    Unread::Miss(Miss::Wait { after, why: "Claude's usage API asked to wait before the next reading".into() })
}

/// How old Claude Code's own saved reading may be and still be shown. Claude
/// Code keeps the same limit for itself.
const SNAPSHOT_MAX_AGE_MS: i64 = 60 * 60 * 1000;

/// The plan as the account API gives it, which is what Claude hands back as
/// `rate_limits`.
fn api_usage(body: &Value, plan: Option<String>, at: String) -> PlanUsage {
    usage(&json!({"subscription_type": plan, "rate_limits_available": true, "rate_limits": body}), at)
}

/// Read the plan and the resets straight from the account API,
/// with the login the account already has on disk. No Claude process is
/// started: keeping one per account cost about 240 MB each.
async fn read_directly(directory: &Path) -> Result<PlanUsage, Unread> {
    let at = Utc::now().to_rfc3339();
    let login = match stored_login(directory) {
        Ok(login) => login,
        // Nothing to read with, so nothing to show. The chip draws nothing.
        Err(LoginProblem::Missing(_)) => return Ok(PlanUsage::none(None, at)),
        Err(LoginProblem::Expired) => return Err(Unread::Expired),
    };
    let response = request(
        &login,
        reqwest::Client::new().get(format!("{}/api/oauth/usage?cedar_ember=1", api())),
    )
    .timeout(Duration::from_secs(10))
    .send()
    .await
    .map_err(failed)?;
    match response.status().as_u16() {
        401 => return Err(Unread::Expired),
        429 => {
            let after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok()?.parse().ok())
                .map(Duration::from_secs);
            return Err(asked_to_wait(after));
        }
        status if !(200..300).contains(&status) => {
            return Err(failed(format!("the usage API answered {status}")))
        }
        _ => {}
    }
    let body: Value = response
        .json()
        .await
        .map_err(failed)?;
    body_usage(&body, login.plan, at, Utc::now())
}

/// A body the account API answered with, as a reading. A refusal can also
/// come back inside a 200, as Claude Code itself allows for.
fn body_usage(body: &Value, plan: Option<String>, at: String, now: DateTime<Utc>) -> Result<PlanUsage, Unread> {
    if body["error"]["type"] == "rate_limit_error" {
        return Err(asked_to_wait(None));
    }
    if !body.is_object() || body.get("error").is_some() {
        return Err(failed("the usage API answered without figures"));
    }
    let mut usage = api_usage(body, plan, at);
    usage.resets = resets(&body["cedar_ember"], now);
    Ok(usage)
}

/// Claude Code's own last reading of the account's plan, which it saves in
/// `.claude.json` whenever it reads the plan. It carries no resets.
fn snapshot(config: &Value, plan: Option<String>, now_ms: i64) -> Option<PlanUsage> {
    let saved = &config["cachedUsageUtilization"];
    // A reading saved for another login on this directory is not this one's.
    let account = text(&config["oauthAccount"]["accountUuid"]);
    if text(&saved["accountUuid"]).is_some_and(|saved| Some(saved) != account) {
        return None;
    }
    let taken = saved["fetchedAtMs"].as_i64()?;
    let age = now_ms - taken;
    if !(0..=SNAPSHOT_MAX_AGE_MS).contains(&age) || !saved["utilization"].is_object() {
        return None;
    }
    let at = DateTime::from_timestamp_millis(taken)?.to_rfc3339();
    Some(api_usage(&saved["utilization"], plan, at))
}

async fn use_reset(directory: &Path, id: &str, attempt: &str) -> Reset {
    let login = login(directory).ok().filter(|_| !id.is_empty());
    let Some((login, organization)) =
        login.and_then(|login| login.organization.clone().map(|org| (login, org)))
    else {
        return Reset::Unavailable;
    };
    let sent = request(
        &login,
        reqwest::Client::new().post(format!(
            "{}/api/organizations/{organization}/reset_rate_limits",
            api()
        )),
    )
    .json(&json!({"program": "cedar_ember", "grant_id": id, "request_id": attempt}))
    .timeout(Duration::from_secs(25))
    .send()
    .await;
    match sent {
        // A request that left but never answered may have gone through.
        Err(error) if error.is_timeout() => Reset::Unconfirmed,
        Err(_) => Reset::Unavailable,
        Ok(response) => match response.json::<Value>().await {
            Ok(raw) => reset_outcome(&raw),
            Err(_) => Reset::Unconfirmed,
        },
    }
}

/// Claude started for one reading, on this account.
async fn session(account: &Account) -> Result<ClaudeTransportConfig, String> {
    let options = ClaudeSessionOptions {
        cwd: std::env::current_dir().map_err(|error| error.to_string())?,
        resume: None,
        model: None,
        permission_mode: Some("default".into()),
        effort: None,
        instructions: String::new(),
        // Reading the plan needs no tools; starting every configured MCP
        // server for it would be slow.
        without_mcp_servers: true,
    };
    ClaudeTransportConfig::session(&options, account).await
}

/// Start Claude, ask it for the plan, and close it: keeping one open per
/// account cost about 240 MB each.
async fn ask_claude(config: ClaudeTransportConfig, breakdown: bool) -> Result<PlanUsage, String> {
    let at = Utc::now().to_rfc3339();
    let claude = ClaudeTransport::start(config).await.map_err(|error| error.to_string())?;
    if let Some(mut inbound) = claude.take_inbound() {
        tokio::spawn(async move { while inbound.recv().await.is_some() {} });
    }
    let patience = Duration::from_secs(if breakdown { 60 } else { 15 });
    let answer = claude.call(question(breakdown), patience).await;
    claude.close().await;
    Ok(usage(&answer.map_err(|error| error.to_string())?, at))
}

/// Claude answers without figures on an account at its usage limit. That is no
/// reading of an account that has a login.
fn with_figures(usage: PlanUsage) -> Result<PlanUsage, Miss> {
    if usage.available { Ok(usage) } else { Err(Miss::Failed("Claude answered without usage figures".into())) }
}

/// Without `breakdown` Claude is told to skip the section it reads every
/// transcript for.
fn question(breakdown: bool) -> Value {
    if breakdown {
        json!({"subtype":"get_usage"})
    } else {
        json!({"subtype":"get_usage","skip_behaviors":true})
    }
}

#[cfg(test)]
mod tests {
    use super::super::transport::tests::{fake_config, fake_config_with};
    use super::*;

    const AT: &str = "2026-08-20T06:28:44.000Z";

    /// A real answer, `get_usage` on 2026-08-20.
    fn captured() -> Value {
        serde_json::from_str(include_str!("../../../tests/fixtures/usage/claude.json")).unwrap()
    }

    /// The answer with only these limits.
    fn limited(rate_limits: Value) -> PlanUsage {
        usage(&json!({"subscription_type": "max", "rate_limits_available": true, "rate_limits": rate_limits}), AT.into())
    }

    fn seen(window: &PlanWindow) -> (&str, &str, Option<&str>, Option<f64>, Option<u64>) {
        (&window.key, &window.label, window.chip, window.percent, window.span_seconds)
    }

    fn date(at: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(at).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn a_real_answer_gives_its_windows_in_order() {
        let read = usage(&captured(), AT.into());
        assert!(read.available);
        assert_eq!((read.plan.as_deref(), read.at.as_str()), (Some("max"), AT));
        assert_eq!(
            read.windows.iter().map(seen).collect::<Vec<_>>(),
            [
                ("session", "This session", Some("5h"), Some(74.0), Some(18_000)),
                ("week", "This week", Some("wk"), Some(60.0), Some(604_800)),
                // One model's limit, and none of the code-named ones.
                ("model:Fable:0", "This week · Fable", None, Some(13.0), Some(604_800)),
            ]
        );
        assert!(read.windows.iter().all(|window| window.severity == Severity::Normal));
        assert_eq!(read.windows[0].resets_at.as_deref(), Some("2026-08-20T09:49:59.833280+00:00"));
        assert_eq!(read.windows[1].resets_at.as_deref(), Some("2026-08-23T07:59:59.833299+00:00"));
        assert_eq!(read.credits, Some(PlanCredits { enabled: false, percent: None, used: None, limit: None, currency: None, left: None }));
    }

    #[test]
    fn a_real_answer_says_what_the_usage_was_spent_on() {
        let read = usage(&captured(), AT.into());
        assert_eq!(read.driving.iter().map(|driving| driving.span).collect::<Vec<_>>(), ["day", "week"]);
        let week = &read.driving[1];
        assert_eq!((week.requests, week.sessions), (37_672, 606));
        let first = &week.traits[0];
        assert_eq!((first.key.as_str(), first.label.as_str(), first.pct), ("subagent_heavy", "Requests using subagents", 68.0));
        assert_eq!(first.detail, Some("Requests from sessions that delegated work to subagents."));
        let names = |shares: &[NamedShare]| shares.iter().map(|share| share.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&week.agents), ["general-purpose", "builder", "lead"]);
        assert_eq!(week.skills, [NamedShare { name: "report".into(), pct: 5.0 }]);
        assert_eq!(week.plugins, []);
        assert_eq!(week.servers, [NamedShare { name: "chrome-devtools".into(), pct: 2.0 }]);
    }

    #[test]
    fn extra_usage_is_in_minor_units() {
        let mut raw = captured();
        raw["rate_limits"]["extra_usage"] = json!({
            "is_enabled": true, "monthly_limit": 10_000, "used_credits": 2_433, "utilization": 24.33, "currency": "USD", "decimal_places": 2
        });
        let credits = usage(&raw, AT.into()).credits.unwrap();
        assert_eq!(
            credits,
            PlanCredits { enabled: true, percent: Some(24.33), used: Some(24.33), limit: Some(100.0), currency: Some("USD".into()), left: None }
        );
    }

    #[test]
    fn an_account_without_limits_is_not_available_and_keeps_its_plans_name() {
        let without = |plan: Value| usage(&json!({"subscription_type": plan, "rate_limits_available": false, "rate_limits": null}), AT.into());
        assert_eq!(without(Value::Null), PlanUsage::none(None, AT.into()));
        assert_eq!(without(json!("pro")), PlanUsage::none(Some("pro".into()), AT.into()));
        assert_eq!(usage(&Value::Null, AT.into()), PlanUsage::none(None, AT.into()));
    }

    #[test]
    fn an_answer_without_a_list_of_limits_is_read_from_its_named_windows() {
        let read = limited(json!({
            "five_hour": {"utilization": 91, "resets_at": "2026-08-20T09:49:59Z"},
            "seven_day": {"utilization": null, "resets_at": null},
            "model_scoped": [{"display_name": "Opus", "utilization": 12, "resets_at": null}]
        }));
        // The week has neither a figure nor a reset, so there is no week.
        assert_eq!(read.windows.iter().map(|window| window.label.as_str()).collect::<Vec<_>>(), ["This session", "This week · Opus"]);
        assert_eq!(read.windows[0].severity, Severity::Warning);
        assert_eq!(read.windows[1].percent, Some(12.0));
    }

    #[test]
    fn a_window_is_as_severe_as_claude_or_its_percent_says() {
        let of = |percent: Option<f64>, said: Option<&str>| {
            let limit = json!({"kind": "session", "percent": percent, "severity": said, "resets_at": "2026-08-20T09:49:59Z"});
            limited(json!({"limits": [limit]})).windows[0].severity
        };
        assert_eq!(of(Some(10.0), Some("critical")), Severity::Critical);
        assert_eq!(of(Some(10.0), Some("exceeded")), Severity::Critical);
        assert_eq!(of(Some(10.0), Some("warning")), Severity::Warning);
        assert_eq!(of(Some(99.0), Some("normal")), Severity::Critical);
        assert_eq!(of(Some(96.0), None), Severity::Critical);
        assert_eq!(of(Some(85.0), Some("normal")), Severity::Warning);
        assert_eq!(of(Some(81.0), None), Severity::Warning);
        assert_eq!(of(None, None), Severity::Normal);
    }

    #[test]
    fn only_the_next_grant_is_offered_and_none_while_cooling_down() {
        let now = date("2026-09-24T12:00:00Z");
        let held = resets(
            &json!({"eligible":true,"next_grant_id":"launch","cooldown_until":null,"grants":[
                {"id":"launch","label":"Launch reset","resets_left":1,"starts_at":"2026-09-22T16:00:00+00:00","ends_at":"2026-10-22T16:00:00+00:00","clears":["five_hour","seven_day","seven_day_overage_included"],"paused":false,"usable_now":true,"blocking":[]},
                {"id":"later","label":"Queued","resets_left":1,"ends_at":"2026-11-01T00:00:00Z","clears":["seven_day"],"usable_now":true,"blocking":["five_hour"]},
                {"id":"gone","label":"Expired","resets_left":1,"ends_at":"2026-09-01T00:00:00Z","usable_now":true},
                {"id":"spent","label":"Spent","resets_left":0,"usable_now":true}
            ]}),
            now,
        )
        .unwrap();
        assert_eq!((held.available, &held.blocked, held.items.len()), (2, &None, 2));
        let first = &held.items[0];
        assert!(first.usable);
        assert_eq!(first.expires_at.as_deref(), Some("2026-10-22T16:00:00.000Z"));
        assert_eq!(first.clears, ["session", "week"]);
        assert!(!held.items[1].usable);
        assert!(held.items[1].detail.as_deref().unwrap().contains("session"));

        let cooling = resets(
            &json!({"eligible":true,"next_grant_id":"a","cooldown_until":"2026-09-25T00:00:00Z","grants":[{"id":"a","label":"A","resets_left":1,"usable_now":true}]}),
            now,
        )
        .unwrap();
        assert!(cooling.blocked.is_some());
        assert!(!cooling.items[0].usable);
    }

    #[test]
    fn a_used_reset_is_told_in_the_shared_words() {
        assert_eq!(reset_outcome(&json!({"result":"reset"})), Reset::Reset);
        assert_eq!(reset_outcome(&json!({"result":"not_limited"})), Reset::NothingToReset);
        assert_eq!(reset_outcome(&json!({"result":"unavailable","reason":"reset_unconfirmed"})), Reset::Unconfirmed);
        assert_eq!(reset_outcome(&json!({"result":"unavailable"})), Reset::Unavailable);
        assert_eq!(serde_json::to_value(Reset::NothingToReset).unwrap(), "nothing_to_reset");
    }

    /// The account API's body, as captured from `/api/oauth/usage` on
    /// 2026-09-27, reads the same as Claude's own `get_usage` did.
    #[test]
    fn the_account_api_body_reads_like_claudes_own_answer() {
        let body = json!({
            "five_hour": {"utilization": 38.0, "resets_at": "2026-09-27T10:59:59.786391+00:00"},
            "seven_day": {"utilization": 74.0, "resets_at": "2026-09-29T07:59:59.786422+00:00"},
            "extra_usage": {"is_enabled": true, "monthly_limit": 10000, "used_credits": 2966.0,
                "utilization": 29.66, "currency": "USD"},
            "limits": [
                {"kind": "session", "group": "session", "percent": 38, "resets_at": "2026-09-27T10:59:59.786391+00:00", "severity": "normal", "is_active": true},
                {"kind": "weekly_all", "group": "weekly", "percent": 74, "resets_at": "2026-09-29T07:59:59.786422+00:00", "severity": "normal", "is_active": true},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 0, "resets_at": "2026-09-29T07:59:59.786666+00:00", "severity": "normal", "is_active": true,
                    "scope": {"model": {"id": null, "display_name": "Fable"}, "surface": null}}
            ],
            "cedar_ember": {"eligible": true, "next_grant_id": "g1", "grants": [
                {"id": "g1", "label": "Launch reset", "usable_now": true, "resets_left": 1}
            ]}
        });
        let read = body_usage(&body, Some("team".into()), "now".into(), Utc::now()).unwrap();
        assert!(read.available);
        assert_eq!(read.plan.as_deref(), Some("team"));
        assert_eq!(
            read.windows.iter().map(|window| (window.label.as_str(), window.percent)).collect::<Vec<_>>(),
            [("This session", Some(38.0)), ("This week", Some(74.0)), ("This week · Fable", Some(0.0))]
        );
        let credits = read.credits.unwrap();
        assert_eq!((credits.limit, credits.used), (Some(100.0), Some(29.66)));
        let resets = read.resets.unwrap();
        assert_eq!(resets.available, 1);
        assert!(resets.items[0].usable);

        // A refusal can come back inside a 200.
        let refusal = json!({"error": {"type": "rate_limit_error", "message": "Rate limited."}});
        assert_eq!(body_usage(&refusal, None, "now".into(), Utc::now()), Err(asked_to_wait(None)));
    }

    /// Claude Code's saved reading is shown only for the login it was taken
    /// on, and only under an hour old.
    #[test]
    fn a_saved_reading_is_used_only_for_its_own_login_and_while_recent() {
        let config = |account: &str, taken: i64| {
            json!({
                "oauthAccount": {"accountUuid": "mine"},
                "cachedUsageUtilization": {"fetchedAtMs": taken, "accountUuid": account,
                    "utilization": {"five_hour": {"utilization": 12, "resets_at": null},
                        "seven_day": {"utilization": 50, "resets_at": null}}}
            })
        };
        let now = 1_790_000_000_000;
        let taken = now - 5 * 60_000;
        let saved = snapshot(&config("mine", taken), Some("max".into()), now).unwrap();
        assert_eq!(saved.windows.iter().map(|window| window.percent).collect::<Vec<_>>(), [Some(12.0), Some(50.0)]);
        assert_eq!(saved.at, DateTime::from_timestamp_millis(taken).unwrap().to_rfc3339());
        assert!(snapshot(&config("theirs", now - 60_000), None, now).is_none());
        assert!(snapshot(&config("mine", now - 61 * 60_000), None, now).is_none());

        // From the account's own folder, with the plan its login names.
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(Claude.saved(folder.path()), None);
        let recent = config("mine", Utc::now().timestamp_millis() - 60_000);
        std::fs::write(folder.path().join(".claude.json"), recent.to_string()).unwrap();
        let login = json!({"claudeAiOauth": {"subscriptionType": "team"}});
        std::fs::write(folder.path().join(".credentials.json"), login.to_string()).unwrap();
        let saved = Claude.saved(folder.path()).unwrap();
        assert_eq!((saved.plan.as_deref(), saved.windows[0].percent), (Some("team"), Some(12.0)));
    }

    #[tokio::test]
    async fn an_account_that_is_not_signed_in_has_no_plan_and_starts_no_claude() {
        let folder = tempfile::tempdir().unwrap();
        let read = Usage::read(&Claude, &Account::System, folder.path()).await.unwrap();
        assert_eq!((read.available, read.windows.len()), (false, 0));
        assert_eq!(Claude.max_age(), Duration::from_secs(300));
    }

    /// Claude builds the breakdown by reading every transcript of the last
    /// week, so it is told to skip it unless it was asked for.
    #[tokio::test]
    async fn claude_is_asked_for_the_breakdown_only_when_it_is_wanted() {
        assert_eq!(question(false), json!({"subtype":"get_usage","skip_behaviors":true}));
        let detailed = ask_claude(fake_config(), true).await.unwrap();
        assert_eq!((detailed.available, detailed.driving[0].requests), (true, 7));
        let plain = ask_claude(fake_config(), false).await.unwrap();
        assert_eq!((plain.available, plain.driving.len()), (true, 0));
    }

    /// An account at its usage limit is answered without figures.
    #[tokio::test]
    async fn an_answer_without_figures_is_no_reading() {
        let answered = ask_claude(fake_config_with(&[("ATELIER_FAKE_CLAUDE_NO_FIGURES", "1")]), false).await.unwrap();
        assert!(!answered.available);
        assert!(matches!(with_figures(answered), Err(Miss::Failed(_))));
        assert!(with_figures(ask_claude(fake_config(), false).await.unwrap()).is_ok());
    }
}

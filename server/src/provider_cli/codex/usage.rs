//! A Codex account's plan: read from the ChatGPT API with the login Codex
//! keeps, with an app-server started only to renew that login or use a reset.

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use futures::future::BoxFuture;
use serde_json::{json, Value};

use super::transport::{CodexTransport, CodexTransportConfig, CodexTransportError};
use super::Codex;
use crate::provider_cli::support::Support;
use crate::provider_cli::usage::{
    number, text, Breakdown, Miss, PlanCredits, PlanReset, PlanResets, PlanUsage, PlanWindow, Reset, ResetOutcome, Resets, Severity, Usage,
};
use crate::provider_cli::Account;

impl Usage for Codex {
    fn max_age(&self) -> Duration {
        Duration::from_secs(30)
    }

    /// From the ChatGPT API. When the login has run out, an app-server is
    /// started for this one reading: it renews the login while it reads. It is
    /// closed again, so an API that keeps refusing cannot keep one running.
    fn read<'a>(&'a self, account: &'a Account, folder: &'a Path) -> BoxFuture<'a, Result<PlanUsage, Miss>> {
        Box::pin(async move {
            match read_directly(folder).await {
                Err(Unread::Expired) => {
                    let at = Utc::now().to_rfc3339();
                    let codex = app_server(account).await?;
                    let answer = codex.call("account/rateLimits/read", json!({}), Duration::from_secs(15)).await;
                    codex.close().await;
                    Ok(usage(&answer.map_err(|error| error.to_string())?, at))
                }
                Err(Unread::Failed(why)) => Err(Miss::Failed(why)),
                Ok(usage) => Ok(usage),
            }
        })
    }

    /// Codex saves none.
    fn saved(&self, _folder: &Path) -> Option<PlanUsage> {
        None
    }

    fn limits(&self) -> Support<()> {
        Support::Yes(&())
    }

    fn breakdown(&self) -> Support<dyn Breakdown> {
        Support::No("Codex CLI does not say what the usage was spent on.")
    }

    fn reset(&self) -> Support<dyn Resets> {
        Support::Yes(&Codex)
    }
}

impl Resets for Codex {
    fn use_one<'a>(
        &'a self,
        account: &'a Account,
        _folder: &'a Path,
        id: &'a str,
        attempt: &'a str,
    ) -> BoxFuture<'a, Result<ResetOutcome, String>> {
        Box::pin(async move {
            let codex = app_server(account).await?;
            let used = use_reset(&codex, id, attempt).await;
            codex.close().await;
            Ok(used.into())
        })
    }
}

/// An app-server on this account that only answers what it is asked.
async fn app_server(account: &Account) -> Result<CodexTransport, String> {
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let config = CodexTransportConfig::app_server(&cwd, account).await?;
    let codex = CodexTransport::start(config).await.map_err(|error| error.to_string())?;
    // Nobody reads its notifications. Drained, they take no memory.
    if let Some(mut inbound) = codex.take_inbound() {
        tokio::spawn(async move { while inbound.recv().await.is_some() {} });
    }
    Ok(codex)
}

fn iso(seconds: i64) -> Option<String> {
    DateTime::from_timestamp(seconds, 0).map(|at| at.to_rfc3339_opts(SecondsFormat::Millis, true))
}

/// The windows of one limit.
fn windows(limit: &Value) -> impl Iterator<Item = &Value> {
    [&limit["primary"], &limit["secondary"]].into_iter().filter(|window| window.is_object())
}

/// Whether a window is a weekly one, or the short one of a few hours. None
/// when its length is not said.
fn weekly(window: &Value) -> Option<bool> {
    number(&window["windowDurationMins"]).map(|minutes| minutes > 24.0 * 60.0)
}

fn window(key: String, label: String, chip: Option<&'static str>, raw: &Value) -> PlanWindow {
    let percent = number(&raw["usedPercent"]);
    PlanWindow {
        key,
        label,
        chip,
        percent,
        resets_at: raw["resetsAt"].as_f64().and_then(|seconds| iso(seconds as i64)),
        severity: Severity::of(percent, 75.0, 90.0),
        span_seconds: number(&raw["windowDurationMins"]).map(|minutes| (minutes * 60.0) as u64),
    }
}

/// The app-server's answer to `account/rateLimits/read`. Each limit has an id,
/// and `codex` is the one of the plan itself.
fn usage(raw: &Value, at: String) -> PlanUsage {
    let plan = &raw["rateLimits"];
    if !plan.is_object() {
        return PlanUsage::none(None, at);
    }
    let by_id: Vec<(&String, &Value)> = raw["rateLimitsByLimitId"].as_object().into_iter().flatten().collect();
    let of_any = || std::iter::once(plan).chain(by_id.iter().map(|(_, limit)| *limit)).flat_map(windows);
    let of_the_plan = std::iter::once(plan).chain(by_id.iter().filter(|(id, _)| *id == "codex").map(|(_, limit)| *limit)).flat_map(windows);
    let short = of_any().find(|window| weekly(window) == Some(false));
    let week = of_the_plan.chain(of_any()).find(|window| weekly(window) == Some(true));
    let models = by_id.iter().filter(|(id, _)| *id != "codex").filter_map(|(id, limit)| {
        let week = windows(limit).find(|window| weekly(window) == Some(true))?;
        let name = text(&limit["limitName"]).unwrap_or_else(|| (*id).clone());
        Some(window(format!("model:{id}"), format!("This week · {name}"), None, week))
    });
    PlanUsage {
        available: short.is_some() || week.is_some(),
        plan: text(&plan["planType"]),
        windows: [
            short.map(|raw| window("session".into(), "This session".into(), Some("5h"), raw)),
            week.map(|raw| window("week".into(), "This week".into(), Some("wk"), raw)),
        ]
        .into_iter()
        .flatten()
        .chain(models)
        .collect(),
        credits: plan["credits"].is_object().then(|| PlanCredits {
            enabled: plan["credits"]["hasCredits"] == true || plan["credits"]["unlimited"] == true,
            ..PlanCredits::default()
        }),
        balances: vec![],
        top_up: None,
        driving: vec![],
        resets: resets(&raw["rateLimitResetCredits"]),
        at,
    }
}

/// The reset credits (`account/rateLimits/read`, `rateLimitResetCredits`).
///
/// `credits` is `null` when only the count is known, and may be shorter than
/// `availableCount` when the backend caps the list.
fn resets(raw: &Value) -> Option<PlanResets> {
    if !raw.is_object() {
        return None;
    }
    let mut items: Vec<PlanReset> = raw["credits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|credit| {
            let status = credit["status"].as_str().unwrap_or("unknown");
            if status == "redeemed" {
                return None;
            }
            Some(PlanReset {
                id: text(&credit["id"])?,
                title: text(&credit["title"]).unwrap_or_else(|| "Usage limit reset".into()),
                detail: text(&credit["description"]),
                granted_at: credit["grantedAt"].as_i64().and_then(iso),
                expires_at: credit["expiresAt"].as_i64().and_then(iso),
                usable: status == "available",
                left: None,
                clears: vec![],
            })
        })
        .collect();
    let available = raw["availableCount"]
        .as_i64()
        .unwrap_or(items.len() as i64)
        .max(0);
    // Only the count is known: one row stands for them all, and an empty id
    // lets the backend choose the next credit.
    if raw["credits"].is_null() && available > 0 {
        items.push(PlanReset {
            id: String::new(),
            title: "Usage limit reset".into(),
            detail: None,
            granted_at: None,
            expires_at: None,
            usable: true,
            left: Some(available),
            clears: vec![],
        });
    }
    Some(PlanResets {
        available,
        items,
        blocked: None,
    })
}

/// The answer to `account/rateLimitResetCredit/consume`.
fn reset_outcome(raw: &Value) -> Reset {
    match raw["outcome"].as_str() {
        Some("reset") => Reset::Reset,
        Some("nothingToReset") => Reset::NothingToReset,
        Some("noCredit") => Reset::NoReset,
        Some("alreadyRedeemed") => Reset::AlreadyUsed,
        _ => Reset::Unavailable,
    }
}

async fn use_reset(codex: &CodexTransport, id: &str, attempt: &str) -> Reset {
    let credit = json!({"creditId": (!id.is_empty()).then_some(id), "idempotencyKey": attempt});
    match codex.call("account/rateLimitResetCredit/consume", credit, Duration::from_secs(25)).await {
        Ok(raw) => reset_outcome(&raw),
        // Codex was asked and said no, so nothing was used.
        Err(CodexTransportError::Request(_)) => Reset::Unavailable,
        Err(_) => Reset::Unconfirmed,
    }
}

/// Why the ChatGPT API gave no reading.
#[derive(Debug, PartialEq)]
enum Unread {
    /// The login has run out or was refused. Codex renews it itself.
    Expired,
    Failed(String),
}

const API: &str = "https://chatgpt.com/backend-api";

/// The ChatGPT login Codex keeps in `$CODEX_HOME/auth.json`.
struct Login {
    token: String,
    account: Option<String>,
}

/// Seconds since the epoch at which a JWT runs out, read without checking
/// its signature; only its own server does that.
fn jwt_expiry(token: &str) -> Option<i64> {
    use base64::Engine;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    serde_json::from_slice::<Value>(&bytes).ok()?["exp"].as_i64()
}

fn login(home: &Path) -> Result<Option<Login>, Unread> {
    let Some(auth) = std::fs::read_to_string(home.join("auth.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
    else {
        return Ok(None);
    };
    // An API key has no plan to read.
    let Some(token) = text(&auth["tokens"]["access_token"]) else {
        return Ok(None);
    };
    if jwt_expiry(&token).is_some_and(|exp| exp <= Utc::now().timestamp() + 60) {
        return Err(Unread::Expired);
    }
    Ok(Some(Login {
        token,
        account: text(&auth["tokens"]["account_id"]),
    }))
}

async fn get(login: &Login, path: &str) -> Result<Value, Unread> {
    let mut request = reqwest::Client::new()
        .get(format!("{API}{path}"))
        .bearer_auth(&login.token)
        .header("User-Agent", "codex_cli_rs")
        .timeout(Duration::from_secs(10));
    if let Some(account) = &login.account {
        request = request.header("ChatGPT-Account-Id", account);
    }
    let response = request
        .send()
        .await
        .map_err(|error| Unread::Failed(error.to_string()))?;
    match response.status().as_u16() {
        401 | 403 => Err(Unread::Expired),
        status if !(200..300).contains(&status) => {
            Err(Unread::Failed(format!("the usage API answered {status}")))
        }
        _ => response
            .json()
            .await
            .map_err(|error| Unread::Failed(error.to_string())),
    }
}

/// Read the plan and the reset credits straight from the ChatGPT
/// API, with the login the account already has on disk. No app-server is
/// started for it.
async fn read_directly(home: &Path) -> Result<PlanUsage, Unread> {
    let at = Utc::now().to_rfc3339();
    let Some(login) = login(home)? else {
        return Ok(PlanUsage::none(None, at));
    };
    let plan = get(&login, "/wham/usage").await?;
    // The credits are a second question. Failing it costs the resets, never
    // the figures.
    let credits = get(&login, "/wham/rate-limit-reset-credits").await.ok();
    Ok(usage(&api_as_native(&plan, credits.as_ref()), at))
}

/// The ChatGPT API's answer in the shape Codex's `account/rateLimits/read`
/// gives it, which is what [`usage`] reads. Codex makes the same
/// translation inside its app-server.
fn api_as_native(usage: &Value, credits: Option<&Value>) -> Value {
    let window = |raw: &Value| {
        raw.is_object().then(|| {
            json!({
                "usedPercent": raw["used_percent"],
                "windowDurationMins": raw["limit_window_seconds"].as_f64().map(|s| (s / 60.0).round()),
                "resetsAt": raw["reset_at"],
            })
        })
    };
    let snapshot = |id: &str, name: &Value, limit: &Value| {
        json!({
            "limitId": id,
            "limitName": name,
            "primary": window(&limit["primary_window"]),
            "secondary": window(&limit["secondary_window"]),
            "credits": usage["credits"].is_object().then(|| json!({
                "hasCredits": usage["credits"]["has_credits"],
                "unlimited": usage["credits"]["unlimited"],
                "balance": usage["credits"]["balance"],
            })),
            "planType": usage["plan_type"],
        })
    };
    if !usage["rate_limit"].is_object() {
        return json!({});
    }
    let main = snapshot("codex", &Value::Null, &usage["rate_limit"]);
    let mut by_id = serde_json::Map::new();
    by_id.insert("codex".into(), main.clone());
    for extra in usage["additional_rate_limits"].as_array().into_iter().flatten() {
        if let Some(id) = text(&extra["metered_feature"]) {
            by_id.insert(id.clone(), snapshot(&id, &extra["limit_name"], &extra["rate_limit"]));
        }
    }
    let seconds = |raw: &Value| {
        text(raw)
            .and_then(|at| DateTime::parse_from_rfc3339(&at).ok())
            .map(|at| at.timestamp())
    };
    let resets = match credits {
        Some(credits) => json!({
            "availableCount": credits["available_count"],
            "credits": credits["credits"].as_array().map(|list| list.iter().map(|credit| json!({
                "id": credit["id"],
                "status": credit["status"],
                "title": credit["title"],
                "description": credit["description"],
                "grantedAt": seconds(&credit["granted_at"]),
                "expiresAt": seconds(&credit["expires_at"]),
            })).collect::<Vec<_>>()),
        }),
        // Only the count, from the usage answer itself.
        None => match usage["rate_limit_reset_credits"]["available_count"].as_i64() {
            Some(count) => json!({"availableCount": count, "credits": null}),
            None => Value::Null,
        },
    };
    json!({
        "rateLimits": main,
        "rateLimitsByLimitId": by_id,
        "rateLimitResetCredits": resets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(raw: Value) -> PlanUsage {
        usage(&raw, "now".into())
    }

    fn seen(window: &PlanWindow) -> (&str, &str, Option<&str>, Option<f64>, Option<u64>) {
        (&window.key, &window.label, window.chip, window.percent, window.span_seconds)
    }

    #[test]
    fn a_window_has_its_length_its_percent_and_how_severe_it_is() {
        let of = |session: f64, week: f64| {
            read(json!({"rateLimits":{"planType":"plus",
                "primary":{"usedPercent":session,"windowDurationMins":300,"resetsAt":1791047392},
                "secondary":{"usedPercent":week,"windowDurationMins":10080}}}))
        };
        let plan = of(76.0, 20.0);
        assert!(plan.available);
        assert_eq!(plan.plan.as_deref(), Some("plus"));
        assert_eq!(
            plan.windows.iter().map(seen).collect::<Vec<_>>(),
            [
                ("session", "This session", Some("5h"), Some(76.0), Some(18_000)),
                ("week", "This week", Some("wk"), Some(20.0), Some(604_800)),
            ]
        );
        assert_eq!(plan.windows[0].resets_at.as_deref(), Some("2026-10-03T17:09:52.000Z"));
        let severities = |plan: PlanUsage| plan.windows.iter().map(|window| window.severity).collect::<Vec<_>>();
        assert_eq!(severities(plan), [Severity::Warning, Severity::Normal]);
        assert_eq!(severities(of(74.0, 90.0)), [Severity::Normal, Severity::Critical]);
    }

    #[test]
    fn an_account_without_limits_is_not_available() {
        assert_eq!(read(json!({})), PlanUsage::none(None, "now".into()));
        assert!(!read(json!({"rateLimits": {"planType": "free", "primary": null, "secondary": null}})).available);
        assert_eq!(Codex.max_age(), Duration::from_secs(30));
    }

    #[test]
    fn a_reset_that_was_used_is_not_listed() {
        let resets = read(json!({"rateLimits":{"primary":{"usedPercent":10,"windowDurationMins":300}},
            "rateLimitResetCredits":{"availableCount":3,"credits":[
                {"id":"c1","title":"Referral reset","description":"Thanks for inviting a friend","grantedAt":1790000000,"expiresAt":1792000000,"resetType":"codexRateLimits","status":"available"},
                {"id":"c2","grantedAt":1790000000,"expiresAt":null,"resetType":"codexRateLimits","status":"redeemed"}
            ]}}))
        .resets
        .unwrap();
        assert_eq!((resets.available, resets.items.len()), (3, 1));
        assert_eq!(resets.items[0].title, "Referral reset");
        assert_eq!(resets.items[0].expires_at.as_deref(), Some("2026-10-14T17:46:40.000Z"));
        assert!(resets.items[0].usable);

        assert_eq!(reset_outcome(&json!({"outcome":"reset"})), Reset::Reset);
        assert_eq!(reset_outcome(&json!({"outcome":"noCredit"})), Reset::NoReset);
    }

    /// The ChatGPT API's answers, as captured from `/wham/usage` and
    /// `/wham/rate-limit-reset-credits` on 2026-09-27, read the same as the
    /// app-server's `account/rateLimits/read` answer for the same account.
    #[test]
    fn the_chatgpt_api_answers_read_like_the_app_servers() {
        let answer = json!({
            "plan_type": "prolite",
            "rate_limit": {"allowed": true, "limit_reached": false,
                "primary_window": {"used_percent": 9, "limit_window_seconds": 604800, "reset_after_seconds": 553176, "reset_at": 1791047392},
                "secondary_window": null},
            "additional_rate_limits": null,
            "credits": {"has_credits": false, "unlimited": false, "balance": "0"},
            "rate_limit_reset_credits": {"available_count": 1, "applicable_available_count": 0}
        });
        let credits = json!({
            "credits": [{"id": "RateLimitResetCredit_1", "reset_type": "codex_rate_limits", "status": "available",
                "granted_at": "2026-09-22T20:55:01.828309Z", "expires_at": "2026-10-22T20:55:01.828309Z",
                "title": "Full reset", "description": "One free rate limit reset."}],
            "available_count": 1
        });
        let native = json!({
            "rateLimits": {"limitId": "codex", "limitName": null,
                "primary": {"usedPercent": 9, "windowDurationMins": 10080, "resetsAt": 1791047392},
                "secondary": null, "credits": {"hasCredits": false, "unlimited": false, "balance": "0"},
                "planType": "prolite"},
            "rateLimitResetCredits": {"availableCount": 1, "credits": [{"id": "RateLimitResetCredit_1",
                "status": "available", "grantedAt": 1790110501, "expiresAt": 1792702501,
                "title": "Full reset", "description": "One free rate limit reset."}]}
        });
        let direct = read(api_as_native(&answer, Some(&credits)));
        assert!(direct.available);
        assert!(direct.resets.as_ref().unwrap().items[0].usable);
        assert_eq!(direct.windows.len(), 1, "a plan with only a weekly limit has one window");
        assert_eq!(direct, read(native));

        // Without the credit list, the count alone still offers a reset.
        let counted = read(api_as_native(&answer, None)).resets.unwrap();
        assert_eq!((counted.available, counted.items[0].id.as_str()), (1, ""));

        // Another limit is drawn as its own weekly bar.
        let mut extra = answer.clone();
        extra["additional_rate_limits"] = json!([{"limit_name": "GPT-6 Astra", "metered_feature": "astra",
            "rate_limit": {"primary_window": {"used_percent": 30, "limit_window_seconds": 604800, "reset_at": 1791047392}}}]);
        assert_eq!(
            read(api_as_native(&extra, None)).windows.iter().map(seen).collect::<Vec<_>>(),
            [
                ("week", "This week", Some("wk"), Some(9.0), Some(604_800)),
                ("model:astra", "This week · GPT-6 Astra", None, Some(30.0), Some(604_800)),
            ]
        );
    }

    #[test]
    fn a_login_runs_out_when_its_token_says() {
        use base64::Engine;
        let token = |exp: i64| {
            let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(json!({"exp": exp}).to_string());
            format!("head.{payload}.sig")
        };
        assert_eq!(jwt_expiry(&token(1_790_000_000)), Some(1_790_000_000));
        let home = tempfile::tempdir().unwrap();
        let write = |auth: Value| std::fs::write(home.path().join("auth.json"), auth.to_string()).unwrap();
        let signed_in = |exp: i64| json!({"tokens": {"access_token": token(exp), "account_id": "acct"}});
        write(signed_in(Utc::now().timestamp() - 10));
        assert!(matches!(login(home.path()), Err(Unread::Expired)));
        write(signed_in(Utc::now().timestamp() + 86_400));
        assert!(matches!(login(home.path()), Ok(Some(_))));
        // An API key has no plan to read.
        write(json!({"OPENAI_API_KEY": "sk"}));
        assert!(matches!(login(home.path()), Ok(None)));
    }
}

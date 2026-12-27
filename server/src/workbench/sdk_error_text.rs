//! What a kit says for itself, where ACP gives it nothing to say it with.
//!
//! ACP's whole vocabulary for a turn that went wrong is a JSON-RPC code and
//! five stop reasons (schema v2, `error.rs` and `agent.rs`). There is no usage
//! limit in it, no rate limit and no retry — so a kit with one of those to
//! report has nowhere to put it but `data` on the error, which the spec leaves
//! implementation-defined, and its own prose.
//!
//! Reading either is a guess about one vendor's habits, and it has no business
//! in the provider-neutral core: `provider_messages.rs` describes the
//! conditions this app knows how to draw, and it must stay clear of anybody's
//! phrasing (bw-d516). This is the other side of that line, and everything
//! here takes a provider so it is never unclear whose words are being read.
//!
//! One thing worth saying plainly, because it cuts against the obvious rule.
//! Structure should beat prose, and here it does not always: the Claude kit
//! sends `data: {"errorKind": "rate_limit"}` beside the sentence "You've hit
//! your session limit", and the sentence is the more exact of the two. So the
//! kit's own words are read first and `data` is a floor under them, rather
//! than the other way about.

use std::sync::LazyLock;

use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::{json, Value};

fn has_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

/// Where an ASCII needle starts, whatever case it was written in.
///
/// Over bytes rather than over a lowercased copy: lowercasing can change a
/// string's length, and an index taken from the copy can land inside a
/// character of the original.
fn found(haystack: &str, needle: &str) -> Option<usize> {
    let (bytes, needle) = (haystack.as_bytes(), needle.as_bytes());
    (0..=bytes.len().checked_sub(needle.len())?)
        .find(|&at| haystack.is_char_boundary(at) && bytes[at..at + needle.len()].eq_ignore_ascii_case(needle))
}

/// The provider's own words for when the condition lifts, quoted as it wrote
/// them.
///
/// Its literal, over every one of these in the user's own record: `You've hit
/// your session limit · resets 9pm (Asia/Karachi)`, with a date in front of the
/// time when the wait needs one and ` · progress saved` after it when the turn
/// was kept. Codex writes the other opening: `… or try again at Sep 3rd, 2036
/// 9:25 PM.`
///
/// Quoted rather than parsed into an instant. Recovering one would mean
/// inventing a date and resolving a zone named in brackets, and a notice that
/// names the wrong hour is worse than one that names none — the same reading
/// `chat-state.ts` already takes for the status chip. `retryAt` stays for the
/// providers that send a real instant; this is what the rest have to offer, and
/// without it the notice said only that a limit was hit and never when it lifts
/// (bw-gao7).
/// The openings each kit writes in front of that time.
///
/// A kit nobody has read yet gets both, because neither turns up in ordinary
/// prose and a missing clause costs the user more than a stray one.
fn openings(provider: &str) -> &'static [&'static str] {
    match provider {
        "claude" => &["resets"],
        "codex" => &["try again at", "resets"],
        _ => &["resets", "try again at"],
    }
}

fn resets_at(provider: &str, flat: &str) -> Option<String> {
    let at = openings(provider)
        .iter()
        .filter_map(|opening| found(flat, opening))
        .min()?;
    // To the next `·` and no further: what follows one is a separate clause the
    // kit adds, not part of the time.
    let clause = flat[at..]
        .split('·')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_end_matches('.')
        .trim();
    (!clause.is_empty()).then(|| clause.to_string())
}

/// When the usage limit `text` reports resets, in the provider's words and
/// without the phrase in front: "9pm (Asia/Karachi)".
pub fn reset_time(provider: &str, text: &str) -> Option<String> {
    let clause = resets_at(provider, &text.split_whitespace().collect::<Vec<_>>().join(" "))?;
    let time = openings(provider).iter().find_map(|opening| found(&clause, opening).map(|at| clause[at + opening.len()..].trim()))?;
    (!time.is_empty()).then(|| time.to_string())
}

/// "Hit your … limit" or "reached your … limit", for any window named in
/// between: the SDK has written "session", "weekly", "5-hour" and "Opus"
/// there, and a list of those names breaks the next time it adds one. A rate,
/// context or token limit is a different condition.
static WINDOW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:hit|reached)\s+(?:your|the)\s+((?:[\w.-]+\s+){0,3})limits?\b").unwrap()
});

fn names_a_window(lower: &str) -> bool {
    WINDOW.captures_iter(lower).any(|found| {
        let window = found.get(1).map_or("", |words| words.as_str());
        !has_any(window, &["rate", "context", "token"])
    })
}

/// The condition a kit's own sentence names, where ACP named nothing.
pub fn condition(provider: &str, text: &str) -> Option<Value> {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = flat.to_lowercase();
    let kind = if has_any(&lower, &["usage limit", "out of credits"]) || names_a_window(&lower) {
        "usage_limit"
    } else if has_any(
        &lower,
        &[
            "sign in",
            "sign-in",
            "signin",
            "log in",
            "login",
            "authentication",
            "unauthenticated",
            "invalid api key",
            // Claude's own words when its login has died under a running chat:
            // "Failed to authenticate: OAuth session expired and could not be
            // refreshed", and the variant asking to re-authenticate.
            "failed to authenticate",
            "re-authenticate",
            "oauth session expired",
            "oauth token has expired",
        ],
    ) {
        "authentication"
    } else if has_any(
        &lower,
        &[
            "service unavailable",
            "temporarily unavailable",
            "overloaded",
        ],
    ) {
        "service_unavailable"
    } else if has_any(
        &lower,
        &[
            "network",
            "connection failed",
            "connection lost",
            "connection refused",
            "timed out",
            "timeout",
            "dns",
        ],
    ) {
        "network"
    } else if lower.contains("model ")
        && has_any(&lower, &["unavailable", "not found", "not supported"])
    {
        "model_unavailable"
    } else if has_any(
        &lower,
        &[
            "context window",
            "context length",
            "context limit",
            "too many tokens",
        ],
    ) {
        "context_limit"
    } else if has_any(&lower, &["rate limit", "too many requests", "http 429"]) {
        "rate_limit"
    } else {
        return None;
    };
    let blocking = matches!(kind, "usage_limit" | "authentication");
    Some(json!({
        "id": if kind == "usage_limit" { "usage:session".into() } else { format!("condition:{kind}") },
        "kind": kind, "phase":"active",
        "severity": if blocking { "blocking" } else { "error" },
        "scope": if blocking { "session" } else { "turn" },
        "detail": flat, "retryAt": Value::Null, "action": Value::Null,
        "resets": resets_at(provider, &flat),
    }))
}

/// A whole response that is only the SDK's usage limit message.
///
/// While a chat is blocked by its usage limit the SDK still runs the turns it starts
/// on its own — a background command finishing wakes it — and each one ends,
/// cleanly, on that one sentence: `You've hit your session limit · resets
/// 2:10am (Asia/Karachi)`. Read as an answer, it cleared the limit, the chat
/// said Ready, and the resume planned for the reset was dropped (bw-uic5z).
///
/// Narrow on purpose (bw-7pfr): the response has to start with the SDK's
/// message text and be short, so an answer that only talks about a limit is still an
/// answer.
pub fn limit_refusal(provider: &str, said: &str) -> Option<Value> {
    let said = said.trim().replace('\u{2019}', "'");
    let opens = said
        .get(..15)
        .is_some_and(|opening| opening.eq_ignore_ascii_case("you've hit your"));
    if !opens || said.len() > 400 {
        return None;
    }
    condition(provider, &said).filter(|signal| signal["kind"] == "usage_limit")
}

/// A Claude usage limit packet, read as the condition it reports.
///
/// The one path that could ever set a real `retryAt`: this SDK sends the reset
/// as an epoch second, where the sentence beside it names a wall clock. It is
/// unreached — nothing calls it but its own test — and it is kept rather than
/// deleted because the SDK still sends this message and this is still the
/// correct way to parse it (bw-d516).
pub fn usage_limit(message: &Value) -> Value {
    let info = &message["rate_limit_info"];
    let state = if info["errorCode"] == "credits_required" {
        "credits_required"
    } else {
        info["status"].as_str().unwrap_or("allowed")
    };
    let blocked = state != "allowed" || info["overageStatus"] == "rejected";
    let window = info["rateLimitType"].as_str().unwrap_or("session");
    let retry = info["resetsAt"]
        .as_i64()
        .and_then(|seconds| DateTime::<Utc>::from_timestamp(seconds, 0).map(|at| at.to_rfc3339()));
    json!({
        "id":format!("usage:{window}"), "kind":"usage_limit",
        "phase":if blocked{"active"}else{"resolved"},
        "severity":if blocked{"blocking"}else{"info"}, "scope":"session",
        "retryAt":retry, "detail":if blocked{message.clone()}else{Value::Null}
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_kits_own_limit_sentence_is_a_refusal() {
        let refused =
            limit_refusal("claude", "You've hit your session limit · resets 2:10am (Asia/Karachi)").unwrap();
        assert_eq!(refused["kind"], "usage_limit");
        assert_eq!(refused["resets"], "resets 2:10am (Asia/Karachi)");
        assert!(limit_refusal("claude", "You\u{2019}ve hit your weekly limit · resets 1pm (Asia/Karachi)").is_some());
        assert!(limit_refusal("claude", "Done. Note that you've hit your session limit earlier today.").is_none());
        assert!(limit_refusal("claude", "You've hit your stride on this refactor.").is_none());
    }

    /// The SDK names the window in the sentence, and the names change: it
    /// said "session limit", then "5-hour limit". Any window it names is a
    /// usage limit; a rate or context limit is not.
    #[test]
    fn any_window_the_sdk_names_is_a_usage_limit() {
        for said in [
            "You've hit your 5-hour limit · resets 10pm (Asia/Karachi)",
            "Internal error: You've hit your 5-hour limit · resets 10pm (Asia/Karachi)",
            "You've hit your Opus limit · resets Dec 9, 1pm (Asia/Karachi)",
            "You've reached your daily limit · resets 9am (Asia/Karachi)",
        ] {
            let signal = limit_refusal("claude", said.trim_start_matches("Internal error: "))
                .or_else(|| condition("claude", said))
                .unwrap_or_else(|| panic!("{said:?} was not read as a usage limit"));
            assert_eq!(signal["kind"], "usage_limit", "{said:?}");
            assert!(signal["resets"].as_str().is_some_and(|at| at.starts_with("resets ")), "{said:?}");
        }
        assert_eq!(condition("claude", "You've hit your rate limit").unwrap()["kind"], "rate_limit");
        assert_eq!(condition("claude", "You've reached the context limit").unwrap()["kind"], "context_limit");
    }

    #[test]
    fn native_workbench_services_provider_prose_becomes_a_semantic_condition() {
        let signal = condition("claude", "HTTP 429: too many requests").unwrap();
        assert_eq!(signal["kind"], "rate_limit");
        assert_eq!(signal["id"], "condition:rate_limit");
    }

    /// A login that died under a running chat reads as the sign-in it needs,
    /// not as an internal error (bw-lep5.1).
    #[test]
    fn native_workbench_services_an_expired_login_asks_to_sign_in() {
        for said in [
            "Internal error: Failed to authenticate: OAuth session expired and could not be refreshed",
            "Failed to authenticate: OAuth session expired and could not be refreshed",
        ] {
            let signal = condition("claude", said).unwrap();
            assert_eq!(signal["kind"], "authentication");
            assert_eq!(signal["severity"], "blocking");
        }
    }

    /// Every usage limit in the user's own record arrived as prose naming a
    /// wall clock and none of them carried an instant, so prose is the only
    /// place the time is written down (bw-gao7).
    #[test]
    fn native_workbench_services_a_limit_carries_the_time_it_lifts() {
        let signal = condition("claude", "You've hit your session limit · resets 9pm (Asia/Karachi)").unwrap();
        assert_eq!(signal["kind"], "usage_limit");
        assert_eq!(signal["resets"], "resets 9pm (Asia/Karachi)");

        // Text the SDK adds after the time is a separate clause, not part of it.
        assert_eq!(
            condition("claude", "You've hit your weekly limit · resets Aug 23, 1pm · progress saved").unwrap()
                ["resets"],
            "resets Aug 23, 1pm"
        );

        // Codex writes the other opening, and ends the sentence with a stop.
        assert_eq!(
            condition(
                "codex",
                "You've hit your usage limit. Visit https://chatgpt.com/codex/settings/usage to \
                 purchase more credits or try again at Sep 3rd, 2036 9:25 PM."
            )
            .unwrap()["resets"],
            "try again at Sep 3rd, 2036 9:25 PM"
        );

        // A condition that names no time says so, rather than inventing one.
        assert_eq!(condition("claude", "HTTP 429: too many requests").unwrap()["resets"], Value::Null);
    }

    /// A kit is read in its own words, not in another kit's.
    ///
    /// Codex ends its sentence with `try again at …`; Claude never writes that
    /// opening, and a reading that accepts it from anybody is a reading that
    /// can extract the clause from an answer merely discussing one (bw-d516).
    #[test]
    fn native_workbench_services_each_kit_is_read_in_its_own_words() {
        let said = "You've hit your session limit · try again at 9pm";
        assert_eq!(condition("codex", said).unwrap()["resets"], "try again at 9pm");
        assert_eq!(condition("claude", said).unwrap()["resets"], Value::Null);
        // And a kit nobody has read yet is given both, rather than neither.
        assert_eq!(condition("goose", said).unwrap()["resets"], "try again at 9pm");
    }

    #[test]
    fn native_workbench_services_open_allowance_resolves_the_stable_condition() {
        let signal =
            usage_limit(&json!({"rate_limit_info":{"status":"allowed","rateLimitType":"weekly"}}));
        assert_eq!(signal["id"], "usage:weekly");
        assert_eq!(signal["phase"], "resolved");
    }
}

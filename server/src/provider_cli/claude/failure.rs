//! How Claude tells of a failure: a limit, or a sign-in that has ended.

use crate::provider_cli::failure::{flat, has_any, in_words, opens_with, Failure, Kind};

/// The words Claude writes before the time a limit resets: "You've hit your
/// session limit · resets 9pm (Asia/Karachi)", with a date before the time
/// when the wait is longer than a day.
const RESETS: &[&str] = &["resets"];

/// What Claude says when its sign-in ended under a running chat: "Failed to
/// authenticate: OAuth session expired and could not be refreshed".
const SIGNED_OUT: &[&str] = &["failed to authenticate", "re-authenticate", "oauth session expired", "oauth token has expired"];

/// How Claude begins the sentence that its account has nothing left.
const USED_UP: &[&str] = &["you've hit your", "you're out of extra usage", "you're out of usage credits", "your org is out of usage", "credit balance is too low"];

pub fn read(text: &str) -> Option<Failure> {
    // The plan's extra usage comes back at the reset; an organization's does not.
    let words = text.to_lowercase().replace('\u{2019}', "'");
    for (said, kind) in [("out of extra usage", Kind::Limit), ("your org is out of usage", Kind::Balance)] {
        if words.contains(said) {
            let resets = in_words(&format!("usage limit: {text}"), RESETS).and_then(|limit| limit.resets);
            return Some(Failure { resets, ..Failure::new(kind, flat(text)).blocking() });
        }
    }
    match in_words(text, RESETS) {
        Some(used_up) if used_up.is_used_up() => Some(used_up),
        _ if has_any(&text.to_lowercase(), SIGNED_OUT) => Some(Failure::new(Kind::SignIn, flat(text)).blocking()),
        read => read,
    }
}

/// An answer that is only Claude's sentence about a limit.
pub fn refused(answer: &str) -> Option<Failure> {
    read(&opens_with(answer, USED_UP)?).filter(Failure::is_used_up)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn signal(text: &str) -> Value {
        read(text).unwrap_or_else(|| panic!("{text:?} was not read")).signal()
    }

    #[test]
    fn only_the_kits_own_limit_sentence_is_a_refusal() {
        let limit = refused("You've hit your session limit · resets 2:10am (Asia/Karachi)").unwrap().signal();
        assert_eq!(limit["kind"], "usage_limit");
        assert_eq!(limit["resets"], "resets 2:10am (Asia/Karachi)");
        assert!(refused("You\u{2019}ve hit your weekly limit · resets 1pm (Asia/Karachi)").is_some());
        assert!(refused("Done. Note that you've hit your session limit earlier today.").is_none());
        assert!(refused("You've hit your stride on this refactor.").is_none());
    }

    /// The sentences of Claude Code 2.1.358.
    #[test]
    fn extra_usage_and_credits_that_are_spent_stop_the_account() {
        for (said, kind, resets) in [
            ("You're out of extra usage · resets 3pm (Asia/Karachi)", "usage_limit", Some("resets 3pm (Asia/Karachi)")),
            ("You're out of usage credits. Run /usage-credits to keep using Claude.", "insufficient_balance", None),
            ("Your org is out of usage · contact your admin", "insufficient_balance", None),
            ("Credit balance is too low", "insufficient_balance", None),
        ] {
            let signal = refused(said).unwrap_or_else(|| panic!("{said}")).signal();
            assert_eq!((signal["kind"].as_str(), signal["resets"].as_str(), signal["severity"].as_str()), (Some(kind), resets, Some("blocking")), "{said}");
        }
    }

    /// Claude names the window in the sentence, and the names change: it said
    /// "session limit", then "5-hour limit".
    #[test]
    fn any_window_the_sdk_names_is_a_usage_limit() {
        for (said, window) in [
            ("You've hit your 5-hour limit · resets 10pm (Asia/Karachi)", "5-hour"),
            ("Internal error: You've hit your 5-hour limit · resets 10pm (Asia/Karachi)", "5-hour"),
            ("You've hit your Opus limit · resets Dec 9, 1pm (Asia/Karachi)", "Opus"),
            ("You've reached your daily limit · resets 9am (Asia/Karachi)", "daily"),
        ] {
            let signal = signal(said);
            assert_eq!((&signal["kind"], &signal["window"]), (&json!("usage_limit"), &json!(window)), "{said:?}");
            assert!(signal["resets"].as_str().is_some_and(|at| at.starts_with("resets ")), "{said:?}");
        }
        assert_eq!(signal("You've hit your rate limit")["kind"], "rate_limit");
        assert_eq!(signal("You've reached the context limit")["kind"], "context_limit");
    }

    /// A login that died under a running chat reads as the sign-in it needs,
    /// not as an internal error (bw-lep5.1).
    #[test]
    fn native_workbench_services_an_expired_login_asks_to_sign_in() {
        for said in [
            "Internal error: Failed to authenticate: OAuth session expired and could not be refreshed",
            "Failed to authenticate: OAuth session expired and could not be refreshed",
        ] {
            let signal = signal(said);
            assert_eq!(signal["kind"], "authentication");
            assert_eq!(signal["severity"], "blocking");
        }
    }

    /// A limit's time is in the sentence and nowhere else (bw-gao7).
    #[test]
    fn native_workbench_services_a_limit_carries_the_time_it_lifts() {
        let limit = signal("You've hit your session limit · resets 9pm (Asia/Karachi)");
        assert_eq!(limit["kind"], "usage_limit");
        assert_eq!(limit["resets"], "resets 9pm (Asia/Karachi)");
        // Text after the time is a separate clause, not part of it.
        assert_eq!(signal("You've hit your weekly limit · resets Aug 23, 1pm · progress saved")["resets"], "resets Aug 23, 1pm");
        assert_eq!(signal("HTTP 429: too many requests")["resets"], Value::Null);
    }

    /// Claude never writes "try again at" before a reset time (bw-d516).
    #[test]
    fn native_workbench_services_each_kit_is_read_in_its_own_words() {
        assert_eq!(signal("You've hit your session limit · try again at 9pm")["resets"], Value::Null);
    }
}

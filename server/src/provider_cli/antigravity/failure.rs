//! How Antigravity tells of a failure. A turn that failed ends like any other
//! one, with a sentence that begins with a warning sign and without the usage
//! every finished turn has. A turn that worked before its account was used up
//! has usage, and only the sentence tells.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::provider_cli::failure::{self, flat, has_any, Failure, Kind, Severity};

const SIGN: char = '⚠';

/// How it begins the sentence that the account has nothing left.
static USED_UP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:(?:individual|model|third-party) quota reached|(?:[\w-]+ ){0,2}usage limit reached|you have exhausted your (?:quota|capacity)|your ai credits balance is too low|your organization's prepaid balance is insufficient)\b").unwrap()
});
static WINDOW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(\d+-hour|daily|weekly)(?: third-party)? usage limit reached").unwrap());

/// The failure an answer to a prompt stands for. `said` is the last thing the
/// agent wrote.
pub fn ended(answer: &Value, said: &str) -> Option<Failure> {
    let sentence = said.trim_start().strip_prefix(SIGN)?.trim_start_matches('\u{fe0f}').trim();
    if answer["stopReason"] != "end_turn" {
        return None;
    }
    let used_up = sentence.len() <= 400 && USED_UP.is_match(sentence);
    (used_up || answer["usage"].is_null()).then(|| read(sentence).unwrap_or_else(|| Failure::new(Kind::Other, flat(sentence))))
}

pub fn read(text: &str) -> Option<Failure> {
    // A command prints a failure of the service as JSON after this.
    if let Some(error) = text.lines().find_map(|line| serde_json::from_str::<Value>(line.strip_prefix("AGY_ERROR: ")?).ok()) {
        let said = error["short_error"].as_str().unwrap_or_default();
        return Some(read(said).unwrap_or_else(|| Failure::new(Kind::Other, flat(said))));
    }
    let words = text.to_lowercase();
    if has_any(&words, &["invalid model selection", "not recognized as a known model"]) {
        // The names of all models follow.
        return Some(Failure::new(Kind::ModelUnavailable, flat(text.lines().next().unwrap_or_default())));
    }
    if words.contains("prepaid balance is insufficient") {
        return Some(Failure::new(Kind::Balance, flat(text)).blocking());
    }
    if has_any(&words, &["session not found", "conversation not found"]) {
        return Some(Failure::new(Kind::ConversationGone, flat(text)));
    }
    const SIGNED_OUT: &[&str] = &["unauthenticated", "error 401", "not signed in", "please sign in", "authentication required", "authentication failed or timed out"];
    let mut failure = if has_any(&words, SIGNED_OUT) {
        Failure::new(Kind::SignIn, flat(text))
    } else {
        match failure::in_words(text, failure::RESETS) {
            Some(read) => read,
            // The status of a request the service refused, without its words.
            None if words.contains("resource_exhausted") => Failure::new(Kind::Limit, flat(text)).blocking(),
            None => return None,
        }
    };
    if failure.kind == Kind::Limit && failure.window.is_none() {
        failure.window = WINDOW.captures(text).map(|found| found[1].to_string());
    }
    if failure.kind == Kind::SignIn {
        // The program renews its sign-in by itself, so the next message may
        // well be answered.
        failure.severity = Severity::Error;
    }
    Some(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kind(answer: Value, said: &str) -> Option<Kind> {
        ended(&answer, said).map(|failure| failure.kind)
    }

    #[test]
    fn a_turn_without_usage_that_ends_with_a_warning_failed() {
        let failed = json!({"stopReason": "end_turn"});
        assert_eq!(kind(failed.clone(), "⚠ You have exhausted your quota on this model."), Some(Kind::Limit));
        assert_eq!(kind(failed.clone(), "\n⚠️ request failed: Error 401, Status: UNAUTHENTICATED"), Some(Kind::SignIn));
        assert_eq!(kind(failed.clone(), "⚠ Something new went wrong."), Some(Kind::Other));
        assert_eq!(kind(failed, "Careful."), None);
    }

    #[test]
    fn a_warning_in_a_finished_answer_is_part_of_it() {
        assert_eq!(kind(json!({"stopReason": "end_turn", "usage": {}}), "⚠ Careful: this deletes the folder."), None);
        assert_eq!(kind(json!({"stopReason": "cancelled"}), "⚠ Careful"), None);
        assert_eq!(kind(json!({"stopReason": "end_turn", "usage": {}}), "⚠ The page \"usage limit reached\" is never shown."), None);
    }

    /// The sentences of Antigravity CLI 1.6.7, also after work that has usage.
    #[test]
    fn a_used_up_account_ends_a_turn_that_did_some_work() {
        for (said, expected, window) in [
            ("\n⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h33m53s.\n", Kind::Limit, None),
            ("⚠ Model quota reached", Kind::Limit, None),
            ("⚠ third-party quota reached", Kind::Limit, None),
            ("⚠ 5-hour usage limit reached", Kind::Limit, Some("5-hour")),
            ("⚠ You have exhausted your capacity on this model.", Kind::Limit, None),
            ("⚠ Your AI credits balance is too low to continue.", Kind::Balance, None),
            ("⚠ Your organization's prepaid balance is insufficient. Contact your administrator to add funds.", Kind::Balance, None),
        ] {
            for answer in [json!({"stopReason": "end_turn", "usage": {"totalTokens": 9}}), json!({"stopReason": "end_turn"})] {
                let failure = ended(&answer, said).unwrap_or_else(|| panic!("{said}"));
                assert_eq!((failure.kind, failure.severity, failure.window.as_deref()), (expected, Severity::Blocking, window), "{said}");
                assert!(failure.is_said_by(said), "{said}");
            }
        }
        let status = read("transport error: RESOURCE_EXHAUSTED (code 429)").unwrap();
        assert_eq!(status.kind, Kind::Limit);
    }

    #[test]
    fn a_command_names_the_failure_and_not_all_it_printed() {
        let limit = read("error: failed\nAGY_ERROR: {\"code\": 429, \"short_error\": \"You have exhausted your quota.\"}").unwrap();
        assert_eq!((limit.kind, limit.text.as_str()), (Kind::Limit, "You have exhausted your quota."));
        let other = read("AGY_ERROR: {\"short_error\": \"Something new.\"}").unwrap();
        assert_eq!((other.kind, other.text.as_str()), (Kind::Other, "Something new."));
        let model = read("invalid model selection (--model \"x\"): model x is not recognized as a known model\nAvailable models:\n  Gemini 4 Neon (High)").unwrap();
        assert_eq!(model.kind, Kind::ModelUnavailable);
        assert!(!model.text.contains("Available models"), "{}", model.text);
    }

    /// As Antigravity CLI 1.6.5 answers on a signed-out account.
    #[test]
    fn every_command_of_a_signed_out_account_asks_to_sign_in() {
        for said in [
            "Error: Please sign in to view account usage. Launch the CLI without arguments to sign in.",
            "Error: not signed in; run 'agy login' to sign in",
            "Error: authentication failed or timed out",
            "Authentication required",
        ] {
            assert_eq!(read(said).map(|failure| failure.kind), Some(Kind::SignIn), "{said}");
        }
    }

    #[test]
    fn a_failure_is_told_without_its_sign() {
        assert_eq!(ended(&json!({"stopReason": "end_turn"}), "⚠ You have exhausted your quota.").unwrap().text, "You have exhausted your quota.");
    }
}

//! How Antigravity tells of a failure. A turn that failed ends like any other
//! one, with a sentence that begins with a warning sign and without the usage
//! every finished turn has.

use serde_json::Value;

use crate::provider_cli::failure::{self, flat, has_any, Failure, Kind, Severity};

const SIGN: char = '⚠';

/// The failure an answer to a prompt stands for. `said` is the last thing the
/// agent wrote.
pub fn ended(answer: &Value, said: &str) -> Option<Failure> {
    let sentence = said.trim_start().strip_prefix(SIGN)?.trim_start_matches('\u{fe0f}').trim();
    (answer["stopReason"] == "end_turn" && answer["usage"].is_null()).then(|| read(sentence).unwrap_or_else(|| Failure::new(Kind::Other, flat(sentence))))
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
    if has_any(&words, &["exhausted your quota", "quota exceeded", "resource_exhausted"]) {
        return Some(Failure::new(Kind::Limit, flat(text)).blocking());
    }
    if has_any(&words, &["session not found", "conversation not found"]) {
        return Some(Failure::new(Kind::ConversationGone, flat(text)));
    }
    const SIGNED_OUT: &[&str] = &["unauthenticated", "error 401", "not signed in", "please sign in", "authentication required", "authentication failed or timed out"];
    let mut failure = if has_any(&words, SIGNED_OUT) {
        Failure::new(Kind::SignIn, flat(text))
    } else {
        failure::in_words(text, failure::RESETS)?
    };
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

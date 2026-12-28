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
    let words = text.to_lowercase();
    if has_any(&words, &["exhausted your quota", "quota exceeded", "resource_exhausted"]) {
        return Some(Failure::new(Kind::Limit, flat(text)).blocking());
    }
    if has_any(&words, &["session not found", "conversation not found"]) {
        return Some(Failure::new(Kind::ConversationGone, flat(text)));
    }
    let mut failure = if has_any(&words, &["unauthenticated", "error 401", "not signed in", "authentication required"]) {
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
    fn a_failure_is_told_without_its_sign() {
        assert_eq!(ended(&json!({"stopReason": "end_turn"}), "⚠ You have exhausted your quota.").unwrap().text, "You have exhausted your quota.");
    }
}

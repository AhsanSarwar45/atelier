//! How Codex tells of a failure: a limit, or a thread it no longer has.

use crate::provider_cli::failure::{flat, in_words, opens_with, Failure, Kind};

/// The words Codex writes before the time a limit resets: "… or try again at
/// Sep 3rd, 2036 9:25 PM."
const RESETS: &[&str] = &["try again at", "resets"];

pub fn read(text: &str) -> Option<Failure> {
    // "no rollout found for thread id …": the thread's record is gone.
    if text.to_lowercase().contains("no rollout") {
        return Some(Failure::new(Kind::ConversationGone, flat(text)));
    }
    in_words(text, RESETS)
}

/// An answer that is only Codex's sentence about a limit.
pub fn refused(answer: &str) -> Option<Failure> {
    read(&opens_with(answer, "you've hit your")?).filter(|failure| failure.kind == Kind::Limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Codex ends the sentence with a stop, which is not part of the time.
    #[test]
    fn native_workbench_services_a_limit_carries_the_time_it_lifts() {
        let said = "You've hit your usage limit. Visit https://chatgpt.com/codex/settings/usage to purchase more credits or try again at Sep 3rd, 2036 9:25 PM.";
        for failure in [read(said).unwrap(), refused(said).unwrap()] {
            let signal = failure.signal();
            assert_eq!((signal["kind"].as_str(), signal["resets"].as_str()), (Some("usage_limit"), Some("try again at Sep 3rd, 2036 9:25 PM")));
            assert_eq!(failure.resets.unwrap().time(), "Sep 3rd, 2036 9:25 PM");
        }
    }

    #[test]
    fn native_workbench_services_each_kit_is_read_in_its_own_words() {
        assert_eq!(read("You've hit your session limit · try again at 9pm").unwrap().signal()["resets"], "try again at 9pm");
        assert_eq!(read("no rollout found for thread id 01abc").unwrap().kind, Kind::ConversationGone);
    }
}

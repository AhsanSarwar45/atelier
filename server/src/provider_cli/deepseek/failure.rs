//! Why DeepSeek did not answer. `dsh.mjs` sends the harness's own code for it
//! before the words: `RATE_LIMIT: Too many requests`.

use crate::provider_cli::failure::{Action, Failure, Kind};

pub(super) const TOP_UP: Action = Action { label: "Top up", href: "https://platform.deepseek.com/top_up" };

/// The harness's words for an answer that has none of DeepSeek's.
const NOT_ITS_ANSWER: &str = "DeepSeek Messages request failed (403)";

/// None for words without a code, which are a sentence of Atelier's plugin.
pub fn read(said: &str) -> Option<Failure> {
    if let Some(cause) = not_started(said) {
        return Some(Failure::new(Kind::Other, format!("DeepSeek Harness could not start: {cause}")));
    }
    let (code, words) = said.split_once(": ")?;
    if code.is_empty() || !code.chars().all(|letter| letter.is_ascii_uppercase() || letter.is_ascii_digit() || letter == '_') {
        return None;
    }
    let (kind, text) = match code {
        "QUOTA" | "ACCOUNT_QUOTA" => (Kind::Balance, "This account has no DeepSeek balance left."),
        "AUTH" if words == NOT_ITS_ANSWER => (Kind::Network, "The request was refused, but not by DeepSeek. A proxy or firewall may block it."),
        "AUTH" => (Kind::SignIn, "DeepSeek refused the sign-in of this account."),
        "MISSING_CREDENTIAL" | "ACCOUNT_SIGN_IN_REQUIRED" => (Kind::SignIn, "This account is not signed in."),
        "ACCOUNT_TOKEN_INVALID" => (Kind::SignIn, "The sign-in of this account has expired."),
        "RATE_LIMIT" => (Kind::RateLimit, "DeepSeek received too many requests from this account. Try again in a moment."),
        "SERVER" => (Kind::Overloaded, "DeepSeek is overloaded or unavailable. Try again in a moment."),
        code if code.starts_with("HTTP_5") => (Kind::Overloaded, "DeepSeek is overloaded or unavailable. Try again in a moment."),
        "TRANSPORT" | "TIMEOUT" | "STREAM_CLOSED" => (Kind::Network, "DeepSeek could not be reached. Check the network connection."),
        "CONTEXT_WINDOW_EXCEEDED" => (Kind::ContextFull, "The conversation is too long for the model's context window. Compact it or start a new chat."),
        "MODEL_UNSUPPORTED" | "UNKNOWN_MODEL" => (Kind::ModelUnavailable, words),
        _ => (Kind::Request, words),
    };
    let failure = Failure::new(kind, text);
    Some(if failure.is_used_up() { Failure { action: Some(TOP_UP), ..failure.blocking() } } else { failure })
}

/// The first cause in the harness's report of a start that failed. The report
/// lists every plugin that did not start, with stacks.
fn not_started(said: &str) -> Option<&str> {
    let (_, failed) = said.split_once("\nFailed plugins (")?;
    let (_, package) = failed.split_once("Package: ")?;
    let line = package.lines().nth(1)?.trim();
    Some(line.split_once("Error: ").map_or(line, |(_, words)| words))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_says_what_went_wrong() {
        for (said, kind) in [
            ("QUOTA: Insufficient Balance", Kind::Balance),
            ("AUTH: Authentication Fails", Kind::SignIn),
            ("AUTH: DeepSeek Messages request failed (401)", Kind::SignIn),
            ("AUTH: DeepSeek Messages request failed (403)", Kind::Network),
            ("RATE_LIMIT: Too many", Kind::RateLimit),
            ("HTTP_503: busy", Kind::Overloaded),
            ("TIMEOUT: no answer", Kind::Network),
            ("UNKNOWN_MODEL: no such model", Kind::ModelUnavailable),
            ("CONTENT_FILTER: The request was refused.", Kind::Request),
        ] {
            assert_eq!(read(said).unwrap().kind, kind, "{said}");
        }
        assert_eq!(read("CONTENT_FILTER: The request was refused.").unwrap().text, "The request was refused.");
    }

    #[test]
    fn an_empty_account_names_the_page_where_money_is_added() {
        assert!(read("ACCOUNT_QUOTA: x").unwrap().action.unwrap().href.contains("top_up"));
        assert_eq!(read("AUTH: x").unwrap().action, None);
    }

    #[test]
    fn other_words_have_no_code() {
        for said in ["DeepSeek has no model named \"x\".", "Error: the pipe closed", "no code", ": x"] {
            assert_eq!(read(said), None, "{said}");
        }
    }
}

//! What went wrong in a turn, or when a chat was taken up again.
//!
//! ACP has a code for a sign-in and one for a missing resource, and nothing
//! for a limit, a rate limit or a service that is down. An agent tells those
//! in words. Each adapter reads its own agent's words into a [`Failure`].
//! What common English says is read here, for the adapters to use.

use std::sync::LazyLock;

use chrono::{DateTime, Local, Utc};
use regex::Regex;
use serde_json::{json, Value};

use crate::workbench::protocol::{Event, EventKind};

#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    /// The agent's own id for it, where it has one. The same condition said
    /// again has the same id.
    pub id: Option<String>,
    pub kind: Kind,
    pub severity: Severity,
    /// What the user reads.
    pub text: String,
    /// When a limit resets.
    pub resets: Option<Resets>,
    /// Which of the account's limits was hit, as the word in "You've hit your
    /// … limit": `session`, `weekly`, or a model's name.
    pub window: Option<String>,
    /// The page where the user can put it right.
    pub action: Option<Action>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub label: &'static str,
    pub href: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The account has used up what its plan allows until a reset.
    Limit,
    /// The account pays for what it uses, and has no money left.
    Balance,
    RateLimit,
    SignIn,
    NotAllowed,
    /// The provider no longer has the chat's conversation.
    ConversationGone,
    /// The program that runs the model stopped.
    EndpointLost,
    Overloaded,
    Network,
    ModelUnavailable,
    ContextFull,
    /// The provider could not do what was asked, and said no more than that.
    Request,
    Other,
}

impl Kind {
    /// The screens' word for it.
    fn word(self) -> &'static str {
        match self {
            Self::Limit => "usage_limit",
            Self::Balance => "insufficient_balance",
            Self::RateLimit => "rate_limit",
            Self::SignIn => "authentication",
            Self::NotAllowed => "authorization",
            Self::EndpointLost => "runtime_stopped",
            Self::Overloaded => "service_unavailable",
            Self::Network => "network",
            Self::ModelUnavailable => "model_unavailable",
            Self::ContextFull => "context_limit",
            Self::Request | Self::ConversationGone => "provider_error",
            Self::Other => "unknown",
        }
    }

    /// It stands until the account changes, and not only for this turn.
    fn stands(self) -> bool {
        matches!(self, Self::Limit | Self::Balance | Self::SignIn)
    }

    /// The account cannot run anything now, whatever is asked of it.
    pub fn is_the_accounts(self) -> bool {
        matches!(self, Self::SignIn | Self::Limit | Self::Balance | Self::RateLimit | Self::Overloaded | Self::Network)
    }
}

/// An agent was just refused because its account is out of money.
pub fn is_empty_balance(event: &Event) -> bool {
    event.kind == EventKind::ProviderMessage
        && event.fields.get("signal").is_some_and(|signal| signal["kind"] == Kind::Balance.word() && signal["phase"] == "active")
}

/// How much it stops. The chat is `stopped` by a blocking failure and
/// `errored` by an error. The turn goes on after the other two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warning,
    Error,
    Blocking,
}

impl Severity {
    fn word(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Blocking => "blocking",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Resets {
    At(DateTime<Utc>),
    /// In the provider's words: `said` is "resets 9pm (Asia/Karachi)" and
    /// `time` is "9pm (Asia/Karachi)". Which day that is depends on when it
    /// was said, so it is not made into an instant here.
    Said { said: String, time: String },
}

impl Resets {
    /// The time alone, as the user reads it.
    pub fn time(&self) -> String {
        match self {
            Self::At(at) => at.with_timezone(&Local).format("%b %-d, %-I:%M %p").to_string(),
            Self::Said { time, .. } => time.clone(),
        }
    }
}

impl Failure {
    pub fn new(kind: Kind, text: impl Into<String>) -> Self {
        Self { id: None, kind, severity: Severity::Error, text: text.into(), resets: None, window: None, action: None }
    }

    pub fn blocking(self) -> Self {
        Self { severity: Severity::Blocking, ..self }
    }

    /// The turn it was read in did not finish its work.
    pub fn ends_turn(&self) -> bool {
        matches!(self.severity, Severity::Error | Severity::Blocking)
    }

    /// `answer` is this failure in words and nothing else. The failure can say
    /// more before it ("Internal error: …") or after it.
    pub fn is_said_by(&self, answer: &str) -> bool {
        let answer = flat(answer);
        let answer = answer.trim_start_matches(|sign: char| !sign.is_alphanumeric());
        let text = flat(&self.text);
        !answer.is_empty() && (text.starts_with(answer) || text.ends_with(answer))
    }

    /// The signal the chat's record keeps and the screens draw.
    pub fn signal(&self) -> Value {
        let kind = self.kind.word();
        let id = self.id.clone().unwrap_or_else(|| match self.kind {
            Kind::Limit => "usage:session".into(),
            _ => format!("condition:{kind}"),
        });
        let (retry_at, resets) = match &self.resets {
            Some(Resets::At(at)) => (json!(at.to_rfc3339()), Value::Null),
            Some(Resets::Said { said, .. }) => (Value::Null, json!(said)),
            None => (Value::Null, Value::Null),
        };
        let mut signal = json!({
            "id":id, "kind":kind, "phase":"active", "severity":self.severity.word(),
            "scope":if self.kind.stands() { "session" } else { "turn" },
            "detail":self.text, "retryAt":retry_at, "action":self.action.as_ref().map(|action| json!({"label":action.label, "href":action.href})), "resets":resets
        });
        if let Some(window) = &self.window {
            signal["window"] = json!(window);
        }
        signal
    }
}

/// The text on one line, with one space between its words.
pub fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn has_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

/// "Hit your … limit" or "reached your … limit", for any window named in
/// between. A list of the windows would break the next time a provider adds
/// one. A rate, context or token limit is a different condition.
static WINDOW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:hit|reached)\s+(?:your|the)\s+((?:[\w.-]+\s+){0,3})limits?\b").unwrap()
});

/// The window of the limit `text` says was hit: `Some("")` where it names none.
fn window(text: &str) -> Option<&str> {
    WINDOW
        .captures_iter(text)
        .map(|found| found.get(1).map_or("", |words| words.as_str()).trim())
        .find(|window| !has_any(&window.to_lowercase(), &["rate", "context", "token"]))
}

/// The failure common English names. `resets` are the words the provider
/// writes before the time a limit resets.
///
/// Only for words the provider sent as an error. An answer that talks about
/// signing in, or about a context window, is an answer.
pub fn in_words(text: &str, resets: &[&str]) -> Option<Failure> {
    let flat = flat(text);
    let lower = flat.to_lowercase();
    let window = window(&flat);
    let kind = if has_any(&lower, &["usage limit", "out of credits"]) || window.is_some() {
        Kind::Limit
    } else if has_any(&lower, &["sign in", "sign-in", "signin", "log in", "login", "authentication", "unauthenticated", "invalid api key"]) {
        Kind::SignIn
    } else if has_any(&lower, &["service unavailable", "temporarily unavailable", "overloaded"]) {
        Kind::Overloaded
    } else if has_any(&lower, &["network", "connection failed", "connection lost", "connection refused", "timed out", "timeout", "dns"]) {
        Kind::Network
    } else if lower.contains("model ") && has_any(&lower, &["unavailable", "not found", "not supported"]) {
        Kind::ModelUnavailable
    } else if has_any(&lower, &["context window", "context length", "context limit", "too many tokens"]) {
        Kind::ContextFull
    } else if has_any(&lower, &["rate limit", "too many requests", "http 429"]) {
        Kind::RateLimit
    } else {
        return None;
    };
    // "Your usage limit" names no window: it is the word for all of them.
    let window = window.filter(|window| !window.is_empty() && !window.eq_ignore_ascii_case("usage"));
    let failure = Failure { resets: reset_time(&flat, resets), window: window.map(str::to_string), ..Failure::new(kind, flat.clone()) };
    Some(if kind.stands() { failure.blocking() } else { failure })
}

/// The words that go before a reset time, for a provider that has none of its
/// own.
pub const RESETS: &[&str] = &["resets", "try again at"];

/// The time a limit resets, in the provider's words. What follows a `·` is
/// another sentence.
fn reset_time(flat: &str, openings: &[&str]) -> Option<Resets> {
    let (at, opening) = openings.iter().filter_map(|opening| Some((found(flat, opening)?, opening))).min()?;
    let said = flat[at..].split('·').next().unwrap_or_default().trim().trim_end_matches('.').trim();
    let time = said[opening.len()..].trim();
    (!time.is_empty()).then(|| Resets::Said { said: said.into(), time: time.into() })
}

/// Where an ASCII needle starts, in any case. Over bytes and not over a
/// lowercase copy, whose characters can have other lengths.
fn found(haystack: &str, needle: &str) -> Option<usize> {
    let (bytes, needle) = (haystack.as_bytes(), needle.as_bytes());
    (0..=bytes.len().checked_sub(needle.len())?)
        .find(|&at| haystack.is_char_boundary(at) && bytes[at..at + needle.len()].eq_ignore_ascii_case(needle))
}

/// An answer that is only the provider's sentence about a limit: it begins
/// with `opening` and is short. Work the agent does by itself while its
/// account is at a limit ends on that sentence and not on an error.
///
/// Narrow on purpose: an answer that only talks about a limit is an answer.
pub fn opens_with(answer: &str, opening: &str) -> Option<String> {
    let answer = answer.trim().replace('\u{2019}', "'");
    let opens = answer.get(..opening.len()).is_some_and(|start| start.eq_ignore_ascii_case(opening));
    (opens && answer.len() <= 400).then_some(answer)
}

/// The failure an agent's program reports with an update or an answer, in the
/// form more than one of them uses. `read` is what its adapter makes of the
/// title.
///
/// The category it states counts before its title, because a title is prose. A
/// limit is the one exception: the title can say which one it is.
pub fn reported(said: &Value, read: impl Fn(&str) -> Option<Failure>) -> Option<Failure> {
    let failure = &said["_meta"]["jetbrains"]["air"]["sessionFailure"];
    let id = failure["id"].as_str()?.to_string();
    let title = failure["title"].as_str().unwrap_or("The provider reported a problem");
    let read = read(title);
    let stated = match failure["category"].as_str() {
        Some("connection") => Some(Kind::Network),
        Some("access") => Some(Kind::NotAllowed),
        Some("limit") => Some(Kind::RateLimit),
        Some("request") => Some(Kind::Request),
        Some("service") => Some(Kind::Overloaded),
        _ => None,
    };
    let kind = match (stated, read.as_ref().map(|read| read.kind)) {
        (Some(Kind::RateLimit), Some(Kind::Limit)) => Kind::Limit,
        (stated, read) => stated.or(read).unwrap_or(Kind::Other),
    };
    let severity = match failure["severity"].as_str() {
        Some("warning") => Severity::Warning,
        Some("info") => Severity::Info,
        Some("blocking") => Severity::Blocking,
        _ => Severity::Error,
    };
    let text = match failure["details"].as_str().filter(|details| !details.is_empty()) {
        Some(details) => format!("{title}\n{details}"),
        None => title.to_string(),
    };
    let (resets, window) = read.map(|read| (read.resets, read.window)).unwrap_or_default();
    Some(Failure { id: Some(id), severity, resets, window, ..Failure::new(kind, text) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal(text: &str) -> Value {
        in_words(text, RESETS).unwrap().signal()
    }

    #[test]
    fn native_workbench_services_provider_prose_becomes_a_semantic_condition() {
        let signal = signal("HTTP 429: too many requests");
        assert_eq!(signal["kind"], "rate_limit");
        assert_eq!(signal["id"], "condition:rate_limit");
        // A condition that names no time says so, rather than inventing one.
        assert_eq!(signal["resets"], Value::Null);
        assert!(in_words("The jar is empty until noon.", RESETS).is_none());
    }

    /// Any window a provider names is a usage limit. A rate or context limit is
    /// not.
    #[test]
    fn the_window_is_the_word_the_sentence_has() {
        let window = |text: &str| signal(text).get("window").cloned();
        assert_eq!(window("You've hit your session limit"), Some(json!("session")));
        assert_eq!(window("You've reached your weekly limit."), Some(json!("weekly")));
        assert_eq!(window("You've hit your Large One limit"), Some(json!("Large One")));
        assert_eq!(window("You've hit your usage limit."), None);
        assert_eq!(signal("You've hit your rate limit")["kind"], "rate_limit");
        assert_eq!(signal("You've reached the context limit")["kind"], "context_limit");
    }

    #[test]
    fn a_time_that_is_known_is_an_instant_and_one_in_words_stays_words() {
        let at = DateTime::parse_from_rfc3339("2036-09-03T21:25:00Z").unwrap().to_utc();
        let known = Failure { resets: Some(Resets::At(at)), ..Failure::new(Kind::Limit, "Used up.") }.signal();
        assert_eq!((known["retryAt"].as_str(), known["resets"].as_str()), (Some("2036-09-03T21:25:00+00:00"), None));
        // An unknown provider may write either opening.
        assert_eq!(signal("You've hit your session limit · try again at 9pm")["resets"], "try again at 9pm");
        assert_eq!(signal("You've hit your session limit · resets 9pm · progress saved")["resets"], "resets 9pm");
    }

    #[test]
    fn only_an_answer_that_is_the_whole_failure_is_the_failure() {
        let failure = Failure::new(Kind::Limit, "You've hit your session limit · resets 9pm");
        assert!(failure.is_said_by("You've hit your session limit ·\nresets 9pm"));
        assert!(failure.is_said_by("⚠ You've hit your session limit"));
        assert!(Failure::new(Kind::Other, "Internal error: the pipe closed").is_said_by("the pipe closed"));
        assert!(!failure.is_said_by("Here is the audit so far."));
        assert!(!failure.is_said_by("Done. You've hit your session limit · resets 9pm"));
        assert!(!failure.is_said_by(""));
    }
}

//! What went wrong in a turn, or when a chat was taken up again.
//!
//! ACP has a code for a sign-in and one for a missing resource, and nothing
//! for a limit, a rate limit or a service that is down. An agent tells those
//! in words. Each adapter reads its own agent's words into a [`Failure`].
//! What common English says is read here, for the adapters to use.

use std::sync::LazyLock;

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveTime, TimeDelta, TimeZone, Utc};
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

/// How far apart two notices can put the same reset. One that says how long to
/// wait is a few seconds off.
pub const SAME_RESET: TimeDelta = TimeDelta::minutes(2);

#[derive(Clone, Debug, PartialEq)]
pub enum Resets {
    At(DateTime<Utc>),
    /// This long after it was said: "Resets in 1h33m53s".
    In(TimeDelta),
    /// In the provider's words: `said` is "resets 9pm (Asia/Karachi)" and
    /// `time` is "9pm (Asia/Karachi)". Which day that is depends on when it
    /// was said (`Resets::instant`).
    Said { said: String, time: String },
}

impl Resets {
    /// The time alone, as the user reads it.
    pub fn time(&self) -> String {
        match self {
            Self::At(at) => at.with_timezone(&Local).format("%b %-d, %-I:%M %p").to_string(),
            Self::In(_) => self.clone().said_at(Utc::now()).time(),
            Self::Said { time, .. } => time.clone(),
        }
    }

    /// When it is, if it was said at `at`. `None` is words that name no time.
    fn instant(&self, at: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match self {
            Self::At(known) => Some(*known),
            Self::In(wait) => Some(at + *wait),
            Self::Said { said, .. } => instant_in(said, at, &Local),
        }
    }

    fn said_at(self, at: DateTime<Utc>) -> Self {
        self.instant(at).map_or(self, Self::At)
    }
}

impl Failure {
    pub fn new(kind: Kind, text: impl Into<String>) -> Self {
        Self { id: None, kind, severity: Severity::Error, text: text.into(), resets: None, window: None, action: None }
    }

    pub fn blocking(self) -> Self {
        Self { severity: Severity::Blocking, ..self }
    }

    /// The same failure, read from a record of what was said at `at`.
    pub fn said_at(self, at: DateTime<Utc>) -> Self {
        Self { resets: self.resets.map(|resets| resets.said_at(at)), ..self }
    }

    /// The account has nothing left to run on: its limit is reached, or its
    /// money is spent.
    pub fn is_used_up(&self) -> bool {
        matches!(self.kind, Kind::Limit | Kind::Balance)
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

    /// The signal the chat's record keeps and the screens draw, for a failure
    /// said just now.
    pub fn signal(&self) -> Value {
        self.signal_said(Some(Utc::now()))
    }

    /// The signal of a failure said at `at`. Every provider's reset becomes an
    /// instant here, so every notice says it the same way. The provider's own
    /// words are kept beside it, and stand alone when they name no time or when
    /// nothing says when they were written.
    pub fn signal_said(&self, at: Option<DateTime<Utc>>) -> Value {
        let kind = self.kind.word();
        let id = self.id.clone().unwrap_or_else(|| match self.kind {
            Kind::Limit => "usage:session".into(),
            _ => format!("condition:{kind}"),
        });
        let retry_at = match (&self.resets, at) {
            (Some(Resets::At(known)), _) => Some(*known),
            (Some(resets), Some(at)) => resets.instant(at),
            _ => None,
        }
        .map(|at| at.to_rfc3339());
        let resets = match &self.resets {
            Some(Resets::Said { said, .. }) => Some(said),
            _ => None,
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

static ZONE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(\s*([A-Za-z_]+(?:/[A-Za-z0-9_+\-]+)+|UTC)\s*\)").unwrap());
static CLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(\d{1,2})(?::(\d{2}))?\s*([ap])\.?m\b\.?").unwrap());
static DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.?\s+(\d{1,2})(?:st|nd|rd|th)?\b(?:,?\s+(\d{4})\b)?",
    )
    .unwrap()
});

/// The instant a provider's words name, said at `noticed`: a clock of twelve
/// hours, with a date and a zone where they are named. A bare time is the next
/// one after it was said. `local` is the zone of a time that names none, which
/// is this machine's: the zone the agent's program wrote it in.
pub fn instant_in(words: &str, noticed: DateTime<Utc>, local: &impl TimeZone) -> Option<DateTime<Utc>> {
    let lifts = match ZONE.captures(words).and_then(|zone| zone[1].parse::<chrono_tz::Tz>().ok()) {
        Some(zone) => resolve(words, noticed, &zone),
        None => resolve(words, noticed, local),
    }?;
    // A reset before the notice that named it is a misreading, and acting on
    // it would resume the chat straight back into its limit.
    (lifts > noticed).then_some(lifts)
}

fn resolve<Z: TimeZone>(words: &str, noticed: DateTime<Utc>, zone: &Z) -> Option<DateTime<Utc>> {
    let clock = CLOCK.captures(words)?;
    let hour: u32 = clock[1].parse().ok()?;
    let minute: u32 = clock.get(2).map_or(Some(0), |m| m.as_str().parse().ok())?;
    if !(1..=12).contains(&hour) {
        return None;
    }
    let pm = clock[3].eq_ignore_ascii_case("p");
    let time = NaiveTime::from_hms_opt(hour % 12 + if pm { 12 } else { 0 }, minute, 0)?;
    let there = noticed.with_timezone(zone);
    let at = |date: NaiveDate| zone.from_local_datetime(&date.and_time(time)).earliest().map(|at| at.to_utc());
    match DAY.captures(words) {
        Some(day) => {
            let month = MONTHS.iter().position(|m| day[1].eq_ignore_ascii_case(m))? as u32 + 1;
            let date: u32 = day[2].parse().ok()?;
            match day.get(3) {
                Some(year) => at(NaiveDate::from_ymd_opt(year.as_str().parse().ok()?, month, date)?),
                // Without a year, the next such day: a reset in January
                // named in December is next year's.
                None => {
                    let this_year = at(NaiveDate::from_ymd_opt(there.year(), month, date)?)?;
                    if this_year > noticed {
                        Some(this_year)
                    } else {
                        at(NaiveDate::from_ymd_opt(there.year() + 1, month, date)?)
                    }
                }
            }
        }
        None => {
            let today = at(there.date_naive())?;
            if today > noticed {
                Some(today)
            } else {
                at(there.date_naive().succ_opt()?)
            }
        }
    }
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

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
    Regex::new(r"(?i)\b(?:hit|reached)\s+(?:your|the)\s+((?:[\w.'’-]+\s+){0,3})limits?\b").unwrap()
});

/// A quota or a spend cap that is used up. A full disk has a quota too.
static QUOTA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bquota (?:limit )?(?:reached|exceeded|exhausted)\b|\bexhausted your (?:quota|capacity)\b|\bhit your spend cap\b").unwrap()
});

/// "in 1h33m53s", "in 3 days and 2 hours".
static WAIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bin\s+((?:\d+\s*[a-z]+[\s,]*(?:and\s+)?)+)").unwrap());
static AMOUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+)\s*([a-z]+)").unwrap());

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
    let used_up = QUOTA.is_match(&flat) && !lower.contains("disk quota");
    let kind = if has_any(&lower, &["usage limit"]) || window.is_some() || used_up {
        Kind::Limit
    } else if has_any(&lower, &["out of credits", "out of usage credits", "credit balance is too low", "credits balance is too low"]) {
        Kind::Balance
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
pub const RESETS: &[&str] = &["resets", "try again at", "try again in"];

/// The time a limit resets, in the provider's words. What follows a `·` is
/// another sentence.
fn reset_time(flat: &str, openings: &[&str]) -> Option<Resets> {
    let (at, opening) = openings.iter().filter_map(|opening| Some((found(flat, opening)?, opening))).min()?;
    let said = flat[at..].split('·').next().unwrap_or_default().trim().trim_end_matches('.').trim();
    if let Some(wait) = wait(said) {
        return Some(Resets::In(wait));
    }
    let time = said[opening.len()..].trim();
    (!time.is_empty()).then(|| Resets::Said { said: said.into(), time: time.into() })
}

/// How long the words say to wait. None for a unit that is not known.
fn wait(said: &str) -> Option<TimeDelta> {
    let amounts = WAIT.captures(said)?[1].to_ascii_lowercase();
    AMOUNT.captures_iter(&amounts).try_fold(TimeDelta::zero(), |sum, amount| {
        let count = amount[1].parse().ok()?;
        let more = match &amount[2] {
            "d" | "day" | "days" => TimeDelta::try_days(count),
            "h" | "hr" | "hrs" | "hour" | "hours" => TimeDelta::try_hours(count),
            "m" | "min" | "mins" | "minute" | "minutes" => TimeDelta::try_minutes(count),
            "s" | "sec" | "secs" | "second" | "seconds" => TimeDelta::try_seconds(count),
            _ => None,
        }?;
        sum.checked_add(&more)
    })
}

/// Where an ASCII needle starts, in any case. Over bytes and not over a
/// lowercase copy, whose characters can have other lengths.
fn found(haystack: &str, needle: &str) -> Option<usize> {
    let (bytes, needle) = (haystack.as_bytes(), needle.as_bytes());
    (0..=bytes.len().checked_sub(needle.len())?)
        .find(|&at| haystack.is_char_boundary(at) && bytes[at..at + needle.len()].eq_ignore_ascii_case(needle))
}

/// An answer that is only the provider's sentence about a limit: it begins
/// with one of `openings` and is short. Work the agent does by itself while its
/// account is at a limit ends on that sentence and not on an error.
///
/// Narrow on purpose: an answer that only talks about a limit is an answer.
pub fn opens_with(answer: &str, openings: &[&str]) -> Option<String> {
    let answer = answer.trim().replace('\u{2019}', "'");
    let opens = openings.iter().any(|opening| answer.get(..opening.len()).is_some_and(|start| start.eq_ignore_ascii_case(opening)));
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
        (Some(Kind::RateLimit), Some(used_up @ (Kind::Limit | Kind::Balance))) => used_up,
        (stated, read) => stated.or(read).unwrap_or(Kind::Other),
    };
    let severity = match failure["severity"].as_str() {
        Some("warning") => Severity::Warning,
        Some("info") => Severity::Info,
        Some("blocking") => Severity::Blocking,
        _ if matches!(kind, Kind::Limit | Kind::Balance) => Severity::Blocking,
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
    fn a_used_up_quota_is_a_usage_limit_and_spent_credits_are_a_balance() {
        for (said, kind) in [
            ("Individual quota reached. Please upgrade your subscription.", "usage_limit"),
            ("Quota exceeded. Check your plan and billing details.", "usage_limit"),
            ("You hit your spend cap set in your workspace.", "usage_limit"),
            ("You've hit your channel's monthly spend limit.", "usage_limit"),
            ("Your workspace is out of credits. Add credits to continue.", "insufficient_balance"),
            ("Credit balance is too low", "insufficient_balance"),
        ] {
            let signal = signal(said);
            assert_eq!((&signal["kind"], &signal["severity"]), (&json!(kind), &json!("blocking")), "{said}");
        }
        assert_eq!(in_words("write failed: Disk quota exceeded", RESETS), None);
    }

    /// However a provider words the same reset, the notice holds one instant.
    #[test]
    fn every_wording_of_a_reset_is_the_same_instant() {
        let said = "2026-12-31T08:55:31Z".parse::<DateTime<Utc>>().unwrap();
        for text in [
            "You've hit your usage limit · resets 3:29pm (Asia/Karachi)",
            "You've hit your usage limit · resets Dec 31, 3:29pm (Asia/Karachi)",
            "You've hit your usage limit, try again at Dec 31st, 2026 10:29 AM (UTC)",
            "Individual quota reached. Resets in 1h33m29s.",
        ] {
            let signal = in_words(text, RESETS).unwrap().signal_said(Some(said));
            assert_eq!((&signal["kind"], &signal["retryAt"]), (&json!("usage_limit"), &json!("2026-12-31T10:29:00+00:00")), "{text}");
        }
        // Nothing says when it was written, so its day is not known.
        let undated = in_words("You've hit your usage limit · resets 9pm", RESETS).unwrap().signal_said(None);
        assert_eq!((&undated["retryAt"], &undated["resets"]), (&Value::Null, &json!("resets 9pm")));
    }

    /// A wait counts from when it was said, so the notice keeps the instant.
    #[test]
    fn a_wait_becomes_the_instant_it_ends() {
        let said = "2026-12-31T08:55:31Z".parse::<DateTime<Utc>>().unwrap();
        let ends = |text: &str| in_words(text, RESETS).unwrap().said_at(said).signal()["retryAt"].as_str().map(str::to_string);
        assert_eq!(ends("Quota reached. Resets in 1h33m53s.").as_deref(), Some("2026-12-31T10:29:24+00:00"));
        assert_eq!(ends("Usage limit reached, try again in 3 days and 2 hours.").as_deref(), Some("2027-01-03T10:55:31+00:00"));
        assert_eq!(ends("Usage limit reached. Resets in 2 moons."), None);
        assert_eq!(ends("Usage limit reached. Resets in 99999999999999999 days."), None);
        assert!(signal("Quota reached. Resets in 59m31s.")["retryAt"].is_string());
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

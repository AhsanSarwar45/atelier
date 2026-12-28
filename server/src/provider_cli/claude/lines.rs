//! The lines Claude's program writes into a chat in somebody else's name, and
//! the notes an older build of Atelier stored for it.
//!
//! The program states a usage limit or an expired login as an ordinary answer,
//! and puts an interrupt, a pasted image or a subagent's report in a message
//! of the user's. The words are the only mark they have, so they are read
//! here, by their shape.

use std::borrow::Cow;

use serde_json::{json, Value};

use crate::provider_cli::lines::{Audience, Family, Line, Message, Rank};
use Audience::{Machine, You};
use Family::{Background, Breathing, Failed, Memory, Stopped, Waiting};

/// What a kind of line is, as a note and as a detail.
struct Kind {
    name: &'static str,
    label: Option<&'static str>,
    note: (Family, Audience),
    detail: (Family, Audience),
}

const fn kind(name: &'static str, label: Option<&'static str>, family: Family, audience: Audience) -> Kind {
    Kind { name, label, note: (family, audience), detail: (family, audience) }
}

const fn by_rank(name: &'static str, label: Option<&'static str>, note: (Family, Audience), detail: (Family, Audience)) -> Kind {
    Kind { name, label, note, detail }
}

const QUIET: (Family, Audience) = (Breathing, Machine);

/// `kit/…` is a sentence of the program in an answer and `user/…` one in a
/// message of the user's. The rest were messages of the SDK, which the driver
/// before ACP stored as notes.
const KINDS: &[Kind] = &[
    kind("kit/limit_reached", None, Stopped, You),
    kind("kit/org_blocked", None, Stopped, You),
    kind("kit/signed_out", None, Stopped, You),
    kind("kit/service_failed", None, Failed, You),
    kind("kit/paying_differently", None, Background, You),
    kind("kit/limit_near", None, Breathing, Machine),
    kind("kit/no_answer_wanted", None, Breathing, Machine),
    kind("user/synthetic", Some("Interrupts"), Stopped, You),
    kind("user/pasted_image", Some("Images you pasted"), Breathing, Machine),
    kind("user/command_output", Some("Command output"), Breathing, Machine),
    kind("user/fork_brief", Some("Fork briefs"), Background, Machine),
    kind("user/note", Some("System notes"), Breathing, Machine),
    kind("system/worker_shutting_down", Some("Worker shutdown"), Stopped, You),
    kind("conversation_reset", Some("Conversation reset"), Stopped, You),
    kind("result", Some("Turn results"), Failed, You),
    kind("system/permission_denied", Some("Denied permissions"), Failed, You),
    kind("system/model_refusal_no_fallback", Some("Model refusals"), Failed, You),
    kind("system/model_refusal_fallback", Some("Model refusals"), Failed, You),
    kind("system/mirror_error", Some("Mirror errors"), Failed, Machine),
    by_rank("system/hook_response", Some("Hook responses"), (Failed, Machine), QUIET),
    by_rank("auth_status", Some("Signing in"), (Failed, You), QUIET),
    by_rank("system/plugin_install", Some("Plugins"), (Failed, Machine), QUIET),
    kind("system/api_retry", Some("Retries"), Waiting, You),
    by_rank("rate_limit_event", Some("Your usage limit"), (Background, You), (Background, Machine)),
    kind("system/compact_boundary", Some("Compactions"), Memory, You),
    kind("system/memory_recall", Some("Memory recalled"), Memory, Machine),
    by_rank("system/status", Some("Status updates"), (Memory, You), QUIET),
    kind("system/task_started", Some("Subagents started"), Background, Machine),
    by_rank("system/task_notification", Some("Subagent results"), (Failed, You), (Background, Machine)),
    kind("system/task_updated", None, Breathing, Machine),
    kind("system/task_progress", None, Breathing, Machine),
    kind("system/background_tasks_changed", None, Breathing, Machine),
    by_rank("system/informational", Some("Notices"), (Background, Machine), QUIET),
    by_rank("system/notification", Some("Notices"), (Background, Machine), QUIET),
    kind("mode", Some("Mode changes"), Background, You),
    kind("model", Some("Model changes"), Background, You),
    kind("system/hook_started", Some("Hooks starting"), Breathing, Machine),
    kind("system/hook_progress", Some("Hook progress"), Breathing, Machine),
    kind("tool_use_summary", Some("Command summaries"), Breathing, Machine),
    kind("system/control_request_progress", None, Breathing, Machine),
    kind("system/elicitation_complete", None, Breathing, Machine),
    by_rank("system/session_state_changed", None, (Waiting, You), QUIET),
    by_rank("system/files_persisted", None, (Failed, You), QUIET),
    by_rank("active_goal", None, (Stopped, You), QUIET),
    kind("autocompact_state", None, Memory, Machine),
    by_rank("system/post_turn_summary", None, (Waiting, You), QUIET),
    kind("system/task_summary", None, Breathing, Machine),
];

fn known(name: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|kind| kind.name == name)
}

fn line(name: &'static str, rank: Rank, text: impl Into<String>, body: Option<String>) -> Line {
    let kind = known(name).expect("every kind this file names is in KINDS");
    let (family, audience) = if rank == Rank::Detail { kind.detail } else { kind.note };
    Line { kind: name.into(), label: kind.label, family, audience, rank, text: text.into(), body, signal: None }
}

/// What a message comes to: its text, and whose words it is once it is over.
pub fn message<'a>(role: &str, text: &'a str, over: bool) -> Message<'a> {
    let said = text.trim();
    let read = if role == "user" { in_the_users_name(said) } else { in_an_answer(said).map(Read::Program) };
    match read {
        Some(Read::User(words)) => Message { text: Cow::Owned(words), ..Message::plain("") },
        Some(Read::Program(line)) if over => Message { machine: Some(line), ..Message::plain(text) },
        _ => Message::plain(text),
    }
}

/// How the program opens each sentence it writes as an answer.
const SENTENCES: &[(&str, &[&str])] = &[
    (
        "kit/limit_reached",
        &[
            "You've hit your",
            "You've reached your",
            "You're out of usage credits",
            "Your org is out of usage · add funds to continue",
            "Your org is out of usage · contact your admin",
            "Your seat type doesn't include usage credits",
            "Your seat type doesn't include usage",
            "Your usage allocation has been disabled by your admin",
            "Your group's usage limit is set to $0",
            "Fable 5 requires usage credits",
            "You're out of extra usage",
            "Your seat type doesn't include extra usage",
        ],
    ),
    ("kit/org_blocked", &["This service is disabled for your org"]),
    ("kit/limit_near", &["You've used", "You're close to"]),
    (
        "kit/paying_differently",
        &[
            "You're now using usage credits",
            "You're now using your usage allocation",
            "Now using your usage allocation",
            "Now using usage credits",
            "You're now using extra usage",
            "Now using extra usage",
        ],
    ),
    // Said when a login expires under a running chat (bw-lep5.1).
    ("kit/signed_out", &["Failed to authenticate", "OAuth session expired", "OAuth token has expired"]),
    ("kit/service_failed", &["API Error"]),
    ("kit/no_answer_wanted", &["No response requested."]),
];

/// The program's own sentences are one line and short. An answer that opens
/// with the same words goes on.
const SENTENCE_AT_MOST: usize = 240;

fn in_an_answer(said: &str) -> Option<Line> {
    if said.contains('\n') || said.chars().count() > SENTENCE_AT_MOST {
        return None;
    }
    let (kind, _) = SENTENCES.iter().find(|(_, opens)| opens.iter().any(|open| said.starts_with(open)))?;
    let signal = match *kind {
        "kit/limit_reached" => Some("usage_limit"),
        "kit/org_blocked" => Some("authorization"),
        "kit/signed_out" => Some("authentication"),
        _ => None,
    };
    Some(Line { signal, ..line(kind, Rank::Note, said, None) })
}

enum Read {
    /// The user's own words, out of the wrapper the program put round them.
    User(String),
    Program(Line),
}

fn in_the_users_name(said: &str) -> Option<Read> {
    let program = |kind, rank, text: String, body: Option<&str>| Some(Read::Program(line(kind, rank, text, body.map(str::to_string))));
    if said.starts_with("[SYSTEM NOTIFICATION - NOT USER INPUT]") {
        let (rank, ended) = match inside(said, "status") {
            "failed" => (Rank::Note, "failed"),
            "stopped" => (Rank::Detail, "was stopped"),
            "completed" | "" => (Rank::Detail, "finished"),
            _ => (Rank::Detail, "completed"),
        };
        let text = match inside(said, "summary") {
            "" => format!("A subagent {ended}."),
            summary if summary.ends_with(['.', '!', '?', ':']) => summary.to_string(),
            summary => format!("{summary}."),
        };
        return program("system/task_notification", rank, text, Some(said));
    }
    if said.starts_with("[Image: ") {
        return program("user/pasted_image", Rank::Detail, "You pasted an image.".into(), Some(said));
    }
    if said.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')).is_some_and(|inner| !inner.is_empty() && !inner.contains(['\n', ']'])) {
        let text = match said {
            "[Request interrupted by user]" => "You stopped this run.",
            "[Request interrupted by user for tool use]" => "Interrupted while a tool was running.",
            marker => marker,
        };
        return program("user/synthetic", Rank::Note, text.into(), None);
    }
    if said.starts_with("<command-name>") {
        let words = [inside(said, "command-name"), inside(said, "command-args")];
        let words = words.into_iter().filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
        return (!words.is_empty()).then_some(Read::User(words));
    }
    if said.starts_with("<local-command-stdout>") {
        let printed = without_colours(inside(said, "local-command-stdout"));
        let printed = printed.trim();
        return match printed.lines().next() {
            Some(first) => program("user/command_output", Rank::Detail, format!("Command output: {first}"), Some(printed)),
            None => program("user/command_output", Rank::Detail, "No output.".into(), None),
        };
    }
    if said.starts_with("<fork-boilerplate>") {
        return match directive(said) {
            Some(asked) => Some(Read::User(asked.into())),
            None => program("user/fork_brief", Rank::Detail, "This chat was handed to a worker to continue.".into(), Some(said)),
        };
    }
    if let Some(sent) = said.strip_prefix("The user sent a new message while you were working:\n") {
        let words = sent.split_once("\nThis is how ").map_or(sent, |(words, _)| words).trim();
        return (!words.is_empty()).then(|| Read::User(words.into()));
    }
    let tag = lone_tag(said)?;
    program("user/note", Rank::Detail, format!("The chat wrote a note of its own here: {}.", in_words(tag)), Some(said))
}

/// The text between the first `<tag>` and its end, empty when there is none.
fn inside<'a>(text: &'a str, tag: &str) -> &'a str {
    text.split_once(&format!("<{tag}>"))
        .and_then(|(_, rest)| rest.split_once(&format!("</{tag}>")))
        .map_or("", |(words, _)| words.trim())
}

/// What the user asked a worker for, at the end of its briefing.
fn directive(brief: &str) -> Option<&str> {
    const MARK: &str = "Your directive:";
    brief.match_indices(MARK).find_map(|(at, _)| {
        let before = &brief[..at];
        let asked = brief[at + MARK.len()..].trim();
        (before[before.trim_end().len()..].contains('\n') && !asked.is_empty()).then_some(asked)
    })
}

/// The name of the tag that holds the whole text.
fn lone_tag(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('<')?;
    let name = &rest[..rest.find(|letter: char| !(letter.is_ascii_alphanumeric() || matches!(letter, '-' | '_')))?];
    let opened = rest[name.len()..].starts_with('>') || (rest[name.len()..].starts_with(char::is_whitespace) && rest.contains('>'));
    (opened && name.starts_with(|letter: char| letter.is_ascii_lowercase()) && text.ends_with(&format!("</{name}>"))).then_some(name)
}

fn without_colours(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("\u{1b}[") {
        plain.push_str(&rest[..at]);
        let code = &rest[at + 2..];
        let end = code.find(|letter: char| !(letter.is_ascii_digit() || letter == ';')).unwrap_or(code.len());
        rest = code[end..].strip_prefix(|letter: char| letter.is_ascii_alphabetic()).unwrap_or(&code[end..]);
    }
    plain + rest
}

/// A word of the program's as words of a sentence.
fn in_words(wire: &str) -> String {
    let mut words = String::new();
    let mut last = ' ';
    for letter in wire.chars() {
        if letter.is_ascii_uppercase() && (last.is_ascii_lowercase() || last.is_ascii_digit()) {
            words.push(' ');
        }
        words.push(if matches!(letter, '-' | '_') { ' ' } else { letter.to_ascii_lowercase() });
        last = letter;
    }
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Give a note an older build stored its family, its audience and today's
/// words.
pub fn stored_note(row: &mut Value) {
    if !row["family"].is_null() {
        return;
    }
    let name = row["noteKind"].as_str().unwrap_or_default().to_string();
    let Some(kind) = known(&name) else { return };
    let (family, audience) = if Rank::of(row) == Rank::Detail { kind.detail } else { kind.note };
    let text = row["text"].as_str().unwrap_or_default().to_string();
    row["family"] = json!(family);
    if row["audience"].is_null() {
        // A window that turned work away is the user's to know. The rest of
        // these lines only report one.
        let turned_away = text.split(|letter: char| !(letter.is_alphanumeric() || letter == '_')).any(|word| word == "rejected");
        row["audience"] = json!(match name.as_str() {
            "rate_limit_event" if turned_away => You,
            "rate_limit_event" => Machine,
            _ => audience,
        });
    }
    if let Some(label) = kind.label {
        row["label"] = json!(label);
    }
    if let Some(said) = said_today(&name, &text) {
        row["text"] = json!(said);
    }
}

/// A stored line in today's words, or none when it needs no others.
fn said_today(kind: &str, text: &str) -> Option<String> {
    if text == kind {
        return Some(
            match kind {
                "rate_limit_event" => "Your usage limit changed.",
                "system/background_tasks_changed" => "The list of background jobs changed.",
                "system/task_updated" => "Something changed about a subagent.",
                _ => return None,
            }
            .into(),
        );
    }
    match kind {
        "mode" => {
            let mode = word(text.strip_prefix("Permission mode is now ")?.strip_suffix('.')?)?;
            let allows = match mode {
                "default" => "ask before anything risky".into(),
                "acceptEdits" => "auto-approve file edits".into(),
                "plan" => "plan without making changes".into(),
                "dontAsk" => "deny any tool that is not pre-approved".into(),
                "auto" => "let a classifier approve or deny each tool call".into(),
                "bypassPermissions" => "bypass all permission checks".into(),
                other => in_words(other),
            };
            Some(format!("This chat will now {allows}."))
        }
        "rate_limit_event" => {
            let (window, rest) = text.strip_prefix("Usage limit: the ")?.split_once(" window is ")?;
            let (state, back) = rest.split_once(" until ").map_or((rest, None), |(state, back)| (state, Some(back)));
            let (said, turned_away) = match state {
                "open" | "allowed" | "overage_low" | "overage_blocked" => ("is fine", false),
                "allowed_warning" => ("is running low", false),
                "rejected" => ("has run out", true),
                "credits_required" => ("has run out. Buy credits to continue.", true),
                _ => return None,
            };
            let window = if window == "seven-day" { "weekly" } else { window };
            let back = match back {
                None => ".".into(),
                Some(back) if turned_away => format!(" — nothing more runs until {back}."),
                Some(back) => format!(" (it renews at {back})."),
            };
            Some(format!("Your {window} usage limit {said}{back}"))
        }
        "system/hook_started" | "system/hook_progress" => {
            let (name, moment) = text.strip_prefix("Hook ")?.strip_suffix(')')?.split_once(" (")?;
            let when = hook_moment(word(moment)?).map(|when| format!(", {when}")).unwrap_or_default();
            Some(format!("Your {} rule is running{when}.", rule(word_of(name)?)))
        }
        "system/hook_response" => {
            let ran = text.strip_prefix("Hook ")?;
            if let Some(name) = ran.strip_suffix(" ran").and_then(word_of) {
                return Some(format!("Your {} rule ran.", rule(name)));
            }
            let (name, trouble) = ran.split_once(" error: ")?;
            Some(format!("Your {} rule could not run: {trouble}.", rule(word_of(name)?)))
        }
        _ => None,
    }
}

/// The text when it is one word of the program's.
fn word(text: &str) -> Option<&str> {
    (!text.is_empty() && text.chars().all(|letter| letter.is_alphanumeric() || letter == '_')).then_some(text)
}

fn word_of(name: &str) -> Option<&str> {
    (!name.is_empty() && !name.contains(char::is_whitespace)).then_some(name)
}

/// What a hook is for, out of `<moment>:<matcher>`.
fn rule(name: &str) -> &str {
    let mut parts = name.split(':');
    let rule = if parts.next().is_some_and(|moment| hook_moment(moment).is_some()) { parts.next().unwrap_or_default() } else { name };
    if rule.is_empty() { "own" } else { rule }
}

fn hook_moment(name: &str) -> Option<&'static str> {
    Some(match name {
        "PreToolUse" => "before a tool runs",
        "PostToolUse" => "after a tool ran",
        "PostToolUseFailure" => "after a tool failed",
        "PostToolBatch" => "after a batch of tools ran",
        "Notification" => "on notification",
        "UserPromptSubmit" => "when you send a message",
        "UserPromptExpansion" => "while your message is being expanded",
        "SessionStart" => "when the chat opens",
        "SessionEnd" => "when the chat closes",
        "Stop" => "when the turn ends",
        "StopFailure" => "on turn failure",
        "SubagentStart" => "when a subagent starts",
        "SubagentStop" => "when a subagent ends",
        "PreCompact" => "before the chat is compacted",
        "PostCompact" => "after the chat was compacted",
        "PermissionRequest" => "when something asks permission",
        "PermissionDenied" => "on permission denied",
        "Setup" => "at setup",
        "TeammateIdle" => "when a teammate goes idle",
        "TaskCreated" => "when a task is created",
        "TaskCompleted" => "when a task finishes",
        "Elicitation" => "when an MCP server asks for input",
        "ElicitationResult" => "when you answer an MCP server",
        "ConfigChange" => "when a setting changes",
        "WorktreeCreate" => "on worktree created",
        "WorktreeRemove" => "when a working copy is removed",
        "InstructionsLoaded" => "when instructions are loaded",
        "CwdChanged" => "on working directory change",
        "FileChanged" => "when a file changes",
        "DirectoryAdded" => "when a folder is added",
        "MessageDisplay" => "on message display",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kind, the family and the words a message of the user's is drawn
    /// with; the kind is empty when it is the user's own.
    fn sent(text: &str) -> (String, Option<Family>, String) {
        let read = message("user", text, true);
        match read.machine {
            Some(line) => (line.kind.into(), Some(line.family), line.text),
            None => (String::new(), None, read.text.into()),
        }
    }

    fn report(status: &str, summary: &str) -> String {
        format!("[SYSTEM NOTIFICATION - NOT USER INPUT]\n\n<status>{status}</status>\n{summary}")
    }

    #[test]
    fn a_subagents_report_says_what_it_said_and_is_the_users_only_when_it_failed() {
        let (kind, family, text) = sent(&report("completed", "<summary>Read the file and found nothing</summary>"));
        assert_eq!((kind.as_str(), family, text.as_str()), ("system/task_notification", Some(Background), "Read the file and found nothing."));
        let (_, family, text) = sent(&report("failed", ""));
        assert_eq!((family, text.as_str()), (Some(Failed), "A subagent failed."));
        let read = message("user", &report("failed", ""), true).machine.unwrap();
        assert_eq!((read.audience, read.rank), (You, Rank::Note));
        assert!(read.body.unwrap().contains("NOT USER INPUT"));
    }

    #[test]
    fn the_programs_notes_in_the_users_name_are_not_the_users() {
        for (text, kind, says) in [
            ("[Image: 1512x982 image/png]", "user/pasted_image", "You pasted an image."),
            ("[Image: shot.png] what is wrong with this?", "user/pasted_image", "You pasted an image."),
            ("[Request interrupted by user]", "user/synthetic", "You stopped this run."),
            ("[Request interrupted by user for tool use]", "user/synthetic", "Interrupted while a tool was running."),
            ("[Something the SDK invented tomorrow]", "user/synthetic", "[Something the SDK invented tomorrow]"),
            (
                "<system-reminder>The tests are still running.</system-reminder>",
                "user/note",
                "The chat wrote a note of its own here: system reminder.",
            ),
            (
                "<local-command-stdout>\u{1b}[32mEverything is fine\u{1b}[0m\nsecond line</local-command-stdout>",
                "user/command_output",
                "Command output: Everything is fine",
            ),
            ("<local-command-stdout></local-command-stdout>", "user/command_output", "No output."),
            (
                "<fork-boilerplate>\nYou are a worker fork.\n</fork-boilerplate>",
                "user/fork_brief",
                "This chat was handed to a worker to continue.",
            ),
        ] {
            let (found, _, words) = sent(text);
            assert_eq!((found.as_str(), words.as_str()), (kind, says), "{text}");
        }
        let printed = message("user", "<local-command-stdout>\u{1b}[32mfine\u{1b}[0m\nmore</local-command-stdout>", true);
        assert_eq!(printed.machine.unwrap().body.as_deref(), Some("fine\nmore"));
    }

    #[test]
    fn a_wrapper_comes_off_the_users_own_words() {
        for (text, words) in [
            (
                "<command-name>/compact</command-name>\n<command-message>compact</command-message>\n<command-args>the chat sorting</command-args>",
                "/compact the chat sorting",
            ),
            (
                "The user sent a new message while you were working:\nstop and look at the screenshot\n\nThis is how the SDK passes on a message mid-turn, and it is not theirs.",
                "stop and look at the screenshot",
            ),
            (
                "<fork-boilerplate>\nYou are a worker fork. Execute ONE directive, then stop.\n</fork-boilerplate>\n\nYour directive: everything going well? any obstructions?",
                "everything going well? any obstructions?",
            ),
            ("do the thing", "do the thing"),
            ("see [the note] about it", "see [the note] about it"),
            ("use <em>this</em> and then stop", "use <em>this</em> and then stop"),
        ] {
            assert_eq!(sent(text), (String::new(), None, words.to_string()), "{text}");
        }
    }

    fn answer(text: &str) -> Option<Line> {
        message("assistant", text, true).machine
    }

    #[test]
    fn a_sentence_the_program_says_as_an_answer_is_its_own() {
        for (kind, opens) in SENTENCES {
            for open in *opens {
                let line = answer(&format!("{open} — and then some detail")).unwrap_or_else(|| panic!("{open}"));
                assert_eq!(line.kind, *kind, "{open}");
            }
        }
        let stopped = answer("You've hit your session limit · resets 3:50pm (Asia/Karachi)\n").unwrap();
        assert_eq!((stopped.family, stopped.audience, stopped.signal), (Stopped, You, Some("usage_limit")));
        assert_eq!(stopped.text, "You've hit your session limit · resets 3:50pm (Asia/Karachi)");
        let signed_out = answer("Failed to authenticate: OAuth session expired and could not be refreshed").unwrap();
        assert_eq!((signed_out.family, signed_out.signal), (Stopped, Some("authentication")));
        assert_eq!(answer("This service is disabled for your org").unwrap().signal, Some("authorization"));
        assert_eq!(answer("You've used 80% of your weekly limit").unwrap().audience, Machine);
        assert_eq!(answer("You're now using usage credits").unwrap().audience, You);
    }

    #[test]
    fn an_answer_that_opens_the_same_way_stays_an_answer() {
        assert_eq!(answer("You've used up most of the weekly window, so I stopped\nthe long checks and did the cheap ones first."), None);
        assert_eq!(answer(&format!("You've hit your {}", "limit ".repeat(60))), None);
        // It may still go on.
        assert_eq!(message("assistant", "You've hit your", false), Message::plain("You've hit your"));
    }

    fn note(kind: &str, rank: &str, text: &str) -> Value {
        let mut row = json!({"kind":"note","noteKind":kind,"rank":rank,"text":text,"body":null});
        stored_note(&mut row);
        row
    }

    #[test]
    fn a_stored_note_has_its_family_and_its_audience() {
        for (kind, rank, family, audience) in [
            ("system/hook_response", "note", "failed", "machine"),
            ("system/hook_response", "detail", "breathing", "machine"),
            ("system/status", "note", "memory", "you"),
            ("system/status", "detail", "breathing", "machine"),
            ("system/task_started", "detail", "background", "machine"),
            ("system/task_notification", "note", "failed", "you"),
            ("system/task_notification", "detail", "background", "machine"),
            ("user/synthetic", "note", "stopped", "you"),
            ("system/api_retry", "note", "waiting", "you"),
            ("system/compact_boundary", "note", "memory", "you"),
        ] {
            let row = note(kind, rank, "words");
            assert_eq!((&row["family"], &row["audience"], &row["text"]), (&json!(family), &json!(audience), &json!("words")), "{kind} {rank}");
        }
        assert_eq!(note("system/api_retry", "note", "words")["label"], "Retries");
        assert!(note("system/task_updated", "detail", "words").get("label").is_none());
        assert!(note("system/something_new", "note", "words")["family"].is_null());
        // What the row says of itself is kept.
        let mut row = json!({"kind":"note","noteKind":"rate_limit_event","rank":"note","text":"Your weekly usage limit has run out.","audience":"you"});
        stored_note(&mut row);
        assert_eq!(row["audience"], "you");
    }

    #[test]
    fn a_stored_usage_limit_is_the_users_only_when_it_turned_work_away() {
        assert_eq!(note("rate_limit_event", "note", "Usage limit: the seven-day window is allowed_warning until 12:00 PM")["audience"], "machine");
        assert_eq!(note("rate_limit_event", "note", "Usage limit: the five-hour window is rejected until 03:20 AM")["audience"], "you");
    }

    #[test]
    fn a_stored_line_is_said_in_todays_words() {
        for (kind, was, says) in [
            (
                "rate_limit_event",
                "Usage limit: the seven-day window is allowed_warning until 12:00 PM",
                "Your weekly usage limit is running low (it renews at 12:00 PM).",
            ),
            (
                "rate_limit_event",
                "Usage limit: the five-hour window is open until 12:10 AM",
                "Your five-hour usage limit is fine (it renews at 12:10 AM).",
            ),
            (
                "rate_limit_event",
                "Usage limit: the five-hour window is rejected until 03:20 AM",
                "Your five-hour usage limit has run out — nothing more runs until 03:20 AM.",
            ),
            (
                "rate_limit_event",
                "Usage limit: the seven-day window is credits_required until 12:00 PM",
                "Your weekly usage limit has run out. Buy credits to continue. — nothing more runs until 12:00 PM.",
            ),
            ("rate_limit_event", "rate_limit_event", "Your usage limit changed."),
            ("rate_limit_event", "Usage limit restored manually at 04:00.", "Usage limit restored manually at 04:00."),
            ("system/task_updated", "system/task_updated", "Something changed about a subagent."),
            ("mode", "Permission mode is now bypassPermissions.", "This chat will now bypass all permission checks."),
            ("mode", "Permission mode is now acceptEdits.", "This chat will now auto-approve file edits."),
            ("mode", "Permission mode is now someNewMode.", "This chat will now some new mode."),
            ("system/hook_started", "Hook SessionStart:startup (SessionStart)", "Your startup rule is running, when the chat opens."),
            ("system/hook_started", "Hook PreToolUse:Bash (PreToolUse)", "Your Bash rule is running, before a tool runs."),
            ("system/hook_started", "Hook Stop (Stop)", "Your own rule is running, when the turn ends."),
            ("system/hook_response", "Hook SessionStart:startup ran", "Your startup rule ran."),
            ("system/hook_response", "Hook PreToolUse:Bash error: no such file", "Your Bash rule could not run: no such file."),
        ] {
            assert_eq!(note(kind, "note", was)["text"], says, "{was}");
        }
    }
}

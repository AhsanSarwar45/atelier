//! The plan Codex proposes inside an answer, between two tags of its own. It
//! is shown as a plan, so it leaves the text.

use std::borrow::Cow;

use crate::provider_cli::lines::Message;

const OPEN: &str = "<proposed_plan>";
const CLOSE: &str = "</proposed_plan>";

/// What a message comes to, so far or when it is `over`. A tag with no plan
/// behind it is quoted, unless it already is, and text that may still become a
/// tag or a plan waits until it has.
pub fn message<'a>(role: &str, text: &'a str, over: bool) -> Message<'a> {
    if role != "assistant" {
        return Message::plain(text);
    }
    let written = |text: &'a str| if over { text } else { &text[..text.len() - unfinished(text)] };
    if !text.contains(OPEN) {
        return Message::plain(written(text));
    }
    let (mut shown, mut plans, mut quoted) = (String::new(), Vec::new(), false);
    let mut rest = text;
    while let Some(at) = rest.find(OPEN) {
        push(&mut shown, &rest[..at], quoted, !plans.is_empty());
        let after = &rest[at + OPEN.len()..];
        match plan(after) {
            Plan::Whole { markdown, rest: next } => {
                plans.push(markdown.to_string());
                rest = next;
            }
            Plan::Open if !over => {
                rest = "";
                break;
            }
            Plan::Open | Plan::None => {
                quoted = true;
                let mark = if rest[..at].ends_with('`') && after.starts_with('`') { "" } else { "`" };
                shown.extend([mark, OPEN, mark]);
                rest = after;
            }
        }
    }
    push(&mut shown, written(rest), quoted, !plans.is_empty());
    if over && !plans.is_empty() {
        shown.truncate(shown.trim_end().len());
    }
    plans.retain(|plan| !plan.is_empty());
    Message { text: Cow::Owned(shown), machine: None, plans }
}

fn push(shown: &mut String, text: &str, quoted: bool, after_plan: bool) {
    // A message that opens with a plan begins with the words after it.
    let text = if shown.is_empty() && after_plan { text.trim_start() } else { text };
    if !quoted {
        return shown.push_str(text);
    }
    let mut rest = text;
    while let Some(at) = rest.find(CLOSE) {
        let after = &rest[at + CLOSE.len()..];
        let mark = if rest[..at].ends_with('`') && after.starts_with('`') { "" } else { "`" };
        shown.extend([&rest[..at], mark, CLOSE, mark]);
        rest = after;
    }
    shown.push_str(rest);
}

enum Plan<'a> {
    Whole { markdown: &'a str, rest: &'a str },
    /// The tag may still open one.
    Open,
    None,
}

/// The plan after an opening tag: the lines between it and a closing tag at
/// the start of a line.
fn plan(after: &str) -> Plan<'_> {
    let line = after.trim_start_matches([' ', '\t']);
    let line = line.strip_prefix('\r').unwrap_or(line);
    let Some(body) = line.strip_prefix('\n') else {
        return if line.is_empty() { Plan::Open } else { Plan::None };
    };
    match body.split_once(&format!("\n{CLOSE}")) {
        Some((markdown, rest)) => Plan::Whole { markdown: markdown.trim(), rest },
        None => Plan::Open,
    }
}

/// How much of the end may be the start of a tag, or a whole one whose quote
/// may still end.
fn unfinished(text: &str) -> usize {
    (1..=CLOSE.len())
        .rev()
        .find(|&length| [OPEN, CLOSE].iter().any(|tag| length <= tag.len() && text.ends_with(&tag[..length])))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over(text: &str) -> (String, Vec<String>) {
        let read = message("assistant", text, true);
        (read.text.into(), read.plans)
    }

    #[test]
    fn a_plan_leaves_the_text_around_it() {
        let text = "Before\n\n<proposed_plan>\n# Build it\n\n- Safely\n</proposed_plan>\n\nAfter";
        assert_eq!(over(text), ("Before\n\n\n\nAfter".into(), vec!["# Build it\n\n- Safely".into()]));
        assert_eq!(over("<proposed_plan> \r\n# One\r\n</proposed_plan>\r\nThen."), ("Then.".into(), vec!["# One".into()]));
        assert_eq!(over("<proposed_plan>\n# One\n</proposed_plan>"), (String::new(), vec!["# One".into()]));
    }

    #[test]
    fn a_tag_with_no_plan_behind_it_is_quoted() {
        assert_eq!(over("<proposed_plan>\n# Still visible"), ("`<proposed_plan>`\n# Still visible".into(), vec![]));
        assert_eq!(
            over("The <proposed_plan> tag ends with </proposed_plan>."),
            ("The `<proposed_plan>` tag ends with `</proposed_plan>`.".into(), vec![])
        );
        assert_eq!(over("  Two words\n"), ("  Two words\n".into(), vec![]));
        let quoted = "The `<proposed_plan>` tag ends with `</proposed_plan>`.";
        assert_eq!(over(quoted), (quoted.into(), vec![]));
    }

    #[test]
    fn what_was_shown_while_it_was_written_stays() {
        for text in [
            "Before\n\n<proposed_plan>\n# Build it\n\n- Safely\n</proposed_plan>\n\nAfter",
            "<proposed_plan>\n# One\n</proposed_plan>\n\nThen a <b> and a <proposed_plan> tag, and </proposed_plan>.",
            "a < b, and <proposed_plan>\nnever closed",
            "The `<proposed_plan>` tag ends with `</proposed_plan>`, or </proposed_plan>",
        ] {
            let mut shown = String::new();
            for (end, _) in text.char_indices().skip(1).chain([(text.len(), ' ')]) {
                let now = message("assistant", &text[..end], false).text.into_owned();
                assert!(now.starts_with(&shown), "{now:?} after {shown:?}");
                shown = now;
                assert!(!shown.contains("# Build it") && !shown.contains("# One"), "{shown:?}");
            }
            assert!(over(text).0.starts_with(shown.trim_end()), "{:?} after {shown:?}", over(text).0);
        }
    }

    #[test]
    fn the_users_own_tags_are_left() {
        assert_eq!(message("user", "<proposed_plan>\nx\n</proposed_plan>", true), Message::plain("<proposed_plan>\nx\n</proposed_plan>"));
    }
}

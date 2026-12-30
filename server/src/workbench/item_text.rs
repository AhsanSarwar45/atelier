//! One item of a chat as plain text: what a link to it gives the agent
//! (`@chat:<chat>#<item>`), and what `atelier tool chat read CHAT --message ITEM`
//! prints.
//!
//! An item is named by the key it is stored under, `<kind>:<id>`, and a message
//! by its id alone (`src/workbench/item-links.ts` writes them).

use serde_json::Value;

/// How the card a call presented is named: the call's id, then this.
const PRESENTED: &str = ":presented";

/// The kinds that are not a message, and what each is called.
const NOUNS: [(&str, &str); 8] = [
    ("tool", "tool call"),
    ("thinking", "thinking"),
    ("ask", "permission request"),
    ("question", "question"),
    ("plan", "plan"),
    ("note", "notice"),
    ("notice", "notice"),
    ("provider_message", "notice"),
];

/// What a link's id names.
#[derive(Debug, PartialEq, Eq)]
pub enum Named<'a> {
    /// A message, by its id.
    Message(&'a str),
    /// The card a call presented, by the call's id.
    Presented(&'a str),
    /// Any other item: what its kind is called, its key and its id.
    Other { noun: &'static str, key: &'a str, id: &'a str },
}

pub fn named(link: &str) -> Named<'_> {
    if let Some((kind, id)) = link.split_once(':') {
        if let Some((_, noun)) = NOUNS.iter().find(|(known, _)| *known == kind) {
            return Named::Other { noun, key: link, id };
        }
    }
    match link.strip_suffix(PRESENTED) {
        Some(call) => Named::Presented(call),
        None => Named::Message(link),
    }
}

/// Text collected in paragraphs, leaving out the empty ones.
#[derive(Default)]
struct Paragraphs(Vec<String>);

impl Paragraphs {
    fn add(&mut self, label: &str, text: &str) {
        let text = text.trim();
        if !text.is_empty() {
            self.0.push(if label.is_empty() { text.to_string() } else { format!("{label}: {text}") });
        }
    }

    /// Something that can run to many lines, under its label.
    fn block(&mut self, label: &str, text: &str) {
        let text = text.trim_end();
        if !text.trim().is_empty() {
            self.0.push(format!("{label}:\n{text}"));
        }
    }

    fn done(self) -> String {
        self.0.join("\n\n")
    }
}

fn str_of<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field].as_str().unwrap_or_default()
}

fn list<'a>(value: &'a Value, field: &str) -> &'a [Value] {
    value[field].as_array().map(Vec::as_slice).unwrap_or_default()
}

/// A value as it reads: a string as it is, anything else as JSON.
fn plain(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Object(fields) if fields.is_empty() => String::new(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

/// What the images of an item show, by the text that stands in for each.
fn images(item: &Value, into: &mut Paragraphs) {
    for image in list(item, "images") {
        let alt = str_of(image, "alt").trim();
        into.add("", &if alt.is_empty() { "[Image]".to_string() } else { format!("[Image: {alt}]") });
    }
}

/// A message's words, and what its images show.
pub fn message(words: &str, item: &Value) -> String {
    let mut text = Paragraphs::default();
    text.add("", words);
    images(item, &mut text);
    text.done()
}

/// The cards a call presented, as the JSON each is drawn from.
pub fn presented(call: &Value) -> Option<String> {
    let cards = list(call, "presented");
    (!cards.is_empty()).then(|| cards.iter().map(plain).collect::<Vec<_>>().join("\n\n"))
}

/// Any other item. A tool call is given whole: its stored row with its input,
/// output and diff put back.
pub fn other(item: &Value) -> String {
    let mut text = Paragraphs::default();
    match str_of(item, "kind") {
        "tool" => tool(item, &mut text),
        "thinking" => text.add("", str_of(item, "text")),
        "ask" => permission(item, &mut text),
        "question" => questions(item, &mut text),
        "plan" => {
            text.add("Status", &str_of(item, "status").replace('_', " "));
            text.add("", str_of(item, "markdown"));
            text.add("Feedback", str_of(item, "feedback"));
        }
        "provider_message" => {
            let signal = &item["signal"];
            text.add("", &format!("{} ({})", str_of(signal, "kind").replace('_', " "), str_of(signal, "severity")));
            text.add("", str_of(signal, "detail"));
        }
        _ => {
            text.add("", str_of(item, "text"));
            text.add("", str_of(item, "body"));
        }
    }
    text.done()
}

fn tool(item: &Value, text: &mut Paragraphs) {
    let (name, title) = (str_of(item, "name"), str_of(item, "title"));
    text.add("Tool", name);
    if title != name {
        text.add("Title", title);
    }
    text.add("Status", str_of(item, "status"));
    // A shell call's input is its command.
    match item["input"]["command"].as_str() {
        Some(command) => {
            text.block("Command", command);
            let mut rest = item["input"].clone();
            if let Some(fields) = rest.as_object_mut() {
                fields.remove("command");
            }
            text.block("Input", &plain(&rest));
        }
        None => text.block("Input", &plain(&item["input"])),
    }
    text.add("Summary", str_of(item, "summary"));
    text.block("Output", &plain(&item["output"]));
    text.block("Diff", &plain(&item["diff"]));
    images(item, text);
}

fn permission(item: &Value, text: &mut Paragraphs) {
    text.add("Tool", str_of(item, "toolName"));
    text.add("", str_of(item, "title"));
    text.add("", str_of(item, "question"));
    let options = list(item, "options");
    let Some(chosen) = item["chosen"].as_str() else {
        let labels: Vec<&str> = options.iter().map(|option| str_of(option, "label")).collect();
        text.add("Not answered. Options", &labels.join(", "));
        return;
    };
    // An answer that is not one of the options was typed, and may be a secret.
    let label = options.iter().find(|option| option["id"] == chosen).map(|option| str_of(option, "label"));
    let answer = match label {
        Some(label) => label,
        None if item["secret"] == true => "(secret)",
        None => chosen,
    };
    text.add("Answer", answer);
    if item["chosenBy"].is_string() {
        text.add("", "Answered automatically by Atelier.");
    }
}

fn questions(item: &Value, text: &mut Paragraphs) {
    let answers = list(item, "answers");
    for question in list(item, "questions") {
        text.add("", str_of(question, "prompt"));
        let options = list(question, "options");
        let lines: Vec<String> = options
            .iter()
            .map(|option| match str_of(option, "description") {
                "" => format!("- {}", str_of(option, "label")),
                more => format!("- {}: {more}", str_of(option, "label")),
            })
            .collect();
        text.block("Options", &lines.join("\n"));
        let Some(answer) = answers.iter().find(|answer| answer["questionId"] == question["id"]) else {
            continue;
        };
        let mut chosen: Vec<&str> = list(answer, "optionIds")
            .iter()
            .filter_map(Value::as_str)
            .map(|id| options.iter().find(|option| option["id"] == id).map_or(id, |option| str_of(option, "label")))
            .collect();
        match str_of(answer, "customText") {
            "" => {}
            _ if question["secret"] == true => chosen.push("(secret)"),
            typed => chosen.push(typed),
        }
        text.add("Answer", &chosen.join(", "));
        text.add("Note", str_of(answer, "note"));
    }
    if answers.is_empty() {
        text.add("", "Not answered.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_link_names_a_message_a_card_or_an_item_by_its_kind() {
        assert_eq!(named("acp-msg_1"), Named::Message("acp-msg_1"));
        assert_eq!(named("toolu_1:images"), Named::Message("toolu_1:images"));
        assert_eq!(named("exec-1:presented"), Named::Presented("exec-1"));
        assert_eq!(
            named("tool:review:0288"),
            Named::Other { noun: "tool call", key: "tool:review:0288", id: "review:0288" }
        );
    }

    #[test]
    fn a_secret_answer_is_not_given_to_the_agent() {
        let ask = json!({"kind": "ask", "title": "Token", "secret": true, "options": [], "chosen": "hunter2"});
        assert!(!other(&ask).contains("hunter2"));
        let question = json!({
            "kind": "question", "questions": [{"id": "q", "prompt": "Token?", "secret": true, "options": []}],
            "answers": [{"questionId": "q", "optionIds": [], "customText": "hunter2"}],
        });
        assert!(!other(&question).contains("hunter2"));
        assert!(other(&question).contains("Answer: (secret)"));
    }
}

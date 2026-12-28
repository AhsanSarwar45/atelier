//! The lines of a chat that are a program's words, and not the model's or the
//! user's: a note, or a message its adapter finds to be one.
//!
//! The screens draw such a line by its family and show it by its audience. An
//! adapter knows what its program means by a line, so it says both; a line it
//! says nothing about gets the plain ones here.

use std::borrow::Cow;

use serde::Serialize;
use serde_json::{json, Value};

use super::tools::Call;

/// The note that says a chat was compacted, from every provider.
pub const COMPACTED: &str = "compacted";

/// What a line is about, and how bad it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    /// Nothing more runs until the user acts.
    Stopped,
    Failed,
    Waiting,
    /// What the chat remembers has changed.
    Memory,
    Background,
    /// The program saying it is alive.
    Breathing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Audience {
    /// The user has to know it.
    You,
    /// Drawn only when the user asks for it.
    Machine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Rank {
    Note,
    /// Kept in the chat and not drawn.
    Detail,
}

impl Rank {
    pub fn of(row: &Value) -> Self {
        if row["rank"] == "detail" { Self::Detail } else { Self::Note }
    }
}

/// `SystemMessageText` in `src/workbench/protocol.ts`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Line {
    pub kind: Cow<'static, str>,
    /// What the filter calls lines of this kind. It reads the kind when there
    /// is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<&'static str>,
    pub family: Family,
    pub audience: Audience,
    pub rank: Rank,
    pub text: String,
    pub body: Option<String>,
    /// The condition it says, for the screens to show it once when the
    /// provider also reports that condition.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<&'static str>,
}

/// What the text of a message comes to.
#[derive(Clone, Debug, PartialEq)]
pub struct Message<'a> {
    /// The text to show.
    pub text: Cow<'a, str>,
    /// Set on a finished message that is the program's words.
    pub machine: Option<Line>,
    /// The plans it proposes, which are shown apart from the text.
    pub plans: Vec<String>,
}

impl<'a> Message<'a> {
    pub fn plain(text: &'a str) -> Self {
        Self { text: Cow::Borrowed(text), machine: None, plans: Vec::new() }
    }

    /// Says on the event that ends the message whose words it is.
    pub fn end(&self, event: &mut Value) {
        if let Some(line) = &self.machine {
            event["machine"] = json!(line);
        }
    }
}

/// Give a note without them the family and the audience of a line nobody knows.
pub fn settle(row: &mut Value) {
    if row["kind"] != "note" || !row["family"].is_null() {
        return;
    }
    let family = match Rank::of(row) {
        _ if row["noteKind"] == COMPACTED => Family::Memory,
        Rank::Note => Family::Background,
        Rank::Detail => Family::Breathing,
    };
    row["family"] = json!(family);
    if row["audience"].is_null() {
        row["audience"] = json!(Audience::Machine);
    }
}

/// Read a stored row the way its adapter reads the live chat. A row this build
/// wrote is left as it is: a call that has marks, and a message or a note that
/// already says whose words it is.
pub fn reread(row: &mut Value, call: impl Fn(&str, Value) -> Call, message: impl for<'a> Fn(&str, &'a str, bool) -> Message<'a>) {
    match row["kind"].as_str() {
        Some("tool") if row["mcp"].is_null() && row["carries"].is_null() => {
            let Some(name) = row["name"].as_str().map(str::to_string) else { return };
            let known = call(&name, row["input"].take());
            if row["title"] == name.as_str() {
                row["title"] = json!(known.name);
            }
            known.put(row);
        }
        Some("ask") if row["mcp"].is_null() => {
            let Some(name) = row["toolName"].as_str().map(str::to_string) else { return };
            call(&name, Value::Null).mark(row);
        }
        // What the user wrote in Atelier is the user's, whatever it looks like.
        Some("message") if row["machine"].is_null() && row["composedHere"] != true => {
            let text = row["text"].take();
            let role = row["role"].as_str().unwrap_or_default().to_string();
            let read = message(&role, text.as_str().unwrap_or_default(), row["done"] != false);
            row["text"] = json!(read.text);
            read.end(row);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settled(mut row: Value) -> Value {
        settle(&mut row);
        row
    }

    #[test]
    fn a_line_nobody_knows_is_for_the_machine_and_keeps_its_loudness() {
        let loud = settled(json!({"kind":"note","noteKind":"something_new","rank":"note"}));
        assert_eq!((&loud["family"], &loud["audience"]), (&json!("background"), &json!("machine")));
        let quiet = settled(json!({"kind":"note","noteKind":"something_new","rank":"detail"}));
        assert_eq!((&quiet["family"], &quiet["audience"]), (&json!("breathing"), &json!("machine")));
        let folded = settled(json!({"kind":"note","noteKind":COMPACTED,"rank":"detail"}));
        assert_eq!((&folded["family"], &folded["audience"]), (&json!("memory"), &json!("machine")));
    }

    #[test]
    fn a_note_that_says_its_family_keeps_it() {
        let row = json!({"kind":"note","noteKind":"hook","rank":"detail","family":"failed","audience":"you"});
        assert_eq!(settled(row.clone()), row);
        let old = settled(json!({"kind":"note","noteKind":"hook","rank":"detail","audience":"you"}));
        assert_eq!(old["audience"], "you");
    }
}

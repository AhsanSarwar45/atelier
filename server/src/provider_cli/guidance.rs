//! How an agent takes what Atelier tells it about its chat: the project's
//! rules, the skills, and how to use Atelier.

use std::path::Path;

use serde_json::Value;

pub enum Guidance {
    /// The `_meta` of the request that opens the conversation, made from the
    /// text and the account's folder.
    SessionMeta(fn(&str, &Path) -> Value),
    /// A request of its own once the conversation is open: its method, and its
    /// parameters from the conversation's id and the text.
    AfterConnect(&'static str, fn(&str, &str) -> Value),
    /// In front of the user's first message.
    FirstMessage,
    /// Not at all, and why.
    No(&'static str),
}

impl Guidance {
    /// Whether the text goes in front of the first message of a connection. An
    /// agent that opens an old conversation may still hold the text of that
    /// time, so it is told again there.
    pub fn in_first_message(&self, new_conversation: bool) -> bool {
        match self {
            Self::FirstMessage => true,
            Self::SessionMeta(_) | Self::AfterConnect(..) => !new_conversation,
            Self::No(_) => false,
        }
    }
}

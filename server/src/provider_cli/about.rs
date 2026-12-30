//! What a provider is, in fixed data its adapter states.

use serde::Serialize;

pub struct About {
    /// What rows, settings and folders store. It never changes.
    pub id: &'static str,
    /// The family of its models: the name of who a person chats with, picks,
    /// signs in to and sees the usage of.
    pub name: &'static str,
    /// What a sentence calls whoever answers: "a chat with …", "switched to
    /// …".
    pub spoken: &'static str,
    /// The name of its program, as its maker writes it: what is installed,
    /// started, updated and missing.
    pub cli_name: &'static str,
    /// `None` when Atelier ships everything the provider runs on.
    pub program: Option<Program>,
    /// The page that says how to install it.
    pub install_page: &'static str,
    /// The text of an `svg` in one colour.
    pub icon: &'static str,
    /// The hue of its colour, in degrees.
    pub hue: u16,
    /// Other words a search, a command or a link may call it by.
    pub aliases: &'static [&'static str],
    pub badge: Badge,
}

/// The program the user installs.
pub struct Program {
    /// As it is typed.
    pub name: &'static str,
    /// The environment variable that names the file to use.
    pub variable: &'static str,
    /// What a command that runs it did, for its row in a chat.
    pub ran: Ran,
    /// Set whenever Atelier starts it, except to update it.
    pub env: &'static [(&'static str, &'static str)],
}

#[derive(Serialize)]
pub struct Ran {
    /// The kind of work, in the words of the command rows.
    pub kind: &'static str,
    /// The first whose words are all in the command says it. With none, the
    /// provider was run.
    pub says: &'static [Said],
}

#[derive(Serialize)]
pub struct Said {
    pub with: &'static [&'static str],
    /// `{1}` stands for the word after the program.
    pub said: &'static str,
    /// Where this is another kind of work.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<&'static str>,
}

/// What the badge of a chat says beside the icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Badge {
    Name,
    /// The model, where the provider's name says little about what answers.
    Model,
}

/// The permission modes a chat can be in, in the words Atelier stores.
pub struct Modes {
    /// The mode of a chat nobody chose one for.
    pub start: &'static str,
    pub known: &'static [Mode],
}

impl Modes {
    pub fn find(&self, id: &str) -> Option<&'static Mode> {
        self.known.iter().find(|mode| mode.id == id)
    }

    /// The mode in which nothing is asked.
    pub fn full_access_mode(&self) -> Option<&'static str> {
        self.known.iter().find(|mode| mode.asks == Asks::Never).map(|mode| mode.id)
    }

    /// Whether only a new start of the agent puts a chat in this mode, or
    /// takes it out of it.
    pub fn needs_restart(&self, id: &str) -> bool {
        self.find(id).is_some_and(|mode| matches!(mode.by, ModeBy::Restart))
    }

    /// The mode its agent calls `word`. One Atelier does not know keeps the
    /// agent's word.
    pub fn from_agent<'a>(&self, word: &'a str) -> &'a str {
        let known = self.known.iter().find(|mode| matches!(mode.by, ModeBy::Request(named) if named == word));
        known.map_or(word, |mode| mode.id)
    }

    /// What its agent calls this mode.
    pub fn to_agent<'a>(&self, id: &'a str) -> &'a str {
        match self.find(id).map(|mode| &mode.by) {
            Some(ModeBy::Request(word)) => word,
            _ => id,
        }
    }

    /// What a sentence calls it.
    pub fn label<'a>(&self, id: &'a str) -> &'a str {
        self.find(id).map_or(id, |mode| mode.label)
    }
}

#[derive(Serialize)]
pub struct Mode {
    pub id: &'static str,
    pub label: &'static str,
    pub asks: Asks,
    #[serde(skip)]
    pub by: ModeBy,
}

/// How a chat is put in a mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeBy {
    /// The running agent is asked for it, by its own word for it.
    Request(&'static str),
    /// The agent is started in it (`launch::Ask`), and does not list it.
    Restart,
}

/// How often a mode asks before the agent does something.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Asks {
    Always,
    Some,
    Never,
    NotKnown,
}

#[cfg(test)]
mod tests {
    use super::*;

    static MODES: Modes = Modes {
        start: "ask",
        known: &[
            Mode { id: "ask", label: "Ask first", asks: Asks::Always, by: ModeBy::Request("read-only") },
            Mode { id: "free", label: "Free", asks: Asks::Never, by: ModeBy::Restart },
        ],
    };

    #[test]
    fn a_mode_goes_to_the_agent_and_comes_back_as_the_same_one() {
        assert_eq!(MODES.to_agent("ask"), "read-only");
        assert_eq!(MODES.from_agent("read-only"), "ask");
        assert_eq!(MODES.from_agent("shopping"), "shopping", "a mode Atelier does not know keeps its word");
        assert_eq!(MODES.to_agent("shopping"), "shopping");
    }

    #[test]
    fn the_table_says_which_mode_asks_nothing_and_which_needs_a_restart() {
        assert_eq!(MODES.full_access_mode(), Some("free"));
        assert!(MODES.needs_restart("free"));
        assert!(!MODES.needs_restart("ask") && !MODES.needs_restart("shopping"));
    }
}

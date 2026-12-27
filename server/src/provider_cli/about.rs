//! What a provider is, in fixed data its adapter states.

use serde::Serialize;

pub struct About {
    /// What rows, settings and folders store. It never changes.
    pub id: &'static str,
    /// The name on the screen and in a message.
    pub name: &'static str,
    /// What a sentence calls whoever answers: "a chat with …", "switched to
    /// …".
    pub spoken: &'static str,
    /// The name of its program, as its maker writes it.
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

#[derive(Serialize)]
pub struct Mode {
    pub id: &'static str,
    pub label: &'static str,
    pub asks: Asks,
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

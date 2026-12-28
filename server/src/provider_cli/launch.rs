//! How a provider's agent is started for a chat.

use std::ffi::OsString;
use std::path::Path;

/// A program Atelier ships that speaks ACP for a provider.
pub struct Bundled {
    /// Its file is named `{name}-acp`, and `ATELIER_ACP_{NAME}_PATH` names
    /// another file to use instead.
    pub name: &'static str,
    /// The release it is built from.
    pub version: &'static str,
}

/// What a chat is started with.
pub struct Ask<'a> {
    /// The user's own program, where the provider has one.
    pub program: Option<&'a Path>,
    pub model: Option<&'a str>,
    /// The permission mode the user wants. One the agent is asked for once it
    /// runs may be left out of the start.
    pub mode: Option<&'a str>,
}

/// What the started program is given. The account is added by shared code.
pub struct Launch {
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    pub agent: AgentProcess,
}

/// Which process is the agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentProcess {
    /// The one that was started.
    Itself,
    /// The one it starts.
    Child,
}

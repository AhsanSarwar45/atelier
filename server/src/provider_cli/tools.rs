//! The calls an agent makes, named as Atelier names them.
//!
//! The screens have one sentence for each of these names and the stored rows
//! are written with them. Every agent has names of its own; its adapter turns
//! them into these, for the live chat, for an imported one and for the rows an
//! older build stored.

use serde_json::{json, Value};

pub const AGENT: &str = "Agent";
/// Asks the user something.
pub const ASK: &str = "AskUserQuestion";
pub const BASH: &str = "Bash";
pub const BASH_OUTPUT: &str = "BashOutput";
pub const CLOSE_AGENT: &str = "CloseAgent";
pub const CRON_CREATE: &str = "CronCreate";
pub const EDIT: &str = "Edit";
pub const FOLLOW_UP_AGENT: &str = "FollowUpAgent";
pub const GLOB: &str = "Glob";
pub const GREP: &str = "Grep";
pub const KILL_SHELL: &str = "KillShell";
pub const LIST_AGENTS: &str = "ListAgents";
pub const MULTI_EDIT: &str = "MultiEdit";
pub const READ: &str = "Read";
pub const RESUME_AGENT: &str = "ResumeAgent";
pub const SCHEDULE_WAKEUP: &str = "ScheduleWakeup";
pub const SEND_MESSAGE: &str = "SendMessage";
pub const STOP_AGENT: &str = "StopAgent";
pub const WAIT: &str = "Wait";
pub const WAIT_FOR_AGENT: &str = "WaitForAgent";
pub const WEB_FETCH: &str = "WebFetch";
pub const WEB_SEARCH: &str = "WebSearch";
pub const WORKFLOW: &str = "Workflow";
pub const WRITE: &str = "Write";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Call {
    /// One of the names above, or the agent's own for a tool Atelier has no
    /// name for.
    pub name: String,
    pub title: Option<String>,
    pub input: Value,
    pub mcp: Option<Mcp>,
    /// The calls this one made, in order, when it did the work of several.
    pub carries: Vec<Carried>,
}

/// The MCP server a call went to, and the method it asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Mcp {
    pub server: String,
    pub method: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Carried {
    pub name: &'static str,
    pub input: Value,
}

/// The arguments that were given.
pub fn object<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Object(fields.into_iter().filter(|(_, value)| !value.is_null()).map(|(name, value)| (name.to_string(), value)).collect())
}

impl Call {
    pub fn new(name: impl Into<String>, input: Value) -> Self {
        Self { name: name.into(), input, ..Self::default() }
    }

    /// A call with the title a permission request shows: what is done, to which
    /// file or page. An agent's own title may leave out one of the two.
    pub fn titled(name: &str, input: Value) -> Self {
        let (verb, on) = match name {
            READ => ("Read", "file_path"),
            WRITE => ("Write", "file_path"),
            EDIT | MULTI_EDIT => ("Edit", "file_path"),
            WEB_FETCH => ("Fetch", "url"),
            _ => return Self::new(name, input),
        };
        Self { title: input[on].as_str().map(|on| format!("{verb} {on}")), ..Self::new(name, input) }
    }

    /// A call of a tool of an MCP server.
    pub fn to_server(server: &str, method: &str, input: Value) -> Self {
        Self { mcp: Some(Mcp::new(server, method)), ..Self::new(format!("mcp__{server}__{method}"), input) }
    }

    /// Writes what the call is on its event or its row.
    pub fn put(&self, row: &mut Value) {
        row["name"] = json!(self.name);
        row["input"] = self.input.clone();
        self.mark(row);
    }

    /// Only the server it went to and the calls it carries, where it has any.
    pub fn mark(&self, row: &mut Value) {
        if let Some(Mcp { server, method }) = &self.mcp {
            row["mcp"] = json!({"server":server, "method":method});
        }
        if !self.carries.is_empty() {
            row["carries"] = self.carries.iter().map(|call| json!({"name":call.name, "input":call.input})).collect();
        }
    }
}

impl Mcp {
    /// `server` is the name the user gave it, without what a provider puts in
    /// front of it.
    pub fn new(server: &str, method: &str) -> Self {
        Self { server: server.into(), method: method.into() }
    }

    pub fn server(&self) -> &str {
        &self.server
    }
}

//! One prompt to a provider's program with no chat: what a provider's
//! adapter does for `crate::ai_run`, which does everything the providers have
//! in common.

use std::path::Path;

use futures::future::BoxFuture;
use serde_json::Value;

use super::account::{Account, Run};
use crate::ai_run::{FailureKind, Request, Source, Tokens, Tools};

/// A run about to start.
pub struct Asked<'a> {
    pub request: &'a Request,
    /// The empty folder it runs in, which only this user can read. It is
    /// removed when the run ends.
    pub folder: &'a Path,
    /// The account's own folder, where the provider keeps its settings.
    pub account: &'a Path,
}

/// What a run's program reads on stdin.
pub enum Input {
    /// All of it. Stdin closes after it, and [`OneShot::read`] reads what the
    /// program prints.
    Whole(Vec<u8>),
    /// An exchange of lines: `first`, then what `read` answers to each line
    /// the program prints.
    Exchange { first: Vec<u8>, read: Box<dyn FnMut(&str, &mut Heard) -> Next + Send> },
}

/// What follows a line of an [`Input::Exchange`].
pub enum Next {
    Listen,
    Say(Vec<u8>),
    /// The run has its answer, or failed. Stdin closes.
    Over,
}

/// What a run has said so far.
#[derive(Debug, Default)]
pub struct Heard {
    pub text: String,
    /// The answer in the asked format, where the provider sends it apart.
    pub answer: Option<Value>,
    pub sources: Vec<Source>,
    /// The model that answers, where the provider names it.
    pub model: Option<String>,
    pub tokens: Option<Tokens>,
    pub cost: Option<f64>,
    pub failed: Option<Failed>,
    /// It has no connection and waits for one.
    pub waits_for_network: bool,
    /// The conversation the provider keeps of the run. [`OneShot::forget`]
    /// removes it.
    pub conversation: Option<String>,
}

/// Why the provider says it failed.
#[derive(Debug)]
pub struct Failed {
    /// `None` when the message has to tell.
    pub kind: Option<FailureKind>,
    pub message: String,
}

impl Heard {
    /// Keep a web page that a search returned, once.
    pub fn found(&mut self, title: Option<&str>, url: &str) {
        self.source(title, url, false);
    }

    /// Keep a web page that the run read, once.
    pub fn opened(&mut self, url: &str) {
        self.source(None, url, true);
    }

    fn source(&mut self, title: Option<&str>, url: &str, opened: bool) {
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return;
        }
        match self.sources.iter_mut().find(|source| source.url == url) {
            Some(known) => {
                known.opened |= opened;
                known.title = known.title.take().or(title.map(str::to_string));
            }
            None => self.sources.push(Source { title: title.map(str::to_string), url: url.to_string(), opened }),
        }
    }
}

/// What a provider's program can do in a run besides answering a prompt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Supports {
    pub images: bool,
    /// Web search and reading web pages, and only when a run asks for them.
    pub web: bool,
    /// It reports which web pages its search returned, seen in a real run.
    pub sources: bool,
    /// Atelier's own MCP servers, and only the one a run asks for.
    pub server: bool,
    pub schema: bool,
}

impl Supports {
    /// The first thing `request` needs that is missing here.
    pub fn missing(self, request: &Request) -> Option<&'static str> {
        [
            (!request.images.is_empty() && !self.images, "read images"),
            (matches!(request.tools, Tools::Web) && !self.web, "search the web"),
            (matches!(request.tools, Tools::Server { .. }) && !self.server, "use Atelier's tools"),
            (request.schema.is_some() && !self.schema, "answer in a fixed format"),
        ].into_iter().find_map(|(lacks, what)| lacks.then_some(what))
    }
}

/// How large a model a feature needs, for a provider that has several.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelSize {
    /// Judges and compares.
    Large,
    /// Sorts and picks.
    Medium,
    /// Rewrites, many times over.
    Small,
}

/// How a provider's program answers one prompt.
///
/// Other users of the computer can read a command line, so the prompt, the
/// system prompt and a server's token go through stdin, the environment or a
/// file in [`Asked::folder`].
pub trait OneShot: Send + Sync {
    /// A run that needs more is refused before it starts.
    fn supports(&self) -> Supports;
    /// The model of that size, by the name the provider keeps for its latest.
    /// `None` leaves the choice to the user.
    fn model(&self, size: ModelSize) -> Option<&'static str>;
    /// Names in the IDs of its models that have no effort levels.
    fn without_effort(&self) -> &'static [&'static str];
    /// Give `run` what was asked, and return what it reads on stdin.
    fn prepare(&self, run: &mut Run, asked: &Asked) -> std::io::Result<Input>;
    /// Read one line of what it prints.
    fn read(&self, line: &str, heard: &mut Heard);
    /// Remove the [`Heard::conversation`] a run left on `account`, or the one
    /// a chat's agent was started with only to say what it offers. Called once
    /// the program has ended, also when the run failed or was cancelled.
    fn forget(&self, account: Account, conversation: String) -> BoxFuture<'static, ()>;
}

/// An answer that is JSON, or JSON in a Markdown code fence.
pub fn json_in(text: &str) -> Option<Value> {
    let text = text.trim();
    let fenced = text.strip_prefix("```").and_then(|rest| rest.strip_suffix("```")).and_then(|rest| rest.split_once('\n'));
    serde_json::from_str(fenced.map_or(text, |(_, inside)| inside)).ok()
}

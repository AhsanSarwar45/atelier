//! One prompt to a provider's program with no chat: what a provider's
//! adapter does for `crate::ai_run`, which does everything the providers have
//! in common.

use std::path::Path;

use serde_json::Value;
use tokio::process::Command;

use crate::ai_run::{FailureKind, Request, Source, Tokens};

/// A run about to start.
pub struct Asked<'a> {
    pub request: &'a Request,
    /// The empty folder it runs in, which only this user can read. It is
    /// removed when the run ends.
    pub folder: &'a Path,
    /// The account's own folder, where the provider keeps its settings.
    pub account: &'a Path,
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
}

/// Why the provider says it failed.
#[derive(Debug)]
pub struct Failed {
    /// `None` when the message has to tell.
    pub kind: Option<FailureKind>,
    pub message: String,
}

impl Heard {
    /// Keep a web page the run found or read, once.
    pub fn source(&mut self, title: Option<&str>, url: &str) {
        let web = url.starts_with("https://") || url.starts_with("http://");
        if web && !self.sources.iter().any(|source| source.url == url) {
            self.sources.push(Source { title: title.map(str::to_string), url: url.to_string() });
        }
    }
}

/// How a provider's program answers one prompt.
///
/// Other users of the computer can read a command line, so the prompt, the
/// system prompt and a server's token go through stdin, the environment or a
/// file in [`Asked::folder`].
pub trait OneShot: Send + Sync {
    /// Give `command` what was asked, and return what it reads on stdin.
    fn prepare(&self, command: &mut Command, asked: &Asked) -> std::io::Result<Vec<u8>>;
    /// Read one line of what it prints.
    fn read(&self, line: &str, heard: &mut Heard);
}

//! The providers the app knows, one folder each. A new provider is a new
//! folder and a line in each half of this file.

use super::CliAdapter;

pub(crate) mod claude;
pub(crate) mod codex;
pub(crate) mod local;

pub static ADAPTERS: &[&dyn CliAdapter] = &[
    &claude::Claude,
    &codex::Codex,
    &local::Local,
];

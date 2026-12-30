//! The providers the app knows, one folder each. A new provider is a new
//! folder and a line in each half of this file. The modules are private: the
//! rest of the app reaches a provider only through `CliAdapter`.

use super::CliAdapter;

mod antigravity;
mod claude;
mod codex;
mod deepseek;
mod local;

pub static ADAPTERS: &[&dyn CliAdapter] = &[
    &claude::Claude,
    &codex::Codex,
    &local::Local,
    &antigravity::Antigravity,
    &deepseek::DeepSeek,
];

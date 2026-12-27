//! The provider CLIs the app knows, one adapter each.

use super::CliAdapter;

#[path = "claude.rs"]
pub(crate) mod claude;
#[path = "claude_once.rs"]
mod claude_once;
#[path = "codex.rs"]
pub(crate) mod codex;
#[path = "codex_once.rs"]
mod codex_once;

pub static ADAPTERS: &[&dyn CliAdapter] = &[&claude::Claude, &codex::Codex];

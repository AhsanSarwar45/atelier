//! The provider CLIs the app knows, one adapter each.

use super::CliAdapter;

#[path = "claude.rs"]
pub(crate) mod claude;
#[path = "codex.rs"]
pub(crate) mod codex;

pub static ADAPTERS: &[&dyn CliAdapter] = &[&claude::Claude, &codex::Codex];

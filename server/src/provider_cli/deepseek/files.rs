//! The files that instruct DeepSeek's agents. In a project it also reads those
//! made for other agents.

use std::path::Path;

use serde_json::Value;

use super::DeepSeek;
use crate::provider_cli::capabilities::AgentFiles;
use crate::provider_cli::files::{At, Files, Place, INSTRUCTIONS};

static PLACES: &[Place] = &[
    Place::new(At::Account, INSTRUCTIONS, "", Files::Named(&["AGENTS.md"])).creates("AGENTS.md"),
    // The same for every account.
    Place::new(At::Home, INSTRUCTIONS, ".agents", Files::Named(&["AGENTS.md"])),
    Place::new(At::Project, INSTRUCTIONS, "", Files::Everywhere(&["AGENTS.md", "CLAUDE.md"])).creates("AGENTS.md"),
    Place::new(At::ProjectLocal, INSTRUCTIONS, "", Files::Named(&["AGENTS.local.md", "CLAUDE.local.md"])),
    Place::new(At::Account, "skills", "skills", Files::Skills),
    Place::new(At::Home, "skills", ".agents/skills", Files::Skills),
    Place::new(At::Project, "skills", ".dsh/skills", Files::Skills),
    Place::new(At::Project, "skills", ".agents/skills", Files::Skills),
];

impl AgentFiles for DeepSeek {
    fn places(&self) -> &'static [Place] {
        PLACES
    }

    /// It has no agents to define in a file.
    fn agents(&self, _: &Path, _: &Path) -> Vec<Value> {
        Vec::new()
    }
}

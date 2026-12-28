//! The files that instruct Antigravity's agents. It reads those of the folder
//! it runs in and of the folders above it up to the repository's root, and
//! none below it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::Antigravity;
use crate::provider_cli::capabilities::AgentFiles;
use crate::provider_cli::files::{At, Files, Place, INSTRUCTIONS};
use crate::workbench::item_detail::named_markdown;

const BOTH: Files = Files::Named(&["AGENTS.md", "GEMINI.md"]);
const MARKDOWN: Files = Files::Ending(&[".md"]);

static PLACES: &[Place] = &[
    Place::new(At::Account, INSTRUCTIONS, "", BOTH).creates("GEMINI.md"),
    Place::new(At::Account, INSTRUCTIONS, "config", BOTH),
    Place::new(At::Project, INSTRUCTIONS, "", BOTH).creates("GEMINI.md"),
    Place::new(At::Project, INSTRUCTIONS, ".agents", BOTH),
    Place::new(At::Account, "settings", "antigravity-cli", Files::Named(&["settings.json"])).creates("settings.json"),
    Place::new(At::Account, "settings", "config", Files::Named(&["hooks.json", "mcp_config.json"])).creates("hooks.json"),
    Place::new(At::Project, "settings", ".agents", Files::Named(&["hooks.json", "mcp_config.json"])).creates("hooks.json"),
    Place::new(At::Account, "agents", "config/agents", MARKDOWN),
    Place::new(At::Project, "agents", ".agents/agents", MARKDOWN),
    Place::new(At::Account, "skills", "config/skills", Files::Skills),
    Place::new(At::Account, "skills", "antigravity-cli/skills", Files::Skills),
    Place::new(At::Account, "skills", "skills", Files::Skills),
    // The same for every account.
    Place::new(At::Home, "skills", ".agents/skills", Files::Skills),
    Place::new(At::Project, "skills", ".agents/skills", Files::Skills),
    Place::new(At::Account, "rules", "config/rules", MARKDOWN),
    Place::new(At::Project, "rules", ".agents/rules", MARKDOWN),
];

impl AgentFiles for Antigravity {
    fn places(&self) -> &'static [Place] {
        PLACES
    }

    fn agents(&self, account: &Path, project: &Path) -> Vec<Value> {
        let mut found = BTreeMap::new();
        for (folder, source) in [(account.join("config/agents"), "user"), (project.join(".agents/agents"), "project")] {
            for path in definitions(&folder) {
                let mut agent = named_markdown(&path);
                if agent.name == "agent" {
                    agent.name = folder_name(&path);
                }
                found.insert(agent.name.clone(), json!({"name": agent.name, "description": agent.description, "source": source}));
            }
        }
        found.into_values().collect()
    }
}

/// The text of the account's own instruction files.
pub(super) fn instructions(account: &Path) -> String {
    let places = PLACES.iter().filter(|place| place.at == At::Account && place.category == INSTRUCTIONS);
    let files = places.flat_map(|place| match place.files {
        Files::Named(names) => names.iter().map(|name| account.join(place.folder).join(name)).collect(),
        _ => Vec::new(),
    });
    files.filter_map(|file| std::fs::read_to_string(file).ok()).map(|text| text.trim().to_string()).collect::<Vec<_>>().join("\n\n")
}

/// `<name>.md` and `<name>/agent.md`.
fn definitions(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    let file = |path: PathBuf| if path.is_dir() { path.join("agent.md") } else { path };
    entries.map(file).filter(|path| path.is_file() && path.extension().is_some_and(|end| end == "md")).collect()
}

fn folder_name(file: &Path) -> String {
    file.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_replaces_an_agent_of_the_account() {
        let folder = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = folder.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("account/config/agents/reviewer.md", "---\nname: reviewer\ndescription: Reviews.\n---\n");
        write("account/config/agents/writer/agent.md", "Writes the notes.\n");
        write("project/.agents/agents/reviewer/agent.md", "---\nname: reviewer\ndescription: Reviews this project.\n---\n");
        assert_eq!(
            Antigravity.agents(&folder.path().join("account"), &folder.path().join("project")),
            [
                json!({"name": "reviewer", "description": "Reviews this project.", "source": "project"}),
                json!({"name": "writer", "description": "Writes the notes.", "source": "user"}),
            ]
        );
    }
}

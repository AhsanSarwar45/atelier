//! Patches in the format that starts with `*** Begin Patch`, which more than
//! one agent changes files with.

use serde_json::json;

use super::tools::{self, Call, Carried};

/// The files a patch names. In a script its lines are parted by a written
/// `\n`.
pub fn files(patch: &str) -> Vec<String> {
    patch
        .replace("\\n", "\n")
        .lines()
        .filter_map(|line| ["Update", "Add", "Delete"].iter().find_map(|how| line.strip_prefix("*** ")?.strip_prefix(how)?.strip_prefix(" File: ")))
        .map(|path| path.trim().to_string())
        .filter(|path| !path.is_empty())
        .collect()
}

/// The edit of each file.
pub fn edits(files: &[String]) -> Vec<Carried> {
    files.iter().map(|path| Carried { name: tools::EDIT, input: json!({"file_path":path}) }).collect()
}

/// The call that applies a patch.
pub fn call(patch: &str) -> Call {
    let files = files(patch);
    let input = files.first().map_or_else(|| json!({}), |first| json!({"file_path":first, "files":files}));
    let carries = if files.len() > 1 { edits(&files) } else { Vec::new() };
    Call { carries, ..Call::new(tools::EDIT, input) }
}

//! Which build of a provider's CLI is installed.
//!
//! A provider's models, efforts and modes come from its CLI, and a CLI update
//! can change them. A catalogue kept from an older build is stale: Codex
//! 0.153 was offered a shorter model list than 0.177 and later, so chats whose
//! catalogue was kept before the update never offered the new models.

use std::path::Path;

/// The installed CLI's build, as its resolved path, size and modification
/// time. An update installs a new file, so any of the three changing means
/// the catalogue was told by a different build. None when the CLI is not
/// installed.
pub fn current(provider: &str) -> Option<String> {
    if !matches!(provider, "claude" | "codex") {
        return None;
    }
    let found = crate::routes::find_tool(provider, &[])?;
    of(&found)
}

fn of(path: &Path) -> Option<String> {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let metadata = std::fs::metadata(&resolved).ok()?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    Some(format!("{}|{}|{}", resolved.display(), metadata.len(), modified))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_replaced_binary_is_a_different_build() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("releases-old");
        let new = dir.path().join("releases-new");
        std::fs::write(&old, b"old build").unwrap();
        std::fs::write(&new, b"the new build").unwrap();
        let link = dir.path().join("codex");
        std::os::unix::fs::symlink(&old, &link).unwrap();
        let before = of(&link).unwrap();
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&new, &link).unwrap();
        let after = of(&link).unwrap();
        assert_ne!(before, after);
        assert_eq!(after, of(&new).unwrap());
    }
}

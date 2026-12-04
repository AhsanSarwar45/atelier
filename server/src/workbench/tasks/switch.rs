//! The user's "Use tasks" switch (docs/tasks.md, "Turning tasks off").
//!
//! The install's choice lives in `tasks.json` in the data folder, a project's
//! in `tasks.json` beside its task types (`catalog::project_dir`). A project's
//! choice wins; with neither set, tasks are on. Where tasks are off, a chat
//! is told nothing of tasks or grids and `atelier task` and `atelier grid`
//! refuse.
//!
//! The same file keeps the user's "Require approval" choice under
//! `approval`, scoped the same way: with it off, an agent creates the task it
//! needs itself, with no `@task` and no proposal waiting on the user.
//!
//! It also keeps "Require merge" under `merge` (off unless a scope turns it
//! on) and its target branch under `mergeBranch`, both scoped the same way:
//! with it on, a task with commits is done only once every commit is in the
//! target branch (docs/tasks.md, "Require merge").

use serde_json::json;
use std::{fs, path::{Path, PathBuf}};

const FILE: &str = "tasks.json";

/// What `atelier task` and `atelier grid` print where tasks are off, naming
/// the switch that disabled them: the project's own, or the app's.
pub fn off_message(data: &Path, root: Option<&Path>) -> String {
    let project = root.and_then(|root| project_folder(data, root)).and_then(|folder| read(&folder));
    let scope = if project == Some(false) { "this project" } else { "this app" };
    format!("Tasks are disabled for {scope}. The user can enable them in Settings → Tasks.")
}

/// The Use tasks choice saved in `folder`, if one is.
pub fn read(folder: &Path) -> Option<bool> {
    read_key(folder, ENABLED)
}

/// Saves the Use tasks choice in `folder`, or forgets it when it is `None`.
pub fn write(folder: &Path, enabled: Option<bool>) -> Result<(), String> {
    write_key(folder, ENABLED, enabled)
}

/// Use tasks, saved as `enabled`.
pub const ENABLED: &str = "enabled";
/// Require approval, saved as `approval`.
pub const APPROVAL: &str = "approval";

/// Require merge, saved as `merge`.
pub const MERGE: &str = "merge";
/// Require merge's target branch, saved as `mergeBranch`.
pub const MERGE_BRANCH: &str = "mergeBranch";

/// The text saved under `key` in `folder`, if any.
pub fn read_text(folder: &Path, key: &str) -> Option<String> {
    saved(folder).get(key)?.as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string)
}

/// Saves `value` under `key` in `folder`, or forgets it when it is `None`
/// or blank.
pub fn write_text(folder: &Path, key: &str, value: Option<&str>) -> Result<(), String> {
    let value = value.map(str::trim).filter(|text| !text.is_empty());
    write_value(folder, key, value.map(|text| json!(text)))
}

/// The choice saved under `key` in `folder`, if one is.
pub fn read_key(folder: &Path, key: &str) -> Option<bool> {
    saved(folder).get(key)?.as_bool()
}

/// Saves `value` under `key` in `folder`, or forgets it when it is `None`,
/// keeping the file's other choices. A file left with no choice is removed.
pub fn write_key(folder: &Path, key: &str, value: Option<bool>) -> Result<(), String> {
    write_value(folder, key, value.map(|on| json!(on)))
}

fn write_value(folder: &Path, key: &str, value: Option<serde_json::Value>) -> Result<(), String> {
    let path = folder.join(FILE);
    let mut choices = saved(folder);
    match value {
        Some(value) => { choices.insert(key.to_string(), value); }
        None => { choices.remove(key); }
    }
    if choices.is_empty() {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", path.display())),
            _ => Ok(()),
        };
    }
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    crate::workbench::provider_defaults::atomic_write(&path, serde_json::Value::Object(choices).to_string().as_bytes())
}

fn saved(folder: &Path) -> serde_json::Map<String, serde_json::Value> {
    fs::read_to_string(folder.join(FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

/// The folder a project's choice is saved in.
pub fn project_folder(data: &Path, root: &Path) -> Option<PathBuf> {
    super::catalog::project_dir(data, root)
}

/// Whether tasks are on for the project in `root` (or the install alone).
pub fn enabled(data: &Path, root: Option<&Path>) -> bool {
    applies(data, root, ENABLED)
}

/// Whether an agent must ask the user before it creates a task, for the
/// project in `root` (or the install alone).
pub fn approval(data: &Path, root: Option<&Path>) -> bool {
    applies(data, root, APPROVAL)
}

/// The target branch a task's commits must reach before it is done, for the
/// project in `root` (or the install alone): `Some` when Require merge is
/// on, holding the branch the user named, or `None` inside for the
/// repository's default branch (`git::base_branch`).
pub fn merge_rule(data: &Path, root: Option<&Path>) -> Option<Option<String>> {
    let on = scoped(data, root, |folder| read_key(folder, MERGE)).unwrap_or(false);
    on.then(|| merge_branch(data, root))
}

/// The target branch the user named, the project's else the install's,
/// whether or not Require merge is on: the Merged badge and `@merge` use it
/// too.
pub fn merge_branch(data: &Path, root: Option<&Path>) -> Option<String> {
    scoped(data, root, |folder| read_text(folder, MERGE_BRANCH))
}

/// `merge_branch` for the project in `root`, read from this install's data
/// folder.
pub fn merge_branch_for(root: &Path) -> Option<String> {
    let data = crate::workbench::library::data_dir().ok()?;
    merge_branch(&data, Some(root))
}

/// `merge_rule` for the project in `root`, read from this install's data
/// folder.
pub fn merge_rule_for(root: &Path) -> Option<Option<String>> {
    let data = crate::workbench::library::data_dir().ok()?;
    merge_rule(&data, Some(root))
}

/// The project's choice under `key`, else the install's; on when neither is set.
fn applies(data: &Path, root: Option<&Path>, key: &str) -> bool {
    scoped(data, root, |folder| read_key(folder, key)).unwrap_or(true)
}

/// What the project's folder says, else what the install's says.
fn scoped<T>(data: &Path, root: Option<&Path>, read: impl Fn(&Path) -> Option<T>) -> Option<T> {
    root.and_then(|root| project_folder(data, root))
        .and_then(|folder| read(&folder))
        .or_else(|| read(data))
}

/// `off_message` for where this process runs.
pub fn off_here() -> String {
    let data = crate::workbench::library::data_dir().unwrap_or_default();
    off_message(&data, std::env::current_dir().ok().as_deref())
}

/// Whether tasks are on where this process runs: the CLI's check, made
/// before it reaches the app.
pub fn here() -> bool {
    let Ok(data) = crate::workbench::library::data_dir() else { return true };
    enabled(&data, std::env::current_dir().ok().as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_unless_a_scope_says_otherwise_and_the_project_wins() {
        let data = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        assert!(enabled(data.path(), Some(root.path())));
        write(data.path(), Some(false)).unwrap();
        assert!(!enabled(data.path(), Some(root.path())));
        let project = project_folder(data.path(), root.path()).unwrap();
        write(&project, Some(true)).unwrap();
        assert!(enabled(data.path(), Some(root.path())));
        write(&project, None).unwrap();
        write(&project, None).unwrap();
        assert!(!enabled(data.path(), Some(root.path())));
        assert!(off_message(data.path(), Some(root.path())).contains("for this app"));
        write(&project, Some(false)).unwrap();
        assert!(off_message(data.path(), Some(root.path())).contains("for this project"));
    }

    #[test]
    fn require_merge_is_off_unless_a_scope_turns_it_on_and_the_project_wins() {
        let data = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let project = project_folder(data.path(), root.path()).unwrap();
        assert_eq!(merge_rule(data.path(), Some(root.path())), None);
        write_text(data.path(), MERGE_BRANCH, Some("main")).unwrap();
        assert_eq!(merge_rule(data.path(), Some(root.path())), None, "a branch alone does not turn it on");
        write_key(data.path(), MERGE, Some(true)).unwrap();
        assert_eq!(merge_rule(data.path(), Some(root.path())), Some(Some("main".into())));
        write_text(&project, MERGE_BRANCH, Some("release")).unwrap();
        assert_eq!(merge_rule(data.path(), Some(root.path())), Some(Some("release".into())));
        write_key(&project, MERGE, Some(false)).unwrap();
        assert_eq!(merge_rule(data.path(), Some(root.path())), None);
        write_text(&project, MERGE_BRANCH, Some("  ")).unwrap();
        assert_eq!(read_text(&project, MERGE_BRANCH), None, "a blank branch is forgotten");
    }
}

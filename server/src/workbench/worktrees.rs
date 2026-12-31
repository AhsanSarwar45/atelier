//! A project's git worktrees (docs/agent-workbench.md, "Worktrees"): the
//! checkouts `git worktree list` knows, their size on disk and whether they
//! hold uncommitted work. The registry moves chats between them and deletes
//! them; this module only reads git and the disk.

use std::path::{Path, PathBuf};

/// One checkout of a project.
#[derive(Clone, Debug, PartialEq)]
pub struct Worktree {
    pub path: PathBuf,
    /// The branch checked out, without `refs/heads/`; None when detached.
    pub branch: Option<String>,
    /// True only for git's main working tree (the first porcelain entry when it
    /// is not a bare repository). Linked worktrees of a bare repository have
    /// `is_main == false`.
    pub is_main: bool,
}

pub(super) async fn git(at: &Path, args: &[&str]) -> Result<String, String> {
    let output = crate::routes::git_output(at, args).await.map_err(|error| format!("git could not run: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// Runs `git worktree list --porcelain -z`, falling back to `--porcelain` when
/// an older git (< 2.36) rejects `-z`.
pub async fn list_output(at: &Path) -> Result<std::process::Output, std::io::Error> {
    let output = crate::routes::git_output(at, &["worktree", "list", "--porcelain", "-z"]).await?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        if output.status.code() == Some(129)
            || err.contains("unknown switch")
            || err.contains("usage:")
        {
            return crate::routes::git_output(at, &["worktree", "list", "--porcelain"]).await;
        }
    }
    Ok(output)
}

/// Parse `git worktree list --porcelain` (either `-z` NUL-delimited or
/// newline-delimited). Bare repository entries are omitted; only git's real
/// main working tree (the first porcelain entry when not bare) is marked
/// `is_main`.
pub fn parse_porcelain(listed: &str) -> Vec<Worktree> {
    let mut trees = Vec::new();
    let mut current: Option<Worktree> = None;
    let mut first_entry = true;
    let lines: Box<dyn Iterator<Item = &str> + '_> = if listed.contains('\0') {
        Box::new(listed.split('\0'))
    } else {
        Box::new(listed.lines())
    };
    for line in lines {
        if let Some(path) = line.strip_prefix("worktree ") {
            trees.extend(current.take());
            let is_main = std::mem::take(&mut first_entry);
            current = Some(Worktree {
                path: PathBuf::from(path),
                branch: None,
                is_main,
            });
        } else if let (Some(branch), Some(tree)) = (line.strip_prefix("branch "), current.as_mut()) {
            tree.branch = Some(branch.strip_prefix("refs/heads/").unwrap_or(branch).to_string());
        } else if line == "bare" {
            current = None;
        }
    }
    trees.extend(current);
    trees
}

/// The checkouts of the repository at `project`, the project's own first.
pub async fn list(project: &Path) -> Result<Vec<Worktree>, String> {
    let output = list_output(project)
        .await
        .map_err(|error| format!("git could not run: {error}"))?;
    if output.status.success() {
        Ok(parse_porcelain(&String::from_utf8_lossy(&output.stdout)))
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// The checkout of `project` that is `folder` or holds it.
pub async fn containing(project: &Path, folder: &Path) -> Result<Option<Worktree>, String> {
    let folder = canonical(folder);
    let mut found: Option<Worktree> = None;
    for tree in list(project).await? {
        let root = canonical(&tree.path);
        let longer = found.as_ref().is_none_or(|best| root.components().count() > canonical(&best.path).components().count());
        if folder.starts_with(&root) && longer {
            found = Some(tree);
        }
    }
    Ok(found)
}

/// The branch a deleted worktree at `folder` most likely had.
///
/// Nothing records a chat's branch, but a worktree made here is named after
/// its branch with each `/` written as `-` (`feature/x` lives in `feature-x`),
/// so the local branch whose name gives the folder's name is the one.
pub async fn branch_for_folder(project: &Path, folder: &Path) -> Option<String> {
    let name = folder.file_name()?.to_string_lossy().to_string();
    let listed = git(project, &["for-each-ref", "--format=%(refname:short)", "refs/heads"]).await.ok()?;
    let branches: Vec<&str> = listed.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    branches
        .iter()
        .find(|branch| **branch == name)
        .or_else(|| branches.iter().find(|branch| branch.replace(['/', '\\'], "-") == name))
        .map(|branch| branch.to_string())
}

/// Make the worktree at `folder` again, on `branch`.
///
/// A folder removed manually is still listed by git and would refuse the add,
/// so stale entries are pruned first. A branch deleted with its worktree is
/// made again from the project's current commit.
pub async fn recreate(project: &Path, folder: &Path, branch: &str) -> Result<(), String> {
    let branch = branch.trim();
    if branch.is_empty() || branch.starts_with('-') {
        return Err(format!("{branch:?} is not a branch name"));
    }
    if folder.exists() {
        return Err(format!("{} already exists", folder.display()));
    }
    git(project, &["worktree", "prune"]).await?;
    if let Some(parent) = folder.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("Cannot create {}: {error}", parent.display()))?;
    }
    let place = folder.display().to_string();
    let known = git(project, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")]).await.is_ok();
    if known {
        git(project, &["worktree", "add", &place, branch]).await?;
    } else {
        git(project, &["worktree", "add", "-b", branch, &place]).await?;
    }
    Ok(())
}

pub fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Whether the checkout has uncommitted changes, untracked files included.
pub async fn dirty(tree: &Path) -> bool {
    git(tree, &["status", "--porcelain"]).await.map(|status| !status.trim().is_empty()).unwrap_or(false)
}

/// Per-instance cache and single-flight gate for worktree disk measurements.
///
/// A size is only ever measured because somebody asked (`measure`): walking a
/// checkout reads every file's metadata, millions of them with `node_modules`
/// and a build folder, and must never happen because a screen opened.
#[derive(Default)]
pub struct SizeCache {
    measured: std::sync::Mutex<std::collections::HashMap<PathBuf, (u64, std::time::Instant)>>,
    measuring: std::sync::Mutex<
        std::collections::HashMap<PathBuf, std::sync::Arc<tokio::sync::Mutex<()>>>,
    >,
}

impl SizeCache {
    /// The size `tree` was last measured at, if it ever was.
    pub fn measured(&self, tree: &Path) -> Option<u64> {
        self.measured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(tree)
            .map(|(bytes, _)| *bytes)
    }

    /// Measure the bytes the checkout's files take, without the repository's own
    /// `.git` (shared by every checkout), without the checkouts in `inside` that
    /// sit within it, and without following links. The size is kept for
    /// [`Self::measured`].
    pub async fn measure(&self, tree: &Path, inside: Vec<PathBuf>) -> u64 {
        let asked = std::time::Instant::now();
        let gate = self
            .measuring
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(tree.to_path_buf())
            .or_default()
            .clone();
        let _turn = gate.lock().await;
        // A walk that finished while this ask waited answers it too.
        if let Some((bytes, at)) = self
            .measured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(tree)
        {
            if *at >= asked {
                return *bytes;
            }
        }
        let walked = tree.to_path_buf();
        let bytes = tokio::task::spawn_blocking(move || folder_size(&walked, &inside, true))
            .await
            .unwrap_or(0);
        self.measured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(tree.to_path_buf(), (bytes, std::time::Instant::now()));
        bytes
    }
}

fn folder_size(folder: &Path, inside: &[PathBuf], top: bool) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else { return 0 };
    let mut total = 0;
    for entry in entries.flatten() {
        if top && entry.file_name() == ".git" {
            continue;
        }
        let Ok(meta) = entry.path().symlink_metadata() else { continue };
        if meta.is_dir() {
            let path = entry.path();
            if inside.contains(&path) {
                continue;
            }
            total += folder_size(&path, inside, false);
        } else {
            total += meta.len();
        }
    }
    total
}

/// Remove the checkout (`--force` throws its uncommitted work away). Its
/// branch is kept.
pub async fn remove(project: &Path, tree: &Path, force: bool) -> Result<(), String> {
    let shown = tree.display().to_string();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&shown);
    git(project, &args).await.map(|_| ())
}

/// A branch name made from some words: lower case letters and digits, joined
/// by hyphens, at most six words and 48 characters.
pub fn branch_slug(words: &str) -> String {
    let mut slug = String::new();
    for word in words
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .take(6)
    {
        if !slug.is_empty() && slug.len() + 1 + word.len() > 48 {
            break;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.push_str(&word);
    }
    slug.chars().take(48).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nul_delimited_porcelain_worktrees() {
        let output = concat!(
            "worktree /repo/my project\0",
            "HEAD 1111111\0",
            "branch refs/heads/main\0",
            "\0",
            "worktree /repo/my project/worktrees/feat-a\0",
            "HEAD 2222222\0",
            "branch refs/heads/feat/a\0",
            "\0",
            "worktree /repo/my project/worktrees/detached\0",
            "HEAD 3333333\0",
            "detached\0",
            "\0"
        );
        assert_eq!(
            parse_porcelain(output),
            vec![
                Worktree {
                    path: PathBuf::from("/repo/my project"),
                    branch: Some("main".to_string()),
                    is_main: true,
                },
                Worktree {
                    path: PathBuf::from("/repo/my project/worktrees/feat-a"),
                    branch: Some("feat/a".to_string()),
                    is_main: false,
                },
                Worktree {
                    path: PathBuf::from("/repo/my project/worktrees/detached"),
                    branch: None,
                    is_main: false,
                },
            ]
        );
    }

    #[test]
    fn parses_newline_porcelain_and_skips_bare_entries() {
        let output = "\
worktree /repo.git
bare

worktree /repo/main
HEAD 1111111
branch refs/heads/main

worktree /repo/other
HEAD 2222222
branch refs/custom/topic
";
        assert_eq!(
            parse_porcelain(output),
            vec![
                Worktree {
                    path: PathBuf::from("/repo/main"),
                    branch: Some("main".to_string()),
                    is_main: false,
                },
                Worktree {
                    path: PathBuf::from("/repo/other"),
                    branch: Some("refs/custom/topic".to_string()),
                    is_main: false,
                },
            ]
        );
    }

    #[tokio::test]
    async fn size_cache_instances_are_isolated() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("data.bin"), vec![1u8; 2048]).unwrap();
        let first = SizeCache::default();
        let second = SizeCache::default();

        assert_eq!(first.measured(dir.path()), None);
        let bytes = first.measure(dir.path(), Vec::new()).await;
        assert_eq!(bytes, 2048);
        assert_eq!(first.measured(dir.path()), Some(2048));
        assert_eq!(second.measured(dir.path()), None);
    }
}

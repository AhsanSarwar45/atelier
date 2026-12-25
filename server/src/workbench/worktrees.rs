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
    /// The project's own folder: the first checkout git lists.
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

/// The checkouts of the repository at `project`, the project's own first.
pub async fn list(project: &Path) -> Result<Vec<Worktree>, String> {
    let listed = git(project, &["worktree", "list", "--porcelain", "-z"]).await?;
    let mut trees = Vec::new();
    let mut current: Option<Worktree> = None;
    for line in listed.split(char::from(0)) {
        if let Some(path) = line.strip_prefix("worktree ") {
            trees.extend(current.take());
            current = Some(Worktree { path: PathBuf::from(path), branch: None, is_main: trees.is_empty() });
        } else if let (Some(branch), Some(tree)) = (line.strip_prefix("branch "), current.as_mut()) {
            tree.branch = Some(branch.strip_prefix("refs/heads/").unwrap_or(branch).to_string());
        } else if line == "bare" {
            current = None;
        }
    }
    trees.extend(current);
    Ok(trees)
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

/// Sizes measured so far, by checkout, with when each was measured. A size is
/// only ever measured because somebody asked (`measure`): walking a checkout
/// reads every file's metadata, millions of them with `node_modules` and a
/// build folder, and must never happen because a screen opened.
static MEASURED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, (u64, std::time::Instant)>>> =
    std::sync::LazyLock::new(Default::default);

/// One gate per checkout, so asking again while it is measured waits for that
/// walk instead of starting a second one.
static MEASURING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, std::sync::Arc<tokio::sync::Mutex<()>>>>> =
    std::sync::LazyLock::new(Default::default);

/// The size `tree` was last measured at, if it ever was.
pub fn measured(tree: &Path) -> Option<u64> {
    MEASURED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(tree).map(|(bytes, _)| *bytes)
}

/// Measure the bytes the checkout's files take, without the repository's own
/// `.git` (shared by every checkout), without the checkouts in `inside` that
/// sit within it, and without following links. The size is kept for
/// `measured`.
pub async fn measure(tree: &Path, inside: Vec<PathBuf>) -> u64 {
    let asked = std::time::Instant::now();
    let gate = MEASURING.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).entry(tree.to_path_buf()).or_default().clone();
    let _turn = gate.lock().await;
    // A walk that finished while this ask waited answers it too.
    if let Some((bytes, at)) = MEASURED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(tree) {
        if *at >= asked {
            return *bytes;
        }
    }
    let walked = tree.to_path_buf();
    let bytes = tokio::task::spawn_blocking(move || folder_size(&walked, &inside, true)).await.unwrap_or(0);
    MEASURED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(tree.to_path_buf(), (bytes, std::time::Instant::now()));
    bytes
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

/// The folder Claude keeps a conversation under: the working folder with
/// every character that is not a letter or digit written as `-`.
pub fn claude_folder(config: &Path, cwd: &Path) -> PathBuf {
    let name: String = cwd.display().to_string().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    config.join("projects").join(name)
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

//! A project's settings are kept in one place: its folder in Atelier's data
//! folder. Settings an older version saved in the repository's `.atelier` are
//! imported once, the repository stays as it was, and every worktree follows
//! the same settings. Run on the real app, with a data folder and a
//! repository of the test's own.
use crate::done_needs_merge::{git, start_with};
use atelier::project_manifest;
use atelier::workbench::tasks::switch;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Child;

struct App {
    running: Child,
    port: u16,
    data: PathBuf,
    repo: PathBuf,
    /// Another worktree of the repository, on branch `work`.
    work: PathBuf,
    project: String,
    _scratch: tempfile::TempDir,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.running.kill();
        let _ = self.running.wait();
    }
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Every file below `folder` with its text.
fn files(folder: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            found.push((path, text));
        }
    }
    found
}

/// A repository whose settings are committed in `.atelier`, a second
/// worktree of it, and the app started on both. `before` arranges more files
/// first; it is given the repository and the project's folder in the data
/// folder.
async fn app(before: impl FnOnce(&Path, &Path)) -> App {
    let scratch = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(scratch.path()).unwrap();
    let (data, home, repo, work) = (root.join("data"), root.join("home"), root.join("repo"), root.join("repo-work"));
    for folder in [&data, &home, &repo] {
        std::fs::create_dir_all(folder).unwrap();
    }
    crate::database_fixture::seed(&data);
    git(&repo, &["init", "-q", "-b", "main"]);
    let mut manifest = project_manifest::named("Location test");
    manifest.project.summary = "current summary".into();
    let path = repo.join(".atelier/project.toml");
    project_manifest::write_atomic(&path, &manifest).unwrap();
    project_manifest::write_instructions(&path, "current instructions").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "project"]);
    git(&repo, &["worktree", "add", "-q", "-b", "work", work.to_str().unwrap()]);
    let central = project_manifest::personal_folder(&repo, &data);
    before(&repo, &central);
    let (running, port) = start_with(&data, &home, &[]);
    let created: Value = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{port}/api/projects"))
        .json(&json!({"name": "Location test", "path": repo.display().to_string()}))
        .send().await.unwrap().json().await.unwrap();
    let project = created["id"].as_str().expect("the project registers").to_string();
    App { running, port, data, repo, work, project, _scratch: scratch }
}

impl App {
    fn central(&self) -> PathBuf {
        project_manifest::personal_folder(&self.repo, &self.data)
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// Require merge as the project's settings show it.
    async fn merge(&self) -> Value {
        let read: Value = reqwest::get(self.url(&format!("/api/workbench/tasks-switch?project={}", self.project)))
            .await.unwrap().json().await.unwrap();
        read["merge"]["project"].clone()
    }

    /// The user turns Require merge on, off, or back to the app's own (null).
    async fn set_merge(&self, enabled: Value) {
        let answer = reqwest::Client::new()
            .put(self.url(&format!("/api/workbench/tasks-switch?project={}", self.project)))
            .json(&json!({"scope": "project", "setting": "merge", "enabled": enabled}))
            .send().await.unwrap();
        assert!(answer.status().is_success(), "Require merge was not saved: {}", answer.status());
    }

    /// The project's settings as its settings page reads them.
    async fn settings(&self) -> Value {
        reqwest::get(self.url(&format!("/api/projects/{}/settings", self.project))).await.unwrap().json().await.unwrap()
    }

    /// What the Git panel would list.
    fn changes(&self) -> String {
        git(&self.repo, &["status", "--porcelain", "--untracked-files=all"])
    }
}

/// Everything a project's settings can hold besides its manifest.
const SHARED: [(&str, &str); 6] = [
    ("task-types.json", r#"{"types":{},"changes":[]}"#),
    ("workflows.json", r#"{"workflows":[]}"#),
    ("library.json", r#"{"items":[],"overrides":{}}"#),
    ("skills/review/SKILL.md", "---\nname: review\ndescription: Review\n---\nReview it.\n"),
    ("skills/review/notes.md", "notes"),
    ("tasks.json", r#"{"merge":true,"mergeBranch":"release"}"#),
];

fn put_shared(repo: &Path) {
    for (name, text) in SHARED {
        write(&repo.join(".atelier").join(name), text);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_in_the_repository_are_imported_and_left_there() {
    // Not committed: files nothing could bring back.
    let app = app(|repo, _| put_shared(repo)).await;
    let before = files(&app.repo.join(".atelier"));
    // A worktree is read first. It has none of these files.
    assert_eq!(switch::merge_rule(&app.data, Some(&app.work)), Some(Some("release".into())), "Require merge was lost for a worktree");
    let settings = app.settings().await;
    assert_eq!(settings["manifest"]["project"]["summary"], "current summary");
    assert_eq!(settings["instructions"], "current instructions");
    assert_eq!(app.merge().await, true);
    for (name, text) in SHARED {
        assert_eq!(std::fs::read_to_string(app.central().join(name)).unwrap_or_default(), text, "{name} was not imported");
    }
    assert_eq!(files(&app.repo.join(".atelier")), before, "the import changed the repository");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_reaches_every_worktree_and_never_the_repository() {
    let app = app(|_, _| {}).await;
    app.set_merge(json!(true)).await;
    let mut changed = app.settings().await["manifest"].clone();
    changed["instructions"] = json!("changed instructions");
    let saved = reqwest::Client::new()
        .patch(app.url(&format!("/api/projects/{}/settings", app.project)))
        .json(&changed)
        .send().await.unwrap();
    assert!(saved.status().is_success(), "{}", saved.status());
    for root in [&app.repo, &app.work] {
        assert_eq!(project_manifest::locate(root, &app.data).unwrap().instructions, "changed instructions", "{}", root.display());
        assert_eq!(switch::merge_rule(&app.data, Some(root)), Some(None), "{}", root.display());
    }
    assert_eq!(app.changes(), "", "a settings change shows up in the repository");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_repository_is_ignored_after_the_import() {
    let app = app(|repo, _| {
        put_shared(repo);
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-q", "-m", "choices"]);
    }).await;
    assert_eq!(app.merge().await, true, "the committed choice was lost");
    app.set_merge(Value::Null).await;
    assert_eq!(app.merge().await, Value::Null, "the committed file brought back a choice the user cleared");
    // A pull or a checkout brings other files, in the main folder and in a worktree.
    for root in [&app.repo, &app.work] {
        write(&root.join(".atelier/instructions.md"), "from a branch");
        assert_eq!(project_manifest::locate(root, &app.data).unwrap().instructions, "current instructions", "{}", root.display());
    }
    // And the files can be deleted.
    std::fs::remove_dir_all(app.repo.join(".atelier")).unwrap();
    assert_eq!(app.settings().await["instructions"], "current instructions");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_copy_in_the_data_folder_is_kept_aside() {
    let app = app(|_, central| {
        let mut old = project_manifest::named("Old name");
        old.project.summary = "old summary".into();
        project_manifest::write_atomic(&central.join("project.toml"), &old).unwrap();
        write(&central.join("instructions.md"), "old instructions");
        write(&central.join("skills/old-skill/SKILL.md"), "old skill");
        write(&central.join("memory/a-fact.md"), "a memory");
    }).await;
    let settings = app.settings().await;
    assert_eq!(settings["manifest"]["project"]["summary"], "current summary");
    assert_eq!(settings["instructions"], "current instructions");
    let central = app.central();
    assert!(!central.join("skills/old-skill").exists(), "a skill of the old copy came back");
    assert_eq!(std::fs::read_to_string(central.join("memory/a-fact.md")).unwrap(), "a memory", "the project's memory moved");
    let kept = files(&central.join("replaced-settings"));
    for old in ["old summary", "old instructions", "old skill"] {
        assert!(kept.iter().any(|(_, text)| text.contains(old)), "the old copy's {old:?} was deleted");
    }
}

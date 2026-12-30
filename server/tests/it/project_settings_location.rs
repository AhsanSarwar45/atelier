//! Where a project's settings are kept. The user's own choices for tasks
//! stay in Atelier's data folder. What a project shares follows its Settings
//! location, and a change of location carries all of it. Run on the real app,
//! with a data folder and a repository of the test's own.
use crate::done_needs_merge::{git, start_with};
use atelier::project_manifest::{self, ManifestStorage};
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
    let path = project_manifest::create(&repo, &data, ManifestStorage::Repository, &manifest).unwrap();
    project_manifest::write_instructions(&path, "current instructions").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "project"]);
    git(&repo, &["worktree", "add", "-q", "-b", "work", work.to_str().unwrap()]);
    let central = project_manifest::personal_path(&repo, &data).parent().unwrap().to_path_buf();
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
        project_manifest::personal_path(&self.repo, &self.data).parent().unwrap().to_path_buf()
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// The user turns Require merge on for the project.
    async fn require_merge(&self) {
        let answer = reqwest::Client::new()
            .put(self.url(&format!("/api/workbench/tasks-switch?project={}", self.project)))
            .json(&json!({"scope": "project", "setting": "merge", "enabled": true}))
            .send().await.unwrap();
        assert!(answer.status().is_success(), "Require merge was not saved: {}", answer.status());
    }

    /// Require merge as the project's settings show it.
    async fn merge(&self) -> Value {
        let read: Value = reqwest::get(self.url(&format!("/api/workbench/tasks-switch?project={}", self.project)))
            .await.unwrap().json().await.unwrap();
        read["merge"]["project"].clone()
    }

    /// The user changes Settings location; returns the project's settings.
    async fn move_to(&self, storage: &str) -> Value {
        let answer = reqwest::Client::new()
            .post(self.url(&format!("/api/projects/{}/settings/move", self.project)))
            .json(&json!({"storage": storage}))
            .send().await.unwrap();
        let status = answer.status();
        let read: Value = answer.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "the settings did not move to {storage}: {status} {read}");
        read
    }

    /// What the Git panel would list.
    fn changes(&self) -> String {
        git(&self.repo, &["status", "--porcelain", "--untracked-files=all"])
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_choice_for_tasks_never_reaches_the_repository() {
    let app = app(|_, _| {}).await;
    app.require_merge().await;
    assert_eq!(app.changes(), "", "Require merge shows up as a change in the repository");
    assert_eq!(app.merge().await, true);
    assert!(app.central().join("tasks.json").is_file(), "Require merge is not in the project's folder in the data folder");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_worktree_follows_the_same_choices_for_tasks() {
    let app = app(|_, _| {}).await;
    app.require_merge().await;
    assert_eq!(switch::merge_rule(&app.data, Some(&app.repo)), Some(None));
    assert_eq!(switch::merge_rule(&app.data, Some(&app.work)), Some(None), "a chat in a worktree does not see Require merge");
}

#[tokio::test(flavor = "multi_thread")]
async fn choices_saved_in_the_repository_before_are_carried_over() {
    let app = app(|repo, _| write(&repo.join(".atelier/tasks.json"), r#"{"merge":true,"mergeBranch":"release"}"#)).await;
    // The worktree is read first: it has no copy, and must find the one the main folder has.
    assert_eq!(switch::merge_rule(&app.data, Some(&app.work)), Some(Some("release".into())), "Require merge was lost for a worktree");
    assert_eq!(app.merge().await, true, "Require merge was lost");
    assert_eq!(app.changes(), "", "tasks.json is still in the repository");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_committed_choice_is_read_once_and_left_in_the_repository() {
    let app = app(|repo, _| {
        write(&repo.join(".atelier/tasks.json"), r#"{"merge":true}"#);
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-q", "-m", "choice"]);
    }).await;
    assert_eq!(app.merge().await, true, "the committed choice was lost");
    assert_eq!(app.changes(), "", "a committed file was deleted");
    // Cleared by the user, so the committed file does not bring it back.
    let cleared = reqwest::Client::new()
        .put(app.url(&format!("/api/workbench/tasks-switch?project={}", app.project)))
        .json(&json!({"scope": "project", "setting": "merge", "enabled": null}))
        .send().await.unwrap();
    assert!(cleared.status().is_success());
    assert_eq!(app.merge().await, Value::Null, "the committed file brought back a choice the user cleared");
    assert_eq!(app.changes(), "", "clearing the choice changed the repository");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_over_an_old_copy_keeps_the_current_settings_and_the_old_copy() {
    let app = app(|_, central| {
        let mut old = project_manifest::named("Old name");
        old.project.summary = "old summary".into();
        project_manifest::write_atomic(&central.join("project.toml"), &old).unwrap();
        write(&central.join("instructions.md"), "old instructions");
        write(&central.join("skills/old-skill/SKILL.md"), "old skill");
        write(&central.join("memory/a-fact.md"), "a memory");
    }).await;
    let moved = app.move_to("personal").await;
    assert_eq!(moved["storage"], "personal");
    assert_eq!(moved["manifest"]["project"]["summary"], "current summary");
    assert_eq!(moved["instructions"], "current instructions");
    let central = app.central();
    assert!(!central.join("skills/old-skill").exists(), "a skill of the old copy came back");
    assert_eq!(std::fs::read_to_string(central.join("memory/a-fact.md")).unwrap(), "a memory", "the project's memory moved");
    let kept = files(&central);
    for old in ["old summary", "old instructions", "old skill"] {
        assert!(kept.iter().any(|(_, text)| text.contains(old)), "the old copy's {old:?} was deleted");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_carries_everything_the_project_shares() {
    let shared = [
        ("task-types.json", r#"{"types":{},"changes":[]}"#),
        ("workflows.json", r#"{"workflows":[]}"#),
        ("library.json", r#"{"items":[],"overrides":{}}"#),
        ("skills/review/SKILL.md", "---\nname: review\ndescription: Review\n---\nReview it.\n"),
        ("skills/review/notes.md", "notes"),
    ];
    let app = app(|repo, _| {
        for (name, text) in shared {
            write(&repo.join(".atelier").join(name), text);
        }
    }).await;
    app.require_merge().await;
    let central = app.central();
    app.move_to("personal").await;
    for (name, text) in shared {
        assert_eq!(std::fs::read_to_string(central.join(name)).unwrap_or_default(), text, "{name} stayed behind in the repository");
    }
    assert_eq!(files(&app.repo.join(".atelier")), vec![], "files stayed behind in the repository");
    app.move_to("repository").await;
    for (name, text) in shared {
        assert_eq!(std::fs::read_to_string(app.repo.join(".atelier").join(name)).unwrap_or_default(), text, "{name} stayed behind in the data folder");
    }
    assert!(!app.repo.join(".atelier/tasks.json").exists(), "the user's choices for tasks moved to the repository");
    assert_eq!(app.merge().await, true, "Require merge was lost in the moves");
}

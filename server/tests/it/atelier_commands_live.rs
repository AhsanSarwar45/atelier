//! The commands that reach the running app, run the way an agent runs them:
//! the real program started on a data folder of the test's own, and the
//! `atelier` command typed in the project's folder.
use atelier::project_manifest;
use atelier::workbench::{actor::ChatDb, store::Session};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

struct App {
    running: Child,
    port: u16,
    data: PathBuf,
    repo: PathBuf,
    _scratch: tempfile::TempDir,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.running.kill();
        let _ = self.running.wait();
    }
}

fn clean(program: &mut Command) -> &mut Command {
    for (name, _) in std::env::vars() {
        if name.starts_with("ATELIER_") || name.starts_with("BEADS_WEB_") {
            program.env_remove(name);
        }
    }
    program
}

fn git(cwd: &Path, args: &[&str]) {
    let out = Command::new("git").arg("-C").arg(cwd)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "user.name=Test", "-c", "user.email=test@example.test", "-c", "commit.gpgsign=false"])
        .args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn chat(id: &str, title: &str, folder: &Path) -> Session {
    let folder = folder.display().to_string();
    serde_json::from_value(json!({
        "id": id, "provider": "claude", "externalId": null, "projectId": "live-project",
        "projectPath": folder, "cwd": folder, "model": null, "permissionMode": "default",
        "effort": null, "collaborationMode": null, "profile": null, "title": title,
        "state": "idle", "origin": "app",
        "createdAt": "2026-11-14T00:00:00.000Z", "lastActiveAt": "2026-11-14T00:00:00.000Z",
        "lastSpokeAt": null, "begunBy": "person",
    })).unwrap()
}

/// A git project with one commit, set up as an Atelier project, one chat kept
/// in its database, and the app started on it.
async fn app() -> App {
    let scratch = tempfile::tempdir().unwrap();
    let data = scratch.path().join("data");
    let home = scratch.path().join("home");
    let repo = scratch.path().join("repo");
    for folder in [&data, &home, &repo] {
        std::fs::create_dir_all(folder).unwrap();
    }
    crate::database_fixture::seed(&data);
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    project_manifest::create(&repo, &data, &project_manifest::named("Live test")).unwrap();
    {
        let database = ChatDb::open(&data.join("workbench.db")).unwrap();
        database.create_session(chat("chat-live-1", "Fix the login page", &repo)).await.unwrap();
    }

    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut running = clean(&mut Command::new(env!("CARGO_BIN_EXE_atelier")))
        .args(["run", "--no-browser"])
        .envs(crate::no_installed_programs())
        .env("ATELIER_DATA_DIR", &data)
        .env("XDG_DATA_HOME", &data)
        .env("HOME", &home)
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("CODEX_HOME", home.join(".codex"))
        .env("BEADS_WEB_HOST", "127.0.0.1")
        .env("BEADS_WEB_PORT", port.to_string())
        .env("ATELIER_PORT", port.to_string())
        .stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().unwrap();
    let out = running.stdout.take().unwrap();
    let (tell, said) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if tell.send(line).is_err() {
                return;
            }
        }
    });
    loop {
        let line = said.recv_timeout(Duration::from_secs(90)).expect("the app says Ready.");
        if line.contains("Ready.") {
            break;
        }
    }
    let app = App { running, port, data, repo, _scratch: scratch };
    let created = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}/api/projects", app.port))
        .json(&json!({"name": "Live test", "path": app.repo.display().to_string()}))
        .send().await.unwrap();
    assert!(created.status().is_success(), "the project registers: {}", created.status());
    app
}

impl App {
    fn atelier(&self, args: &[&str], stdin: Option<&str>) -> Output {
        self.atelier_in(&self.repo, args, stdin)
    }

    fn atelier_in(&self, cwd: &Path, args: &[&str], stdin: Option<&str>) -> Output {
        let mut child = clean(&mut Command::new(env!("CARGO_BIN_EXE_atelier")))
            .args(args).current_dir(cwd)
            .env("ATELIER_DATA_DIR", &self.data)
            .env("ATELIER_PORT", self.port.to_string())
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        if let Some(text) = stdin {
            input.write_all(text.as_bytes()).unwrap();
        }
        drop(input);
        child.wait_with_output().unwrap()
    }

    fn ok(&self, args: &[&str], stdin: Option<&str>) -> String {
        let out = self.atelier(args, stdin);
        assert!(out.status.success(), "atelier {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn refused(&self, args: &[&str], stdin: Option<&str>) -> String {
        let out = self.atelier(args, stdin);
        assert!(!out.status.success(), "atelier {args:?} should be refused; it said {}", String::from_utf8_lossy(&out.stdout));
        String::from_utf8_lossy(&out.stderr).into_owned()
    }
}

fn review_flow(route_to: &str) -> String {
    json!({
        "id": "review", "name": "Review pull request", "enabled": true,
        "trigger": {"kind": "manual"},
        "stages": [
            {"id": "look", "name": "Look it over", "kind": "agent", "prompt": "Review {{item.identifier}}",
             "routes": [{"outcome": "done", "to": route_to}]},
            {"id": "ship", "name": "Ship it", "kind": "approval", "prompt": "Merge?", "routes": []}
        ]
    }).to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_lists_shows_saves_and_deletes_workflows() {
    let app = app().await;
    assert!(app.ok(&["workflow", "list"], None).contains("No workflows"));
    app.ok(&["workflow", "save"], Some(&review_flow("ship")));
    let listed = app.ok(&["workflow", "list"], None);
    assert!(listed.contains("review") && listed.contains("Review pull request"), "{listed}");
    let shown = app.ok(&["workflow", "show", "review"], None);
    assert!(shown.contains("Look it over") && shown.contains("Ship it") && shown.contains("done → ship"), "{shown}");

    // Saving the same ID again replaces it rather than adding a second.
    app.ok(&["workflow", "save"], Some(&review_flow("ship").replace("Review pull request", "Review a PR")));
    let listed = app.ok(&["workflow", "list"], None);
    assert!(listed.contains("Review a PR") && !listed.contains("Review pull request"), "{listed}");

    // Editing: the JSON `show --json` prints is what `save` takes back.
    let shown: serde_json::Value = serde_json::from_str(&app.ok(&["workflow", "show", "review", "--json"], None)).unwrap();
    assert_eq!(shown["name"], "Review a PR");
    let mut edited = shown.clone();
    edited["name"] = "Review and ship".into();
    app.ok(&["workflow", "save"], Some(&edited.to_string()));
    assert!(app.ok(&["workflow", "show", "review"], None).contains("Review and ship"));

    assert!(app.refused(&["workflow", "save"], Some(&review_flow("nowhere"))).contains("nowhere"));
    assert!(app.refused(&["workflow", "save"], Some("not json")).contains("JSON"));
    assert!(app.refused(&["workflow", "show", "missing"], None).contains("missing"));
    assert!(app.refused(&["workflow", "show"], None).contains("ATELIER_CHAT_SESSION_ID"), "show without an ID is the run's own workflow");

    assert!(app.ok(&["workflow", "runs"], None).contains("No workflow runs"));
    assert!(app.refused(&["workflow", "start", "missing"], None).contains("missing"));
    assert!(app.refused(&["workflow", "stop", "run-missing"], None).contains("run-missing"));

    app.ok(&["workflow", "delete", "review"], None);
    assert!(app.ok(&["workflow", "list"], None).contains("No workflows"));
    assert!(app.refused(&["workflow", "delete", "review"], None).contains("review"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_lists_reads_and_renames_chats() {
    let app = app().await;
    let listed = app.ok(&["chat", "list"], None);
    assert!(listed.contains("chat-live-1") && listed.contains("Fix the login page"), "{listed}");
    app.ok(&["chat", "read", "chat-live-1"], None);
    app.ok(&["chat", "rename", "chat-live-1", "Login fix"], None);
    assert!(app.ok(&["chat", "list"], None).contains("Login fix"));
    assert!(app.refused(&["chat", "rename", "chat-missing", "x"], None).contains("chat-missing"));
    assert!(app.refused(&["chat", "rename", "chat-live-1"], None).contains("usage"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_lists_projects_and_reads_its_own() {
    let app = app().await;
    let listed = app.ok(&["project", "list"], None);
    assert!(listed.contains("Live test") && listed.contains(&app.repo.display().to_string()), "{listed}");
    let shown = app.ok(&["project", "show"], None);
    assert!(shown.contains("Live test"), "{shown}");
    let elsewhere = tempfile::tempdir().unwrap();
    let out = app.atelier_in(elsewhere.path(), &["project", "show"], None);
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("not in a project"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_lists_and_deletes_worktrees() {
    let app = app().await;
    let worktree = app.repo.parent().unwrap().join("repo-job");
    git(&app.repo, &["worktree", "add", "-q", "-b", "job", worktree.to_str().unwrap()]);
    let listed = app.ok(&["worktree", "list"], None);
    assert!(listed.contains(worktree.to_str().unwrap()) && listed.contains("job"), "{listed}");
    app.ok(&["worktree", "delete", worktree.to_str().unwrap()], None);
    assert!(!worktree.exists(), "the worktree folder has been removed");
    assert!(!app.ok(&["worktree", "list"], None).contains(worktree.to_str().unwrap()));
    assert!(app.refused(&["worktree", "delete", app.repo.to_str().unwrap()], None).contains("main"), "the project's own folder is not a worktree to delete");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_changes_the_project_settings_it_names() {
    let app = app().await;
    let set = |changes: Value| app.ok(&["project", "set"], Some(&changes.to_string()));
    set(json!({"instructions": "Run the tests.", "manifest": {"tasks": {"visual_files": [".tsx"], "test_command": "npm test"}}}));
    set(json!({"manifest": {"project": {"summary": "A summary"}, "tasks": {"visual_files": []}}}));
    let shown = app.ok(&["project", "show"], None);
    let settings: Value = serde_json::from_str(&shown[shown.find('{').unwrap()..]).unwrap();
    assert_eq!(settings["manifest"]["project"], json!({"display_name": "Live test", "summary": "A summary"}));
    assert_eq!(settings["manifest"]["tasks"], json!({"test_command": "npm test"}), "only what was named changes");
    assert_eq!(settings["instructions"], "Run the tests.");
    // What `project show` prints is accepted as it is.
    set(settings.clone());

    let refused = |changes: Value| app.refused(&["project", "set"], Some(&changes.to_string()));
    assert!(refused(json!({"manifest": {"tasks": {"test_comand": "npm test"}}})).contains("manifest.tasks.test_comand"));
    assert!(refused(json!({"summary": "misplaced"})).contains("summary"));
    assert!(refused(json!({"manifest": {"project": {"display_name": " "}}})).contains("display_name"));
    let after = app.ok(&["project", "show"], None);
    assert_eq!(after, shown, "a refused change was saved");
    assert!(!app.repo.join(".atelier").exists(), "a change was written to the project's folder");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_saves_shows_and_deletes_library_items() {
    let app = app().await;
    let item = json!({"id": "deploy-notes", "name": "Deploy notes", "kind": "instruction",
        "content": "Never ship on a Friday."}).to_string();
    app.ok(&["library", "save", "--scope", "project"], Some(&item));
    assert!(app.ok(&["library", "list"], None).contains("deploy-notes"));
    assert!(app.ok(&["library", "show", "deploy-notes"], None).contains("Never ship on a Friday."));
    app.ok(&["library", "save", "--scope", "project"], Some(&item.replace("Friday", "Monday")));
    assert!(app.ok(&["library", "show", "deploy-notes"], None).contains("Never ship on a Monday."));
    assert!(app.refused(&["library", "save", "--scope", "project"], Some(r#"{"id":"x"}"#)).contains("name"));
    app.ok(&["library", "delete", "deploy-notes", "--scope", "project"], None);
    assert!(!app.ok(&["library", "list"], None).contains("deploy-notes"));
    assert!(app.refused(&["library", "show", "deploy-notes"], None).contains("deploy-notes"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_reads_and_writes_settings_but_not_remote_access() {
    let app = app().await;
    let listed = app.ok(&["settings", "list"], None);
    for name in ["new-chat", "search", "memory", "update", "commit-message", "limits"] {
        assert!(listed.contains(name), "settings list names {name}: {listed}");
    }
    let search: Value = serde_json::from_str(&app.ok(&["settings", "get", "search"], None)).expect("settings get prints JSON");
    assert!(search.is_object());
    app.ok(&["settings", "set", "search"], Some(&search.to_string()));
    let again: Value = serde_json::from_str(&app.ok(&["settings", "get", "search"], None)).unwrap();
    assert_eq!(again, search);
    assert!(app.refused(&["settings", "get", "nope"], None).contains("nope"));
    assert!(app.refused(&["settings", "set", "remote"], Some("{}")).contains("the user"));
}

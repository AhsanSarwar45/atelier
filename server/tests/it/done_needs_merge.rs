//! The user's "Require merge" task setting (docs/tasks.md, "Require
//! merge"): with it on, a task with commits is done only once every commit
//! is in the target branch. Run the way an agent and the user meet it: the
//! real app on a data folder of the test's own, the `atelier task` commands
//! typed in a chat's worktree, the user's settings and approvals sent over
//! HTTP.
use atelier::project_manifest::{self, ManifestStorage};
use atelier::workbench::{actor::ChatDb, store::Session};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

pub(crate) const CHAT: &str = "chat-merge-1";

struct App {
    running: Child,
    port: u16,
    data: PathBuf,
    repo: PathBuf,
    /// The chat's worktree, on branch `work`.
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

fn clean(program: &mut Command) -> &mut Command {
    for (name, _) in std::env::vars() {
        if name.starts_with("ATELIER_") || name.starts_with("BEADS_WEB_") {
            program.env_remove(name);
        }
    }
    program
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(cwd)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "user.name=Test", "-c", "user.email=test@example.test", "-c", "commit.gpgsign=false"])
        .args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub(crate) fn chat(folder: &Path, project: &Path, id: &str) -> Session {
    serde_json::from_value(json!({
        "id": CHAT, "provider": "claude", "externalId": null, "projectId": id,
        "projectPath": project.display().to_string(), "cwd": folder.display().to_string(),
        "model": null, "permissionMode": "default",
        "effort": null, "collaborationMode": null, "profile": null, "title": "Merge test",
        "state": "idle", "origin": "app",
        "createdAt": "2026-12-04T00:00:00.000Z", "lastActiveAt": "2026-12-04T00:00:00.000Z",
        "lastSpokeAt": null, "begunBy": "person",
    })).unwrap()
}

/// The app started on `data`, once it says it is ready.
fn start(data: &Path, home: &Path) -> (Child, u16) {
    start_with(data, home, &[])
}

/// `start`, with more environment for the app, such as a stub root helper's socket.
pub(crate) fn start_with(data: &Path, home: &Path, environment: &[(&str, &Path)]) -> (Child, u16) {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut running = clean(&mut Command::new(env!("CARGO_BIN_EXE_atelier")))
        .args(["run", "--no-browser"])
        .envs(crate::no_installed_programs())
        .env("ATELIER_DATA_DIR", data)
        .env("XDG_DATA_HOME", data)
        .env("HOME", home)
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("CODEX_HOME", home.join(".codex"))
        .env("BEADS_WEB_HOST", "127.0.0.1")
        .env("BEADS_WEB_PORT", port.to_string())
        .env("ATELIER_PORT", port.to_string())
        .envs(environment.iter().copied())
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
            return (running, port);
        }
    }
}

/// A git project on `main` with a `release` branch, a chat working in a
/// worktree on branch `work`, the install's tasks settings `settings`
/// (Require approval is off so the agent creates its own task), and the app
/// started on it.
async fn app(settings: Value) -> App {
    let scratch = tempfile::tempdir().unwrap();
    let data = scratch.path().join("data");
    let home = scratch.path().join("home");
    let repo = scratch.path().join("repo");
    let work = scratch.path().join("repo-work");
    for folder in [&data, &home, &repo] {
        std::fs::create_dir_all(folder).unwrap();
    }
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    git(&repo, &["branch", "release"]);
    git(&repo, &["worktree", "add", "-q", "-b", "work", work.to_str().unwrap()]);
    project_manifest::create(&repo, &data, ManifestStorage::Repository, &project_manifest::named("Merge test")).unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "project"]);
    git(&work, &["merge", "-q", "main"]);
    let mut saved = settings;
    saved["approval"] = json!(false);
    std::fs::write(data.join("tasks.json"), saved.to_string()).unwrap();
    // The project is registered first, so the chat can belong to it; the
    // app is then started again with the chat in its database.
    let (mut first, port) = start(&data, &home);
    let created: Value = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{port}/api/projects"))
        .json(&json!({"name": "Merge test", "path": repo.display().to_string()}))
        .send().await.unwrap().json().await.unwrap();
    let project = created["id"].as_str().expect("the project registers").to_string();
    let _ = first.kill();
    let _ = first.wait();
    {
        let database = ChatDb::open(&data.join("workbench.db")).unwrap();
        database.create_session(chat(&work, &repo, &project)).await.unwrap();
    }
    let (running, port) = start(&data, &home);
    App { running, port, data, repo, work, project, _scratch: scratch }
}

impl App {
    fn atelier(&self, args: &[&str], stdin: Option<&str>) -> Output {
        let mut child = clean(&mut Command::new(env!("CARGO_BIN_EXE_atelier")))
            .args(args).current_dir(&self.work)
            .env("ATELIER_DATA_DIR", &self.data)
            .env("ATELIER_PORT", self.port.to_string())
            .env("ATELIER_CHAT_SESSION_ID", CHAT)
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
        let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success(), "atelier {args:?} was refused: {said}");
        said
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// The task as the app's Tasks screen reads it.
    async fn task(&self, number: i64) -> Value {
        let tasks: Value = reqwest::get(self.url(&format!("/api/workbench/tasks?project={}", self.project)))
            .await.unwrap().json().await.unwrap();
        let list = tasks["tasks"].as_array().or(tasks.as_array()).cloned().unwrap_or_default();
        list.into_iter().find(|task| task["number"] == number).unwrap_or_else(|| panic!("no task #{number} in {tasks}"))
    }

    /// The user approves the task on its card.
    async fn approve(&self, number: i64) -> Value {
        let answer = reqwest::Client::new()
            .post(self.url("/api/workbench/task"))
            .json(&json!({"action": "approve", "actor": "owner", "project": self.project, "number": number, "payload": {}}))
            .send().await.unwrap();
        assert!(answer.status().is_success(), "the approval is taken: {}", answer.status());
        answer.json().await.unwrap()
    }

    async fn put_setting(&self, query: &str, body: Value) -> Value {
        let answer = reqwest::Client::new()
            .put(self.url(&format!("/api/workbench/tasks-switch{query}")))
            .json(&body).send().await.unwrap();
        let status = answer.status();
        let read: Value = answer.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "{body} is taken: {status} {read}");
        read
    }

    /// A task of type `kind` whose one check passes once `work.txt` exists,
    /// created and started by the agent.
    fn started(&self, kind: &str) -> i64 {
        let check = json!({"name": "work-file", "kind": "test",
            "command": "test -f work.txt && echo 'work.txt is there' || { echo 'work.txt missing'; exit 1; }",
            "given": "the worktree", "when": "the work is committed", "then": "work.txt exists",
            "red": "work.txt missing", "files": []});
        let plan = match kind {
            "feature" => json!({"outcome": "work.txt exists",
                "criteria": [{"id": "file", "text": "work.txt exists", "checks": [check]}],
                "requirements": [{"id": "edge-cases", "text": "Tests cover errors and edge cases, not just the main path", "declined": "a test fixture"}, {"id": "docs-updated", "text": "Docs are updated where the feature changes how something is used", "declined": "a test fixture"}]}),
            _ => json!({"outcome": "work.txt exists", "done_when": [{"id": "file", "text": "work.txt exists", "checks": [check]}]}),
        };
        let decisions: serde_json::Map<String, Value> = atelier::workbench::tasks::types::TYPES.iter()
            .map(|other| (other.name.to_string(), json!(if other.name == kind { "the work is this kind" } else { "the work is not this kind" })))
            .chain(std::iter::once((kind.to_string(), json!("the work is this kind"))))
            .collect();
        let payload = json!({"type": kind, "title": "Write work.txt", "why": "the merge rule's fixture", "decisions": decisions, "plan": plan});
        let said = self.ok(&["task", "create"], Some(&payload.to_string()));
        let number: i64 = said.split('#').nth(1).and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("no task number in {said}"));
        self.ok(&["task", "start", &number.to_string()], None);
        number
    }

    /// Commits `work.txt` on branch `work`; returns the commit.
    fn commit_work(&self) -> String {
        std::fs::write(self.work.join("work.txt"), "done\n").unwrap();
        git(&self.work, &["add", "work.txt"]);
        git(&self.work, &["commit", "-q", "-m", "work"]);
        git(&self.work, &["rev-parse", "HEAD"])
    }

    /// Ticks the task's one item by its check (work.txt must be there).
    fn check(&self, number: i64) {
        self.ok(&["task", "check", &number.to_string(), "file"], None);
    }

    fn done(&self, number: i64, sha: &str) -> Output {
        let payload = json!({"summary": "work.txt is written", "commits": [sha], "result": {}});
        self.atelier(&["task", "done", &number.to_string()], Some(&payload.to_string()))
    }
}

fn said(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

#[tokio::test(flavor = "multi_thread")]
async fn with_require_merge_off_a_task_is_done_without_merging() {
    let app = app(json!({})).await;
    let number = app.started("feature");
    let sha = app.commit_work();
    app.check(number);
    let out = app.done(number, &sha);
    assert!(out.status.success(), "done is refused with Require merge off: {}", said(&out));
    assert_eq!(app.task(number).await["status"], "done");
}

#[tokio::test(flavor = "multi_thread")]
async fn done_is_refused_until_the_commits_reach_the_target_branch() {
    let app = app(json!({"merge": true, "mergeBranch": "release"})).await;
    let number = app.started("feature");
    let sha = app.commit_work();
    app.check(number);

    // Not merged anywhere: refused, naming the target and how to merge.
    let refusal = said(&app.done(number, &sha));
    assert!(refusal.contains("release"), "the refusal names the target branch: {refusal}");
    assert!(refusal.contains("git merge release"), "the refusal gives the merge steps: {refusal}");
    assert_eq!(app.task(number).await["status"], "in_progress", "a refused done leaves the task in progress");

    // Merged into main, which is not the target: still refused.
    git(&app.repo, &["merge", "-q", "--ff-only", "work"]);
    let refusal = said(&app.done(number, &sha));
    assert!(refusal.contains("release"), "a merge into main does not count when the target is release: {refusal}");

    // Merged into the target: done, and the card says merged.
    git(&app.repo, &["fetch", "-q", ".", "work:release"]);
    let out = app.done(number, &sha);
    assert!(out.status.success(), "done is refused after the merge: {}", said(&out));
    let task = app.task(number).await;
    assert_eq!(task["status"], "done");
    assert_eq!(task["merged"], true, "the Merged badge reads the target branch: {task}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reviewed_task_is_merged_after_the_user_approves_it() {
    let app = app(json!({"merge": true, "mergeBranch": "main"})).await;
    app.ok(&["task", "types", "create"], Some(&json!({
        "name": "reviewed", "description": "Work the user approves", "code": true, "review": true, "items": []
    }).to_string()));
    // The new type is saved in the project's folder; commit it so main's
    // checkout is clean for the merge.
    git(&app.repo, &["add", "-A"]);
    git(&app.repo, &["commit", "-q", "-m", "type"]);
    git(&app.work, &["merge", "-q", "main"]);
    let number = app.started("reviewed");
    let sha = app.commit_work();
    app.check(number);

    // Submitting for review needs no merge: the user reviews the branch.
    let out = app.done(number, &sha);
    assert!(out.status.success(), "submitting for review is refused before the merge: {}", said(&out));
    assert_eq!(app.task(number).await["status"], "review");

    // Approval sends it back to the chat to merge; it is not done yet.
    let approved = app.approve(number).await;
    let summary = approved["summary"].as_str().unwrap_or_default().to_string();
    assert!(summary.contains("main"), "the approval says the task waits on the merge into main: {approved}");
    assert_ne!(app.task(number).await["status"], "done", "an approved task is not done before its commits reach main");

    // Done again, still unmerged: refused.
    let refusal = said(&app.done(number, &sha));
    assert!(refusal.contains("git merge main"), "the refusal gives the merge steps: {refusal}");

    // Merged: done at once, not submitted for review a second time.
    git(&app.repo, &["merge", "-q", "--ff-only", "work"]);
    let out = app.done(number, &sha);
    assert!(out.status.success(), "done is refused after the merge: {}", said(&out));
    assert_eq!(app.task(number).await["status"], "done", "an approved, merged task is done, not back in review");
}

async fn merge_permission(app: &App, number: i64, actor: &str, request: &Value) -> reqwest::Response {
    reqwest::Client::new()
        .post(app.url("/api/workbench/task"))
        .json(&json!({
            "action": "approve_merge", "actor": actor, "project": app.project,
            "session": CHAT, "number": number, "payload": {"requestId": request["id"]}
        }))
        .send().await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn review_approval_with_uncommitted_changes_requests_separate_merge_permission() {
    let app = app(json!({"merge": true, "mergeBranch": "main"})).await;
    app.ok(&["task", "types", "create"], Some(&json!({
        "name": "reviewed", "description": "Work the user approves", "code": true, "review": true, "items": []
    }).to_string()));
    git(&app.repo, &["add", "-A"]);
    git(&app.repo, &["commit", "-q", "-m", "type"]);
    git(&app.work, &["merge", "-q", "main"]);
    let number = app.started("reviewed");
    let sha = app.commit_work();
    app.check(number);
    let draft = app.repo.join("README.md");
    std::fs::write(&draft, "unrelated draft\n").unwrap();
    assert!(app.done(number, &sha).status.success());
    assert!(app.task(number).await["mergePermission"].is_null());
    let approved = app.approve(number).await;
    let pending = &approved["task"]["mergePermission"];
    assert_eq!(pending["branch"], "main", "review approval did not request permission to merge into main");
    assert!(pending["id"].as_str().is_some_and(|id| !id.is_empty()));
    assert_eq!(app.task(number).await["mergePermission"], *pending, "refresh lost the request");
    assert_ne!(approved["task"]["status"], "done");
    assert!(!merge_permission(&app, number, "agent", pending).await.status().is_success());
    let grant = merge_permission(&app, number, "owner", pending).await;
    assert!(grant.status().is_success(), "the merge permission request failed");
    // A chat without a provider can receive the instructions in its queue.
    let db = rusqlite::Connection::open_with_flags(
        app.data.join("workbench.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ).unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let sent: bool = db.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM (
                    SELECT text FROM queued_message WHERE session_id=?1
                    UNION ALL SELECT text FROM message WHERE session_id=?1 AND role='user'
                ) WHERE text LIKE '%git merge main%' AND text LIKE '%restore%' AND text LIKE ?2
            )",
            rusqlite::params![CHAT, format!("%atelier task done {number}%")], |row| row.get(0),
        ).unwrap();
        if sent { break; }
        assert!(tokio::time::Instant::now() < deadline, "the assigned chat received no merge instructions");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let task = app.task(number).await;
    assert!(task["mergePermission"].is_null());
    assert_ne!(task["status"], "done", "permission is not proof of a merge");
    assert_eq!(std::fs::read_to_string(&draft).unwrap(), "unrelated draft\n");
    assert!(!app.repo.join("work.txt").exists(), "the permission action must not modify Git");
    assert!(!merge_permission(&app, number, "owner", pending).await.status().is_success());
    let waiting = app.done(number, &sha);
    let steps = said(&waiting);
    assert!(!waiting.status.success());
    assert!(steps.contains("git merge main") && steps.contains("--ff-only"), "{steps}");
    assert!(steps.to_lowercase().contains("restore") && !steps.contains("Do not merge."), "{steps}");
    git(&app.repo, &["merge", "-q", "--ff-only", "work"]);
    assert!(app.done(number, &sha).status.success());
    assert_eq!(app.task(number).await["status"], "done");
    assert_eq!(std::fs::read_to_string(&draft).unwrap(), "unrelated draft\n");
}

/// What the waiting bar, the sidebar, the Tasks tab and the tray all read.
async fn waiting(app: &App) -> Vec<Value> {
    reqwest::get(app.url(&format!("/api/workbench/waiting?project={}", app.project)))
        .await.unwrap().json().await.unwrap()
}

/// A merge permission stops the agent until the user answers, like a review
/// does, so it is on the same list from the request until the answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_merge_permission_request_waits_on_the_user_until_it_is_answered() {
    let app = app(json!({"merge": true, "mergeBranch": "main"})).await;
    let number = app.started("feature");
    let sha = app.commit_work();
    app.check(number);
    std::fs::write(app.repo.join("notes.txt"), "untracked draft\n").unwrap();
    assert_eq!(waiting(&app).await, Vec::<Value>::new(), "nothing waits before the request");

    assert!(!app.done(number, &sha).status.success());
    let items = waiting(&app).await;
    assert_eq!(items.len(), 1, "the merge permission request is not on the waiting list: {items:?}");
    assert_eq!(items[0]["kind"], "merge");
    assert_eq!(items[0]["task"], number);
    assert_eq!(items[0]["sessionId"], CHAT);
    assert_eq!(items[0]["says"], format!("#{number} needs permission to merge"));
    assert_eq!(items[0]["short"], format!("#{number} needs permission to merge"));
    crate::pins_by_importance::declares(&items[0], "blocking");
    let first = items[0]["key"].as_str().unwrap().to_string();

    // Asking again for the same merge is the same request, not a new one.
    assert!(!app.done(number, &sha).status.success());
    assert_eq!(waiting(&app).await[0]["key"], first.as_str());

    let pending = app.task(number).await["mergePermission"].clone();
    assert!(merge_permission(&app, number, "owner", &pending).await.status().is_success());
    assert_eq!(waiting(&app).await, Vec::<Value>::new(), "an answered request still waits");
}

#[tokio::test(flavor = "multi_thread")]
async fn unreviewed_task_requests_permission_and_rejects_a_stale_target() {
    let app = app(json!({"merge": true, "mergeBranch": "main"})).await;
    let number = app.started("feature");
    let sha = app.commit_work();
    app.check(number);
    let draft = app.repo.join("notes.txt");
    std::fs::write(&draft, "untracked draft\n").unwrap();
    assert!(!app.done(number, &sha).status.success());
    let task = app.task(number).await;
    let pending = &task["mergePermission"];
    assert_eq!(pending["branch"], "main", "a refused done did not request permission for the dirty target");
    assert!(pending["id"].is_string());
    app.put_setting("", json!({"scope":"install","setting":"mergeBranch","branch":"release"})).await;
    let stale = merge_permission(&app, number, "owner", pending).await;
    assert!(stale.status().is_client_error(), "permission must not transfer to another branch");
    assert_eq!(std::fs::read_to_string(&draft).unwrap(), "untracked draft\n");
    assert!(said(&app.done(number, &sha)).contains("git merge release"));
    assert!(app.task(number).await["mergePermission"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_user_sets_require_merge_and_its_branch_per_scope() {
    let app = app(json!({})).await;
    let read: Value = reqwest::get(app.url("/api/workbench/tasks-switch")).await.unwrap().json().await.unwrap();
    assert_eq!(read["merge"]["enabled"], false, "Require merge is off by default: {read}");

    let read = app.put_setting("", json!({"scope": "install", "setting": "merge", "enabled": true})).await;
    assert_eq!(read["merge"]["install"], true, "{read}");
    let read = app.put_setting("", json!({"scope": "install", "setting": "mergeBranch", "branch": "main"})).await;
    assert_eq!(read["mergeBranch"]["install"], "main", "{read}");

    // A project keeps its own choice, and forgets it to follow the app.
    let query = format!("?project={}", app.project);
    let read = app.put_setting(&query, json!({"scope": "project", "setting": "merge", "enabled": false})).await;
    assert_eq!(read["merge"]["enabled"], false, "the project's own choice wins: {read}");
    let read = app.put_setting(&query, json!({"scope": "project", "setting": "mergeBranch", "branch": "release"})).await;
    assert_eq!(read["mergeBranch"]["branch"], "release", "the project's branch wins: {read}");
    let read = app.put_setting(&query, json!({"scope": "project", "setting": "merge", "enabled": null})).await;
    assert_eq!(read["merge"]["enabled"], true, "a project that forgets its choice follows the app: {read}");

    let refused = reqwest::Client::new().put(app.url("/api/workbench/tasks-switch"))
        .json(&json!({"scope": "install", "setting": "mergeBranch", "branch": "not a branch.."})).send().await.unwrap();
    assert!(!refused.status().is_success(), "a name git does not take as a branch is refused");
}

/// The Tasks rules a chat in the project receives.
fn tasks_rules(data: &Path, root: &Path) -> String {
    let snapshot = atelier::workbench::library::resolve(data, Some(root)).unwrap();
    let rules = snapshot.items.iter().find(|item| item.item.id == "atelier-tasks").expect("the Tasks rules are taught");
    rules.item.content.clone()
}

#[test]
fn the_tasks_rules_tell_agents_to_merge_when_merge_is_required() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let off = tasks_rules(data.path(), root.path());
    assert!(!off.contains("Require merge"), "with Require merge off the rules say nothing of it: {off}");
    std::fs::write(data.path().join("tasks.json"), r#"{"merge": true, "mergeBranch": "release"}"#).unwrap();
    let on = tasks_rules(data.path(), root.path());
    assert!(on.contains("Require merge") && on.contains("release"), "the rules name the setting and the target branch: {on}");
    assert!(!on.contains("merging is the user's call"), "the rules no longer leave merging to the user: {on}");
}

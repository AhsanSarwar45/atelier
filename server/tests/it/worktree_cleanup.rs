//! Worktree cleanup through the workflow runner and the storage cleaner.
use atelier::project_manifest;
use atelier::routes::workbench::{router, WorkbenchState};
use atelier::workbench::{
    actor::ChatDb,
    cleanup::{self, Cleaner},
    protocol::Command,
    registry::{LaunchFuture, LaunchedSession, RegistryPaths, SessionFactory, WorkbenchRegistry},
    storage_index::StorageIndex,
    workflows,
};
use axum::{body::Body, http::Request};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::{path::Path, sync::Arc};
use tower::ServiceExt;

// The last stage runs a command. The provider only has to open an idle chat.
struct Provider;

impl SessionFactory for Provider {
    fn launch<'a>(&'a self, db: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
        Box::pin(async move {
            let args = &command.fields;
            let reply = json!({
                "id":args["sessionId"], "provider":args["provider"], "projectId":args["projectId"],
                "projectPath":args["projectPath"], "cwd":args["cwd"], "title":args["title"],
                "state":"idle", "origin":"app", "permissionMode":"default", "begunBy":"person",
                "createdAt":"2025-01-01T00:00:00Z", "lastActiveAt":"2025-01-01T00:00:00Z"
            });
            db.create_session(serde_json::from_value(reply.clone()).map_err(|e| e.to_string())?)
                .await?;
            Ok(LaunchedSession {
                session_id: args["sessionId"].as_str().unwrap().into(),
                reply,
                driver: None,
            })
        })
    }
}

fn git(repo: &Path, args: &[&str]) -> String {
    let result = std::process::Command::new("git")
        .current_dir(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().into()
}

struct Project {
    data: tempfile::TempDir,
    repo: std::path::PathBuf,
    state: WorkbenchState,
}

impl Project {
    fn new() -> Self {
        let data = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let dir = data.path();
        let repo = dir.join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.org",
                "commit",
                "--no-gpg-sign",
                "--allow-empty",
                "-qm",
                "Initial commit",
            ],
        );
        project_manifest::create(
            &repo,
            crate::database_fixture::in_process_data(),
            &project_manifest::named("Cleanup"),
        )
        .unwrap();
        let db = ChatDb::open(&dir.join("workbench.db")).unwrap();
        let paths = RegistryPaths {
            home: dir.into(),
            system: std::collections::BTreeMap::from([("claude", dir.join("claude")), ("codex", dir.join("codex"))]),
            profiles: dir.join("profiles"),
            media: dir.join("media"),
        };
        let state = WorkbenchState::new(WorkbenchRegistry::new(db, paths, Arc::new(Provider)));
        Self { data, repo, state }
    }

    async fn start(&self, setup: Value, stage: &str) -> Value {
        let root = crate::database_fixture::in_process_data();
        let current = workflows::read(root, &self.repo).unwrap();
        let file = serde_json::from_value(json!({"workflows":[{
            "id":"review","name":"Review","enabled":true, "agent":{"provider":"claude"}, "setup":setup,
            "stages":[{"id":"final","name":"Final","kind":stage,"prompt":"git status --short","routes":[]}]
        }]})).unwrap();
        workflows::write(root, &self.repo, &file, &workflows::revision(&current)).unwrap();
        let body = json!({"projectPath":self.repo,"projectId":"p","action":"start",
            "workflow":"review","items":[{"id":"item","title":"Example"}]});
        let body = self.action(body).await;
        let run = &body["runs"][0];
        assert_eq!(
            run["status"],
            if stage == "approval" {
                "needs_owner"
            } else {
                "done"
            },
            "{run}"
        );
        run.clone()
    }

    async fn action(&self, body: Value) -> Value {
        let request = Request::post("/workflow-runs")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = router(self.state.clone()).oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert!(status.is_success(), "{}", String::from_utf8_lossy(&bytes));
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn cwd(&self, run: &Value) -> String {
        self.state
            .database()
            .get_session(run["sessionId"].as_str().unwrap().into())
            .await
            .unwrap()
            .unwrap()
            .cwd
    }

    fn cleaner_after_inactivity(&self) -> Cleaner {
        let root = self.data.path();
        let settings = Arc::new(atelier::db::Database::new_in_memory().unwrap());
        let db = root.join("workbench.db");
        // Starting the run updates the chat's activity after the provider opens it.
        let connection = rusqlite::Connection::open(&db).unwrap();
        assert_eq!(connection.execute(
            "UPDATE session SET last_active_at = '2025-01-01T00:00:00Z', last_spoke_at = NULL", []
        ).unwrap(), 1);
        let index = Arc::new(StorageIndex::new(root.join("index.db"), db.clone()));
        Cleaner::new(settings, index, None, db, root.join("archive"))
    }
}

#[tokio::test]
async fn completion_cannot_delete_a_replacement_checkout_at_the_same_path() {
    let p = Project::new();
    let run = p.start(json!({"branch":"topic"}), "approval").await;
    let cwd = p.cwd(&run).await;
    assert_ne!(Path::new(&cwd), p.repo);
    git(&p.repo, &["worktree", "remove", &cwd]);
    git(&p.repo, &["worktree", "add", &cwd, "topic"]);
    let result = p.action(json!({"action":"continue","run":run["id"]})).await;
    assert_eq!(result["run"]["status"], "done");
    assert_eq!(git(Path::new(&cwd), &["branch", "--show-current"]), "topic");
    assert_eq!(
        result["run"]["cleanup"]["action"], "keep",
        "Missing decision for replacement checkout"
    );
    assert!(!result["run"]["cleanup"]["reason"]
        .as_str()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn the_main_checkout_is_never_a_worktree_cleanup_target() {
    let p = Project::new();
    let run = p
        .start(
            json!({"branch":"main","delete_worktree_after_completion":true,
                "worktree_conditions":{"includeReused":true}}),
            "command",
        )
        .await;
    assert_eq!(Path::new(&p.cwd(&run).await), p.repo);
    assert_eq!(git(&p.repo, &["branch", "--show-current"]), "main");
}

#[tokio::test]
async fn completion_removes_the_checkout_and_moves_the_chat_home() {
    let p = Project::new();
    git(&p.repo, &["branch", "topic"]);
    let commit = git(&p.repo, &["rev-parse", "topic"]);
    let run = p.start(json!({"branch":"topic"}), "command").await;
    let trees = git(&p.repo, &["worktree", "list", "--porcelain"]);
    assert_eq!(
        trees.matches("worktree ").count(),
        1,
        "Completed run left its checkout registered"
    );
    assert_eq!(Path::new(&p.cwd(&run).await), p.repo);
    assert_eq!(git(&p.repo, &["rev-parse", "topic"]), commit);
}

#[tokio::test]
async fn disabling_cleanup_keeps_the_checkout_and_its_chat() {
    let p = Project::new();
    let run = p
        .start(
            json!({"branch":"topic", "delete_worktree_after_completion":false}),
            "command",
        )
        .await;
    let cwd = p.cwd(&run).await;
    assert_ne!(Path::new(&cwd), p.repo);
    assert_eq!(git(Path::new(&cwd), &["branch", "--show-current"]), "topic");
    let saved = workflows::read(crate::database_fixture::in_process_data(), &p.repo).unwrap();
    let setup = serde_json::to_value(&saved.workflows[0].setup).unwrap();
    assert_eq!(
        setup["delete_worktree_after_completion"], false,
        "Workflow lost the opt out"
    );
}

#[tokio::test]
async fn reusing_a_checkout_is_a_separate_choice() {
    for include in [false, true] {
        let p = Project::new();
        let tree = p.repo.join("existing");
        git(&p.repo, &["worktree", "add", "-b", "topic", "existing"]);
        let setup = json!({"branch":"topic","delete_worktree_after_completion":true,
            "worktree_conditions":{"includeReused":include}});
        p.start(setup, "command").await;
        assert_eq!(tree.exists(), !include, "Reused checkout setting ignored");
    }
}

#[tokio::test]
async fn completion_respects_tasks_in_other_chats_in_the_worktree() {
    for (include_shared, task_status, keep) in [
        (false, "done", true),
        (true, "in_progress", true),
        (true, "done", false),
    ] {
        let p = Project::new();
        let run = p.start(json!({
            "branch":"topic", "worktree_conditions":{"includeShared":include_shared, "taskStates":["done"]}
        }), "approval").await;
        let id = run["sessionId"].as_str().unwrap();
        let mut worker = p
            .state
            .database()
            .get_session(id.into())
            .await
            .unwrap()
            .unwrap();
        let cwd = worker.cwd.clone();
        worker.id = "worker".into();
        worker.parent_session_id = Some(id.into());
        p.state.database().create_session(worker).await.unwrap();
        rusqlite::Connection::open(p.data.path().join("workbench.db")).unwrap().execute(
            "INSERT INTO task (project_id, number, type, title, why, status, session_id, plan, created_at, updated_at)
             VALUES ('p', 1, 'feature', 'Export', 'Save a file', ?1, 'worker', '{}', 1, 1)", [task_status]
        ).unwrap();
        let result = p.action(json!({"action":"continue","run":run["id"]})).await;
        assert_eq!(result["run"]["status"], "done");
        assert_eq!(
            Path::new(&cwd).exists(),
            keep,
            "Shared worktree conditions ignored"
        );
        let updated = p
            .state
            .database()
            .get_session("worker".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            Path::new(&updated.cwd),
            if keep { Path::new(&cwd) } else { &p.repo }
        );
    }
}

#[tokio::test]
async fn a_dirty_checkout_excluded_by_the_workflow_reports_why_it_was_kept() {
    let p = Project::new();
    let run = p
        .start(
            json!({"branch":"topic","worktree_conditions":{"gitStates":["clean"]}}),
            "approval",
        )
        .await;
    let cwd = p.cwd(&run).await;
    let draft = Path::new(&cwd).join("draft.md");
    std::fs::write(&draft, "in progress").unwrap();
    let result = p.action(json!({"action":"continue","run":run["id"]})).await;
    assert_eq!(result["run"]["status"], "done");
    assert_eq!(std::fs::read_to_string(&draft).unwrap(), "in progress");
    assert_eq!(
        result["run"]["cleanup"]["action"], "keep",
        "Missing decision for dirty checkout"
    );
    assert!(!result["run"]["cleanup"]["reason"]
        .as_str()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_storage_rule_can_exclude_a_waiting_workflow_even_with_an_idle_chat() {
    let p = Project::new();
    let run = p.start(json!({"branch":"topic"}), "approval").await;
    let cwd = p.cwd(&run).await;
    let cleaner = p.cleaner_after_inactivity();
    for (state, count) in [("needs_owner", 1), ("done", 0)] {
        let rules: Vec<cleanup::Rule> = serde_json::from_value(json!([{
            "id":"old","enabled":true,"amount":7,"unit":"days","delete":"chats",
            "conditions":{"workflowStates":[state]}
        }]))
        .unwrap();
        let effect = cleaner.preview(p.state.registry(), &rules).await.unwrap();
        assert_eq!(
            effect[0].chats, count,
            "Workflow status filter ignored for {state}"
        );
    }
    assert!(Path::new(&cwd).is_dir());
}

#[tokio::test]
async fn storage_preview_and_run_respect_the_workflow_preference() {
    let p = Project::new();
    let run = p
        .start(
            json!({"branch":"topic","delete_worktree_after_completion":false}),
            "command",
        )
        .await;
    let cwd = p.cwd(&run).await;
    let cleaner = p.cleaner_after_inactivity();
    for include in [false, true] {
        let rules: Vec<cleanup::Rule> = serde_json::from_value(json!([{
            "id":"old","enabled":true,"amount":7,"unit":"days","delete":"worktrees","projectId":"p",
            "conditions":{"workflowStates":["done"],"includeRetained":include}
        }]))
        .expect("Missing worktree cleanup rules");
        cleanup::save_rules(&cleaner.settings, &rules).unwrap();
        let saved = cleanup::rules(&cleaner.settings).unwrap();
        let effect =
            serde_json::to_value(cleaner.preview(p.state.registry(), &saved).await.unwrap())
                .unwrap();
        let entry = &effect[0]["worktrees"][0];
        assert_eq!(entry["path"], cwd);
        assert_eq!(entry["action"], if include { "delete" } else { "keep" });
        assert!(!entry["reason"].as_str().unwrap().is_empty());
        assert!(Path::new(&cwd).is_dir(), "Preview changed the checkout");
        cleaner.run(p.state.registry()).await.unwrap();
        assert_eq!(Path::new(&cwd).exists(), !include);
    }
    assert_eq!(Path::new(&p.cwd(&run).await), p.repo);
    assert_eq!(git(&p.repo, &["branch", "--show-current"]), "main");
}

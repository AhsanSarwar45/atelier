//! Worktree management: moving a chat to another checkout of its project,
//! listing a project's checkouts with their chats, measuring one on request,
//! and deleting one.
//!
//! Every case builds a real repository with a real `git worktree` and drives
//! the registry with the browser's own commands, read from JSON. A command the
//! registry does not know fails here as "not a command", not as a build error.

use super::protocol::Command;
use super::registry::{
    DriverFuture, LaunchFuture, LaunchedSession, ProviderDriver, RegistryPaths, SessionFactory,
    WorkbenchRegistry,
};
use super::store::Session;
use super::actor::ChatDb;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn git(at: &Path, args: &[&str]) {
    let done = crate::routes::git_command_blocking(at).unwrap()
        .args(["-c", "user.name=Tester", "-c", "user.email=tester@atelier.test", "-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git is on the path");
    assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
}

/// A project with one commit and a second checkout, `tree`, on branch `feature`.
struct Project {
    _root: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    tree: PathBuf,
}

fn a_project() -> Project {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main", "."]);
    std::fs::write(repo.join("README.md"), "hello\n".repeat(200)).unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    git(&repo, &["worktree", "add", "-q", "-b", "feature", "../tree"]);
    let tree = root.join("tree");
    Project { _root: dir, root, repo, tree }
}

struct IdleDriver;
impl ProviderDriver for IdleDriver {
    fn provider(&self) -> &'static str {
        "claude"
    }
    fn command<'a>(&'a mut self, _: &'a Command) -> DriverFuture<'a> {
        Box::pin(async { Ok(json!({"ok":true})) })
    }
    fn close<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async { Ok(json!({"ok":true})) })
    }
}

struct IdleFactory;
impl SessionFactory for IdleFactory {
    fn launch<'a>(&'a self, _: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
        let id = command.at("sessionId").as_str().unwrap_or("session-1").to_string();
        Box::pin(async move {
            Ok(LaunchedSession {
                session_id: id.clone(),
                reply: json!({"id":id,"provider":"claude"}),
                driver: Some(Box::new(IdleDriver)),
            })
        })
    }
}

fn command(value: Value) -> Command {
    let kind = value["type"].clone();
    serde_json::from_value(value).unwrap_or_else(|error| panic!("{kind} is not a command: {error}"))
}

fn a_chat(id: &str, project: &Project, cwd: &Path, state: &str) -> Session {
    serde_json::from_value(json!({
        "id": id, "provider": "claude", "externalId": format!("ext-{id}"),
        "projectId": "project", "projectPath": project.repo.display().to_string(),
        "cwd": cwd.display().to_string(), "model": null, "permissionMode": "default",
        "effort": null, "collaborationMode": null, "profile": null, "title": format!("Chat {id}"),
        "state": state, "origin": "app", "createdAt": "2026-11-14T00:00:00Z",
        "lastActiveAt": "2026-11-14T00:00:00Z", "lastSpokeAt": null, "begunBy": "person",
    }))
    .unwrap()
}

async fn a_registry(project: &Project) -> (ChatDb, WorkbenchRegistry) {
    let state = project.root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let database = ChatDb::open(&state.join("workbench.db")).unwrap();
    let registry = WorkbenchRegistry::new(
        database.clone(),
        RegistryPaths {
            home: state.join("home"),
            system: std::collections::BTreeMap::from([("claude", state.join("claude")), ("codex", state.join("codex"))]),
            profiles: state.join("profiles"),
            media: state.join("media"),
        },
        Arc::new(IdleFactory),
    );
    (database, registry)
}

async fn cwd_of(database: &ChatDb, id: &str) -> String {
    database.get_session(id.into()).await.unwrap().unwrap().cwd
}

/// Claude keeps a conversation under its folder's path with every character
/// that is not a letter or digit written as `-`.
fn claude_folder(config: &Path, cwd: &Path) -> PathBuf {
    let name: String = cwd
        .display()
        .to_string()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    config.join("projects").join(name)
}

#[tokio::test]
async fn an_idle_chat_moves_to_another_worktree_of_its_project() {
    let project = a_project();
    let (database, registry) = a_registry(&project).await;
    database.create_session(a_chat("chat-1", &project, &project.repo, "idle")).await.unwrap();
    registry
        .execute(&command(json!({"type":"session.start","sessionId":"chat-1","provider":"claude"})))
        .await
        .unwrap();
    assert!(registry.has_driver("chat-1").await, "the chat's agent never started");

    registry
        .execute(&command(json!({"type":"session.move","sessionId":"chat-1","cwd":project.tree.display().to_string()})))
        .await
        .expect("the move was refused");

    assert_eq!(cwd_of(&database, "chat-1").await, project.tree.display().to_string());
    assert!(
        !registry.has_driver("chat-1").await,
        "the agent still runs in the old folder; the next message must start it in the new one"
    );
    let said = serde_json::to_string(&database.events_since("chat-1".into(), 0).await.unwrap()).unwrap();
    assert!(said.contains("Moved to tree"), "the chat was not told where it moved: {said}");
}

/// Every open page learns the new folder from the chat's own record: the move
/// records a session.started that names it, which the live list reads.
#[tokio::test]
async fn a_moved_chat_records_where_it_works_now() {
    let project = a_project();
    let (database, registry) = a_registry(&project).await;
    database.create_session(a_chat("chat-1", &project, &project.repo, "idle")).await.unwrap();
    registry
        .execute(&command(json!({"type":"session.move","sessionId":"chat-1","cwd":project.tree.display().to_string()})))
        .await
        .expect("the move was refused");
    let events = serde_json::to_value(database.events_since("chat-1".into(), 0).await.unwrap()).unwrap();
    let started = events.as_array().unwrap().iter().rev()
        .find(|event| event["type"] == "session.started")
        .unwrap_or_else(|| panic!("MOVE_RECORDED no session.started after the move: {events}"));
    assert_eq!(started["cwd"], project.tree.display().to_string(), "MOVE_RECORDED the record names the old folder");
}

#[tokio::test]
async fn a_move_carries_the_claude_conversation_to_the_new_folder() {
    let project = a_project();
    let (database, registry) = a_registry(&project).await;
    database.create_session(a_chat("chat-1", &project, &project.repo, "idle")).await.unwrap();
    let config = project.root.join("state").join("claude");
    let old = claude_folder(&config, &project.repo);
    std::fs::create_dir_all(&old).unwrap();
    let record = "{\"type\":\"user\",\"cwd\":\"repo\"}\n";
    std::fs::write(old.join("ext-chat-1.jsonl"), record).unwrap();

    registry
        .execute(&command(json!({"type":"session.move","sessionId":"chat-1","cwd":project.tree.display().to_string()})))
        .await
        .expect("the move was refused");

    let carried = claude_folder(&config, &project.tree).join("ext-chat-1.jsonl");
    assert_eq!(
        std::fs::read_to_string(&carried).ok().as_deref(),
        Some(record),
        "Claude resumes by folder, and the conversation is not under the new one: {}",
        carried.display()
    );
}

#[tokio::test]
async fn a_chat_cannot_move_outside_its_project_or_while_it_works() {
    let project = a_project();
    let (database, registry) = a_registry(&project).await;
    database.create_session(a_chat("chat-1", &project, &project.repo, "idle")).await.unwrap();
    let elsewhere = project.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();

    let refused = registry
        .execute(&command(json!({"type":"session.move","sessionId":"chat-1","cwd":elsewhere.display().to_string()})))
        .await;
    assert!(refused.is_err(), "a folder outside the project was taken: {refused:?}");
    assert_eq!(cwd_of(&database, "chat-1").await, project.repo.display().to_string());

    database.create_as_it_is(a_chat("chat-2", &project, &project.repo, "thinking")).await;
    let refused = registry
        .execute(&command(json!({"type":"session.move","sessionId":"chat-2","cwd":project.tree.display().to_string()})))
        .await;
    assert!(refused.is_err(), "a working chat was moved mid-turn: {refused:?}");
    assert_eq!(cwd_of(&database, "chat-2").await, project.repo.display().to_string());
}

#[tokio::test]
async fn a_moved_chat_stays_moved_when_the_records_are_read_again() {
    let project = a_project();
    let (database, registry) = a_registry(&project).await;
    database.create_session(a_chat("chat-1", &project, &project.repo, "idle")).await.unwrap();
    registry
        .execute(&command(json!({"type":"session.move","sessionId":"chat-1","cwd":project.tree.display().to_string()})))
        .await
        .expect("the move was refused");

    // The provider's record still says the chat began in the project folder.
    database
        .correct_folders(vec![("claude".into(), "ext-chat-1".into(), project.repo.display().to_string())])
        .await
        .unwrap();
    assert_eq!(
        cwd_of(&database, "chat-1").await,
        project.tree.display().to_string(),
        "reading the provider's records put the chat back where it began"
    );
}

#[tokio::test]
async fn the_worktree_list_gives_each_checkout_its_branch_and_chats() {
    let project = a_project();
    let (database, registry) = a_registry(&project).await;
    database.create_session(a_chat("chat-1", &project, &project.tree, "idle")).await.unwrap();

    let listed = registry
        .execute(&command(json!({"type":"worktrees.list","projectPath":project.repo.display().to_string()})))
        .await
        .expect("the list was refused");
    let trees = listed["trees"].as_array().unwrap_or_else(|| panic!("no trees in {listed}"));
    let main = trees.iter().find(|tree| tree["isMain"] == json!(true)).unwrap_or_else(|| panic!("no main checkout in {listed}"));
    let feature = trees.iter().find(|tree| tree["branch"] == json!("feature")).unwrap_or_else(|| panic!("no feature checkout in {listed}"));
    assert_eq!(main["path"], json!(project.repo.display().to_string()));
    assert_eq!(feature["path"], json!(project.tree.display().to_string()));
    let chats: Vec<&str> = feature["chats"].as_array().into_iter().flatten().filter_map(|chat| chat["sessionId"].as_str()).collect();
    assert_eq!(chats, vec!["chat-1"], "the chat in the worktree is not listed with it: {feature}");
    assert!(main["chats"].as_array().is_some_and(Vec::is_empty), "{main}");
}

#[tokio::test]
async fn deleting_a_worktree_moves_its_chats_home_and_keeps_the_branch() {
    let project = a_project();
    let (database, registry) = a_registry(&project).await;
    database.create_session(a_chat("chat-1", &project, &project.tree, "idle")).await.unwrap();

    registry
        .execute(&command(json!({"type":"worktree.delete","projectPath":project.repo.display().to_string(),"path":project.tree.display().to_string()})))
        .await
        .expect("the delete was refused");

    assert!(!project.tree.exists(), "the worktree folder is still there");
    assert_eq!(
        cwd_of(&database, "chat-1").await,
        project.repo.display().to_string(),
        "the chat was left pointing at a folder that has been removed"
    );
    let branches = crate::routes::git_command_blocking(&project.repo).unwrap()
        .args(["branch", "--list", "feature"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&branches.stdout).contains("feature"), "the branch went with the worktree");
}

#[tokio::test]
async fn a_worktree_with_changes_is_deleted_only_when_forced() {
    let project = a_project();
    let (_database, registry) = a_registry(&project).await;
    std::fs::write(project.tree.join("draft.txt"), "unsaved work").unwrap();
    let delete = |force: bool| {
        command(json!({"type":"worktree.delete","projectPath":project.repo.display().to_string(),
            "path":project.tree.display().to_string(),"force":force}))
    };

    let refused = registry.execute(&delete(false)).await;
    assert!(refused.is_err(), "a worktree with uncommitted work was deleted without asking: {refused:?}");
    assert!(project.tree.join("draft.txt").exists());

    registry.execute(&delete(true)).await.expect("a forced delete was refused");
    assert!(!project.tree.exists(), "the forced delete left the worktree");
}

#[tokio::test]
async fn the_project_folder_and_a_worktree_with_a_working_chat_are_not_deleted() {
    let project = a_project();
    let (database, registry) = a_registry(&project).await;
    let repo = project.repo.display().to_string();

    let refused = registry
        .execute(&command(json!({"type":"worktree.delete","projectPath":repo,"path":repo,"force":true})))
        .await;
    assert!(refused.is_err(), "the project's own folder was deleted: {refused:?}");
    assert!(project.repo.join("README.md").exists());

    database.create_as_it_is(a_chat("chat-1", &project, &project.tree, "thinking")).await;
    let refused = registry
        .execute(&command(json!({"type":"worktree.delete","projectPath":repo,"path":project.tree.display().to_string(),"force":true})))
        .await;
    assert!(refused.is_err(), "a worktree was deleted under a working chat: {refused:?}");
    assert!(project.tree.exists());
}

/// What `git rev-parse --abbrev-ref HEAD` says in `at`.
fn branch_in(at: &Path) -> String {
    let out = crate::routes::git_command_blocking(at).unwrap()
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .expect("git is on the path");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[tokio::test]
async fn a_chat_whose_worktree_was_deleted_gets_it_back_on_its_branch() {
    let project = a_project();
    let (database, registry) = a_registry(&project).await;
    database.create_session(a_chat("chat-1", &project, &project.tree, "idle")).await.unwrap();
    git(&project.repo, &["worktree", "remove", "--force", project.tree.to_str().unwrap()]);
    assert!(!project.tree.exists());

    registry
        .execute(&command(json!({"type":"session.restoreFolder","sessionId":"chat-1","branch":"feature"})))
        .await
        .expect("the worktree was not recreated");

    assert!(project.tree.join("README.md").exists(), "no checkout at {}", project.tree.display());
    assert_eq!(branch_in(&project.tree), "feature");
    assert_eq!(cwd_of(&database, "chat-1").await, project.tree.display().to_string());
}

#[tokio::test]
async fn a_worktree_git_still_lists_is_recreated_after_its_folder_was_removed_by_hand() {
    let project = a_project();
    let (database, registry) = a_registry(&project).await;
    database.create_session(a_chat("chat-1", &project, &project.tree, "idle")).await.unwrap();
    // Deleted the way a file manager or `rm -rf` does: git still lists it.
    std::fs::remove_dir_all(&project.tree).unwrap();

    registry
        .execute(&command(json!({"type":"session.restoreFolder","sessionId":"chat-1","branch":"feature"})))
        .await
        .expect("a stale worktree entry stopped the recreate");

    assert_eq!(branch_in(&project.tree), "feature");
}

#[tokio::test]
async fn a_worktree_whose_branch_was_deleted_too_is_recreated_on_a_new_branch() {
    let project = a_project();
    let (database, registry) = a_registry(&project).await;
    database.create_session(a_chat("chat-1", &project, &project.tree, "idle")).await.unwrap();
    git(&project.repo, &["worktree", "remove", "--force", project.tree.to_str().unwrap()]);
    git(&project.repo, &["branch", "-D", "feature"]);

    registry
        .execute(&command(json!({"type":"session.restoreFolder","sessionId":"chat-1","branch":"feature"})))
        .await
        .expect("a branch that no longer exists was not made again");

    assert_eq!(branch_in(&project.tree), "feature");
}

#[tokio::test]
async fn a_folder_that_still_exists_is_not_recreated() {
    let project = a_project();
    let (database, registry) = a_registry(&project).await;
    database.create_session(a_chat("chat-1", &project, &project.tree, "idle")).await.unwrap();

    let refused = registry
        .execute(&command(json!({"type":"session.restoreFolder","sessionId":"chat-1","branch":"feature"})))
        .await;

    assert!(refused.is_err(), "a folder that exists was recreated: {refused:?}");
}

#[tokio::test]
async fn the_branch_of_a_deleted_worktree_is_guessed_from_its_folder_name() {
    let project = a_project();
    git(&project.repo, &["worktree", "add", "-q", "-b", "fix/key-1-a-fix", "../fix-key-1-a-fix"]);
    let gone = project.root.join("fix-key-1-a-fix");
    git(&project.repo, &["worktree", "remove", "--force", gone.to_str().unwrap()]);

    let guessed = super::worktrees::branch_for_folder(&project.repo, &gone).await;

    assert_eq!(guessed.as_deref(), Some("fix/key-1-a-fix"));
    let none = super::worktrees::branch_for_folder(&project.repo, &project.root.join("no-such-branch")).await;
    assert_eq!(none, None);
}

// ── Moving into a new worktree, after a turn, and for @task ─────────────

/// The text of every prompt a chat's agent was handed, in order.
static TOLD: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

fn told(chat: &str) -> Vec<String> {
    TOLD.lock().unwrap().iter().filter(|(id, _)| id == chat).map(|(_, text)| text.clone()).collect()
}

/// An agent that keeps what it is told.
struct ListeningDriver(String);
impl ProviderDriver for ListeningDriver {
    fn provider(&self) -> &'static str {
        "claude"
    }
    fn command<'a>(&'a mut self, command: &'a Command) -> DriverFuture<'a> {
        if matches!(command.kind, super::protocol::CommandKind::PromptSend) {
            let text = command.at("text").as_str().unwrap_or_default().to_string();
            TOLD.lock().unwrap().push((self.0.clone(), text));
        }
        Box::pin(async { Ok(json!({"ok":true,"messageId":"m1"})) })
    }
    fn close<'a>(&'a mut self) -> DriverFuture<'a> {
        Box::pin(async { Ok(json!({"ok":true})) })
    }
}

struct ListeningFactory;
impl SessionFactory for ListeningFactory {
    fn launch<'a>(&'a self, _: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
        let id = command.at("sessionId").as_str().unwrap_or("session-1").to_string();
        Box::pin(async move {
            Ok(LaunchedSession {
                session_id: id.clone(),
                reply: json!({"id":id,"provider":"claude"}),
                driver: Some(Box::new(ListeningDriver(id))),
            })
        })
    }
}

async fn a_listening_registry(project: &Project) -> (ChatDb, WorkbenchRegistry) {
    let state = project.root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let database = ChatDb::open(&state.join("workbench.db")).unwrap();
    let registry = WorkbenchRegistry::new(
        database.clone(),
        RegistryPaths {
            home: state.join("home"),
            system: std::collections::BTreeMap::from([("claude", state.join("claude")), ("codex", state.join("codex"))]),
            profiles: state.join("profiles"),
            media: state.join("media"),
        },
        Arc::new(ListeningFactory),
    );
    (database, registry)
}

fn branch_at(folder: &Path) -> String {
    let out = crate::routes::git_command_blocking(folder).unwrap().args(["rev-parse", "--abbrev-ref", "HEAD"]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// `atelier chat move --new fix/it`: a worktree is made on a new branch
/// beside the project's others, and the chat moves into it.
#[tokio::test]
async fn a_chat_moves_into_a_new_worktree_it_asks_for() {
    let project = a_project();
    let (database, registry) = a_registry(&project).await;
    database.create_session(a_chat("chat-1", &project, &project.repo, "idle")).await.unwrap();
    let reply = registry
        .execute(&command(json!({"type":"session.move","sessionId":"chat-1","newWorktree":{"branch":"fix/it"}})))
        .await
        .unwrap_or_else(|error| panic!("NEW_WORKTREE_MOVE refused: {error}"));
    let cwd = PathBuf::from(cwd_of(&database, "chat-1").await);
    assert!(cwd.ends_with("fix-it"), "NEW_WORKTREE_MOVE the chat is in {} ({reply})", cwd.display());
    assert!(cwd.is_dir(), "NEW_WORKTREE_MOVE no folder at {}", cwd.display());
    assert_eq!(branch_at(&cwd), "fix/it");
}

/// An agent asks to move in the middle of its turn: the move waits for the
/// turn to end, then the chat moves and is told where it now works.
#[tokio::test]
async fn a_move_asked_mid_turn_waits_for_the_turn_to_end_then_tells_the_chat() {
    let project = a_project();
    let (database, registry) = a_listening_registry(&project).await;
    database.create_session(a_chat("mover", &project, &project.repo, "idle")).await.unwrap();
    registry.execute(&command(json!({"type":"session.start","sessionId":"mover","provider":"claude"}))).await.unwrap();
    let state = |state: &str| serde_json::from_value(json!({
        "type":"session.state", "sessionId":"mover", "seq":0,
        "at":chrono::Utc::now().to_rfc3339(), "state":state, "label":state,
    })).unwrap();
    database.append(state("thinking")).await.unwrap();
    let reply = registry
        .execute(&command(json!({"type":"session.move","sessionId":"mover","cwd":project.tree.display().to_string(),"whenIdle":true})))
        .await
        .unwrap_or_else(|error| panic!("DEFERRED_MOVE refused mid-turn: {error}"));
    assert_eq!(reply["pending"], true, "DEFERRED_MOVE {reply}");
    assert_eq!(cwd_of(&database, "mover").await, project.repo.display().to_string(), "DEFERRED_MOVE moved before the turn ended");
    database.append(state("idle")).await.unwrap();
    let tree = project.tree.display().to_string();
    let mut waited = 0;
    while cwd_of(&database, "mover").await != tree && waited < 100 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        waited += 1;
    }
    assert_eq!(cwd_of(&database, "mover").await, tree, "DEFERRED_MOVE the chat never moved after its turn");
    let mut waited = 0;
    while !told("mover").iter().any(|text| text.contains("Moved to tree")) && waited < 100 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        waited += 1;
    }
    assert!(told("mover").iter().any(|text| text.contains("Moved to tree")), "DEFERRED_MOVE the chat was not told: {:?}", told("mover"));
}

/// `@task` sent with New worktree from the project folder: the chat moves
/// into a new `task/…` worktree first, then the agent gets the message there.
#[tokio::test]
async fn an_at_task_message_with_a_new_worktree_moves_the_chat_first() {
    let project = a_project();
    let (database, registry) = a_listening_registry(&project).await;
    database.create_session(a_chat("tasker", &project, &project.repo, "idle")).await.unwrap();
    registry
        .execute(&command(json!({"type":"prompt.send","sessionId":"tasker","text":"@task fix the export order","images":[],"workIn":{"new":true}})))
        .await
        .unwrap_or_else(|error| panic!("TASK_PROMPT_MOVE refused: {error}"));
    let cwd = PathBuf::from(cwd_of(&database, "tasker").await);
    assert!(cwd.ends_with("task-fix-the-export-order"), "TASK_PROMPT_MOVE the chat is in {}", cwd.display());
    assert_eq!(branch_at(&cwd), "task/fix-the-export-order");
    assert!(told("tasker").iter().any(|text| text == "@task fix the export order"), "TASK_PROMPT_MOVE the message was not sent: {:?}", told("tasker"));
}

/// The worktree list answers from git and the chat records alone; a checkout's
/// size is measured only when somebody asks for it with `worktree.measure`.
mod measured_on_request {
    use super::*;

    async fn listed(registry: &WorkbenchRegistry, project: &Project) -> Vec<Value> {
        let listed = registry
            .execute(&command(json!({"type":"worktrees.list","projectPath":project.repo.display().to_string()})))
            .await
            .expect("the list was refused");
        listed["trees"].as_array().cloned().unwrap_or_else(|| panic!("no trees in {listed}"))
    }

    async fn measure(registry: &WorkbenchRegistry, project: &Project, tree: &Path) -> Value {
        registry
            .execute(&command(json!({"type":"worktree.measure","projectPath":project.repo.display().to_string(),"path":tree.display().to_string()})))
            .await
            .unwrap_or_else(|error| panic!("MEASURE_REFUSED the measure was refused: {error}"))
    }

    #[tokio::test]
    async fn the_worktree_list_gives_no_size_nobody_asked_for() {
        let project = a_project();
        let (_database, registry) = a_registry(&project).await;
        for tree in listed(&registry, &project).await {
            assert!(tree["bytes"].is_null(), "LIST_MEASURED the list measured a checkout nobody asked about: {tree}");
        }
    }

    #[tokio::test]
    async fn measuring_a_worktree_gives_its_size() {
        let project = a_project();
        let (_database, registry) = a_registry(&project).await;
        std::fs::write(project.tree.join("notes.txt"), vec![b'x'; 50_000]).unwrap();
        let measured = measure(&registry, &project, &project.tree).await;
        let bytes = measured["bytes"].as_u64().unwrap_or_else(|| panic!("no size in {measured}"));
        assert!((51_200..60_000).contains(&bytes), "the size is {bytes}, not README and notes.txt");
    }

    #[tokio::test]
    async fn a_measured_size_is_listed_with_its_worktree_and_no_other() {
        let project = a_project();
        let (_database, registry) = a_registry(&project).await;
        measure(&registry, &project, &project.tree).await;
        let trees = listed(&registry, &project).await;
        let feature = trees.iter().find(|tree| tree["branch"] == json!("feature")).expect("no feature checkout");
        let main = trees.iter().find(|tree| tree["isMain"] == json!(true)).expect("no main checkout");
        assert!(feature["bytes"].as_u64().is_some_and(|bytes| bytes >= 1200), "MEASURED_NOT_KEPT the measured size is not listed: {feature}");
        assert!(main["bytes"].is_null(), "the unmeasured checkout has a size: {main}");
    }

    #[tokio::test]
    async fn the_project_folder_is_measured_without_the_worktrees_inside_it() {
        let project = a_project();
        let (_database, registry) = a_registry(&project).await;
        git(&project.repo, &["worktree", "add", "-q", "-b", "inner", "worktrees/inner"]);
        std::fs::write(project.repo.join("worktrees/inner/big.bin"), vec![0u8; 2_000_000]).unwrap();
        let measured = measure(&registry, &project, &project.repo).await;
        let bytes = measured["bytes"].as_u64().unwrap_or_else(|| panic!("no size in {measured}"));
        assert!(bytes < 1_000_000, "NESTED_COUNTED the project folder counted the worktree inside it: {bytes} bytes");
    }

    #[tokio::test]
    async fn a_folder_outside_the_project_is_not_measured() {
        let project = a_project();
        let (_database, registry) = a_registry(&project).await;
        let outside = project.root.join("elsewhere");
        std::fs::create_dir_all(&outside).unwrap();
        let refused = registry
            .execute(&command(json!({"type":"worktree.measure","projectPath":project.repo.display().to_string(),"path":outside.display().to_string()})))
            .await;
        let error = refused.expect_err("a folder that is no worktree of the project was measured");
        assert!(error.contains("is not a worktree of this project"), "OUTSIDE_ERROR {error}");
    }
}

#[tokio::test]
async fn bare_repo_project_linked_worktree_cannot_be_deleted_and_lists_as_main() {
    let dir = tempfile::tempdir().unwrap();
    let seed = dir.path().join("seed");
    let bare = dir.path().join("repo.git");
    let project_wt = dir.path().join("main");
    let other_wt = dir.path().join("feat");
    std::fs::create_dir_all(&seed).unwrap();
    git(&seed, &["init", "-q", "-b", "main"]);
    git(&seed, &["config", "user.name", "Atelier test"]);
    git(&seed, &["config", "user.email", "atelier@example.invalid"]);
    git(&seed, &["config", "commit.gpgsign", "false"]);
    std::fs::write(seed.join("README.md"), "hello\n").unwrap();
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-qm", "initial"]);

    git(dir.path(), &["clone", "-q", "--bare", seed.to_str().unwrap(), bare.to_str().unwrap()]);
    git(&bare, &["worktree", "add", "-q", project_wt.to_str().unwrap(), "main"]);
    git(&bare, &["worktree", "add", "-q", "-b", "feat", other_wt.to_str().unwrap()]);

    let project = Project {
        _root: dir,
        root: project_wt.parent().unwrap().to_path_buf(),
        repo: project_wt.clone(),
        tree: other_wt.clone(),
    };
    let (_database, registry) = a_registry(&project).await;

    let listed = registry
        .execute(&command(json!({"type":"worktrees.list","projectPath":project.repo.display().to_string()})))
        .await
        .unwrap();
    let trees = listed["trees"].as_array().unwrap();
    let own = trees.iter().find(|t| t["branch"] == json!("main")).unwrap();
    let feat = trees.iter().find(|t| t["branch"] == json!("feat")).unwrap();
    assert_eq!(own["isMain"], json!(true));
    assert_eq!(feat["isMain"], json!(false));

    let refused = registry
        .execute(&command(json!({
            "type": "worktree.delete",
            "projectPath": project.repo.display().to_string(),
            "path": project.repo.display().to_string(),
            "force": true
        })))
        .await;
    assert!(refused.is_err(), "project's own linked worktree must not be deleted");
    assert!(project.repo.exists());
}

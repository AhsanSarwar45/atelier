//! Tasks over HTTP (docs/tasks.md, "HTTP").
//!
//! The CLI (`atelier task`, actor `agent`) and the Tasks screen (actor
//! `owner`) both post to `/task`. What needs the outside world — git, for the
//! commits a `done` names, and the media store, for its evidence files — is
//! done here before the change is handed to the database writer.

use super::grids::prints_for;
use super::tell::{tell_chat, When};
use super::{decoded, presentation_directory, ApiError, WorkbenchState};
use crate::workbench::grids;
use crate::workbench::tasks::{self, checks, types, Request, TaskError};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

fn failed(message: String) -> ApiError {
    ApiError { status: StatusCode::INTERNAL_SERVER_ERROR, message }
}

#[derive(Deserialize)]
pub(super) struct ListQuery {
    project: Option<String>,
    session: Option<String>,
    /// With `session` and no `project`: the session's whole project.
    all: Option<String>,
}

/// GET /api/workbench/tasks?project=ID[&session=ID]
///
/// `session` alone lists that session's tasks; `session` with `all=1` lists
/// its project's. The answer names the project, for the CLI.
pub(super) async fn list(
    State(state): State<WorkbenchState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    let project = match (&query.project, &query.session) {
        (Some(project), _) => project.clone(),
        (None, Some(session)) => {
            state
                .database()
                .get_session(session.clone())
                .await
                .map_err(failed)?
                .ok_or_else(|| ApiError::not_found(format!("no session {session}")))?
                .project_id
        }
        (None, None) => return Err("project or session is required".to_string().into()),
    };
    let everything = matches!(query.all.as_deref(), Some("1" | "true" | "yes"));
    let session = if everything { None } else { query.session.clone() };
    let listed_project = project.clone();
    let mut tasks = state
        .database()
        .read_tasks(move |store| {
            let rows = tasks::list(store.connection(), Some(&listed_project), session.as_deref())?;
            Ok(rows.iter().map(|row| (tasks::to_json(store, row), folder_of(store, row))).collect::<Vec<_>>())
        })
        .await
        .map_err(failed)?;
    let fallback = project_folder(&state, &project);
    let named = fallback.as_deref().and_then(|root| tasks::switch::merge_branch_for(std::path::Path::new(root)));
    for (task, folder) in &mut tasks {
        with_merged(task, folder.as_deref().or(fallback.as_deref()), named.as_deref()).await;
    }
    let tasks: Vec<Value> = tasks.into_iter().map(|(task, _)| task).collect();
    Ok(Json(json!({"projectId": project, "tasks": tasks})))
}

/// GET /api/workbench/tasks/:project/:number
pub(super) async fn detail(
    State(state): State<WorkbenchState>,
    Path((project, number)): Path<(String, i64)>,
) -> Result<Json<Value>, ApiError> {
    let fallback = project_folder(&state, &project);
    let found = state
        .database()
        .read_tasks(move |store| {
            let Some(row) = tasks::get(store.connection(), &project, number)? else {
                return Ok(None);
            };
            let events = tasks::events(store.connection(), &project, number)?;
            Ok(Some((tasks::to_json(store, &row), folder_of(store, &row), events)))
        })
        .await
        .map_err(failed)?;
    let (mut task, folder, events) =
        found.ok_or_else(|| ApiError::not_found(format!("there is no task #{number} in this project")))?;
    let named = fallback.as_deref().and_then(|root| tasks::switch::merge_branch_for(std::path::Path::new(root)));
    with_merged(&mut task, folder.as_deref().or(fallback.as_deref()), named.as_deref()).await;
    Ok(Json(json!({"task": task, "events": events})))
}

/// GET /api/workbench/task-proposals/:project/:id
pub(super) async fn proposal(
    State(state): State<WorkbenchState>,
    Path((project, id)): Path<(String, i64)>,
) -> Result<Json<Value>, ApiError> {
    let found = state
        .database()
        .read_tasks(move |store| Ok(tasks::get_proposal(store.connection(), &project, id)?.map(|p| tasks::proposal_json(&p))))
        .await
        .map_err(failed)?;
    found
        .map(|proposal| Json(json!({"proposal": proposal})))
        .ok_or_else(|| ApiError::not_found(format!("there is no proposal {id} in this project")))
}

/// The folder a task's commits are looked for in: that of the session the task is assigned to.
fn folder_of(store: &crate::workbench::store::Store, task: &tasks::TaskRow) -> Option<String> {
    let session = task.session_id.as_ref().or(task.created_by.as_ref())?;
    store.get_session(session).ok().flatten().map(|session| session.cwd)
}

/// The project's own folder, for a task whose session has been removed.
pub(super) fn project_folder(state: &WorkbenchState, project: &str) -> Option<String> {
    let found = state.projects()?.get_project(project).ok()?;
    Some(found.local_path.filter(|path| !path.is_empty()).unwrap_or(found.path))
}

/// `merged`: for a done task with commits, whether every one is in the base
/// branch (`named`, the user's target branch, else the repository's
/// default; `tasks::git::merged`); null when there is nothing to say.
async fn with_merged(task: &mut Value, folder: Option<&str>, named: Option<&str>) {
    let commits: Vec<String> = task["result"]["commits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let merged = match folder {
        Some(folder) if task["status"] == "done" && !commits.is_empty() && std::path::Path::new(folder).is_dir() => {
            tasks::git::merged(std::path::Path::new(folder), named, &commits).await
        }
        _ => None,
    };
    task["merged"] = json!(merged);
}

#[derive(Deserialize)]
pub(super) struct KindsQuery {
    session: Option<String>,
    project: Option<String>,
}

/// The project a types call is about: the chat's, the one named, or none
/// (the install's types alone).
async fn kinds_project(state: &WorkbenchState, session: Option<&str>, project: Option<&str>) -> Result<Option<String>, ApiError> {
    if let Some(id) = session.filter(|id| !id.is_empty()) {
        let found = state
            .database()
            .get_session(id.to_string())
            .await
            .map_err(failed)?
            .ok_or_else(|| format!("no chat session {id}: ATELIER_CHAT_SESSION_ID must name a chat in this app"))?;
        return Ok(Some(found.project_id));
    }
    Ok(project.filter(|id| !id.is_empty()).map(str::to_string))
}

/// The data folder, and the project's folder for its task types.
fn kinds_folders(state: &WorkbenchState, project: Option<&str>) -> Result<(std::path::PathBuf, Option<std::path::PathBuf>), ApiError> {
    let data = crate::workbench::library::data_dir()?;
    let dir = match project {
        None => None,
        Some(project) => {
            let folder = project_folder(state, project).ok_or_else(|| format!("there is no project {project}"))?;
            Some(
                tasks::catalog::project_dir(&data, std::path::Path::new(&folder))
                    .ok_or_else(|| "Register this project before changing its task types".to_string())?,
            )
        }
    };
    Ok((data, dir))
}

/// GET /api/workbench/task-types: the types a chat's (or a project's) tasks
/// may use, with their default items and skills, and the library's skills.
pub(super) async fn kinds(State(state): State<WorkbenchState>, Query(query): Query<KindsQuery>) -> Result<Json<Value>, ApiError> {
    let project = kinds_project(&state, query.session.as_deref(), query.project.as_deref()).await?;
    let folder = project.as_deref().and_then(|project| project_folder(&state, project));
    let catalog = tasks::catalog::for_folder(folder.as_deref().map(std::path::Path::new))?;
    let mut listing = catalog.listing();
    // The changes undone in each scope, so a change's card says Undone after a reload.
    let data = crate::workbench::library::data_dir()?;
    let dir = folder.as_deref().and_then(|folder| tasks::catalog::project_dir(&data, std::path::Path::new(folder)));
    let mut undone = json!({"install": tasks::catalog::undone(&data, None, "install")?});
    if dir.is_some() {
        undone["project"] = json!(tasks::catalog::undone(&data, dir.as_deref(), "project")?);
    }
    listing["undone"] = undone;
    // The library's skills, which a type may name.
    let library = crate::workbench::library::resolve(&data, folder.as_deref().map(std::path::Path::new));
    listing["library"] = json!(library.map(|snapshot| snapshot.skills()).unwrap_or_default());
    Ok(Json(listing))
}

#[derive(Deserialize)]
pub(super) struct SwitchQuery {
    project: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct SwitchChange {
    /// `install` or `project`.
    scope: String,
    /// `enabled` (Use tasks, the default), `approval` (Require approval),
    /// `merge` (Require merge) or `mergeBranch` (its target branch).
    setting: Option<String>,
    /// `null` forgets a project's own choice, so it follows the app's.
    enabled: Option<bool>,
    /// For `mergeBranch`: the branch; `null` or blank forgets it.
    #[serde(default)]
    branch: Option<String>,
}

/// For Use tasks (at the top level) and Require approval (`approval`): the
/// install's choice, the project's own (or null) and what applies.
fn switch_state(state: &WorkbenchState, project: Option<&str>) -> Result<Value, ApiError> {
    let (data, dir) = kinds_folders(state, project)?;
    let scoped = |key: &str| {
        let install = tasks::switch::read_key(&data, key).unwrap_or(true);
        let own = dir.as_deref().and_then(|dir| tasks::switch::read_key(dir, key));
        json!({"install": install, "project": own, "enabled": own.unwrap_or(install)})
    };
    let mut answer = scoped(tasks::switch::ENABLED);
    answer["approval"] = scoped(tasks::switch::APPROVAL);
    // Require merge is off unless a scope turns it on.
    let install = tasks::switch::read_key(&data, tasks::switch::MERGE).unwrap_or(false);
    let own = dir.as_deref().and_then(|dir| tasks::switch::read_key(dir, tasks::switch::MERGE));
    answer["merge"] = json!({"install": install, "project": own, "enabled": own.unwrap_or(install)});
    let install = tasks::switch::read_text(&data, tasks::switch::MERGE_BRANCH);
    let own = dir.as_deref().and_then(|dir| tasks::switch::read_text(dir, tasks::switch::MERGE_BRANCH));
    answer["mergeBranch"] = json!({"install": install, "project": own, "branch": own.clone().or(install)});
    Ok(answer)
}

/// Whether an agent in `project` must ask the user before it creates a task.
fn approval_needed(state: &WorkbenchState, project: &str) -> bool {
    let Ok(data) = crate::workbench::library::data_dir() else { return true };
    let folder = project_folder(state, project);
    tasks::switch::approval(&data, folder.as_deref().map(std::path::Path::new))
}

/// GET /api/workbench/tasks-switch: whether tasks are on for the app, and
/// for `project` when it is given (docs/tasks.md, "Turning tasks off").
pub(super) async fn tasks_switch(State(state): State<WorkbenchState>, Query(query): Query<SwitchQuery>) -> Result<Json<Value>, ApiError> {
    Ok(Json(switch_state(&state, query.project.as_deref().filter(|id| !id.is_empty()))?))
}

/// PUT /api/workbench/tasks-switch: the user turns tasks on or off for the
/// app, or for `project`. Reload the instructions for affected chats.
pub(super) async fn set_tasks_switch(
    State(state): State<WorkbenchState>,
    Query(query): Query<SwitchQuery>,
    Json(change): Json<SwitchChange>,
) -> Result<Json<Value>, ApiError> {
    let project = query.project.as_deref().filter(|id| !id.is_empty());
    let (data, dir) = kinds_folders(&state, project)?;
    let key = match change.setting.as_deref().unwrap_or(tasks::switch::ENABLED) {
        tasks::switch::ENABLED => tasks::switch::ENABLED,
        tasks::switch::APPROVAL => tasks::switch::APPROVAL,
        tasks::switch::MERGE => tasks::switch::MERGE,
        tasks::switch::MERGE_BRANCH => tasks::switch::MERGE_BRANCH,
        other => return Err(format!("unknown setting {other}: use enabled, approval, merge or mergeBranch").into()),
    };
    let folder = match change.scope.as_str() {
        "install" => data.clone(),
        "project" => dir.clone().ok_or_else(|| "name the project to change".to_string())?,
        other => return Err(format!("unknown scope {other}: use install or project").into()),
    };
    let before = switch_state(&state, project)?;
    if key == tasks::switch::MERGE_BRANCH {
        let branch = change.branch.as_deref().map(str::trim).filter(|name| !name.is_empty());
        if let Some(name) = branch {
            if !branch_name_ok(name).await {
                return Err(format!("{name} is not a valid branch name").into());
            }
        }
        tasks::switch::write_text(&folder, key, branch)?;
    } else {
        // The install always holds a choice; Require merge's default is off.
        let default = key != tasks::switch::MERGE;
        let value = if change.scope == "install" { Some(change.enabled.unwrap_or(default)) } else { change.enabled };
        tasks::switch::write_key(&folder, key, value)?;
    }
    let answer = switch_state(&state, project)?;
    if before != answer {
        if change.scope == "install" {
            state.registry().reload_guidance(None).await;
        } else if let Some(path) = project.and_then(|id| project_folder(&state, id)) {
            state.registry().reload_guidance(Some(std::path::Path::new(&path))).await;
        }
    }
    // Kept in a file, where no trigger sees it: recorded for every window.
    // An install-wide change (no project) is every project's: key `*`.
    state.database().record_change("tasksSwitch", project.unwrap_or("*").to_string(), None).await?;
    Ok(Json(answer))
}

/// Whether git takes `name` as a branch name (`git check-ref-format --branch`).
async fn branch_name_ok(name: &str) -> bool {
    if name.starts_with('-') {
        return false;
    }
    tokio::process::Command::new("git")
        .args(["check-ref-format", "--branch", name])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .is_ok_and(|status| status.success())
}

#[derive(Deserialize)]
pub(super) struct KindsChange {
    session: Option<String>,
    project: Option<String>,
    /// `atelier task types create|edit|disable|enable`'s change
    /// (catalog.rs `change`), or `{action: undo, scope, id?}` from the user:
    /// with `id`, only if that change is still the scope's last.
    change: Value,
}

/// POST /api/workbench/task-types: change a scope's task types, or undo the
/// last change. Every change is told to the app, which shows it to the user.
pub(super) async fn change_kinds(State(state): State<WorkbenchState>, Json(request): Json<KindsChange>) -> Result<Json<Value>, ApiError> {
    let project = kinds_project(&state, request.session.as_deref(), request.project.as_deref()).await?;
    let (data, dir) = kinds_folders(&state, project.as_deref())?;
    let scope = request.change["scope"].as_str().unwrap_or("project");
    let (summary, id) = if request.change["action"] == "undo" {
        let id = request.change["id"].as_str().filter(|id| !id.is_empty());
        (tasks::catalog::undo_change(&data, dir.as_deref(), scope, id)?, None)
    } else {
        tasks::catalog::change_with_id(&data, dir.as_deref(), &request.change)?
    };
    let mut answer = json!({"summary": summary});
    // Kept in a file, where no trigger sees it: recorded for every window.
    // An install-wide change (no project) is every project's: key `*`.
    state.database().record_change("taskTypes", project.clone().unwrap_or_else(|| "*".into()), None).await?;
    if let Some(project) = &project {
        // The card the chat shows for the change, with its Undo.
        if let Some(id) = &id {
            let widget = tasks::catalog::widget(project, scope, &summary, id)?;
            if let Some(chat) = request.session.as_deref() {
                crate::workbench::wire::printed_card(chat, &widget);
            }
            answer["widget"] = json!(widget);
        }
    }
    Ok(Json(answer))
}

#[derive(Deserialize)]
pub(super) struct ActionRequest {
    action: String,
    actor: String,
    session: Option<String>,
    project: Option<String>,
    number: Option<i64>,
    #[serde(default)]
    payload: Value,
    /// Evidence files the CLI read for `done` or `check`, by the path the result names,
    /// base64'd — the presenter's upload, reused.
    #[serde(default)]
    files: BTreeMap<String, String>,
    /// Only the app's E2E harness sets this, as for the presenter.
    #[serde(default)]
    ephemeral: bool,
    /// The user's `create`: the grid cells picked, `{slug, rows, cols,
    /// onlyGaps}` with rows and cols a list of ids or `"*"`.
    #[serde(default)]
    grid: Option<Value>,
    /// The user's `create`: the chat to hold the task, or `"new"`.
    #[serde(default)]
    chat: Option<String>,
    /// The user's `create` in a new chat: the provider to start it on;
    /// left off, the project's latest chat's.
    #[serde(default)]
    provider: Option<String>,
    /// The user's answer given by a workflow run's Automatic switch: the chat
    /// is told only what happened, and the workflow decides what comes next.
    #[serde(default)]
    by_workflow: bool,
}

/// The project's `[tasks]` settings, from its manifest.
fn task_settings(state: &WorkbenchState, project: &str, fallback: Option<&str>) -> crate::project_manifest::TaskSettings {
    match project_folder(state, project).or_else(|| fallback.map(str::to_string)) {
        Some(folder) => checks::project_settings(std::path::Path::new(&folder)),
        None => Default::default(),
    }
}

/// The task types the project offers: built-ins, the install's and its own.
fn type_catalog(state: &WorkbenchState, project: &str) -> Result<tasks::catalog::Catalog, ApiError> {
    let folder = project_folder(state, project);
    tasks::catalog::for_folder(folder.as_deref().map(std::path::Path::new)).map_err(ApiError::from)
}

/// For a draft with checks, in the folder its checks run in: the locked
/// files' hashes, the check files missing, and the weak-check lint.
async fn draft_check_results(state: &WorkbenchState, project: &str, folder: Option<&str>, kind: &Value, plan: &Value) -> Option<checks::CheckResults> {
    let folder = folder?.to_string();
    let harness = task_settings(state, project, Some(&folder)).harness;
    let (kind, plan) = (kind.as_str().unwrap_or_default().to_string(), plan.clone());
    tokio::task::spawn_blocking(move || checks::draft_check_results(std::path::Path::new(&folder), &kind, &plan, &harness)).await.ok()
}

/// For start, check, done, an amend and its approval, of a task with checks: run
/// what the writer judges (checks.rs `measure`), in the task's folder (the
/// agent's chat, or for the user the chat the task is assigned to). `None` for a task
/// made before checks, or another action.
async fn measure_task_checks(
    state: &WorkbenchState,
    project: &str,
    number: Option<i64>,
    action: &str,
    actor: &str,
    cwd: Option<&str>,
    payload: &Value,
) -> Option<checks::CheckResults> {
    if !matches!((actor, action), ("agent", "start" | "check" | "done" | "amend")) {
        return None;
    }
    let (asked, number) = (project.to_string(), number?);
    let (task, claimed_folder) = state
        .database()
        .read_tasks(move |store| {
            Ok(tasks::get(store.connection(), &asked, number)?.map(|task| {
                let folder = folder_of(store, &task);
                (task, folder)
            }))
        })
        .await
        .ok()
        .flatten()?;
    if !tasks::check_state::has_checks(&task) {
        return None;
    }
    let folder = cwd.map(str::to_string).or(claimed_folder).or_else(|| project_folder(state, project));
    let Some(folder) = folder else {
        return Some(checks::CheckResults { error: Some("the task's chat has no folder".into()), ..Default::default() });
    };
    let measure = match action {
        "start" => checks::Measure::Start,
        "check" => checks::Measure::Item(payload["item"].as_str().unwrap_or_default().trim().to_string()),
        "done" => checks::Measure::Done { test_command: task_settings(state, project, Some(&folder)).test_command },
        "amend" => checks::Measure::Amend { plan: payload.get("plan").filter(|plan| !plan.is_null())?.clone() },
        _ => return None,
    };
    let stored = task.check_state.clone().unwrap_or(Value::Null);
    let at = chrono::Utc::now().timestamp_millis();
    Some(checks::measure(std::path::Path::new(&folder), &task.kind, &task.plan, &stored, measure, at).await)
}

/// A session's folder.
/// Where Create task puts its chat, checked and not yet made.
struct WorkIn {
    /// The chat's folder now.
    from: std::path::PathBuf,
    /// The project folder, where a new worktree is made from.
    project: std::path::PathBuf,
    /// An existing worktree, or `None` for a new one.
    into: Option<std::path::PathBuf>,
    /// The check files with uncommitted changes, which go with the chat.
    carry: Vec<String>,
}

/// Whether `file` in `folder` differs from what `folder` has committed.
fn uncommitted(folder: &std::path::Path, file: &str) -> bool {
    crate::routes::git_command_blocking(folder)
        .and_then(|mut git| git.args(["status", "--porcelain", "--", file]).output())
        .is_ok_and(|out| !out.stdout.is_empty())
}

/// Check `work_in` (`{new:true}` or `{path}`) for `proposal`'s chat. A
/// worktree with its own uncommitted change to a check file is refused, so
/// nothing is written over.
async fn work_in_place(state: &WorkbenchState, proposal: &tasks::ProposalRow, work_in: &Value) -> Result<WorkIn, String> {
    use crate::workbench::worktrees;
    let session = state
        .database()
        .get_session(proposal.session_id.clone())
        .await?
        .ok_or_else(|| format!("no chat {}", proposal.session_id))?;
    let from = worktrees::canonical(std::path::Path::new(&session.cwd));
    let project = std::path::PathBuf::from(&session.project_path);
    let into = if work_in["new"] == json!(true) {
        None
    } else if let Some(path) = work_in["path"].as_str() {
        let target = worktrees::canonical(std::path::Path::new(path));
        let trees = worktrees::list(&project).await?;
        if !trees.iter().any(|tree| worktrees::canonical(&tree.path) == target) {
            return Err(format!("{path} is not a worktree of this project"));
        }
        Some(target)
    } else {
        return Err("workIn is {new:true} or {path}".into());
    };
    let files = checks::check_files(&proposal.kind, &proposal.plan);
    let (source, target) = (from.clone(), into.clone());
    let (carry, clashes) = tokio::task::spawn_blocking(move || {
        let carry: Vec<String> = files.into_iter().filter(|file| uncommitted(&source, file)).collect();
        let clashes: Vec<String> = match &target {
            Some(target) if *target != source => carry
                .iter()
                .filter(|file| uncommitted(target, file) && std::fs::read(target.join(file)).ok() != std::fs::read(source.join(file)).ok())
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        (carry, clashes)
    })
    .await
    .map_err(|error| error.to_string())?;
    if !clashes.is_empty() {
        let name = into.as_ref().and_then(|tree| tree.file_name()).map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
        return Err(format!(
            "{name} has its own uncommitted changes to {}. Commit or undo them there, or pick another place.",
            clashes.join(", ")
        ));
    }
    Ok(WorkIn { from, project, into, carry })
}

/// Make the worktree `place` names if it is new, on `task/N-title`, copy the
/// check files into it and move chat `session` there, after its turn if one is
/// running. Returns the worktree's name.
async fn move_for_work(state: &WorkbenchState, session: &str, place: WorkIn, number: Option<i64>, title: &str) -> Result<String, String> {
    use crate::workbench::protocol::{Command, CommandKind};
    let target = match place.into {
        Some(target) => target,
        None => {
            let slug = crate::workbench::worktrees::branch_slug(title);
            let branch = match (number, slug.is_empty()) {
                (Some(number), false) => format!("task/{number}-{slug}"),
                (Some(number), true) => format!("task/{number}"),
                (None, false) => format!("task/{slug}"),
                (None, true) => "task/new".to_string(),
            };
            state.registry.make_worktree(&place.project, &branch, None).await?
        }
    };
    if target != place.from {
        for file in &place.carry {
            let (from, into) = (place.from.join(file), target.join(file));
            if !from.is_file() {
                continue;
            }
            if let Some(parent) = into.parent() {
                std::fs::create_dir_all(parent).map_err(|error| format!("Couldn't copy {file}: {error}"))?;
            }
            std::fs::copy(&from, &into).map_err(|error| format!("Couldn't copy {file}: {error}"))?;
        }
    }
    let moving = Command {
        kind: CommandKind::SessionMove,
        fields: serde_json::Map::from_iter([
            ("sessionId".into(), json!(session)),
            ("cwd".into(), json!(target.display().to_string())),
            ("whenIdle".into(), json!(true)),
        ]),
    };
    state.registry.execute(&moving).await?;
    state.publish_external_sessions().await;
    Ok(target.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_else(|| target.display().to_string()))
}

async fn session_folder(state: &WorkbenchState, session: &str) -> Option<String> {
    state.database().get_session(session.to_string()).await.ok().flatten().map(|session| session.cwd)
}

/// The commit SHAs a done payload or a task's result names, as done stores them.
fn payload_commits(value: &Value) -> Vec<String> {
    value["commits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|sha| sha.trim().to_ascii_lowercase())
        .filter(|sha| (7..=40).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect()
}

/// Where task #`number`'s commits stand against Require merge's target
/// branch, asked in `folder`: None when Require merge is off for the project
/// or there are no commits. `approved` words the steps for an approval.
async fn merge_state(state: &WorkbenchState, project: &str, folder: &str, commits: &[String], number: i64, approved: bool) -> Option<tasks::MergeState> {
    if commits.is_empty() {
        return None;
    }
    let data = crate::workbench::library::data_dir().ok()?;
    let root = project_folder(state, project);
    let named = tasks::switch::merge_rule(&data, root.as_deref().map(std::path::Path::new))?;
    let dir = std::path::Path::new(folder);
    let Some(branch) = tasks::git::target_branch(dir, named.as_deref()).await else {
        return Some(tasks::MergeState {
            branch: "the target branch".into(),
            error: Some("no target branch is set in Settings → Tasks and the repository has no origin/HEAD, main or master".into()),
            ..Default::default()
        });
    };
    let (unmerged, error) = match tasks::git::unmerged(dir, &branch, commits).await {
        Ok(unmerged) => (unmerged, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    let (head, facts) = if unmerged.is_empty() {
        (String::new(), None)
    } else {
        let short: Vec<&str> = unmerged.iter().map(|sha| &sha[..sha.len().min(10)]).collect();
        let status = if approved { format!(" Task #{number} is approved.") } else { String::new() };
        let head = format!("Require merge is on.{status} Merge {} into {branch} to finish task #{number}.", short.join(", "));
        (head, Some(tasks::git::merge_facts(dir, Some(&branch)).await))
    };
    Some(tasks::MergeState { branch, unmerged, error, commits: commits.to_vec(), head, facts })
}

/// Which of these commits the repository at `cwd` does not have.
async fn missing_commits(cwd: &str, commits: &[String]) -> HashSet<String> {
    let mut missing = HashSet::new();
    for sha in commits {
        let found = match crate::routes::git_command(cwd) {
            Ok(mut git) => git
                .args(["cat-file", "-e", &format!("{sha}^{{commit}}")])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .await
                .is_ok_and(|status| status.success()),
            Err(_) => false,
        };
        if !found {
            missing.insert(sha.clone());
        }
    }
    missing
}

/// Store each uploaded evidence file and put its served address where the
/// result named its path.
pub(super) fn store_evidence(
    result: &mut Value,
    files: BTreeMap<String, String>,
    directory: &std::path::Path,
) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let mut named = Vec::new();
    tasks::media_strings(result, &mut named);
    let files = decoded(files)?;
    let mut stored = HashMap::new();
    for path in named {
        let Some(bytes) = files.get(&path) else { continue };
        let lower = path.to_ascii_lowercase();
        let image = types::IMAGE_EXTENSIONS.iter().any(|ext| lower.ends_with(&format!(".{ext}")));
        let asset = if image {
            crate::workbench::media::import_image(bytes, &path, directory)?
        } else {
            crate::workbench::media::import_attachment(bytes, &path, directory)?
        };
        stored.insert(path, format!("{}{asset}", types::SERVED));
    }
    tasks::replace_strings(result, &stored);
    Ok(())
}

/// POST /api/workbench/task
pub(super) async fn act(
    State(state): State<WorkbenchState>,
    Json(request): Json<ActionRequest>,
) -> Result<Json<Value>, ApiError> {
    let (project, session, cwd) = match request.actor.as_str() {
        "agent" => {
            let id = request
                .session
                .clone()
                .ok_or_else(|| "session is required for agent actions".to_string())?;
            let session = state
                .database()
                .get_session(id.clone())
                .await
                .map_err(failed)?
                .ok_or_else(|| format!("no chat session {id}: ATELIER_CHAT_SESSION_ID must name a chat in this app"))?;
            (session.project_id, Some(id), Some(session.cwd))
        }
        "owner" => (
            request
                .project
                .clone()
                .ok_or_else(|| "project is required for owner actions".to_string())?,
            None,
            None,
        ),
        other => return Err(format!("actor must be agent or owner, not \"{other}\"").into()),
    };
    // The chat an agent's card is drawn in, whatever the agent does with the
    // command's output.
    let printed_for = session.clone();
    let approval_off = request.actor == "agent"
        && matches!(request.action.as_str(), "create" | "propose")
        && !approval_needed(&state, &project);
    let mut request = request;
    if approval_off && request.action == "propose" {
        // The user turned approval off: a chat whose guidance still says
        // propose gets the task at once, as a create would.
        request.action = "create".into();
    }
    if request.action == "propose" && request.actor == "agent" {
        let session = session.unwrap_or_default();
        let payload = request.payload;
        let now = chrono::Utc::now().timestamp_millis();
        let asked_project = project.clone();
        let check_results = draft_check_results(&state, &project, cwd.as_deref(), &payload["type"], &payload["plan"]).await;
        let types = type_catalog(&state, &project)?;
        let outcome = state
            .database()
            .write_tasks(move |store| {
                tasks::propose(store, &asked_project, &session, &payload, check_results.as_ref(), now, &types)
                    .map(|(proposal, summary)| (tasks::proposal_json(&proposal), summary))
            })
            .await
            .map_err(failed)?;
        let (proposal, summary) = refused_or(outcome)?;
        let widget = tasks::proposal_widget(&proposal).map_err(failed)?;
        crate::workbench::wire::printed_card(printed_for.as_deref().unwrap_or_default(), &widget);
        return Ok(Json(json!({"proposal": proposal, "widget": widget, "summary": summary})));
    }
    if request.action == "answer_proposal" && request.actor == "owner" {
        let id = request.number.ok_or_else(|| "number is required: the proposal's id".to_string())?;
        let choice = request.payload["choice"]
            .as_str()
            .ok_or_else(|| format!("choice is required: one of {}", tasks::PROPOSAL_CHOICES.join(", ")))?
            .to_string();
        let now = chrono::Utc::now().timestamp_millis();
        if choice == "changes" {
            let note = request.payload["note"].as_str().unwrap_or_default().to_string();
            let answered = project.clone();
            let outcome = state
                .database()
                .write_tasks(move |store| {
                    tasks::request_changes(store, &answered, id, &note, now)
                        .map(|proposal| (tasks::proposal_json(&proposal), tasks::answer_prompt(&proposal), proposal.session_id))
                })
                .await
                .map_err(failed)?;
            let (proposal, prompt, session) = refused_or(outcome)?;
            let telling = state.clone();
            let said = prompt.clone();
            let from = super::tell::from("proposal", "You asked for changes to the proposal");
            tokio::spawn(async move { tell_chat(&telling, &session, said, from, When::AfterToolCall).await });
            return Ok(Json(json!({"proposal": proposal, "task": null, "summary": prompt})));
        }
        let asked = project.clone();
        let found = state
            .database()
            .read_tasks(move |store| tasks::get_proposal(store.connection(), &asked, id))
            .await
            .map_err(failed)?;
        // Create task approves the checks: lock their files as they are now.
        let check_results = match found.as_ref().filter(|_| choice == "create") {
            Some(proposal) => {
                let folder = session_folder(&state, &proposal.session_id).await;
                draft_check_results(&state, &project, folder.as_deref(), &json!(proposal.kind), &proposal.plan).await
            }
            None => None,
        };
        // Where the work happens, checked before anything is answered: a
        // refusal leaves the proposal waiting and the chat where it is.
        let place = match (request.payload.get("workIn").filter(|place| !place.is_null()), found.as_ref()) {
            (Some(work_in), Some(proposal)) if matches!(choice.as_str(), "create" | "just_do_it") => {
                Some(work_in_place(&state, proposal, work_in).await?)
            }
            _ => None,
        };
        let answered = project.clone();
        let outcome = state
            .database()
            .write_tasks(move |store| {
                tasks::answer_proposal(store, &answered, id, &choice, check_results.as_ref(), now).map(|(proposal, task, grids)| {
                    let prompt = tasks::answer_prompt(&proposal);
                    (tasks::proposal_json(&proposal), task.map(|task| tasks::to_json(store, &task)), prompt, proposal.session_id, grids)
                })
            })
            .await
            .map_err(failed)?;
        let (proposal, task, prompt, session, _) = refused_or(outcome)?;
        let from = super::tell::from("proposal", match (&task, proposal["status"].as_str()) {
            (Some(task), _) => format!("You created task #{} from the proposal", task["number"]),
            (None, Some("cancelled")) => "You cancelled the proposal".to_string(),
            _ => "You chose to work without a task".to_string(),
        });
        // The answer is saved. Making a worktree checks out the whole project,
        // which in a large repository takes longer than the screen waits, so it
        // happens after the reply, in a job the request does not own: a screen
        // that stops waiting drops the request, and with it any work still in
        // it, which left a branch with no worktree and a chat never told.
        let moving = place.map(|place| {
            let number = task.as_ref().and_then(|task| task["number"].as_i64());
            (place, number, proposal["title"].as_str().unwrap_or_default().to_string())
        });
        let summary = match moving {
            Some(_) => format!("{prompt}\n\nThe worktree is being made; this chat moves into it when it is ready."),
            None => prompt.clone(),
        };
        let telling = state.clone();
        tokio::spawn(async move {
            let said = match moving {
                Some((place, number, title)) => match move_for_work(&telling, &session, place, number, &title).await {
                    Ok(name) => format!("{prompt}\n\nThis chat now works in the worktree {name}; the check files went with it."),
                    Err(error) => format!("{prompt}\n\nThis chat couldn't move to the worktree: {error}"),
                },
                None => prompt,
            };
            // The agent stopped to wait for this; it hears the answer as its
            // next message, queued behind a turn still running.
            tell_chat(&telling, &session, said, from, When::AfterToolCall).await
        });
        return Ok(Json(json!({"proposal": proposal, "task": task, "summary": summary})));
    }
    if request.action == "create" && request.actor == "owner" {
        return owner_create(&state, project, request.grid, request.chat, request.provider).await;
    }
    let mut payload = request.payload;
    let mut missing = HashSet::new();
    let mut visual = Vec::new();
    if request.action == "check" && request.actor == "agent" {
        // One item's entry carries its evidence the way a done result does.
        if let Some(entry) = payload.get_mut("entry") {
            let directory = presentation_directory(&state, request.ephemeral)?;
            store_evidence(entry, request.files, &directory)?;
        }
    } else if request.action == "done" && request.actor == "agent" {
        if let Some(result) = payload.get_mut("result") {
            let directory = presentation_directory(&state, request.ephemeral)?;
            store_evidence(result, request.files, &directory)?;
        }
        let commits: Vec<String> = payload["commits"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|sha| sha.trim().to_ascii_lowercase())
            .filter(|sha| (7..=40).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit()))
            .collect();
        if let Some(cwd) = cwd.as_deref() {
            missing = missing_commits(cwd, &commits).await;
            // The safety net under feature and bug: which of the files the
            // commits change show on screen, by the project's own list.
            let changed = tasks::git::changed_files(std::path::Path::new(cwd), &commits).await;
            if !changed.is_empty() {
                let folder = project_folder(&state, &project).unwrap_or_else(|| cwd.to_string());
                let patterns = tasks::visual::project_patterns(std::path::Path::new(&folder));
                visual = tasks::visual::visual_files(&changed, &patterns);
            }
        }
    }
    // Require merge: where the commits stand against the target branch, for
    // a done (the payload's commits, in the chat's folder) or the user's
    // approval (the task's commits, in its chat's folder).
    let merge = match (request.action.as_str(), request.actor.as_str()) {
        ("done", "agent") => match (cwd.as_deref(), request.number) {
            (Some(folder), Some(number)) => {
                let commits = payload_commits(&payload);
                merge_state(&state, &project, folder, &commits, number, false).await
            }
            _ => None,
        },
        ("approve" | "approve_merge", "owner") => match request.number {
            Some(number) => {
                let grant = request.action == "approve_merge";
                if grant && request.by_workflow {
                    return Err("Only the user can allow a merge with uncommitted changes.".to_string().into());
                }
                let listed = project.clone();
                let found = state
                    .database()
                    .read_tasks(move |store| Ok(tasks::get(store.connection(), &listed, number)?.map(|row| {
                        let commits = if grant {
                            row.merge_permission.as_ref().map(|permission| permission.commits().to_vec()).unwrap_or_default()
                        } else {
                            row.result.as_ref().map(payload_commits).unwrap_or_default()
                        };
                        (folder_of(store, &row), commits)
                    })))
                    .await
                    .map_err(failed)?;
                match found {
                    Some((folder, commits)) => {
                        let folder = if grant { folder } else { folder.or_else(|| project_folder(&state, &project)) };
                        match folder {
                            Some(folder) => merge_state(&state, &project, &folder, &commits, number, !grant).await,
                            None => None,
                        }
                    }
                    None => None,
                }
            }
            None => None,
        },
        _ => None,
    };
    let action = request.action.clone();
    let actor = request.actor.clone();
    let by_workflow = request.by_workflow;
    let note = payload["note"].as_str().unwrap_or_default().to_string();
    if request.action == "done" && request.actor == "agent" {
        // Refuse a malformed payload before the checks run, which can take minutes.
        let first = Request {
            action: request.action.clone(),
            actor: request.actor.clone(),
            session: session.clone(),
            project: project.clone(),
            number: request.number,
            payload: payload.clone(),
            missing_commits: missing.clone(),
            cwd: cwd.clone(),
            visual_files: visual.clone(),
            merge: merge.clone(),
            now: chrono::Utc::now().timestamp_millis(),
            ..Default::default()
        };
        let outcome = state.database().write_tasks(move |store| {
            tasks::precheck_done(store, &first).map(|waiting| waiting.map(|task| tasks::to_json(store, &task)))
        }).await.map_err(failed)?;
        if let Some(task) = refused_or(outcome)? {
            let widget = tasks::widget("done", &task, &json!({})).map_err(failed)?;
            crate::workbench::wire::printed_card(printed_for.as_deref().unwrap_or_default(), &widget);
            let branch = task["mergePermission"]["branch"].as_str().unwrap_or_default();
            let summary = format!("{branch} has uncommitted changes. Wait for the user to select Allow merge on the task card. The chat will receive the merge instructions.");
            return Ok(Json(json!({"task": task, "widget": widget, "summary": summary, "failed": true})));
        }
    }
    let check_results = if request.action == "create" && request.actor == "agent" {
        draft_check_results(&state, &project, cwd.as_deref(), &payload["type"], &payload["plan"]).await
    } else {
        measure_task_checks(&state, &project, request.number, &request.action, &request.actor, cwd.as_deref(), &payload).await
    };
    let types = type_catalog(&state, &project)?;
    let asked = Request {
        action: request.action,
        actor: request.actor,
        session,
        project,
        number: request.number,
        payload,
        missing_commits: missing,
        cwd,
        visual_files: visual,
        check_results,
        types,
        approval_off,
        merge: merge.clone(),
        now: chrono::Utc::now().timestamp_millis(),
    };
    let outcome = state
        .database()
        .write_tasks(move |store| {
            tasks::apply(store, &asked).map(|outcome| {
                let json = tasks::to_json(store, &outcome.task);
                (json, outcome.summary, outcome.grids, outcome.detail, outcome.task)
            })
        })
        .await
        .map_err(failed)?;
    let (task, summary, _, detail, row) = refused_or(outcome)?;
    let widget = tasks::widget(&action, &task, &detail).map_err(failed)?;
    if let Some(chat) = printed_for.as_deref() {
        crate::workbench::wire::printed_card(chat, &widget);
    }
    // The user's approve, reopen and plan-change answers are told to the
    // chat the task is assigned to, like a proposal's answer.
    if let Some(session) = tasks::told_chat(&actor, &action, &row).map(str::to_string) {
        let said = if by_workflow && action == "approve" {
            Some(tasks::workflow_approval(&row))
        } else {
            tasks::owner_prompt(&action, &row, &note)
        };
        // Require merge: an approval that waits on the merge tells the chat
        // how to merge, and to run done again.
        let said = said.map(|said| match merge.as_ref().filter(|merge| row.status != "done" && merge.waits()) {
            Some(merge) => match &merge.error {
                Some(error) => format!("{said} Require merge is on, but {error}. Tell the user."),
                None => format!("{said}\n\n{}\n\nWhen the merge is done, run `atelier task done {}`{}.", merge.steps(action == "approve_merge"), row.number,
                    if row.status == "todo" { format!(" (start it first with `atelier task start {}`)", row.number) } else { String::new() }),
            },
            None => said,
        });
        if let Some(said) = said {
            // Queued behind a turn still running, as a proposal's answer is.
            let telling = state.clone();
            let number = row.number;
            let label = match action.as_str() {
                "approve" if by_workflow => format!("Workflow approved #{number}"),
                "approve" => format!("You approved #{number}"),
                "approve_merge" => format!("You allowed the merge for #{number}"),
                "reopen" => format!("You reopened #{number}"),
                _ => format!("You undid the plan change for #{number}"),
            };
            let from = super::tell::from("task", label);
            tokio::spawn(async move { tell_chat(&telling, &session, said, from, When::AfterToolCall).await });
        }
    }
    // A check that leaves its item unmet is recorded, and the CLI exits non-zero.
    let failed = action == "check" && detail["met"] == false;
    Ok(Json(json!({"task": task, "widget": widget, "summary": summary, "failed": failed})))
}

/// The user's Create task on the Grids screen: a todo task for the picked
/// cells that need work, claimed at once, assigned to an existing chat or one
/// started for it, which is told to start it.
async fn owner_create(
    state: &WorkbenchState,
    project: String,
    grid: Option<Value>,
    chat: Option<String>,
    provider: Option<String>,
) -> Result<Json<Value>, ApiError> {
    let pick = grid
        .as_ref()
        .ok_or_else(|| "grid is required: {slug, rows, cols, onlyGaps}".to_string())
        .and_then(grids::Pick::parse)?;
    let chat = chat
        .map(|chat| chat.trim().to_string())
        .filter(|chat| !chat.is_empty())
        .ok_or_else(|| "chat is required: a chat's id, or \"new\" for a new chat".to_string())?;
    let prints = prints_for(state, &project, vec![pick.slug.clone()]).await;
    // Check before a chat is started for it: nothing is left behind by a
    // pick with nothing to do.
    let (asked, checked, checked_prints) = (project.clone(), pick.clone(), prints.clone());
    let (picked, latest) = state
        .database()
        .read_tasks(move |store| {
            let latest = store.list_sessions(Some(&asked))?.into_iter().next();
            Ok((grids::picked_task(store.connection(), &asked, &checked, &checked_prints).map(|(payload, _)| payload), latest))
        })
        .await
        .map_err(failed)?;
    let picked = refused_or(picked)?;
    let title = picked["title"].as_str().unwrap_or_default().to_string();
    // A chat started here is ours to undo: whatever fails from here on
    // removes it, so a failed create leaves nothing behind.
    let made = (chat == "new").then(|| uuid::Uuid::new_v4().to_string());
    let session = if let Some(id) = &made {
        if let Err(error) = start_chat(state, &project, id, &title, latest.as_ref(), provider).await {
            discard_chat(state, id).await;
            return Err(error);
        }
        id.clone()
    } else {
        let found = state
            .database()
            .get_session(chat.clone())
            .await
            .map_err(failed)?
            .ok_or_else(|| format!("there is no chat {chat}"))?;
        if found.project_id != project {
            return Err(format!("chat {chat} belongs to another project").into());
        }
        chat
    };
    let (asked, session_id) = (project.clone(), session.clone());
    let folder = session_folder(state, &session).await.or_else(|| project_folder(state, &project));
    let check_results = draft_check_results(state, &project, folder.as_deref(), &picked["type"], &picked["plan"]).await;
    let now = chrono::Utc::now().timestamp_millis();
    let types = type_catalog(state, &project)?;
    let outcome = state
        .database()
        .write_tasks(move |store| {
            tasks::create_from_pick(store, &asked, &session_id, &pick, &prints, check_results.as_ref(), now, &types)
                .map(|(task, grids, prompt)| (tasks::to_json(store, &task), grids, prompt))
        })
        .await
        .map_err(failed)
        .and_then(refused_or);
    let (task, _, prompt) = match outcome {
        Ok(created) => created,
        Err(error) => {
            if let Some(id) = &made {
                discard_chat(state, id).await;
            }
            return Err(error);
        }
    };
    let telling = state.clone();
    let told = session.clone();
    let from = super::tell::from("grid", format!("You created task #{} from the grid", task["number"]));
    tokio::spawn(async move { tell_chat(&telling, &told, prompt, from, When::AfterToolCall).await });
    Ok(Json(json!({"task": task, "sessionId": session})))
}

/// Start chat `id` in the project for a task the user created: on the given
/// provider, else the project's latest chat's, else the user's default, in the
/// project's folder.
async fn start_chat(
    state: &WorkbenchState,
    project: &str,
    id: &str,
    title: &str,
    latest: Option<&crate::workbench::store::Session>,
    provider: Option<String>,
) -> Result<(), ApiError> {
    use crate::workbench::protocol::{Command, CommandKind};
    let path = latest
        .map(|session| session.project_path.clone())
        .or_else(|| project_folder(state, project))
        .ok_or_else(|| format!("the project {project} has no folder to start a chat in"))?;
    let provider = match provider.or_else(|| latest.map(|session| session.provider.clone())) {
        Some(provider) => provider,
        None => state.registry.default_provider().await?.about().id.into(),
    };
    let mut fields = serde_json::Map::from_iter([
        ("sessionId".into(), json!(id)),
        ("projectId".into(), json!(project)),
        ("projectPath".into(), json!(path)),
        ("provider".into(), json!(provider)),
        ("title".into(), json!(title)),
    ]);
    if let Some(profile) = latest.and_then(|session| session.profile.clone()).filter(|_| latest.is_some_and(|s| s.provider == provider)) {
        fields.insert("profileId".into(), json!(profile));
    }
    let reply = state
        .registry
        .execute(&Command { kind: CommandKind::SessionStart, fields })
        .await
        .map_err(|error| format!("a new chat could not be started: {error}"))?;
    state.publish_external_sessions().await;
    if reply["id"].as_str() != Some(id) {
        return Err(failed("the new chat came back without its id".into()));
    }
    // Pin the task's title as the user's own name for the chat, so the name
    // the provider makes from its first message does not replace it.
    let fields = serde_json::Map::from_iter([("sessionId".into(), json!(id)), ("title".into(), json!(title))]);
    state
        .registry
        .execute(&Command { kind: CommandKind::SessionRename, fields })
        .await
        .map_err(|error| failed(format!("the new chat could not be named: {error}")))?;
    Ok(())
}

/// Remove a chat `owner_create` started for a task it then failed to
/// make: close it if it is running, then delete it as the user's own delete
/// does, or, where that is refused, the app's copy of it.
async fn discard_chat(state: &WorkbenchState, id: &str) {
    use crate::workbench::protocol::{Command, CommandKind};
    let named = || serde_json::Map::from_iter([("sessionId".into(), json!(id))]);
    if state.registry.has_driver(id).await {
        let _ = state.registry.execute(&Command { kind: CommandKind::SessionClose, fields: named() }).await;
    }
    let deleted = state.registry.execute(&Command { kind: CommandKind::SessionDelete, fields: named() }).await;
    if deleted.is_err() {
        let _ = state.database().delete_session(id.to_string()).await;
    }
    state.publish_external_sessions().await;
}

fn refused_or<T>(outcome: Result<T, TaskError>) -> Result<T, ApiError> {
    match outcome {
        Ok(done) => Ok(done),
        Err(TaskError::Refused(message)) => Err(message.into()),
        Err(TaskError::Failed(message)) => Err(failed(message)),
    }
}



#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::{
        actor::ChatDb,
        grids::search,
        protocol::Command,
        registry::{LaunchFuture, LaunchedSession, RegistryPaths, SessionFactory, WorkbenchRegistry},
        store::Session,
    };
    use std::sync::Arc;

    /// A provider that writes the chat's row, as a real start does before its
    /// process answers, and then either fails (`fail`) or starts with no
    /// driver; `race` has another task take every cell meanwhile.
    struct RowFirst {
        fail: bool,
        race: bool,
    }

    impl SessionFactory for RowFirst {
        fn launch<'a>(&'a self, database: ChatDb, command: &'a Command) -> LaunchFuture<'a> {
            Box::pin(async move {
                let text = |key: &str| command.fields.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
                let session = Session {
                    id: text("sessionId"),
                    provider: text("provider"),
                    external_id: None,
                    project_id: text("projectId"),
                    project_path: text("projectPath"),
                    cwd: text("projectPath"),
                    model: None,
                    permission_mode: "default".into(),
                    effort: None,
                    collaboration_mode: None,
                    profile: None,
                    title: Some(text("title")),
                    state: if self.fail { "errored" } else { "idle" }.into(),
                    origin: "app".into(),
                    created_at: "2026-11-12T00:00:00.000Z".into(),
                    last_active_at: "2026-11-12T00:00:00.000Z".into(),
                    last_spoke_at: None,
                    begun_by: Some("person".into()),
                    named_by_owner: false,
                    auto_approve: false,
                    parent_session_id: None,
                    workers: None,
                };
                database.create_session(session.clone()).await?;
                if self.race {
                    database
                        .write_tasks(|store| store.connection().execute("UPDATE grid_cell SET state = 'proved'", []).map(|_| ()))
                        .await?
                        .map_err(|error| error.to_string())?;
                }
                if self.fail {
                    return Err("the provider would not start".into());
                }
                Ok(LaunchedSession {
                    session_id: session.id.clone(),
                    reply: serde_json::to_value(&session).unwrap(),
                    driver: None,
                })
            })
        }
    }

    /// A project with an approved grid `camera` of two rows and two columns.
    async fn fixture(factory: RowFirst) -> (tempfile::TempDir, WorkbenchState, String) {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
        let paths = RegistryPaths {
            home: directory.path().to_path_buf(),
            system: std::collections::BTreeMap::from([("claude", directory.path().join("claude")), ("codex", directory.path().join("codex"))]),
            profiles: directory.path().join("profiles"),
            media: directory.path().join("media"),
        };
        let registry = WorkbenchRegistry::new(database, paths, Arc::new(factory));
        let projects = Arc::new(crate::db::Database::new_in_memory().unwrap());
        let project = projects
            .create_project(crate::db::CreateProjectInput {
                name: "camera-app".into(),
                path: directory.path().display().to_string(),
                local_path: None,
                is_test: false,
            })
            .unwrap()
            .id;
        let state = WorkbenchState::new(registry).with_projects(projects);
        let request = |action: &str, actor: &str| grids::Request {
            action: action.into(),
            actor: actor.into(),
            session: (actor == "agent").then(|| "drafter".to_string()),
            project: project.clone(),
            now: 1,
            ..Default::default()
        };
        let mut draft = request("draft", "agent");
        draft.payload = json!({
            "slug": "camera", "title": "Camera", "area": "An area.",
            "row_search": {"command": "scripts/rows.sh", "watch": ["camera/"]},
            "columns": [
                {"id": "gpu", "name": "Runs on the GPU", "proof_rule": "a GPU test", "checks": [{"name": "gpu", "command": "cargo test {row}_on_gpu", "kind": "test",
                    "given": "the {row} pass", "when": "it renders", "then": "it ran on the GPU"}]},
                {"id": "perf", "name": "Within budget", "proof_rule": "a benchmark check", "checks": [{"name": "perf", "command": "cargo test {row}_in_budget", "kind": "test",
                    "given": "the {row} pass", "when": "it renders", "then": "it is within budget"}]},
            ],
        });
        let found = |id: &str| search::Found {
            id: id.into(),
            name: id.to_uppercase(),
            paths: vec![format!("camera/{id}.rs")],
            kind: "feature".into(),
            of: Vec::new(),
        };
        draft.search = Some(Ok(search::Run { rows: vec![found("glare"), found("sunstar")], head: Some("h1".into()) }));
        let project_id = project.clone();
        state
            .database()
            .write_tasks(move |store| {
                grids::apply(store.connection(), &draft).unwrap();
                grids::approve_all_cases(store.connection(), &project_id, "camera");
            })
            .await
            .unwrap();
        (directory, state, project)
    }

    async fn create_in_a_new_chat(state: &WorkbenchState, project: &str) -> Result<Json<Value>, ApiError> {
        let grid = json!({"slug": "camera", "rows": ["glare"], "cols": "*", "onlyGaps": false});
        owner_create(state, project.to_string(), Some(grid), Some("new".into()), Some("claude".into())).await
    }

    async fn chats(state: &WorkbenchState, project: &str) -> Vec<Session> {
        state.database().list_sessions(Some(project.to_string())).await.unwrap()
    }

    #[tokio::test]
    async fn a_new_chat_that_fails_to_start_is_taken_back() {
        let (_directory, state, project) = fixture(RowFirst { fail: true, race: false }).await;
        assert!(create_in_a_new_chat(&state, &project).await.is_err());
        assert!(chats(&state, &project).await.is_empty());
        let open = state.database().read_tasks(|store| Ok(tasks::list(store.connection(), None, None)?.len())).await.unwrap();
        assert_eq!(open, 0);
    }

    #[tokio::test]
    async fn a_new_chat_whose_task_is_then_refused_is_taken_back() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: true }).await;
        assert!(create_in_a_new_chat(&state, &project).await.is_err());
        assert!(chats(&state, &project).await.is_empty());
    }

    #[tokio::test]
    async fn a_new_chat_holds_the_task_it_was_started_for() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let Json(created) = create_in_a_new_chat(&state, &project).await.map_err(|_| "refused").unwrap();
        let started = chats(&state, &project).await;
        assert_eq!(started.len(), 1);
        assert_eq!(created["sessionId"], json!(started[0].id));
        assert_eq!(created["task"]["title"], "camera: GLARE row");
        assert_eq!(started[0].title.as_deref(), Some("camera: GLARE row"));
        // Pinned as the user's name, so the provider's own title cannot replace it.
        assert!(started[0].named_by_owner);
    }

    fn git(dir: &std::path::Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// A chat `worker` in a repository, assigned an in-progress task under the
    /// check rules, whose one check leaves `ran` behind each time it runs.
    /// Returns the repository, the task's number and the HEAD commit.
    async fn started_with_a_check(state: &WorkbenchState, project: &str, chat: &str) -> (tempfile::TempDir, i64, String) {
        let repo = tempfile::tempdir().unwrap();
        let dir = repo.path().to_path_buf();
        git(&dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("value.txt"), "1\n").unwrap();
        std::fs::write(
            dir.join("check.sh"),
            "touch ran\nif grep -qx 2 value.txt; then echo 'test result: ok. 1 passed; 0 failed'; \
             else echo 'value FAILED'; echo 'test result: FAILED. 0 passed; 1 failed'; exit 1; fi\n",
        )
        .unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "start"]);
        let session = Session {
            id: chat.into(),
            provider: "claude".into(),
            external_id: None,
            project_id: project.to_string(),
            project_path: dir.display().to_string(),
            cwd: dir.display().to_string(),
            model: None,
            permission_mode: "default".into(),
            effort: None,
            collaboration_mode: None,
            profile: None,
            title: None,
            state: "idle".into(),
            origin: "app".into(),
            created_at: "2026-11-14T00:00:00.000Z".into(),
            last_active_at: "2026-11-14T00:00:00.000Z".into(),
            last_spoke_at: None,
            begun_by: Some("person".into()),
            named_by_owner: false,
            auto_approve: false,
            parent_session_id: None,
            workers: None,
        };
        state.database().create_session(session).await.unwrap();
        let plan = json!({"outcome": "o", "criteria": [{"id": "value", "text": "the value is 2", "checks": [{
            "name": "value", "command": "sh check.sh", "kind": "test", "given": "g", "when": "w", "then": "t",
            "red": "value FAILED", "files": ["check.sh"]}]}]});
        let decisions: serde_json::Map<String, Value> =
            tasks::types::TYPES.iter().map(|kind| (kind.name.to_string(), json!(format!("{} or not", kind.name)))).collect();
        let check_results = checks::draft_check_results(&dir, "feature", &plan, &[]);
        let asked = project.to_string();
        let asked_chat = chat.to_string();
        let number = state
            .database()
            .write_tasks(move |store| {
                let chat = asked_chat.as_str();
                store.open_message(chat, "m0", "user", "2026-11-14T00:00:00Z").unwrap();
                store.grow_message(chat, "m0", "@task do it").unwrap();
                let request = tasks::Request {
                    action: "create".into(),
                    actor: "agent".into(),
                    session: Some(chat.into()),
                    project: asked,
                    payload: json!({"type": "feature", "title": "T", "why": "W", "plan": plan, "decisions": decisions}),
                    check_results: Some(check_results),
                    now: 1,
                    ..Default::default()
                };
                tasks::apply(store, &request).map_err(|error| format!("{error:?}")).unwrap().task.number
            })
            .await
            .unwrap();
        let start = measure_task_checks(state, project, Some(number), "start", "agent", Some(&dir.display().to_string()), &json!({})).await;
        let asked = project.to_string();
        let asked_chat = chat.to_string();
        state
            .database()
            .write_tasks(move |store| {
                let request = tasks::Request {
                    action: "start".into(),
                    actor: "agent".into(),
                    session: Some(asked_chat),
                    project: asked,
                    number: Some(number),
                    check_results: start,
                    now: 2,
                    ..Default::default()
                };
                tasks::apply(store, &request).map_err(|error| format!("{error:?}")).unwrap();
            })
            .await
            .unwrap();
        let head = git(&dir, &["rev-parse", "HEAD"]);
        (repo, number, head)
    }

    async fn done(state: &WorkbenchState, number: i64, payload: Value) -> Result<Json<Value>, ApiError> {
        agent_act(state, "worker", "done", number, payload).await
    }

    async fn agent_act(state: &WorkbenchState, chat: &str, action: &str, number: i64, payload: Value) -> Result<Json<Value>, ApiError> {
        let request = ActionRequest {
            action: action.into(),
            actor: "agent".into(),
            session: Some(chat.into()),
            project: None,
            number: Some(number),
            payload,
            files: Default::default(),
            ephemeral: false,
            grid: None,
            chat: None,
            provider: None,
            by_workflow: false,
        };
        act(State(state.clone()), Json(request)).await
    }

    /// A malformed done is refused before the checks and the project's test
    /// command run, which can take many minutes: a typo costs seconds.
    #[tokio::test]
    async fn a_done_with_a_malformed_followup_is_refused_before_any_check_runs() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let (repo, number, head) = started_with_a_check(&state, &project, "worker").await;
        let ran = repo.path().join("ran");
        std::fs::remove_file(&ran).unwrap();
        let payload = json!({"summary": "s", "commits": [head], "followups": ["look at the export later"], "result": {}});
        let refused = match done(&state, number, payload).await {
            Ok(_) => panic!("a followup written as text is refused"),
            Err(error) => error.message,
        };
        assert!(refused.contains("followups[0]"), "the refusal names the bad field: {refused}");
        assert!(!ran.exists(), "the check ran before the payload was looked at (refused with: {refused})");
    }

    /// The same for a result entry for an item its checks tick.
    #[tokio::test]
    async fn a_done_with_a_result_entry_for_a_checked_item_is_refused_before_any_check_runs() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let (repo, number, head) = started_with_a_check(&state, &project, "worker").await;
        let ran = repo.path().join("ran");
        std::fs::remove_file(&ran).unwrap();
        let payload = json!({"summary": "s", "commits": [head], "result": {"criteria": [{"id": "value", "met": true, "evidence": "it is 2"}]}});
        let refused = match done(&state, number, payload).await {
            Ok(_) => panic!("an entry for a checked item is refused"),
            Err(error) => error.message,
        };
        assert!(refused.contains("is not given for a task with checks"), "the refusal says why: {refused}");
        assert!(!ran.exists(), "the check ran before the payload was looked at (refused with: {refused})");
    }

    /// A good done still runs the checks and finishes the task.
    #[tokio::test]
    async fn a_well_formed_done_still_runs_the_checks() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let (repo, number, _) = started_with_a_check(&state, &project, "worker").await;
        std::fs::write(repo.path().join("value.txt"), "2\n").unwrap();
        git(repo.path(), &["commit", "-qam", "fix"]);
        let head = git(repo.path(), &["rev-parse", "HEAD"]);
        let ran = repo.path().join("ran");
        std::fs::remove_file(&ran).unwrap();
        let payload = json!({"summary": "s", "commits": [head], "followups": [{"type": "tests", "title": "t", "why": "w"}], "result": {}});
        let Json(finished) = done(&state, number, payload).await.map_err(|error| error.message).unwrap();
        assert!(ran.exists(), "done ran the check");
        assert_eq!(finished["task"]["status"], "done", "{finished}");
    }

    /// The chat draws a task's card from the command's output. An agent that
    /// pipes the output away (`| grep`, `> /dev/null`) still gets its card at
    /// the call, and a call whose output kept the card does not draw it twice.
    #[tokio::test]
    async fn a_card_whose_output_was_piped_away_is_still_drawn_at_the_call() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let (_repo, number, _) = started_with_a_check(&state, &project, "piped").await;
        let completed = |output: &str| -> crate::workbench::protocol::Event {
            serde_json::from_value(json!({"type": "tool.completed", "sessionId": "piped", "seq": 0, "at": "now",
                "toolCallId": "t", "ok": true, "output": output}))
            .unwrap()
        };

        let _ = agent_act(&state, "piped", "block", number, json!({"cause": "c", "needed_to_resume": "n"}))
            .await
            .map_err(|error| error.message)
            .unwrap();
        let mut piped = completed("Blocked\n");
        crate::workbench::wire::bound_event(&mut piped);
        let presented = piped.fields.get("presented").cloned().unwrap_or(Value::Null);
        assert_eq!(presented[0]["event"], "block", "no card was drawn for the piped command: {presented}");

        let Json(answer) = agent_act(&state, "piped", "unblock", number, json!({}))
            .await
            .map_err(|error| error.message)
            .unwrap();
        let mut kept = completed(answer["widget"].as_str().unwrap());
        crate::workbench::wire::bound_event(&mut kept);
        let presented = kept.fields.get("presented").cloned().unwrap_or(Value::Null);
        assert_eq!(presented.as_array().map(Vec::len), Some(1), "the card was drawn twice: {presented}");
        assert_eq!(presented[0]["event"], "unblock", "{presented}");

        let mut next = completed("ok\n");
        crate::workbench::wire::bound_event(&mut next);
        assert!(!next.fields.contains_key("presented"), "a later call drew an earlier card again: {:?}", next.fields.get("presented"));
    }

    /// A chat `chat` in a fresh repository with one check script, as an
    /// agent's create or propose needs. Returns the repository.
    async fn a_chat_in_a_repo(state: &WorkbenchState, project: &str, chat: &str) -> tempfile::TempDir {
        let repo = tempfile::tempdir().unwrap();
        // These tests change app-wide tasks settings: a data folder of their own.
        crate::identity::use_test_data_dir(&repo.path().join("data"));
        let dir = repo.path().to_path_buf();
        git(&dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("check.sh"), "echo 'value FAILED'; exit 1\n").unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "start"]);
        let session = Session {
            id: chat.into(),
            provider: "claude".into(),
            external_id: None,
            project_id: project.to_string(),
            project_path: dir.display().to_string(),
            cwd: dir.display().to_string(),
            model: None,
            permission_mode: "default".into(),
            effort: None,
            collaboration_mode: None,
            profile: None,
            title: None,
            state: "idle".into(),
            origin: "app".into(),
            created_at: "2026-11-23T00:00:00.000Z".into(),
            last_active_at: "2026-11-23T00:00:00.000Z".into(),
            last_spoke_at: None,
            begun_by: Some("person".into()),
            named_by_owner: false,
            auto_approve: false,
            parent_session_id: None,
            workers: None,
        };
        state.database().create_session(session).await.unwrap();
        let asked = chat.to_string();
        state
            .database()
            .write_tasks(move |store| {
                store.open_message(&asked, "m0", "user", "2026-11-23T00:00:00Z").unwrap();
                store.grow_message(&asked, "m0", "fix the export").unwrap();
            })
            .await
            .unwrap();
        repo
    }

    /// A feature draft whose one check runs `check.sh`.
    fn a_draft() -> Value {
        let decisions: serde_json::Map<String, Value> =
            tasks::types::TYPES.iter().map(|kind| (kind.name.to_string(), json!(format!("{} or not", kind.name)))).collect();
        json!({"type": "feature", "title": "Export", "why": "W", "decisions": decisions, "plan": {"outcome": "o",
            "criteria": [{"id": "value", "text": "the value is 2", "checks": [{"name": "value", "command": "sh check.sh",
                "kind": "test", "given": "g", "when": "w", "then": "t", "red": "value FAILED", "files": ["check.sh"]}]}],
            "requirements": [
                {"id": "edge-cases", "text": "t", "declined": "not needed here"},
                {"id": "docs-updated", "text": "t", "declined": "not needed here"}]}})
    }

    async fn agent_draft(state: &WorkbenchState, chat: &str, action: &str) -> Result<Json<Value>, ApiError> {
        let request = ActionRequest {
            action: action.into(),
            actor: "agent".into(),
            session: Some(chat.into()),
            project: None,
            number: None,
            payload: a_draft(),
            files: Default::default(),
            ephemeral: false,
            grid: None,
            chat: None,
            provider: None,
            by_workflow: false,
        };
        act(State(state.clone()), Json(request)).await
    }

    /// The user changes a setting of the tasks switch, as Settings → Tasks does.
    async fn set_switch(state: &WorkbenchState, project: Option<&str>, change: Value) -> Value {
        let query = SwitchQuery { project: project.map(str::to_string) };
        let change: SwitchChange = serde_json::from_value(change).unwrap();
        let Json(answer) = set_tasks_switch(State(state.clone()), Query(query), Json(change))
            .await
            .map_err(|error| error.message)
            .unwrap();
        answer
    }

    /// With approval on (the default), an agent's create without `@task` is
    /// still refused: turning approval off for one project leaves others asking.
    #[tokio::test]
    async fn without_at_task_a_create_is_refused_while_approval_is_on() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let _repo = a_chat_in_a_repo(&state, &project, "asker").await;
        let refused = match agent_draft(&state, "asker", "create").await {
            Ok(Json(answer)) => panic!("a create without @task went through: {answer}"),
            Err(error) => error.message,
        };
        assert!(refused.contains("no @task"), "{refused}");
    }

    /// The user turns Require approval off for the project: an agent creates
    /// a task on its own, with no `@task` and no proposal.
    #[tokio::test]
    async fn an_agent_creates_a_task_itself_when_approval_is_off() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let _repo = a_chat_in_a_repo(&state, &project, "doer").await;
        set_switch(&state, Some(&project), json!({"scope": "project", "setting": "approval", "enabled": false})).await;
        let Json(answer) = agent_draft(&state, "doer", "create").await.map_err(|error| error.message).unwrap();
        assert_eq!(answer["task"]["status"], "todo", "{answer}");
        assert_eq!(answer["task"]["title"], "Export", "{answer}");
    }

    /// A proposal made while approval is off (a chat whose guidance predates
    /// the change) becomes a task at once instead of waiting on the user.
    #[tokio::test]
    async fn a_proposal_becomes_a_task_when_approval_is_off() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let _repo = a_chat_in_a_repo(&state, &project, "proposer").await;
        set_switch(&state, None, json!({"scope": "install", "setting": "approval", "enabled": false})).await;
        let Json(answer) = agent_draft(&state, "proposer", "propose").await.map_err(|error| error.message).unwrap();
        assert_eq!(answer["task"]["status"], "todo", "no task was created: {answer}");
        let asked = project.clone();
        let waiting = state
            .database()
            .read_tasks(move |store| store.connection().query_row(
                "SELECT COUNT(*) FROM task_proposal WHERE project_id = ?1 AND status = 'pending'", [asked], |row| row.get::<_, i64>(0)))
            .await
            .unwrap();
        assert_eq!(waiting, 0, "a proposal still waits on the user");
    }

    /// Require approval has an app choice and a project choice like Use
    /// tasks: on until disabled, a project's own choice wins, and `null`
    /// sends the project back to the app's. Use tasks is left alone.
    #[tokio::test]
    async fn the_tasks_switch_keeps_require_approval_per_scope() {
        let (directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        crate::identity::use_test_data_dir(&directory.path().join("data"));
        let Json(read) = tasks_switch(State(state.clone()), Query(SwitchQuery { project: Some(project.clone()) }))
            .await
            .map_err(|error| error.message)
            .unwrap();
        assert_eq!(read["approval"], json!({"install": true, "project": null, "enabled": true}), "{read}");

        let answer = set_switch(&state, Some(&project), json!({"scope": "install", "setting": "approval", "enabled": false})).await;
        assert_eq!(answer["approval"], json!({"install": false, "project": null, "enabled": false}), "{answer}");
        let answer = set_switch(&state, Some(&project), json!({"scope": "project", "setting": "approval", "enabled": true})).await;
        assert_eq!(answer["approval"], json!({"install": false, "project": true, "enabled": true}), "{answer}");
        assert_eq!(answer["enabled"], true, "turning approval on changed Use tasks: {answer}");
        let answer = set_switch(&state, Some(&project), json!({"scope": "project", "enabled": false})).await;
        assert_eq!(answer["approval"]["project"], true, "turning tasks off forgot the approval choice: {answer}");
        let answer = set_switch(&state, Some(&project), json!({"scope": "project", "setting": "approval", "enabled": null})).await;
        assert_eq!(answer["approval"], json!({"install": false, "project": null, "enabled": false}), "{answer}");
        assert_eq!(answer["project"], false, "forgetting approval forgot Use tasks: {answer}");
    }


    // ── Create task in a worktree (work_in) ─────────────────────────────

    /// The user's Create task on proposal `id`, with where the work happens.
    async fn create_in(state: &WorkbenchState, project: &str, id: i64, work_in: Option<Value>) -> Result<Json<Value>, ApiError> {
        let mut payload = json!({"choice": "create"});
        if let Some(work_in) = work_in {
            payload["workIn"] = work_in;
        }
        let request = ActionRequest {
            action: "answer_proposal".into(),
            actor: "owner".into(),
            session: None,
            project: Some(project.to_string()),
            number: Some(id),
            payload,
            files: Default::default(),
            ephemeral: false,
            grid: None,
            chat: None,
            provider: None,
            by_workflow: false,
        };
        act(State(state.clone()), Json(request)).await
    }

    async fn folder_of(state: &WorkbenchState, chat: &str) -> std::path::PathBuf {
        let cwd = state.database().get_session(chat.to_string()).await.unwrap().unwrap().cwd;
        std::fs::canonicalize(&cwd).unwrap_or_else(|_| cwd.into())
    }

    /// Chat `chat`'s folder once it has left `from`, waiting up to `within`
    /// for the move that follows Create task's answer; `from` if it never left.
    async fn folder_after_move(state: &WorkbenchState, chat: &str, from: &std::path::Path, within: std::time::Duration) -> std::path::PathBuf {
        let until = std::time::Instant::now() + within;
        loop {
            let folder = folder_of(state, chat).await;
            if folder != from || std::time::Instant::now() >= until {
                return folder;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    /// Makes every checkout in `dir`'s repository, a new worktree's included,
    /// take `seconds` longer, the way a large repository does.
    fn slow_checkouts(dir: &std::path::Path, seconds: u32) {
        use std::os::unix::fs::PermissionsExt;
        let hook = dir.join(".git/hooks/post-checkout");
        std::fs::write(&hook, format!("#!/bin/sh\necho checking out >&2\nsleep {seconds}\necho checked out >&2\n")).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A proposal from chat `chat` whose check file was changed and not committed.
    async fn proposed_with_a_changed_check(state: &WorkbenchState, project: &str, chat: &str) -> (tempfile::TempDir, std::path::PathBuf, i64) {
        let repo = a_chat_in_a_repo(state, project, chat).await;
        let dir = repo.path().canonicalize().unwrap();
        std::fs::write(dir.join("check.sh"), "echo 'value FAILED' # proposed\nexit 1\n").unwrap();
        let Json(proposed) = agent_draft(state, chat, "propose").await.map_err(|error| error.message).unwrap();
        let id = proposed["proposal"]["id"].as_i64().unwrap_or_else(|| panic!("no proposal: {proposed}"));
        (repo, dir, id)
    }

    /// Create task in a new worktree: the worktree is made on `task/N-title`,
    /// the chat moves into it, and the uncommitted check files go with it.
    #[tokio::test]
    async fn create_task_in_a_new_worktree_moves_the_chat_and_its_check_files() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let (_repo, dir, id) = proposed_with_a_changed_check(&state, &project, "asker").await;
        let Json(answer) = create_in(&state, &project, id, Some(json!({"new": true}))).await.map_err(|error| error.message).unwrap();
        let number = answer["task"]["number"].as_i64().unwrap_or_else(|| panic!("no task: {answer}"));
        let moved = folder_after_move(&state, "asker", &dir, std::time::Duration::from_secs(20)).await;
        assert_ne!(moved, dir, "WORK_IN_NEW the chat stayed in the project folder");
        assert!(moved.ends_with(format!("task-{number}-export")), "WORK_IN_NEW the chat is in {}", moved.display());
        assert_eq!(git(&moved, &["rev-parse", "--abbrev-ref", "HEAD"]), format!("task/{number}-export"));
        assert_eq!(std::fs::read_to_string(moved.join("check.sh")).unwrap(), "echo 'value FAILED' # proposed\nexit 1\n",
            "WORK_IN_NEW the check file did not go with the chat");
    }

    /// Create task in an existing worktree: the chat moves there, with its check files.
    #[tokio::test]
    async fn create_task_in_an_existing_worktree_moves_the_chat_there() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let (_repo, dir, id) = proposed_with_a_changed_check(&state, &project, "asker").await;
        git(&dir, &["worktree", "add", "-q", "-b", "side", "worktrees/side"]);
        let side = dir.join("worktrees/side");
        let Json(answer) = create_in(&state, &project, id, Some(json!({"path": side.display().to_string()})))
            .await.map_err(|error| error.message).unwrap();
        assert!(answer["task"]["number"].is_i64(), "{answer}");
        assert_eq!(folder_after_move(&state, "asker", &dir, std::time::Duration::from_secs(20)).await, side,
            "WORK_IN_EXISTING the chat did not move to the worktree");
        assert_eq!(std::fs::read_to_string(side.join("check.sh")).unwrap(), "echo 'value FAILED' # proposed\nexit 1\n",
            "WORK_IN_EXISTING the check file did not go with the chat");
    }

    /// A worktree with its own uncommitted change to a check file is not
    /// written over: the answer is refused and nothing changes.
    #[tokio::test]
    async fn create_task_into_a_worktree_that_changed_a_check_file_is_refused() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let (_repo, dir, id) = proposed_with_a_changed_check(&state, &project, "asker").await;
        git(&dir, &["worktree", "add", "-q", "-b", "side", "worktrees/side"]);
        let side = dir.join("worktrees/side");
        std::fs::write(side.join("check.sh"), "mine\n").unwrap();
        let refused = match create_in(&state, &project, id, Some(json!({"path": side.display().to_string()}))).await {
            Ok(Json(answer)) => panic!("WORK_IN_CONFLICT the answer went through: {answer}"),
            Err(error) => error.message,
        };
        assert!(refused.contains("check.sh"), "WORK_IN_CONFLICT {refused}");
        assert_eq!(std::fs::read_to_string(side.join("check.sh")).unwrap(), "mine\n");
        assert_eq!(folder_of(&state, "asker").await, dir);
        let asked = project.clone();
        let status = state.database()
            .read_tasks(move |store| store.connection().query_row(
                "SELECT status FROM task_proposal WHERE project_id = ?1 AND id = ?2", rusqlite::params![asked, id], |row| row.get::<_, String>(0)))
            .await.unwrap();
        assert_eq!(status, "pending");
    }

    /// Create task in a new worktree answers as soon as the task is saved,
    /// not after the checkout: in a large repository a checkout takes longer
    /// than the screen waits for an answer.
    #[tokio::test]
    async fn create_task_in_a_new_worktree_answers_before_a_slow_checkout_ends() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let (_repo, dir, id) = proposed_with_a_changed_check(&state, &project, "asker").await;
        slow_checkouts(&dir, 4);
        let answered = tokio::time::timeout(std::time::Duration::from_secs(2), create_in(&state, &project, id, Some(json!({"new": true})))).await;
        let Ok(Ok(Json(answer))) = answered else {
            panic!("SLOW_CHECKOUT_ANSWER the answer did not come back within 2 s of a 4 s checkout");
        };
        assert!(answer["task"]["number"].is_i64(), "SLOW_CHECKOUT_ANSWER no task: {answer}");
    }

    /// A Create task the screen stopped waiting for still makes the worktree
    /// and moves the chat into it: the request being dropped mid-checkout no
    /// longer leaves a saved task, a branch with no worktree and a chat that
    /// was never moved.
    #[tokio::test]
    async fn a_create_task_the_screen_stopped_waiting_for_still_moves_the_chat() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let (_repo, dir, id) = proposed_with_a_changed_check(&state, &project, "asker").await;
        slow_checkouts(&dir, 2);
        // The screen gives up and the request is dropped, as a closed
        // connection drops it, while the checkout is still running.
        let _ = tokio::time::timeout(std::time::Duration::from_millis(500), create_in(&state, &project, id, Some(json!({"new": true})))).await;
        let moved = folder_after_move(&state, "asker", &dir, std::time::Duration::from_secs(20)).await;
        assert_ne!(moved, dir, "DROPPED_ANSWER the chat never moved into the new worktree");
        assert!(moved.join("check.sh").is_file(), "DROPPED_ANSWER the worktree at {} has no checkout", moved.display());
    }

    /// Create task with no place named keeps the chat where it is.
    #[tokio::test]
    async fn create_task_without_work_in_keeps_the_chat_in_its_folder() {
        let (_directory, state, project) = fixture(RowFirst { fail: false, race: false }).await;
        let (_repo, dir, id) = proposed_with_a_changed_check(&state, &project, "asker").await;
        let Json(answer) = create_in(&state, &project, id, None).await.map_err(|error| error.message).unwrap();
        assert!(answer["task"]["number"].is_i64(), "{answer}");
        assert_eq!(folder_of(&state, "asker").await, dir);
    }
}

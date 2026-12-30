//! Workspace commands use the same handlers and registries as the UI.
use super::*;
use crate::{
    routes::{
        commit_message, fs,
        git::{self, GitJson, GitQuery},
        projects,
    },
    workbench::{chat_name, media, worktrees},
};
use axum::{
    extract::{Path as UrlPath, Query},
    response::IntoResponse,
    Extension,
};
use base64::Engine;
use std::path::{Component, Path, PathBuf};

async fn response(answer: impl IntoResponse) -> Answer {
    let response = answer.into_response();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024)
        .await
        .map_err(failure)?;
    if bytes.is_empty() && status.is_success() {
        return Ok(json!({"ok":true}));
    }
    let body: Value =
        serde_json::from_slice(&bytes).unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes)));
    if status.is_success() {
        Ok(body)
    } else {
        let code = match status.as_u16() {
            404 => "not_found",
            409 => "conflict",
            403 => "permission_denied",
            400 | 422 => "invalid_arguments",
            _ => "operation_failed",
        };
        Err(err(
            code,
            body["error"]
                .as_str()
                .or_else(|| body["message"].as_str())
                .or_else(|| body.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| body.to_string()),
        ))
    }
}
fn db(state: &WorkbenchState) -> Result<projects::AppState, Value> {
    state
        .projects()
        .cloned()
        .ok_or_else(|| failure("Project database unavailable"))
}
fn decode<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, Value> {
    serde_json::from_value(v).map_err(|e| err("invalid_arguments", e))
}
fn flag<'a>(r: &'a Request, name: &str) -> Result<&'a str, Value> {
    r.flag(name)
        .ok_or_else(|| err("invalid_arguments", format!("{name} is required")))
}
fn text(r: &Request) -> Result<&str, Value> {
    r.flag("--text")
        .or_else(|| r.input["text"].as_str())
        .ok_or_else(|| err("invalid_arguments", "Text is required"))
}
fn project_root(state: &WorkbenchState, caller: &Session) -> Result<PathBuf, Value> {
    let project = db(state)?
        .get_project(&caller.project_id)
        .map_err(failure)?;
    let root = Path::new(project.local_path.as_deref().unwrap_or(&project.path))
        .canonicalize()
        .map_err(failure)?;
    if Path::new(&caller.project_path)
        .canonicalize()
        .map_err(failure)?
        != root
    {
        return Err(err(
            "outside_project",
            "Chat path does not match the registered project",
        ));
    }
    Ok(root)
}

async fn folder(root: &Path, caller: &Session) -> Result<PathBuf, Value> {
    let cwd = Path::new(&caller.cwd).canonicalize().map_err(failure)?;
    if cwd.starts_with(root)
        || worktrees::containing(root, &cwd)
            .await
            .map_err(failure)?
            .is_some()
    {
        Ok(cwd)
    } else {
        Err(err(
            "outside_project",
            "Chat folder must belong to the project",
        ))
    }
}
/// Reject symlinks outside the checkout even when the destination is a new file.
/// Check existing parent directories and reject dangling links at the final path.
fn scoped(root: &Path, name: &str) -> Result<PathBuf, Value> {
    let path = root.join(name);
    let outside = || err("outside_project", "Path must be inside the project");
    if !path.starts_with(root) || path.components().any(|p| matches!(p, Component::ParentDir)) {
        return Err(outside());
    }
    let mut cursor = path.as_path();
    loop {
        match cursor.symlink_metadata() {
            Ok(_) => {
                if !cursor.canonicalize().is_ok_and(|p| p.starts_with(root)) {
                    return Err(outside());
                }
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                cursor = cursor.parent().ok_or_else(outside)?
            }
            Err(e) => return Err(failure(e)),
        }
    }
    Ok(path)
}
fn string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
fn movable(root: &Path, path: &Path) -> Result<(), Value> {
    if path == root || path.strip_prefix(root).is_ok_and(|p| p.starts_with(".git")) {
        Err(err(
            "outside_project",
            "Select a file or directory inside the project",
        ))
    } else {
        Ok(())
    }
}
async fn create_file(path: &Path, data: &[u8]) -> Answer {
    use tokio::io::AsyncWriteExt;
    let mut dest = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .await
        .map_err(failure)?;
    dest.write_all(data).await.map_err(failure)?;
    dest.flush().await.map_err(failure)?;
    Ok(json!({"path":path,"size":data.len()}))
}
async fn read_bytes(path: &Path) -> Result<Vec<u8>, Value> {
    let meta = tokio::fs::metadata(path).await.map_err(failure)?;
    if !meta.is_file() || meta.len() > 32 * 1024 * 1024 {
        return Err(err("invalid_file", "Select a file up to 32 MB"));
    }
    tokio::fs::read(path).await.map_err(failure)
}
async fn files(r: &Request, root: &Path) -> Answer {
    let arg = if r.path == "file list" {
        r.arg(0).unwrap_or(".")
    } else {
        r.required(0)?
    };
    let src = scoped(root, arg)?;
    let path = string(&src);
    match r.path.as_str() {
        "file list" => Ok(
            response(fs::tree(Query(fs::FsTreeParams { dir: path })).await).await?["entries"]
                .take(),
        ),
        "file read" | "file preview" => {
            response(fs::read_file(Query(fs::FsExistsParams { path })).await).await
        }
        "file media" => {
            let bytes = read_bytes(&src).await?;
            Ok(
                json!({"path":path,"size":bytes.len(),"encoding":"base64","data":base64::engine::general_purpose::STANDARD.encode(bytes)}),
            )
        }
        "file write" => {
            movable(root, &src)?;
            if !src.exists() && !r.has("--if-sha") {
                crate::routes::validate_path_security(&src).map_err(failure)?;
                return create_file(&src, text(r)?.as_bytes()).await;
            }
            response(
                fs::write_file(Json(fs::FsWriteBody {
                    path,
                    text: text(r)?.into(),
                    if_sha: r.flag("--if-sha").map(str::to_owned),
                }))
                .await,
            )
            .await
        }
        "file delete" => {
            movable(root, &src)?;
            response(
                fs::delete_path(Json(fs::FsPathBody {
                    root: string(root),
                    path,
                }))
                .await,
            )
            .await
        }
        "file rename" | "file move" | "file duplicate" => {
            movable(root, &src)?;
            let name = r.required(1)?;
            if r.path == "file rename" {
                return response(
                    fs::rename_path(Json(fs::FsRenameBody {
                        root: string(root),
                        path,
                        name: name.into(),
                    }))
                    .await,
                )
                .await;
            }
            let dest = scoped(root, name)?;
            movable(root, &dest)?;
            if dest.symlink_metadata().is_ok() {
                return Err(err("conflict", "Destination already exists"));
            }
            if r.path == "file duplicate" {
                let data = read_bytes(&src).await?;
                create_file(&dest, &data).await
            } else {
                tokio::fs::rename(src, &dest).await.map_err(failure)?;
                Ok(json!({"path":dest}))
            }
        }
        _ => Err(err("unknown_command", &r.path)),
    }
}

async fn repository(state: &WorkbenchState, r: &Request, root: &Path) -> Answer {
    let path = string(root);
    let files: Vec<_> = (0..).map_while(|i| r.arg(i)).map(str::to_owned).collect();
    let selection = git::FilesRequest {
        path: path.clone(),
        files: files.clone(),
        all: r.has("--all"),
        staged: r.has("--staged"),
    };
    let result = match r.path.as_str() {
        "git status" | "git conflicts" => {
            let mut status =
                response(git::status(GitQuery(git::StatusParams { path, fresh: true })).await)
                    .await?;
            if r.path == "git conflicts" {
                return Ok(status["conflicted"].take());
            }
            status["modified"] = status["unstaged"].clone();
            return Ok(status);
        }
        "git branch" | "git switch" => {
            git::checkout(GitJson(git::CheckoutRequest {
                path,
                branch: r.required(0)?.into(),
                create: r.path == "git branch",
                track: r.has("--track"),
            }))
            .await
        }
        "git branches" => {
            let mut data =
                response(git::branches(GitQuery(git::PathParams { path })).await).await?;
            let current = data["current"].clone();
            for row in data["branches"].as_array_mut().into_iter().flatten() {
                row["current"] = json!(row["name"] == current)
            }
            return Ok(data["branches"].take());
        }
        "git diff" | "editor diff" => {
            let output = crate::routes::git_output(
                root,
                &[
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    if r.has("--staged") {
                        "--cached"
                    } else {
                        "HEAD"
                    },
                    "--",
                    r.arg(0).unwrap_or("."),
                ],
            )
            .await;
            let mut data = response(
                git::diff(GitQuery(git::DiffParams {
                    path,
                    file: r.arg(0).map(str::to_owned),
                }))
                .await,
            )
            .await?;
            if let Ok(raw) = output {
                if raw.status.success() {
                    data["patch"] = json!(String::from_utf8_lossy(&raw.stdout))
                }
            }
            return Ok(data);
        }
        "git stash" => {
            let op = r.required(0)?;
            if !matches!(op, "push" | "pop") {
                return Err(err("invalid_arguments", "Choose push or pop"));
            }
            git::stash(GitJson(git::StashRequest {
                path,
                pop: op == "pop",
            }))
            .await
        }
        "git stage" => git::stage(GitJson(selection)).await,
        "git unstage" => git::unstage(GitJson(selection)).await,
        "git discard" => git::discard(GitJson(selection)).await,
        "git commit" => {
            git::commit(GitJson(git::CommitRequest {
                path,
                message: r
                    .flag("--message")
                    .or_else(|| r.arg(0))
                    .ok_or_else(|| err("invalid_arguments", "Commit message is required"))?
                    .into(),
                amend: r.has("--amend"),
            }))
            .await
        }
        "git message" => {
            commit_message::generate(
                Extension(db(state)?),
                GitJson(commit_message::GenerateRequest { path }),
            )
            .await
        }
        "git remotes" => {
            // Remote URLs can include credentials. Return only remote names.
            let output = crate::routes::git_output(root, &["remote"])
                .await
                .map_err(failure)?;
            if !output.status.success() {
                return Err(failure("Could not list remotes"));
            }
            return Ok(json!(String::from_utf8_lossy(&output.stdout)
                .lines()
                .collect::<Vec<_>>()));
        }
        "git resolve" => {
            git::resolve(GitJson(git::ResolveRequest {
                path,
                files,
                side: flag(r, "--side")?.into(),
            }))
            .await
        }
        "git sync" => match r.arg(0).unwrap_or("fetch") {
            "fetch" => {
                git::fetch(GitJson(git::PathRequest {
                    path,
                    passphrase: None,
                }))
                .await
            }
            "pull" => {
                git::pull(GitJson(git::PathRequest {
                    path,
                    passphrase: None,
                }))
                .await
            }
            "push" => {
                git::push(GitJson(git::PushRequest {
                    path,
                    set_upstream: r.has("--set-upstream"),
                    passphrase: None,
                }))
                .await
            }
            _ => return Err(err("invalid_arguments", "Choose fetch, pull or push")),
        },
        "git log" => {
            let mut params = json!({"path":path,"file":r.flag("--file"),"ref":r.flag("--ref"),"author":r.flag("--author"),"since":r.flag("--since"),"until":r.flag("--until"),"grep":r.flag("--grep")});
            for option in ["limit", "skip"] {
                if let Some(v) = r.option(&format!("--{option}")) {
                    params[option] = v
                }
            }
            return Ok(
                response(git::log(GitQuery(decode(params)?)).await).await?["commits"].take(),
            );
        }
        "git show" => {
            git::show(GitQuery(git::ShowParams {
                path,
                sha: r.required(0)?.into(),
            }))
            .await
        }
        _ => return Err(err("unknown_command", &r.path)),
    };
    response(result).await
}

fn project_rows(state: &WorkbenchState, r: &Request, caller: &Session) -> Answer {
    let db = db(state)?;
    let include_test = db.get_project(&caller.project_id).is_ok_and(|p| p.is_test);
    let rows = db
        .get_projects_with_tags_filtered(r.has("--all"), include_test)
        .map_err(failure)?;
    Ok(Value::Array(
        rows.into_iter()
            .filter(|p| !caller.is_worker() || p.id == caller.project_id)
            .map(|p| {
                let mut out = json!(p);
                out["archived"] = json!(p.archived_at.is_some());
                out
            })
            .collect(),
    ))
}

async fn projects(state: &WorkbenchState, r: &Request, caller: &Session) -> Answer {
    let db = db(state)?;
    let route = State(db.clone());
    let id = r.arg(0).unwrap_or(&caller.project_id);
    if caller.is_worker()
        && (id != caller.project_id
            || matches!(
                r.path.as_str(),
                "project probe" | "project init" | "project register"
            ))
    {
        return Err(err(
            "permission_denied",
            "Workers can only access their own project",
        ));
    }
    let at = UrlPath(id.to_string());
    match r.path.as_str() {
        "project list" => return project_rows(state, r, caller),
        "project probe" | "project register" | "project init" => {
            let user_path = Path::new(&r.cwd).join(r.required(0)?);
            let path = user_path.canonicalize().map_err(failure)?;
            if !path.is_dir() {
                return Err(err("invalid_arguments", "Project path must be a directory"));
            }
            let Json(mut probe) = projects::probe_project(Json(projects::ProbeProjectInput {
                path: string(&path),
            }))
            .await
            .map_err(|(_, e)| failure(&e.error))?;
            if r.path == "project probe" {
                return Ok(json!(probe));
            }
            if let Some(name) = r.flag("--name") {
                probe.manifest.project.display_name = name.into()
            }
            if let Some(summary) = r.flag("--summary") {
                probe.manifest.project.summary = summary.into()
            }
            let storage = if let Some(s) = r.flag("--storage") {
                decode(json!(s))?
            } else {
                probe
                    .storage
                    .unwrap_or(crate::project_manifest::ManifestStorage::Personal)
            };
            let is_test = db.get_project(&caller.project_id).is_ok_and(|p| p.is_test);
            return response(
                projects::initialize_project(
                    route,
                    Json(projects::InitializeProjectInput {
                        path: string(&path),
                        storage,
                        manifest: probe.manifest,
                        instructions: probe.instructions,
                        is_test,
                    }),
                )
                .await,
            )
            .await;
        }
        "project edit" => {
            let Json(original) = projects::get_project_settings(route.clone(), at)
                .await
                .map_err(|(_, e)| failure(&e.error))?;
            let mut manifest = original.located.manifest;
            if let Some(name) = r.flag("--name") {
                manifest.project.display_name = name.into()
            }
            if let Some(summary) = r.flag("--summary") {
                manifest.project.summary = summary.into()
            }
            let instructions = r
                .flag("--instructions")
                .map(str::to_owned)
                .unwrap_or(original.located.instructions);
            let _ = projects::update_project_settings(
                route,
                UrlPath(id.to_string()),
                Json(projects::UpdateSettingsInput {
                    manifest,
                    instructions,
                }),
            )
            .await
            .map_err(|(_, e)| failure(&e.error))?;
        }
        "project archive" => {
            response(projects::archive_project(route, at).await).await?;
        }
        "project restore" => {
            response(projects::unarchive_project(route, at).await).await?;
        }
        "project remove" => {
            return response(
                projects::delete_project(route, Some(Extension(state.clone())), at).await,
            )
            .await
        }
        "project tags" => {
            if let Some(tag) = r.flag("--add") {
                db.add_tag_to_project(id, tag).map_err(failure)?;
            }
            if let Some(tag) = r.flag("--remove") {
                db.remove_tag_from_project(id, tag).map_err(failure)?;
            }
            return Ok(json!(db.get_project_tags(id).map_err(failure)?));
        }
        "project storage" => {
            return response(projects::get_project_settings(route, at).await).await
        }
        "project migrate" => {
            return response(
                projects::move_project_manifest(
                    route,
                    at,
                    Json(projects::MoveManifestInput {
                        storage: decode(json!(flag(r, "--storage")?))?,
                    }),
                )
                .await,
            )
            .await
        }
        "project name-preview" => {
            let Json(current) = projects::get_project_settings(route, at)
                .await
                .map_err(|(_, e)| failure(&e.error))?;
            let template = chat_name::compile(&current.located.manifest.chat_name);
            let mut chat = chat_name::Chat::of(caller, None);
            chat.named_by_owner = false;
            if let Some(t) = r.flag("--title") {
                chat.title = Some(t)
            }
            return Ok(json!({"name":chat_name::name_by(template.as_ref(),&chat)}));
        }
        "project show" => {}
        _ => return Err(err("unknown_command", &r.path)),
    }
    let p = db.get_project(id).map_err(failure)?;
    let mut out = json!(p);
    out["archived"] = json!(p.archived_at.is_some());
    out["tags"] = json!(db.get_project_tags(id).map_err(failure)?);
    let root = Path::new(p.local_path.as_deref().unwrap_or(&p.path));
    if let Some(located) =
        crate::identity::data_dir().and_then(|data| crate::project_manifest::locate(root, &data))
    {
        out["summary"] = json!(located.manifest.project.summary);
        out["settings"] = json!(located);
    }
    Ok(out)
}

async fn trees(r: &Request, caller: &Session) -> Answer {
    let project = Path::new(&caller.project_path)
        .canonicalize()
        .map_err(failure)?;
    let path = string(&project);
    if r.path == "worktree create" {
        let branch = flag(r, "--branch")?;
        let name = r
            .flag("--name")
            .map(str::to_owned)
            .unwrap_or_else(|| worktrees::branch_slug(branch));
        let new = git::NewTreeRequest {
            path,
            name,
            branch: branch.into(),
            create: !r.has("--existing"),
            base: r.flag("--base").map(str::to_owned),
        };
        return response(git::new_tree(GitJson(new)).await).await;
    }
    if r.path == "worktree restore" {
        let tree = scoped(&project, r.required(0)?)?;
        if !tree.starts_with(project.join("worktrees")) {
            return Err(err(
                "outside_project",
                "Restore to the project's worktrees directory",
            ));
        }
        worktrees::recreate(&project, &tree, flag(r, "--branch")?)
            .await
            .map_err(failure)?;
        return Ok(json!({"path":tree,"branch":r.flag("--branch")}));
    }
    let trees = worktrees::list(&project).await.map_err(failure)?;
    let describe = |tree: &worktrees::Worktree| json!({"path":tree.path,"branch":tree.branch,"main":tree.is_main,"bytes":worktrees::measured(&tree.path)});
    if r.path == "worktree list" {
        return Ok(Value::Array(trees.iter().map(describe).collect()));
    }
    let requested = r.arg(0).unwrap_or(&caller.cwd);
    let target = worktrees::canonical(&project.join(requested));
    let tree = trees
        .iter()
        .find(|tree| {
            worktrees::canonical(&tree.path) == target || tree.branch.as_deref() == Some(requested)
        })
        .ok_or_else(|| err("not_found", "Worktree not found"))?;
    if r.path == "worktree measure" {
        let nested = trees
            .iter()
            .filter(|item| **item != *tree && item.path.starts_with(&tree.path))
            .map(|t| t.path.clone())
            .collect();
        worktrees::measure(&tree.path, nested).await;
    }
    let mut out = describe(tree);
    out["dirty"] = json!(worktrees::dirty(&tree.path).await);
    Ok(out)
}

fn tab(s: &crate::terminal::register::Session) -> Value {
    json!({"id":s.id.to_string(),"cwd":s.cwd,"project":s.project,"started":s.started,"ended":s.ended().is_some()})
}

async fn terminal(state: &WorkbenchState, r: &Request, caller: &Session, root: &Path) -> Answer {
    let shells = &state.shells;
    let same_project = |s: &crate::terminal::register::Session| {
        s.project.as_deref() == Some(&caller.project_path)
            || (s.project.is_none() && s.cwd.starts_with(root))
    };
    if r.path == "terminal list" {
        return Ok(Value::Array(
            shells
                .list()
                .iter()
                .filter(|s| same_project(s))
                .map(|s| tab(s))
                .collect(),
        ));
    }
    if r.path == "terminal open" || r.path == "terminal history" {
        let chosen = r
            .flag("--shell")
            .map(PathBuf::from)
            .or(db(state)?.terminal_shell().map_err(failure)?);
        if r.path == "terminal history" {
            let shell = chosen.unwrap_or_else(crate::terminal::shell::system_default);
            let home = directories::UserDirs::new()
                .ok_or_else(|| failure("Home directory unavailable"))?;
            return Ok(json!(crate::terminal::history::recent(
                &shell,
                home.home_dir()
            )));
        }
        if let Some(path) = &chosen {
            if !path.is_absolute() || !crate::terminal::shell::runnable(path) {
                return Err(err("invalid_arguments", "Shell must be an executable file"));
            }
        }
        let cwd = scoped(root, r.flag("--cwd").unwrap_or("."))?
            .canonicalize()
            .map_err(failure)?;
        let session = shells
            .open(cwd, Some(caller.project_path.clone()), 120, 35, chosen)
            .map_err(failure)?;
        return Ok(tab(&session));
    }
    let id = uuid::Uuid::parse_str(r.required(0)?)
        .map_err(|_| err("invalid_arguments", "Invalid terminal ID"))?;
    let session = shells
        .get(id)
        .filter(|s| same_project(s))
        .ok_or_else(|| err("not_found", "Terminal not found"))?;
    match r.path.as_str() {
        "terminal close" => Ok(json!({"id":id.to_string(),"closed":shells.close(id)})),
        "terminal send" => {
            let bytes = text(r)?.as_bytes().to_vec();
            let size = bytes.len();
            tokio::task::spawn_blocking(move || {
                session
                    .shell
                    .lock()
                    .map_err(|_| failure("Terminal lock unavailable"))?
                    .type_into(&bytes)
                    .map_err(failure)
            })
            .await
            .map_err(failure)??;
            Ok(json!({"id":id.to_string(),"bytes":size}))
        }
        "terminal attach" | "terminal read" => {
            if let Some(wait) = r.flag("--wait") {
                let secs = wait.parse::<u64>().map_err(|_| {
                    err("invalid_arguments", "Wait time must be a number of seconds")
                })?;
                tokio::time::sleep(std::time::Duration::from_secs(secs.min(30))).await;
            }
            let mut out = tab(&session);
            out["text"] = json!(String::from_utf8_lossy(&session.pump.attach().0));
            Ok(out)
        }
        _ => Err(err("unknown_command", &r.path)),
    }
}

async fn dashboard(state: &WorkbenchState, r: &Request, caller: &Session) -> Answer {
    let projects = project_rows(state, r, caller)?;
    if r.path == "dashboard projects" {
        return Ok(projects);
    }
    let mut rows = state
        .database()
        .list_sessions(r.flag("--project").map(str::to_string))
        .await
        .map_err(failure)?;
    rows.retain(|chat| {
        projects
            .as_array()
            .is_some_and(|p| p.iter().any(|item| item["id"] == chat.project_id))
    });
    rows.sort_by(|a, b| b.last_active_at.cmp(&a.last_active_at));
    let mut counts = std::collections::BTreeMap::<_, usize>::new();
    for row in &rows {
        *counts.entry(&row.state).or_default() += 1
    }
    let limit = r
        .flag("--limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(100)
        .clamp(1, 2000);
    let activity:Vec<_>=rows.iter().take(limit).map(|s|json!({"id":s.id,"projectId":s.project_id,"title":s.title,"state":s.state,"lastActiveAt":s.last_active_at,"provider":s.provider})).collect();
    match r.path.as_str() {
        "dashboard show" => Ok(json!({"projects":projects,"counts":counts,"activity":activity})),
        "dashboard recent" | "dashboard activity" => Ok(Value::Array(activity)),
        "dashboard counts" => Ok(json!(counts)),
        "inbox list" | "inbox waiting" | "inbox errors" | "inbox decisions" => {
            let mut output = vec![];
            for chat in rows {
                let selected = match r.path.as_str() {
                    "inbox decisions" => chat.state == "waiting_permission",
                    "inbox errors" => matches!(chat.state.as_str(), "errored" | "stopped"),
                    "inbox waiting" => matches!(
                        chat.state.as_str(),
                        "waiting_for_agents" | "waiting_permission"
                    ),
                    _ => matches!(
                        chat.state.as_str(),
                        "errored" | "stopped" | "waiting_for_agents" | "waiting_permission"
                    ),
                };
                if !selected {
                    continue;
                }
                let mut item = json!(chat);
                if chat.state == "waiting_permission" {
                    item["questions"] = json!(state
                        .database()
                        .open_questions(chat.id.clone())
                        .await
                        .map_err(failure)?);
                    item["approvals"] = json!(state
                        .database()
                        .open_approvals(chat.id.clone())
                        .await
                        .map_err(failure)?);
                }
                output.push(item);
                if output.len() >= limit {
                    break;
                }
            }
            Ok(Value::Array(output))
        }
        _ => Err(err("unknown_command", &r.path)),
    }
}

async fn search(state: &WorkbenchState, r: &Request, caller: &Session, root: &Path) -> Answer {
    let query = r.required(0)?;
    let limit: usize = r
        .flag("--limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(100)
        .clamp(1, 1000);
    match r.path.as_str() {
        "search files" => {
            let params = decode(
                json!({"root":root,"q":query,"limit":limit,"cursor":r.option("--cursor"),"sort":r.flag("--sort")}),
            )?;
            let mut data = response(fs::search::search_files(Query(params)).await).await?;
            for file in data["files"].as_array_mut().into_iter().flatten() {
                file["line"] = file["lines"][0]["line"].clone()
            }
            if r.has("--page") {
                Ok(data)
            } else {
                Ok(data["files"].take())
            }
        }
        "search ask" => {
            let asking = decode(
                json!({"root":root,"question":query,"filters":r.flag("--filters").unwrap_or_default()}),
            )?;
            response(fs::search::ask(Extension(db(state)?), Json(asking)).await).await
        }
        "search messages" | "search chats" => {
            let mut results = state
                .database()
                .search(query.to_owned(), limit.saturating_mul(5))
                .await
                .map_err(failure)?;
            results.retain(|hit| {
                (r.has("--all") && !caller.is_worker()) || hit.project_id == caller.project_id
            });
            if r.path == "search chats" {
                let mut seen = std::collections::HashSet::new();
                results.retain(|hit| seen.insert(hit.session_id.clone()))
            }
            results.truncate(limit);
            Ok(json!(results))
        }
        "mention resolve" => {
            let name = query.trim_start_matches('@');
            let mut hits = vec![];
            if let Ok(path) = scoped(root, name) {
                if path.exists() {
                    hits.push(json!({"kind":"file","path":path}))
                }
            }
            let chats = state
                .database()
                .list_sessions(Some(caller.project_id.clone()))
                .await
                .map_err(failure)?;
            for chat in chats
                .into_iter()
                .filter(|s| {
                    s.id.starts_with(name)
                        || s.title
                            .as_ref()
                            .is_some_and(|t| t.to_lowercase().contains(&name.to_lowercase()))
                })
                .take(limit)
            {
                hits.push(json!({"kind":"chat","id":chat.id,"title":chat.title}))
            }
            Ok(Value::Array(hits))
        }
        _ => Err(err("unknown_command", &r.path)),
    }
}

fn asset_ids(v: &Value, ids: &mut std::collections::BTreeSet<String>) {
    match v {
        Value::Array(list) => {
            for item in list {
                asset_ids(item, ids)
            }
        }
        Value::Object(obj) => {
            for val in obj.values() {
                asset_ids(val, ids)
            }
        }
        Value::String(s) if fs::valid_presentation_asset(s) => {
            ids.insert(s.clone());
        }
        _ => {}
    }
}

async fn assets(state: &WorkbenchState, r: &Request, caller: &Session, root: &Path) -> Answer {
    let dir = state.registry().media_directory();
    let key = format!("attachments.{}", caller.project_id);
    if r.path == "attachment upload" {
        let file = scoped(root, r.required(0)?)?;
        let bytes = read_bytes(&file).await?;
        let name = file
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| err("invalid_file", "Filename is required"))?;
        let id = media::import_attachment(&bytes, name, dir).map_err(failure)?;
        let item = json!({"id":id,"asset":id,"name":name,"path":dir.join(&id),"size":bytes.len()});
        update(state, &key, |index| index[&id] = item.clone())?;
        return Ok(item);
    }
    let mut index = read(state, &key);
    if !index.is_object() {
        index = json!({})
    }
    let chat_id = r.flag("--chat").unwrap_or(&caller.id);
    let selected = session(state, chat_id).await?;
    if selected.project_id != caller.project_id {
        return Err(err("outside_project", "Select a chat in this project"));
    }
    let transcript = state
        .database()
        .transcript_items(
            chat_id.into(),
            r.flag("--before").and_then(|v| v.parse().ok()),
            1000,
        )
        .await
        .map_err(failure)?;
    let mut ids = std::collections::BTreeSet::new();
    let mut widgets = Vec::new();
    for item in &transcript.items {
        asset_ids(item, &mut ids);
        if let Some(text) = item["text"].as_str() {
            for widget in media::widget_specs(text) {
                asset_ids(&widget, &mut ids);
                widgets.push(widget)
            }
        }
    }
    if r.path.starts_with("presentation ") {
        let kind = match r.path.as_str() {
            "presentation images" => Some("image"),
            "presentation artifacts" => Some("artifact"),
            "presentation videos" => Some("video"),
            "presentation comparisons" => Some("image_compare"),
            _ => None,
        };
        widgets.retain(|widget| kind.is_none_or(|k| widget["type"] == k));
        return Ok(Value::Array(widgets));
    }
    for id in ids {
        if index[&id].is_null() {
            let path = dir.join(&id);
            if let Ok(meta) = tokio::fs::metadata(&path).await {
                index[&id] = json!({"id":id,"asset":id,"path":path,"size":meta.len()})
            }
        }
    }
    let artifacts = r.path.starts_with("artifact ");
    if r.path.ends_with(" list") {
        return Ok(Value::Array(
            index
                .as_object()
                .unwrap()
                .iter()
                .filter(|(id, _)| !artifacts || id.ends_with(".artifact.json"))
                .map(|(_, v)| v.clone())
                .collect(),
        ));
    }
    let id = r.required(0)?;
    if !fs::valid_presentation_asset(id)
        || index[id].is_null()
        || artifacts && !id.ends_with(".artifact.json")
    {
        return Err(err("not_found", "Attachment not found"));
    }
    let path = scoped(&dir.canonicalize().map_err(failure)?, id)?;
    if r.path.ends_with(" download") {
        let out = scoped(root, flag(r, "--output")?)?;
        movable(root, &out)?;
        return create_file(&out, &read_bytes(&path).await?).await;
    }
    let mut item = index[id].take();
    if artifacts {
        item["content"] = serde_json::from_slice(&read_bytes(&path).await?).map_err(failure)?
    }
    Ok(item)
}

async fn editor(state: &WorkbenchState, r: &Request, root: &Path, caller: &Session) -> Answer {
    if r.path == "editor diff" {
        return repository(state, r, root).await;
    }
    let device = flag(r, "--device")?;
    let key = format!("device.{device}");
    if read(state, &key).is_null() {
        return Err(err("unknown_device", device));
    }
    if matches!(r.path.as_str(), "editor open" | "editor close") {
        let path = scoped(root, r.required(0)?)?;
        let open = r.path == "editor open";
        if open && !path.is_file() {
            return Err(err("not_found", "File not found"));
        }
        update(state, &key, |v| {
            let files = &mut v["preferences"]["editor.openFiles"];
            if !files.is_array() {
                *files = json!([])
            }
            let files = files.as_array_mut().unwrap();
            files.retain(|p| p != &json!(path));
            if open {
                files.push(json!(path))
            }
            let value = json!(files);
            super::devices::preference(
                v,
                "editor.openFiles",
                &value,
                Some(caller),
                r.flag("--window"),
            );
        })?;
    }
    Ok(json!({"device":device,"files":read(state,&key)["preferences"]["editor.openFiles"]}))
}

pub(super) async fn run(state: &WorkbenchState, r: &Request, caller: &Session) -> Answer {
    let area = r.path.split_whitespace().next().unwrap_or_default();
    let extra_permission = match r.path.as_str() {
        "attachment download"
        | "artifact download"
        | "project init"
        | "project register"
        | "project edit"
        | "project migrate"
        | "worktree create"
        | "worktree restore" => Some("file.write"),
        "attachment upload" | "search files" | "search ask" | "mention resolve" | "editor open"
        | "editor diff" => Some("file.read"),
        _ => None,
    };
    if let Some(permission) = extra_permission.filter(|key| denied(state, &caller.id, key)) {
        record(
            state,
            caller,
            r,
            r.arg(0).unwrap_or("self"),
            Value::Null,
            Value::Null,
            "denied",
        )?;
        return Err(err("permission_denied", permission));
    }
    match area {
        "project" => return Box::pin(projects(state, r, caller)).await,
        "dashboard" | "inbox" => return Box::pin(dashboard(state, r, caller)).await,
        _ => {}
    }
    let project = project_root(state, caller)?;
    if area == "worktree" {
        return Box::pin(trees(r, caller)).await;
    }
    let root = folder(&project, caller).await?;
    match area {
        "file" => Box::pin(files(r, &root)).await,
        "git" => Box::pin(repository(state, r, &root)).await,
        "editor" => Box::pin(editor(state, r, &root, caller)).await,
        "terminal" => Box::pin(terminal(state, r, caller, &root)).await,
        "search" | "mention" => Box::pin(search(state, r, caller, &root)).await,
        "attachment" | "artifact" | "presentation" => {
            Box::pin(assets(state, r, caller, &root)).await
        }
        _ => Err(err("unknown_command", &r.path)),
    }
}

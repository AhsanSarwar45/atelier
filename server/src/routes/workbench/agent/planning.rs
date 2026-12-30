use super::super::workflow_runs;
use super::*;
use crate::workbench::{library, workflows};
use axum::extract::Query;
use std::path::{Path, PathBuf};
use tokio::time::{Duration, Instant};

fn data(root: &Path, init: bool) -> Result<PathBuf, Value> {
    use crate::project_manifest as project;
    let data = crate::identity::data_dir().ok_or_else(|| failure("No data directory"))?;
    if init && project::locate(root, &data).is_none() {
        project::create(
            root,
            &data,
            project::ManifestStorage::Personal,
            &project::infer(root),
        )
        .map_err(failure)?;
    }
    Ok(data)
}
pub(super) fn guidance(r: &Request, c: &Session) -> Answer {
    let root = Path::new(&c.project_path);
    let scope = match r.flag("--scope").unwrap_or("project") {
        "project" => Some(root),
        "global" | "install" => None,
        _ => return Err(err("invalid_scope", "Use global or project")),
    };
    let data = data(root, scope.is_some() && r.path == "library save")?;
    if r.path == "library effective" {
        return Ok(json!(library::resolve(&data, scope).map_err(failure)?));
    }
    let mut file = library::read(&data, scope).map_err(failure)?;
    let rev = library::revision(&file);
    if r.path == "library save" {
        let item: library::Item = serde_json::from_value(r.input.clone()).map_err(failure)?;
        file.items.retain(|i| i.id != item.id);
        file.items.push(item);
        library::write(&data, scope, &file, &rev).map_err(failure)?;
    }
    Ok(json!(file))
}

fn normalize(mut run: Value) -> Value {
    run["state"] = if run["status"] == "done" {
        json!("completed")
    } else {
        run["status"].clone()
    };
    run
}
async fn list(state: &WorkbenchState, c: &Session) -> Answer {
    let query = serde_json::from_value(json!({"projectPath":c.project_path})).map_err(failure)?;
    let response = workflow_runs::list(State(state.clone()), Query(query))
        .await
        .map_err(|e| failure(e.message))?
        .0;
    Ok(Value::Array(
        response["runs"]
            .as_array()
            .into_iter()
            .flatten()
            .cloned()
            .map(normalize)
            .collect(),
    ))
}
async fn act(state: &WorkbenchState, body: Value) -> Answer {
    let req = serde_json::from_value(body).map_err(failure)?;
    Ok(workflow_runs::act(State(state.clone()), Json(req))
        .await
        .map_err(|e| failure(e.message))?
        .0)
}
pub(super) async fn workflow(state: &WorkbenchState, r: &Request, c: &Session) -> Answer {
    let root = Path::new(&c.project_path);
    let data = data(root, r.path == "workflow save")?;
    let mut file = workflows::read(&data, root).map_err(failure)?;
    if r.path == "workflow save" {
        let revision = workflows::revision(&file);
        let flow: workflows::Workflow = serde_json::from_value(r.input.clone()).map_err(failure)?;
        file.workflows.retain(|f| f.id != flow.id);
        file.workflows.push(flow);
        workflows::write(&data, root, &file, &revision).map_err(failure)?;
        return Ok(r.input.clone());
    }
    match r.path.as_str() {
        "workflow triggers" => {
            return Ok(json!(file
                .workflows
                .iter()
                .map(|f| json!({"id":f.id,"trigger":f.trigger}))
                .collect::<Vec<_>>()))
        }
        "workflow runs" | "workflow history" => return list(state, c).await,
        "workflow stages" => {
            return Ok(workflow_runs::stages(State(state.clone()))
                .await
                .map_err(|e| failure(e.message))?
                .0)
        }
        _ => {}
    }
    let id = r.required(0)?;
    if matches!(r.path.as_str(), "workflow start" | "workflow items") {
        let start = r.path == "workflow start";
        let result=act(state,json!({"projectId":c.project_id,"projectPath":c.project_path,"workflow":id,
            "action":if start{"start"}else{"items"},"items":[r.option("--item").unwrap_or(json!({}))]})).await?;
        return if start {
            Ok(normalize(result["runs"][0].clone()))
        } else {
            Ok(result["items"].clone())
        };
    }
    let end = Instant::now()
        + Duration::from_secs(
            r.flag("--timeout")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(30)
                .min(3600),
        );
    loop {
        let runs = list(state, c).await?;
        let run = runs
            .as_array()
            .unwrap()
            .iter()
            .find(|run| run["id"] == id)
            .ok_or_else(|| err("not_found", id))?;
        if r.path == "doctor" {
            if !r.has("--fix") || run["status"] != "needs_owner" {
                return Ok(run.clone());
            }
            if denied(state, &c.id, "workflow.decide") {
                return Err(err("permission_denied", "workflow.decide"));
            }
            if let Some(stage) = file
                .workflows
                .iter()
                .find(|f| f.id == run["workflow"])
                .and_then(|f| f.stages.iter().find(|s| s.id == run["stage"]))
            {
                if matches!(stage.kind, workflows::StageKind::Command) {
                    restore_input(state, c, run, &stage.prompt)?;
                }
            }
        }
        if r.path != "workflow wait" {
            let op = match r.path.as_str() {
                "workflow pause" => "stop",
                "workflow retry" | "workflow continue" | "doctor" => {
                    if file.workflows.iter().any(|f| {
                        f.id == run["workflow"]
                            && f.stages.iter().any(|s| {
                                s.id == run["stage"]
                                    && matches!(s.kind, workflows::StageKind::Approval)
                            })
                    }) {
                        return Err(err("needs_owner", "A personal decision is required"));
                    }
                    "continue"
                }
                _ => return Err(err("invalid_arguments", &r.path)),
            };
            return act(state, json!({"action":op,"run":id})).await;
        }
        if matches!(
            run["state"].as_str(),
            Some("completed" | "needs_owner" | "stopped" | "failed")
        ) {
            return Ok(run.clone());
        }
        if Instant::now() >= end {
            return Err(err("timeout", id));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
pub(super) async fn task(state: &WorkbenchState, r: &Request, c: &Session) -> Answer {
    use super::super::tasks as api;
    use crate::workbench::tasks;
    use axum::extract::Path;
    let project = c.project_id.clone();
    match r.path.as_str() {
        "task list" => {
            let q = serde_json::from_value(json!({"project":project})).map_err(failure)?;
            return Ok(api::list(State(state.clone()), Query(q))
                .await
                .map_err(|e| failure(e.message))?
                .0);
        }
        "task proposals" => {
            let id = c.id.clone();
            return state
                .database()
                .read_tasks(move |store| {
                    let items = tasks::pending_proposals(store.connection(), &id)?;
                    Ok(json!(items
                        .iter()
                        .map(tasks::proposal_json)
                        .collect::<Vec<_>>()))
                })
                .await
                .map_err(failure);
        }
        "grid evidence" => {
            let slug = r.required(0)?.to_owned();
            if let (Some(row), Some(col)) = (r.arg(1), r.arg(2)) {
                return Ok(super::super::grids::cell(
                    State(state.clone()),
                    Path((project, slug, row.to_string(), col.to_string())),
                )
                .await
                .map_err(|e| failure(e.message))?
                .0);
            }
            return Ok(
                super::super::grids::detail(State(state.clone()), Path((project, slug)))
                    .await
                    .map_err(|e| failure(e.message))?
                    .0,
            );
        }
        "grid create-task" => {
            use crate::workbench::grids;
            let ids = |name: &str| r.flag(name).map(|s| s.split(',').collect::<Vec<_>>());
            let pick=grids::Pick::parse(&json!({"slug":r.required(0)?,"rows":ids("--rows"),"cols":ids("--cols"),"onlyGaps":r.has("--only-gaps")})).map_err(failure)?;
            let prints =
                super::super::grids::prints_for(state, &project, vec![pick.slug.clone()]).await;
            let payload = state
                .database()
                .read_tasks(move |store| {
                    Ok(grids::picked_task(
                        store.connection(),
                        &project,
                        &pick,
                        &prints,
                    ))
                })
                .await
                .map_err(failure)?
                .map_err(|e| failure(format!("{e:?}")))?
                .0;
            if r.has("--dry-run") {
                return Ok(payload);
            }
            let request=serde_json::from_value(json!({"actor":"agent","session":c.id,"action":if r.has("--propose"){"propose"}else{"create"},"payload":payload})).map_err(failure)?;
            return Ok(api::act(State(state.clone()), Json(request))
                .await
                .map_err(|e| failure(e.message))?
                .0);
        }
        _ => {}
    }
    let number = r
        .required(0)?
        .trim_start_matches('#')
        .parse::<i64>()
        .map_err(failure)?;
    if r.path == "task release" {
        let request = serde_json::from_value(
            json!({"actor":"agent","session":c.id,"action":"release","number":number}),
        )
        .map_err(failure)?;
        return Ok(api::act(State(state.clone()), Json(request))
            .await
            .map_err(|e| failure(e.message))?
            .0);
    }
    let data = api::detail(State(state.clone()), Path((project, number)))
        .await
        .map_err(|e| failure(e.message))?
        .0;
    let task = &data["task"];
    match r.path.as_str() {
        "task review" => {
            Ok(json!({"status":task["status"],"review":task["review"],"notes":data["events"]}))
        }
        "task results" => {
            Ok(json!({"status":task["status"],"result":task["result"],"checks":task["checkRuns"]}))
        }
        "task merge" => Ok(
            json!({"status":task["status"],"pending":task["mergePermission"],"merged":task["merged"],"branch":task["branch"],"commits":task["commits"]}),
        ),
        _ => Ok(data),
    }
}
pub(super) async fn topics(state: &WorkbenchState, r: &Request, c: &Session) -> Answer {
    use super::super::ledger as api;
    use crate::workbench::ledger;
    let project = c.project_id.clone();
    let slug = r.required(0)?.to_owned();
    let action = r.path.clone();
    let into = r.flag("--into").or(r.arg(1)).map(str::to_owned);
    let name = r.flag("--name").map(str::to_owned);
    let summary = r.flag("--summary").map(str::to_owned);
    let next = r.flag("--slug").map(str::to_owned);
    api::write(state,move |db|{
        let old=ledger::topic(db,&project,&slug)?;
        match action.as_str(){
            "tool ledger topic rename"=>{
                let new=next.as_deref().unwrap_or(&slug);
                ledger::update_topic(db,&project,&slug,new,name.as_deref().or(into.as_deref()).unwrap_or(&old.name),summary.as_deref().unwrap_or(&old.summary))?;
                Ok(json!(ledger::topic(db,&project,new)?))
            }
            "tool ledger topic merge"=>Ok(json!({"moved":ledger::merge_topic(db,&project,&slug,into.as_deref().ok_or("Specify --into TOPIC")?)?})),
            "tool ledger topic delete"=>{ledger::delete_topic(db,&project,&slug)?;Ok(json!({"deleted":slug}))}
            _=>Err("Unsupported topic action".into())
        }
    }).await.map_err(|e|failure(e.message))
}

// Retry in the original checkout. A missing input may have since been
// supplied in the project root. Only restore a regular top-level file named
// both by the command and by its missing-file diagnostic. Never overwrite.
fn restore_input(
    state: &WorkbenchState,
    c: &Session,
    run: &Value,
    command: &str,
) -> Result<(), Value> {
    let Some(cwd) = run["cwd"].as_str() else {
        return Ok(());
    };
    let note = run["note"].as_str().unwrap_or_default();
    let Some((prefix, _)) = note.split_once(": No such file or directory") else {
        return Ok(());
    };
    let name = prefix.rsplit(": ").next().unwrap_or_default();
    if name.is_empty()
        || name.starts_with(['.', '-'])
        || name.contains(['/', '\\'])
        || !command
            .split_whitespace()
            .any(|arg| arg.trim_matches(['\'', '"']) == name)
    {
        return Ok(());
    }
    let src = Path::new(&c.project_path).join(name);
    let dest = Path::new(cwd).join(name);
    if !src.is_file() || src.is_symlink() || dest.exists() || Path::new(cwd).is_symlink() {
        return Ok(());
    }
    for perm in ["file.read", "file.write"] {
        if denied(state, &c.id, perm) {
            return Err(err("permission_denied", perm));
        }
    }
    let mut input = std::fs::File::open(src).map_err(failure)?;
    let mut out = std::fs::File::create_new(&dest).map_err(failure)?;
    if let Err(e) = std::io::copy(&mut input, &mut out) {
        let _ = std::fs::remove_file(dest);
        return Err(failure(e));
    }
    Ok(())
}

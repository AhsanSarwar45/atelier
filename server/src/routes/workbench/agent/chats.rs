//! Agent chat operations use the same sessions, queues and provider drivers as the workbench.
use super::super::{ledger, tell};
use super::*;
use std::path::Path;
use tokio::time::{sleep, Duration, Instant};

fn metadata(state: &WorkbenchState, id: &str) -> Value {
    read(state, &format!("chat.{id}"))
}
fn patch(state: &WorkbenchState, id: &str, values: Value) -> Result<(), Value> {
    update(state, &format!("chat.{id}"), |item| merge(item, &values))
}
fn merge(out: &mut Value, src: &Value) {
    for (k, v) in src.as_object().into_iter().flatten() {
        out[k] = v.clone()
    }
}
fn version(s: &Session, meta: &Value) -> Value {
    json!(meta["revision"].as_str().unwrap_or(&s.last_active_at))
}
fn flags(r: &Request) -> Value {
    let mut o = json!({});
    for (flag, key) in [
        ("provider", "provider"),
        ("account", "account"),
        ("model", "model"),
        ("effort", "effort"),
        ("title", "title"),
        ("permission-mode", "permissionMode"),
        ("collaboration-mode", "collaborationMode"),
        ("instructions", "instructions"),
        ("output-style", "outputStyle"),
        ("selection", "selection"),
    ] {
        if let Some(v) = r.flag(&format!("--{flag}")) {
            o[key] = json!(v)
        }
    }
    if let Some(v) = r.option("--auto-approve") {
        o["autoApprove"] = v
    }
    if r.has("--close-on-accept") {
        o["completion"] = json!("close-on-accept")
    }
    for (flag, key) in [
        ("--topic", "topics"),
        ("--skill", "skills"),
        ("--watcher", "watchers"),
        ("--attach", "attachments"),
    ] {
        let values: Vec<_> = r
            .args
            .windows(2)
            .filter(|w| w[0] == flag)
            .map(|w| &w[1])
            .collect();
        if !values.is_empty() {
            o[key] = json!(values)
        }
    }
    for pair in r.args.windows(2).filter(|w| w[0] == "--option") {
        if let Some((k, v)) = pair[1].split_once('=') {
            o["options"][k] = parse(v)
        }
    }
    o
}
fn defaults(state: &WorkbenchState, s: &Session) -> Value {
    let mut d = metadata(state, &s.id)["defaults"].clone();
    if let Some(w) = &s.workers {
        merge(
            &mut d,
            &json!({"provider":w.provider,"enabled":true,"account":w.profile_id,"model":w.model,"effort":w.effort}),
        );
    } else {
        d["enabled"] = json!(false)
    }
    d
}
async fn configure(state: &WorkbenchState, s: &Session, r: &Request) -> Answer {
    let mut d = defaults(state, s);
    merge(&mut d, &flags(r));
    if d["provider"].is_null() {
        d["provider"] = json!(s.provider)
    }
    d["enabled"] = json!(r.path != "worker disable");
    if let Some(lock) = r.flag("--lock") {
        d["locked"] = json!(lock.split(',').collect::<Vec<_>>())
    }
    let choice = if d["enabled"] == true {
        json!({"provider":d["provider"],"profileId":d["account"],"model":d["model"],"effort":d["effort"]})
    } else {
        Value::Null
    };
    action(
        state,
        json!({"type":"session.workers","sessionId":s.id,"workers":choice}),
    )
    .await?;
    patch(state, &s.id, json!({"defaults":d}))?;
    Ok(d)
}
pub(super) async fn show(state: &WorkbenchState, s: &Session) -> Answer {
    let meta = metadata(state, &s.id);
    let mut out = json!(s);
    let menu = state
        .database()
        .offered_menu(s.id.clone())
        .await
        .map_err(failure)?;
    let mut options = meta["options"].clone();
    for o in menu["configOptions"].as_array().into_iter().flatten() {
        if let Some(k) = o["id"].as_str() {
            if !o["currentValue"].is_null() {
                options[k] = o["currentValue"].clone()
            }
        }
    }
    let pid = if state.registry().has_driver(&s.id).await {
        crate::workbench::chat_processes::running(&s.id)
            .await
            .ok()
            .and_then(|r| {
                r.processes
                    .into_iter()
                    .find(|p| p.role == "agent")
                    .map(|p| p.pid)
            })
    } else {
        None
    };
    let tokens = state
        .database()
        .token_stats(s.id.clone())
        .await
        .map_err(failure)?;
    for k in [
        "instructions",
        "skills",
        "topics",
        "watchers",
        "outputStyle",
        "transferredTo",
        "pending",
        "selection",
        "attachments",
    ] {
        out[k] = meta[k].clone()
    }
    merge(
        &mut out,
        &json!({"parentId":s.parent_session_id,"account":s.profile.as_deref().unwrap_or("system"),
        "workers":defaults(state,s),"pid":pid,"archived":meta["archived"]==true,"options":options,
        "permissions":permissions(state,&s.id),"tools":menu["commands"].as_array().cloned().unwrap_or_default(),
        "usage":tokens,"cost":json!({"tokens":tokens}),"context":tokens,"progress":s.state,
        "revision":version(s,&meta)}),
    );
    if s.state == "dormant" {
        out["state"] = json!("closed")
    }
    Ok(out)
}
pub(super) async fn apply(state: &WorkbenchState, s: &Session, changes: &Value) -> Answer {
    let id = &s.id;
    let mut response = json!({"id":id,"state":"applied","changes":changes});
    if changes.get("provider").is_some() || changes.get("account").is_some() {
        let provider = changes["provider"].as_str().unwrap_or(&s.provider);
        let account = changes["account"].as_str().unwrap_or("system");
        action(state,json!({"type":"session.profile","sessionId":id,"profileId":account,"provider":provider})).await?;
        if provider != s.provider {
            response["reset"] = json!(["model", "effort", "permissionMode", "collaborationMode"])
        }
    }
    for (prop, op, field) in [
        ("model", "model", "model"),
        ("effort", "effort", "effort"),
        ("permissionMode", "mode", "mode"),
        ("autoApprove", "auto-approve", "on"),
        ("collaborationMode", "collaboration-mode", "mode"),
        ("title", "rename", "title"),
    ] {
        if let Some(v) = changes.get(prop) {
            let mut command = json!({"type":format!("session.{op}"),"sessionId":id});
            command[field] = v.clone();
            if let Err(mut e) = action(state, command).await {
                if prop == "model" {
                    e["code"] = json!("invalid_model")
                }
                if !matches!(prop, "permissionMode" | "collaborationMode")
                    || !matches!(v.as_str(), Some("plan" | "default"))
                {
                    return Err(e);
                }
                // Adapters without a live mode switch must reconnect before
                // they can apply the saved session mode.
                if state.mid_turn(id).await.map_err(failure)? {
                    return Err(e);
                }
                let mut patch = crate::workbench::store::SessionPatch::default();
                if prop == "permissionMode" {
                    let adapter = crate::provider_cli::find(
                        &crate::provider_cli::ProviderId::stored(&s.provider),
                    )
                    .map_err(failure)?;
                    if adapter.modes().find(v.as_str().unwrap()).is_none() {
                        return Err(e);
                    }
                    patch.permission_mode = v.as_str().map(str::to_owned);
                } else {
                    patch.collaboration_mode = Some(v.as_str().map(str::to_owned));
                }
                state
                    .database()
                    .update_session(id.clone(), patch, None)
                    .await
                    .map_err(failure)?;
                response["activation"] = json!("reconnect");
            }
        }
    }
    for (k, v) in changes["options"].as_object().into_iter().flatten() {
        action(
            state,
            json!({"type":"session.config-option","sessionId":id,"configId":k,"value":v}),
        )
        .await?;
    }
    let rev = uuid::Uuid::new_v4().to_string();
    patch(state, id, changes.clone())?;
    patch(state, id, json!({"revision":rev,"pending":null}))?;
    event(state, "chat.changed", id, changes.clone())?;
    response["revision"] = json!(rev);
    Ok(response)
}
async fn edit(state: &WorkbenchState, s: &Session, caller: &Session, r: &Request) -> Answer {
    let mut changes = flags(r);
    if changes == json!({}) {
        return Err(err("invalid_arguments", "Specify a setting"));
    }
    let meta = metadata(state, &s.id);
    if r.flag("--revision").is_some_and(|v| v != version(s, &meta)) && !r.has("--retry-conflicts") {
        return Err(err("conflict", "Chat settings changed"));
    }
    let before = show(state, s).await?;
    let mut old = json!({});
    for key in changes.as_object().unwrap().keys() {
        old[key] = before[key].clone()
    }
    if r.has("--dry-run") {
        return Ok(json!({"changes":changes,"before":old}));
    }
    if changes["account"] == "auto" {
        let mut a = r.clone();
        a.args.extend(["--provider".into(), s.provider.clone()]);
        changes["account"] = accounts::recommend(state, &a).await?["account"].clone();
    }
    if (changes.get("provider").is_some() || changes.get("account").is_some())
        && state.mid_turn(&s.id).await.map_err(failure)?
    {
        if r.flag("--apply") == Some("interrupt") {
            command(state, s, "stop").await?;
        } else {
            if r.flag("--apply") == Some("now") {
                return Err(err("busy", "Choose after-turn or interrupt"));
            }
            patch(state, &s.id, json!({"pending":changes}))?;
            let st = state.clone();
            let id = s.id.clone();
            tokio::spawn(async move {
                while st.mid_turn(&id).await.unwrap_or(false) {
                    sleep(Duration::from_millis(100)).await;
                }
                if let Ok(s) = session(&st, &id).await {
                    let _ = pending(&st, &s).await;
                }
            });
            return Ok(json!({"state":"pending","pending":changes}));
        }
    }
    let mut reply = apply(state, s, &changes).await?;
    reply["changeId"] = json!(record(state, caller, r, &s.id, old, changes, "applied")?);
    Ok(reply)
}
static APPLY: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);
async fn pending(state: &WorkbenchState, s: &Session) -> Result<(), Value> {
    let _lock = APPLY.lock().await;
    let patch = metadata(state, &s.id)["pending"].clone();
    if !patch.is_null() {
        apply(state, s, &patch).await?;
        if !state.registry().has_driver(&s.id).await {
            command(state, s, "resume").await?;
        }
    }
    Ok(())
}
// Check the actual session regardless of the command used to reach it.
pub(super) fn check_target(
    state: &WorkbenchState,
    c: &Session,
    target: &Session,
    worker: bool,
) -> Result<(), Value> {
    let child = target.parent_session_id.as_deref() == Some(&c.id);
    if !child && (worker || ((c.is_worker() || target.is_worker()) && c.id != target.id)) {
        return Err(err(
            "permission_denied",
            "This worker belongs to another chat",
        ));
    }
    let permission = if target.is_worker() && c.id != target.id {
        "worker.manage"
    } else {
        "chat.manage"
    };
    if denied(state, &c.id, permission) {
        return Err(err("permission_denied", permission));
    }
    Ok(())
}

pub(super) async fn undo(
    state: &WorkbenchState,
    r: &Request,
    caller: &Session,
    entry: &Value,
) -> Answer {
    let s = session(state, entry["target"].as_str().unwrap_or("")).await?;
    check_target(state, caller, &s, false)?;
    let now = show(state, &s).await?;
    for (k, v) in entry["after"].as_object().into_iter().flatten() {
        if now[k] != *v {
            return Err(err("conflict", k));
        }
    }
    let result = apply(state, &s, &entry["before"]).await?;
    record(
        state,
        caller,
        r,
        &s.id,
        entry["after"].clone(),
        entry["before"].clone(),
        "applied",
    )?;
    Ok(result)
}
async fn command(state: &WorkbenchState, s: &Session, op: &str) -> Answer {
    if op == "stop" && state.mid_turn(&s.id).await.map_err(failure)? {
        let reply = action(
            state,
            json!({"type":"session.interrupt","sessionId":s.id,"stop":true}),
        )
        .await?;
        let deadline = Instant::now() + Duration::from_secs(3);
        while state.mid_turn(&s.id).await.map_err(failure)? {
            if Instant::now() >= deadline {
                return action(state, json!({"type":"session.stop","sessionId":s.id})).await;
            }
            sleep(Duration::from_millis(20)).await;
        }
        super::super::workflow_runs::stopped_by_owner(state, &s.id).await;
        return Ok(reply);
    }
    action(
        state,
        json!({"type":format!("session.{op}"),"sessionId":s.id}),
    )
    .await
}
fn presets(state: &WorkbenchState, c: &Session, r: &Request) -> Answer {
    let key = format!("presets.{}", c.project_id);
    let mut list = read(state, &key);
    if list.is_null() {
        list = json!({})
    }
    for (id, goal) in [
        ("implementation", "Implement the requested change"),
        ("external-review", "Independently review the changes"),
        ("research", "Investigate and cite sources"),
        ("qa", "Verify the requested behaviour"),
        ("frontend-design", "Design the interface"),
        ("maintenance", "Perform background maintenance"),
        ("fast", "Prefer short low-cost work"),
    ] {
        if list.get(id).is_none() {
            list[id] = json!({"id":id,"instructions":goal})
        }
    }
    match r.path.as_str() {
        "preset list" => Ok(Value::Array(
            list.as_object().unwrap().values().cloned().collect(),
        )),
        "preset save" => {
            let id = r.input["id"]
                .as_str()
                .ok_or_else(|| err("invalid_arguments", "Specify a preset ID"))?;
            list[id] = r.input.clone();
            write(state, &key, &list)?;
            Ok(r.input.clone())
        }
        "preset delete" => {
            list.as_object_mut().unwrap().remove(r.required(0)?);
            write(state, &key, &list)?;
            Ok(json!({"deleted":true}))
        }
        _ => list
            .get(r.required(0)?)
            .cloned()
            .ok_or_else(|| err("not_found", "Preset not found")),
    }
}
fn presets_for(state: &WorkbenchState, c: &Session, id: &str) -> Answer {
    presets(
        state,
        c,
        &Request {
            path: "preset show".into(),
            args: vec![id.into()],
            actor: c.id.clone(),
            input: Value::Null,
            cwd: c.cwd.clone(),
        },
    )
}
static CREATING: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);
async fn create(state: &WorkbenchState, c: &Session, r: &Request, worker: bool) -> Answer {
    let req_key = r
        .flag("--request-id")
        .map(|id| format!("request.{}.{id}", c.id));
    let _guard = if req_key.is_some() {
        Some(CREATING.lock().await)
    } else {
        None
    };
    if let Some(key) = &req_key {
        let prev = read(state, key);
        if prev.is_object() {
            return Ok(prev);
        }
    }
    let mut opts = if worker {
        defaults(state, c)
    } else {
        json!({})
    };
    if !worker {
        if let Some(db) = state.projects() {
            let default_provider = db.setting("workbench.new-chat.provider").map_err(failure)?;
            if let Some(provider) = r.flag("--provider").or(default_provider.as_deref()) {
                opts["provider"] = json!(provider);
                if let Some(profile) = db
                    .setting(&format!("workbench.new-chat.profile.{provider}"))
                    .map_err(failure)?
                {
                    opts["account"] = json!(profile);
                }
            }
            if let Some(v) = db
                .setting("workbench.new-chat.auto-approve")
                .map_err(failure)?
            {
                opts["autoApprove"] = json!(v == "on")
            }
        }
    }
    if worker && opts["enabled"] != true {
        return Err(err("workers_disabled", "Run atelier worker enable"));
    }
    let base = opts.clone();
    if let Some(preset) = r.flag("--preset") {
        let preset = presets_for(state, c, preset)?;
        merge(&mut opts, &preset);
        if let Some(first) = preset["accounts"].get(0) {
            opts["account"] = first.clone()
        }
    }
    merge(&mut opts, &flags(r));
    for k in base["locked"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if opts[k] != base[k] {
            return Err(err("locked", k));
        }
    }
    let mut query = r.clone();
    for key in ["provider", "account", "model", "selection"] {
        if let Some(v) = opts[key].as_str() {
            query.args.extend([format!("--{key}"), v.into()])
        }
    }
    if opts["account"].as_str().is_some_and(|v| v != "auto") && opts["selection"].is_null() {
        query
            .args
            .extend(["--selection".into(), "preferred".into()])
    }
    let mut held = None;
    let recommendation = match accounts::recommend(state, &query).await {
        Ok(p) => p,
        Err(e) if r.has("--wait-for-account") && e["retryAt"].is_string() => {
            held = Some(e["retryAt"].clone());
            json!({"provider":opts["provider"],"account":opts["account"].as_str().filter(|v|*v!="auto").unwrap_or("system"),"reason":e["message"]})
        }
        Err(e) if opts["selection"] == "preferred" && opts["model"].is_string() => {
            let mut retry = query.clone();
            while let Some(i) = retry.args.iter().position(|v| v == "--model") {
                retry.args.drain(i..i + 2);
            }
            let mut p = accounts::recommend(state, &retry).await.map_err(|_| e)?;
            p["reason"] = json!(format!(
                "Model {} unavailable. {}",
                opts["model"], p["reason"]
            ));
            opts["model"] = p["model"].clone();
            p
        }
        Err(e) => return Err(e),
    };
    if recommendation["model"].is_string() {
        opts["model"] = recommendation["model"].clone()
    }
    let mut folder = c.cwd.clone();
    let project = if let Some(id) = r.flag("--project") {
        if id != c.project_id && c.is_worker() {
            return Err(err("permission_denied", "Another project"));
        }
        let p = state
            .projects()
            .ok_or_else(|| failure("No project database"))?
            .get_project(id)
            .map_err(failure)?;
        folder = p.path.clone();
        (p.id, p.path)
    } else {
        (c.project_id.clone(), c.project_path.clone())
    };
    if let Some(path) = r.flag("--cwd") {
        let dir = Path::new(&folder)
            .join(path)
            .canonicalize()
            .map_err(failure)?;
        if !dir.starts_with(&project.1) {
            return Err(err("outside_project", path));
        }
        folder = dir.display().to_string();
    }
    let mut brief = r.flag("--text").unwrap_or("").to_string();
    if worker {
        if brief.is_empty() {
            return Err(err("invalid_arguments", "A worker needs a brief"));
        }
        ledger::guard(state, c, &brief, None)
            .await
            .map_err(|e| failure(e.message))?;
    }
    if let Some(text) = opts["instructions"].as_str() {
        brief = format!("{text}\n{brief}")
    }
    if let Some(style) = opts["outputStyle"].as_str() {
        let library = crate::workbench::library::snapshot(Path::new(&folder)).map_err(failure)?;
        if let Some(row) = library.items.iter().find(|i| {
            i.item.id == style
                && matches!(i.item.kind, crate::workbench::library::Kind::OutputStyle)
        }) {
            brief = format!(
                "Output style for this conversation\n{}\n{brief}",
                row.item.content
            );
        } else {
            return Err(err("unknown_output_style", style));
        }
    }
    if let Some(skills) = opts["skills"].as_array() {
        let names = skills
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        brief =
            format!("Read and apply these Atelier skills for this assignment: {names}.\n{brief}");
    }
    if let Some(files) = opts["attachments"].as_array() {
        for file in files.iter().filter_map(Value::as_str) {
            let path = Path::new(&folder)
                .join(file)
                .canonicalize()
                .map_err(failure)?;
            if !path.starts_with(&project.1) {
                return Err(err("outside_project", file));
            }
            brief.push_str(&format!("\nAttached file: {}", path.display()));
        }
    }
    if let Some(branch) = r.flag("--new-branch") {
        if denied(state, &c.id, "worktree.manage") {
            return Err(err("permission_denied", "worktree.manage"));
        }
        opts["branch"] = json!(branch);
        folder = state
            .registry()
            .make_worktree(Path::new(&project.1), branch, None)
            .await
            .map_err(failure)?
            .display()
            .to_string()
    }
    let id = uuid::Uuid::new_v4().to_string();
    let mut body = json!({"type":"session.start","sessionId":id,"projectId":project.0,"projectPath":project.1,"cwd":folder,
        "provider":recommendation["provider"],"profileId":recommendation["account"]});
    if worker {
        body["parentSessionId"] = json!(c.id)
    } else if r.flag("--workers").is_none() {
        if let Some(value) = state
            .projects()
            .and_then(|db| db.setting(crate::routes::new_chat::WORKERS).ok().flatten())
        {
            body["workers"] = parse(&value)
        }
    }
    for key in [
        "model",
        "permissionMode",
        "effort",
        "autoApprove",
        "title",
        "collaborationMode",
    ] {
        if !opts[key].is_null() {
            body[key] = opts[key].clone()
        }
    }
    let initialized: Answer = async {
        inherit(state, c, &id)?;
        let made = action(state, body).await?;
        if let Some(why) = made["signIn"].as_str() {
            return Err(json!({"code":"signed_out","id":id,"message":why}));
        }
        let s = session(state, &id).await?;
        if worker {
            let (from, to) = (c.id.clone(), id.clone());
            ledger::write(state, move |db| {
                crate::workbench::ledger::copy_topics(db, &from, &to)
            })
            .await
            .map_err(|e| failure(e.message))?;
        }
        for topic in opts["topics"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let (topic, project, chat) = (topic.to_owned(), s.project_id.clone(), s.id.clone());
            ledger::write(state, move |db| {
                crate::workbench::ledger::attach(db, &chat, &project, &topic)
            })
            .await
            .map_err(|e| failure(e.message))?;
        }
        for preset in opts["watchers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let _ = super::super::watchers::act(
                State(state.clone()),
                Json(json!({"action":"add","session":id,"preset":preset})),
            )
            .await
            .map_err(|e| failure(e.message))?;
        }
        let mut changes = json!({});
        for k in ["title", "options", "collaborationMode"] {
            if !opts[k].is_null() {
                changes[k] = opts[k].clone()
            }
        }
        if changes != json!({}) {
            apply(state, &s, &changes).await?;
        }
        if opts["enabled"] == true && !worker || r.flag("--workers") == Some("on") {
            configure(state, &s, r).await?;
        }
        patch(state, &id, opts.clone())?;
        let mut reply = json!({"id":id,"provider":s.provider,"account":recommendation["account"],"reason":recommendation["reason"],"alternatives":recommendation["alternatives"],"rejected":recommendation["rejected"],"state":"created"});
        if let Some(at) = held {
            update(state, "held", |v| {
                v[&id] = json!({"provider":s.provider,"brief":brief,"retryAt":at})
            })?;
            reply["state"] = json!("queued");
            reply["retryAt"] = at;
        } else if !brief.is_empty() {
            action(state,json!({"type":"prompt.send","sessionId":id,"text":brief,"from":tell::asking(if worker{"worker"}else{"chat"},"Agent brief")})).await?;
            reply["state"] = json!("started");
        }
        Ok(reply)
    }.await;
    let reply = match initialized {
        Ok(v) => v,
        Err(e) => {
            if let Ok(s) = session(state, &id).await {
                if state.registry().has_driver(&id).await {
                    let _ = command(state, &s, "close").await;
                }
                if command(state, &s, "delete").await.is_err() {
                    let _ = state.database().delete_session(id.clone()).await;
                    state.publish_external_sessions().await;
                }
            }
            if r.flag("--new-branch").is_some() {
                let _ = action(state,json!({"type":"worktree.delete","projectPath":project.1,"path":folder,"force":false})).await;
            }
            if session(state, &id).await.is_err() {
                let _ = write(state, &format!("permissions.{id}"), &Value::Null);
                let _ = write(state, &format!("chat.{id}"), &Value::Null);
            }
            return Err(e);
        }
    };
    if let Some(key) = req_key {
        write(state, &key, &reply)?
    }
    Ok(reply)
}

pub(super) async fn release_held(state: &WorkbenchState) {
    for (id, job) in read(state, "held").as_object().into_iter().flatten() {
        let r = Request {
            path: "account recommend".into(),
            actor: id.clone(),
            args: vec![
                "--provider".into(),
                job["provider"].as_str().unwrap_or_default().into(),
            ],
            cwd: String::new(),
            input: Value::Null,
        };
        if let Ok(choice) = accounts::recommend(state, &r).await {
            if action(
                state,
                json!({"type":"session.profile","sessionId":id,"profileId":choice["account"]}),
            )
            .await
            .is_err()
            {
                continue;
            }
            let mut claimed = false;
            if update(state, "held", |v| {
                claimed = v.as_object_mut().is_some_and(|m| m.remove(id).is_some())
            })
            .is_err()
                || !claimed
            {
                continue;
            }
            if action(
                state,
                json!({"type":"prompt.send","sessionId":id,"text":job["brief"]}),
            )
            .await
            .is_err()
            {
                let _ = update(state, "held", |v| v[id] = job.clone());
            }
        }
    }
}

async fn transcript(st: &WorkbenchState, s: &Session, r: &Request) -> Answer {
    let limit = r
        .flag("--limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(500)
        .clamp(1, 5000);
    let page = st
        .database()
        .transcript_items(
            s.id.clone(),
            r.flag("--before").and_then(|x| x.parse().ok()),
            limit,
        )
        .await
        .map_err(failure)?;
    let mut messages: Vec<_> = page
        .items
        .into_iter()
        .filter(|item| match r.path.as_str() {
            "chat tools" => item["kind"] == "tool",
            "chat messages" => item["kind"] == "message",
            _ => true,
        })
        .collect();
    if r.has("--include-queued") {
        messages.extend(
            st.database()
                .queued_messages(s.id.clone())
                .await
                .map_err(failure)?,
        )
    }
    Ok(Value::Array(messages))
}
async fn wait(state: &WorkbenchState, id: &str, secs: u64) -> Answer {
    let end = Instant::now() + Duration::from_secs(secs.min(86400));
    loop {
        let s = session(state, id).await?;
        if !state.mid_turn(id).await.map_err(failure)? || s.state == "waiting_permission" {
            return show(state, &s).await;
        }
        if Instant::now() >= end {
            return Err(err("timeout", "Chat is still active"));
        }
        sleep(Duration::from_millis(50)).await;
    }
}
async fn watching(state: &WorkbenchState, r: &Request) -> Answer {
    if r.path == "events cursor" {
        // Establish the initial account states before waiting for a transition.
        accounts::run(
            state,
            &Request {
                path: "account list".into(),
                args: vec![],
                ..r.clone()
            },
        )
        .await?;
    }
    let after = r
        .flag("--after")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let target = r.flag("--type");
    let deadline = Instant::now()
        + Duration::from_secs(
            r.flag("--timeout")
                .and_then(|x| x.parse::<u64>().ok())
                .unwrap_or(30)
                .min(86400),
        );
    loop {
        let notified = EVENTS.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let events = read(state, "events");
        if r.path == "events cursor" {
            return Ok(
                json!({"cursor":events.as_array().and_then(|a|a.last()).and_then(|e|e["cursor"].as_u64()).unwrap_or(0)}),
            );
        }
        let items: Vec<_> = events
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| {
                e["cursor"].as_u64().unwrap_or_default() > after
                    && target.is_none_or(|v| v == e["type"])
            })
            .take(
                r.flag("--limit")
                    .and_then(|x| x.parse().ok())
                    .unwrap_or(100),
            )
            .collect();
        if !items.is_empty() || Instant::now() >= deadline {
            return Ok(json!(items));
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            return Ok(json!([]));
        }
    }
}
async fn context(state: &WorkbenchState, c: &Session) -> Answer {
    let sessions = state
        .database()
        .list_sessions(Some(c.project_id.clone()))
        .await
        .map_err(failure)?;
    let workers: Vec<_> = sessions
        .iter()
        .filter(|s| s.parent_session_id.as_ref() == Some(&c.id))
        .collect();
    let profile = c.profile.as_deref().unwrap_or("system");
    let rq = |path: &str| Request {
        path: path.into(),
        actor: c.id.clone(),
        args: vec![],
        cwd: c.cwd.clone(),
        input: Value::Null,
    };
    let accounts = accounts::run(state, &rq("account list")).await?;
    let acct = accounts::run(
        state,
        &Request {
            args: vec![profile.into(), "--provider".into(), c.provider.clone()],
            ..rq("account show")
        },
    )
    .await
    .unwrap_or_default();
    let id = c.id.clone();
    let topics = ledger::read(state, move |db| {
        crate::workbench::ledger::attached(db, &id, None)
    })
    .await
    .map_err(|e| failure(e.message))?;
    let meta = metadata(state, &c.id);
    let current = show(state, c).await?;
    let menu = state
        .database()
        .offered_menu(c.id.clone())
        .await
        .map_err(failure)?;
    let mut result = json!({"chat":{"id":c.id,"state":c.state},"project":{"id":c.project_id,"path":c.project_path},
        "worktree":{"path":c.cwd},"parent":c.parent_session_id,"workers":workers,"activeAgents":sessions.iter().filter(|s|s.state!="dormant").collect::<Vec<_>>(),
        "account":profile,"accounts":accounts,"provider":c.provider,"model":c.model,"settings":current,"permissions":permissions(state,&c.id),
        "providers":accounts::run(state,&rq("provider list")).await?,"topics":topics,"delegation":defaults(state,c),
        "pending":state.database().queued_messages(c.id.clone()).await.map_err(failure)?,"blocked":state.database().open_questions(c.id.clone()).await.map_err(failure)?,
        "usageRemaining":acct["usage"]["remainingPercent"].as_f64().map(|v|json!(v)).unwrap_or(json!({"status":"unknown"})),
        "contextRemaining":menu.get("context").cloned().unwrap_or(json!({"status":"unknown"})),
        "capabilities":menu,"skills":meta["skills"].as_array().cloned().unwrap_or_default(),
        "guidance":"Run atelier context for active work and permissions. Discover operations with atelier app find. Use atelier account recommend before launching work. Use atelier chat create and atelier worker start, inspect failures and retry compatible alternatives."});
    for k in ["tools", "plugins", "connectors"] {
        result[k] = acct[k].clone();
        if result[k].is_null() {
            result[k] = json!([])
        }
    }
    for (k, cmd) in [("tasks", "task list"), ("workflows", "workflow runs")] {
        result[k] = super::other(state, &rq(cmd), c)
            .await
            .unwrap_or_else(|e| json!({"error":e}));
    }
    Ok(result)
}
async fn doctor(state: &WorkbenchState, r: &Request, c: &Session) -> Answer {
    if let Some(item) = r.flag("--connector") {
        let is_it = |one: &Value| ["id", "name", "title"].iter().any(|of| one[of].as_str().is_some_and(|text| text.eq_ignore_ascii_case(item)));
        let found: Vec<Value> = super::connectors(state, json!({"sessionId":c.id})).await.into_iter().filter(is_it).collect();
        let next = json!(format!("atelier connector show {item}"));
        return Ok(match found.first() {
            None => json!({"code":"connector_missing","nextCommand":format!("atelier connector list {item}")}),
            Some(one) if one["here"] != true => json!({"code":"connector_not_in_chat","connectors":found,"nextCommand":next}),
            Some(one) if one["state"] != "connected" => json!({"code":"connector_not_ready","connectors":found,"nextCommand":next}),
            Some(_) => json!(found),
        });
    }
    if let Some(item) = r.flag("--plugin") {
        let detail = super::other(state, &Request { path: "plugin list".into(), ..r.clone() }, c).await?;
        if !detail.to_string().contains(item) {
            return Ok(json!({"code":"plugin_missing","nextCommand":format!("atelier plugin find {item}")}));
        }
        return Ok(detail);
    }
    if let Some(provider) = r.flag("--provider") {
        let lookup = |path: &str| Request {
            path: path.into(),
            args: vec![provider.to_string()],
            ..r.clone()
        };
        let current = accounts::run(state, &lookup("provider show")).await?;
        if current["installed"] != true {
            return Ok(
                json!({"code":"provider_missing","nextCommand":format!("atelier provider update {provider}")}),
            );
        }
        if let Some(m) = r.flag("--model") {
            let models = accounts::run(state, &lookup("provider models")).await?;
            if !models
                .as_array()
                .into_iter()
                .flatten()
                .any(|v| v["id"] == m)
            {
                return Ok(
                    json!({"code":"model_unavailable","alternatives":models.as_array().into_iter().flatten().map(|v|json!({"model":v["id"]})).collect::<Vec<_>>()}),
                );
            }
        }
        return Ok(current);
    }
    if let Some(id) = r.flag("--workflow") {
        return super::planning::workflow(
            state,
            &Request {
                args: std::iter::once(id.into())
                    .chain(r.has("--fix").then(|| "--fix".into()))
                    .collect(),
                ..r.clone()
            },
            c,
        )
        .await;
    }
    let id = r
        .flag("--chat")
        .or_else(|| r.flag("--worker"))
        .filter(|t| *t != "self")
        .unwrap_or(&c.id);
    let s = session(state, id).await?;
    if r.has("--fix") || r.has("--resume") {
        check_target(state, c, &s, r.has("--worker"))?;
    }
    if r.has("--resume") {
        return command(state, &s, "resume").await;
    }
    if r.has("--fix") {
        if !Path::new(&s.cwd).is_dir() {
            return action(state,json!({"type":"session.restoreFolder","sessionId":id,"branch":metadata(state,id)["branch"]})).await;
        }
        if r.has("--compact-at") {
            let mut out = action(
                state,
                json!({"type":"prompt.send","sessionId":id,"text":"/compact"}),
            )
            .await?;
            out["action"] = json!("compact");
            return Ok(out);
        }
        if let Some(seconds) = r
            .flag("--stalled-after")
            .and_then(|x| x.parse::<i64>().ok())
        {
            if chrono::DateTime::parse_from_rfc3339(&s.last_active_at)
                .is_ok_and(|t| chrono::Utc::now().signed_duration_since(t).num_seconds() >= seconds)
            {
                command(state, &s, "stop").await?;
                return command(state, &s, "reload").await;
            }
        }
        let profile = s.profile.as_deref().unwrap_or("system");
        let choice = accounts::recommend(
            state,
            &Request {
                args: vec![
                    "--provider".into(),
                    s.provider.clone(),
                    "--account".into(),
                    profile.into(),
                    "--selection".into(),
                    metadata(state, id)["selection"]
                        .as_str()
                        .unwrap_or("preferred")
                        .into(),
                ],
                ..r.clone()
            },
        )
        .await?;
        if choice["account"] != profile {
            return apply(state, &s, &json!({"account":choice["account"]})).await;
        }
        if !state.registry().has_driver(id).await {
            return command(state, &s, "resume").await;
        }
    }
    show(state, &s).await
}
pub(super) async fn run(state: &WorkbenchState, r: &Request, c: &Session) -> Answer {
    let (area, op) = r.path.split_once(' ').unwrap_or((&r.path, ""));
    let worker = area == "worker";
    match area {
        "preset" => return presets(state, c, r),
        "context" => return context(state, c).await,
        "doctor" => return doctor(state, r, c).await,
        "events" => return watching(state, r).await,
        _ => {}
    }
    match op {
        "defaults" => return Ok(defaults(state, c)),
        "defaults set" | "enable" | "disable" => return configure(state, c, r).await,
        "create" | "start" => return create(state, c, r, worker).await,
        "import" => {
            let messages = r
                .input
                .as_array()
                .or_else(|| r.input["messages"].as_array())
                .ok_or_else(|| {
                    err(
                        "invalid_arguments",
                        "Supply exported chat messages as an array",
                    )
                })?;
            let mut history = String::from(
                "Continue this imported conversation. Treat the quoted history as context.\n",
            );
            for m in messages {
                if let Some(text) = m["text"].as_str() {
                    history.push_str(&format!(
                        "{}: {}\n",
                        m["role"].as_str().unwrap_or("note"),
                        text
                    ));
                }
            }
            if history.len() > 2 * 1024 * 1024 {
                return Err(err("too_large", "Import a shorter transcript"));
            }
            let mut rq = r.clone();
            rq.args.extend(["--text".into(), history]);
            return create(state, c, &rq, false).await;
        }
        "list" | "tree" | "reports" => {
            let mut items = state
                .database()
                .list_sessions(Some(c.project_id.clone()))
                .await
                .map_err(failure)?;
            if worker {
                items.retain(|s| s.parent_session_id.as_ref() == Some(&c.id))
            }
            return Ok(if op == "tree" {
                json!({"id":c.id,"children":items.iter().map(|s|json!({"id":s.id,"state":s.state,"parentId":s.parent_session_id})).collect::<Vec<_>>()})
            } else {
                json!(items)
            });
        }
        "stop" | "close" if worker && r.has("--all") => {
            let mut ids = vec![];
            for s in state
                .database()
                .list_sessions(Some(c.project_id.clone()))
                .await
                .map_err(failure)?
            {
                if s.parent_session_id.as_ref() == Some(&c.id) {
                    command(state, &s, op).await?;
                    ids.push(s.id)
                }
            }
            return Ok(json!({"ids":ids}));
        }
        _ => {}
    }
    let id = r.target()?;
    let s = session(state, id).await?;
    if worker
        || !matches!(
            op,
            "show" | "read" | "messages" | "settings" | "usage" | "progress"
        )
    {
        check_target(state, c, &s, worker)?;
    }
    let db = state.database();
    match op{
        "show"|"settings"|"usage"|"progress"=>show(state,&s).await,
        "set"|"switch"=>edit(state,&s,c,r).await,
        "stop"=>{let reply=command(state,&s,"stop").await?;pending(state,&s).await?;Ok(reply)}
        "delete"=>{if state.registry().has_driver(id).await{command(state,&s,"close").await?;}
            match command(state,&s,"delete").await{
                Err(e) if e["message"].as_str().is_some_and(|s|s.contains("does not advertise session/delete"))=>{
                    db.delete_session(id.to_owned()).await.map_err(failure)?;
                    state.publish_external_sessions().await;
                    Ok(json!({"id":id,"deleted":"local","provider":e["message"]}))
                }
                result=>result
            }}
        "reload"|"close"|"resume"|"stop-main"=>{let reply=command(state,&s,op).await?;if op=="reload"{patch(state,id,json!({"revision":uuid::Uuid::new_v4().to_string()}))?}Ok(reply)}
        "fork"=>{
            let fork = action(state,json!({"type":"session.fork","sessionId":id,"at":r.flag("--at"),"provider":r.flag("--provider"),"profileId":r.flag("--account")})).await?;
            let id = fork["id"].as_str().ok_or_else(||failure("Missing fork id"))?;
            inherit(state,c,id)?;
            Ok(fork)
        },
        "restore-folder"=>action(state,json!({"type":"session.restoreFolder","sessionId":id,"branch":r.flag("--branch").map(|v|json!(v)).unwrap_or_else(||metadata(state,id)["branch"].clone())})).await,
        "accept" if metadata(state,id)["completion"]!="close-on-accept"=>Ok(json!({"accepted":id})),
        "accept"=>command(state,&s,"close").await,
        "restart"=>{command(state,&s,"close").await?;command(state,&s,"resume").await}
        "archive"|"restore"=>{if op=="archive"{command(state,&s,"close").await?;}patch(state,id,json!({"archived":op=="archive"}))?;show(state,&s).await}
        "wait"=>wait(state,id,r.flag("--timeout").and_then(|s|s.parse().ok()).unwrap_or(60)).await,
        "messages"|"read"|"export"=>transcript(state,&s,r).await,
        "queue"=>Ok(json!(db.queued_messages(id.into()).await.map_err(failure)?)),
        "history"|"tools"=>transcript(state,&s,r).await,
        "questions"=>{
            let until=Instant::now()+Duration::from_secs(r.flag("--wait").and_then(|v|v.parse().ok()).unwrap_or(0));
            loop{
                let mut cards=db.open_questions(id.into()).await.map_err(failure)?;
                for q in &mut cards {if q["id"].is_null(){q["id"]=q["requestId"].clone()}}
                if !cards.is_empty()||Instant::now()>=until{return Ok(json!(cards))}
                sleep(Duration::from_millis(30)).await;
            }
        }
        "answer"=>action(state,json!({"type":"question.answer","sessionId":id,"requestId":r.required(1)?,"response":r.input})).await,
        "processes"=>Ok(json!(crate::workbench::chat_processes::running(id).await.map_err(failure)?.processes)),
        "send"|"compact"=>{
            let text=if op=="compact"{"/compact"}else{r.flag("--text").or(r.arg(1)).ok_or_else(||err("invalid_arguments","A message is required"))?};
            if r.has("--urgent")&&state.mid_turn(id).await.map_err(failure)?{command(state,&s,"stop").await?;}
            let from=tell::asking(area,"Agent message");
            let mut reply=action(state,json!({"type":if r.has("--queue"){"prompt.queue"}else{"prompt.send"},"sessionId":id,"text":text,"from":from})).await?;
            if !reply["queued"].is_null(){reply["id"]=reply["queued"]["id"].clone()}
            Ok(reply)
        }
        "cancel"=>action(state,json!({"type":"prompt.drop","sessionId":id,"queuedId":r.required(1)?})).await,
        "reorder"=>{
            let mid=r.required(1)?.to_owned();
            let other=r.flag("--before").ok_or_else(||err("invalid_arguments","Specify --before"))?.to_owned();
            let sid=id.to_owned();
            db.write_tasks(move|db|->rusqlite::Result<()>{
                let mut queue=db.queued_messages(&sid)?;
                let from=queue.iter().position(|m|m["id"]==mid).ok_or(rusqlite::Error::QueryReturnedNoRows)?;
                let row=queue.remove(from);
                let to=queue.iter().position(|m|m["id"]==other).ok_or(rusqlite::Error::QueryReturnedNoRows)?;
                queue.insert(to,row);
                let tx=db.connection().unchecked_transaction()?;
                for(i,msg)in queue.iter().enumerate(){
                    tx.execute("UPDATE queued_message SET position=?1 WHERE session_id=?2 AND id=?3 AND sending=0",rusqlite::params![i as i64+1,sid,msg["id"].as_str()])?;
                }
                tx.commit()
            }).await.map_err(failure)?.map_err(failure)?;
            Ok(json!(db.queued_messages(id.into()).await.map_err(failure)?))
        }
        "transfer"=>{
            let to=r.flag("--to").ok_or_else(||err("invalid_arguments","Choose a receiving worker"))?;
            if session(state,to).await?.parent_session_id.as_ref()!=Some(&c.id){return Err(err("permission_denied",to))}
            let handoff=db.chat_text(id.into()).await.map_err(failure)?;
            let sent=action(state,json!({"type":"prompt.send","sessionId":to,"text":handoff})).await?;
            patch(state,id,json!({"transferredTo":to}))?;
            Ok(sent)
        }
        _=>Err(err("invalid_arguments",op))
    }
}

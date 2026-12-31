//! CLI operations share the workbench registry. Never export provider credentials.
use super::WorkbenchState;
use crate::workbench::store::Session;
use axum::{extract::State, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::LazyLock;

mod accounts;
mod chats;
pub(crate) mod devices;
mod reviews;
mod settings;
mod workspace;

type Answer = Result<Value, Value>;
fn err(code: &str, msg: impl ToString) -> Value {
    json!({"code":code,"message":msg.to_string(),"nextCommand":"atelier doctor"})
}
fn failure(e: impl ToString) -> Value {
    err("operation_failed", e)
}
#[derive(Clone, Deserialize)]
pub(crate) struct Request {
    pub path: String,
    pub args: Vec<String>,
    pub actor: String,
    pub cwd: String,
    pub input: Value,
}
impl Request {
    fn flag(&self, key: &str) -> Option<&str> {
        self.args
            .windows(2)
            .find(|pair| pair[0] == key)
            .map(|pair| pair[1].as_str())
    }
    fn has(&self, key: &str) -> bool {
        self.args.iter().any(|a| a == key)
    }
    fn arg(&self, n: usize) -> Option<&str> {
        let mut words = self.args.iter();
        let mut idx = 0;
        while let Some(w) = words.next() {
            if w.starts_with("--") {
                if !matches!(
                    w.as_str(),
                    "--all"
                        | "--dry-run"
                        | "--refresh"
                        | "--startup"
                        | "--available"
                        | "--queue"
                        | "--urgent"
                        | "--settings"
                        | "--fix"
                        | "--close-on-accept"
                        | "--wait-for-account"
                        | "--include-queued"
                        | "--retry-conflicts"
                        | "--resume"
                        | "--require-paid"
                ) {
                    words.next();
                }
            } else {
                if n == idx {
                    return Some(w);
                }
                idx += 1;
            }
        }
        None
    }
    fn required(&self, n: usize) -> Result<&str, Value> {
        self.arg(n).ok_or_else(|| {
            err(
                "invalid_arguments",
                format!("Run atelier {} --help", self.path),
            )
        })
    }
    fn target(&self) -> Result<&str, Value> {
        Ok(match self.required(0)? {
            "self" => &self.actor,
            id => id,
        })
    }
    fn option(&self, k: &str) -> Option<Value> {
        self.flag(k).map(parse)
    }
}
fn parse(v: &str) -> Value {
    serde_json::from_str(v).unwrap_or_else(|_| json!(v))
}
async fn action(state: &WorkbenchState, body: Value) -> Answer {
    super::owner_command(state, serde_json::from_value(body).map_err(failure)?)
        .await
        .map_err(failure)
}
async fn session(state: &WorkbenchState, id: &str) -> Result<Session, Value> {
    state
        .database()
        .get_session(id.into())
        .await
        .map_err(failure)?
        .ok_or_else(|| err("not_found", format!("Chat {id} not found")))
}
fn read(state: &WorkbenchState, key: &str) -> Value {
    state
        .projects()
        .and_then(|p| p.setting(&format!("agent.{key}")).ok().flatten())
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or(Value::Null)
}
fn write(state: &WorkbenchState, key: &str, value: &Value) -> Result<(), Value> {
    state
        .projects()
        .ok_or_else(|| failure("Project database unavailable"))?
        .set_setting(
            &format!("agent.{key}"),
            (!value.is_null()).then(|| value.to_string()).as_deref(),
        )
        .map_err(failure)
}
static LOCK: LazyLock<std::sync::Mutex<()>> = LazyLock::new(Default::default);
fn update(state: &WorkbenchState, key: &str, f: impl FnOnce(&mut Value)) -> Result<(), Value> {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut v = read(state, key);
    f(&mut v);
    write(state, key, &v)
}
static EVENTS: tokio::sync::Notify = tokio::sync::Notify::const_new();
pub(super) fn event(
    state: &WorkbenchState,
    kind: &str,
    target: &str,
    changes: Value,
) -> Result<(), Value> {
    update(state, "events", |events| {
        if !events.is_array() {
            *events = json!([])
        }
        let list = events.as_array_mut().unwrap();
        let cursor = list.last().and_then(|e| e["cursor"].as_u64()).unwrap_or(0) + 1;
        list.push(json!({"type":kind,"target":target,"cursor":cursor,"changes":changes,"stage":changes["stage"],"error":changes["error"],"at":chrono::Utc::now()}));
        if list.len() > 1000 {
            list.drain(..100);
        }
    })?;
    EVENTS.notify_waiters();
    Ok(())
}
fn record(
    state: &WorkbenchState,
    caller: &Session,
    r: &Request,
    target: &str,
    before: Value,
    after: Value,
    status: &str,
) -> Result<String, Value> {
    let id = uuid::Uuid::new_v4().to_string();
    let entry = json!({"id":id,"actor":caller.id,"project":caller.project_id,"action":r.path.replace(' ',"."),
        "target":target,"at":chrono::Utc::now(),"before":before,"after":after,"status":status,
        "reversible":status=="applied" && !before.is_null(),"undoOf":if r.path=="undo"{r.arg(0)}else{None}});
    update(state, "history", |items| {
        if !items.is_array() {
            *items = json!([])
        }
        let list = items.as_array_mut().unwrap();
        list.insert(0, entry);
        list.truncate(1000);
    })?;
    Ok(id)
}
fn permissions(state: &WorkbenchState, id: &str) -> Value {
    let mut v = read(state, &format!("permissions.{id}"));
    if v.is_null() {
        v = json!({"denied":[]})
    }
    let allowed: Vec<_> = [
        "chat.manage",
        "worker.manage",
        "account.manage",
        "settings.global",
        "settings.project",
        "plugin.install",
        "file.write",
        "file.read",
        "worktree.manage",
        "system.manage",
        "task.decide",
        "workflow.decide",
        "permissions.manage",
        "device.drafts",
        "usage.paid",
        "project.manage",
    ]
    .into_iter()
    .filter(|p| {
        !v["denied"]
            .as_array()
            .is_some_and(|a| a.iter().any(|s| s == p))
    })
    .collect();
    v["allowed"] = json!(allowed);
    v
}
pub(super) fn inherit(state: &WorkbenchState, caller: &Session, id: &str) -> Result<(), Value> {
    let policy = permissions(state, &caller.id);
    if policy["denied"].as_array().is_some_and(|a| !a.is_empty()) {
        write(state, &format!("permissions.{id}"), &policy)?;
    }
    Ok(())
}
fn denied(state: &WorkbenchState, id: &str, permission: &str) -> bool {
    permissions(state, id)["denied"]
        .as_array()
        .is_some_and(|a| a.iter().any(|s| s == permission))
}
async fn authorize(state: &WorkbenchState, r: &Request) -> Result<Session, Value> {
    let caller = session(state, &r.actor).await?;
    if caller.is_worker()
        && r.has("--project")
        && r.flag("--project") != Some(caller.project_id.as_str())
    {
        return Err(err("permission_denied", "Worker project scope"));
    }
    let cmd = r.path.as_str();
    let area = cmd.split(' ').next().unwrap_or_default();
    let permission = match area {
        "library" if r.flag("--scope") == Some("project") => "settings.project",
        "settings" if r.has("--project") || r.flag("--scope") == Some("project") => {
            "settings.project"
        }
        "settings" if r.has("--account") => "account.manage",
        "settings" if r.has("--worker") => "worker.manage",
        "settings" if r.has("--chat") => "chat.manage",
        _ => crate::commands::permission(cmd),
    };
    let denied_permission = std::iter::once(permission)
        .chain(crate::commands::extra_permissions(cmd).iter().copied())
        .find(|key| denied(state, &r.actor, key));
    if let Some(permission) = denied_permission.filter(|_| cmd != "permissions show") {
        record(
            state,
            &caller,
            r,
            r.arg(0).unwrap_or("self"),
            Value::Null,
            Value::Null,
            "denied",
        )?;
        return Err(err("permission_denied", permission));
    }
    Ok(caller)
}

async fn run(state: &WorkbenchState, r: &Request, authorize_only: bool) -> Answer {
    let caller = authorize(state, r).await?;
    let cmd = r.path.as_str();
    let area = cmd.split(' ').next().unwrap_or_default();
    if authorize_only {
        if matches!(cmd, "chat rename" | "chat send") {
            let target = session(state, r.target()?).await?;
            chats::check_target(state, &caller, &target, false)?;
        }
        return Ok(json!(true));
    }
    if cmd == "permissions show" {
        return Ok(permissions(state, r.target()?));
    }
    if cmd == "permissions set" {
        let target = match r.flag("--chat").unwrap_or("self") {
            "self" => r.actor.as_str(),
            id => id,
        };
        if target != r.actor
            && session(state, target).await?.parent_session_id.as_deref() != Some(&r.actor)
        {
            return Err(err(
                "permission_denied",
                "Only child workers can receive permissions",
            ));
        }
        let mut v = permissions(state, target);
        let mut restricted = v["denied"].as_array().cloned().unwrap_or_default();
        if let Some(values) = r.flag("--deny") {
            for key in values.split(',') {
                if !restricted.contains(&json!(key)) {
                    restricted.push(json!(key))
                }
            }
        }
        if let Some(values) = r.flag("--allow") {
            for key in values.split(',') {
                if target == r.actor
                    || !permissions(state, &r.actor)["allowed"]
                        .as_array()
                        .unwrap()
                        .contains(&json!(key))
                {
                    return Err(err("permission_denied", key));
                }
                restricted.retain(|s| s != key);
            }
        }
        v["denied"] = json!(restricted);
        write(state, &format!("permissions.{target}"), &v)?;
        return Ok(permissions(state, target));
    }
    if cmd == "history" || cmd == "settings history" {
        let records = read(state, "history");
        return Ok(Value::Array(
            records
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| {
                    e["project"] == caller.project_id
                        && r.flag("--chat").is_none_or(|v| e["actor"] == v)
                        && r.flag("--status").is_none_or(|v| e["status"] == v)
                        && (cmd == "history" || e["target"] == r.arg(0).unwrap_or_default())
                })
                .cloned()
                .collect(),
        ));
    }
    if cmd == "undo" || cmd == "settings undo" {
        let history = read(state, "history");
        let id = r.required(0)?;
        let entries = history.as_array().ok_or_else(|| err("not_found", id))?;
        if entries.iter().any(|e| e["undoOf"] == id) {
            return Err(err("already_undone", id));
        }
        let entry = entries
            .iter()
            .find(|e| e["id"] == id && e["project"] == caller.project_id)
            .ok_or_else(|| err("not_found", id))?;
        if entry["action"]
            .as_str()
            .unwrap_or("")
            .starts_with("settings.")
        {
            return settings::undo(state, r, &caller, entry).await;
        }
        return chats::undo(state, r, &caller, entry).await;
    }
    match area {
        "provider" | "account" => accounts::run(state, r).await,
        "chat" | "worker" | "context" | "doctor" | "preset" | "events" => {
            Box::pin(chats::run(state, r, &caller)).await
        }
        "settings" => settings::run(state, r, &caller).await,
        "review" => reviews::run(state, r, &caller).await,
        "device" => devices::run(state, r, &caller).await,
        _ => Box::pin(other(state, r, &caller)).await,
    }
}

fn redact(v: &mut Value) {
    match v {
        Value::Object(map) => {
            for (k, val) in map {
                let key = k.to_ascii_lowercase().replace(['-', '_'], "");
                if [
                    "secret",
                    "apikey",
                    "password",
                    "bearer",
                    "refreshtoken",
                    "accesstoken",
                    "authtoken",
                    "privatetoken",
                    "clientsecret",
                    "credential",
                    "headers",
                    "authorization",
                    "env",
                ]
                .contains(&key.as_str())
                    && !val.is_null()
                {
                    *val = json!("[redacted]")
                } else {
                    redact(val)
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(redact),
        _ => {}
    }
}
#[derive(Deserialize)]
pub(super) struct Invocation {
    #[serde(flatten)]
    request: Request,
    #[serde(default, rename = "authorizeOnly")]
    authorize_only: bool,
}

pub(super) async fn handle(
    State(state): State<WorkbenchState>,
    Json(Invocation {
        request: r,
        authorize_only,
    }): Json<Invocation>,
) -> Json<Value> {
    let mut output = match run(&state, &r, authorize_only).await {
        Ok(value) => json!({"result":value}),
        Err(error) => json!({"error":error}),
    };
    if matches!(
        r.path.split_whitespace().next(),
        Some(
            "connector"
                | "provider"
                | "account"
                | "plugin"
                | "mcp"
                | "settings"
                | "context"
                | "history"
                | "device"
                | "marketplace"
        )
    ) {
        redact(&mut output)
    }
    Json(output)
}
mod planning;
mod resources;
pub(super) fn observe(state: WorkbenchState) {
    let Ok(rt) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let mut rx = state.database().subscribe_all();
    rt.spawn(async move {
        let mut last = std::collections::HashMap::new();
        loop {
            let update = match rx.recv().await {
                Ok(u) => u,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            };
            let id = update.session_id;
            let e = json!(update.event);
            if e["type"] == "ask.question" || e["type"] == "ask.permission" {
                let _ = event(
                    &state,
                    "chat.blocked",
                    &id,
                    json!({"requestId":e["requestId"]}),
                );
                continue;
            }
            if e["type"] != "session.state" {
                continue;
            }
            let Some(now) = e["state"].as_str() else {
                continue;
            };
            let before = last.insert(id.clone(), now.to_string());
            if now == "dormant" {
                last.remove(&id);
            }
            if matches!(
                now,
                "waiting_permission" | "waiting_question" | "waiting_input"
            ) {
                let _ = event(&state, "chat.blocked", &id, json!({"state":now}));
            }
            if !crate::workbench::status::ends_turn(before.as_deref(), now)
                || crate::workbench::status::continues(&update.event)
            {
                continue;
            }
            if let Ok(chat) = session(&state, &id).await {
                let area = if chat.is_worker() { "worker" } else { "chat" };
                let result = if now == "idle" { "completed" } else { now };
                let _ = event(
                    &state,
                    &format!("{area}.{result}"),
                    &id,
                    json!({"state":now}),
                );
            }
        }
    });
}

// A storage measurement spans multiple files, including the live database.
// Reuse a single sample for adjacent description and value queries.
async fn storage_sample() -> Answer {
    use std::time::{Duration, Instant};
    static SAMPLE: tokio::sync::Mutex<Option<(Instant, Value)>> =
        tokio::sync::Mutex::const_new(None);
    let mut cache = SAMPLE.lock().await;
    if let Some((at, v)) = &*cache {
        if at.elapsed() < Duration::from_secs(2) {
            return Ok(v.clone());
        }
    }
    let v = crate::workbench::app_cli::get("/api/storage", &[])
        .await
        .map_err(failure)?;
    *cache = Some((Instant::now(), v.clone()));
    Ok(v)
}

async fn other(state: &WorkbenchState, r: &Request, c: &Session) -> Answer {
    match r.path.split_whitespace().next().unwrap_or_default() {
        "workflow" => planning::workflow(state, r, c).await,
        "library" => planning::guidance(r, c),
        "task" | "grid" => planning::task(state, r, c).await,
        "tool" => planning::topics(state, r, c).await,
        "capabilities" => Ok(
            json!({"commands":crate::commands::json().as_array().into_iter().flatten().filter(|item|item["audience"]=="agent" && item["permissions"].as_array().into_iter().flatten().filter_map(Value::as_str).all(|p|!denied(state,&c.id,p))).collect::<Vec<_>>(),"permissions":permissions(state,&c.id),"tools":state.database().offered_menu(c.id.clone()).await.map_err(failure)?}),
        ),
        "status" => chats::show(state, c).await,
        "connector" | "plugin" | "mcp" | "marketplace" => integration(state, r, c).await,
        "worktree" | "git" | "file" | "editor" | "terminal" | "project" | "search"
        | "dashboard" | "inbox" | "attachment" | "artifact" | "presentation" | "mention" => {
            workspace::run(state, r, c).await
        }
        _ => resources::run(state, r, c).await,
    }
}

async fn integration(state: &WorkbenchState, r: &Request, c: &Session) -> Answer {
    let (group, op) = r
        .path
        .split_once(' ')
        .ok_or_else(|| err("invalid_arguments", &r.path))?;
    let provider = r.flag("--provider").unwrap_or(&c.provider);
    let account = r
        .flag("--account")
        .or(c.profile.as_deref())
        .unwrap_or("system");
    let server = matches!(group, "connector" | "mcp");
    let kind = match (group, op) {
        ("marketplace", "add" | "remove") => format!("marketplace.{op}"),
        (_, "list" | "find" | "show" | "tools") => if server {
            "mcp.list"
        } else {
            "extensions.list"
        }
        .to_owned(),
        (_, "enable" | "disable") => {
            format!("{}.set-enabled", if server { "mcp" } else { "plugin" })
        }
        (_, "cancel") => "mcp.login.cancel".into(),
        (_, "reconnect") => "mcp.login".into(),
        (_, "configure") => if server {
            "mcp.add"
        } else {
            "provider-settings.write"
        }
        .to_owned(),
        _ => format!("{}.{op}", if server { "mcp" } else { "plugin" }),
    };
    let mut body = r.input.clone();
    if body.is_null() {
        body = json!({})
    }
    if !body.is_object() {
        return Err(err(
            "invalid_arguments",
            "Specify an object with --data or --input",
        ));
    }
    body["type"] = json!(kind);
    body["provider"] = json!(provider);
    body["profileId"] = json!(account);
    body["scope"] = json!(if r.has("--project") {
        "project"
    } else {
        "account"
    });
    if r.has("--project") {
        body["projectPath"] = json!(c.project_path)
    }
    if let Some(source) = r
        .flag("--source")
        .or_else(|| (group == "marketplace").then(|| r.arg(0)).flatten())
    {
        body["source"] = json!(source)
    }
    if let Some(id) = r.arg(0) {
        body["id"] = json!(id);
        body["name"] = json!(id)
    }
    if matches!(op, "enable" | "disable") {
        body["enabled"] = json!(op == "enable")
    }
    if op == "configure" && !server {
        body["layer"] = json!(r
            .flag("--layer")
            .ok_or_else(|| err("invalid_arguments", "Specify --layer"))?);
        body["patch"] = r.input.clone();
    }
    let mut data = action(state, body).await?;
    if !matches!(op, "list" | "find" | "show" | "tools") {
        return Ok(data);
    }
    let items = if server {
        data["servers"]
            .take()
            .as_array()
            .cloned()
            .unwrap_or_default()
    } else {
        data["kinds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|k| k["kind"] == "plugins")
            .flat_map(|k| k["items"].as_array().cloned().unwrap_or_default())
            .collect()
    };
    let query = r.arg(0).unwrap_or_default();
    match op {
        "find" => Ok(json!(items
            .iter()
            .filter(|item| item
                .to_string()
                .to_lowercase()
                .contains(&query.to_lowercase()))
            .collect::<Vec<_>>())),
        "show" | "tools" => {
            let found = items
                .into_iter()
                .find(|item| item["id"] == query)
                .ok_or_else(|| err("not_found", query))?;
            if op == "tools" {
                Ok(found["tools"].clone())
            } else {
                Ok(found)
            }
        }
        _ => Ok(json!(items)),
    }
}

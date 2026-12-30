//! Settings use the same stores as the app. Resolve scope before validation so
//! previews, patches and undo always operate on the same target.
use super::super::tasks;
use super::*;
use crate::routes::projects;
use crate::workbench::{app_cli, usage_stop};
use axum::extract::{Path, Query};
use std::collections::BTreeSet;

const FIELDS: &str = include_str!("../../../workbench/setting-fields.txt");
static EDIT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn scopes(key: &str) -> Vec<&'static str> {
    FIELDS
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let scope = words.next()?;
            words.any(|word| word == key).then_some(scope)
        })
        .collect()
}
fn schema(key: &str) -> (&'static str, Value, Value) {
    match key {
        "tasks.enabled" | "tasks.requireApproval" => ("boolean", json!(true), json!([true, false])),
        "new-chat.autoApprove"
        | "chat.autoApprove"
        | "tasks.requireMerge"
        | "workers.enabled"
        | "limits.autoResume"
        | "limits.allowPaid"
        | "sift.enabled"
        | "sift.pauseScoring"
        | "sift.backgroundTranslation"
        | "update.automatic" => ("boolean", json!(false), json!([true, false])),
        "memory.limit" => ("number", Value::Null, json!({"min":0.5,"max":512})),
        "limits.stopAt" => (
            "integer",
            Value::Null,
            json!({"min":usage_stop::LOWEST,"max":100}),
        ),
        "search.timeout" => ("integer", json!(120), json!({"min":15,"max":900})),
        "sift.notificationThreshold" | "sift.weeklyLimit" => {
            ("integer", json!(100), json!({"min":0,"max":100}))
        }
        "sift.searchInterval" | "sift.notificationLimit" | "sift.dailyLimit" => {
            ("integer", json!(0), json!({"min":0,"max":u32::MAX}))
        }
        "projects.tags" | "project.tags" | "sift.languages" | "sift.skipSegments" => {
            ("array", json!([]), json!({"items":"string"}))
        }
        "project.summary" | "project.chatNames" => ("string", json!(""), Value::Null),
        "accounts.default" | "new-chat.account" => ("string", json!("system"), Value::Null),
        "project.storage" => (
            "string",
            json!("personal"),
            json!(["personal", "repository"]),
        ),
        "provider.defaults" | "sift.criteria" | "sift.accounts" => {
            ("object", json!({}), Value::Null)
        }
        _ if managed(key).is_some() || scopes(key).contains(&"device") => {
            ("json", Value::Null, Value::Null)
        }
        _ => ("string", Value::Null, Value::Null),
    }
}
fn managed(key: &str) -> Option<&'static str> {
    Some(match key {
        "tasks.types" => "task types",
        "watchers.presets" => "tool watcher presets",
        "ledger.topics" => "tool ledger topic list",
        "workflows.definitions" => "workflow list",
        "library.instructions"
        | "library.skills"
        | "library.commands"
        | "library.outputStyles"
        | "library.files" => "library list",
        "library.memory" => "tool memory list",
        "connectors.servers" => "connector list",
        "plugins.installed" => "plugin list",
        "provider.options" | "provider.permissions" => "provider settings",
        "provider.files" => "agent-file list",
        "storage.cleanup" | "storage.archive" | "storage.usage" => "storage usage",
        "remote.enabled" | "remote.address" | "remote.port" => "remote status",
        "root.grants" | "root.passkeys" => "sudo list",
        "android.install" | "android.version" | "android.connection" => "device list",

        "update.providers" => "provider list",
        "dependencies.paths" => "doctor",
        "notifications.test" | "notifications.push" | "notifications.types" => "device list",
        _ => return None,
    })
}
fn description(key: &str) -> String {
    match key {
        "new-chat.autoApprove" => "Automatic approval of tool requests in new chats".into(),
        "tasks.requireApproval" => "Require owner approval before starting a task".into(),
        "limits.stopAt" => "Stop chats when account usage reaches this percentage".into(),
        "search.timeout" => "Search time limit in seconds".into(),
        "project.chatNames" => "Template for chat titles in this project".into(),
        _ => key
            .replace(['.', '-'], " ")
            .chars()
            .flat_map(|ch| {
                if ch.is_uppercase() {
                    format!(" {}", ch.to_ascii_lowercase())
                        .chars()
                        .collect::<Vec<_>>()
                } else {
                    vec![ch]
                }
            })
            .collect(),
    }
}
fn valid(key: &str, v: &Value) -> bool {
    let (kind, _, allowed) = schema(key);
    match kind {
        "boolean" => v.is_boolean(),
        "number" => v.as_f64().is_some_and(|n| (0.5..=512.0).contains(&n)),
        "integer" => v.as_u64().is_some_and(|n| {
            n >= allowed["min"].as_u64().unwrap_or_default()
                && n <= allowed["max"].as_u64().unwrap_or(u64::MAX)
        }),
        "array" => v.as_array().is_some_and(|a| {
            a.iter()
                .all(|x| x.as_str().is_some_and(|s| !s.trim().is_empty()))
        }),
        "string" => {
            v.as_str().is_some_and(|s| {
                !s.trim().is_empty() || key == "project.summary" || key == "project.chatNames"
            }) && allowed.as_array().is_none_or(|a| a.contains(v))
        }
        "object" => v.is_object(),
        _ => true,
    }
}

#[derive(Deserialize, serde::Serialize, Clone)]
struct Target {
    scope: String,
    id: String,
    provider: String,
    account: String,
}
impl Target {
    fn resolve(state: &WorkbenchState, r: &Request, c: &Session, key: &str) -> Result<Self, Value> {
        let possible = scopes(key);
        let Some(first) = possible.first() else {
            return Err(err("unknown_setting", key));
        };
        let selected = ["project", "chat", "worker", "device", "account"]
            .into_iter()
            .filter(|s| r.has(&format!("--{s}")))
            .collect::<Vec<_>>();
        let scope = match r
            .flag("--scope")
            .or(selected.first().copied())
            .unwrap_or(first)
        {
            "install" => "global",
            s => s,
        };
        if !possible.contains(&scope) || selected.iter().any(|s| *s != scope) {
            return Err(err(
                "invalid_scope",
                format!("{key} supports {}", possible.join(", ")),
            ));
        }
        let db = state
            .projects()
            .ok_or_else(|| failure("Project database unavailable"))?;
        let provider = db.setting("workbench.new-chat.provider").map_err(failure)?;
        let mut p = r.flag("--provider").unwrap_or_else(|| {
            if key.starts_with("new-chat.") {
                provider.as_deref().unwrap_or(&c.provider)
            } else {
                &c.provider
            }
        });
        let mut account = r.flag("--account").map(str::to_owned).unwrap_or(
            db.setting(&format!("workbench.new-chat.profile.{p}"))
                .map_err(failure)?
                .unwrap_or_else(|| "system".into()),
        );
        if let Some((name, id)) = r.flag("--account").and_then(|id| id.split_once('/')) {
            p = name;
            account = id.to_owned()
        }
        let named = |kind: &str, default: &str| match r.flag(kind) {
            None | Some("self") => default.to_string(),
            Some(id) => id.to_string(),
        };
        let id = match scope {
            "project" => named("--project", &c.project_id),
            "chat" => named("--chat", &c.id),
            "worker" => named("--worker", &c.id),
            "account" => format!("{p}/{account}"),
            "device" => r
                .flag("--device")
                .ok_or_else(|| err("invalid_scope", "Specify --device ID"))?
                .to_string(),
            _ => String::new(),
        };
        Ok(Self {
            scope: scope.into(),
            id,
            provider: p.into(),
            account,
        })
    }
    fn store(&self, key: &str) -> String {
        if self.scope == "global" {
            format!("setting.global.{key}")
        } else {
            format!("setting.{}.{}.{key}", self.scope, self.id)
        }
    }
    async fn check_access(&self, state: &WorkbenchState, c: &Session) -> Result<(), Value> {
        if matches!(self.scope.as_str(), "chat" | "worker") {
            let target = session(state, &self.id).await?;
            chats::check_target(state, c, &target, self.scope == "worker")?;
        }
        let p = match self.scope.as_str() {
            "worker" => "worker.manage",
            "chat" => "chat.manage",
            "account" => "account.manage",
            "project" => "settings.project",
            _ => "settings.global",
        };
        if denied(state, &c.id, p) {
            return Err(err("permission_denied", p));
        }
        Ok(())
    }
}
fn switch(key: &str) -> Option<&'static str> {
    match key {
        "tasks.enabled" => Some("enabled"),
        "tasks.requireApproval" => Some("approval"),
        "tasks.requireMerge" => Some("merge"),
        "tasks.targetBranch" => Some("mergeBranch"),
        _ => None,
    }
}
async fn task_value(
    state: &WorkbenchState,
    t: &Target,
    field: &str,
    change: Option<&Value>,
) -> Result<(Value, bool), Value> {
    let project = (t.scope == "project").then_some(&t.id);
    let query = Query(serde_json::from_value(json!({"project":project})).map_err(failure)?);
    let Json(full) = if let Some(value) = change {
        let mut body =
            json!({"scope":if project.is_some(){"project"}else{"install"},"setting":field});
        body[if field == "mergeBranch" {
            "branch"
        } else {
            "enabled"
        }] = value.clone();
        tasks::set_tasks_switch(
            State(state.clone()),
            query,
            Json(serde_json::from_value(body).map_err(failure)?),
        )
        .await
    } else {
        tasks::tasks_switch(State(state.clone()), query).await
    }
    .map_err(|e| failure(e.message))?;
    let row = if field == "enabled" {
        &full
    } else {
        &full[field]
    };
    Ok((
        row[if field == "mergeBranch" {
            "branch"
        } else {
            "enabled"
        }]
        .clone(),
        project.is_some() && row["project"].is_null(),
    ))
}

async fn project_value(
    state: &WorkbenchState,
    t: &Target,
    key: &str,
    change: Option<&Value>,
) -> Answer {
    use crate::project_manifest::{ChatNamePart, ManifestStorage};
    let db = state
        .projects()
        .ok_or_else(|| failure("Project database unavailable"))?;
    let id = &t.id;
    let project = db.get_project(id).map_err(failure)?;
    if key == "project.folder" {
        if let Some(value) = change {
            let path = value.as_str().ok_or_else(|| err("invalid_value", key))?;
            if !std::path::Path::new(path).is_dir() {
                return Err(err("invalid_value", "Choose an existing folder"));
            }
            db.update_project(
                id,
                crate::db::UpdateProjectInput {
                    name: None,
                    path: Some(path.into()),
                    local_path: None,
                },
            )
            .map_err(failure)?;
            return Ok(value.clone());
        }
        return Ok(json!(project.path));
    }
    let mut located = projects::get_project_settings(State(db.clone()), Path(id.clone()))
        .await
        .map_err(|(_, e)| failure(&e.error))?
        .0
        .located;
    let m = &mut located.manifest;
    if let Some(v) = change {
        let val = v.as_str().unwrap_or_default();
        match key {
            "project.name" => m.project.display_name = val.into(),
            "project.summary" => m.project.summary = val.into(),
            "project.storage" => {
                let storage = if val == "repository" {
                    ManifestStorage::Repository
                } else {
                    ManifestStorage::Personal
                };
                let _ = projects::move_project_manifest(
                    State(db.clone()),
                    Path(id.clone()),
                    Json(projects::MoveManifestInput { storage }),
                )
                .await
                .map_err(|(_, e)| failure(&e.error))?;
                return Ok(v.clone());
            }
            "project.chatNames" => {
                let mut parts = Vec::new();
                for (i, text) in val.split("{title}").enumerate() {
                    if i > 0 {
                        parts.push(ChatNamePart::Title)
                    }
                    if !text.is_empty() {
                        parts.push(ChatNamePart::Text { text: text.into() })
                    }
                }
                m.chat_name.parts = parts;
            }
            _ => return Err(err("unknown_setting", key)),
        }
        let _ = projects::update_project_settings(
            State(db.clone()),
            Path(id.clone()),
            Json(projects::UpdateSettingsInput {
                manifest: located.manifest,
                instructions: located.instructions,
            }),
        )
        .await
        .map_err(|(_, e)| failure(&e.error))?;
        return Ok(v.clone());
    }
    Ok(match key {
        "project.name" => json!(m.project.display_name),
        "project.summary" => json!(m.project.summary),
        "project.storage" => json!(located.storage),
        _ if m
            .chat_name
            .parts
            .iter()
            .any(|part| matches!(part, ChatNamePart::Extract { .. })) =>
        {
            json!(m.chat_name)
        }
        _ => json!(m
            .chat_name
            .parts
            .iter()
            .map(|part| match part {
                ChatNamePart::Text { text } => text.as_str(),
                _ => "{title}",
            })
            .collect::<String>()),
    })
}

fn tags(state: &WorkbenchState, t: &Target, change: Option<&Value>) -> Answer {
    let db = state
        .projects()
        .ok_or_else(|| failure("Project database unavailable"))?;
    let project = t.scope == "project";
    let list = || {
        if project {
            db.get_project_tags(&t.id)
        } else {
            db.get_tags()
        }
    };
    if let Some(values) = change {
        let tags = db.get_tags().map_err(failure)?;
        let names = values
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<BTreeSet<_>>();
        let old = list().map_err(failure)?;
        for name in &names {
            let tag = match tags.iter().find(|tag| tag.name == *name) {
                Some(tex) => tex.clone(),
                None => db
                    .create_tag(crate::db::CreateTagInput {
                        name: name.to_string(),
                        color: "#64748b".into(),
                    })
                    .map_err(failure)?,
            };
            if project && !old.iter().any(|x| x.id == tag.id) {
                db.add_tag_to_project(&t.id, &tag.id).map_err(failure)?;
            }
        }
        for tag in old.iter().filter(|tag| !names.contains(tag.name.as_str())) {
            if project {
                db.remove_tag_from_project(&t.id, &tag.id)
                    .map_err(failure)?;
            } else {
                db.delete_tag(&tag.id).map_err(failure)?;
            }
        }
    }
    Ok(json!(list()
        .map_err(failure)?
        .into_iter()
        .map(|tag| tag.name)
        .collect::<Vec<_>>()))
}

fn sift_path(key: &str) -> &str {
    match key {
        "sift.searchInterval" => "/searchMinutes",
        "sift.pauseScoring" => "/paused",
        "sift.languages" => "/languages",
        "sift.notificationThreshold" => "/notifications/from",
        "sift.notificationLimit" => "/notifications/perDay",
        "sift.skipSegments" => "/segments",
        "sift.backgroundTranslation" => "/backgroundTranslation",
        "sift.dailyLimit" => "/dailyLimit",
        "sift.weeklyLimit" => "/usage/limitPercent",
        "sift.criteria" => "/criteria",
        "sift.scoring.account" => "/ai/scoring/profile",
        "sift.sorting.account" => "/ai/sorting/profile",
        "sift.translation.account" => "/ai/translation/profile",
        _ => "/ai",
    }
}
fn sift_edit(key: &str, change: &Value, current: &Value) -> Value {
    let mut patch = json!({});
    let mut at = &mut patch;
    for field in sift_path(key).split('/').skip(1) {
        at = &mut at[field]
    }
    if key == "sift.skipSegments" {
        *at = json!({});
        for (k, v) in current["segments"].as_object().into_iter().flatten() {
            if v == "skip" {
                at[k] = json!("show")
            }
        }
        for v in change
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            at[v] = json!("skip")
        }
    } else {
        *at = change.clone()
    }
    patch
}
async fn sift(state: &WorkbenchState, key: &str, change: Option<&Value>) -> Answer {
    let enabled = app_cli::get("/api/settings/sift/enabled", &[])
        .await
        .map_err(failure)?["enabled"]
        == true;
    let pending = "setting.sift.pending";
    if key == "sift.enabled" {
        if let Some(value) = change {
            app_cli::send(
                reqwest::Method::PUT,
                "/api/settings/sift",
                &[],
                &json!({"enabled":value==true}),
            )
            .await
            .map_err(failure)?;
            let edits = read(state, pending);
            if value == true && edits.is_object() {
                let current = app_cli::get("/api/sift/settings", &[])
                    .await
                    .map_err(failure)?;
                for (k, v) in edits.as_object().into_iter().flatten() {
                    app_cli::send(
                        reqwest::Method::PUT,
                        "/api/sift/settings",
                        &[],
                        &sift_edit(k, v, &current),
                    )
                    .await
                    .map_err(failure)?;
                }
                write(state, pending, &Value::Null)?;
            }
            return Ok(value.clone());
        }
        return Ok(json!(enabled));
    }
    if !enabled {
        if let Some(v) = change {
            update(state, pending, |edits| edits[key] = v.clone())?
        }
        return Ok(read(state, pending)[key].clone());
    }
    let current = app_cli::get("/api/sift/settings", &[])
        .await
        .map_err(failure)?;
    if let Some(v) = change {
        app_cli::send(
            reqwest::Method::PUT,
            "/api/sift/settings",
            &[],
            &sift_edit(key, v, &current),
        )
        .await
        .map_err(failure)?;
        return Ok(v.clone());
    }
    let result = current.pointer(sift_path(key)).cloned().unwrap_or_default();
    Ok(if key == "sift.skipSegments" {
        json!(result
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| **v == "skip")
            .map(|(k, _)| k)
            .collect::<Vec<_>>())
    } else {
        result
    })
}
fn db_key(t: &Target, key: &str) -> Option<String> {
    Some(match key {
        "accounts.default" | "new-chat.account" => {
            format!("workbench.new-chat.profile.{}", t.provider)
        }
        "new-chat.provider" | "search.model" | "commit-message.model" => format!("workbench.{key}"),
        "new-chat.autoApprove" => "workbench.new-chat.auto-approve".into(),
        "search.account" => "workbench.search.profile".into(),
        "commit-message.account" => "workbench.commit-message.profile".into(),
        "search.timeout" => "workbench.search.time-limit".into(),
        "limits.autoResume" => "workbench.limits.auto-resume".into(),
        _ => return None,
    })
}
async fn access(state: &WorkbenchState, t: &Target, key: &str, change: Option<&Value>) -> Answer {
    let db = state
        .projects()
        .ok_or_else(|| failure("Project database unavailable"))?;
    let saved = || {
        db.setting(&format!("workbench.new-chat.profile.{}", t.provider))
            .map_err(failure)
    };
    if t.scope == "device" {
        let name = format!("device.{}", t.id);
        if read(state, &name).is_null() {
            return Err(err("not_found", &t.id));
        }
        if let Some(v) = change {
            update(state, &name, |device| {
                super::devices::preference(device, key, v, None, None)
            })?
        }
        return Ok(read(state, &name)["preferences"][key].clone());
    }
    if t.scope == "worker" || t.scope == "chat" {
        let s = session(state, &t.id).await?;
        if t.scope == "worker" && s.parent_session_id.is_none() {
            return Err(err("invalid_scope", "Select a worker chat"));
        }
        let field = key.trim_start_matches("chat.");
        if let Some(v) = change {
            let mut changes = json!({});
            changes[field] = v.clone();
            Box::pin(chats::apply(state, &s, &changes)).await?;
            return Ok(v.clone());
        }
        return Ok(json!(s)[field].clone());
    }
    if key == "project.tags" || key == "projects.tags" {
        return tags(state, t, change);
    }
    if key.starts_with("project.") {
        return project_value(state, t, key, change).await;
    }
    if key == "limits.stopAt" {
        let mut levels = usage_stop::stop_levels(db).map_err(failure)?;
        if let Some(v) = change {
            if let Some(num) = v.as_u64() {
                levels.insert(t.id.clone(), num as u8);
            } else {
                levels.remove(&t.id);
            }
            usage_stop::save_stop_levels(db, &levels).map_err(failure)?;
        }
        return Ok(json!(levels.get(&t.id)));
    }
    if key == "terminal.shell" {
        if let Some(v) = change {
            let path = v.as_str().map(std::path::Path::new);
            if path.is_some_and(|p| !p.is_absolute() || !crate::terminal::shell::runnable(p)) {
                return Err(err("invalid_value", "Choose an executable shell path"));
            }
            db.set_terminal_shell(path).map_err(failure)?;
        }
        return Ok(json!(db.terminal_shell().map_err(failure)?));
    }
    if key.starts_with("workers.") {
        let name = crate::routes::new_chat::WORKERS;
        let mut workers = db
            .setting(name)
            .map_err(failure)?
            .map(|s| parse(&s))
            .unwrap_or_default();
        let field = match key.trim_start_matches("workers.") {
            "account" => "profileId",
            x => x,
        };
        if let Some(v) = change {
            if !workers.is_object() {
                workers = json!({"provider":t.provider,"profileId":saved()?})
            }
            if field == "enabled" {
                if v != true {
                    workers = Value::Null
                }
            } else {
                workers[field] = v.clone()
            }
            db.set_setting(
                name,
                workers.is_object().then(|| workers.to_string()).as_deref(),
            )
            .map_err(failure)?;
        }
        return Ok(if field == "enabled" {
            json!(workers.is_object())
        } else {
            workers[field].clone()
        });
    }
    if let Some(name) = db_key(t, key) {
        if let Some(v) = change {
            let text = match key {
                "new-chat.autoApprove" => {
                    v.as_bool()
                        .map(|v| if v { "on".into() } else { "off".into() })
                }
                "limits.autoResume" => (v == true).then(|| chrono::Utc::now().to_rfc3339()),
                "search.timeout" => v.as_u64().map(|n| n.to_string()),
                _ => v.as_str().map(str::to_owned),
            };
            db.set_setting(&name, text.as_deref()).map_err(failure)?;
        }
        let val = db.setting(&name).map_err(failure)?;
        return Ok(match key {
            "new-chat.autoApprove" => json!(val.as_deref() == Some("on")),
            "limits.autoResume" => json!(val.is_some()),
            "search.timeout" => json!(val.and_then(|s| s.parse::<u32>().ok())),
            _ => json!(val),
        });
    }
    if matches!(
        key,
        "provider.model"
            | "provider.defaults"
            | "new-chat.model"
            | "new-chat.permissionMode"
            | "new-chat.effort"
    ) && t.scope != "project"
    {
        let field = key.split_once('.').unwrap().1;
        let field = if field == "permissionMode" {
            "permission"
        } else {
            field
        };
        if let Some(v) = change {
            let values = if field == "defaults" {
                v.clone()
            } else {
                json!({(field):v})
            };
            for (k, v) in values.as_object().into_iter().flatten() {
                action(state,json!({"type":"provider-defaults.write","provider":t.provider,"profileId":t.account,"kind":k,"value":v})).await?;
            }
        }
        let values = action(
            state,
            json!({"type":"provider-defaults.read","provider":t.provider,"profileId":t.account}),
        )
        .await?;
        return Ok(if field == "defaults" {
            values
        } else {
            values[if field == "permission" {
                "permissionMode"
            } else {
                field
            }]
            .clone()
        });
    }
    if key.starts_with("sift.") {
        return sift(state, key, change).await;
    }
    if key == "memory.limit" {
        if let Some(v) = change {
            app_cli::send(
                reqwest::Method::PUT,
                "/api/settings/memory",
                &[],
                &json!({"limitGb":v}),
            )
            .await
            .map_err(failure)?;
        }
        return Ok(json!(
            crate::routes::memory_settings::memory_settings(db)
                .map_err(failure)?
                .limit_gb
        ));
    }
    if let Some(cmd) = managed(key) {
        if change.is_some() {
            return Err(err("invalid_value", format!("Use atelier {cmd}")));
        }
        return Ok(match key{
            "tasks.types"=>app_cli::get("/api/workbench/task-types",&[]).await.map_err(failure)?["types"].clone(),
            "watchers.presets"=>json!(super::super::watcher_presets::effective(state,(t.scope=="project").then_some(t.id.as_str())).await.map_err(|e|failure(e.message))?),
            "ledger.topics"=>super::super::ledger::act(State(state.clone()),Json(json!({"action":"topic.list","project":t.id}))).await.map_err(|e|failure(e.message))?.0,
            "storage.cleanup"=>app_cli::get("/api/storage/rules",&[]).await.map_err(failure)?["rules"].clone(),
            "storage.archive"=>app_cli::get("/api/storage/archived",&[]).await.map_err(failure)?,
            "storage.usage"=>super::storage_sample().await?,
            "dependencies.paths"=>json!(crate::provider_cli::all().iter().map(|cli|json!({"provider":cli.about().id,"path":crate::provider_cli::installed_at(*cli)})).collect::<Vec<_>>()),
            "remote.enabled"|"remote.address"|"remote.port"=>{
                let remote=app_cli::get("/api/settings/remote",&[]).await.map_err(failure)?;
                remote[match key{"remote.enabled"=>"serving","remote.address"=>"bindHost",_=>"port"}].clone()
            }
            k if k.starts_with("library.")=>{
                if crate::project_manifest::locate(std::path::Path::new(&db.get_project(&t.id).map_err(failure)?.path),&crate::identity::data_dir().ok_or_else(||failure("No data directory"))?).is_none(){return Ok(json!([]))}
                let path=if key=="library.memory"{"/api/settings/library/memories"}else{"/api/settings/library"};
                let body=app_cli::get(path,&[("path",db.get_project(&t.id).map_err(failure)?.path)]).await.map_err(failure)?;
                if key=="library.memory"{body}else{json!(body["resolved"]["items"].as_array().into_iter().flatten().map(|row|json!({"id":row["item"]["id"],"kind":row["item"]["kind"],"name":row["item"]["name"],"state":row["state"],"source":row["source"]})).collect::<Vec<_>>())}
            }
            "workflows.definitions"=>app_cli::get("/api/settings/workflows",&[("path",db.get_project(&t.id).map_err(failure)?.path)]).await.map_err(failure)?,
            "provider.options"|"provider.permissions"=>{
                let project=if t.scope=="project"{Some(db.get_project(&t.id).map_err(failure)?.path)}else{None};
                action(state,json!({"type":"provider-settings.read","provider":t.provider,"profileId":t.account,"projectPath":project,"scope":if project.is_some(){"project"}else{"account"}})).await.unwrap_or_else(|e|json!({"unavailable":e["message"]}))
            }
            "provider.files"=>action(state,json!({"type":"agent-files.list","provider":t.provider,"profileId":t.account})).await?,
            "connectors.servers"|"plugins.installed"=>{
                let (servers,plugins,_)=super::accounts::extensions(state,&t.provider,&t.account).await;
                if key=="connectors.servers"{json!(servers)}else{json!(plugins)}
            }
            "update.providers"=>json!(crate::provider_cli::all().iter().map(|cli|json!({"provider":cli.about().id,"updates":cli.releases().yes().is_some()})).collect::<Vec<_>>()),
            "android.install"|"android.version"|"android.connection"|"notifications.push"|"notifications.test"|"notifications.types"=>{
                let devices=read(state,"device-index");
                json!(devices.as_object().into_iter().flat_map(|m|m.keys()).map(|k|{
                    let device=read(state,&format!("device.{k}"));
                    json!({"id":k,"online":device["online"],"notifications":device["notifications"],"version":device["version"]})
                }).collect::<Vec<_>>())
            }
            _=>Value::Null
        });
    }
    let name = t.store(key);
    if let Some(v) = change {
        write(state, &name, v)?
    }
    Ok(read(state, &name))
}

async fn inspect(state: &WorkbenchState, key: &str, t: &Target) -> Answer {
    use std::hash::{Hash, Hasher};
    let (kind, default, allowed) = schema(key);
    let (raw, inherited) = if let Some(field) = switch(key) {
        task_value(state, t, field, None).await?
    } else {
        (Box::pin(access(state, t, key, None)).await?, false)
    };
    let source = if inherited {
        "global"
    } else if raw.is_null() {
        "default"
    } else {
        &t.scope
    };
    let value = if raw.is_null() { &default } else { &raw };
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (key, &t.scope, &t.id, source, value.to_string()).hash(&mut hash);
    let qualifier = match t.scope.as_str() {
        "global" => "--scope global".to_owned(),
        scope => format!("--{scope} {}", t.id),
    };
    let mut actions =
        vec![json!({"id":"get","command":format!("atelier settings get {key} {qualifier}")})];
    let mut reason = None;
    if let Some(cmd) = managed(key).filter(|_| t.scope != "device") {
        actions.push(json!({"id":"manage","command":format!("atelier {cmd}")}));
        reason = Some(format!("Managed by atelier {cmd}"));
    } else {
        actions.push(
            json!({"id":"set","command":format!("atelier settings set {key} VALUE {qualifier}")}),
        );
    }
    let applies = match key.split('.').next().unwrap_or_default() {
        "new-chat" | "workers" => "next chat",
        "review" | "search" | "commit-message" => "next run",
        _ => "immediately",
    };
    Ok(
        json!({"key":key,"description":description(key),"type":kind,"scopes":scopes(key),"scope":t.scope,"source":source,
        "value":value,"default":default,"allowed":allowed,"applies":applies,"actions":actions,"readOnlyReason":reason,
        "revision":format!("{:016x}",hash.finish())}),
    )
}
async fn assign(state: &WorkbenchState, key: &str, t: &Target, value: &Value) -> Answer {
    if let Some(field) = switch(key) {
        return Ok(task_value(state, t, field, Some(value)).await?.0);
    }
    let (_, default, _) = schema(key);
    Box::pin(access(
        state,
        t,
        key,
        Some(if value.is_null() { &default } else { value }),
    ))
    .await
}
fn previous(meta: &Value) -> Value {
    if meta["source"] == meta["scope"] {
        meta["value"].clone()
    } else {
        Value::Null
    }
}
pub(super) async fn run(state: &WorkbenchState, r: &Request, c: &Session) -> Answer {
    let _lock = EDIT.lock().await;
    if matches!(r.path.as_str(), "settings search" | "settings list") {
        let query = r.arg(0).unwrap_or("").to_lowercase();
        let keys = FIELDS
            .lines()
            .flat_map(|line| line.split_whitespace().skip(1))
            .collect::<BTreeSet<_>>();
        let found=keys.into_iter().filter(|key|{
            let text=format!("{} {}",key.to_lowercase(),description(key).to_lowercase());
            query.split_whitespace().all(|word|text.contains(word))&&r.flag("--scope").is_none_or(|s|scopes(key).contains(&s))
        }).map(|key|json!({"key":key,"description":description(key),"scopes":scopes(key),"type":schema(key).0})).collect();
        return Ok(Value::Array(found));
    }
    let patch = r.path == "settings patch";
    let edits = if patch {
        r.input.clone()
    } else {
        let key = r.required(0)?;
        let t = Target::resolve(state, r, c, key)?;
        if matches!(r.path.as_str(), "settings describe" | "settings get") {
            return inspect(state, key, &t).await;
        }
        let v = match r.path.as_str() {
            "settings reset" => Value::Null,
            "settings set" => r.arg(1).map(parse).unwrap_or_else(|| r.input.clone()),
            _ => return Err(err("invalid_arguments", &r.path)),
        };
        json!({(key):v})
    };
    let edits = edits.as_object().filter(|m| !m.is_empty()).ok_or_else(|| {
        err(
            "invalid_value",
            "Supply a JSON object with one or more settings",
        )
    })?;
    let mut plan = Vec::new();
    for (key, v) in edits {
        let t = Target::resolve(state, r, c, key)?;
        t.check_access(state, c).await?;
        if !(valid(key, v) || v.is_null() && r.path == "settings reset") {
            return Err(err(
                "invalid_value",
                format!("Expected {} for {key}", schema(key).0),
            ));
        }
        let old = inspect(state, key, &t).await?;
        if let Some(reason) = old["readOnlyReason"].as_str() {
            return Err(err("invalid_value", reason));
        }
        if r.flag("--revision")
            .is_some_and(|rev| old["revision"] != rev)
        {
            return Err(err("conflict", format!("{key} has changed")));
        }
        plan.push((key, t, v, old));
    }
    if r.has("--dry-run") {
        return Ok(json!({"dryRun":true,"changes":edits}));
    }
    let mut results = Vec::new();
    for (i, (key, t, v, _)) in plan.iter().enumerate() {
        match Box::pin(assign(state, key, t, v)).await {
            Ok(actual) => results.push(actual),
            Err(mut e) => {
                let mut errors = Vec::new();
                for (k, t, _, old) in plan[..i].iter().rev() {
                    if let Err(why) = Box::pin(assign(state, k, t, &previous(old))).await {
                        errors.push(why)
                    }
                }
                if !errors.is_empty() {
                    e["rollbackErrors"] = json!(errors)
                }
                return Err(e);
            }
        }
    }
    let mut applied = Vec::new();
    for ((key, t, _, old), actual) in plan.into_iter().zip(results) {
        let change = record(
            state,
            c,
            r,
            key,
            old["value"].clone(),
            actual.clone(),
            "applied",
        )?;
        write(
            state,
            &format!("scope.{change}"),
            &json!({"target":t,"previous":previous(&old)}),
        )?;
        event(
            state,
            "settings",
            key,
            json!({"value":actual,"scope":t.scope,"id":t.id}),
        )?;
        applied.push(json!({"key":key,"changeId":change,"value":actual,"before":old["value"],"scope":t.scope}));
    }
    if patch {
        Ok(json!({"changes":applied}))
    } else {
        Ok(applied.remove(0))
    }
}
pub(super) async fn undo(
    state: &WorkbenchState,
    r: &Request,
    c: &Session,
    entry: &Value,
) -> Answer {
    let _lock = EDIT.lock().await;
    let id = r.required(0)?;
    let key = entry["target"]
        .as_str()
        .ok_or_else(|| err("not_found", id))?;
    let saved = read(state, &format!("scope.{id}"));
    let t: Target = serde_json::from_value(saved["target"].clone()).map_err(failure)?;
    t.check_access(state, c).await?;
    let current = inspect(state, key, &t).await?;
    if current["value"] != entry["after"] {
        return Err(err("conflict", format!("{key} has changed")));
    }
    let restored = Box::pin(assign(state, key, &t, &saved["previous"])).await?;
    let undo = Request {
        path: "undo".into(),
        ..r.clone()
    };
    let change = record(
        state,
        c,
        &undo,
        key,
        entry["after"].clone(),
        restored.clone(),
        "applied",
    )?;
    event(
        state,
        "settings",
        key,
        json!({"value":restored,"scope":t.scope,"id":t.id}),
    )?;
    Ok(json!({"key":key,"changeId":change,"value":restored,"undoOf":id}))
}

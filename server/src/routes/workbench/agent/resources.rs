//! Resource and device operations use the same HTTP endpoints as the app.
use super::*;
use crate::workbench::app_cli::{get, send};
use reqwest::Method;

fn segment(s: &str) -> Result<&str, Value> {
    if s.is_empty()
        || s == "."
        || s == ".."
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(err("invalid_arguments", "Invalid resource identifier"));
    }
    Ok(s)
}
pub(super) async fn run(state: &WorkbenchState, r: &Request, c: &Session) -> Answer {
    let path = r.path.as_str();
    let id = r.flag("--chat").filter(|id| *id != "self").unwrap_or(&c.id);
    if id != c.id {
        let target = session(state, id).await?;
        if c.is_worker() && target.parent_session_id.as_ref() != Some(&c.id) {
            return Err(err("permission_denied", "Choose your own session"));
        }
    }
    let provider = r.flag("--provider").unwrap_or(&c.provider);
    let account = r
        .flag("--account")
        .or(c.profile.as_deref())
        .unwrap_or("system");
    let mut body = r.input.clone();
    let mut query: Vec<(&str, String)> = vec![];
    let mut method = Method::GET;
    let url = match path {
        "usage show" | "usage windows" | "usage breakdown" => {
            query.extend([
                ("provider", provider.into()),
                ("profile", account.into()),
                ("breakdown", (path == "usage breakdown").to_string()),
            ]);
            "/api/workbench/usage"
        }
        "usage reset" => {
            method = Method::POST;
            body = json!({"provider":provider,"profile":account,"id":r.required(0)?,"attempt":r.flag("--attempt").ok_or_else(||err("invalid_arguments","A reset requires a unique --attempt ID"))?});
            "/api/workbench/usage/reset"
        }
        "usage cost" | "usage history" => "/api/workbench/spend",
        "usage tokens" | "usage context" => {
            query.push(("session", id.to_owned()));
            "/api/workbench/tokens"
        }
        "storage usage" => "/api/storage",
        "storage largest" => {
            if let Some(limit) = r.flag("--limit") {
                query.push(("limit", limit.into()))
            }
            "/api/storage/chats"
        }
        "storage rules" => {
            if !body.is_null() {
                method = Method::PUT
            }
            "/api/storage/rules"
        }
        "storage archives" => "/api/storage/archived",
        "storage restore" | "storage delete" => {
            method = Method::POST;
            body = json!({"id":r.required(0)?});
            if path == "storage restore" {
                "/api/storage/archived/restore"
            } else {
                "/api/storage/archived/delete"
            }
        }
        "storage preview" => {
            method = Method::POST;
            if body.is_null() {
                body = get("/api/storage/rules", &[]).await.map_err(failure)?
            }
            "/api/storage/preview"
        }
        "storage cleanup" => {
            method = Method::POST;
            "/api/storage/run"
        }
        "storage compact" => {
            method = Method::POST;
            "/api/storage/compact"
        }
        "storage unused" => {
            method = Method::POST;
            "/api/storage/unused"
        }
        "memory usage" | "memory processes" => "/api/workbench/memory",
        "memory terminate" | "process stop" => {
            let pid = r.required(0)?.parse::<u32>().map_err(failure)?;
            let time = r
                .flag("--start-time")
                .and_then(|v| v.parse::<u64>().ok())
                .ok_or_else(|| {
                    err(
                        "invalid_arguments",
                        "Use --start-time from the process list",
                    )
                })?;
            method = Method::POST;
            if path == "memory terminate" {
                body = json!({"sessionId":id,"pid":pid,"startTime":time});
                "/api/workbench/memory/terminate"
            } else {
                body = json!({"processes":[{"pid":pid,"startTime":time}]});
                return send(
                    method,
                    &format!("/api/workbench/session/{}/running/stop", segment(id)?),
                    &[],
                    &body,
                )
                .await
                .map_err(failure);
            }
        }
        "process list" | "process show" => {
            let running = crate::workbench::chat_processes::running(id)
                .await
                .map_err(failure)?;
            if path == "process list" {
                return Ok(json!(running));
            }
            let pid = r.required(0)?.parse::<u32>().map_err(failure)?;
            return running
                .processes
                .into_iter()
                .find(|p| p.pid == pid)
                .map(|p| json!(p))
                .ok_or_else(|| err("not_found", pid));
        }
        "tool-call show" | "tool-call result" => {
            query.extend([("session", id.into()), ("tool", r.required(0)?.to_owned())]);
            "/api/workbench/tool"
        }
        "subagent list" | "subagent show" => {
            let agents = state
                .database()
                .open_agents(id.to_owned())
                .await
                .map_err(failure)?;
            let history = state
                .database()
                .finished_agents(id.to_owned(), None)
                .await
                .map_err(failure)?;
            if path == "subagent list" {
                return Ok(json!({"active":agents,"history":history}));
            }
            let key = r.required(0)?;
            return agents
                .iter()
                .chain(history["agents"].as_array().into_iter().flatten())
                .find(|a| a["id"] == key)
                .cloned()
                .ok_or_else(|| err("not_found", key));
        }
        "subagent send" | "subagent park" | "subagent stop" => {
            let cmd = match path {
                "subagent send" => "agent.say",
                "subagent park" => "agent.park",
                _ => "agent.stop",
            };
            return action(state,json!({"type":cmd,"agentId":r.required(0)?,"sessionId":id,"text":r.flag("--text").or(r.arg(1))})).await;
        }
        "agent-file list" | "agent-file read" | "agent-file write" | "agent-file delete" => {
            let op = path.split_whitespace().last().unwrap();
            return action(state,json!({"type":format!("agent-files.{op}"),"projectPath":c.project_path,"provider":provider,"profileId":account,"path":r.arg(0),"content":body["content"].as_str().or(body.as_str()).or(r.flag("--text"))})).await;
        }
        "system health" => "/api/workbench/health",
        "system version" => return Ok(json!({"version":env!("CARGO_PKG_VERSION")})),
        "system dependencies" => "/api/environment",
        "system paths" => {
            return Ok(
                json!({"data":crate::identity::data_dir(),"executable":std::env::current_exe().ok(),"project":c.project_path,"cwd":c.cwd}),
            )
        }
        "system logs" => return Ok(read(state, "events")),
        "system diagnose" => {
            return Ok(
                json!({"health":get("/api/workbench/health",&[]).await.map_err(failure)?,"dependencies":get("/api/environment",&[]).await.map_err(failure)?}),
            )
        }
        "update check" => "/api/version/check",
        "update install" => {
            method = Method::POST;
            "/api/update"
        }
        "update providers" => "/api/providers/updates",
        "update skip" => {
            method = Method::PUT;
            body = json!({"skippedVersion":r.required(0)?});
            "/api/settings/update"
        }
        "remote diagnose" => "/api/settings/remote",
        "remote configure" => {
            method = Method::PUT;
            "/api/settings/remote"
        }
        "notification list" => "/api/workbench/notifications",
        "notification read" => {
            method = Method::POST;
            if body.is_null() {
                body = json!({"sessionId":id})
            }
            "/api/workbench/notifications/read"
        }
        "notification test" => {
            method = Method::POST;
            "/api/push/test"
        }
        "notification subscribe" | "notification unsubscribe" => {
            method = if path == "notification subscribe" {
                Method::POST
            } else {
                Method::DELETE
            };
            "/api/push/subscribe"
        }
        "sift enable" | "sift disable" | "sift delete" => {
            method = if path == "sift delete" {
                Method::DELETE
            } else {
                Method::PUT
            };
            if method == Method::PUT {
                body = json!({"enabled":path=="sift enable"})
            }
            "/api/settings/sift"
        }
        "sift retry" => {
            method = Method::POST;
            "/api/settings/sift/retry"
        }
        "sift status" | "sift progress" | "sift queue" => "/api/sift/status",
        "sift search" => {
            method = Method::POST;
            "/api/sift/search"
        }
        "sift import" => {
            method = Method::POST;
            "/api/sift/import"
        }
        "sift accounts" => "/api/sift/accounts",
        "sift creators" => "/api/sift/creators",
        "sift criteria" => {
            if body.is_null() {
                "/api/sift/settings"
            } else {
                method = Method::POST;
                "/api/sift/criteria"
            }
        }
        "sift notifications" => "/api/sift/notifications",
        "sift playback" | "sift segments" | "sift translate" | "sift chat" => {
            let key = segment(r.required(0)?)?;
            let sub = match path {
                "sift playback" if body.is_null() => "",
                "sift playback" => "/position",
                "sift segments" => "/segments",
                "sift translate" => "/translate",
                _ => "/chats",
            };
            let endpoint = format!("/api/sift/videos/{key}{sub}");
            if body.is_null() && path != "sift translate" {
                return get(&endpoint, &[]).await.map_err(failure);
            }
            return send(Method::POST, &endpoint, &[], &body)
                .await
                .map_err(failure);
        }
        _ => return Err(err("unknown_command", path)),
    };
    if method == Method::GET {
        get(url, &query).await.map_err(failure)
    } else {
        send(method, url, &query, &body).await.map_err(failure)
    }
}

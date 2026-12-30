//! Provider discovery and account selection for agent-initiated work.
//! The provider adapter supplies facts, and the same eligibility rules apply to every role.
use super::*;
use crate::provider_cli::{self, Account, CliAdapter, Standing};
use crate::workbench::{
    profiles::{Profile, SYSTEM},
    provider_models, signin, usage_stop,
};
use std::path::Path;
use std::time::Duration;
use tokio::time::timeout;

type Cli = &'static dyn CliAdapter;
fn adapter(id: &str) -> Result<Cli, Value> {
    provider_cli::called(id)
        .ok_or_else(|| err("unknown_provider", format!("Unknown provider {id}")))
}
fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

async fn describe(cli: Cli) -> Value {
    let about = cli.about();
    let available = cli.availability().await;
    let path = provider_cli::installed_at(cli).or(available.path);
    let version = match (path.as_ref(), cli.releases().yes()) {
        (Some(path), Some(releases)) => {
            provider_cli::releases::installed_version(cli, releases, path, false).await
        }
        _ => None,
    };
    let options = cli
        .settings()
        .yes()
        .and_then(|s| serde_json::from_str::<Value>(s.pages()).ok());
    let can = provider_cli::describe::can(cli);
    json!({"id":about.id,"name":about.name,"installed":path.is_some()||available.available,
        "executable":path,"version":version,"adapter":available.adapter,"available":available.available,
        "reason":available.reason,"models":available.models,"permissionModes":cli.modes().known,
        "contextWindow":{"status":"model_dependent","command":"atelier usage context"},
        "options":options,"features":can,"tools":{"mcp":can["mcp"],"plugins":can["plugins"]}})
}

async fn model_list(
    state: &WorkbenchState,
    p: &str,
    id: &str,
    cwd: &str,
    model: Option<&str>,
) -> Value {
    let profile = if id == SYSTEM { "" } else { id };
    let lists = provider_models::lists(state.database(), p, profile, cwd, model).await;
    let efforts: Vec<_> = rows(&lists["efforts"])
        .filter_map(|v| v["value"].as_str().or(v.as_str()))
        .collect();
    Value::Array(
        rows(&lists["models"])
            .filter_map(|m| {
                let key = m["value"].as_str().or(m["id"].as_str()).or(m.as_str())?;
                Some(
                    json!({"id":key,"name":m["displayName"].as_str().unwrap_or(key),
            "efforts":m["efforts"].as_array().map_or_else(||json!(efforts),|e|json!(e))}),
                )
            })
            .collect(),
    )
}

pub(super) async fn reviewers(state: &WorkbenchState, p: &str, id: &str, cwd: &str) -> Vec<String> {
    // Restrict discovery to agent definitions, so asking for a reviewer never
    // walks a whole source tree looking for project instructions.
    use crate::provider_cli::files::{At, Files};
    let Some(agent_files) = provider_cli::called(p).and_then(|cli| cli.agent_files().yes()) else {
        return vec![];
    };
    let base = state.registry.account_dir(p, Some(id));
    let mut found = Vec::new();
    for place in agent_files
        .places()
        .iter()
        .filter(|a| a.category == "agents")
    {
        let root = match place.at {
            At::Account => base.as_path(),
            At::Project | At::ProjectLocal if !cwd.is_empty() => Path::new(cwd),
            _ => continue,
        };
        let Files::Ending(suffixes) = place.files else {
            continue;
        };
        let Ok(dir) = std::fs::read_dir(root.join(place.folder)) else {
            continue;
        };
        for item in dir.flatten() {
            if !item.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let file = item.file_name();
            let Some(name) = file.to_str() else { continue };
            if let Some(agent) = suffixes.iter().find_map(|s| name.strip_suffix(s)) {
                found.push(agent.to_string());
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

fn default_key(provider: &str) -> String {
    format!("workbench.new-chat.profile.{provider}")
}
fn default_account(state: &WorkbenchState, provider: &str) -> Option<String> {
    state
        .projects()?
        .setting(&default_key(provider))
        .ok()
        .flatten()
}

async fn usage(state: &WorkbenchState, profile: &Profile, refresh: bool, signed_in: bool) -> Value {
    let (p, id) = (profile.provider.as_str(), profile.id.as_str());
    let key = usage_stop::account_key(p, Some(id));
    let configured = state
        .projects()
        .and_then(|db| usage_stop::stop_levels(db).ok())
        .and_then(|levels| levels.get(&key).copied());
    let stopped = usage_stop::stopped_level(p, Some(id));
    let mut value = if signed_in {
        if refresh {
            state.usage.read_again(&key).await
        }
        timeout(Duration::from_secs(2), state.account_usage(p, Some(id)))
            .await
            .ok()
            .and_then(Result::ok)
    } else {
        None
    }
    .unwrap_or_else(|| json!({"windows":[],"available":false}));
    let mut remaining: Option<f64> = None;
    let mut reset = None;
    for window in value["windows"].as_array_mut().into_iter().flatten() {
        let Some(used) = window["percent"].as_f64() else {
            continue;
        };
        let left = (100.0 - used).max(0.);
        window["usedPercent"] = json!(used);
        window["remainingPercent"] = json!(left);
        remaining = Some(remaining.map_or(left, |n| n.min(left)));
        if used >= f64::from(configured.unwrap_or(100)) {
            reset = std::cmp::max(reset, window["resetsAt"].as_str().map(str::to_owned));
        }
    }
    value["remainingPercent"] = json!(remaining);
    value["status"] = json!(if value["available"] == true {
        "known"
    } else {
        "unknown"
    });
    value["checkedAt"] = value["at"].clone();
    value["stopAt"] = json!(configured);
    value["stopped"] = json!(
        stopped.is_some() || configured.is_some_and(|level| usage_stop::at_level(&value, level))
    );
    value["extraUsage"] = json!(value["credits"]["enabled"] == true);
    value["retryAt"] = json!(reset);
    value
}

pub(super) async fn extensions(
    state: &WorkbenchState,
    p: &str,
    id: &str,
) -> (Vec<Value>, Vec<Value>, Vec<String>) {
    let ask = |kind: &str| {
        action(
            state,
            json!({"type":kind,"provider":p,"profileId":id,"scope":"account"}),
        )
    };
    let (mcp, all) = tokio::join!(ask("mcp.list"), ask("extensions.list"));
    // Provider URLs, launch arguments and environment variables may contain secrets.
    let servers = rows(&mcp.unwrap_or_default()["servers"])
        .map(|s| {
            json!({"id":s["id"],"name":s["name"],
        "enabled":s["enabled"],"auth":s["auth"],"approval":s["approval"],"source":s["source"]})
        })
        .collect::<Vec<_>>();
    let plugins = rows(&all.unwrap_or_default()["kinds"])
        .filter(|k| k["kind"] == "plugins")
        .flat_map(|k| rows(&k["items"]))
        .map(|p| json!({"id":p["id"],"name":p["name"],"enabled":p["enabled"],"version":p["version"]}))
        .collect::<Vec<_>>();
    let tools = servers
        .iter()
        .chain(&plugins)
        .filter(|s| {
            s["enabled"] != false
                && s["auth"] != "notSignedIn"
                && s["auth"] != "expired"
                && s["approval"] != "rejected"
        })
        .filter_map(|s| s["id"].as_str().map(String::from))
        .collect();
    (servers, plugins, tools)
}

async fn profile_view(
    state: &WorkbenchState,
    cli: Cli,
    profile: &Profile,
    r: &Request,
    installed: bool,
    sessions: &[Session],
) -> Answer {
    let (p, id) = (profile.provider.as_str(), profile.id.as_str());
    let account = state.registry.account(p, Some(id)).map_err(failure)?;
    let refresh = r.path == "account refresh" || r.has("--refresh");
    let inspect = r.path == "account show";
    let standing = if installed {
        timeout(Duration::from_secs(2), signin::standing(cli, &account))
            .await
            .unwrap_or_else(|_| Standing::Unknown("Timed out".into()))
    } else {
        Standing::Unknown("Provider unavailable".into())
    };
    let at = chrono::Utc::now();
    let signed_in = standing.signed_in();
    let key = format!("standing.{p}.{id}");
    let last = read(state, &key);
    // A named profile can also be signed in outside Atelier. Hold its first
    // confirmed identity until a sign-out, unless the registry knows better.
    let expected = match &account {
        Account::Added(a) => a.person.as_deref().or_else(|| last["identity"].as_str()),
        Account::System => None,
    };
    let unexpected = signed_in && expected.is_some() && expected != standing.who();
    let usage = usage(state, profile, refresh, signed_in).await;
    let exhausted = usage["remainingPercent"].as_f64() == Some(0.0)
        || (rows(&usage["balances"]).count() > 0
            && rows(&usage["balances"]).all(|b| b["left"].as_f64().is_some_and(|left| left <= 0.)));
    let reason = if !installed {
        Some("provider_missing")
    } else if matches!(standing, Standing::Unknown(_)) {
        Some("authentication_unknown")
    } else if !signed_in {
        Some("signed_out")
    } else if unexpected {
        Some("identity_mismatch")
    } else if usage["stopped"] == true {
        Some("usage_stopped")
    } else if exhausted {
        Some("usage_exhausted")
    } else {
        None
    };
    let available = reason.is_none();
    let mut chats = Vec::new();
    let mut workers = Vec::new();
    let mut processes = Vec::new();
    let mut busy = 0;
    for s in sessions
        .iter()
        .filter(|s| s.provider == p && s.profile.as_deref().unwrap_or(SYSTEM) == id)
    {
        let row = json!({"id":s.id,"state":s.state,"project":s.project_id});
        if s.is_worker() {
            workers.push(row)
        } else {
            chats.push(row)
        }
        if matches!(
            s.state.as_str(),
            "starting" | "thinking" | "streaming" | "running_tool" | "waiting_for_agents"
        ) {
            busy += 1
        }
        if inspect && state.registry.has_driver(&s.id).await {
            if let Ok(running) = crate::workbench::chat_processes::running(&s.id).await {
                processes.extend(running.processes.iter().map(
                    |proc| json!({"pid":proc.pid,"name":proc.name,"chat":s.id,"role":proc.role}),
                ));
            }
        }
    }
    let models = if signed_in && (inspect || r.has("--model") || r.has("--effort")) {
        model_list(state, p, id, &r.cwd, r.flag("--model")).await
    } else {
        json!([])
    };
    let (servers, plugins, tools) = if signed_in && (inspect || r.has("--tool")) {
        extensions(state, p, id).await
    } else {
        Default::default()
    };
    let reviewers = reviewers(state, p, id, &r.cwd).await;
    let defaults = state.registry.accounts().defaults(p, Some(id)).ok();
    let sign = json!(standing);
    let mut view = json!(profile);
    let is_default = default_account(state, p).as_deref() == Some(id);
    let extra = json!({"account":id,"signedIn":signed_in,"identity":sign["account"],"plan":sign["plan"],
        "default":is_default,"checkedAt":at,"usage":usage,"available":available,"reason":reason,
        "chats":chats,"workers":workers,"busy":busy,"processes":processes,"reviewers":reviewers,"settings":defaults});
    view.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    if inspect || r.has("--model") || r.has("--effort") {
        view["models"] = models
    }
    if inspect || r.has("--tool") {
        view["connectors"] = json!(servers);
        view["plugins"] = json!(plugins);
        view["tools"] = json!(tools)
    }
    if refresh
        || last.is_null()
        || matches!(standing, Standing::SignedOut) && !last["identity"].is_null()
    {
        if refresh && !last.is_null() {
            for (prop, kind) in [
                ("signedIn", "account.signed_in"),
                ("available", "account.available"),
            ] {
                if view[prop] == true && last[prop] != true {
                    event(state, kind, id, json!({"provider":p}))?;
                }
            }
        }
        let identity = if matches!(standing, Standing::SignedOut) {
            None
        } else {
            expected.or_else(|| standing.who())
        };
        write(
            state,
            &key,
            &json!({"signedIn":signed_in,"available":available,"identity":identity}),
        )?;
    }
    Ok(view)
}

async fn inventory(
    state: &WorkbenchState,
    r: &Request,
    only: Option<&str>,
) -> Result<Vec<Value>, Value> {
    let selected = r
        .flag("--provider")
        .map(adapter)
        .transpose()?
        .map(|c| c.about().id);
    let sessions = state
        .database()
        .list_sessions(None)
        .await
        .map_err(failure)?;
    let mut results = Vec::new();
    for cli in provider_cli::all()
        .iter()
        .copied()
        .filter(|c| selected.is_none_or(|id| c.about().id == id))
    {
        let p = cli.about().id;
        let mut profiles = state.registry.accounts().list(p);
        profiles.retain(|a| only.is_none_or(|id| id == a.id));
        if profiles.is_empty() {
            continue;
        }
        let installed = cli.availability().await.available;
        let answers = futures::future::join_all(
            profiles
                .iter()
                .map(|a| profile_view(state, cli, a, r, installed, &sessions)),
        )
        .await;
        for reply in answers {
            results.push(reply?)
        }
    }
    Ok(results)
}

/// Keep every exclusion in the answer, including alternatives to a strict pin.
pub(super) async fn recommend(state: &WorkbenchState, r: &Request) -> Answer {
    let requested = r.flag("--account").filter(|a| *a != "auto");
    let mode = r.flag("--selection").unwrap_or(if requested.is_some() {
        "preferred"
    } else {
        "auto"
    });
    if !matches!(mode, "auto" | "preferred" | "strict") {
        return Err(err("invalid_selection", mode));
    }
    let role = r.flag("--for").unwrap_or("chat");
    let reviewer = r
        .flag("--reviewer")
        .or((role == "external-review").then_some("reviewer"));
    let allow_paid =
        r.flag("--allow-paid") == Some("true") && !denied(state, &r.actor, "usage.paid");
    if r.has("--require-paid")
        && (!allow_paid
            || r.flag("--budget")
                .and_then(|v| v.parse::<f64>().ok())
                .is_some_and(|n| n <= 0.))
    {
        return Err(err(
            "budget_exceeded",
            "No authorized budget for paid usage",
        ));
    }
    let mut eligible = Vec::new();
    let mut rejected = Vec::new();
    let mut retry = None;
    let mut cause = None;
    for a in inventory(state, r, None).await? {
        let p = a["provider"].as_str().unwrap_or_default();
        let id = a["id"].as_str().unwrap_or_default();
        let cli = adapter(p)?;
        let explicit = requested == Some(id);
        let mut reason = a["reason"].as_str().map(String::from);
        let mut model = r.flag("--model");
        let paid = reason.as_deref() == Some("usage_exhausted")
            && a["usage"]["extraUsage"] == true
            && allow_paid;
        if paid {
            reason = None
        }
        if reason.is_none() {
            if let Some(name) =
                reviewer.filter(|name| !rows(&a["reviewers"]).any(|x| x.as_str() == Some(*name)))
            {
                reason = Some(format!("Reviewer {name} unavailable"));
            } else if let Some(tool) = r
                .flag("--tool")
                .filter(|name| !rows(&a["tools"]).any(|x| x.as_str() == Some(*name)))
            {
                reason = Some(format!("Tool {tool} unavailable"));
            } else if !matches!(role, "external-review" | "chat" | "worker" | "workflow")
                && cli.one_shot().yes().is_none()
            {
                reason = Some(format!("{role} unsupported"));
            } else if let Some(m) =
                model.filter(|m| !rows(&a["models"]).any(|x| x["id"].as_str() == Some(*m)))
            {
                if mode == "preferred" {
                    model = rows(&a["models"]).find_map(|x| x["id"].as_str());
                }
                if model.is_none() || mode != "preferred" {
                    reason = Some(format!("Model {m} unavailable"))
                }
            }
            if let Some(effort) = r.flag("--effort") {
                if !rows(&a["models"]).any(|m| {
                    model.is_none_or(|asked| m["id"] == asked)
                        && rows(&m["efforts"]).any(|e| e == effort || e["value"] == effort)
                }) {
                    reason = Some(format!("Effort {effort} unavailable"));
                }
            }
        }
        if let Some(why) = reason {
            if explicit {
                cause = Some(why.clone())
            }
            if let Some(at) = a["usage"]["retryAt"].as_str() {
                if retry.as_deref().is_none_or(|v: &str| v > at) {
                    retry = Some(at.to_string())
                }
            }
            rejected.push(
                json!({"provider":p,"account":id,"reason":why,"retryAt":a["usage"]["retryAt"]}),
            );
            continue;
        }
        let prefer = r.flag("--prefer");
        let remaining = a["usage"]["remainingPercent"].as_f64().unwrap_or(-1.);
        let load = a["busy"].as_u64().unwrap_or_default();
        let rank = (
            !explicit,
            paid,
            if prefer == Some("least-busy") {
                load
            } else {
                0
            },
            prefer.is_none() && a["default"] != true,
            (-remaining * 100.) as i64,
            load,
        );
        let mut explanation = if remaining < 0. {
            "Signed in, usage unknown".to_string()
        } else {
            format!("Signed in, {remaining}% remaining")
        };
        if let Some(asked) = r.flag("--model").filter(|m| Some(*m) != model) {
            explanation.push_str(&format!(", replacing unavailable model {asked}"))
        }
        eligible.push((
            rank,
            json!({"provider":p,"account":id,"model":model,"reason":explanation,"paid":paid,"reviewer":reviewer}),
        ));
    }
    eligible.sort_by_key(|(k, _)| *k);
    let mut alternatives: Vec<_> = eligible.into_iter().map(|(_, v)| v).collect();
    if alternatives.is_empty()
        || mode == "strict" && requested.is_some_and(|id| alternatives[0]["account"] != id)
    {
        let code = cause
            .as_deref()
            .filter(|s| mode == "strict" && !s.contains(' '))
            .unwrap_or("no_compatible_account");
        let mut e = err(code, "No eligible account for this request");
        e["reasons"] = json!(rejected);
        e["rejected"] = json!(rejected);
        e["alternatives"] = json!(alternatives);
        e["retryAt"] = json!(retry);
        e["nextCommand"] = json!("atelier account available");
        return Err(e);
    }
    let mut answer = alternatives.remove(0);
    answer["alternatives"] = json!(alternatives);
    answer["rejected"] = json!(rejected);
    Ok(answer)
}

async fn manage(state: &WorkbenchState, r: &Request, p: &str) -> Answer {
    let id = r.arg(0).unwrap_or(SYSTEM);
    if r.path == "account create" {
        let name = r
            .flag("--name")
            .or(r.arg(0))
            .ok_or_else(|| err("invalid_arguments", "Account name required"))?;
        return Ok(action(
            state,
            json!({"type":"profile.create","provider":p,"name":name}),
        )
        .await?["profile"]
            .take());
    }
    state.registry.account(p, Some(id)).map_err(failure)?;
    match r.path.as_str() {
        "account rename" => Ok(action(
            state,
            json!({"type":"profile.rename","provider":p,"profileId":id,"name":r.required(1)?}),
        )
        .await?["profile"]
            .take()),
        "account delete" => {
            r.required(0)?;
            action(
                state,
                json!({"type":"profile.delete","provider":p,"profileId":id}),
            )
            .await
        }
        "account logout" => {
            r.required(0)?;
            action(
                state,
                json!({"type":"provider.logout","provider":p,"profileId":id}),
            )
            .await
        }
        "account login" => {
            let mut progress = action(
                state,
                json!({"type":"profile.signin.start","provider":p,"profileId":id}),
            )
            .await?;
            for _ in 0..60 {
                if !progress["url"].is_null()
                    || !matches!(progress["state"].as_str(), Some("starting" | "downloading"))
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
                progress = action(
                    state,
                    json!({"type":"profile.signin.read","provider":p,"profileId":id}),
                )
                .await?;
            }
            if progress["state"] == "failed" {
                return Err(err("authentication_failed", "Provider sign-in failed"));
            }
            Ok(
                json!({"state":if progress["state"]=="signed-in"{"signed_in"}else{"needs_authentication"},"url":progress["url"],"provider":p,"account":id}),
            )
        }
        "account default" => {
            r.required(0)?;
            state
                .projects()
                .ok_or_else(|| failure("Settings unavailable"))?
                .set_setting(&default_key(p), Some(id))
                .map_err(failure)?;
            Ok(json!({"provider":p,"account":id,"default":true}))
        }
        "account copy" => {
            let to = r.required(1)?;
            let profiles = state.registry.accounts();
            profiles.account(p, Some(to)).map_err(failure)?;
            let defaults = profiles.defaults(p, Some(id)).map_err(failure)?;
            for (kind, value) in [
                ("model", defaults.model),
                ("effort", defaults.effort),
                ("permission", defaults.permission_mode),
            ] {
                action(
                    state,
                    json!({"type":"provider-defaults.write","provider":p,"profileId":to,"kind":kind,"value":value}),
                )
                .await?;
            }
            Ok(json!({"account":to,"settings":profiles.defaults(p,Some(to)).map_err(failure)?}))
        }
        _ => Err(err("unknown_command", &r.path)),
    }
}

pub(super) async fn run(state: &WorkbenchState, r: &Request) -> Answer {
    match r.path.as_str() {
        "provider list" => {
            let providers =
                futures::future::join_all(provider_cli::all().iter().copied().map(describe)).await;
            Ok(Value::Array(
                providers
                    .into_iter()
                    .filter(|p| r.has("--all") || p["installed"] == true)
                    .collect(),
            ))
        }
        "provider show" | "provider capabilities" => Ok(describe(adapter(r.required(0)?)?).await),
        "provider models" => {
            let p = adapter(r.required(0)?)?.about().id;
            let account = default_account(state, p);
            let id = r.flag("--account").or(account.as_deref()).unwrap_or(SYSTEM);
            state.registry.account(p, Some(id)).map_err(failure)?;
            Ok(model_list(state, p, id, &r.cwd, r.flag("--model")).await)
        }
        "provider defaults" | "provider settings" | "provider configure" | "provider update" => {
            let c = session(state, &r.actor).await?;
            let provider = adapter(r.flag("--provider").or(r.arg(0)).unwrap_or(&c.provider))?
                .about()
                .id;
            if r.path == "provider update" {
                return crate::workbench::app_cli::send(
                    reqwest::Method::POST,
                    &format!("/api/providers/{provider}/update"),
                    &[],
                    &r.input,
                )
                .await
                .map_err(failure);
            }
            let default = default_account(state, provider);
            let account = r.flag("--account").or(default.as_deref()).unwrap_or(SYSTEM);
            state
                .registry
                .account(provider, Some(account))
                .map_err(failure)?;
            let op = match r.path.as_str() {
                "provider defaults" => "provider-defaults.read",
                "provider settings" => "provider-settings.read",
                _ => "provider-settings.write",
            };
            let mut body = json!({"type":op,"provider":provider,"profileId":account,"scope":if r.has("--project"){"project"}else{"account"},"projectPath":c.project_path});
            if op == "provider-settings.write" {
                body["layer"] = json!(r.flag("--layer").ok_or_else(|| err(
                    "invalid_arguments",
                    "Specify a writable --layer from provider settings"
                ))?);
                body["patch"] = r.input.clone();
            }
            action(state, body).await
        }
        "account recommend" => recommend(state, r).await,
        "account list" | "account available" | "account refresh" => {
            let mut profiles = inventory(state, r, r.arg(0)).await?;
            if r.path == "account available" {
                profiles.retain(|p| p["available"] == true)
            }
            if r.path == "account refresh" {
                Box::pin(super::chats::release_held(state)).await;
            }
            Ok(Value::Array(profiles))
        }
        "account usage" if r.arg(0).is_none() => Ok(Value::Array(
            inventory(state, r, None)
                .await?
                .into_iter()
                .map(|p| json!({"provider":p["provider"],"account":p["id"],"usage":p["usage"]}))
                .collect(),
        )),
        "account wait" | "account show" | "account usage" => {
            let id = r.required(0)?;
            let deadline = tokio::time::Instant::now()
                + Duration::from_secs(
                    r.flag("--timeout")
                        .and_then(|x| x.parse::<u64>().ok())
                        .unwrap_or(60)
                        .min(86400),
                );
            loop {
                let mut views = inventory(state, r, Some(id)).await?;
                if views.len() > 1 {
                    return Err(err(
                        "ambiguous_account",
                        "Specify --provider to choose this account",
                    ));
                }
                let mut v = views
                    .pop()
                    .ok_or_else(|| err("not_found", "Unknown account"))?;
                if r.path == "account usage" {
                    return Ok(v["usage"].take());
                }
                if r.path != "account wait" || v["available"] == true {
                    return Ok(v);
                }
                if tokio::time::Instant::now() >= deadline {
                    return Err(err("timeout", "Account is still unavailable"));
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }
        _ => {
            let caller = session(state, &r.actor).await?;
            let p = adapter(r.flag("--provider").unwrap_or(&caller.provider))?
                .about()
                .id;
            manage(state, r, p).await
        }
    }
}

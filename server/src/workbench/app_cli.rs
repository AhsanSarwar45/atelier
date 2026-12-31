//! The commands an agent uses to read and change the app itself: its
//! workflows, chats, projects, worktrees, library and settings
//! (`src/commands.rs` lists each one).
//!
//! Every one goes through the running app on `ATELIER_PORT`, over the same
//! endpoints the screens use, so a change made here is checked, stored and
//! shown exactly as one made on a screen.

use crate::provider_cli::{self, CliAdapter, ProviderId};
use crate::workbench::cli::server_url;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// What the app responded, or why it refused.
async fn answered(request: reqwest::RequestBuilder) -> Result<Value, String> {
    let response = request.send().await.map_err(|error| format!("Could not reach Atelier: {error}"))?;
    let status = response.status();
    let body = response.text().await.map_err(|error| format!("Invalid response from Atelier: {error}"))?;
    let value = serde_json::from_str::<Value>(&body).unwrap_or(Value::String(body.clone()));
    if !status.is_success() {
        let reason = value["error"].as_str().map(str::to_string).unwrap_or(body);
        return Err(if reason.trim().is_empty() { format!("Atelier rejected the request ({status})") } else { reason });
    }
    Ok(value)
}

pub(crate) async fn get(path: &str, query: &[(&str, String)]) -> Result<Value, String> {
    answered(reqwest::Client::new().get(server_url(path)).query(query)).await
}

pub(crate) async fn send(method: reqwest::Method, path: &str, query: &[(&str, String)], body: &Value) -> Result<Value, String> {
    answered(reqwest::Client::new().request(method, server_url(path)).query(query).json(body)).await
}

async fn command(body: Value) -> Result<Value, String> {
    send(reqwest::Method::POST, "/api/workbench/command", &[], &body).await
}

/// The value after `flag`.
pub(crate) fn flag<'a>(rest: &'a [String], name: &str) -> Option<&'a str> {
    rest.iter().position(|word| word == name).and_then(|at| rest.get(at + 1)).map(String::as_str)
}

/// The words that are not flags or flag values.
pub(crate) fn positional(rest: &[String], valued: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        if valued.contains(&word.as_str()) {
            words.next();
        } else if !word.starts_with("--") {
            out.push(word.clone());
        }
    }
    out
}

/// JSON from `--input FILE`, or standard input.
pub(crate) fn input(rest: &[String]) -> Result<Value, String> {
    let text = match flag(rest, "--input") {
        Some(path) => std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?,
        None => {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).map_err(|error| format!("stdin: {error}"))?;
            text
        }
    };
    serde_json::from_str(&text).map_err(|error| format!("The input is not valid JSON: {error}"))
}

/// The project folder this command runs in: the main checkout of the git
/// repository around the current folder, so a worktree reaches its project.
pub(crate) fn project_root() -> Result<PathBuf, String> {
    let here = std::env::current_dir().map_err(|error| error.to_string())?;
    let common = crate::launch::git_blocking("git", &here)
        .ok()
        .and_then(|mut git| git.args(["rev-parse", "--path-format=absolute", "--git-common-dir"]).output().ok())
        .filter(|out| out.status.success())
        .map(|out| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()));
    let root = match common {
        Some(dir) if dir.file_name().is_some_and(|name| name == ".git") => dir.parent().map(Path::to_path_buf).unwrap_or(here),
        _ => here,
    };
    std::fs::canonicalize(&root).map_err(|error| format!("{}: {error}", root.display()))
}

fn same_folder(a: &str, b: &Path) -> bool {
    std::fs::canonicalize(a).is_ok_and(|a| a == b)
}

async fn projects() -> Result<Vec<Value>, String> {
    let listed = get("/api/projects", &[]).await?;
    Ok(listed.as_array().cloned().unwrap_or_default())
}

/// The registered project this command runs in.
async fn this_project() -> Result<(Value, PathBuf), String> {
    let root = project_root()?;
    let found = projects().await?.into_iter().find(|project| {
        project["path"].as_str().is_some_and(|path| same_folder(path, &root))
            || project["local_path"].as_str().is_some_and(|path| same_folder(path, &root))
    });
    found
        .map(|project| (project, root.clone()))
        .ok_or_else(|| format!("{} is not in a project Atelier knows. Add it in Atelier first.", root.display()))
}

fn path_text(path: &Path) -> String {
    path.display().to_string()
}

// ── workflows ───────────────────────────────────────────────────────────

async fn workflows_file(root: &Path) -> Result<Value, String> {
    get("/api/settings/workflows", &[("path", path_text(root))]).await
}

fn workflow_text(flow: &Value) -> String {
    let id = flow["id"].as_str().unwrap_or_default();
    let mut out = format!("Workflow \"{}\" ({id})\n", flow["name"].as_str().unwrap_or(id));
    let trigger = match flow["trigger"]["kind"].as_str() {
        Some("schedule") => format!("every {} minutes", flow["trigger"]["every_minutes"]),
        Some(kind) => kind.to_string(),
        None => "manual".into(),
    };
    out.push_str(&format!("Trigger: {trigger}. Enabled: {}\n", flow["enabled"].as_bool().unwrap_or(true)));
    for (at, stage) in flow["stages"].as_array().into_iter().flatten().enumerate() {
        let stage_id = stage["id"].as_str().unwrap_or_default();
        out.push_str(&format!(
            "  {}. {} ({stage_id}, {})\n",
            at + 1,
            stage["name"].as_str().unwrap_or(stage_id),
            stage["kind"].as_str().unwrap_or_default()
        ));
        for route in stage["routes"].as_array().into_iter().flatten() {
            out.push_str(&format!(
                "      {} → {}\n",
                route["outcome"].as_str().unwrap_or_default(),
                route["to"].as_str().unwrap_or_default()
            ));
        }
    }
    out
}

/// `atelier workflow list|show ID|save|delete|start|runs|stop`. `None` when
/// the command is one of the run's own (`show` without an ID, `done`, …).
pub async fn workflow(rest: &[String]) -> Option<Result<i32, String>> {
    let action = rest.first().map(String::as_str)?;
    let ids = positional(&rest[1..], &["--input", "--item"]);
    let result = match (action, ids.first()) {
        ("list", _) => workflow_list().await,
        ("show", Some(id)) => workflow_show(id, rest.iter().any(|word| word == "--json")).await,
        ("save", _) => workflow_save(rest).await,
        ("delete", Some(id)) => workflow_delete(id).await,
        ("delete", None) => Err("usage: atelier workflow delete ID".into()),
        ("start", Some(id)) => workflow_start(id, flag(rest, "--item")).await,
        ("start", None) => Err("usage: atelier workflow start ID [--item JSON]".into()),
        ("runs", _) => workflow_runs().await,
        ("stop", Some(run)) => workflow_stop(run).await,
        ("stop", None) => Err("usage: atelier workflow stop RUN".into()),
        _ => return None,
    };
    Some(result.map(|said| {
        println!("{}", said.trim_end());
        0
    }))
}

async fn workflow_list() -> Result<String, String> {
    let file = workflows_file(&project_root()?).await?;
    let flows = file["workflows"].as_array().cloned().unwrap_or_default();
    if flows.is_empty() {
        return Ok("No workflows in this project.".into());
    }
    Ok(flows
        .iter()
        .map(|flow| {
            format!(
                "{}  {}  ({} stages{})",
                flow["id"].as_str().unwrap_or_default(),
                flow["name"].as_str().unwrap_or_default(),
                flow["stages"].as_array().map_or(0, Vec::len),
                if flow["enabled"] == false { ", off" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

fn find_flow<'a>(file: &'a Value, id: &str) -> Result<&'a Value, String> {
    file["workflows"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|flow| flow["id"] == id)
        .ok_or_else(|| format!("No workflow called {id} in this project"))
}

/// One workflow, as text or as the JSON `save` takes back.
async fn workflow_show(id: &str, json: bool) -> Result<String, String> {
    let file = workflows_file(&project_root()?).await?;
    let flow = find_flow(&file, id)?;
    Ok(if json { serde_json::to_string_pretty(flow).unwrap_or_default() } else { workflow_text(flow) })
}

async fn write_workflows(root: &Path, revision: &Value, flows: Vec<Value>) -> Result<Value, String> {
    send(
        reqwest::Method::PUT,
        "/api/settings/workflows",
        &[("path", path_text(root))],
        &json!({"workflows": flows, "revision": revision}),
    )
    .await
}

async fn workflow_save(rest: &[String]) -> Result<String, String> {
    let flow = input(rest)?;
    let id = flow["id"].as_str().filter(|id| !id.trim().is_empty()).ok_or("A workflow needs an id")?.to_string();
    let root = project_root()?;
    let file = workflows_file(&root).await?;
    let mut flows = file["workflows"].as_array().cloned().unwrap_or_default();
    let replaced = match flows.iter_mut().find(|existing| existing["id"] == id.as_str()) {
        Some(existing) => {
            *existing = flow;
            true
        }
        None => {
            flows.push(flow);
            false
        }
    };
    write_workflows(&root, &file["revision"], flows).await?;
    Ok(format!("{} workflow {id}.", if replaced { "Replaced" } else { "Added" }))
}

async fn workflow_delete(id: &str) -> Result<String, String> {
    let root = project_root()?;
    let file = workflows_file(&root).await?;
    find_flow(&file, id)?;
    let flows = file["workflows"].as_array().into_iter().flatten().filter(|flow| flow["id"] != id).cloned().collect();
    write_workflows(&root, &file["revision"], flows).await?;
    Ok(format!("Deleted workflow {id}."))
}

fn run_line(run: &Value) -> String {
    let mut line = format!(
        "{}  {}  stage {}  {}",
        run["id"].as_str().unwrap_or_default(),
        run["workflow"].as_str().unwrap_or_default(),
        run["stage"].as_str().unwrap_or_default(),
        run["status"].as_str().unwrap_or_default()
    );
    if let Some(chat) = run["session"].as_str().or(run["sessionId"].as_str()) {
        line.push_str(&format!("  chat {chat}"));
    }
    line
}

async fn workflow_start(id: &str, item: Option<&str>) -> Result<String, String> {
    let (project, root) = this_project().await?;
    let item: Value = match item {
        Some(text) => serde_json::from_str(text).map_err(|error| format!("--item is not valid JSON: {error}"))?,
        None => json!({}),
    };
    let started = send(
        reqwest::Method::POST,
        "/api/workbench/workflow-runs",
        &[],
        &json!({"action": "start", "projectId": project["id"], "projectPath": path_text(&root), "workflow": id, "items": [item]}),
    )
    .await?;
    let runs: Vec<String> = started["runs"].as_array().into_iter().flatten().map(run_line).collect();
    Ok(format!("Started workflow {id}.\n{}", runs.join("\n")))
}

async fn workflow_runs() -> Result<String, String> {
    let root = project_root()?;
    let listed = get("/api/workbench/workflow-runs", &[("projectPath", path_text(&root))]).await?;
    let runs: Vec<String> = listed["runs"].as_array().into_iter().flatten().map(run_line).collect();
    Ok(if runs.is_empty() { "No workflow runs in this project.".into() } else { runs.join("\n") })
}

async fn workflow_stop(run: &str) -> Result<String, String> {
    let stopped = send(reqwest::Method::POST, "/api/workbench/workflow-runs", &[], &json!({"action": "stop", "run": run})).await?;
    Ok(run_line(&stopped["run"]))
}

// ── chats ───────────────────────────────────────────────────────────────

/// Commands under `atelier chat`.
pub async fn chat(rest: &[String]) -> Result<i32, String> {
    match rest.first().map(String::as_str) {
        Some("read") => crate::workbench::cli::chat(rest).await,
        Some("list") => {
            let all = rest.iter().any(|word| word == "--all");
            let root = project_root()?;
            let chats = get("/api/workbench/sessions", &[]).await?;
            let mine: Vec<&Value> = chats
                .as_array()
                .into_iter()
                .flatten()
                .filter(|chat| {
                    all || chat["projectPath"].as_str().is_some_and(|path| same_folder(path, &root))
                        || chat["cwd"].as_str().and_then(|cwd| std::fs::canonicalize(cwd).ok()).is_some_and(|cwd| cwd.starts_with(&root))
                })
                .collect();
            if mine.is_empty() {
                println!("No chats in this project.");
            }
            for chat in mine {
                let title = chat["title"].as_str().or(chat["name"].as_str()).unwrap_or("Untitled");
                println!(
                    "{}  {}  {}  {}",
                    chat["id"].as_str().unwrap_or_default(),
                    chat["state"].as_str().unwrap_or_default(),
                    chat["provider"].as_str().unwrap_or_default(),
                    title
                );
            }
            Ok(0)
        }
        Some("rename") => {
            let (Some(id), title) = (rest.get(1), rest[2.min(rest.len())..].join(" ")) else {
                return Err("usage: atelier chat rename ID TITLE".into());
            };
            if title.trim().is_empty() {
                return Err("usage: atelier chat rename ID TITLE".into());
            }
            command(json!({"type": "session.rename", "sessionId": id, "title": title})).await.map_err(|why| {
                if why.contains("no session") { format!("No chat {id}") } else { why }
            })?;
            println!("Renamed chat {id} to {title}.");
            Ok(0)
        }
        Some("reload") => {
            if rest.len() != 1 {
                return Err("usage: atelier chat reload".into());
            }
            let body = json!({"action": "reload", "session": this_chat("reload")?});
            let answer = send(reqwest::Method::POST, "/api/workbench/team", &[], &body).await?;
            if answer["pending"] == true {
                println!("Reload queued. End this turn after the current action finishes. Atelier will reload the agent and resume work automatically.");
            } else {
                println!("Agent reloaded.");
            }
            Ok(0)
        }
        Some("move") => move_chat(&rest[1..]).await,
        Some("send") => chat_send(&rest[1..]).await,
        Some("who") => chat_who(rest.iter().any(|word| word == "--all")).await,
        Some("help" | "--help" | "-h") => {
            print!("{}", crate::commands::area_help("chat"));
            Ok(0)
        }
        _ => Err(crate::commands::area_help("chat")),
    }
}

/// The chat this command runs in.
fn this_chat(command: &str) -> Result<String, String> {
    std::env::var("ATELIER_CHAT_SESSION_ID")
        .map_err(|_| format!("atelier chat {command} runs inside an Atelier chat (ATELIER_CHAT_SESSION_ID is not set)"))
}

const SEND_USAGE: &str = "usage: atelier chat send ID [--urgent | --queue] [--reply-to MSG] [--text TEXT | --message FILE | WORDS...]\n       (with none of them, the message is read from standard input)";

/// `atelier chat send`: message another chat (docs/designs/team-chats.md).
async fn chat_send(rest: &[String]) -> Result<i32, String> {
    let session = this_chat("send")?;
    let valued = ["--text", "--message", "--reply-to"];
    let words = positional(rest, &valued);
    let Some(to) = words.first() else { return Err(SEND_USAGE.into()) };
    let text = if let Some(text) = flag(rest, "--text") {
        text.to_string()
    } else if let Some(path) = flag(rest, "--message") {
        std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?
    } else if words.len() > 1 {
        words[1..].join(" ")
    } else if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        return Err(SEND_USAGE.into());
    } else {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).map_err(|error| format!("stdin: {error}"))?;
        text
    };
    let mut body = json!({"action": "send", "session": session, "to": to, "text": text});
    let (urgent, queue) = crate::workbench::cli::delivery_flags(rest)?;
    body["urgent"] = json!(urgent);
    body["queue"] = json!(queue);
    if let Some(asked) = flag(rest, "--reply-to") {
        body["replyTo"] = json!(asked);
    }
    let answer = send(reqwest::Method::POST, "/api/workbench/team", &[], &body).await?;
    let done = match answer["delivery"].as_str() {
        Some("interrupted") => "Interrupted.",
        Some("queued" | "stopped") => "Queued.",
        Some("afterToolCall") => "Sent; it reads it after its current tool call.",
        _ => "Sent.",
    };
    println!("{done} Message {} to chat {}.", answer["messageId"].as_str().unwrap_or_default(), to);
    if let Some(note) = answer["note"].as_str() {
        println!("{note}");
    }
    Ok(0)
}

/// `atelier chat who`: the other active chats of this chat's project.
async fn chat_who(all: bool) -> Result<i32, String> {
    let session = this_chat("who")?;
    let answer = send(reqwest::Method::POST, "/api/workbench/team", &[], &json!({"action": "who", "session": session, "all": all})).await?;
    let chats = answer["chats"].as_array().cloned().unwrap_or_default();
    if chats.is_empty() {
        println!("No other active chats in this project.");
        return Ok(0);
    }
    let here = answer["you"]["cwd"].as_str().unwrap_or_default();
    for chat in &chats {
        let cwd = chat["cwd"].as_str().unwrap_or_default();
        let place = if cwd == here { "this folder".to_string() } else { cwd.to_string() };
        let mut line = format!(
            "{}  {}  {}  \"{}\"  in {place}",
            chat["id"].as_str().unwrap_or_default(),
            chat["state"].as_str().unwrap_or_default(),
            chat["provider"].as_str().unwrap_or_default(),
            chat["title"].as_str().unwrap_or("Untitled"),
        );
        if let Some(parent) = chat["parent"].as_str().filter(|_| chat["worker"] == true) {
            line.push_str(&format!("  (worker of {parent})"));
        }
        println!("{line}");
        let files: Vec<&str> = chat["files"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !files.is_empty() {
            println!("    edited lately: {}", files.join(", "));
        }
    }
    println!("Message one with: atelier tool chat send ID --text \"...\"");
    Ok(0)
}

const MOVE_USAGE: &str = "usage: atelier chat move NAME|PATH   (an existing worktree of this project)\n       atelier chat move --new BRANCH [--name NAME]   (a new worktree on a new branch)";

/// `atelier chat move`: this chat moves to another worktree of its project
/// when the current turn ends, and is then told where it works.
async fn move_chat(rest: &[String]) -> Result<i32, String> {
    let session = std::env::var("ATELIER_CHAT_SESSION_ID")
        .ok()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "ATELIER_CHAT_SESSION_ID is not set: `atelier chat move` moves the chat it runs in".to_string())?;
    let mut body = json!({"type": "session.move", "sessionId": session, "whenIdle": true});
    match rest.first().map(String::as_str) {
        Some("--new") => {
            let branch = rest.get(1).filter(|branch| !branch.starts_with("--")).ok_or_else(|| MOVE_USAGE.to_string())?;
            let mut new = json!({"branch": branch});
            if let Some(at) = rest.iter().position(|word| word == "--name") {
                new["name"] = json!(rest.get(at + 1).ok_or_else(|| MOVE_USAGE.to_string())?);
            }
            body["newWorktree"] = new;
        }
        Some(place) if !place.starts_with("--") => {
            let found = std::fs::canonicalize(place).ok().filter(|path| path.is_dir());
            let path = match found {
                Some(path) => path_text(&path),
                None => {
                    let trees = worktrees(&project_root()?).await?;
                    trees
                        .iter()
                        .find(|tree| tree["name"].as_str() == Some(place) || tree["branch"].as_str() == Some(place))
                        .and_then(|tree| tree["path"].as_str())
                        .map(str::to_string)
                        .ok_or_else(|| format!("This project has no worktree called {place}. `atelier worktree list` lists them."))?
                }
            };
            body["cwd"] = json!(path);
        }
        _ => return Err(MOVE_USAGE.into()),
    }
    let moved = command(body).await?;
    let cwd = moved["cwd"].as_str().unwrap_or_default();
    if moved["pending"] == true {
        println!("This chat moves to {cwd} when this turn ends. End your reply now; you will be told when you are there.");
    } else {
        println!("This chat now works in {cwd}.");
    }
    Ok(0)
}

// ── projects and worktrees ──────────────────────────────────────────────

fn project_line(project: &Value) -> String {
    format!(
        "{}  {}  {}{}",
        project["id"].as_str().unwrap_or_default(),
        project["name"].as_str().unwrap_or_default(),
        project["local_path"].as_str().or(project["path"].as_str()).unwrap_or_default(),
        if project["archived_at"].is_null() { "" } else { "  (archived)" }
    )
}

/// Refuse malformed targets before falling back to the current project.
pub(crate) fn project_id_arg(args: &[String], write: bool) -> Result<Option<&str>, String> {
    let mut id = None;
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--json" => {}
            "--input" if write => {
                words.next().ok_or("--input requires a file")?;
            }
            unknown if unknown.starts_with('-') => return Err(format!("Unknown option {unknown}")),
            value if id.is_none() && !value.is_empty() => id = Some(value),
            _ => return Err("Expected one project ID".into()),
        }
    }
    Ok(id)
}

async fn selected_project(rest: &[String]) -> Result<Value, String> {
    match project_id_arg(&rest[1..], rest[0] == "set")? {
        Some(id) => projects().await?.into_iter()
            .find(|project| project["id"] == id)
            .ok_or_else(|| format!("Unknown project ID {id}")),
        None => this_project().await.map(|(project, _)| project),
    }
}

/// `atelier project list|show|set`.
pub async fn project(rest: &[String]) -> Result<i32, String> {
    let json_mode = rest.iter().any(|word| word == "--json");
    match rest.first().map(String::as_str) {
        Some("list") => {
            let listed = projects().await?;
            if json_mode {
                println!("{}", json!(listed));
                return Ok(0);
            }
            if listed.is_empty() {
                println!("No projects.");
            }
            listed.iter().for_each(|project| println!("{}", project_line(project)));
            Ok(0)
        }
        Some("show") => {
            let mut project = selected_project(rest).await?;
            let id = project["id"].as_str().unwrap_or_default();
            let settings = get(&format!("/api/projects/{id}/settings"), &[]).await?;
            if json_mode {
                project["summary"] = settings["manifest"]["project"]["summary"].clone();
                project["settings"] = settings;
                println!("{project}");
            } else {
                println!("{}", project_line(&project));
                println!("{}", serde_json::to_string_pretty(&settings).unwrap_or_default());
            }
            Ok(0)
        }
        Some("set") => {
            let project = selected_project(rest).await?;
            let changes = input(rest)?;
            let settings = format!("/api/projects/{}/settings", project["id"].as_str().unwrap_or_default());
            let body = changed_settings(&get(&settings, &[]).await?, changes)?;
            let saved = send(reqwest::Method::PATCH, &settings, &[], &json!(body)).await?;
            println!("{}", serde_json::to_string_pretty(&saved).unwrap_or_default());
            Ok(0)
        }
        _ => Err(crate::commands::area_help("project")),
    }
}

/// The body that saves `changes`, in the shape `project show` prints, over the
/// `current` settings. A field left out stays as it is and `null` clears it. A
/// field that does not exist is refused, since the server would drop it.
pub(crate) fn changed_settings(
    current: &Value,
    changes: Value,
) -> Result<crate::routes::projects::UpdateSettingsInput, String> {
    let Value::Object(mut changes) = changes else {
        return Err("The input must be a JSON object like the one `atelier project show` prints.".into());
    };
    changes.remove("path");
    let instructions = match changes.remove("instructions") {
        None => current["instructions"].as_str().unwrap_or_default().to_owned(),
        Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text,
        Some(_) => return Err("instructions must be text".into()),
    };
    let wanted = changes.remove("manifest").unwrap_or_else(|| json!({}));
    if let Some(name) = changes.keys().next() {
        return Err(format!("There is no project setting {name}. The input holds \"manifest\" and \"instructions\"."));
    }
    let mut manifest = current["manifest"].clone();
    merge(&mut manifest, &wanted);
    let manifest: crate::project_manifest::ProjectManifest =
        serde_json::from_value(manifest).map_err(|error| format!("manifest: {error}"))?;
    let body = serde_json::to_value(&manifest).map_err(|error| error.to_string())?;
    if let Some(name) = missing_from(&body, &wanted, "manifest") {
        return Err(format!("There is no project setting {name}."));
    }
    Ok(crate::routes::projects::UpdateSettingsInput { manifest, instructions })
}

/// Applies a JSON merge patch (RFC 7396).
fn merge(target: &mut Value, patch: &Value) {
    let Value::Object(patch) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = json!({});
    }
    for (name, value) in patch {
        if value.is_null() {
            if let Some(fields) = target.as_object_mut() { fields.remove(name); }
        } else {
            merge(&mut target[name.as_str()], value);
        }
    }
}

/// Check keys as well as values. A merge removes nulls before deserialization,
/// and the manifest omits empty optional fields when serialized.
fn missing_from(saved: &Value, wanted: &Value, path: &str) -> Option<String> {
    match wanted {
        Value::Object(fields) => fields.iter().find_map(|(name, value)| {
            let child = format!("{path}.{name}");
            let optional = matches!((path, name.as_str()),
                ("manifest", "tasks" | "chat_name")
                | ("manifest.tasks", "visual_files" | "harness" | "test_command")
                | ("manifest.chat_name", "parts"));
            if !optional && saved.get(name).is_none() {
                return Some(child);
            }
            missing_from(&saved[name], value, &child)
        }),
        Value::Array(items) => items.iter().enumerate()
            .find_map(|(at, value)| missing_from(&saved[at], value, &format!("{path}[{at}]"))),
        _ => None,
    }
}

async fn worktrees(root: &Path) -> Result<Vec<Value>, String> {
    let listed = command(json!({"type": "worktrees.list", "projectPath": path_text(root)})).await?;
    Ok(listed["trees"].as_array().cloned().unwrap_or_default())
}

/// `atelier worktree list|delete`.
pub async fn worktree(rest: &[String]) -> Result<i32, String> {
    let root = project_root()?;
    match (rest.first().map(String::as_str), rest.get(1)) {
        (Some("list"), _) => {
            for tree in worktrees(&root).await? {
                let chats = tree["chats"].as_array().map_or(0, Vec::len);
                println!(
                    "{}  {}{}{}  {} chats",
                    tree["path"].as_str().unwrap_or_default(),
                    tree["branch"].as_str().unwrap_or("(detached)"),
                    if tree["isMain"] == true { "  main" } else { "" },
                    if tree["dirty"] == true { "  uncommitted changes" } else { "" },
                    chats
                );
            }
            Ok(0)
        }
        (Some("delete"), Some(path)) => {
            let target = std::fs::canonicalize(path).map_err(|error| format!("{path}: {error}"))?;
            let tree = worktrees(&root)
                .await?
                .into_iter()
                .find(|tree| tree["path"].as_str().is_some_and(|tree_path| same_folder(tree_path, &target)))
                .ok_or_else(|| format!("{path} is not a worktree of this project"))?;
            if tree["isMain"] == true {
                return Err(format!("{path} is the project's main checkout, not a worktree to delete"));
            }
            let force = rest.iter().any(|word| word == "--force");
            let deleted = command(json!({"type": "worktree.delete", "projectPath": path_text(&root), "path": path_text(&target), "force": force})).await?;
            let moved = deleted["moved"].as_array().map_or(0, Vec::len);
            println!("Deleted worktree {path}.{}", if moved > 0 { format!(" {moved} chats moved to the project folder.") } else { String::new() });
            Ok(0)
        }
        (Some("delete"), None) => Err("usage: atelier worktree delete PATH [--force]".into()),
        _ => Err(crate::commands::area_help("worktree")),
    }
}

// ── library ─────────────────────────────────────────────────────────────

fn scope_query(scope: &str, root: &Path) -> Result<Vec<(&'static str, String)>, String> {
    match scope {
        "global" => Ok(vec![]),
        "project" => Ok(vec![("path", path_text(root))]),
        other => Err(format!("--scope is global or project, not {other}")),
    }
}

/// `atelier library list|show|save|delete`.
pub async fn library(rest: &[String]) -> Result<i32, String> {
    let root = project_root()?;
    let ids = positional(&rest[1.min(rest.len())..], &["--scope", "--input"]);
    match rest.first().map(String::as_str) {
        Some("list") => {
            let query = scope_query(flag(rest, "--scope").unwrap_or("project"), &root)?;
            let library = get("/api/settings/library", &query).await?;
            for row in library["resolved"]["items"].as_array().into_iter().flatten() {
                println!(
                    "{}  {}  {}  {}  {}",
                    row["item"]["id"].as_str().unwrap_or_default(),
                    row["item"]["kind"].as_str().unwrap_or_default(),
                    row["source"].as_str().unwrap_or_default(),
                    row["state"].as_str().unwrap_or_default(),
                    row["item"]["name"].as_str().unwrap_or_default()
                );
            }
            Ok(0)
        }
        Some("show") => {
            let id = ids.first().ok_or("usage: atelier library show ID")?;
            let library = get("/api/settings/library", &[("path", path_text(&root))]).await?;
            let row = library["resolved"]["items"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|row| row["item"]["id"] == id.as_str())
                .ok_or_else(|| format!("No library item {id} here"))?;
            let item = &row["item"];
            println!(
                "{} ({}, {}, {})\n{}\n\n{}",
                item["name"].as_str().unwrap_or_default(),
                item["kind"].as_str().unwrap_or_default(),
                row["source"].as_str().unwrap_or_default(),
                row["state"].as_str().unwrap_or_default(),
                item["description"].as_str().unwrap_or_default(),
                item["content"].as_str().unwrap_or_default()
            );
            for name in item["resources"].as_object().into_iter().flatten().map(|(name, _)| name) {
                println!("resource: {name}");
            }
            Ok(0)
        }
        Some(action @ ("save" | "delete")) => {
            let scope = flag(rest, "--scope").ok_or_else(|| format!("atelier library {action} needs --scope global|project"))?;
            let query = scope_query(scope, &root)?;
            let current = get("/api/settings/library", &query).await?;
            let mut library = current["library"].clone();
            let items = library["items"].as_array_mut().ok_or("The library has no item list")?;
            let said = if action == "save" {
                let item = input(rest)?;
                for field in ["id", "name", "kind", "content"] {
                    if !item[field].is_string() {
                        return Err(format!("A library item needs {field} (id, name, kind and content are required)"));
                    }
                }
                let id = item["id"].as_str().unwrap_or_default().to_string();
                match items.iter_mut().find(|existing| existing["id"] == id.as_str()) {
                    Some(existing) => *existing = item,
                    None => items.push(item),
                }
                format!("Saved library item {id}.")
            } else {
                let id = ids.first().ok_or("usage: atelier library delete ID --scope global|project")?;
                let before = items.len();
                items.retain(|existing| existing["id"] != id.as_str());
                if items.len() == before {
                    return Err(format!("No library item {id} in the {scope} library"));
                }
                format!("Deleted library item {id}.")
            };
            send(
                reqwest::Method::PUT,
                "/api/settings/library",
                &query,
                &json!({"library": library, "revision": current["revision"], "source_revision": current["source_revision"]}),
            )
            .await?;
            println!("{said}");
            Ok(0)
        }
        _ => Err(crate::commands::area_help("library")),
    }
}

// ── settings ────────────────────────────────────────────────────────────

/// The settings an agent may read and change, and what each holds.
const SETTINGS: &[(&str, &str)] = &[
    ("new-chat", "the provider, model and options a new chat starts with"),
    ("search", "the agent that answers AI chat search"),
    ("memory", "the app's memory limit"),
    ("update", "how the app updates itself"),
    ("commit-message", "the agent that writes commit messages"),
    ("limits", "resuming chats after a usage limit"),
];

fn setting(name: &str) -> Result<&'static str, String> {
    if name == "remote" {
        return Err("Remote access is the user's to change, in Settings > Access > Remote access".into());
    }
    SETTINGS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(known, _)| *known)
        .ok_or_else(|| format!("No settings called {name}. Run `atelier settings list`."))
}

/// `atelier settings list|get|set`.
pub async fn settings(rest: &[String]) -> Result<i32, String> {
    match (rest.first().map(String::as_str), rest.get(1)) {
        (Some("list"), _) => {
            SETTINGS.iter().for_each(|(name, what)| println!("{name:<16}{what}"));
            Ok(0)
        }
        (Some("get"), Some(name)) => {
            let value = get(&format!("/api/settings/{}", setting(name)?), &[]).await?;
            println!("{}", serde_json::to_string_pretty(&value).unwrap_or_default());
            Ok(0)
        }
        (Some("set"), Some(name)) => {
            let name = setting(name)?;
            let value = send(reqwest::Method::PUT, &format!("/api/settings/{name}"), &[], &input(rest)?).await?;
            println!("{}", serde_json::to_string_pretty(&value).unwrap_or_default());
            Ok(0)
        }
        (Some(action @ ("get" | "set")), None) => Err(format!("usage: atelier settings {action} NAME")),
        _ => Err(crate::commands::area_help("settings")),
    }
}

// ── app controls ────────────────────────────────────────────────────────

/// The provider a command is about: `--provider NAME`, else the one of the chat
/// it runs in, else the one new chats start with.
async fn provider(rest: &[String]) -> Result<&'static dyn CliAdapter, String> {
    if let Some(cli) = flag(rest, "--provider").and_then(provider_cli::called) {
        return Ok(cli);
    }
    let id = match (flag(rest, "--provider"), std::env::var(super::memory::CHAT_ENV)) {
        (Some(unknown), _) => Some(unknown.to_string()),
        (None, Ok(chat)) => get(&format!("/api/workbench/session/{chat}"), &[]).await?["provider"].as_str().map(str::to_string),
        (None, Err(_)) => get("/api/settings/new-chat", &[]).await?["provider"].as_str().map(str::to_string),
    };
    match id {
        Some(id) => Ok(provider_cli::find(&ProviderId::stored(&id))?),
        None => provider_cli::first_available().await.ok_or_else(|| "No provider is installed.".to_string()),
    }
}

/// The account a command is about: `--account ID`, else the account of the
/// chat it runs in, else the added account the provider's folder is that of
/// (`…/profiles/PROVIDER/ID`), else the system one. A chat on a named account
/// must not read or change the system account's servers and plugins.
async fn account(rest: &[String], cli: &dyn CliAdapter) -> Result<String, String> {
    if let Some(id) = flag(rest, "--account") {
        return Ok(id.to_string());
    }
    let provider = cli.about().id;
    if let Ok(chat) = std::env::var(super::memory::CHAT_ENV) {
        let session = get(&format!("/api/workbench/session/{chat}"), &[]).await?;
        if session["provider"] == provider {
            return Ok(session["profile"].as_str().unwrap_or(crate::workbench::profiles::SYSTEM).to_string());
        }
    }
    let folder = directories::UserDirs::new().and_then(|dirs| Some(cli.accounts().yes()?.system_folder(dirs.home_dir())));
    Ok(chat_account(provider, folder))
}

fn chat_account(provider: &str, dir: Option<PathBuf>) -> String {
    dir.as_deref()
        .filter(|dir| {
            let parent = dir.parent();
            parent.and_then(Path::file_name).is_some_and(|name| name == provider)
                && parent.and_then(Path::parent).and_then(Path::file_name).is_some_and(|name| name == "profiles")
        })
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| crate::workbench::profiles::SYSTEM.to_string())
}

fn params(words: &[String]) -> Result<serde_json::Map<String, Value>, String> {
    words
        .iter()
        .map(|word| {
            word.split_once('=')
                .map(|(name, value)| (name.to_string(), Value::String(value.to_string())))
                .ok_or_else(|| format!("{word} is not NAME=VALUE"))
        })
        .collect()
}

/// `atelier app controls|find|show`.
pub async fn app(rest: &[String]) -> Result<i32, String> {
    use crate::workbench::controls;
    let json = rest.iter().any(|word| word == "--json");
    let words = positional(rest, &[]);
    match words.first().map(String::as_str) {
        Some("controls") => {
            // `scripts/app-controls.mjs` writes the screens' list from this.
            let all = if rest.iter().any(|word| word == "--for-screens") {
                controls::for_screens()
            } else if !json || rest.iter().any(|word| word == "--resolved") {
                controls::list()
            } else {
                controls::inventory()
            };
            if json {
                println!("{}", serde_json::to_string(&all).unwrap_or_default());
            } else {
                for one in &all {
                    println!("{:<30}{}", one["id"].as_str().unwrap_or_default(), one["summary"].as_str().unwrap_or_default());
                }
            }
            Ok(0)
        }
        Some("find") => {
            let question = words[1..].join(" ");
            if question.trim().is_empty() {
                return Err("usage: atelier app find TEXT".into());
            }
            let found: Vec<Value> = controls::find(&question).into_iter().take(5).collect();
            if json {
                println!("{}", serde_json::to_string_pretty(&found).unwrap_or_default());
                return Ok(0);
            }
            if found.is_empty() {
                println!("Nothing in the app matches. Run `atelier app controls` to see every control.");
                return Ok(1);
            }
            for one in &found {
                println!("{}  {}", one["id"].as_str().unwrap_or_default(), one["summary"].as_str().unwrap_or_default());
                println!("    page: {}", one["link"].as_str().unwrap_or_default());
                for action in one["actions"].as_array().into_iter().flatten() {
                    let who = match action["actor"].as_str() {
                        Some("agent") => "you may run",
                        Some("confirm") => "the user confirms",
                        _ => "the user does",
                    };
                    println!("    {}: {} ({who})", action["label"].as_str().unwrap_or_default(), action["command"].as_str().unwrap_or_default());
                }
            }
            println!("Hand the user a control with `atelier app show CONTROL NAME=VALUE`.");
            Ok(0)
        }
        Some("show") => {
            let id = words.get(1).ok_or("usage: atelier app show CONTROL [NAME=VALUE ...]")?;
            let mut params = params(&words[2..])?;
            // A control about one account is about the chat's own unless named.
            let takes_account = controls::control(id)
                .is_some_and(|one| one["params"].as_array().into_iter().flatten().any(|p| p["name"] == "account"));
            if let (true, None, Some(provider)) = (takes_account, params.get("account"), params.get("provider").and_then(Value::as_str)) {
                let account = account(&[], provider_cli::find(&ProviderId::stored(provider))?).await?;
                params.insert("account".into(), json!(account));
            }
            print!("{}", controls::handed_over(id, &params, "Shown in the chat.")?);
            Ok(0)
        }
        _ => Err(crate::commands::area_help("app")),
    }
}

/// `atelier mcp list|login|logout`. Signing in and out are the user's:
/// both hand them the server's control rather than act.
pub async fn mcp(rest: &[String]) -> Result<i32, String> {
    let words = positional(rest, &["--provider", "--account"]);
    match (words.first().map(String::as_str), words.get(1)) {
        (Some("list"), _) => {
            let (provider, account) = mcp_account(rest).await?;
            let listed = command(json!({ "type": "mcp.list", "provider": provider, "scope": "account", "profileId": account })).await?;
            if rest.iter().any(|word| word == "--json") {
                println!("{}", serde_json::to_string_pretty(&listed["servers"]).unwrap_or_default());
                return Ok(0);
            }
            for server in listed["servers"].as_array().into_iter().flatten() {
                let auth = match server["auth"].as_str() {
                    Some("signedIn") => "signed in",
                    Some("notSignedIn") => "not signed in",
                    Some("expired") => "sign-in expired",
                    _ => "",
                };
                println!("{:<32}{:<8}{auth}", server["id"].as_str().unwrap_or_default(), server["transport"].as_str().unwrap_or_default());
            }
            Ok(0)
        }
        (Some(action @ ("login" | "logout")), Some(id)) => {
            let (provider, account) = mcp_account(rest).await?;
            let mut params = serde_json::Map::new();
            params.insert("provider".into(), json!(provider));
            params.insert("id".into(), json!(id));
            params.insert("account".into(), json!(account));
            let why = if action == "login" {
                format!("Sign-in to {id} requires the user: the sign-in is shown in the chat.")
            } else {
                format!("Signing out of {id} needs the user's OK: the sign-out is shown in the chat.")
            };
            print!("{}", crate::workbench::controls::handed_over("mcp.server", &params, &why)?);
            Ok(0)
        }
        (Some(action @ ("login" | "logout")), None) => Err(format!("usage: atelier mcp {action} ID [--provider PROVIDER]")),
        _ => Err(crate::commands::area_help("mcp")),
    }
}

/// The provider and account an `atelier mcp` command is about, refused for a
/// provider without MCP servers.
async fn mcp_account(rest: &[String]) -> Result<(&'static str, String), String> {
    let cli = provider(rest).await?;
    cli.mcp().or_refuse()?;
    Ok((cli.about().id, account(rest, cli).await?))
}

/// `atelier plugin list|enable|disable`.
pub async fn plugin(rest: &[String]) -> Result<i32, String> {
    let words = positional(rest, &["--provider", "--account"]);
    match (words.first().map(String::as_str), words.get(1)) {
        (Some("list"), _) => {
            let (provider, account) = plugin_account(rest).await?;
            let listed = command(json!({ "type": "extensions.list", "provider": provider, "scope": "account", "profileId": account })).await?;
            let plugins: Vec<Value> = listed["kinds"].as_array().into_iter().flatten()
                .filter(|kind| kind["kind"] == "plugins")
                .flat_map(|kind| kind["items"].as_array().cloned().unwrap_or_default())
                .collect();
            if rest.iter().any(|word| word == "--json") {
                println!("{}", serde_json::to_string_pretty(&plugins).unwrap_or_default());
                return Ok(0);
            }
            for one in &plugins {
                let on = if one["enabled"] == false { "off" } else { "on" };
                println!("{:<40}{on}", one["id"].as_str().unwrap_or_default());
            }
            Ok(0)
        }
        (Some(action @ ("enable" | "disable")), Some(id)) => {
            let (provider, account) = plugin_account(rest).await?;
            let enabled = action == "enable";
            command(json!({ "type": "plugin.set-enabled", "provider": provider, "scope": "account", "profileId": account, "id": id, "enabled": enabled })).await?;
            println!("{id} is {}", if enabled { "on" } else { "off" });
            Ok(0)
        }
        (Some(action @ ("enable" | "disable")), None) => Err(format!("usage: atelier plugin {action} ID [--provider PROVIDER]")),
        _ => Err(crate::commands::area_help("plugin")),
    }
}

/// The provider and account an `atelier plugin` command is about, refused for
/// a provider without plugins.
async fn plugin_account(rest: &[String]) -> Result<(&'static str, String), String> {
    let cli = provider(rest).await?;
    cli.plugins().or_refuse()?;
    Ok((cli.about().id, account(rest, cli).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_on_a_named_account_speaks_for_that_account() {
        let named = PathBuf::from("/data/atelier/profiles/claude/tapforce");
        assert_eq!(chat_account("claude", Some(named.clone())), "tapforce");
        // Another provider's folder, the system folder, or none: the system account.
        assert_eq!(chat_account("codex", Some(named)), "system");
        assert_eq!(chat_account("claude", Some(PathBuf::from("/home/me/.claude"))), "system");
        assert_eq!(chat_account("claude", None), "system");
    }

    #[tokio::test]
    async fn an_account_flag_names_the_account() {
        let rest = vec!["list".to_string(), "--account".to_string(), "work".to_string()];
        assert_eq!(account(&rest, crate::provider_cli::adapter("claude")).await.unwrap(), "work");
    }
}

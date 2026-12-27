//! Installed-tool inventory.

use axum::{extract::Path, http::StatusCode, Extension, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::broadcast;

use crate::db::Database;
use crate::provider_cli::{self, CliAdapter};

#[derive(Clone)]
pub struct BootstrapBus(pub broadcast::Sender<Value>);

pub fn bootstrap_bus() -> BootstrapBus {
    let (sender, _) = broadcast::channel(64);
    BootstrapBus(sender)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolStatus {
    tool: &'static str,
    required_for: String,
    found: bool,
    path: Option<String>,
    version: Option<String>,
    ok: bool,
    hint: String,
}

/// One program the app starts.
struct Tool {
    name: &'static str,
    required_for: String,
    hint: String,
    /// The provider whose program it is.
    provider: Option<&'static dyn CliAdapter>,
}

impl Tool {
    fn at(&self) -> Option<PathBuf> {
        match (self.provider, self.name) {
            (Some(cli), _) => provider_cli::installed_at(cli),
            (None, "browser") => crate::workbench::browser::browser_executable(),
            (None, name) => super::find_tool(name, &[]),
        }
    }
}

fn tools() -> Vec<Tool> {
    let mut tools = vec![Tool {
        name: "git",
        required_for: "version control".into(),
        hint: "Install Git from https://git-scm.com/downloads.".into(),
        provider: None,
    }];
    tools.extend(provider_cli::all().iter().filter_map(|cli| {
        let about = cli.about();
        let install = if cli.accounts().yes().is_some() { "Install and sign in" } else { "Install it" };
        Some(Tool {
            name: about.program.as_ref()?.name,
            required_for: format!("{} chats", about.name),
            hint: format!("{install} at {}.", about.install_page),
            provider: Some(*cli),
        })
    }));
    tools.push(Tool {
        name: "browser",
        required_for: "each chat's private Chrome and screen checks".into(),
        hint: "Install Chrome, Chromium, or Edge to use the browser and capture evidence.".into(),
        provider: None,
    });
    tools
}

fn key(tool: &str) -> String { format!("tool.{tool}.path") }

async fn inspect(tool: Tool) -> ToolStatus {
    let path = tool.at();
    let releases = tool.provider.and_then(|cli| cli.releases().yes());
    let version = if let Some(program) = path.as_ref() {
        tokio::time::timeout(std::time::Duration::from_secs(3),
            crate::launch::command(crate::launch::Purpose::Probe, program).arg("--version").output()).await.ok().and_then(Result::ok)
            .map(|output| {
                let text = if output.stdout.is_empty() { &output.stderr } else { &output.stdout };
                let printed = String::from_utf8_lossy(text).trim().to_string();
                releases.and_then(|releases| releases.version(&printed)).unwrap_or(printed)
            })
            .filter(|text| !text.is_empty())
    } else { None };
    ToolStatus {
        tool: tool.name, required_for: tool.required_for, found: path.is_some(), ok: path.is_some(),
        path: path.map(|path| path.display().to_string()), version, hint: tool.hint,
    }
}

/// Start each program from the file the user chose for it, where they did.
pub fn use_chosen_programs(db: &Database) {
    for tool in tools() {
        if let Ok(path) = db.setting(&key(tool.name)) {
            super::set_tool_override(tool.name, path.map(PathBuf::from));
        }
    }
}

pub async fn read(Extension(db): Extension<Arc<Database>>) -> Json<Vec<ToolStatus>> {
    use_chosen_programs(&db);
    Json(futures::future::join_all(tools().into_iter().map(inspect)).await)
}

#[derive(Deserialize)]
pub struct ToolChoice { path: Option<String> }


pub async fn choose(
    Path(tool): Path<String>, Extension(db): Extension<Arc<Database>>, Json(choice): Json<ToolChoice>,
) -> (StatusCode, Json<Value>) {
    if !tools().iter().any(|known| known.name == tool) {
        return (StatusCode::NOT_FOUND, Json(json!({"error":"Unknown tool"})));
    }
    let chosen = choice.path.map(|path| path.trim().to_string()).filter(|path| !path.is_empty());
    if let Some(path) = chosen.as_ref() {
        let candidate = PathBuf::from(path);
        if !super::runnable(&candidate) {
            return (StatusCode::BAD_REQUEST, Json(json!({"error":format!("{} is not an executable file", candidate.display())})));
        }
    }
    if let Err(error) = db.set_setting(&key(&tool), chosen.as_deref()) {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error":error.to_string()})));
    }
    super::set_tool_override(&tool, chosen.map(PathBuf::from));
    (StatusCode::OK, Json(json!({"ok":true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_bootstrap_reports_every_real_external_dependency() {
        let tools = tools();
        assert_eq!(tools.iter().map(|tool| tool.name).collect::<Vec<_>>(),
            ["git", "claude", "codex", "browser"]);
        assert!(tools.iter().all(|tool| !matches!(tool.name, "node" | "npm" | "python" | "python3")));
    }
}

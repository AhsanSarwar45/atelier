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
    /// What to call it on the screen.
    name: &'static str,
    install_url: &'static str,
    required_for: String,
    found: bool,
    path: Option<String>,
    version: Option<String>,
    ok: bool,
    hint: String,
}

/// One program the app starts.
struct Tool {
    /// The program, as it is typed.
    program: &'static str,
    name: &'static str,
    install_url: &'static str,
    required_for: String,
    hint: String,
    /// The provider whose program it is.
    provider: Option<&'static dyn CliAdapter>,
}

fn tools() -> Vec<Tool> {
    let mut tools = vec![Tool {
        program: "git",
        name: "Git",
        install_url: "https://git-scm.com/downloads",
        required_for: "version control".into(),
        hint: "Install Git from https://git-scm.com/downloads.".into(),
        provider: None,
    }];
    tools.extend(provider_cli::all().iter().filter_map(|cli| {
        let about = cli.about();
        let install = if cli.accounts().yes().is_some() { "Install and sign in" } else { "Install it" };
        Some(Tool {
            program: about.program.as_ref()?.name,
            name: about.cli_name,
            install_url: about.install_page,
            required_for: format!("{} chats", about.name),
            hint: format!("{install} at {}.", about.install_page),
            provider: Some(*cli),
        })
    }));
    tools.push(Tool {
        program: "browser",
        name: "Browser",
        install_url: "https://www.chromium.org/getting-involved/download-chromium/",
        required_for: "each chat's private Chrome and screen checks".into(),
        hint: "Install Chrome, Chromium, or Edge to use the browser and capture evidence.".into(),
        provider: None,
    });
    tools
}

fn key(tool: &str) -> String { format!("tool.{tool}.path") }

/// The question every program answers with its version.
fn version_question(tool: &Tool, program: &std::path::Path) -> Option<tokio::process::Command> {
    let purpose = crate::launch::Purpose::Probe;
    Some(match tool.provider {
        Some(cli) => provider_cli::releases::version_question(cli, program).ok()?.command(purpose),
        None => {
            let mut command = crate::launch::command(purpose, program);
            command.arg("--version");
            command
        }
    })
}

async fn inspect(tool: Tool) -> ToolStatus {
    let path = crate::needs::program_at(tool.program, tool.provider);
    let releases = tool.provider.and_then(|cli| cli.releases().yes());
    let version = if let Some(mut question) = path.as_ref().and_then(|program| version_question(&tool, program)) {
        tokio::time::timeout(std::time::Duration::from_secs(3), question.output()).await.ok().and_then(Result::ok)
            .map(|output| {
                let text = if output.stdout.is_empty() { &output.stderr } else { &output.stdout };
                let printed = String::from_utf8_lossy(text).trim().to_string();
                releases.and_then(|releases| releases.version(&printed)).unwrap_or(printed)
            })
            .filter(|text| !text.is_empty())
    } else { None };
    ToolStatus {
        tool: tool.program, name: tool.name, install_url: tool.install_url, required_for: tool.required_for, found: path.is_some(), ok: path.is_some(),
        path: path.map(|path| path.display().to_string()), version, hint: tool.hint,
    }
}

/// Start each program from the file the user chose for it, where they did.
pub fn use_chosen_programs(db: &Database) {
    for tool in tools() {
        if let Ok(path) = db.setting(&key(tool.program)) {
            super::set_tool_override(tool.program, path.map(PathBuf::from));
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
    if !tools().iter().any(|known| known.program == tool) {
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
        let programs = crate::provider_cli::all().iter().filter_map(|cli| Some(cli.about().program.as_ref()?.name));
        assert_eq!(tools.iter().map(|tool| tool.program).collect::<Vec<_>>(),
            std::iter::once("git").chain(programs).chain(["browser"]).collect::<Vec<_>>());
        assert!(tools.iter().all(|tool| !matches!(tool.program, "node" | "npm" | "python" | "python3")));
    }
}

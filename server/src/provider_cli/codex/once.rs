//! One prompt to `codex exec`.

use serde_json::Value;
use tokio::process::Command;

use crate::provider_cli::one_shot::{Asked, Failed, Heard, OneShot, Supports};
use crate::provider_cli::CliAdapter;
use crate::ai_run::{FailureKind, Tokens, Tools};

pub struct CodexOnce;

/// The variable a run's server token is in.
const TOKEN: &str = "ATELIER_RUN_TOKEN";

/// What a run could use besides its answer. Its sandbox refuses writes either
/// way; this keeps it from reading files and starting programs.
const FEATURES: [&str; 14] = [
    "apps", "plugins", "shell_tool", "unified_exec", "view_image", "image_generation", "browser_use", "computer_use",
    "goals", "multi_agent", "tool_suggest", "skill_mcp_dependency_install", "sleep_tool", "in_app_browser",
];

fn setting(command: &mut Command, key: &str, value: impl Into<toml::Value>) {
    command.arg("-c").arg(format!("{key}={}", value.into()));
}

impl OneShot for CodexOnce {
    fn supports(&self) -> Supports {
        // No real run has shown the pages of a search yet.
        Supports { images: true, web: true, sources: false, server: true, schema: true }
    }

    fn prepare(&self, command: &mut Command, asked: &Asked) -> std::io::Result<Vec<u8>> {
        let request = asked.request;
        command.arg("exec");
        // `-i` takes every value up to the next option.
        for (at, image) in request.images.iter().enumerate() {
            let ending = image.media_type.rsplit('/').next().unwrap_or("jpeg");
            let file = asked.folder.join(format!("image-{at}.{ending}"));
            std::fs::write(&file, &image.bytes)?;
            command.arg("-i").arg(file);
        }
        command.args(["--json", "--sandbox", "read-only", "--skip-git-repo-check", "--ephemeral", "--color", "never"]);
        for feature in FEATURES {
            setting(command, &format!("features.{feature}"), false);
        }
        setting(command, "web_search", if matches!(request.tools, Tools::Web) { "live" } else { "disabled" });
        if let Tools::Server { name, url, token } = &request.tools {
            setting(command, &format!("mcp_servers.{name}.url"), url.as_str());
            setting(command, &format!("mcp_servers.{name}.bearer_token_env_var"), TOKEN);
            setting(command, &format!("mcp_servers.{name}.default_tools_approval_mode"), "approve");
            command.env(TOKEN, token);
        }
        let (mut model, mut effort) = (request.model.clone(), request.effort.clone());
        if request.system.is_some() {
            // Without the account's own instructions and servers. That leaves
            // out its default model too, which still applies.
            command.arg("--ignore-user-config");
            setting(command, "project_doc_max_bytes", 0);
            setting(command, "skills.include_instructions", false);
            let codex = super::Codex;
            if let Ok(defaults) = codex.read_defaults(&asked.account.join(codex.defaults_file())) {
                model = model.or(defaults.model);
                effort = effort.or(defaults.effort);
            }
        }
        if let Some(model) = model {
            command.args(["-m", &model]);
        }
        if let Some(effort) = effort {
            setting(command, "model_reasoning_effort", effort);
        }
        if let Some(schema) = &request.schema {
            let file = asked.folder.join("schema.json");
            std::fs::write(&file, schema.to_string())?;
            command.arg("--output-schema").arg(file);
        }
        // `-` reads the prompt from stdin.
        command.arg("-");
        // No option replaces its own system prompt without being readable in
        // the command line, so this one goes first in the prompt.
        Ok(match &request.system {
            Some(system) => format!("{system}\n\n---\n\n{}", request.prompt),
            None => request.prompt.clone(),
        }.into_bytes())
    }

    fn read(&self, line: &str, heard: &mut Heard) {
        let Ok(event) = serde_json::from_str::<Value>(line) else { return };
        // An `error` is not final: it reports each try at connecting again.
        let error = event["message"].as_str().unwrap_or_default();
        heard.waits_for_network = event["type"] == "error" && error.contains("waiting for network");
        match event["type"].as_str() {
            Some("item.completed") => {
                let item = &event["item"];
                match item["type"].as_str() {
                    // The last message is the answer.
                    Some("agent_message") => heard.text = item["text"].as_str().unwrap_or_default().to_string(),
                    Some("web_search") => {
                        heard.source(None, item["action"]["url"].as_str().unwrap_or_default());
                        for page in item["results"].as_array().into_iter().flatten() {
                            heard.source(page["title"].as_str(), page["url"].as_str().unwrap_or_default());
                        }
                    }
                    _ => {}
                }
            }
            Some("turn.completed") => {
                let used = &event["usage"];
                heard.tokens = used["input_tokens"].as_u64().zip(used["output_tokens"].as_u64()).map(|(input, output)| Tokens { input, output });
            }
            Some("turn.failed") => {
                let said = event["error"]["message"].as_str().unwrap_or_default();
                let kind = if said.contains("401 Unauthorized") {
                    Some(FailureKind::SignedOut)
                } else if said.contains("model") && said.contains("does not exist") {
                    Some(FailureKind::ModelUnavailable)
                } else {
                    None
                };
                heard.failed = Some(Failed { kind, message: said.to_string() });
            }
            _ => {}
        }
    }
}

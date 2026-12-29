//! One prompt to `claude -p`.

use base64::Engine;
use futures::future::BoxFuture;
use serde_json::{json, Value};

use crate::provider_cli::account::{Account, Run};
use crate::provider_cli::one_shot::{Asked, Failed, Heard, Input, ModelSize, OneShot, Supports};
use crate::ai_run::{FailureKind, Tokens, Tools};

pub struct ClaudeOnce;

impl OneShot for ClaudeOnce {
    fn supports(&self) -> Supports {
        Supports { images: true, web: true, sources: true, server: true, schema: true }
    }

    fn model(&self, size: ModelSize) -> Option<&'static str> {
        Some(match size {
            ModelSize::Large => "opus",
            ModelSize::Medium => "sonnet",
            ModelSize::Small => "haiku",
        })
    }

    fn without_effort(&self) -> &'static [&'static str] {
        &["haiku"]
    }

    fn prepare(&self, run: &mut Run, asked: &Asked) -> std::io::Result<Input> {
        let request = asked.request;
        // No record of the run, so it is never listed as a chat, and no MCP
        // server but the one asked for.
        run.env_remove("CLAUDECODE").args([
            "-p", "--output-format", "stream-json", "--verbose", "--no-session-persistence", "--settings",
        ]).arg(super::days_kept(asked.account).to_string()).args(["--strict-mcp-config", "--mcp-config"]);
        match &request.tools {
            Tools::Server { name, url, token } => {
                let file = asked.folder.join("servers.json");
                let server = json!({"type": "http", "url": url, "headers": {"Authorization": format!("Bearer {token}")}});
                std::fs::write(&file, json!({"mcpServers": {name: server}}).to_string())?;
                // The account's own mode could ask, and nobody would answer.
                run.arg(file).args(["--tools", "", "--allowedTools", &format!("mcp__{name}"), "--permission-mode", "dontAsk"]);
            }
            Tools::Web => {
                run.args([r#"{"mcpServers":{}}"#, "--tools", "WebSearch", "WebFetch", "--allowedTools", "WebSearch", "WebFetch"]);
            }
            Tools::None => {
                run.args([r#"{"mcpServers":{}}"#, "--tools", ""]);
            }
        }
        if let Some(system) = &request.system {
            let file = asked.folder.join("system.txt");
            std::fs::write(&file, system)?;
            // Without the account's own instructions, hooks and plugins.
            run.arg("--restricted").arg("--system-prompt-file").arg(file);
        }
        if let Some(model) = &request.model {
            run.args(["--model", model]);
        }
        if let Some(effort) = &request.effort {
            run.args(["--effort", effort]);
        }
        if let Some(schema) = &request.schema {
            run.args(["--json-schema", &schema.to_string()]);
        }
        if request.images.is_empty() {
            return Ok(Input::Whole(request.prompt.clone().into_bytes()));
        }
        run.args(["--input-format", "stream-json"]);
        let mut content: Vec<Value> = request.images.iter().map(|image| json!({"type": "image", "source": {
            "type": "base64", "media_type": image.media_type,
            "data": base64::engine::general_purpose::STANDARD.encode(&image.bytes),
        }})).collect();
        content.push(json!({"type": "text", "text": request.prompt}));
        Ok(Input::Whole(format!("{}\n", json!({"type": "user", "message": {"role": "user", "content": content}})).into_bytes()))
    }

    fn read(&self, line: &str, heard: &mut Heard) {
        let Ok(event) = serde_json::from_str::<Value>(line) else { return };
        match event["type"].as_str() {
            Some("system") if event["subtype"] == "init" => heard.model = event["model"].as_str().map(str::to_string),
            Some("assistant") => {
                let refused = event["message"]["stop_reason"] == "refusal";
                if let Some(kind) = event["error"].as_str() {
                    let kind = match kind {
                        _ if refused => Some(FailureKind::Refused),
                        "authentication_failed" => Some(FailureKind::SignedOut),
                        "model_not_found" => Some(FailureKind::ModelUnavailable),
                        "rate_limit" => Some(FailureKind::UsageLimit),
                        // No connection, or no service behind it.
                        "server_error" | "overloaded" => Some(FailureKind::Offline),
                        _ => None,
                    };
                    let said = event["message"]["content"][0]["text"].as_str().unwrap_or_default();
                    heard.failed = Some(Failed { kind, message: said.to_string() });
                }
            }
            Some("user") => {
                let result = &event["tool_use_result"];
                for page in result["results"].as_array().into_iter().flatten().filter_map(|found| found["content"].as_array()).flatten() {
                    heard.found(page["title"].as_str(), page["url"].as_str().unwrap_or_default());
                }
                // A page that was fetched, with the answer of its server.
                if result["code"] == 200 {
                    heard.opened(result["url"].as_str().unwrap_or_default());
                }
            }
            Some("result") => result(&event, heard),
            _ => {}
        }
    }

    /// `--no-session-persistence` keeps no conversation.
    fn forget(&self, _: Account, _: String) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }
}

/// The last event: the answer, or why there is none, and what it used.
fn result(event: &Value, heard: &mut Heard) {
    heard.cost = event["total_cost_usd"].as_f64();
    heard.tokens = tokens(event);
    let said = event["result"].as_str().unwrap_or_default();
    if event["subtype"] == "error_max_structured_output_retries" {
        let said = event["errors"][0].as_str().unwrap_or("The answer did not match the format.");
        heard.failed = Some(Failed { kind: Some(FailureKind::WrongFormat), message: said.to_string() });
    } else if event["is_error"] == true {
        let kind = heard.failed.take().and_then(|failed| failed.kind);
        heard.failed = Some(Failed { kind, message: said.trim().to_string() });
    } else {
        heard.failed = None;
        heard.text = said.to_string();
        heard.answer = event.get("structured_output").filter(|answer| !answer.is_null()).cloned();
    }
}

/// Every request of the run. `usage` alone leaves out a web search's own.
fn tokens(event: &Value) -> Option<Tokens> {
    let count = |from: &Value, names: &[&str]| -> u64 { names.iter().filter_map(|name| from[*name].as_u64()).sum() };
    if let Some(models) = event["modelUsage"].as_object().filter(|models| !models.is_empty()) {
        return Some(models.values().fold(Tokens { input: 0, output: 0 }, |sum, used| Tokens {
            input: sum.input + count(used, &["inputTokens", "cacheReadInputTokens", "cacheCreationInputTokens"]),
            output: sum.output + count(used, &["outputTokens"]),
        }));
    }
    let used = event.get("usage")?;
    Some(Tokens {
        input: count(used, &["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]),
        output: count(used, &["output_tokens"]),
    })
}

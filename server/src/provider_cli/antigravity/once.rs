//! One prompt to Antigravity with no chat.
//!
//! `agy` alone answers a prompt that is only text. One with images, or with a
//! server of Atelier's, goes to `agy acp`. Both run an agent described by a
//! file in the run's folder, because only that limits the tools.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use futures::future::BoxFuture;
use serde_json::{json, Value};

use super::models::{default_is_offered, takes_effort, ORCHESTRATOR};
use super::{calls, conversations, failure, files, signin, Antigravity};
use crate::ai_run::{FailureKind, Request, Tokens, Tools};
use crate::provider_cli::account::{Account, Run};
use crate::provider_cli::models::Models;
use crate::provider_cli::one_shot::{Asked, Failed, Heard, Input, ModelSize, Next, OneShot, Supports};
use crate::provider_cli::tools::{self, Call};

const AGENT: &str = "atelier-answer";

impl OneShot for Antigravity {
    fn supports(&self) -> Supports {
        // It names no pages of a search.
        Supports { images: true, web: true, sources: false, server: true, schema: true }
    }

    fn model(&self, _: ModelSize) -> Option<&'static str> {
        // Its models are named by version.
        None
    }

    fn without_effort(&self) -> &'static [&'static str] {
        &[ORCHESTRATOR]
    }

    fn prepare(&self, run: &mut Run, asked: &Asked) -> io::Result<Input> {
        let Asked { request, folder, account } = *asked;
        let model = match &request.model {
            Some(model) => Some(self.switch(account, None, model).map_err(io::Error::other)?.model),
            None => None,
        };
        let effort = request.effort.clone().filter(|_| model.as_deref().is_none_or(takes_effort));
        let agents = folder.join(".agents/agents");
        std::fs::create_dir_all(&agents)?;
        std::fs::write(agents.join(format!("{AGENT}.md")), agent(request, account))?;
        let needs_acp = !request.images.is_empty() || matches!(request.tools, Tools::Server { .. });
        if needs_acp || (model.is_none() && !default_is_offered(account)) {
            run.args(["acp", "--agent", AGENT]);
            return Ok(exchange(Exchange::new(request, folder, account, model, effort)));
        }
        run.args(["--input-format", "stream-json", "--output-format", "stream-json", "--disable-slash-commands", "--agent", AGENT]);
        for (flag, value) in [("--model", model), ("--effort", effort), ("--json-schema", request.schema.as_ref().map(Value::to_string))] {
            if let Some(value) = value {
                run.args([flag, &value]);
            }
        }
        Ok(Input::Whole(line(json!({"event": "user", "message": {"content": request.prompt}}))))
    }

    fn read(&self, line: &str, heard: &mut Heard) {
        let Ok(event) = serde_json::from_str::<Value>(line) else { return };
        if let Some(id) = event["conversation_id"].as_str().filter(|id| !id.is_empty()) {
            heard.conversation = Some(id.into());
        }
        if let Some(model) = event["init"]["model"].as_str() {
            heard.model = Some(model.into());
        }
        let step = &event["step_update"];
        match step["step_type"].as_str() {
            Some("agent_response") => heard.text.push_str(step["text_delta"].as_str().unwrap_or_default()),
            // What it wrote before that was not the answer.
            Some("tool" | "user_input") => heard.text.clear(),
            _ => {}
        }
        let result = &event["result"];
        if result.is_null() {
            return;
        }
        let used = &result["usage"];
        let count = |name: &str| used[name].as_u64().unwrap_or_default();
        heard.tokens = used.is_object().then(|| Tokens { input: count("input_tokens") + count("cache_read_tokens"), output: count("output_tokens") });
        heard.answer = match &result["structured_output"] {
            Value::Null if result["json_schema"].is_null() => None,
            Value::Null => json_in(&heard.text),
            answer => Some(answer.clone()),
        };
        if result["status"] != "SUCCESS" {
            heard.failed = Some(Failed { kind: None, message: result["error"].as_str().unwrap_or_default().into() });
        } else if heard.text.is_empty() {
            heard.text = result["response"].as_str().unwrap_or_default().into();
        }
    }

    fn forget(&self, account: Account, conversation: String) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let folder = match &account {
                Account::System => signin::system_folder(),
                Account::Added(added) => added.folder.clone(),
            };
            if let Err(error) = conversations::delete(&account, &folder, &conversation).await {
                tracing::warn!(%error, conversation, "a conversation that is no chat was not deleted");
            }
        })
    }
}

/// The agent of a run: its instructions, and which tools it has. It leaves out
/// the account's instructions, which apply unless the run has its own.
fn agent(request: &Request, account: &Path) -> String {
    let web: &[&str] = if matches!(request.tools, Tools::Web) { &["search_web", "read_url_content"] } else { &[] };
    // Its answer in the asked format is a call of this tool.
    let answer: &[&str] = if request.schema.is_some() { &["finish"] } else { &[] };
    let instructions = request.system.clone().unwrap_or_else(|| files::instructions(account));
    format!(
        "---\nname: {AGENT}\ndescription: Answers one prompt.\ntools: [{}]\nexcludeDefaultComponents: true\n\
         inheritCustomizations: false\nmainAgent: true\nsubagent: false\n---\n{instructions}\n",
        [web, answer].concat().join(", "),
    )
}

fn line(message: Value) -> Vec<u8> {
    format!("{message}\n").into_bytes()
}

/// A run over ACP: one request after another, each once the one before it was
/// answered.
struct Exchange {
    folder: String,
    account: PathBuf,
    tools: Tools,
    schema: bool,
    model: Option<String>,
    effort: Option<String>,
    prompt: Value,
    session: String,
    /// The requests still to send.
    next: VecDeque<(&'static str, Value)>,
    sent: u64,
    asking: &'static str,
}

fn exchange(mut run: Exchange) -> Input {
    let first = run.request("initialize", json!({"protocolVersion": 1, "clientCapabilities": {}}));
    Input::Exchange { first, read: Box::new(move |line, heard| run.read(line, heard)) }
}

impl Exchange {
    fn new(request: &Request, folder: &Path, account: &Path, model: Option<String>, effort: Option<String>) -> Self {
        let mut text = request.prompt.clone();
        if let Some(schema) = &request.schema {
            text.push_str(&format!("\n\nAnswer only with JSON that matches this JSON Schema:\n{schema}"));
        }
        let images = request.images.iter().map(|image| json!({"type": "image", "mimeType": image.media_type, "data": STANDARD.encode(&image.bytes)}));
        Self {
            folder: folder.to_string_lossy().into_owned(),
            account: account.into(),
            tools: request.tools.clone(),
            schema: request.schema.is_some(),
            model,
            effort,
            prompt: images.chain([json!({"type": "text", "text": text})]).collect(),
            session: String::new(),
            next: VecDeque::new(),
            sent: 0,
            asking: "",
        }
    }

    fn request(&mut self, method: &'static str, params: Value) -> Vec<u8> {
        self.sent += 1;
        self.asking = method;
        line(json!({"jsonrpc": "2.0", "id": self.sent, "method": method, "params": params}))
    }

    fn read(&mut self, line: &str, heard: &mut Heard) -> Next {
        let Ok(message) = serde_json::from_str::<Value>(line) else { return Next::Listen };
        let params = &message["params"];
        match message["method"].as_str() {
            Some("session/update") => self.update(&params["update"], heard),
            Some(method) if !message["id"].is_null() => return Next::Say(self.asked(method, params, &message["id"])),
            Some(_) => {}
            None if message["id"] == self.sent => return self.answered(&message, heard),
            None => {}
        }
        Next::Listen
    }

    fn update(&self, update: &Value, heard: &mut Heard) {
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => heard.text.push_str(update["content"]["text"].as_str().unwrap_or_default()),
            // What it wrote before that was not the answer.
            Some("tool_call") => heard.text.clear(),
            _ => {}
        }
    }

    /// The agent asks for something. It may only use what the run has.
    fn asked(&self, method: &str, params: &Value, id: &Value) -> Vec<u8> {
        if method != "session/request_permission" {
            return line_of(id, "error", json!({"code": -32601, "message": "Method not found"}));
        }
        let kind = if calls::told(&params["toolCall"]).is_some_and(|call| self.may(&call)) { "allow_once" } else { "reject_once" };
        let option = params["options"].as_array().into_iter().flatten().find(|option| option["kind"] == kind);
        let outcome = match option {
            Some(option) => json!({"outcome": "selected", "optionId": option["optionId"]}),
            None => json!({"outcome": "cancelled"}),
        };
        line_of(id, "result", json!({"outcome": outcome}))
    }

    fn may(&self, call: &Call) -> bool {
        match &self.tools {
            Tools::None => false,
            Tools::Web => [tools::WEB_SEARCH, tools::WEB_FETCH].contains(&call.name.as_str()),
            Tools::Server { name, .. } => call.mcp.as_ref().is_some_and(|mcp| mcp.server() == name),
        }
    }

    fn answered(&mut self, message: &Value, heard: &mut Heard) -> Next {
        if let Some(error) = message["error"].as_object() {
            let said = error.get("message").and_then(Value::as_str).unwrap_or_default();
            heard.failed = Some(Failed { kind: None, message: said.into() });
            return Next::Over;
        }
        let result = &message["result"];
        match self.asking {
            "initialize" => {
                let servers = match &self.tools {
                    Tools::Server { name, url, token } => json!([{
                        "type": "http", "name": name, "url": url,
                        "headers": [{"name": "Authorization", "value": format!("Bearer {token}")}],
                    }]),
                    Tools::None | Tools::Web => json!([]),
                };
                self.next.push_back(("session/new", json!({"cwd": self.folder, "mcpServers": servers})));
            }
            "session/new" => self.opened(result, heard),
            "session/prompt" => {
                self.ended(result, heard);
                return Next::Over;
            }
            _ => {}
        }
        match self.next.pop_front() {
            Some((method, params)) => Next::Say(self.request(method, params)),
            None => Next::Over,
        }
    }

    /// The conversation is open: choose the model and effort in it, then ask.
    fn opened(&mut self, opened: &Value, heard: &mut Heard) {
        self.session = opened["sessionId"].as_str().unwrap_or_default().into();
        heard.conversation = Some(self.session.clone()).filter(|session| !session.is_empty());
        let model_in = |options: &Value| {
            let options = options.as_array().into_iter().flatten();
            options.clone().find(|option| option["id"] == "model").and_then(|option| option["currentValue"].as_str().map(str::to_string))
        };
        let options = &opened["configOptions"];
        let current = model_in(options);
        let model = self.model.take().or_else(|| model_in(&Antigravity.shown(&self.account, options, None)));
        heard.model = model.clone().or_else(|| current.clone());
        let changed = model.filter(|model| current.as_ref() != Some(model));
        for (option, value) in [("model", changed), ("thought_level", self.effort.take())] {
            if let Some(value) = value {
                self.next.push_back(("session/set_config_option", json!({"sessionId": self.session, "configId": option, "value": value})));
            }
        }
        self.next.push_back(("session/prompt", json!({"sessionId": self.session, "prompt": self.prompt.take()})));
    }

    fn ended(&self, result: &Value, heard: &mut Heard) {
        let used = &result["usage"];
        let count = |name: &str| used[name].as_u64().unwrap_or_default();
        heard.tokens = used.is_object().then(|| Tokens {
            input: count("inputTokens") + count("cachedReadTokens") + count("cachedWriteTokens"),
            output: count("outputTokens"),
        });
        if let Some(failed) = failure::ended(result, &heard.text) {
            heard.failed = Some(Failed { kind: None, message: failed.text });
        } else if result["stopReason"] == "refusal" {
            heard.failed = Some(Failed { kind: Some(FailureKind::Refused), message: "Antigravity refused to answer.".into() });
        } else if self.schema {
            heard.answer = json_in(&heard.text);
        }
    }
}

fn line_of(id: &Value, name: &str, answer: Value) -> Vec<u8> {
    line(json!({"jsonrpc": "2.0", "id": id, name: answer}))
}

/// An answer that is JSON, or JSON in a Markdown code fence.
fn json_in(text: &str) -> Option<Value> {
    let text = text.trim();
    let fenced = text.strip_prefix("```").and_then(|rest| rest.strip_suffix("```")).and_then(|rest| rest.split_once('\n'));
    serde_json::from_str(fenced.map_or(text, |(_, inside)| inside)).ok()
}

#[cfg(test)]
mod tests;

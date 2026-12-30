//! One prompt to DeepSeek with no chat. `once.mjs` reads the request on stdin
//! and prints lines of JSON.

use std::io;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use futures::future::BoxFuture;
use serde_json::{json, Value};

use super::{maintenance, program, DeepSeek};
use crate::ai_run::{Tokens, Tools};
use crate::provider_cli::account::{Account, Run};
use crate::provider_cli::one_shot::{json_in, Asked, Failed, Heard, Input, ModelSize, OneShot, Supports};

impl OneShot for DeepSeek {
    fn supports(&self) -> Supports {
        // No real run has shown the pages of a search yet.
        Supports { images: true, web: true, sources: false, server: true, schema: true }
    }

    /// The other models are named by version.
    fn model(&self, _: ModelSize) -> Option<&'static str> {
        Some("deepseek-flash")
    }

    fn without_effort(&self) -> &'static [&'static str] {
        &[]
    }

    fn prepare(&self, run: &mut Run, asked: &Asked) -> io::Result<Input> {
        let Asked { request, folder, .. } = *asked;
        // The conversation is removed with the folder.
        run.arg(program::ONCE).env("ATELIER_DEEPSEEK_KEEP", folder);
        let mut prompt = request.prompt.clone();
        if let Some(schema) = &request.schema {
            prompt.push_str(&format!("\n\nAnswer only with JSON that matches this JSON Schema:\n{schema}"));
        }
        let server = match &request.tools {
            Tools::Server { name, url, token } => json!({"name": name, "url": url, "headers": [{"name": "Authorization", "value": format!("Bearer {token}")}]}),
            Tools::None | Tools::Web => Value::Null,
        };
        let images: Vec<_> = request.images.iter().map(|image| json!({"data": STANDARD.encode(&image.bytes), "mimeType": image.media_type})).collect();
        let asked = json!({
            "model": request.model.as_deref().or(self.model(ModelSize::Medium)),
            "effort": request.effort,
            "prompt": prompt,
            "system": request.system,
            "images": images,
            "web": matches!(request.tools, Tools::Web),
            "server": server,
            "folder": folder,
        });
        Ok(Input::Whole(asked.to_string().into_bytes()))
    }

    fn read(&self, line: &str, heard: &mut Heard) {
        let Ok(said) = serde_json::from_str::<Value>(line) else { return };
        if let Some(text) = said["text"].as_str() {
            heard.text.push_str(text);
        }
        if let Some(url) = said["found"]["url"].as_str() {
            heard.found(said["found"]["title"].as_str(), url);
        }
        if let Some(url) = said["opened"].as_str() {
            heard.opened(url);
        }
        if let Some(why) = said["failed"].as_str() {
            heard.failed = Some(Failed { kind: None, message: why.into() });
        }
        let used = &said["usage"];
        if used.is_object() {
            let count = |names: &[&str]| names.iter().filter_map(|name| used[name].as_u64()).sum();
            heard.tokens = Some(Tokens { input: count(&["input", "cached", "written"]), output: count(&["output"]) });
            heard.model = said["model"].as_str().map(str::to_string);
            // The last line: the text is whole, and may be JSON.
            heard.answer = json_in(&heard.text);
        }
    }

    fn forget(&self, account: Account, conversation: String) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            if let Err(error) = maintenance::delete(&account.kept_in(&DeepSeek), &conversation) {
                tracing::warn!(%error, conversation, "a conversation that is no chat was not deleted");
            }
        })
    }
}

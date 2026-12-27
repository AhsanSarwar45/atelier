//! Codex CLI: its releases, and its `config.toml`.

use std::fs;
use std::path::Path;

use super::super::one_shot::OneShot;
use super::CliAdapter;
use crate::workbench::provider_defaults::{atomic_write, ProviderDefaults};

pub struct Codex;

impl CliAdapter for Codex {
    fn one_shot(&self) -> Option<&'static dyn OneShot> {
        Some(&super::codex_once::CodexOnce)
    }

    fn provider(&self) -> &'static str {
        "codex"
    }

    fn name(&self) -> &'static str {
        "Codex CLI"
    }

    fn tool(&self) -> &'static str {
        "codex"
    }

    fn path_variable(&self) -> &'static str {
        "CODEX_PATH"
    }

    fn package(&self) -> &'static str {
        "@openai/codex"
    }

    fn defaults_file(&self) -> &'static str {
        "config.toml"
    }

    fn read_defaults(&self, file: &Path) -> Result<ProviderDefaults, String> {
        let text = fs::read_to_string(file).unwrap_or_default();
        Ok(ProviderDefaults {
            model: top_level_toml(&text, "model"),
            effort: top_level_toml(&text, "model_reasoning_effort"),
            permission_mode: top_level_toml(&text, "approval_policy"),
        })
    }

    fn write_default(&self, file: &Path, kind: &str, value: Option<&str>) -> Result<(), String> {
        let text = fs::read_to_string(file).unwrap_or_default();
        let key = match kind {
            "model" => "model",
            "effort" => "model_reasoning_effort",
            _ => "approval_policy",
        };
        atomic_write(file, set_top_level_toml(&text, key, value).as_bytes())
    }

    fn permission_mode(&self) -> &'static str {
        "on-request"
    }

    fn full_access_mode(&self) -> Option<&'static str> {
        Some("never")
    }
}

fn top_level_toml(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            break;
        }
        let Some((name, value)) = trimmed.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        let value = value.split('#').next()?.trim();
        if value.len() >= 2
            && matches!(value.as_bytes()[0], b'\'' | b'"')
            && value.as_bytes().last() == value.as_bytes().first()
        {
            return Some(value[1..value.len() - 1].to_string());
        }
    }
    None
}

fn set_top_level_toml(text: &str, key: &str, value: Option<&str>) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let table = lines
        .iter()
        .position(|line| line.trim_start().starts_with('['))
        .unwrap_or(lines.len());
    if let Some(at) = lines[..table].iter().position(|line| {
        line.split_once('=')
            .is_some_and(|(name, _)| name.trim() == key)
    }) {
        lines.remove(at);
    }
    if let Some(value) = value {
        let table = lines
            .iter()
            .position(|line| line.trim_start().starts_with('['))
            .unwrap_or(lines.len());
        let encoded = serde_json::to_string(value).unwrap();
        lines.insert(table, format!("{key} = {encoded}"));
    }
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    }
}

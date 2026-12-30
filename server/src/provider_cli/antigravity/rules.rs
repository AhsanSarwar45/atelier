//! The calls Antigravity need not ask about, as its settings keep them:
//! `action(target)` in `permissions.allow`. Its agent reads them when it starts.

use std::path::Path;

use serde_json::{json, Value};

use super::settings::settings_file;
use super::{calls, Antigravity};
use crate::provider_cli::capabilities::{KeptRules, Rule};
use crate::workbench::provider_settings::rewrite_json;

impl KeptRules for Antigravity {
    fn rule(&self, call: &Value) -> Option<Rule> {
        let given = |argument: &str| call["rawInput"][argument].as_str().map(str::trim).filter(|text| !text.is_empty());
        let (action, target, says) = match calls::name_of(call)? {
            // A rule allows every command that begins with its words.
            calls::COMMAND => ("command", given("CommandLine")?.to_string(), "commands that start with this"),
            "write_file" | "edit_file" => ("write_file", given("Path")?.to_string(), "changes to this file"),
            "read_file" => ("read_file", given("Path")?.to_string(), "reading this file"),
            "read_url_content" => ("read_url", reqwest::Url::parse(given("Url")?).ok()?.host_str()?.to_string(), "this website"),
            "call_mcp_tool" => ("mcp", format!("{}/{}", given("ServerName")?, given("ToolName")?), "this tool"),
            _ => return None,
        };
        // A rule is one line, and `*` or `regex:` would allow more than this.
        let plain = !target.contains('\n') && target != "*" && !target.starts_with("regex:");
        let rule = plain.then(|| format!("{action}({target})"))?;
        Some(Rule { says, covers: rule.clone(), kept: rule })
    }

    fn keep(&self, account: &Path, rule: &str) -> Result<(), String> {
        rewrite_json(&settings_file(account), |settings| {
            let permissions = settings.entry("permissions").or_insert_with(|| json!({}));
            let permissions = permissions.as_object_mut().ok_or("Couldn't read the permissions in Antigravity CLI's settings.")?;
            let allow = permissions.entry("allow").or_insert_with(|| json!([]));
            let allow = allow.as_array_mut().ok_or("Couldn't read the allowed calls in Antigravity CLI's settings.")?;
            if !allow.iter().any(|kept| kept == rule) {
                allow.push(rule.into());
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(input: Value) -> Option<String> {
        Antigravity.rule(&json!({"title": "x", "rawInput": input})).map(|rule| rule.kept)
    }

    #[test]
    fn a_rule_allows_this_call_in_antigravitys_own_words() {
        assert_eq!(rule(json!({"CommandLine": "git status"})).as_deref(), Some("command(git status)"));
        assert_eq!(rule(json!({"Path": "/a/b.txt", "Content": "x"})).as_deref(), Some("write_file(/a/b.txt)"));
        assert_eq!(rule(json!({"ServerName": "notes", "ToolName": "look_up"})).as_deref(), Some("mcp(notes/look_up)"));
        assert_eq!(rule(json!({"Url": "https://example.com/a?b"})).as_deref(), Some("read_url(example.com)"));
    }

    #[test]
    fn a_call_a_rule_would_not_match_is_asked_about_each_time() {
        for command in ["cat <<X\nhi\nX", "*", "regex:.*", "  "] {
            assert_eq!(rule(json!({"CommandLine": command})), None, "{command:?}");
        }
        assert_eq!(rule(json!({"steps": []})), None);
    }

    #[test]
    fn a_kept_rule_leaves_the_other_settings_alone() {
        let account = tempfile::tempdir().unwrap();
        let file = settings_file(account.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"model": "Gemini", "permissions": {"deny": ["command(sudo)"]}}"#).unwrap();
        for _ in 0..2 {
            Antigravity.keep(account.path(), "command(git status)").unwrap();
        }
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        assert_eq!(kept, json!({"model": "Gemini", "permissions": {"deny": ["command(sudo)"], "allow": ["command(git status)"]}}));
    }
}

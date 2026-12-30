//! The commands and MCP tools the user always allows. DeepSeek Harness keeps no
//! such list, so Atelier has one in the account's folder, and `asks.mjs` reads
//! it each time a call needs permission. A rule is for one tool of a server, or
//! for one command, in one folder, with one access: `asks.mjs` sends these with
//! the request. The settings page lists them (`settings.json`), a line for each.

use std::path::Path;

use serde_json::{json, Value};

use super::settings::file;
use super::DeepSeek;
use crate::provider_cli::capabilities::{KeptRules, Rule};
use crate::provider_cli::mcp::object_at;
use crate::workbench::provider_settings::rewrite_json;

/// The lists: the commands by access, and the MCP tools.
const ALLOW: &str = "allow";
const MCP: &str = "mcp";
/// The access of a command that runs outside the sandbox.
const FULL: &str = "danger-full-access";

impl KeptRules for DeepSeek {
    /// A file is written outside the project so rarely that it is asked about
    /// each time.
    fn rule(&self, call: &Value) -> Option<Rule> {
        let rule = &call["_meta"]["atelier"]["rule"];
        let kept = |list: &Value, line: &str| json!({"list": list, "line": line}).to_string();
        if let (Some(server), Some(method)) = (rule["server"].as_str(), rule["method"].as_str()) {
            let tool = format!("{server}/{method}");
            return Some(Rule { says: "this tool", kept: kept(&json!(MCP), &tool), covers: tool });
        }
        let command = rule["command"].as_str().filter(|command| !command.trim().is_empty() && !command.contains('\n'))?;
        let place = if rule["inProject"] == true { "this project".to_string() } else { rule["folder"].as_str()?.to_string() };
        let access = if rule["access"] == FULL { "full access" } else { "workspace write" };
        let kept = kept(&rule["access"], &format!("{}: {command}", rule["folder"].as_str()?));
        Some(Rule { says: "this command", covers: format!("In {place}, with {access}"), kept })
    }

    fn keep(&self, account: &Path, rule: &str) -> Result<(), String> {
        let rule: Value = serde_json::from_str(rule).map_err(|error| error.to_string())?;
        rewrite_json(&file(account), |root| {
            let list = rule["list"].as_str().ok_or("The rule names no list.")?;
            let lines = object_at(root, ALLOW)?.entry(list).or_insert_with(|| json!([]));
            let lines = lines.as_array_mut().ok_or("Couldn't read what is always allowed in this account.")?;
            if !lines.contains(&rule["line"]) {
                lines.push(rule["line"].clone());
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(asked: Value) -> Option<Rule> {
        DeepSeek.rule(&json!({"rawInput": {}, "_meta": {"atelier": {"tool": "bash", "rule": asked}}}))
    }

    fn asked(command: &str, folder: &str, access: &str) -> Value {
        json!({"command": command, "folder": folder, "access": access, "inProject": folder == "/work"})
    }

    #[test]
    fn the_button_is_short_and_its_tooltip_says_how_far_the_rule_reaches() {
        for (folder, access, covers) in [
            ("/work", "workspace-write", "In this project, with workspace write"),
            ("/work", FULL, "In this project, with full access"),
            ("/other", FULL, "In /other, with full access"),
        ] {
            let rule = rule(asked("cargo test", folder, access)).unwrap();
            assert_eq!((rule.says, rule.covers.as_str()), ("this command", covers));
        }
    }

    #[test]
    fn another_folder_or_access_is_another_rule() {
        let kept = |folder: &str, access: &str| rule(asked("make", folder, access)).unwrap().kept;
        assert_eq!(kept("/work", FULL), kept("/work", FULL));
        assert_ne!(kept("/work", FULL), kept("/other", FULL));
        assert_ne!(kept("/work", FULL), kept("/work", "workspace-write"));
    }

    #[test]
    fn only_a_command_of_one_line_can_be_always_allowed() {
        assert!(rule(asked("cat <<X\nhi\nX", "/work", FULL)).is_none());
        assert!(rule(Value::Null).is_none(), "a tool that is no command");
    }

    #[test]
    fn a_tool_of_an_mcp_server_can_be_always_allowed() {
        let account = tempfile::tempdir().unwrap();
        let look_up = rule(json!({"server": "notes", "method": "look_up"})).unwrap();
        assert_eq!((look_up.says, look_up.covers.as_str()), ("this tool", "notes/look_up"));
        DeepSeek.keep(account.path(), &look_up.kept).unwrap();
        let kept: Value = serde_json::from_slice(&std::fs::read(file(account.path())).unwrap()).unwrap();
        assert_eq!(kept, json!({"allow": {"mcp": ["notes/look_up"]}}));
    }

    #[test]
    fn a_rule_is_kept_once() {
        let account = tempfile::tempdir().unwrap();
        for (command, access) in [("git push", FULL), ("git push", FULL), ("npm ci", FULL), ("npm ci", "workspace-write")] {
            DeepSeek.keep(account.path(), &rule(asked(command, "/work", access)).unwrap().kept).unwrap();
        }
        let kept: Value = serde_json::from_slice(&std::fs::read(file(account.path())).unwrap()).unwrap();
        assert_eq!(kept, json!({"allow": {FULL: ["/work: git push", "/work: npm ci"], "workspace-write": ["/work: npm ci"]}}));
    }
}

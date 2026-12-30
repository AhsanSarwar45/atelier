//! The commands the user always allows. DeepSeek Harness keeps no such list,
//! so Atelier has one in the account's folder, and `asks.mjs` reads it each
//! time a command needs permission. A rule is for one command, in one folder,
//! with one access: `asks.mjs` sends the three with the request. The settings
//! page lists them (`settings.json`), a line for each.

use std::path::Path;

use serde_json::{json, Value};

use super::settings::file;
use super::DeepSeek;
use crate::provider_cli::capabilities::{KeptRules, Rule};
use crate::provider_cli::mcp::object_at;
use crate::workbench::provider_settings::rewrite_json;

/// The lists of the commands, by access.
const ALLOW: &str = "allow";
/// The access of a command that runs outside the sandbox.
const FULL: &str = "danger-full-access";

impl KeptRules for DeepSeek {
    /// A file is written outside the project so rarely that it is asked about
    /// each time.
    fn rule(&self, call: &Value) -> Option<Rule> {
        let rule = &call["_meta"]["atelier"]["rule"];
        let command = rule["command"].as_str().filter(|command| !command.trim().is_empty() && !command.contains('\n'))?;
        let place = if rule["inProject"] == true { "this project".to_string() } else { rule["folder"].as_str()?.to_string() };
        let access = if rule["access"] == FULL { "with full access " } else { "" };
        let kept = json!({"access": rule["access"], "command": format!("{}: {command}", rule["folder"].as_str()?)});
        // The command comes last: the button may cut a long one off, and the
        // request shows it in full.
        Some(Rule { says: format!("{access}in {place}: {command}"), kept: kept.to_string() })
    }

    fn keep(&self, account: &Path, rule: &str) -> Result<(), String> {
        let rule: Value = serde_json::from_str(rule).map_err(|error| error.to_string())?;
        rewrite_json(&file(account), |root| {
            let access = rule["access"].as_str().ok_or("The rule names no access.")?;
            let commands = object_at(root, ALLOW)?.entry(access).or_insert_with(|| json!([]));
            let commands = commands.as_array_mut().ok_or("Couldn't read the allowed commands of this account.")?;
            if !commands.contains(&rule["command"]) {
                commands.push(rule["command"].clone());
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
    fn the_button_says_all_that_is_allowed() {
        for (folder, access, says) in [
            ("/work", "workspace-write", "in this project: cargo test"),
            ("/work", FULL, "with full access in this project: cargo test"),
            ("/other", FULL, "with full access in /other: cargo test"),
        ] {
            assert_eq!(rule(asked("cargo test", folder, access)).unwrap().says, says);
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
    fn a_rule_is_kept_once() {
        let account = tempfile::tempdir().unwrap();
        for (command, access) in [("git push", FULL), ("git push", FULL), ("npm ci", FULL), ("npm ci", "workspace-write")] {
            DeepSeek.keep(account.path(), &rule(asked(command, "/work", access)).unwrap().kept).unwrap();
        }
        let kept: Value = serde_json::from_slice(&std::fs::read(file(account.path())).unwrap()).unwrap();
        assert_eq!(kept, json!({"allow": {FULL: ["/work: git push", "/work: npm ci"], "workspace-write": ["/work: npm ci"]}}));
    }
}

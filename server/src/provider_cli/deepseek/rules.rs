//! The commands the user always allows. DeepSeek Harness keeps no such list,
//! so Atelier has one in the account's folder, and `asks.mjs` reads it each
//! time a command needs permission.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{kept, DeepSeek};
use crate::provider_cli::capabilities::KeptRules;
use crate::workbench::provider_settings::rewrite_json;

const COMMANDS: &str = "commands";

fn file(account: &Path) -> PathBuf {
    kept(account, "allowed-commands.json")
}

impl KeptRules for DeepSeek {
    /// A rule is exactly one command. A file is written outside the project so
    /// rarely that it is asked about each time.
    fn rule(&self, call: &Value) -> Option<String> {
        let command = call["rawInput"]["command"].as_str().filter(|_| call["_meta"]["atelier"]["tool"] == "bash")?;
        (!command.trim().is_empty() && !command.contains('\n')).then(|| command.to_string())
    }

    fn keep(&self, account: &Path, rule: &str) -> Result<(), String> {
        rewrite_json(&file(account), |root| {
            let commands = root.entry(COMMANDS).or_insert_with(|| json!([]));
            let commands = commands.as_array_mut().ok_or("Couldn't read the allowed commands of this account.")?;
            if !commands.iter().any(|kept| kept == rule) {
                commands.push(rule.into());
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(tool: &str, input: Value) -> Option<String> {
        DeepSeek.rule(&json!({"rawInput": input, "_meta": {"atelier": {"tool": tool}}}))
    }

    #[test]
    fn only_a_command_of_one_line_can_be_always_allowed() {
        assert_eq!(rule("bash", json!({"command": "cargo test"})).as_deref(), Some("cargo test"));
        assert_eq!(rule("bash", json!({"command": "cat <<X\nhi\nX"})), None);
        assert_eq!(rule("write", json!({"file_path": "/etc/hosts"})), None);
    }

    #[test]
    fn a_rule_is_kept_once() {
        let account = tempfile::tempdir().unwrap();
        for command in ["git push", "git push", "npm ci"] {
            DeepSeek.keep(account.path(), command).unwrap();
        }
        let kept: Value = serde_json::from_slice(&std::fs::read(file(account.path())).unwrap()).unwrap();
        assert_eq!(kept, json!({"commands": ["git push", "npm ci"]}));
    }
}

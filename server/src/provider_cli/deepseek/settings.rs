//! The settings page of an account. DeepSeek Harness has settings of its own,
//! which its other clients use, so what holds for chats in Atelier is in one
//! file of Atelier's: the defaults (`defaults.rs`), and the commands and MCP
//! tools the user always allows (`rules.rs`).

use std::path::{Path, PathBuf};

use super::{kept, DeepSeek, ABOUT};
use crate::provider_cli::capabilities::Settings;
use crate::provider_cli::files::{Format, SettingsFile, SettingsOf};

pub(super) fn file(account: &Path) -> PathBuf {
    kept(account, "settings.json")
}

impl Settings for DeepSeek {
    fn page(&self) -> &'static str {
        ABOUT.cli_name
    }

    fn pages(&self) -> &'static str {
        include_str!("settings.json")
    }

    fn files(&self, of: SettingsOf) -> Vec<SettingsFile> {
        match of {
            SettingsOf::Account(folder) => vec![SettingsFile { layer: "user", path: file(folder), format: Format::Json, writable: true }],
            SettingsOf::Project(_) => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_cli::about::Asks;
    use crate::provider_cli::CliAdapter;
    use serde_json::Value;

    /// `defaults.rs` refuses the one that is left out.
    #[test]
    fn a_new_chat_can_start_in_every_mode_that_asks() {
        let schema: Value = serde_json::from_str(DeepSeek.pages()).unwrap();
        let settings = schema["pages"][0]["groups"][0]["settings"].as_array().unwrap();
        let mode = settings.iter().find(|setting| setting["key"] == "permission").unwrap();
        let offered: Vec<_> = mode["control"]["choices"].as_array().unwrap().iter().map(|choice| (choice["value"].as_str().unwrap(), choice["label"].as_str().unwrap())).collect();
        let ask: Vec<_> = DeepSeek.modes().known.iter().filter(|mode| mode.asks != Asks::Never).map(|mode| (mode.id, mode.label)).collect();
        assert_eq!(offered, ask);
    }
}

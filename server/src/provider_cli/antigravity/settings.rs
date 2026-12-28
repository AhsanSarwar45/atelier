//! Antigravity's settings file, and the defaults for new chats in it.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::models::is_gemini;
use super::{Antigravity, ABOUT, MODES};
use crate::provider_cli::capabilities::{Defaults, Settings};
use crate::provider_cli::files::{Format, SettingsFile, SettingsOf};
use crate::workbench::model_rows;
use crate::workbench::provider_defaults::{OwnerSettings, ProviderDefaults};
use crate::workbench::provider_settings::{load_json, rewrite_json};

pub(super) fn settings_file(account: &Path) -> PathBuf {
    account.join("antigravity-cli/settings.json")
}

pub(super) fn saved_settings(account: &Path) -> Result<Map<String, Value>, String> {
    load_json(&settings_file(account))
}

impl Settings for Antigravity {
    fn page(&self) -> &'static str {
        ABOUT.cli_name
    }

    /// From the schema of Antigravity CLI 1.6.4 on 27 December 2026. It reads
    /// settings from the account only, so a project has none.
    fn pages(&self) -> &'static str {
        include_str!("settings.json")
    }

    fn files(&self, of: SettingsOf) -> Vec<SettingsFile> {
        match of {
            SettingsOf::Account(folder) => {
                vec![SettingsFile { layer: "user", path: settings_file(folder), format: Format::Json, writable: true }]
            }
            SettingsOf::Project(_) => Vec::new(),
        }
    }
}

/// Which tool calls the agent asks about, and the value for none of them.
const CONFIRMS: &str = "toolPermission";
const NEVER_ASKS: &str = "always-proceed";

/// The settings hold a model by the name it has in the terminal's list, with
/// its effort: `Gemini Neon (High)`. A model without efforts is only its name,
/// which may end in brackets too: `Orchestrator (Carbon)`.
const EFFORTS: [(&str, &str); 4] = [("low", "Low"), ("medium", "Medium"), ("high", "High"), ("xhigh", "Extra")];

/// Every model with efforts has this one.
const USUAL_EFFORT: &str = "High";

fn split(label: &str) -> (&str, Option<&'static (&'static str, &'static str)>) {
    let effort = label.strip_suffix(')').and_then(|label| label.rsplit_once(" (")).and_then(|(name, effort)| {
        Some((name, EFFORTS.iter().find(|(_, called)| *called == effort)?))
    });
    effort.map_or((label, None), |(name, effort)| (name, Some(effort)))
}

fn has_efforts(name: &str) -> bool {
    !name.ends_with(')')
}

impl Defaults for Antigravity {
    /// A model Atelier does not offer is the terminal's own choice: here it is
    /// no default.
    fn read(&self, account: &Path) -> Result<ProviderDefaults, String> {
        let settings = saved_settings(account)?;
        let text = |key| settings.get(key).and_then(Value::as_str);
        let never_asks = text(CONFIRMS) == Some(NEVER_ASKS);
        let mode = text("agentMode").map(|mode| if mode.is_empty() { MODES.start } else { mode });
        let (model, effort) = text("model").filter(|label| is_gemini(label)).map(split).unzip();
        Ok(ProviderDefaults {
            model: model.map(str::to_string),
            effort: effort.flatten().map(|(effort, _)| effort.to_string()),
            permission_mode: MODES.full_access_mode().filter(|_| never_asks).or(mode).map(str::to_string),
        })
    }

    fn write(&self, account: &Path, kind: &str, value: Option<&str>, models: &[Value]) -> Result<(), String> {
        let name_of = |row: &Value| row["displayName"].as_str().map(str::to_string);
        rewrite_json(&settings_file(account), |settings| {
            let saved = settings.get("model").and_then(Value::as_str).filter(|label| is_gemini(label)).map(split);
            let (key, value) = match (kind, value) {
                // The mode that never asks is a setting of its own, over the
                // other modes.
                ("permission", mode) if mode.is_some() && mode == MODES.full_access_mode() => (CONFIRMS, Some(NEVER_ASKS.to_string())),
                ("permission", mode) => {
                    if settings.get(CONFIRMS).is_some_and(|confirms| confirms == NEVER_ASKS) {
                        settings.shift_remove(CONFIRMS);
                    }
                    ("agentMode", mode.map(|mode| if mode == MODES.start { "" } else { mode }.to_string()))
                }
                ("model", None) => ("model", None),
                ("model", Some(value)) => {
                    let name = model_rows::find(ABOUT.id, models, value).and_then(name_of).unwrap_or_else(|| value.to_string());
                    let effort = match saved {
                        Some((before, Some((_, effort)))) if before == name || *effort != "Extra" => effort,
                        _ => USUAL_EFFORT,
                    };
                    ("model", Some(if has_efforts(&name) { format!("{name} ({effort})") } else { name }))
                }
                (_, None) if saved.is_none() => return Ok(()),
                (_, value) => {
                    let name = saved.map(|(name, _)| name.to_string()).or_else(|| model_rows::fallback(ABOUT.id, models).and_then(name_of));
                    let name = name.ok_or("Choose a default model first. Antigravity keeps the effort with it.")?;
                    if !has_efforts(&name) {
                        return Err(format!("{name} has no effort to choose."));
                    }
                    let effort = value.map_or(Some(USUAL_EFFORT), |value| EFFORTS.iter().find(|(id, _)| *id == value).map(|(_, called)| *called));
                    ("model", Some(format!("{name} ({})", effort.ok_or("Antigravity has no such effort.")?)))
                }
            };
            match value {
                Some(value) => { settings.insert(key.into(), value.into()); }
                None => { settings.shift_remove(key); }
            }
            Ok(())
        })
    }

    fn refuses(&self, _: &str, _: &str) -> Option<&'static str> {
        None
    }

    fn for_chat(&self, account: &Path, _: &Path) -> OwnerSettings {
        self.read(account).map(OwnerSettings::from).unwrap_or_default()
    }

    fn row_for<'a>(&self, models: &'a [Value], saved: &str) -> Option<&'a Value> {
        let (name, _) = split(saved);
        models.iter().find(|row| row["displayName"] == name).or_else(|| {
            let (model, effort) = saved.rsplit_once('-')?;
            EFFORTS.iter().any(|(id, _)| *id == effort).then(|| models.iter().find(|row| row["value"] == model))?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rows() -> Vec<Value> {
        [("gemini-4-neon", "Gemini Neon"), ("gemini-4-carbon", "Gemini Carbon"), ("gemini-pro-orchestrator", "Orchestrator (Carbon)")]
            .map(|(value, name)| json!({"value": value, "displayName": name}))
            .into()
    }

    #[test]
    fn a_default_model_is_kept_by_its_name_with_its_effort() {
        let account = tempfile::tempdir().unwrap();
        let steps: [(&str, Option<&str>, Value); 10] = [
            ("effort", None, Value::Null),
            ("effort", Some("xhigh"), json!("Gemini Neon (Extra)")),
            ("model", Some("gemini-4-neon"), json!("Gemini Neon (Extra)")),
            // Not every model has this effort.
            ("model", Some("gemini-4-carbon"), json!("Gemini Carbon (High)")),
            ("effort", Some("low"), json!("Gemini Carbon (Low)")),
            ("model", Some("gemini-4-neon"), json!("Gemini Neon (Low)")),
            ("model", Some("gemini-pro-orchestrator"), json!("Orchestrator (Carbon)")),
            ("model", Some("gemini-4-carbon"), json!("Gemini Carbon (High)")),
            ("effort", None, json!("Gemini Carbon (High)")),
            ("model", None, Value::Null),
        ];
        for (kind, value, kept) in steps {
            Defaults::write(&Antigravity, account.path(), kind, value, &rows()).unwrap();
            let saved = saved_settings(account.path()).unwrap();
            assert_eq!(saved.get("model").cloned().unwrap_or_default(), kept, "{kind} {value:?}");
        }
    }

    #[test]
    fn a_saved_default_is_found_in_the_model_list_again() {
        let rows = rows();
        for (saved, row) in [
            ("Gemini Carbon", Some("gemini-4-carbon")),
            ("Gemini Carbon (Low)", Some("gemini-4-carbon")),
            ("gemini-4-neon-high", Some("gemini-4-neon")),
            ("Orchestrator (Carbon)", Some("gemini-pro-orchestrator")),
            ("Gemini Helium (High)", None),
            ("Claude Opus 5.5 (High)", None),
        ] {
            assert_eq!(Antigravity.row_for(&rows, saved).map(|row| &row["value"]), row.map(Value::from).as_ref(), "{saved}");
        }
    }

    #[test]
    fn a_default_that_never_asks_ends_with_the_next_default() {
        let account = tempfile::tempdir().unwrap();
        let steps = [
            (Some("plan"), json!({"agentMode": "plan"})),
            (Some("skip-permissions"), json!({"agentMode": "plan", "toolPermission": "always-proceed"})),
            (Some("auto"), json!({"agentMode": "auto"})),
            (Some("skip-permissions"), json!({"agentMode": "auto", "toolPermission": "always-proceed"})),
            (None, json!({})),
        ];
        for (mode, kept) in steps {
            Defaults::write(&Antigravity, account.path(), "permission", mode, &rows()).unwrap();
            assert_eq!(Value::Object(saved_settings(account.path()).unwrap()), kept, "{mode:?}");
            assert_eq!(Defaults::read(&Antigravity, account.path()).unwrap().permission_mode.as_deref(), mode);
        }
        std::fs::write(settings_file(account.path()), r#"{"toolPermission": "strict"}"#).unwrap();
        Defaults::write(&Antigravity, account.path(), "permission", Some("plan"), &rows()).unwrap();
        assert_eq!(Value::Object(saved_settings(account.path()).unwrap()), json!({"toolPermission": "strict", "agentMode": "plan"}));
    }

    #[test]
    fn what_the_terminal_chose_is_read_as_the_default() {
        let read = |settings: Value| {
            let account = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(account.path().join("antigravity-cli")).unwrap();
            std::fs::write(settings_file(account.path()), settings.to_string()).unwrap();
            let read = Defaults::read(&Antigravity, account.path()).unwrap();
            [read.model, read.effort, read.permission_mode].map(Option::unwrap_or_default)
        };
        assert_eq!(read(json!({"model": "Gemini Neon (Extra)", "agentMode": "plan"})), ["Gemini Neon", "xhigh", "plan"]);
        assert_eq!(read(json!({"model": "Orchestrator (Neon)", "agentMode": ""})), ["Orchestrator (Neon)", "", "default"]);
        assert_eq!(read(json!({"model": "Claude Opus 5.5 (High)"})), ["", "", ""]);
        assert_eq!(read(json!({"agentMode": "plan", "toolPermission": "always-proceed"})), ["", "", "skip-permissions"]);
        assert_eq!(read(json!({"agentMode": "plan", "toolPermission": "strict"})), ["", "", "plan"]);
        assert_eq!(read(json!({})), ["", "", ""]);
    }
}

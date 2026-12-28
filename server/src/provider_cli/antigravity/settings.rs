//! Antigravity's settings file, and the defaults for new chats in it.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::models::is_gemini;
use super::{Antigravity, ABOUT, MODES};
use crate::provider_cli::about::Asks;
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

/// Which tool calls the agent asks about, and the value for none of them. It
/// holds for every chat of the account, in any mode.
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

fn never_asks(settings: &Map<String, Value>) -> bool {
    settings.get(CONFIRMS).is_some_and(|confirms| confirms == NEVER_ASKS)
}

impl Defaults for Antigravity {
    /// A model Atelier does not offer is the terminal's own choice: here it is
    /// no default.
    fn read(&self, account: &Path) -> Result<ProviderDefaults, String> {
        let settings = saved_settings(account)?;
        let text = |key| settings.get(key).and_then(Value::as_str);
        let mode = text("agentMode").map(|mode| if mode.is_empty() { MODES.start } else { mode });
        let (model, effort) = text("model").filter(|label| is_gemini(label)).map(split).unzip();
        Ok(ProviderDefaults {
            model: model.map(str::to_string),
            effort: effort.flatten().map(|(effort, _)| effort.to_string()),
            permission_mode: MODES.full_access_mode().filter(|_| never_asks(&settings)).or(mode).map(str::to_string),
        })
    }

    fn write(&self, account: &Path, kind: &str, value: Option<&str>, models: &[Value]) -> Result<(), String> {
        let name_of = |row: &Value| row["displayName"].as_str().map(str::to_string);
        rewrite_json(&settings_file(account), |settings| {
            let saved = settings.get("model").and_then(Value::as_str).filter(|label| is_gemini(label)).map(split);
            let (key, value) = match (kind, value) {
                ("permission", mode) => {
                    // Set in the terminal, it would undo this choice.
                    if never_asks(settings) {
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

    /// Its settings can save it only for every chat at once, also for one in
    /// a mode that asks.
    fn refuses(&self, kind: &str, value: &str) -> Option<&'static str> {
        (kind == "permission" && MODES.full_access_mode() == Some(value))
            .then_some("Antigravity would then ask for no permission in any chat. Choose this mode in the chat instead.")
    }

    fn asks_less(&self, account: &Path, mode: &str) -> Option<&'static str> {
        let asks = MODES.find(mode).is_none_or(|mode| mode.asks != Asks::Never);
        (asks && never_asks(&saved_settings(account).ok()?)).then_some("Antigravity's settings turn off permission requests.")
    }

    fn effort_is_of_its_model(&self) -> bool {
        true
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

    fn holding(settings: &Value) -> tempfile::TempDir {
        let account = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(account.path().join("antigravity-cli")).unwrap();
        std::fs::write(settings_file(account.path()), settings.to_string()).unwrap();
        account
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
    fn a_default_mode_works_whatever_the_terminal_chose() {
        for (saved, mode, kept) in [
            (json!({}), Some("plan"), json!({"agentMode": "plan"})),
            (json!({"toolPermission": "always-proceed"}), Some("auto"), json!({"agentMode": "auto"})),
            (json!({"toolPermission": "always-proceed", "agentMode": "auto"}), None, json!({})),
            (json!({"toolPermission": "strict"}), Some("plan"), json!({"toolPermission": "strict", "agentMode": "plan"})),
        ] {
            let account = holding(&saved);
            Defaults::write(&Antigravity, account.path(), "permission", mode, &rows()).unwrap();
            assert_eq!(Value::Object(saved_settings(account.path()).unwrap()), kept, "{saved} {mode:?}");
            assert_eq!(Defaults::read(&Antigravity, account.path()).unwrap().permission_mode.as_deref(), mode);
        }
    }

    /// A default of it would also silence the chats in the other modes.
    #[test]
    fn the_mode_that_never_asks_is_no_default() {
        assert!(Antigravity.refuses("permission", "skip-permissions").is_some());
        for mode in MODES.known.iter().filter(|mode| mode.asks != Asks::Never) {
            assert_eq!(Antigravity.refuses("permission", mode.id), None, "{}", mode.id);
        }
        assert_eq!(Antigravity.refuses("effort", "high"), None);
    }

    #[test]
    fn a_chat_is_told_when_the_account_never_asks() {
        let told = |settings: Value, mode: &str| Antigravity.asks_less(holding(&settings).path(), mode).is_some();
        let never = json!({"toolPermission": "always-proceed"});
        assert!(told(never.clone(), "default") && told(never.clone(), "plan") && told(never.clone(), ""));
        assert!(!told(never, "skip-permissions"), "the mode says it");
        assert!(!told(json!({"toolPermission": "strict"}), "default") && !told(json!({}), "default"));
    }

    #[test]
    fn what_the_terminal_chose_is_read_as_the_default() {
        let read = |settings: Value| {
            let read = Defaults::read(&Antigravity, holding(&settings).path()).unwrap();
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

//! What a new chat of an account starts with. DeepSeek Harness has its own
//! defaults, which its other clients use, so Atelier's are in a file of their
//! own.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{kept, DeepSeek, ABOUT, MODES};
use crate::provider_cli::capabilities::Defaults;
use crate::workbench::model_rows;
use crate::workbench::provider_defaults::{OwnerSettings, ProviderDefaults};
use crate::workbench::provider_settings::{load_json, rewrite_json};

fn file(account: &Path) -> PathBuf {
    kept(account, "defaults.json")
}

impl Defaults for DeepSeek {
    fn read(&self, account: &Path) -> Result<ProviderDefaults, String> {
        let saved = load_json(&file(account))?;
        let text = |key| saved.get(key).and_then(Value::as_str).map(str::to_string);
        Ok(ProviderDefaults { model: text("model"), effort: text("effort"), permission_mode: text("permission") })
    }

    fn write(&self, account: &Path, kind: &str, value: Option<&str>, models: &[Value]) -> Result<(), String> {
        match (kind, value) {
            ("model", Some(model)) if model_rows::find(ABOUT.id, models, model).is_none() => {
                return Err(format!("DeepSeek has no model named \"{model}\"."));
            }
            ("permission", Some(mode)) if MODES.find(mode).is_none() => {
                return Err(format!("DeepSeek has no permission mode named \"{mode}\"."));
            }
            _ => {}
        }
        rewrite_json(&file(account), |saved| {
            match value {
                Some(value) => { saved.insert(kind.into(), value.into()); }
                None => { saved.shift_remove(kind); }
            }
            Ok(())
        })
    }

    fn refuses(&self, kind: &str, value: &str) -> Option<&'static str> {
        (kind == "permission" && MODES.full_access_mode() == Some(value))
            .then_some("DeepSeek would then run every command without asking, in every new chat. Choose this mode in the chat instead.")
    }

    fn asks_less(&self, _: &Path, _: &str) -> Option<&'static str> {
        None
    }

    fn effort_is_of_its_model(&self) -> bool {
        false
    }

    fn for_chat(&self, account: &Path, _: &Path) -> OwnerSettings {
        self.read(account).map(OwnerSettings::from).unwrap_or_default()
    }

    fn row_for<'a>(&self, _: &'a [Value], _: &str) -> Option<&'a Value> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_default_is_kept_until_it_is_taken_back() {
        let account = tempfile::tempdir().unwrap();
        let models = [json!({"value": "deepseek-flash"})];
        DeepSeek.write(account.path(), "model", Some("deepseek-flash"), &models).unwrap();
        DeepSeek.write(account.path(), "effort", Some("low"), &models).unwrap();
        let read = DeepSeek.read(account.path()).unwrap();
        assert_eq!((read.model.as_deref(), read.effort.as_deref(), read.permission_mode), (Some("deepseek-flash"), Some("low"), None));
        DeepSeek.write(account.path(), "model", None, &models).unwrap();
        assert_eq!(DeepSeek.read(account.path()).unwrap().model, None);
    }

    #[test]
    fn a_model_or_a_mode_it_does_not_have_is_refused_by_name() {
        let account = tempfile::tempdir().unwrap();
        for (kind, value) in [("model", "made-up"), ("permission", "acceptEdits")] {
            assert!(DeepSeek.write(account.path(), kind, Some(value), &[]).unwrap_err().contains(value));
        }
    }
}

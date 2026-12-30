//! The models offered from Antigravity: Google's own. Its plan also serves
//! other makers' models, which have their own providers in Atelier.

use std::path::Path;

use serde_json::Value;

use super::settings::saved_settings;
use super::Antigravity;
use crate::provider_cli::models::{Models, Switch};

/// The model that has two others plan and do the work.
pub(super) const ORCHESTRATOR: &str = "gemini-pro-orchestrator";

impl Models for Antigravity {
    fn one_to_start(&self) -> bool {
        false
    }

    fn recommended(&self) -> Option<&'static str> {
        None
    }

    /// The agent also comes up on the model last chosen in the terminal. One
    /// that is not offered is shown as the first that is, and the chat is
    /// switched to it.
    fn shown(&self, account: &Path, options: &Value, _: Option<&str>) -> Value {
        let orchestrator = orchestrator(account).is_ok();
        let mut options = options.clone();
        for option in options.as_array_mut().into_iter().flatten() {
            if option["id"] != "model" && option["category"] != "model" {
                continue;
            }
            let current = option["currentValue"].clone();
            let Some(choices) = option["options"].as_array_mut() else { continue };
            choices.retain(|choice| choice["value"].as_str().is_some_and(|model| {
                is_gemini(model) && (orchestrator || !model.starts_with(ORCHESTRATOR))
            }));
            let first = choices.first().map(|choice| choice["value"].clone());
            let listed = choices.iter().any(|choice| choice["value"] == current);
            if let Some(first) = first.filter(|_| !listed) {
                option["currentValue"] = first;
            }
        }
        options
    }

    fn switch(&self, account: &Path, _: Option<&str>, to: &str) -> Result<Switch, String> {
        if !is_gemini(to) {
            return Err(format!("Atelier offers only Gemini models from Antigravity CLI, so not {to}."));
        }
        if to.starts_with(ORCHESTRATOR) {
            orchestrator(account)?;
        }
        Ok(Switch { first: None, model: to.into() })
    }
}

/// Whether a model is one of Google's, from its id (`gemini-4-neon`) or its
/// name (`Gemini Neon (High)`, `Orchestrator (Carbon)`).
pub(super) fn is_gemini(model: &str) -> bool {
    let model = model.to_lowercase();
    model.starts_with("gemini") || model.starts_with("orchestrator")
}

/// Whether what runs without naming a model gets one that is offered. An
/// account that saved none gets a Gemini model.
pub(super) fn default_is_offered(account: &Path) -> bool {
    let settings = saved_settings(account).unwrap_or_default();
    let model = settings.get("model").and_then(Value::as_str).unwrap_or_default().to_lowercase();
    model.is_empty() || (is_gemini(&model) && (!model.contains("orchestrator") || orchestrator(account).is_ok()))
}

pub(super) fn takes_effort(model: &str) -> bool {
    !model.starts_with(ORCHESTRATOR)
}

/// Whether the orchestrator works with Gemini models only. The account's
/// settings can give either of its two roles to any model.
fn orchestrator(account: &Path) -> Result<(), String> {
    let settings = saved_settings(account).unwrap_or_default();
    for role in ["planner", "executor"] {
        let model = settings.get("orchestrator").and_then(|orchestrator| orchestrator[role].as_str()).unwrap_or_default().trim();
        if !model.is_empty() && !is_gemini(model) {
            return Err(format!(
                "Atelier offers only Gemini models from Antigravity CLI, and this account's {role} for the Orchestrator is {model}."
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn offered(current: &str) -> Value {
        json!([
            {"id": "model", "category": "model", "currentValue": current, "options": [
                {"value": "gemini-4-neon", "name": "Gemini Neon"},
                {"value": "gemini-pro-orchestrator-neon", "name": "Orchestrator (Neon)"},
                {"value": "claude-opus-5-5", "name": "Claude Opus 5.5"},
            ]},
            {"id": "mode", "category": "mode", "currentValue": "plan", "options": [{"value": "plan"}]},
        ])
    }

    fn models(options: &Value) -> Vec<&str> {
        options[0]["options"].as_array().unwrap().iter().map(|choice| choice["value"].as_str().unwrap()).collect()
    }

    #[test]
    fn another_makers_model_is_neither_listed_nor_current() {
        let account = tempfile::tempdir().unwrap();
        let shown = Antigravity.shown(account.path(), &offered("claude-opus-5-5"), None);
        assert_eq!(models(&shown), ["gemini-4-neon", "gemini-pro-orchestrator-neon"]);
        assert_eq!(shown[0]["currentValue"], "gemini-4-neon");
        assert_eq!(shown[1], offered("")[1], "only the models are filtered");
        let kept = Antigravity.shown(account.path(), &offered("gemini-pro-orchestrator-neon"), None);
        assert_eq!(kept[0]["currentValue"], "gemini-pro-orchestrator-neon");
    }

    #[test]
    fn the_orchestrator_is_offered_while_both_its_roles_are_gemini_models() {
        for (role, model, offers) in [
            ("planner", "", true),
            ("planner", "Gemini Neon (High)", true),
            ("executor", "gemini-4-carbon", true),
            ("planner", "Claude Opus 5.5 (High)", false),
            ("executor", "claude-sonnet-5-5", false),
        ] {
            let account = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(account.path().join("antigravity-cli")).unwrap();
            let settings = json!({"orchestrator": {role: model}}).to_string();
            std::fs::write(account.path().join("antigravity-cli/settings.json"), settings).unwrap();
            let shown = Antigravity.shown(account.path(), &offered("gemini-4-neon"), None);
            assert_eq!(models(&shown).len() == 2, offers, "{role} {model}");
            assert_eq!(Antigravity.switch(account.path(), None, "gemini-pro-orchestrator").is_ok(), offers, "{role} {model}");
            assert!(Antigravity.switch(account.path(), None, "gemini-4-neon").is_ok());
        }
    }
}

//! Which row of a provider's model list a saved model is.
//!
//! A row's `value` can be an alias the provider moves to its newest model, so
//! each row also carries `resolvedModel`, the exact model it runs. A chat and
//! a starred default are kept as the exact model, and found again here: one
//! answer for the star, the picker and the model a new chat connects on.

use serde_json::{json, Value};

use crate::provider_cli::ProviderId;

/// The provider's own row for "whatever you recommend".
pub const RECOMMENDED: &str = "default";

/// The row a saved model means, or none when the list no longer has it.
pub fn find<'a>(provider: &str, rows: &'a [Value], saved: &str) -> Option<&'a Value> {
    rows.iter()
        .find(|row| row["value"] == saved)
        .or_else(|| rows.iter().find(|row| row["value"] != RECOMMENDED && row["resolvedModel"] == saved))
        .or_else(|| rows.iter().find(|row| row["resolvedModel"] == saved))
        .or_else(|| crate::provider_cli::find(&ProviderId::stored(provider)).ok()?.defaults().yes()?.row_for(rows, saved))
}

/// The row used when nothing is saved, or what was saved is gone.
pub fn fallback(rows: &[Value]) -> Option<&Value> {
    rows.iter().find(|row| row["value"] == RECOMMENDED).or_else(|| rows.first())
}

/// The exact model to keep for a row's value. "Recommended" is kept as it is:
/// it is a choice to follow the provider.
pub fn exact(rows: &[Value], value: &str) -> String {
    rows.iter()
        .find(|row| value != RECOMMENDED && row["value"] == value)
        .and_then(|row| row["resolvedModel"].as_str())
        .unwrap_or(value)
        .to_string()
}

/// The model a new chat runs with `saved` as the default, as its row.
pub fn default_model(provider: &str, rows: &[Value], saved: Option<&str>) -> Value {
    saved
        .and_then(|saved| find(provider, rows, saved))
        .or_else(|| fallback(rows))
        .map(|row| json!({"value": row["value"], "resolvedModel": row["resolvedModel"], "displayName": row["displayName"]}))
        .unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_model_keeps_its_row_or_falls_back_to_the_recommended_one() {
        let rows = [
            json!({"value": "default", "resolvedModel": "big-2"}),
            json!({"value": "big", "resolvedModel": "big-2"}),
            json!({"value": "small-1", "resolvedModel": "small-1"}),
        ];
        let on = |saved| default_model("any", &rows, saved)["value"].clone();
        assert_eq!(on(Some("big-2")), "big", "a named row wins over the recommended one");
        assert_eq!(on(Some("big")), "big");
        assert_eq!(on(Some("big-1")), "default");
        assert_eq!(on(None), "default");
        assert_eq!(default_model("any", &rows[1..], None)["value"], "big");
        assert_eq!(default_model("any", &[], Some("big")), Value::Null);
        assert_eq!(exact(&rows, "big"), "big-2");
        assert_eq!(exact(&rows, "default"), "default");
        assert_eq!(exact(&rows, "unlisted"), "unlisted");
    }
}

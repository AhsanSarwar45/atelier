//! Which row of a provider's model list a saved model is.
//!
//! A row's `value` can be an alias the provider moves to its newest model, so
//! each row also carries `resolvedModel`, the exact model it runs. A chat and
//! a starred default are kept as the exact model, and found again here: one
//! answer for the star, the picker and the model a new chat connects on.

use serde_json::{json, Value};

use super::store::Session;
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

/// The row used when nothing is saved, or what was saved is not found.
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

/// The model a chat starts on when nobody named one, from the models its
/// provider serves now. One in memory already answers at once, where another
/// makes the runtime unload it and read a new one from disk. After that comes
/// the model of the last chat, if it is still served, and then the first.
pub fn to_start_on(rows: &[Value], last: Option<&str>) -> Option<String> {
    rows.iter()
        .find(|row| row["resident"] == true)
        .or_else(|| rows.iter().find(|row| last.is_some_and(|last| row["value"] == last)))
        .or_else(|| rows.first())
        .and_then(|row| row["value"].as_str())
        .map(str::to_string)
}

/// Whether a chat waits for the user to choose its model. Its agent cannot
/// start before that, so it has none and is still not asleep.
pub fn waits_for_one(session: &Session) -> bool {
    session.model.is_none() && needed_to_start(&session.provider)
}

/// Whether this provider's chats need a model before they can start.
pub fn needed_to_start(provider: &str) -> bool {
    crate::provider_cli::find(&ProviderId::stored(provider)).is_ok_and(|cli| cli.models().one_to_start())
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

    #[test]
    fn a_chat_nobody_named_a_model_for_starts_on_the_one_that_is_ready_soonest() {
        let row = |value: &str, resident: bool| json!({"value": value, "resident": resident});
        let on = |rows: &[Value], last| to_start_on(rows, last);
        assert_eq!(on(&[row("a", false), row("b", true)], Some("a")).as_deref(), Some("b"), "one in memory needs no loading");
        let none_loaded = [row("a", false), row("b", false)];
        assert_eq!(on(&none_loaded, Some("b")).as_deref(), Some("b"));
        assert_eq!(on(&none_loaded, Some("deleted")).as_deref(), Some("a"), "the last model is no longer served");
        assert_eq!(on(&none_loaded, None).as_deref(), Some("a"));
        assert_eq!(on(&[], Some("a")), None);
    }
}

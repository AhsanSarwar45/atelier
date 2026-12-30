//! The conditions this app knows how to draw, and nobody's words for them.
//!
//! What belongs here is provider-neutral: the standing a condition puts a chat
//! in and the word the user sees. What an agent's own words or the free-form
//! `data` of its errors mean is read by its adapter into a
//! [`crate::provider_cli::Failure`], and the test at the foot of this file
//! keeps the two apart (bw-d516).

use serde_json::{json, Value};

/// An ACP error as a sentence a reader can act on.
///
/// A JSON-RPC error is written for a caller: a code, a short message, and a
/// free-form `data` that carries whatever structure the far end wanted to
/// hand over. `Display` for the protocol's error type prints the message and
/// then the whole of `data`, pretty-printed, which is how a chat came to draw
/// `Resource not found: a22f34ef-...: { "uri": "a22f34ef-..." }` in red at the
/// foot of the screen — a sentence, an id nobody can use, and a JSON object,
/// none of it telling the user what happened or what to do (bw-m15v.3).
///
/// So structure stays out. `data` is shown to the user only when it is itself a
/// sentence, which is what a provider puts there when it has more to say than
/// fits in the message, or a `details` sentence inside an object, which is where
/// a bare `Internal error` can keep its whole account. Any other structure is
/// for whatever reads structure. And
/// the one condition the protocol names in a way the user cares about gets
/// the app's own words rather than the wire's, because the wire's are the
/// code's name with an id after them.
pub fn in_plain_words(code: i32, message: &str, data: Option<&Value>) -> String {
    if code == RESOURCE_NOT_FOUND {
        return "The provider couldn't find a referenced resource.".into();
    }
    let said = message.trim();
    let more = data.and_then(words_in);
    match more.map(str::trim).filter(|more| !more.is_empty()) {
        Some(more) if said.is_empty() => more.into(),
        Some(more) if !more.contains(said) => format!("{said}: {more}"),
        Some(more) => more.into(),
        None => said.into(),
    }
}

/// The sentence in an error's `data`. The protocol's library puts the `data` of
/// an error that ends one of its tasks under another `data`.
fn words_in(data: &Value) -> Option<&str> {
    data.as_str().or_else(|| data["details"].as_str()).or_else(|| data.get("data").and_then(words_in))
}

/// ACP's own code for an agent that needs the user to sign in first.
pub const AUTH_REQUIRED: i32 = -32000;

/// ACP's own code for a thing that was asked for and is not there.
pub const RESOURCE_NOT_FOUND: i32 = -32002;

/// The one thing a chat cannot go on without, when it is the thing that is
/// gone. Said where the refusal answered an attempt to take up the chat's own
/// conversation again, rather than anything the conversation mentioned.
pub const NO_SUCH_CONVERSATION: &str =
    "The provider could not find this conversation. It was either cleared or \
     never written down.";

/// The same condition, survived rather than suffered: the chat is carrying on
/// somewhere the provider does not remember, and the user should know its
/// memory starts here even though the screen still holds everything said.
pub const CONVERSATION_IS_GONE: &str =
    "The provider no longer has this conversation, so it carries on in a fresh \
     one. Everything said above is still here, but the provider cannot read it.";

/// The same, where Atelier has the chat's messages for the agent.
pub const CONVERSATION_IS_RESTORED: &str = "The provider no longer has this conversation. Restored from Atelier's copy.";

/// What a chat is doing, in the words of the condition standing over it.
///
/// The server publishes this as a canonical `session.state` event. Live
/// subscribers and restored snapshots consume that same event; the browser
/// never reconstructs state from a notice or restores an earlier activity.
pub fn standing(signal: &Value) -> (&'static str, &'static str) {
    let state = match signal["severity"].as_str() {
        Some("blocking") => "stopped",
        Some("info") | Some("warning") => "running_tool",
        _ => "errored",
    };
    let word = match signal["kind"].as_str().unwrap_or_default() {
        "usage_limit" => "Limit reached",
        "insufficient_balance" => "Insufficient balance",
        "rate_limit" => "Rate limited",
        "authentication" => "Sign-in required",
        "authorization" => "Not allowed",
        "service_unavailable" => "Provider unavailable",
        "network" => "Connection lost",
        "provider_error" => "Provider failed",
        "retrying" => "Retrying",
        "interrupted" => "Interrupted",
        "model_unavailable" => "Model unavailable",
        "context_limit" => "Context limit reached",
        "refusal" => "Declined",
        "turn_limit" => "Max turns reached",
        "runtime_stopped" => "Runtime stopped",
        _ => "Provider error",
    };
    (state, word)
}

/// Which of two conditions standing at once the chat wears.
///
/// The same order the screen sorts by: what stops the chat outranks what only
/// spoiled the turn.
pub fn loudness(signal: &Value) -> u8 {
    match signal["severity"].as_str() {
        Some("blocking") => 4,
        Some("error") => 3,
        Some("warning") => 2,
        _ => 1,
    }
}

pub fn resolved(kind: &str) -> Value {
    json!({"id":format!("condition:{kind}"),"kind":kind,"phase":"resolved","severity":"info","scope":"turn"})
}

#[cfg(test)]
mod tests {
    /// Nothing in here is written in a kit's language.
    ///
    /// The manager, on the fix that first put a vendor's phrasing in this
    /// file: "you need to use proper acp integration, don't put any provider
    /// specific stuff". This is that line, drawn where it can be checked. A
    /// reading that needs a kit's habits belongs in its adapter.
    #[test]
    fn native_workbench_services_the_neutral_core_speaks_no_kit_s_language() {
        let source = include_str!("provider_messages.rs");
        let body = source.split("#[cfg(test)]").next().unwrap().to_lowercase();
        for word in [
            "claude", "codex", "anthropic", "openai", "gemini", "goose", "copilot",
            "you've hit", "try again at", "rate_limit_info", "resetsat",
        ] {
            assert!(!body.contains(word), "the neutral core says `{word}`");
        }
    }
}

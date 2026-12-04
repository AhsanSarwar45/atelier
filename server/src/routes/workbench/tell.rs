//! Telling a chat something as the user's next message: a proposal's
//! answer (tasks), a grid draft's or an N/A request's (grids), a worker's
//! message or report, a watcher's warning, the ledger.

use super::WorkbenchState;
use serde_json::json;

/// Where a line Atelier sends into a chat on its own came from: its `kind`
/// (`workflow`, `task`, `proposal`, `grid`, `worker`, `limit`) and a short
/// `label` the chat shows for it. It travels with the line, while it waits
/// and onto the recorded message, so the chat draws every such line as one
/// automated message instead of guessing from its words.
pub(crate) fn from(kind: &str, label: impl Into<String>) -> serde_json::Value {
    json!({"kind": kind, "label": label.into()})
}

/// `from` for a line that carries someone's request of the chat, as the
/// owner's own words do: the main chat's brief and messages to a worker, a
/// workflow stage's prompt. The drift watcher reads these as what the chat
/// was asked to do (`Store::asks`).
pub(crate) fn asking(kind: &str, label: impl Into<String>) -> serde_json::Value {
    json!({"kind": kind, "label": label.into(), "asks": true})
}

/// When a line goes into a chat that is in a turn. Every sender has the same
/// three choices; the default is `AfterToolCall`.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum When {
    /// Into the running turn at once, as the user's Send now is: the turn is
    /// interrupted and the line is read next (`--urgent`, `urgent`).
    Urgent,
    /// Into the running turn after its current tool call: the call finishes
    /// with its own output, and the chat reads the line before its next step.
    #[default]
    AfterToolCall,
    /// Queued until the end of the turn, in the same queue as the user's
    /// queued messages (`--queue`, `queue`).
    TurnEnd,
}

impl When {
    /// The choice a request's `urgent` and `queue` fields make.
    pub(super) fn chosen(urgent: bool, queue: bool) -> Result<When, String> {
        match (urgent, queue) {
            (true, true) => Err("choose one of urgent and queue, not both".into()),
            (true, false) => Ok(When::Urgent),
            (false, true) => Ok(When::TurnEnd),
            (false, false) => Ok(When::AfterToolCall),
        }
    }
}

/// Send a line into a chat as the user's next message. A chat between turns
/// gets it now (woken if it sleeps); a chat in a turn gets it as `when` says.
/// A send the chat refuses is queued instead, so the message is never lost. Every
/// line Atelier sends into a chat on its own goes through here. Says what
/// became of it.
pub(super) async fn tell_chat(state: &WorkbenchState, session: &str, text: String, from: serde_json::Value, when: When) -> Delivery {
    use crate::workbench::protocol::{Command, CommandKind};
    let command = |kind| Command {
        kind,
        fields: serde_json::Map::from_iter([
            ("sessionId".into(), json!(session)),
            ("text".into(), json!(text)),
            ("images".into(), json!([])),
            ("from".into(), from.clone()),
        ]),
    };
    let busy = state.registry.mid_turn(session).await.unwrap_or(false);
    if busy && when == When::AfterToolCall {
        // Steered into the turn: the provider reads it once the running tool
        // call has finished. A driver that cannot steer has it queued.
        if state.registry.steer(&command(CommandKind::PromptSend)).await {
            state.publish_external_sessions().await;
            return Delivery::AfterToolCall;
        }
    }
    if busy && when == When::Urgent {
        // A send during a turn interrupts it, as the user's Send now does.
        match state.registry.execute(&command(CommandKind::PromptSend)).await {
            Ok(_) => {
                state.publish_external_sessions().await;
                return Delivery::Interrupted;
            }
            Err(error) => tracing::warn!(chat = session, %error, "a chat's turn could not be interrupted for a message"),
        }
    }
    let queued = |reply: &serde_json::Value| Delivery::Queued(reply["queued"]["id"].as_str().map(str::to_string));
    let first = if busy { CommandKind::PromptQueue
    } else { CommandKind::PromptSend };
    let error = match state.registry.execute(&command(first)).await {
        Ok(reply) if busy => return queued(&reply),
        Ok(_) => return Delivery::Sent,
        Err(error) => error,
    };
    tracing::warn!(chat = session, %error, "a message could not be sent");
    if first == CommandKind::PromptSend {
        match state.registry.execute(&command(CommandKind::PromptQueue)).await {
            Ok(reply) => return queued(&reply),
            Err(error) => tracing::warn!(chat = session, %error, "a message could not be queued either"),
        }
    }
    Delivery::Queued(None)
}

/// Cancel the lines Atelier left waiting for chat `session` that `which`
/// picks; the user's own waiting messages carry no `from` and are never
/// offered to it. One already on its way is not taken. Says how many were.
pub(super) async fn take_back(state: &WorkbenchState, session: &str, which: impl Fn(&serde_json::Value) -> bool) -> usize {
    use crate::workbench::protocol::{Command, CommandKind};
    let waiting = state.database().queued_messages(session.to_string()).await.unwrap_or_default();
    let mut taken = 0;
    for message in waiting.iter().filter(|message| message.get("from").is_some() && which(message)) {
        let Some(id) = message["id"].as_str() else { continue };
        let fields = serde_json::Map::from_iter([("sessionId".into(), json!(session)), ("queuedId".into(), json!(id))]);
        if state.registry.execute(&Command { kind: CommandKind::PromptDrop, fields }).await.is_ok() {
            taken += 1;
        }
    }
    if taken > 0 {
        state.publish_external_sessions().await;
    }
    taken
}

/// What became of a line told to a chat.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Delivery {
    /// Sent as the chat's next prompt.
    Sent,
    /// Sent into the chat's running turn, which was interrupted for it.
    Interrupted,
    /// Sent into the chat's running turn, to be read after its current tool call.
    AfterToolCall,
    /// Queued until the chat's turn ends, with the queued message's ID when
    /// queuing succeeded.
    Queued(Option<String>),
}

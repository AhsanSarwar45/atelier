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

/// `from` for a line that says what the user did just now, such as their answer
/// to a proposal. A chat it wakes may ask them for something first.
pub(crate) fn by_the_user(kind: &str, label: impl Into<String>) -> serde_json::Value {
    json!({"kind": kind, "label": label.into(), "byUser": true})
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
///
/// A line already waiting in the chat's queue, the same words from the same
/// sender, is not queued again, so a sender that repeats itself, such as a
/// workflow re-entering a stage, never stacks copies. A chat whose account is
/// stopped at its usage level refuses the send, so the line waits there once.
///
/// A line the chat was already given and has not answered is not given again
/// (`Unanswered`): a sender driven by the chat's own events, such as the
/// ledger summary after a compaction, could otherwise feed itself, each copy
/// making the agent act and the act sending the next copy.
pub(super) async fn tell_chat(state: &WorkbenchState, session: &str, text: String, from: serde_json::Value, when: When) -> Delivery {
    let key = unanswered_key(&text, &from);
    if let Some(key) = &key {
        if state.unanswered().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).holds(session, key) {
            return Delivery::Unanswered;
        }
    }
    match deliver(state, session, text, from, when).await {
        Delivery::Queued(queued) => match account_stopped(state, session).await {
            Some(level) => Delivery::Stopped(queued, level),
            None => Delivery::Queued(queued),
        },
        delivered => {
            if let Some(key) = key {
                state.unanswered().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).given(session, key);
            }
            delivered
        }
    }
}

/// What makes two lines the same line: the sender's own `key` when it gives
/// one (the ledger summary is one line whatever its entry count), else its
/// kind, label and words. A request of the chat (`asking`), which a person
/// may repeat on purpose, has none.
fn unanswered_key(text: &str, from: &serde_json::Value) -> Option<String> {
    if from["asks"] == true {
        return None;
    }
    if let Some(key) = from["key"].as_str() {
        return Some(key.to_string());
    }
    let kind = from["kind"].as_str()?;
    Some(format!("{kind}\u{1f}{}\u{1f}{text}", from["label"].as_str().unwrap_or("")))
}

/// The lines Atelier gave each chat that the chat has not answered yet. A
/// chat answers by doing something: starting a tool call, or ending a turn
/// ready for the next. A turn the provider refused, as at a usage limit, is
/// not an answer. Held in memory: a restart forgets it, which costs at most
/// one repeated line.
#[derive(Default)]
pub(crate) struct Unanswered(std::collections::HashMap<String, std::collections::HashSet<String>>);

impl Unanswered {
    fn holds(&self, chat: &str, key: &str) -> bool {
        self.0.get(chat).is_some_and(|keys| keys.contains(key))
    }

    fn given(&mut self, chat: &str, key: String) {
        self.0.entry(chat.to_string()).or_default().insert(key);
    }

    /// Chat `chat` acted, so everything it was given has been read.
    pub(crate) fn answered(&mut self, chat: &str) {
        self.0.remove(chat);
    }
}

async fn deliver(state: &WorkbenchState, session: &str, text: String, from: serde_json::Value, when: When) -> Delivery {
    use crate::workbench::protocol::{Command, CommandKind};
    if let Some(waiting) = already_queued(state, session, &text, &from).await {
        // The waiting copy goes now if the chat can take it; otherwise it
        // keeps waiting.
        if state.registry.mid_turn(session).await.unwrap_or(true) {
            return Delivery::Queued(Some(waiting));
        }
        let push = Command {
            kind: CommandKind::PromptPush,
            fields: serde_json::Map::from_iter([
                ("sessionId".into(), json!(session)),
                ("queuedId".into(), json!(waiting)),
                ("from".into(), from),
            ]),
        };
        return match state.registry.execute(&push).await {
            // Its agent waits for the user first.
            Ok(reply) if reply["queued"]["pushed"] == false => Delivery::Queued(Some(waiting)),
            Ok(_) => {
                state.publish_external_sessions().await;
                Delivery::Sent
            }
            Err(_) => Delivery::Queued(Some(waiting)),
        };
    }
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
    let queued = |reply: &serde_json::Value| Delivery::Queued(reply["queued"]["id"].as_str().map(str::to_string));
    if busy && when == When::Urgent {
        // A send during a turn interrupts it, as the user's Send now does.
        match state.registry.execute(&command(CommandKind::PromptSend)).await {
            // Its agent waits for the user first, and there is no turn.
            Ok(reply) if reply["queued"]["pushed"] == false => return queued(&reply),
            Ok(_) => {
                state.publish_external_sessions().await;
                return Delivery::Interrupted;
            }
            Err(error) => tracing::warn!(chat = session, %error, "a chat's turn could not be interrupted for a message"),
        }
    }
    let first = if busy { CommandKind::PromptQueue
    } else { CommandKind::PromptSend };
    let error = match state.registry.execute(&command(first)).await {
        // A chat between turns queues it when its agent waits for the user first.
        Ok(reply) if busy || reply["queued"]["pushed"] == false => return queued(&reply),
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

/// The stop level of the account chat `session` runs on, while its usage is
/// over that level; `None` while it may run.
pub(super) async fn account_stopped(state: &WorkbenchState, session: &str) -> Option<u8> {
    let chat = state.database().get_session(session.to_string()).await.ok()??;
    crate::workbench::usage_stop::stopped_level(&chat.provider, chat.profile.as_deref())
}

/// The ID of a line waiting in chat `session`'s queue with these words from
/// this sender, the same `kind` and `label`.
async fn already_queued(state: &WorkbenchState, session: &str, text: &str, from: &serde_json::Value) -> Option<String> {
    let waiting = state.database().queued_messages(session.to_string()).await.ok()?;
    waiting
        .iter()
        .find(|message| {
            message["text"].as_str() == Some(text)
                && message["from"]["kind"] == from["kind"]
                && message["from"]["label"] == from["label"]
        })
        .and_then(|message| message["id"].as_str().map(str::to_string))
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
    /// Queued until the stop on the chat's account lifts: its usage reached
    /// its stop level, in percent (`usage_stop`).
    Stopped(Option<String>, u8),
    /// Not sent: the chat was given the same line and has not answered it.
    Unanswered,
}

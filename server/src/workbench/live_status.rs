//! What each chat with a running agent is doing now.
//!
//! A chat's status is never saved. The table here holds one entry for each
//! chat that has an agent, from before the agent starts until its process has
//! ended: the holder of the chat's place (`registry/place.rs`) keeps a
//! [`Lease`], and the entry goes when the lease does, however the agent ended.
//! So a chat with no entry has no process, and it is [`CLOSED`]. Nothing saved
//! of a chat is asked, so nothing saved can say otherwise.
//!
//! What the last turn came to is history, kept with the chat's notices
//! (`session_notice.since_state`), and no status is ever read from it.
use super::protocol::Event;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// The `source` of the event that says a chat's agent has ended. It is about
/// the agent that went, so it never touches the entry of one started since.
pub const AGENT_ENDED: &str = "agent-ended";

/// The status of a chat whose agent is about to start.
const STARTING: (&str, &str) = ("starting", "Starting");

/// The status of an open chat whose agent has nothing to do.
pub const READY: (&str, &str) = ("idle", "Ready");

/// The status of every chat that has no agent, one that never had any included.
pub const CLOSED: (&str, &str) = ("dormant", "Closed");

#[derive(Clone, Debug)]
struct Entry {
    lease: u64,
    /// The newest `session.state` event.
    event: Value,
    /// Since when the chat has been in this state under this label and detail.
    since: String,
    /// Since when the current busy turn has been running, or `None` when idle/starting.
    turn_since: Option<String>,
    /// The event's number, or 0 while nothing has been said.
    seq: i64,
}

impl Entry {
    fn state(&self) -> &str {
        self.event["state"].as_str().unwrap_or_default()
    }
}

/// One chat's status as its running agent last gave it.
#[derive(Clone, Debug)]
pub struct Now {
    pub event: Value,
    pub since: String,
    pub turn_since: Option<String>,
    pub seq: i64,
}

impl Now {
    pub fn state(&self) -> &str {
        self.event["state"].as_str().unwrap_or_default()
    }

    fn of(entry: &Entry) -> Self {
        Self {
            event: entry.event.clone(),
            since: entry.since.clone(),
            turn_since: entry.turn_since.clone(),
            seq: entry.seq,
        }
    }
}

#[derive(Default)]
struct Table {
    leases: u64,
    chats: HashMap<String, Entry>,
}

/// The chats that have an agent. Cheap to clone; every clone is one table.
#[derive(Clone, Default)]
pub struct Live(Arc<Mutex<Table>>);

/// The entries as they stood before a batch (`Live::restore`).
pub struct Before(HashMap<String, Entry>);

impl Live {
    fn table(&self) -> MutexGuard<'_, Table> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Enter a chat whose agent is about to start.
    pub fn attach(&self, id: &str) -> u64 {
        let mut table = self.table();
        table.leases += 1;
        let lease = table.leases;
        let at = chrono::Utc::now().to_rfc3339();
        let event = json!({
            "type": "session.state", "sessionId": id, "seq": 0, "at": at,
            "state": STARTING.0, "label": STARTING.1, "detail": null, "call": null,
        });
        table.chats.insert(id.to_string(), Entry { lease, event, since: at, turn_since: None, seq: 0 });
        lease
    }

    /// Take out the entry of `lease`, and answer what it last was. `None` when
    /// another agent has the chat already.
    pub fn detach(&self, id: &str, lease: u64) -> Option<Now> {
        let mut table = self.table();
        table.chats.get(id).filter(|entry| entry.lease == lease)?;
        table.chats.remove(id).map(|entry| Now::of(&entry))
    }

    pub fn is_attached(&self, id: &str) -> bool {
        self.table().chats.contains_key(id)
    }

    pub fn state(&self, id: &str) -> Option<String> {
        self.table().chats.get(id).map(|entry| entry.state().to_string())
    }

    pub fn now(&self, id: &str) -> Option<Now> {
        self.table().chats.get(id).map(Now::of)
    }

    /// Every chat that has an agent, with its status.
    pub fn all(&self) -> Vec<(String, Now)> {
        self.table().chats.iter().map(|(id, entry)| (id.clone(), Now::of(entry))).collect()
    }

    /// The chats in the middle of a turn.
    pub fn active(&self) -> Vec<String> {
        let table = self.table();
        let active = table.chats.iter().filter(|(_, entry)| super::status::is_active(entry.state()));
        active.map(|(id, _)| id.clone()).collect()
    }

    /// Take in what a chat's agent said of its status. Answers the state
    /// before it, or `None` for a chat without an agent. An event older than
    /// the entry changes nothing; one with the same number replaces it,
    /// because a batch that was rolled back gives its numbers out again.
    pub fn say(&self, id: &str, seq: i64, at: &str, event: &Event) -> Option<String> {
        let mut table = self.table();
        let entry = table.chats.get_mut(id)?;
        let before = entry.state().to_string();
        if seq < entry.seq {
            return Some(before);
        }
        let mut said = serde_json::to_value(event).unwrap_or_default();
        said["seq"] = json!(seq);
        let next_state = said["state"].as_str().unwrap_or_default();
        if said["state"] != entry.event["state"]
            || label(&said) != label(&entry.event)
            || detail(&said) != detail(&entry.event)
        {
            entry.since = at.to_string();
        }
        if is_busy(next_state) {
            if entry.turn_since.is_none() {
                entry.turn_since = Some(at.to_string());
            }
        } else {
            entry.turn_since = None;
        }
        entry.event = said;
        entry.seq = seq;
        Some(before)
    }

    pub fn before(&self) -> Before {
        Before(self.table().chats.clone())
    }

    /// Put back what a rolled-back batch said, for the agents still there.
    pub fn restore(&self, before: Before) {
        let mut table = self.table();
        for (id, was) in before.0 {
            if let Some(entry) = table.chats.get_mut(&id).filter(|entry| entry.lease == was.lease) {
                *entry = was;
            }
        }
    }

    /// Make a chat look as if it had an agent in `state`, for a test.
    #[cfg(test)]
    pub fn pretend(&self, id: &str, state: &str) {
        if !self.is_attached(id) {
            self.attach(id);
        }
        let mut table = self.table();
        let entry = table.chats.get_mut(id).expect("attached above");
        entry.event["state"] = json!(state);
        entry.event["label"] = json!("");
    }

    /// The lease a chat's entry belongs to, for a test.
    #[cfg(test)]
    pub fn lease_of(&self, id: &str) -> Option<u64> {
        self.table().chats.get(id).map(|entry| entry.lease)
    }

    /// The SQL function `chat_state(id)`: the state of a chat that has an
    /// agent, and NULL for one that has none.
    pub fn register(&self, connection: &rusqlite::Connection) -> rusqlite::Result<()> {
        use rusqlite::functions::FunctionFlags;
        let live = self.clone();
        connection.create_scalar_function(
            "chat_state",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DIRECTONLY,
            move |context| Ok(live.state(context.get_raw(0).as_str()?)),
        )
    }
}

fn label(event: &Value) -> &str {
    event["label"].as_str().unwrap_or_default()
}

fn detail(event: &Value) -> &str {
    event["detail"].as_str().unwrap_or_default()
}

fn is_busy(state: &str) -> bool {
    super::status::is_mid_turn(state) || state == "waiting_for_agents"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(state: &str, label: &str) -> Event {
        serde_json::from_value(json!({
            "type": "session.state", "sessionId": "chat", "seq": 0, "at": "now", "state": state, "label": label,
        }))
        .unwrap()
    }

    #[test]
    fn a_chat_has_a_status_only_while_it_has_an_agent() {
        let live = Live::default();
        assert_eq!(live.say("chat", 1, "at 1", &said("streaming", "Working")), None);
        assert_eq!(live.state("chat"), None);

        let first = live.attach("chat");
        assert_eq!(live.state("chat").as_deref(), Some("starting"));
        live.say("chat", 1, "at 1", &said("streaming", "Working"));
        assert_eq!(live.active(), ["chat"]);

        // The next agent is there already: the first one's end is not its end.
        let second = live.attach("chat");
        assert!(live.detach("chat", first).is_none());
        live.say("chat", 2, "at 2", &said("idle", "Ready"));
        assert!(live.active().is_empty());
        assert_eq!(live.detach("chat", second).unwrap().state(), "idle");
        assert!(!live.is_attached("chat"));
    }

    #[test]
    fn a_status_is_timed_from_when_it_began() {
        let live = Live::default();
        live.attach("chat");
        for (seq, state) in [(1, "thinking"), (2, "streaming"), (3, "streaming")] {
            live.say("chat", seq, &format!("at {seq}"), &said(state, "Working"));
        }
        assert_eq!(live.now("chat").unwrap().since, "at 2");
        // What was said before the newest status changes nothing.
        live.say("chat", 1, "late", &said("idle", "Ready"));
        assert_eq!(live.now("chat").unwrap().state(), "streaming");
    }

    #[test]
    fn a_batch_that_is_rolled_back_said_nothing() {
        let live = Live::default();
        live.attach("chat");
        live.say("chat", 1, "at 1", &said("streaming", "Working"));
        let before = live.before();
        live.say("chat", 2, "at 2", &said("idle", "Ready"));
        live.restore(before);
        assert_eq!(live.state("chat").as_deref(), Some("streaming"));
        // An agent that has gone meanwhile does not come back.
        let before = live.before();
        live.detach("chat", live.lease_of("chat").unwrap());
        live.restore(before);
        assert!(!live.is_attached("chat"));
    }
}

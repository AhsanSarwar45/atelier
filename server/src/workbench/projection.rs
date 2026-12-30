//! Canonical event-history projection shared by replay and the live tail.
//!
//! The browser contract is JSON, so transcript rows deliberately remain
//! lossless JSON values at this boundary. Provider input is typed by
//! [`Event`](super::protocol::Event); this module owns the semantics which were
//! previously available only through `src/workbench/fold.ts`.

use super::protocol::{Event, EventKind};
use chrono::DateTime;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Projection {
    pub view: Value,
}

impl Projection {
    pub fn items(&self) -> &[Value] {
        self.view["items"].as_array().expect("projection items")
    }

    pub fn agents(&self) -> &[Value] {
        self.view["agents"].as_array().expect("projection agents")
    }

    /// The folded subagents, moved out rather than copied.
    pub fn take_agents(&mut self) -> Vec<Value> {
        match self.view.get_mut("agents").map(Value::take) {
            Some(Value::Array(agents)) => agents,
            _ => Vec::new(),
        }
    }
}

/// Whether folding an event of this kind can change the chat's subagents.
/// Every other kind only reads them, so a caller that has a chat's subagents
/// need not copy or compare them for it.
pub fn changes_agents(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::AgentStarted
            | EventKind::AgentProgress
            | EventKind::AgentRelayed
            | EventKind::AgentIdentified
            | EventKind::AgentFinished
            | EventKind::AgentResumed
            | EventKind::TranscriptReset
    )
}

fn empty_menu() -> Value {
    json!({
        "commands": [], "skills": [], "models": [], "efforts": [],
        "permissionModes": [], "collaborationModes": [],
        "agentDefinitions": [], "agentControls": []
    })
}

pub(crate) fn empty_view() -> Map<String, Value> {
    let mut view = Map::new();
    view.insert("provider".into(), Value::Null);
    view.insert("items".into(), json!([]));
    view.insert("state".into(), json!("starting"));
    view.insert("stateLabel".into(), json!("Starting"));
    view.insert("stateDetail".into(), Value::Null);
    view.insert("stateCall".into(), Value::Null);
    view.insert("stateSince".into(), Value::Null);
    view.insert("turnSince".into(), Value::Null);
    view.insert("cost".into(), Value::Null);
    view.insert("context".into(), Value::Null);
    view.insert("todos".into(), json!([]));
    view.insert("agents".into(), json!([]));
    view.insert("permissionMode".into(), Value::Null);
    view.insert("autoApprove".into(), json!(false));
    view.insert("model".into(), Value::Null);
    view.insert("effort".into(), Value::Null);
    view.insert("collaborationMode".into(), Value::Null);
    // The account the chat was started on, or null for the one the computer
    // is signed in with. Taken off the start record rather than looked up,
    // so a chat still says which account it ran on after that account has
    // been deleted (bw-5ihw.7).
    view.insert("profile".into(), Value::Null);
    view.insert("menu".into(), empty_menu());
    view.insert("thinkingTokens".into(), json!(0));
    view.insert("error".into(), Value::Null);
    view.insert("lastSeq".into(), json!(0));
    view.insert("historyCursor".into(), Value::Null);
    view.insert("hasOlder".into(), json!(false));
    view
}

fn value(event: &Event, field: &str) -> Value {
    event.fields.get(field).cloned().unwrap_or(Value::Null)
}

/// A call's arguments, always an object.
///
/// The projection replays a durable record, and the record on a machine that
/// has run ACP already holds started calls whose `input` is null: ACP
/// announces a `tool_call` before it knows what the call was given. The wire
/// contract says this field is an object and every reader takes a key off it
/// without asking, so one such row took the whole transcript down as the page
/// opened (bw-t26l.20).
fn arguments(event: &Event, field: &str) -> Value {
    match event.fields.get(field) {
        Some(Value::Object(fields)) => Value::Object(fields.clone()),
        _ => json!({}),
    }
}

fn string(event: &Event, field: &str) -> String {
    event
        .fields
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn integer(event: &Event, field: &str) -> i64 {
    event
        .fields
        .get(field)
        .and_then(Value::as_i64)
        .unwrap_or_default()
}

fn truthy_string(event: &Event, field: &str) -> Value {
    match event.fields.get(field).and_then(Value::as_str) {
        Some(value) if !value.is_empty() => json!(value),
        _ => Value::Null,
    }
}

/// The terminal a command is running, kept on the row it is read back from.
///
/// A chat read out of the record is built here rather than by the browser's
/// own fold, and this was the one field the two disagreed about: live, a
/// command was a terminal; reloaded, the same command was a paragraph again,
/// because the projection never carried it. Measured on a live chat on
/// 2026-09-04 — the terminal was on the row until the page was refreshed
/// (bw-t26l.20).
///
/// A ping that carries none leaves the one already on the row: the exit code
/// arrives on a message that says nothing about what was printed, and the
/// output arrives on one that says nothing about the exit.
fn carry_terminal(row: &mut Value, event: &Event) {
    if let Some(terminal) = event.fields.get("terminal").filter(|value| !value.is_null()) {
        row["terminal"] = terminal.clone();
    }
}

fn copy_if_present(target: &mut Map<String, Value>, event: &Event, field: &str) {
    if let Some(value) = event.fields.get(field) {
        target.insert(field.to_string(), value.clone());
    }
}

fn item(kind: &str, id: String, event: &Event) -> Map<String, Value> {
    let mut row = Map::new();
    row.insert("kind".into(), json!(kind));
    row.insert("id".into(), json!(id));
    let at = millis(event);
    if at > 0 {
        row.insert("at".into(), json!(at));
    }
    row
}

/// When an RFC3339 timestamp field on an event happened, ms since the epoch.
fn field_millis(event: &Event, field: &str) -> Option<i64> {
    event
        .fields
        .get(field)
        .and_then(Value::as_str)
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis())
}

/// When an event happened, ms since the epoch, or 0 when it does not say.
pub(super) fn millis(event: &Event) -> i64 {
    field_millis(event, "at").unwrap_or(0)
}

fn find(items: &[Value], kind: &str, id: &str) -> Option<usize> {
    items
        .iter()
        .position(|row| row["kind"] == kind && row["id"] == id)
}

/// Add one thing to a list a row keeps, making the list if the row has none.
///
/// A message row is born with its lists already empty, but a call's row is not:
/// a call is announced before anyone knows it will answer with an image, so
/// the list has to be made when the first one lands.
fn push_onto(row: &mut Value, list: &str, entry: Value) {
    match row.get_mut(list).and_then(Value::as_array_mut) {
        Some(existing) => existing.push(entry),
        None => row[list] = json!([entry]),
    }
}

fn brief_of(agents: &[Value], sent_by: &Value) -> Value {
    let Some(sent_by) = sent_by.as_str() else {
        return Value::Null;
    };
    agents
        .iter()
        .find(|agent| {
            agent["toolCallId"]
                .as_str()
                .unwrap_or_else(|| agent["id"].as_str().unwrap_or_default())
                == sent_by
        })
        .and_then(|agent| agent["what"].as_str())
        .filter(|what| !what.is_empty())
        .map_or(Value::Null, |what| json!(what))
}

fn is_over(state: &Value) -> bool {
    matches!(state.as_str(), Some("done" | "failed" | "stopped"))
}

fn menu(event: &Event) -> Value {
    let mut menu = Map::new();
    if let Some(library) = event.fields.get("sharedLibrary").filter(|value| value.is_object()) {
        menu.insert("sharedLibrary".into(), library.clone());
    }
    for field in [
        "commands",
        "skills",
        "models",
        "efforts",
        "permissionModes",
        "collaborationModes",
        "agentDefinitions",
        "agentControls",
        "configOptions",
    ] {
        let sent = event.fields.get(field).filter(|value| value.is_array());
        menu.insert(field.into(), sent.cloned().unwrap_or_else(|| json!([])));
    }
    Value::Object(menu)
}

/// A workflow's phases and agents, sent whole each time. An event without
/// them leaves the row's as they were.
fn keep_workflow(row: &mut Value, event: &Event) {
    if let Some(workflow) = event.fields.get("workflow").filter(|sent| sent.is_object()) {
        row["workflow"] = workflow.clone();
    }
}

/// Fold a complete, sequence-ordered canonical history in one pass.
pub fn fold_all(events: &[Event]) -> Projection {
    let mut view = empty_view();
    fold_from(&mut view, events)
}

/// Continue a fold from an already materialised view. This is the native
/// equivalent of the former Node server's incremental canonical projection: a new
/// event must never force every event since the conversation began through
/// the reducer again.
pub fn fold_from(view: &mut Map<String, Value>, events: &[Event]) -> Projection {
    // The view's items and subagents are moved out, not copied: a chat that
    // ran hundreds of subagents is folded an event at a time as it is written.
    let mut items = match view.remove("items") {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    };
    let mut agents = match view.remove("agents") {
        Some(Value::Array(agents)) => agents,
        _ => Vec::new(),
    };
    // A view folded before the board was retired may still carry its cards.
    view.remove("beads");
    // Only subagent events look a subagent up by id.
    let mut agent_at = if events.iter().any(|event| changes_agents(&event.kind)) {
        agents
            .iter()
            .enumerate()
            .filter_map(|(at, agent)| agent["id"].as_str().map(|id| (id.to_string(), at)))
            .collect::<HashMap<_, _>>()
    } else {
        HashMap::new()
    };

    for event in events {
        let seq = integer(event, "seq");
        if seq > view["lastSeq"].as_i64().unwrap_or_default() {
            view.insert("lastSeq".into(), json!(seq));
        }

        match event.kind {
            EventKind::SessionStarted => {
                view.insert("provider".into(), value(event, "provider"));
                view.insert(
                    "permissionMode".into(),
                    truthy_string(event, "permissionMode"),
                );
                view.insert(
                    "autoApprove".into(),
                    json!(event.fields.get("autoApprove").and_then(Value::as_bool) == Some(true)),
                );
                view.insert("model".into(), value(event, "model"));
                view.insert("effort".into(), value(event, "effort"));
                view.insert(
                    "collaborationMode".into(),
                    value(event, "collaborationMode"),
                );
                view.insert("profile".into(), value(event, "profile"));
            }
            EventKind::SessionState => {
                let prev_state = view.get("state").and_then(Value::as_str).unwrap_or_default().to_string();
                let prev_label = view.get("stateLabel").and_then(Value::as_str).unwrap_or_default().to_string();
                let prev_detail = view.get("stateDetail").and_then(Value::as_str).unwrap_or_default().to_string();
                let prev_since = view.get("stateSince").cloned().unwrap_or(Value::Null);
                let prev_turn = view.get("turnSince").cloned().unwrap_or(Value::Null);

                let state = value(event, "state");
                let state_str = state.as_str().unwrap_or_default();
                let next_label = value(event, "label");
                let next_detail = value(event, "detail");
                let at_ms = field_millis(event, "at");

                let state_since = if !super::status::is_active(state_str) {
                    Value::Null
                } else if let Some(ms) = field_millis(event, "since") {
                    json!(ms)
                } else if prev_state == state_str
                    && prev_label == next_label.as_str().unwrap_or_default()
                    && prev_detail == next_detail.as_str().unwrap_or_default()
                    && prev_since.is_i64()
                {
                    prev_since
                } else {
                    at_ms.map(Value::from).unwrap_or(Value::Null)
                };

                let busy = super::status::is_mid_turn(state_str) || state_str == "waiting_for_agents";
                let turn_since = if !busy {
                    Value::Null
                } else if let Some(ms) = field_millis(event, "turnSince") {
                    json!(ms)
                } else if prev_turn.is_i64() {
                    prev_turn
                } else {
                    at_ms.map(Value::from).unwrap_or(Value::Null)
                };

                view.insert("state".into(), state.clone());
                view.insert("stateLabel".into(), next_label);
                // What it is doing, in the words of its own call. Kept beside
                // the standing rather than folded into the label: the screen
                // draws its own word for the standing and this beside it, and
                // a label carrying both would leave it nothing to separate
                // (bw-xfb4).
                view.insert("stateDetail".into(), next_detail);
                // And the call itself, for the screen to say in its own words —
                // the same sentence the call's own card draws (bw-gci9).
                view.insert("stateCall".into(), value(event, "call"));
                view.insert("stateSince".into(), state_since);
                view.insert("turnSince".into(), turn_since);
                if state != "errored" {
                    view.insert("error".into(), Value::Null);
                }
                if matches!(state.as_str(), Some("idle" | "errored" | "stopped")) {
                    view.insert("thinkingTokens".into(), json!(0));
                }
            }
            EventKind::MessageStarted => {
                if find(&items, "message", &string(event, "messageId")).is_some() {
                    continue;
                }
                let mut row = item("message", string(event, "messageId"), event);
                row.insert("role".into(), value(event, "role"));
                row.insert("text".into(), json!(""));
                row.insert("images".into(), json!([]));
                row.insert("comparisons".into(), json!([]));
                row.insert("widgets".into(), json!([]));
                row.insert("done".into(), json!(false));
                row.insert("parentId".into(), value(event, "parentToolCallId"));
                copy_if_present(&mut row, event, "execution");
                copy_if_present(&mut row, event, "composedHere");
                copy_if_present(&mut row, event, "from");
                copy_if_present(&mut row, event, "writtenAt");
                items.push(Value::Object(row));
            }
            // An image a CALL answered with belongs to the call's own row:
            // `toolCallId` names it and `messageId` is null. The browser's own
            // fold has always known that (src/workbench/fold.ts, the `image`
            // case), but this replay looked only for a message, so an image an
            // agent had read was on the screen while the chat was live and gone
            // the moment the chat was reopened (bw-343e.1).
            EventKind::Image if !string(event, "toolCallId").is_empty() => {
                if let Some(at) = find(&items, "tool", &string(event, "toolCallId")) {
                    push_onto(&mut items[at], "images", value(event, "image"));
                }
            }
            EventKind::Image | EventKind::ImageCompare | EventKind::Widget => {
                if let Some(at) = find(&items, "message", &string(event, "messageId")) {
                    let (list, field) = match event.kind {
                        EventKind::Image => ("images", "image"),
                        EventKind::ImageCompare => ("comparisons", "comparison"),
                        _ => ("widgets", "widget"),
                    };
                    push_onto(&mut items[at], list, value(event, field));
                }
            }
            EventKind::TextDelta => {
                if let Some(at) = find(&items, "message", &string(event, "messageId")) {
                    let addition = string(event, "text");
                    let current = items[at]["text"].as_str().unwrap_or_default().to_string();
                    items[at]["text"] = json!(format!("{current}{addition}"));
                }
            }
            EventKind::ThinkingDelta => {
                let id = string(event, "messageId");
                if let Some(at) = find(&items, "thinking", &id) {
                    let current = items[at]["text"].as_str().unwrap_or_default();
                    items[at]["text"] = json!(format!("{current}{}", string(event, "text")));
                } else {
                    let mut row = item("thinking", id, event);
                    row.insert("text".into(), value(event, "text"));
                    row.insert("done".into(), json!(false));
                    row.insert("parentId".into(), value(event, "parentToolCallId"));
                    copy_if_present(&mut row, event, "execution");
                    items.push(Value::Object(row));
                }
            }
            EventKind::MessageCompleted => {
                let id = string(event, "messageId");
                for kind in ["message", "thinking"] {
                    if let Some(at) = find(&items, kind, &id) {
                        items[at]["done"] = json!(true);
                        if let Some(machine) = event.fields.get("machine") {
                            items[at]["machine"] = machine.clone();
                        }
                    }
                }
            }
            EventKind::MessageRetracted => {
                let id = string(event, "messageId");
                for kind in ["message", "thinking"] {
                    if let Some(at) = find(&items, kind, &id) {
                        items.remove(at);
                    }
                }
            }
            EventKind::ToolStarted => {
                let id = string(event, "toolCallId");
                let mut row = item("tool", id.clone(), event);
                row.insert("name".into(), value(event, "name"));
                row.insert("title".into(), value(event, "title"));
                row.insert("status".into(), json!("running"));
                row.insert("seconds".into(), json!(0));
                row.insert("summary".into(), Value::Null);
                row.insert("parentId".into(), value(event, "parentToolCallId"));
                copy_if_present(&mut row, event, "execution");
                copy_if_present(&mut row, event, "addressee");
                copy_if_present(&mut row, event, "mcp");
                copy_if_present(&mut row, event, "carries");
                row.insert("diff".into(), Value::Null);
                row.insert("input".into(), arguments(event, "input"));
                row.insert("output".into(), Value::Null);
                row.insert("startedAt".into(), json!(millis(event)));
                row.insert("endedAt".into(), json!(0));
                let mut row = Value::Object(row);
                // A re-announcement REFRESHES the row; it does not empty it.
                // What the call answered with arrives on its own events -- a
                // diff, an image -- and rebuilding the row from the
                // announcement alone throws those away. The browser's fold
                // carries both forward (src/workbench/fold.ts, the `twice`
                // branch); this replay has to agree, or a reopened chat loses
                // what a live one keeps (bw-343e.1).
                match find(&items, "tool", &id) {
                    Some(at) => {
                        if items[at]["diff"] != Value::Null {
                            row["diff"] = items[at]["diff"].clone();
                        }
                        if let Some(media) = items[at].get("media") { row["media"] = media.clone(); }
                        if let Some(images) = items[at].get("images") {
                            row["images"] = images.clone();
                        }
                        // The call began when it was first announced. A later
                        // word about it is not a new start, or a command that
                        // has run a minute counts from the last time it was
                        // described (bw-iavgo.1).
                        let began = items[at]["startedAt"].as_i64().unwrap_or_default();
                        if began > 0 {
                            row["startedAt"] = json!(began);
                        }
                        let first_at = items[at]["at"].as_i64().unwrap_or_default();
                        if first_at > 0 {
                            row["at"] = json!(first_at);
                        }
                        row["endedAt"] = items[at]["endedAt"].clone();
                        items[at] = row;
                    }
                    None => items.push(row),
                }
            }
            EventKind::ToolCompleted => {
                if let Some(at) = find(&items, "tool", &string(event, "toolCallId")) {
                    items[at]["status"] = if event
                        .fields
                        .get("ok")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                    {
                        json!("ok")
                    } else {
                        json!("failed")
                    };
                    items[at]["output"] = value(event, "output");
                    // What the presenter printed, read before the output was
                    // cut; the chat draws it beside the call (bw-yh4nu).
                    if let Some(media) = event.fields.get("media") { items[at]["media"] = media.clone(); }
                    if let Some(presented) = event.fields.get("presented") {
                        items[at]["presented"] = presented.clone();
                    }
                    // When it ended, so the row can say how long it took
                    // after the clock that counted it has gone (bw-iavgo.1).
                    items[at]["endedAt"] = json!(millis(event));
                    carry_terminal(&mut items[at], event);
                    if event
                        .fields
                        .get("title")
                        .and_then(Value::as_str)
                        .is_some_and(|title| !title.is_empty())
                    {
                        items[at]["title"] = value(event, "title");
                    }
                }
            }
            EventKind::ToolProgress => {
                if let Some(at) = find(&items, "tool", &string(event, "toolCallId")) {
                    // A clock only ever goes forward. A ping that carries none
                    // — the line about what a subagent is doing carries no count
                    // of its own — must not wind the row's back to nothing.
                    let counted = integer(event, "seconds");
                    if counted > items[at]["seconds"].as_i64().unwrap_or_default() {
                        items[at]["seconds"] = json!(counted);
                    }
                    if event
                        .fields
                        .get("summary")
                        .and_then(Value::as_str)
                        .is_some_and(|summary| !summary.is_empty())
                    {
                        items[at]["summary"] = value(event, "summary");
                    }
                    carry_terminal(&mut items[at], event);
                }
            }
            EventKind::AgentStarted => {
                let id = string(event, "agentId");
                if let Some(&at) = agent_at.get(&id) {
                    if agents[at]["toolCallId"].is_null() {
                        agents[at]["toolCallId"] = value(event, "toolCallId");
                    }
                    if agents[at]["what"].as_str().unwrap_or_default().is_empty() {
                        agents[at]["what"] = value(event, "what");
                    }
                    for field in ["model", "effort"] {
                        if agents[at][field].is_null() {
                            agents[at][field] = value(event, field);
                        }
                    }
                } else {
                    let mut row = Map::new();
                    for field in [
                        "agentId",
                        "toolCallId",
                        "kind",
                        "what",
                        "agentType",
                        "model",
                        "effort",
                    ] {
                        let target = if field == "agentId" { "id" } else { field };
                        row.insert(target.into(), value(event, field));
                    }
                    row.insert("state".into(), json!("running"));
                    row.insert("startedAt".into(), json!(millis(event)));
                    row.insert("seconds".into(), json!(0));
                    row.insert("tokens".into(), json!(0));
                    row.insert("calls".into(), json!(0));
                    row.insert("doing".into(), Value::Null);
                    row.insert("result".into(), Value::Null);
                    row.insert("relayed".into(), json!([]));
                    copy_if_present(&mut row, event, "execution");
                    agent_at.insert(id, agents.len());
                    agents.push(Value::Object(row));
                }
            }
            EventKind::AgentProgress => {
                if let Some(&at) = agent_at.get(&string(event, "agentId")) {
                    let final_usage = event
                        .fields
                        .get("finalUsage")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    keep_workflow(&mut agents[at], event);
                    if is_over(&agents[at]["state"]) {
                        if final_usage {
                            for field in ["seconds", "tokens", "calls"] {
                                let old = agents[at][field].as_i64().unwrap_or_default();
                                agents[at][field] = json!(old.max(integer(event, field)));
                            }
                        }
                        for field in ["model", "effort"] {
                            if agents[at][field].as_str().unwrap_or_default().is_empty() {
                                agents[at][field] = truthy_string(event, field);
                            }
                        }
                    } else {
                        for field in ["seconds", "tokens", "calls"] {
                            let old = agents[at][field].as_i64().unwrap_or_default();
                            agents[at][field] = json!(old.max(integer(event, field)));
                        }
                        for field in ["doing", "model", "effort", "state"] {
                            if event
                                .fields
                                .get(field)
                                .and_then(Value::as_str)
                                .is_some_and(|sent| !sent.is_empty())
                            {
                                agents[at][field] = value(event, field);
                            }
                        }
                    }
                }
            }
            EventKind::AgentRelayed => {
                if let Some(&at) = agent_at.get(&string(event, "agentId")) {
                    agents[at]["relayed"]
                        .as_array_mut()
                        .unwrap()
                        .push(value(event, "text"));
                }
            }
            EventKind::AgentIdentified => {
                if let Some(&at) = agent_at.get(&string(event, "agentId")) {
                    // Each field is said only when it is known; an absent one
                    // keeps what the row had.
                    for field in ["agentType", "model", "effort"] {
                        if event.fields.get(field).and_then(Value::as_str).is_some_and(|sent| !sent.is_empty()) {
                            agents[at][field] = value(event, field);
                        }
                    }
                }
            }
            // A finished subagent restarted: its row runs again, and its answer
            // will be only what it says this time. Its call reads as running
            // again until the second finish.
            EventKind::AgentResumed => {
                if let Some(&at) = agent_at.get(&string(event, "agentId")) {
                    agents[at]["state"] = json!("running");
                    agents[at]["result"] = Value::Null;
                    agents[at]["doing"] = Value::Null;
                    if let Some(tool_id) = agents[at]["toolCallId"].as_str() {
                        if let Some(tool_at) = find(&items, "tool", tool_id) {
                            let actor = agents[at]["agentType"]
                                .as_str()
                                .filter(|v| !v.is_empty())
                                .or_else(|| agents[at]["execution"]["actorName"].as_str())
                                .map(str::to_string)
                                .unwrap_or_else(|| {
                                    format!(
                                        "subagent {}",
                                        string(event, "agentId").chars().take(8).collect::<String>()
                                    )
                                });
                            items[tool_at]["title"] = json!(format!("{actor} resumed"));
                            items[tool_at]["status"] = json!("running");
                        }
                    }
                }
            }
            EventKind::AgentFinished => {
                if let Some(&at) = agent_at.get(&string(event, "agentId")) {
                    let stopped = agents[at]["state"] == "stopped";
                    if !stopped {
                        agents[at]["state"] = value(event, "state");
                        agents[at]["result"] = value(event, "result");
                    }
                    keep_workflow(&mut agents[at], event);
                    for field in ["seconds", "tokens", "calls"] {
                        if integer(event, field) != 0 {
                            agents[at][field] = value(event, field);
                        }
                    }
                    // A finish that does not know the model or effort keeps
                    // what the row already had.
                    for field in ["model", "effort"] {
                        if event.fields.get(field).and_then(Value::as_str).is_some_and(|sent| !sent.is_empty()) {
                            agents[at][field] = value(event, field);
                        }
                    }
                    if let Some(tool_id) = agents[at]["toolCallId"].as_str() {
                        if let Some(tool_at) = find(&items, "tool", tool_id) {
                            let actor = agents[at]["agentType"]
                                .as_str()
                                .filter(|v| !v.is_empty())
                                .or_else(|| agents[at]["execution"]["actorName"].as_str())
                                .map(str::to_string)
                                .unwrap_or_else(|| {
                                    format!(
                                        "subagent {}",
                                        string(event, "agentId")
                                            .chars()
                                            .take(8)
                                            .collect::<String>()
                                    )
                                });
                            let state = string(event, "state");
                            items[tool_at]["title"] = json!(format!(
                                "{actor} {}",
                                match state.as_str() {
                                    "done" => "finished",
                                    "failed" => "failed",
                                    _ => "stopped",
                                }
                            ));
                            items[tool_at]["status"] = if state == "done" {
                                json!("ok")
                            } else {
                                json!("failed")
                            };
                        }
                    }
                }
            }
            EventKind::Diff => {
                if let Some(at) = find(&items, "tool", &string(event, "toolCallId")) {
                    let mut diff = Map::new();
                    for field in ["path", "before", "after"] {
                        diff.insert(field.into(), value(event, field));
                    }
                    // What the wire worked out before it cut the text: the
                    // changed lines and how many there were (bw-vl3q.2). Only
                    // carried when it is there, so a row built from an older
                    // stored event stays exactly the shape it always was.
                    for field in ["hunks", "added", "removed", "beforeLines", "afterLines", "omittedHunks", "omittedLines"] {
                        if let Some(found) = event.fields.get(field) {
                            diff.insert(field.into(), found.clone());
                        }
                    }
                    if integer(event, "line") != 0 {
                        diff.insert("line".into(), value(event, "line"));
                    }
                    items[at]["diff"] = Value::Object(diff);
                }
            }
            EventKind::Note => {
                let mut row = item("note", string(event, "noteId"), event);
                row.insert("rank".into(), value(event, "rank"));
                row.insert("noteKind".into(), value(event, "kind"));
                row.insert("text".into(), value(event, "text"));
                row.insert("body".into(), value(event, "body"));
                for field in ["family", "audience", "label"] {
                    copy_if_present(&mut row, event, field);
                }
                items.push(Value::Object(row));
            }
            EventKind::Todo => {
                view.insert("todos".into(), value(event, "items"));
            }
            // Retired with the board: older chats still hold these, and they
            // still read, but nothing is drawn from them.
            EventKind::LinkBead => {}
            // Reports are project-level links rather than transcript rows. The
            // app consumes this durable event from the live stream; replaying
            // an older chat must still accept it and advance lastSeq.
            EventKind::ReportAvailable => {}
            EventKind::AskPermission => {
                let mut row = item("ask", string(event, "askId"), event);
                for field in [
                    "toolName",
                    "mcp",
                    "title",
                    "options",
                    "question",
                    "allowText",
                    "secret",
                    "href",
                    "reason",
                ] {
                    copy_if_present(&mut row, event, field);
                }
                row.insert("chosen".into(), Value::Null);
                let parent = value(event, "parentToolCallId");
                row.insert("parentId".into(), parent.clone());
                copy_if_present(&mut row, event, "execution");
                row.insert("askedBy".into(), brief_of(&agents, &parent));
                items.push(Value::Object(row));
            }
            EventKind::AskResolved => {
                if let Some(at) = find(&items, "ask", &string(event, "askId")) {
                    items[at]["chosen"] = value(event, "chosen");
                    // Who pressed it, when it was not the user. A chat is
                    // redrawn from this projection on every reload, so a card
                    // the app responded would come back reading "Allowed" —
                    // indistinguishable from the ones they pressed themselves,
                    // which is the record the mode stands on (bw-0z25.1).
                    if let Some(by) = event.fields.get("by") {
                        items[at]["chosenBy"] = by.clone();
                    }
                }
            }
            EventKind::QuestionRequested => {
                let mut row = item("question", string(event, "requestId"), event);
                row.insert("blocking".into(), value(event, "blocking"));
                row.insert("questions".into(), value(event, "questions"));
                row.insert("answers".into(), Value::Null);
                row.insert("askedAt".into(), json!(millis(event)));
                let parent = value(event, "parentToolCallId");
                row.insert("parentId".into(), parent.clone());
                row.insert("askedBy".into(), brief_of(&agents, &parent));
                copy_if_present(&mut row, event, "execution");
                items.push(Value::Object(row));
            }
            EventKind::QuestionResolved => {
                if let Some(at) = find(&items, "question", &string(event, "requestId")) {
                    items[at]["answers"] = value(event, "answers");
                    if items[at]["answers"].is_null() {
                        // Closed without an answer, as the page's own fold marks it.
                        items[at]["unanswered"] = json!(true);
                    }
                }
            }
            EventKind::PlanProposed => {
                let id = string(event, "proposalId");
                if let Some(at) = find(&items, "plan", &id) {
                    items[at]["markdown"] = value(event, "markdown");
                    items[at]["actions"] = value(event, "actions");
                } else {
                    for row in &mut items {
                        if row["kind"] == "plan" && row["status"] == "proposed" {
                            row["status"] = json!("superseded");
                        }
                    }
                    let mut row = item("plan", id, event);
                    row.insert("markdown".into(), value(event, "markdown"));
                    row.insert("actions".into(), value(event, "actions"));
                    row.insert("status".into(), json!("proposed"));
                    row.insert("actionId".into(), Value::Null);
                    row.insert("feedback".into(), Value::Null);
                    let parent = value(event, "parentToolCallId");
                    row.insert("parentId".into(), parent.clone());
                    row.insert("askedBy".into(), brief_of(&agents, &parent));
                    copy_if_present(&mut row, event, "execution");
                    // Answered with a message, so it stays open as a question
                    // does, until something newer is sent.
                    if event.fields.get("asMessage") == Some(&json!(true)) {
                        row.insert("asMessage".into(), json!(true));
                        row.insert("askedAt".into(), json!(millis(event)));
                    }
                    items.push(Value::Object(row));
                }
            }
            EventKind::PlanResolved => {
                if let Some(at) = find(&items, "plan", &string(event, "proposalId")) {
                    items[at]["status"] = value(event, "status");
                    items[at]["actionId"] = value(event, "actionId");
                    items[at]["feedback"] = value(event, "feedback");
                }
            }
            EventKind::ThinkingProgress => {
                view.insert("thinkingTokens".into(), value(event, "tokens"));
            }
            EventKind::SessionMenu => {
                view.insert("menu".into(), menu(event));
            }
            EventKind::SessionPinned => {
                for field in ["permissionMode", "model", "effort", "collaborationMode"] {
                    if event.fields.get(field).is_some_and(|sent| !sent.is_null()) {
                        view.insert(field.into(), value(event, field));
                    }
                }
                if event.fields.get("clearModel").and_then(Value::as_bool) == Some(true) {
                    view.insert("model".into(), Value::Null);
                }
                if let Some(on) = event.fields.get("autoApprove").and_then(Value::as_bool) {
                    view.insert("autoApprove".into(), json!(on));
                }
                if let Some(selected) = event.fields.get("configOptions").and_then(Value::as_array)
                {
                    if let Some(options) = view
                        .get_mut("menu")
                        .and_then(Value::as_object_mut)
                        .and_then(|menu| menu.get_mut("configOptions"))
                        .and_then(Value::as_array_mut)
                    {
                        for patch in selected {
                            if let Some(option) = options
                                .iter_mut()
                                .find(|option| option["id"] == patch["id"])
                            {
                                option["currentValue"] = patch["currentValue"].clone();
                            }
                        }
                    }
                }
            }
            EventKind::Cost => {
                view.insert("cost".into(), value(event, "cost"));
            }
            EventKind::Context => {
                view.insert(
                    "context".into(),
                    json!({"used": value(event, "used"), "window": value(event, "window")}),
                );
            }
            EventKind::Error => {
                view.insert("error".into(), value(event, "message"));
            }
            // Every notice is a line of the transcript, kept where it
            // happened. A later one for the same condition, cleared or not,
            // never removes it; which one is current is read off the order
            // (`store::current_notices`, `currentProviderMessages`). This is
            // what a reload is served from, so nothing here may drop a row.
            EventKind::ProviderMessage => {
                let mut row = item("provider_message", format!("provider-message-{seq}"), event);
                row.insert("signal".into(), value(event, "signal"));
                view.insert("error".into(), Value::Null);
                items.push(Value::Object(row));
            }
            EventKind::Notice => {
                let mut row = item("notice", format!("notice-{seq}"), event);
                row.insert("text".into(), value(event, "text"));
                copy_if_present(&mut row, event, "family");
                copy_if_present(&mut row, event, "audience");
                items.push(Value::Object(row));
            }
            EventKind::TranscriptReset => {
                items.clear();
                agents.clear();
                agent_at.clear();
            }
            EventKind::SessionEnded => {}
            // A queued message is not part of the conversation until it is
            // sent. These events only signal that the queue changed; the queue
            // itself is read from the queued_message table, so a chat whose
            // history was trimmed still shows all its queued messages
            // (bw-r54j.1).
            EventKind::PromptQueued | EventKind::PromptReleased => {}
        }
    }

    view.insert("items".into(), Value::Array(items));
    view.insert("agents".into(), Value::Array(agents));
    Projection {
        view: Value::Object(std::mem::take(view)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started(fields: Value) -> Event {
        let mut value = fields;
        let object = value.as_object_mut().unwrap();
        object.insert("type".into(), json!("session.started"));
        object.insert("sessionId".into(), json!("chat"));
        object.insert("seq".into(), json!(1));
        object.insert("at".into(), json!("2026-09-12T12:00:00Z"));
        serde_json::from_value(value).unwrap()
    }

    /// The account a chat ran on is read off its own start record.
    ///
    /// The server keeps it so it can point the provider at the right directory;
    /// the screen needs it to say which account the chat is spending. A chat
    /// started before accounts existed, or on the one the computer itself is
    /// signed in with, carries nothing — and null is the whole of what the
    /// badge needs to stay away (bw-5ihw.7).
    #[test]
    fn a_chat_says_which_account_it_was_started_on() {
        let on_an_account = fold_all(&[started(
            json!({"provider":"claude","model":null,"permissionMode":"default","profile":"work"}),
        )]);
        assert_eq!(on_an_account.view["profile"], json!("work"));

        let on_the_computers_own = fold_all(&[started(
            json!({"provider":"claude","model":null,"permissionMode":"default"}),
        )]);
        assert_eq!(on_the_computers_own.view["profile"], Value::Null);
    }

    /// An image a call answered with is still there when the chat is reopened.
    ///
    /// The manager's report: "images dont show when we reload a chat (the
    /// images that usually show when agent reads an image)". The image is
    /// attached to the CALL, not to a message -- `toolCallId` names it and
    /// `messageId` is null -- and this replay looked only for a message, so the
    /// image was on the screen for as long as the chat was live and gone the
    /// moment it was read back (bw-343e.1).
    ///
    /// The call is announced twice on purpose: a reader who looks away and back
    /// is told about the same call again, and rebuilding its row from that
    /// second announcement is the other way the image went missing.
    #[test]
    fn an_image_a_call_answered_with_survives_reopening_the_chat() {
        let event = |seq: i64, value: Value| -> Event {
            let mut value = value;
            let object = value.as_object_mut().unwrap();
            object.insert("sessionId".into(), json!("chat"));
            object.insert("seq".into(), json!(seq));
            object.insert("at".into(), json!("2026-09-18T12:00:00Z"));
            serde_json::from_value(value).unwrap()
        };
        let image = json!({
            "mime":"image/png",
            "dataUrl":"data:image/png;base64,iVBORw0KGgo=",
            "alt":"Tool image"
        });
        let told = vec![
            event(1, json!({"type":"tool.started","toolCallId":"call","name":"Read","title":"Read screenshot.png"})),
            event(2, json!({"type":"image","messageId":null,"toolCallId":"call","image":image})),
            event(3, json!({"type":"tool.started","toolCallId":"call","name":"Read","title":"Read screenshot.png"})),
            event(4, json!({"type":"tool.completed","toolCallId":"call","ok":true})),
        ];
        let drawn = fold_all(&told);
        let rows = drawn.items();
        let call = rows
            .iter()
            .find(|row| row["kind"] == "tool" && row["id"] == "call")
            .expect("the call has a row");
        assert_eq!(
            call["images"],
            json!([image]),
            "the image the call answered with is read back onto the call's own row"
        );
        assert_eq!(
            rows.len(),
            1,
            "the image does not become a row of its own: {rows:?}"
        );
    }

    /// A call's row keeps when it began and when it ended.
    ///
    /// The manager's report: the count beside a running command "resets
    /// whenever we load the page", and a finished command said nothing about
    /// how long it took. The start is the first announcement's: a later word
    /// about the same call is not a new start (bw-iavgo.1).
    #[test]
    fn a_call_keeps_when_it_began_and_ended() {
        let event = |seq: i64, at: &str, value: Value| -> Event {
            let mut value = value;
            let object = value.as_object_mut().unwrap();
            object.insert("sessionId".into(), json!("chat"));
            object.insert("seq".into(), json!(seq));
            object.insert("at".into(), json!(at));
            serde_json::from_value(value).unwrap()
        };
        let started = json!({"type":"tool.started","toolCallId":"call","name":"Bash","title":"sleep 45"});
        let told = vec![
            event(1, "2026-10-13T12:00:00Z", started.clone()),
            event(2, "2026-10-13T12:00:20Z", started),
        ];
        let mut view = fold_all(&told).view.as_object().cloned().unwrap();
        let call = view["items"][0].clone();
        assert_eq!(call["startedAt"], json!(1_791_892_800_000_i64), "{call:?}");
        assert_eq!(call["endedAt"], json!(0), "still running");

        let ended = fold_from(
            &mut view,
            &[event(3, "2026-10-13T12:00:45.5Z", json!({"type":"tool.completed","toolCallId":"call","ok":true}))],
        );
        let call = ended.items()[0].clone();
        assert_eq!(call["startedAt"], json!(1_791_892_800_000_i64));
        assert_eq!(call["endedAt"], json!(1_791_892_845_500_i64), "{call:?}");
    }

    fn contract_events() -> Vec<Event> {
        let fixture: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/workbench-contract.json"))
                .unwrap();
        fixture["events"]
            .as_array()
            .unwrap()
            .iter()
            .cloned()
            .map(|event| serde_json::from_value(event).unwrap())
            .collect()
    }

    /// A stored transcript that already contains a wrong signal still shows
    /// the answer when projected.
    ///
    /// This is the half that made the fault permanent and the half a reload
    /// cannot get around: the browser is served from here. A signal naming a
    /// message took that message out, so an answer wrongly filed as a condition
    /// had been removed from every subsequent read of the record — and when the next
    /// clean turn resolved the condition, the notice went too and left a gap.
    ///
    /// The events below are the shape one of the manager's own chats holds. They
    /// found it after installing the fix that stopped new ones being written:
    /// "now that i have reloaded the page, that message isn't even visible,
    /// neither as normal message nor as the wrong categorized mesage". Nothing
    /// rewrites what is stored, so the reading has to be what changes (bw-by3w).
    #[test]
    fn workbench_core_projection_never_lets_a_condition_delete_an_answer() {
        let said = "The sidebar reads the condition's own word instead of Failed.";
        let event = |seq: i64, value: Value| -> Event {
            let mut value = value;
            let object = value.as_object_mut().unwrap();
            object.insert("sessionId".into(), json!("chat"));
            object.insert("seq".into(), json!(seq));
            object.insert("at".into(), json!("2026-09-04T12:00:00Z"));
            serde_json::from_value(value).unwrap()
        };
        let signal = |phase: &str| {
            json!({"type":"provider.message","signal":{
                "id":"usage:session","kind":"usage_limit","phase":phase,
                "severity":if phase == "active" {"blocking"} else {"info"},
                "scope":"session","sourceMessageId":"answer"
            }})
        };
        let told = vec![
            event(1, json!({"type":"message.started","messageId":"answer","role":"assistant"})),
            event(2, json!({"type":"text.delta","messageId":"answer","text":said})),
            event(3, json!({"type":"message.completed","messageId":"answer"})),
            // Written by a build that read every answer's prose for a
            // condition. It is in the record for good.
            event(4, signal("active")),
        ];
        let drawn = fold_all(&told);
        let kinds = |view: &Projection| {
            view.items()
                .iter()
                .map(|row| row["kind"].as_str().unwrap_or_default().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kinds(&drawn),
            vec!["message", "provider_message"],
            "the answer was taken off the page by a notice standing over it"
        );
        assert_eq!(drawn.items()[0]["text"], said);

        // And when the condition lifts, nothing is taken away: the notice
        // stays where it happened, and the clearing is a row of its own.
        let mut recovered = told;
        recovered.push(event(5, signal("resolved")));
        let drawn = fold_all(&recovered);
        assert_eq!(
            kinds(&drawn),
            vec!["message", "provider_message", "provider_message"],
            "resolving the condition took a line off the page"
        );
        assert_eq!(drawn.items()[0]["text"], said);
    }

    #[test]
    fn workbench_core_projection_folds_every_canonical_event_kind() {
        let events = contract_events();
        let before_reset = fold_all(&events[..events.len() - 1]);
        assert_eq!(before_reset.items().len(), 9);
        assert_eq!(before_reset.agents().len(), 1);
        // Two of those newest events are the queue's, which draw no row:
        // the watermark counts them, the transcript does not (bw-r54j.1).
        assert_eq!(before_reset.view["lastSeq"], 39);
        // A chat recorded with a board link still folds, and draws nothing of it.
        assert!(before_reset.view.get("beads").is_none());
        assert_eq!(before_reset.view["items"][0]["text"], "Hello");
        assert_eq!(before_reset.view["items"][2]["status"], "ok");

        let after_reset = fold_all(&events);
        assert!(after_reset.items().is_empty());
        assert!(after_reset.agents().is_empty());
        assert_eq!(after_reset.view["lastSeq"], 40);
        assert_eq!(after_reset.view["cost"]["total"], 30);
    }

    #[test]
    fn projection_treats_repeated_message_start_as_the_same_message() {
        let events = [1, 2].map(|seq| {
            serde_json::from_value(json!({
                "type":"message.started", "sessionId":"chat", "seq":seq,
                "at":"2026-08-31T00:00:00Z", "messageId":"answer", "role":"assistant"
            }))
            .unwrap()
        });
        let view = fold_all(&events);
        assert_eq!(view.items().len(), 1);
        assert_eq!(view.items()[0]["id"], "answer");
    }

    #[test]
    fn a_retracted_answer_takes_its_thoughts_with_it() {
        let events = ["thinking.delta", "message.started", "message.retracted"].into_iter().zip(1..).map(|(kind, seq)| {
            serde_json::from_value(json!({"type":kind, "sessionId":"chat", "seq":seq, "at":"2026-08-31T00:00:00Z", "messageId":"answer", "text":"Hm.", "role":"assistant"})).unwrap()
        });
        let events: Vec<Event> = events.collect();
        assert_eq!(fold_all(&events[..2]).items().len(), 2);
        assert!(fold_all(&events).items().is_empty());
    }

    #[test]
    fn agent_accounting_is_monotone_and_late_final_usage_only_enriches() {
        let values = vec![
            json!({"type":"agent.started","sessionId":"chat","seq":1,"at":"2026-09-02T00:00:00Z","agentId":"child","toolCallId":"spawn","kind":"subagent","what":"Audit","agentType":"reviewer","model":null}),
            json!({"type":"agent.progress","sessionId":"chat","seq":2,"at":"2026-09-02T00:00:12Z","agentId":"child","seconds":12,"tokens":900,"calls":4}),
            json!({"type":"agent.progress","sessionId":"chat","seq":3,"at":"2026-09-02T00:00:13Z","agentId":"child","seconds":2,"tokens":100,"calls":1}),
            json!({"type":"agent.finished","sessionId":"chat","seq":4,"at":"2026-09-02T00:00:14Z","agentId":"child","state":"done","seconds":0,"tokens":0,"calls":0,"model":null,"result":"Done"}),
            json!({"type":"agent.progress","sessionId":"chat","seq":5,"at":"2026-09-02T00:00:15Z","agentId":"child","seconds":10,"tokens":1000,"calls":3,"finalUsage":true}),
        ];
        let events = values
            .into_iter()
            .map(|value| serde_json::from_value(value).unwrap())
            .collect::<Vec<Event>>();
        let view = fold_all(&events);
        assert_eq!(view.agents()[0]["state"], "done");
        assert_eq!(view.agents()[0]["seconds"], 12);
        assert_eq!(view.agents()[0]["tokens"], 1000);
        assert_eq!(view.agents()[0]["calls"], 4);
        assert_eq!(view.agents()[0]["result"], "Done");
    }

    /// Model and effort said after a subagent started are kept, and a finish
    /// that knows neither does not wipe them (bw-q2ldn).
    #[test]
    fn a_subagents_model_and_effort_survive_its_finish() {
        let values = vec![
            json!({"type":"agent.started","sessionId":"chat","seq":1,"at":"2026-09-02T00:00:00Z","agentId":"child","toolCallId":"spawn","kind":"subagent","what":"Audit","agentType":"reviewer","model":null}),
            json!({"type":"agent.identified","sessionId":"chat","seq":2,"at":"2026-09-02T00:00:01Z","agentId":"child","model":"claude-haiku-5-5","effort":"low"}),
            json!({"type":"agent.finished","sessionId":"chat","seq":3,"at":"2026-09-02T00:00:14Z","agentId":"child","state":"done","seconds":0,"tokens":0,"calls":0,"model":null,"result":"Done"}),
        ];
        let events = values
            .into_iter()
            .map(|value| serde_json::from_value(value).unwrap())
            .collect::<Vec<Event>>();
        let view = fold_all(&events);
        assert_eq!(view.agents()[0]["agentType"], "reviewer");
        assert_eq!(view.agents()[0]["model"], "claude-haiku-5-5");
        assert_eq!(view.agents()[0]["effort"], "low");
    }

    /// ACP announces a call before it knows what the call was given, so the
    /// durable record holds started calls whose `input` is null. The window
    /// the browser opens on must still say the field is an object: every
    /// reader of a row takes a key off it without asking (bw-t26l.20).
    #[test]
    fn a_call_announced_without_arguments_is_projected_with_none_rather_than_null() {
        let events = [
            json!({"type":"tool.started","sessionId":"chat","seq":1,"at":"2026-09-03T00:00:00Z",
                   "toolCallId":"call","name":"Read","title":"Read a file","parentToolCallId":null,
                   "input":Value::Null}),
            json!({"type":"tool.started","sessionId":"chat","seq":2,"at":"2026-09-03T00:00:01Z",
                   "toolCallId":"kept","name":"Read","title":"Read a file","parentToolCallId":null,
                   "input":{"file_path":"/w/a.rs"}}),
        ]
        .map(|value| serde_json::from_value::<Event>(value).unwrap());

        let view = fold_all(&events);

        assert_eq!(view.items()[0]["input"], json!({}));
        assert_eq!(view.items()[1]["input"], json!({"file_path":"/w/a.rs"}));
    }

    #[test]
    fn shared_library_survives_a_rebuilt_chat_view() {
        let event: Event = serde_json::from_value(json!({
            "type":"session.menu", "sessionId":"chat", "seq":1,
            "sharedLibrary":{"revision":"pinned", "items":[{"id":"review","state":"available"}]},
            "commands":[{"name":"skill:review","execution":"shared"}]
        })).unwrap();
        let projected = fold_all(&[event]);
        assert_eq!(projected.view["menu"]["sharedLibrary"]["revision"], "pinned");
        assert_eq!(projected.view["menu"]["commands"][0]["name"], "skill:review");
    }

    /// A card the app responded to still says so when the chat is reopened.
    ///
    /// This projection is what a chat is redrawn from on every reload. It kept
    /// only which option was chosen, so a card auto-approve pressed
    /// came back reading "Allowed" — the same words as one the user pressed
    /// themselves. A record of approvals they cannot tell apart from their own is the
    /// thing that would make the mode untrustworthy (bw-0z25.1).
    #[test]
    fn a_card_the_app_answered_still_says_so_when_the_chat_is_reopened() {
        let told = |by: Value| {
            [
                json!({"type":"ask.permission","sessionId":"chat","seq":1,"at":"2026-09-21T00:00:00Z",
                       "askId":"ask","toolName":"Write","title":"Write notes.txt",
                       "options":[{"id":"allow-once","label":"Yes","kind":"allow_once"}]}),
                json!({"type":"ask.resolved","sessionId":"chat","seq":2,"at":"2026-09-21T00:00:01Z",
                       "askId":"ask","chosen":"allow-once","by":by}),
            ]
            .map(|value| serde_json::from_value::<Event>(value).unwrap())
        };

        let by_the_app = fold_all(&told(json!("atelier")));
        assert_eq!(by_the_app.items()[0]["chosen"], json!("allow-once"));
        assert_eq!(by_the_app.items()[0]["chosenBy"], json!("atelier"));

        // A card they pressed themselves carries no mark at all, rather than a mark
        // saying nobody: the screen reads the field's absence.
        let by_the_owner = fold_all(&told(Value::Null));
        assert!(by_the_owner.items()[0].get("chosenBy").is_none_or(Value::is_null));
    }
}

//! What opening a chat costs must not grow with how long the chat has run.
//!
//! Every slow open so far was one read that went through a chat's whole
//! history: every pin, every agent update, every status row. Each was fixed
//! alone and the next one came back. These cases hold the whole open to one
//! rule instead: a chat that has run for months opens on about the pages a
//! chat begun this morning does, whichever read it is that grows.
use super::*;
use serde_json::json;

const PROJECT: &str = "/here";

fn a_chat(id: &str) -> Session {
    Session {
        id: id.into(), brand: "claude".into(), external_id: Some(format!("thread-{id}")),
        project_id: "here".into(), project_path: PROJECT.into(), cwd: PROJECT.into(),
        model: Some("opus".into()), permission_mode: "default".into(), effort: None,
        collaboration_mode: None, profile: None, title: None, state: "idle".into(),
        origin: "app".into(), created_at: "2026-12-01T00:00:00Z".into(),
        last_active_at: "2026-12-01T00:00:00Z".into(), last_spoke_at: None, begun_by: None,
        named_by_owner: false, auto_approve: false, parent_session_id: None, workers: None,
    }
}

/// A chat's history: `messages` answers, and every status a chat keeps
/// writing written `times` times over, as a long day of work writes them.
fn history(id: &str, messages: usize, times: usize) -> Vec<Event> {
    let mut written = Vec::new();
    let mut seq = 0;
    let mut add = |kind: &str, fields: serde_json::Value| {
        seq += 1;
        let mut event = json!({"type": kind, "sessionId": id, "seq": seq, "at": "2026-12-01T00:00:00Z"});
        event.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        written.push(serde_json::from_value::<Event>(event).unwrap());
    };
    add("session.started", json!({}));
    add("agent.started", json!({"agentId": "helper", "toolCallId": "call-helper", "what": "Looks around"}));
    for round in 0..times {
        add("session.pinned", json!({
            "permissionMode": null, "model": null, "effort": null, "collaborationMode": null,
            "title": "A long chat", "acp": {"sessionUpdate": "session_info_update"}
        }));
        add("session.pinned", json!({
            "permissionMode": "bypassPermissions", "model": format!("model-{round}"),
            "effort": if round % 2 == 0 { "high" } else { "low" }, "collaborationMode": null
        }));
        add("session.state", json!({"state": "thinking"}));
        add("session.state", json!({"state": "idle"}));
        add("session.menu", json!({"models": [{"value": format!("model-{round}")}]}));
        add("context", json!({"used": round, "window": 200_000}));
        add("cost", json!({"cost": round}));
        add("todo", json!({"items": [{"content": format!("step {round}"), "status": "pending"}]}));
        add("thinking.progress", json!({"tokens": round}));
        add("agent.progress", json!({"agentId": "helper", "state": "running", "what": format!("step {round}")}));
    }
    for message in 0..messages {
        let message_id = format!("answer-{message}");
        add("message.started", json!({"messageId": message_id, "role": "assistant"}));
        add("text.delta", json!({"messageId": message_id, "text": format!("answer number {message}")}));
        add("message.completed", json!({"messageId": message_id}));
    }
    written
}

fn write(path: &Path, id: &str, events: &[Event]) {
    let store = Store::open(path).unwrap();
    store.create_session(&a_chat(id)).unwrap();
    for event in events {
        store.append_event(event).unwrap();
    }
}

/// The pages a cold reader takes from the file to open chat `id`. Both chats
/// share one file, so their indexes are equally deep, and the open shows the
/// last 40 items of each: the same work. A few pages of slack cover rows
/// falling across page edges differently.
fn pages_to_open(path: &Path, id: &str) -> (SnapshotParts, i64) {
    let reader = Store::open_reader(path).unwrap();
    let menus: LiveMenus = Arc::new(Mutex::new(HashMap::new()));
    let (parts, pages) = reader.pages_read(|| snapshot(&reader, &menus, id));
    (parts.unwrap(), pages)
}

/// The settings and standing a chat's screen draws from its opening history.
/// The menu's lists are left out: they are the running provider's, kept in
/// memory by the actor and never read from the history.
fn drawn(view: &serde_json::Value) -> serde_json::Value {
    json!({
        "permissionMode": view["permissionMode"], "model": view["model"], "effort": view["effort"],
        "state": view["state"], "context": view["context"], "cost": view["cost"],
        "todos": view["todos"], "thinkingTokens": view["thinkingTokens"],
    })
}

#[test]
fn an_old_chat_opens_on_the_pages_a_young_one_does() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workbench.db");
    write(&path, "young", &history("young", 60, 3));
    write(&path, "old", &history("old", 1_500, 600));

    let (_, young) = pages_to_open(&path, "young");
    let (_, old) = pages_to_open(&path, "old");
    println!("open read {old} pages of an old chat and {young} of a young one");
    assert!(
        old <= young + 4,
        "open read {old} pages of an old chat and {young} of a young one: something on the open reads the chat's whole history"
    );
}

#[test]
fn an_old_chat_opens_on_the_settings_its_whole_history_adds_up_to() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workbench.db");
    let written = history("old", 50, 300);
    write(&path, "old", &written);

    let (parts, _) = pages_to_open(&path, "old");
    let every_event = drawn(&crate::workbench::projection::fold_all(&written).view);
    let opened = drawn(&crate::workbench::projection::fold_all(&parts.history).view);
    assert_eq!(opened, every_event, "the open draws what the whole history adds up to");
    let helper = parts.agents.iter().find(|agent| agent["agentId"] == "helper" || agent["id"] == "helper");
    assert!(helper.is_some(), "the helper the chat started is on the open: {:?}", parts.agents);
}

/// What an open needs is the chat's row with its current settings and status,
/// and its last 40 items: a few pages each when each is kept in one place.
#[test]
fn a_chat_opens_on_a_handful_of_pages() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workbench.db");
    write(&path, "young", &history("young", 60, 3));
    write(&path, "old", &history("old", 1_500, 600));

    for id in ["young", "old"] {
        let (_, pages) = pages_to_open(&path, id);
        println!("open read {pages} pages of the {id} chat");
        assert!(pages <= 12, "open read {pages} pages of the {id} chat; its row, status and last 40 items fit in 12");
    }
}

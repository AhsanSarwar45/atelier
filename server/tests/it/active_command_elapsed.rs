//! Active command elapsed time on the server: live status, summary activity
//! (`busySince`), and chat snapshot projection (`stateSince`, `turnSince`).
use atelier::workbench::{
    projection::fold_all,
    protocol::Event,
    store::{Session, SessionActivity, Store},
};
use serde_json::json;

fn state_event(session_id: &str, seq: i64, at: &str, state: &str, detail: Option<&str>) -> Event {
    serde_json::from_value(json!({
        "type": "session.state",
        "sessionId": session_id,
        "seq": seq,
        "at": at,
        "state": state,
        "label": null,
        "detail": detail,
        "call": null,
    }))
    .unwrap()
}

fn session(id: &str, at: &str) -> Session {
    Session {
        id: id.into(),
        provider: "claude".into(),
        external_id: None,
        project_id: "p1".into(),
        project_path: "/project".into(),
        cwd: "/project".into(),
        model: None,
        permission_mode: "default".into(),
        effort: None,
        collaboration_mode: None,
        profile: None,
        title: Some("Elapsed test".into()),
        state: "starting".into(),
        origin: "app".into(),
        created_at: at.into(),
        last_active_at: at.into(),
        last_spoke_at: Some(at.into()),
        begun_by: None,
        named_by_owner: false,
        auto_approve: false,
        parent_session_id: None,
        workers: None,
    }
}

fn ms(rfc3339: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(rfc3339)
        .unwrap()
        .timestamp_millis()
}

#[test]
fn compacting_and_active_states_report_real_start_time() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("workbench.db")).unwrap();

    let t1 = "2026-08-20T10:00:00Z";
    let t2 = "2026-08-20T10:00:15Z";
    let t3 = "2026-08-20T10:00:45Z";
    let t4 = "2026-08-20T10:01:30Z";
    let t5 = "2026-08-20T10:03:00Z";

    store.create_session(&session("chat", t1)).unwrap();
    store.live().attach("chat");

    // 1. Thinking begins the turn at t1.
    let e1 = state_event("chat", 1, t1, "thinking", None);
    store.append_event(&e1).unwrap();

    // 2. First tool starts at t2, second tool starts at t3 (both label: null).
    let e2 = state_event("chat", 2, t2, "running_tool", Some("cargo test"));
    store.append_event(&e2).unwrap();
    let e3 = state_event("chat", 3, t3, "running_tool", Some("git diff"));
    store.append_event(&e3).unwrap();

    let during_second_tool = SessionActivity::from(store.live().now("chat").unwrap());
    assert_eq!(
        during_second_tool.busy_since.as_deref(),
        Some(t3),
        "a new command with label null must restart busy_since at t3"
    );

    // 3. Compaction begins at t4; snapshot and summary activity must both keep t4 (and turn start t1).
    let e4 = state_event("chat", 4, t4, "compacting", None);
    store.append_event(&e4).unwrap();

    let during_compacting = SessionActivity::from(store.live().now("chat").unwrap());
    assert_eq!(
        during_compacting.busy_since.as_deref(),
        Some(t4),
        "compacting must report busy_since from when compaction started"
    );

    let view = fold_all(&store.view_events("chat").unwrap()).view;
    assert_eq!(
        view.get("stateSince"),
        Some(&json!(ms(t4))),
        "snapshot view must carry stateSince for compacting"
    );
    assert_eq!(
        view.get("turnSince"),
        Some(&json!(ms(t1))),
        "snapshot view must carry turnSince from the start of the turn"
    );

    // 4. Turn ends at t5; both clocks clear.
    let e5 = state_event("chat", 5, t5, "idle", None);
    store.append_event(&e5).unwrap();

    let after_idle = SessionActivity::from(store.live().now("chat").unwrap());
    assert_eq!(after_idle.busy_since, None);

    let idle_view = fold_all(&store.view_events("chat").unwrap()).view;
    assert_eq!(idle_view.get("stateSince"), Some(&json!(null)));
    assert_eq!(idle_view.get("turnSince"), Some(&json!(null)));
}

//! A link to one item of a chat, pasted into another, reaches the agent with
//! what that item shows. An item is named by the key it is stored under,
//! `<kind>:<id>`; a message by its id alone. A card the agent presented is
//! drawn as `<call>:presented`, from the call that presented it.

use atelier::routes::workbench::{router, WorkbenchState};
use atelier::workbench::{
    actor::ChatDb,
    protocol::{Command, Event},
    references::{chat_parts, find},
    registry::{LaunchFuture, RegistryPaths, SessionFactory, WorkbenchRegistry},
};
use axum::body::Body;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

const AT: &str = "2026-12-30T10:00:00Z";

struct NoProvider;

impl SessionFactory for NoProvider {
    fn launch<'a>(&'a self, _: ChatDb, _: &'a Command) -> LaunchFuture<'a> {
        Box::pin(async { Err("no provider runs in this test".into()) })
    }
}

async fn chat_with(events: Vec<Value>) -> (tempfile::TempDir, WorkbenchState) {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path();
    let database = ChatDb::open(&home.join("workbench.db")).unwrap();
    let paths = RegistryPaths {
        home: home.to_path_buf(),
        system: Default::default(),
        profiles: home.join("profiles"),
        media: home.join("media"),
    };
    let state = WorkbenchState::new(WorkbenchRegistry::new(database, paths, Arc::new(NoProvider)));
    let session = json!({
        "id": "chat-1", "provider": "codex", "externalId": null, "projectId": "p1",
        "projectPath": home, "cwd": home, "model": null, "permissionMode": "default",
        "effort": null, "collaborationMode": null, "profile": null, "title": "Search",
        "state": "idle", "origin": "app", "createdAt": AT, "lastActiveAt": AT,
        "lastSpokeAt": null, "begunBy": "person",
    });
    state.database().create_session(serde_json::from_value(session).unwrap()).await.unwrap();
    for (seq, mut event) in events.into_iter().enumerate() {
        event["sessionId"] = json!("chat-1");
        event["seq"] = json!(seq + 1);
        event["at"] = json!(AT);
        let event: Event = serde_json::from_value(event).unwrap();
        state.database().append(event).await.unwrap();
    }
    (directory, state)
}

/// What `atelier tool chat read chat-1 --message ID` prints.
async fn read(state: &WorkbenchState, message: &str) -> (u16, String) {
    let request = axum::http::Request::get(format!("/chat-text?session=chat-1&message={message}")).body(Body::empty()).unwrap();
    let answer = router(state.clone()).oneshot(request).await.unwrap();
    let status = answer.status().as_u16();
    let bytes = answer.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[test]
fn a_reference_names_any_item() {
    for id in [
        "acp-msg_1", "exec-1:presented", "toolu_01X:images", "tool:exec-1", "tool:guardian_assessment:0288f92a",
        "thinking:th-1", "ask:ask-1", "question:q-1", "plan:p-1", "note:n-1", "notice:notice-9",
        "provider_message:provider-message-8",
    ] {
        for after in ["", ": this", ".", ", and"] {
            let found = find(&format!("see @chat:chat-1#{id}{after}"));
            assert_eq!(chat_parts(&found[0].id), ("chat-1", Some(id)));
        }
    }
}

/// Reads one item, and requires every one of `says` in what the agent gets.
async fn says(state: &WorkbenchState, id: &str, says: &[&str]) {
    let (status, text) = read(state, id).await;
    assert_eq!(status, 200, "{id}: {text}");
    for words in says {
        assert!(text.contains(words), "{id} does not say {words:?}: {text}");
    }
}

#[tokio::test]
async fn a_command_is_read_with_its_input_and_output() {
    let (_directory, state) = chat_with(vec![
        json!({"type": "tool.started", "toolCallId": "exec-1", "name": "Bash", "title": "Run tests", "input": {"command": "npm test -- links"}}),
        json!({"type": "tool.completed", "toolCallId": "exec-1", "ok": false, "output": "3 tests failed"}),
    ])
    .await;
    says(&state, "tool:exec-1", &["npm test -- links", "3 tests failed"]).await;
    // A call that is not in the chat is an error, not an empty answer.
    assert_ne!(read(&state, "tool:exec-2").await.0, 200);
}

#[tokio::test]
async fn an_automatic_approval_is_read_with_what_it_approved() {
    let (_directory, state) = chat_with(vec![
        json!({"type": "tool.started", "toolCallId": "guardian_assessment:0288", "name": "Guardian Review", "title": "Guardian Review", "input": {"review": {"status": "approved"}}}),
        json!({"type": "tool.progress", "toolCallId": "guardian_assessment:0288", "seconds": 0, "summary": "Action: git push"}),
        json!({"type": "tool.completed", "toolCallId": "guardian_assessment:0288", "ok": true, "output": ""}),
        json!({"type": "ask.permission", "askId": "ask-1", "toolName": "Bash", "title": "Remove the build folder", "input": {}, "options": [{"id": "allow", "label": "Allow once", "kind": "allow_once"}]}),
        json!({"type": "ask.resolved", "askId": "ask-1", "chosen": "allow", "by": "mode"}),
    ])
    .await;
    says(&state, "tool:guardian_assessment:0288", &["approved", "Action: git push"]).await;
    says(&state, "ask:ask-1", &["Remove the build folder", "Allow once"]).await;
}

#[tokio::test]
async fn every_other_kind_of_item_is_read() {
    let (_directory, state) = chat_with(vec![
        json!({"type": "thinking.delta", "messageId": "th-1", "text": "Checking the layout"}),
        json!({"type": "question.requested", "requestId": "q-1", "blocking": true, "questions": [{
            "id": "c", "header": "Colour", "prompt": "Which colour?", "selection": "single", "allowCustom": false, "secret": false,
            "options": [{"id": "a", "label": "Teal", "description": "Like the logo"}],
        }]}),
        json!({"type": "plan.proposed", "proposalId": "p-1", "markdown": "1. Fix the header", "actions": []}),
        json!({"type": "note", "noteId": "n-1", "rank": "note", "kind": "retry", "text": "Retrying", "body": "attempt 2 of 5", "family": "waiting", "audience": "you"}),
        json!({"type": "notice", "text": "Compacted the chat", "family": "memory", "audience": "you"}),
        json!({"type": "provider.message", "signal": {"id": "s", "kind": "rate_limit", "scope": "session", "phase": "active", "severity": "warning", "detail": "Weekly limit reached"}}),
    ])
    .await;
    says(&state, "thinking:th-1", &["Checking the layout"]).await;
    says(&state, "question:q-1", &["Which colour?", "Teal"]).await;
    says(&state, "plan:p-1", &["1. Fix the header"]).await;
    says(&state, "note:n-1", &["Retrying", "attempt 2 of 5"]).await;
    says(&state, "notice:notice-5", &["Compacted the chat"]).await;
    says(&state, "provider_message:provider-message-6", &["Weekly limit reached"]).await;
}

#[tokio::test]
async fn a_presented_card_is_read_by_its_id() {
    let (_directory, state) = chat_with(vec![
        json!({"type": "tool.started", "toolCallId": "exec-1", "name": "Bash", "title": "atelier tool present compare", "input": {}}),
        json!({"type": "tool.completed", "toolCallId": "exec-1", "ok": true, "output": "", "presented": [{
            "type": "image_compare", "mode": "side_by_side",
            "before": {"asset": "a.png", "alt": "Library before highlighting"},
            "after": {"asset": "b.png", "alt": "Library with matches highlighted"},
        }]}),
    ])
    .await;
    let (status, text) = read(&state, "exec-1:presented").await;
    assert_eq!(status, 200, "{text}");
    assert!(text.contains("Library before highlighting"), "{text}");
    assert!(text.contains("Library with matches highlighted"), "{text}");
    // A call that presented nothing drew no card.
    assert_ne!(read(&state, "exec-2:presented").await.0, 200);
}

#[tokio::test]
async fn a_message_of_images_says_what_it_shows() {
    let (_directory, state) = chat_with(vec![
        json!({"type": "message.started", "messageId": "toolu_1:images", "role": "assistant"}),
        json!({"type": "image", "messageId": "toolu_1:images", "image": {"mime": "image/png", "dataUrl": "/media/a.png", "alt": "Settings page at phone width"}}),
        json!({"type": "message.completed", "messageId": "toolu_1:images"}),
    ])
    .await;
    let (status, text) = read(&state, "toolu_1:images").await;
    assert_eq!(status, 200, "{text}");
    assert!(text.contains("Settings page at phone width"), "{text}");
}

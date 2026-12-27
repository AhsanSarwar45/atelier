//! A run the user stopped picks up again when they write to its chat: the
//! stop was a pause, and a message to the chat says to carry on.
use super::*;
use crate::workbench::actor::ChatDb;
use crate::workbench::registry::{RegistryPaths, UnavailableFactory, WorkbenchRegistry};
use std::sync::Arc;

fn state() -> (tempfile::TempDir, WorkbenchState) {
    let directory = tempfile::tempdir().unwrap();
    let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
    let paths = RegistryPaths {
        home: directory.path().to_path_buf(),
        system: std::collections::BTreeMap::from([("claude", directory.path().join("claude")), ("codex", directory.path().join("codex"))]),
        profiles: directory.path().join("profiles"),
        media: directory.path().join("media"),
    };
    let registry = WorkbenchRegistry::new(database, paths, Arc::new(UnavailableFactory));
    (directory, WorkbenchState::new(registry))
}

/// A run of a two-stage workflow, in `stage` with `status`, working in `chat`.
async fn run_in(state: &WorkbenchState, chat: &str, stage: &str, status: &str) -> String {
    let flow: Workflow = serde_json::from_value(json!({
        "id": "ticket", "name": "Ticket",
        "stages": [
            {"id": "build", "name": "Build", "kind": "agent", "prompt": "Build it"},
            {"id": "qa", "name": "QA", "kind": "agent", "prompt": "Test it"},
        ],
    }))
    .unwrap();
    let agent = Agent { provider: "claude".into(), profile_id: None, model: None, effort: None };
    let id = queue(state, "project-1", "/project", &flow, json!({"id": chat}), &agent).await.unwrap();
    let mut run = run_by_id(state, &id).await.unwrap().unwrap();
    run.session = Some(chat.into());
    run.stage = stage.into();
    run.status = status.into();
    run.note = Some("earlier note".into());
    save(state, &run).await.unwrap();
    id
}

#[tokio::test]
async fn a_stopped_run_runs_again_in_its_stage_when_the_user_writes_to_its_chat() {
    let (_directory, state) = state();
    let stopped = run_in(&state, "chat-1", "qa", "stopped").await;

    resumed_by_owner(&state, "chat-1").await;

    let run = run_by_id(&state, &stopped).await.unwrap().unwrap();
    println!("after the user wrote to the chat the run is {} in stage {}", run.status, run.stage);
    assert_eq!(run.status, "running", "the stopped run stayed {}", run.status);
    assert_eq!(run.stage, "qa", "the run left the stage it was stopped in");
    assert_eq!(run.note, None, "the run kept its old note");
}

#[tokio::test]
async fn only_the_stopped_run_of_that_chat_runs_again() {
    let (_directory, state) = state();
    let finished = run_in(&state, "chat-1", "qa", "done").await;
    let elsewhere = run_in(&state, "chat-2", "qa", "stopped").await;
    let stopped = run_in(&state, "chat-1", "build", "stopped").await;

    resumed_by_owner(&state, "chat-1").await;

    let status = |id: String| {
        let state = state.clone();
        async move { run_by_id(&state, &id).await.unwrap().unwrap().status }
    };
    assert_eq!(status(stopped).await, "running");
    assert_eq!(status(finished).await, "done", "a finished run of the chat started again");
    assert_eq!(status(elsewhere).await, "stopped", "another chat's stopped run started");
}

/// A chat whose agent cannot be started, with an open question.
async fn a_chat_that_cannot_start(state: &WorkbenchState) {
    let chat = json!({
        "id": "chat-1", "provider": "claude", "externalId": null, "projectId": "project-1", "projectPath": "/project", "cwd": "/project",
        "model": null, "permissionMode": "default", "effort": null, "collaborationMode": null, "profile": null, "title": "Ticket",
        "state": "stopped", "origin": "app", "createdAt": "2026-09-22T00:00:00Z", "lastActiveAt": "2026-09-22T00:00:00Z",
        "lastSpokeAt": null, "begunBy": "person",
    });
    state.database().create_session(serde_json::from_value(chat).unwrap()).await.unwrap();
    let asked = json!({"type": "question.requested", "sessionId": "chat-1", "seq": 0, "at": "2026-09-22T00:00:00Z", "requestId": "question-1",
        "blocking": true, "questions": [{"id": "db", "header": "Database", "prompt": "Which?", "selection": "single", "options": []}]});
    state.database().append(serde_json::from_value(asked).unwrap()).await.unwrap();
}

#[tokio::test]
async fn a_run_stays_stopped_when_what_the_user_wrote_does_not_reach_the_chat() {
    let (_directory, state) = state();
    a_chat_that_cannot_start(&state).await;
    let stopped = run_in(&state, "chat-1", "qa", "stopped").await;
    let as_it_was = run_by_id(&state, &stopped).await.unwrap().unwrap();
    for command in [
        json!({"type": "question.answer", "sessionId": "chat-1", "requestId": "question-1",
            "response": {"answers": [{"questionId": "db", "optionIds": [], "customText": "Postgres"}]}}),
        json!({"type": "prompt.send", "sessionId": "chat-1", "text": "Carry on", "images": []}),
    ] {
        let command: Command = serde_json::from_value(command).unwrap();
        let reply = super::super::execute_for_owner(&state, &command).await;
        assert!(reply.is_err(), "the message was sent: {reply:?}");
        let run = run_by_id(&state, &stopped).await.unwrap().unwrap();
        assert_eq!((&run.status, &run.stage, &run.note), (&as_it_was.status, &as_it_was.stage, &as_it_was.note), "after {:?}", command.kind);
    }
}

/// The agent can report its stage before the send fails.
#[tokio::test]
async fn a_run_that_moved_on_is_not_stopped_again() {
    let (_directory, state) = state();
    let id = run_in(&state, "chat-1", "build", "stopped").await;
    let stopped = resumed_by_owner(&state, "chat-1").await.expect("the run resumed");
    let mut run = run_by_id(&state, &id).await.unwrap().unwrap();
    run.stage = "qa".into();
    save(&state, &run).await.unwrap();

    not_resumed(&state, stopped).await;

    let run = run_by_id(&state, &id).await.unwrap().unwrap();
    assert_eq!((run.status.as_str(), run.stage.as_str()), ("running", "qa"));
}

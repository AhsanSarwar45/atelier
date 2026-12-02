//! Every window shows each workflow chat's stage and learns that a run moved
//! from the feed it already holds, so no screen asks for the runs on a timer.
//! A run changes only where it is written: queued, and saved with its new
//! stage or status. Each write is announced with the run's project.
use super::*;
use crate::workbench::actor::ChatDb;
use crate::workbench::registry::{RegistryPaths, UnavailableFactory, WorkbenchRegistry};
use std::sync::Arc;

fn state() -> (tempfile::TempDir, WorkbenchState) {
    let directory = tempfile::tempdir().unwrap();
    let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
    let paths = RegistryPaths {
        home: directory.path().to_path_buf(),
        claude_config: directory.path().join("claude"),
        codex_home: directory.path().join("codex"),
        profiles: directory.path().join("profiles"),
        media: directory.path().join("media"),
    };
    let registry = WorkbenchRegistry::new(database, paths, Arc::new(UnavailableFactory));
    (directory, WorkbenchState::new(registry))
}

/// The changes announced for `project` since the last look.
fn announced(feed: &mut tokio::sync::broadcast::Receiver<Value>, project: &str) -> usize {
    let mut count = 0;
    while let Ok(frame) = feed.try_recv() {
        if frame["kind"] == "workflowRuns.changed" && frame["projectPath"] == project {
            count += 1;
        }
    }
    count
}

#[tokio::test]
async fn a_run_queued_and_moved_is_announced_to_every_window() {
    let (_directory, state) = state();
    let (mut feed, _lease) = state.watch_poll_subscription().await;
    let flow: Workflow = serde_json::from_value(json!({
        "id": "ticket", "name": "Ticket",
        "stages": [
            {"id": "build", "name": "Build", "kind": "agent", "prompt": "Build it"},
            {"id": "qa", "name": "QA", "kind": "agent", "prompt": "Test it"},
        ],
    }))
    .unwrap();
    let agent = Agent { provider: "claude".into(), profile_id: None, model: None, effort: None };

    let id = queue(&state, "project-1", "/project", &flow, json!({"id": "KEY-1"}), &agent).await.unwrap();
    let queued = announced(&mut feed, "/project");
    println!("queueing a run announced {queued} changes");
    assert_eq!(queued, 1, "queueing a run announced {queued} changes; the windows never hear of it");

    let mut run = run_by_id(&state, &id).await.unwrap().unwrap();
    run.stage = "qa".into();
    save(&state, &run).await.unwrap();
    let moved = announced(&mut feed, "/project");
    assert_eq!(moved, 1, "moving a run to its next stage announced {moved} changes");
}

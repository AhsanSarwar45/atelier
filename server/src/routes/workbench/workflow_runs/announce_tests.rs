//! Every window shows each workflow chat's stage and learns that a run moved
//! from the feed it already holds, so no screen asks for the runs on a timer.
//! A run changes only where it is written: queued, and saved with its new
//! stage or status. Each write names the run's project folder in the change
//! log every window follows (`workbench::changes`).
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

/// Whether the change log names `project`'s runs after revision `from`, and
/// the revision now.
async fn announced(state: &WorkbenchState, from: i64, project: &str) -> (bool, i64) {
    let changed = state.database().changes_since(from).await.unwrap();
    let now = changed.iter().map(|change| change.rev).max().unwrap_or(from);
    (changed.iter().any(|change| change.kind == "runs" && change.key == project), now)
}

#[tokio::test]
async fn a_run_queued_and_moved_is_announced_to_every_window() {
    let (_directory, state) = state();
    let from = *state.database().watch_changes().borrow();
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
    let (queued, from) = announced(&state, from, "/project").await;
    assert!(queued, "queueing a run named no change; the windows never hear of it");

    let mut run = run_by_id(&state, &id).await.unwrap().unwrap();
    run.stage = "qa".into();
    save(&state, &run).await.unwrap();
    let (moved, _) = announced(&state, from, "/project").await;
    assert!(moved, "moving a run to its next stage named no change");
}

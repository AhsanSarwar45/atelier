use atelier::workbench::actor::ChatDb;
use std::path::Path;

#[tokio::test]
#[ignore = "requires ATELIER_LEGACY_DB pointing at an isolated disposable clone"]
async fn isolated_legacy_database_survives_every_session_replay() {
    let path = std::env::var("ATELIER_LEGACY_DB")
        .expect("ATELIER_LEGACY_DB names the isolated database clone");
    // Opening it moves every chat off the old event log.
    let database = ChatDb::open(Path::new(&path)).expect("the cloned database opens");
    let sessions = database.list_sessions(None).await.expect("the worker lists sessions");
    assert_eq!(sessions.len(), 179);

    for session in sessions {
        database
            .snapshot(session.id)
            .await
            .expect("every converted chat opens");
    }
}

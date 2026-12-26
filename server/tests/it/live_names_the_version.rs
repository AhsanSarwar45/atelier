//! A window left open across an update keeps running the old front end, which
//! may not understand what the new server says. Every live connection therefore
//! starts by naming the server's version, so a window can tell it is out of
//! date (src/workbench/live-wire.ts).

use std::time::Duration;

use tokio_stream::StreamExt;

#[tokio::test(flavor = "multi_thread")]
async fn every_live_connection_names_the_server_version() {
    let scratch = tempfile::tempdir().unwrap();
    let (data, home) = (scratch.path().join("data"), scratch.path().join("home"));
    for folder in [&data, &home] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let (mut app, port) = crate::done_needs_merge::start_with(&data, &home, &[]);
    let answer = reqwest::get(format!("http://127.0.0.1:{port}/api/live?workbench=1")).await.unwrap();
    let mut body = answer.bytes_stream();
    let mut said = String::new();
    let want = format!("{{\"version\":\"{}\"}}", env!("CARGO_PKG_VERSION"));
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(Ok(bytes)) = body.next().await {
            said.push_str(&String::from_utf8_lossy(&bytes));
            if said.contains(&want) {
                break;
            }
        }
    })
    .await;
    let _ = app.kill();
    let _ = app.wait();
    assert!(said.contains("event: server") && said.contains(&want), "the connection never named the server version: {said}");
}

//! "Open in editor" and "Reveal in file manager" start a program on the
//! server's computer. `GET /api/device` says whether the browser asking is on
//! that computer, so a phone is not offered them.

use serde_json::Value;

async fn asked(port: u16, forwarded: Option<&str>) -> Value {
    let mut request = reqwest::Client::new().get(format!("http://127.0.0.1:{port}/api/device"));
    if let Some(client) = forwarded {
        request = request.header("x-forwarded-for", client);
    }
    let answer = request.send().await.unwrap();
    let status = answer.status();
    let body = answer.text().await.unwrap();
    serde_json::from_str(&body).unwrap_or_else(|_| panic!("/api/device answered {status}: no JSON"))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_tells_its_own_computer_from_another_device() {
    let scratch = tempfile::tempdir().unwrap();
    let (data, home) = (scratch.path().join("data"), scratch.path().join("home"));
    for folder in [&data, &home] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let (mut app, port) = crate::done_needs_merge::start_with(&data, &home, &[]);
    let answers = tokio::spawn(async move {
        [
            asked(port, None).await,
            // A proxy on this computer, such as Tailscale's, connects from
            // loopback and names the device it connects for.
            asked(port, Some("192.0.2.10")).await,
            asked(port, Some("127.0.0.1")).await,
            asked(port, Some("192.0.2.10, 127.0.0.1")).await,
            asked(port, Some("not an address")).await,
        ]
    })
    .await;
    let _ = app.kill();
    let _ = app.wait();
    let on_it = answers.unwrap().map(|answer| answer["serverComputer"].as_bool());
    assert_eq!(on_it, [Some(true), Some(false), Some(true), Some(false), Some(false)]);
}

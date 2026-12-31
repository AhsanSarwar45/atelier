//! Whether the browser asking is on the server's own computer.
//!
//! Opening a file in an editor or a file manager starts a program on the
//! server's computer, so only a browser on that computer offers it.
//! This decides what the page shows; it grants nothing.

use std::net::{IpAddr, SocketAddr};

use axum::extract::ConnectInfo;
use axum::http::HeaderMap;
use axum::Json;

/// GET /api/device
pub async fn device(ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap) -> Json<serde_json::Value> {
    // A proxy on this computer, such as Tailscale's, connects from loopback.
    // The first address it forwards is the browser's.
    let client = match headers.get("x-forwarded-for") {
        Some(forwarded) => forwarded.to_str().ok().and_then(|all| all.split(',').next()?.trim().parse().ok()),
        None => Some(peer.ip()),
    };
    Json(serde_json::json!({ "serverComputer": client.is_some_and(on_server_computer) }))
}

fn on_server_computer(client: IpAddr) -> bool {
    let client = client.to_canonical();
    client.is_loopback() || crate::reachable::is_own(client)
}

//! Connectors: the services and MCP servers Atelier connects to itself and
//! serves to the agents of every provider (docs/designs/connectors.md).

pub mod agent;
pub mod chat;
pub mod commands;
pub mod credentials;
pub mod definitions;
pub mod gateway;
pub mod net;
pub mod oauth;
pub mod own;
pub mod reach;
pub mod sign_in;
pub mod store;
#[cfg(test)]
mod tests;
pub mod upstream;
pub mod waiting;

/// The built-in server that every chat can have, as [`store::Saved::built_in`]
/// keeps its accounts.
pub const CHROME: &str = "chrome";

pub(crate) fn now_ms() -> u64 {
    crate::provider_cli::mcp::now_ms()
}

/// Run `work` to its end, also when whoever waits for it goes away: the request
/// it is a part of, whose browser tab was closed.
pub(crate) async fn to_end<T: Send + 'static>(work: impl std::future::Future<Output = T> + Send + 'static) -> Result<T, String> {
    tokio::spawn(work).await.map_err(|error| error.to_string())
}

/// The port this server answers on.
pub(crate) fn port() -> u16 {
    std::env::var("ATELIER_PORT")
        .or_else(|_| std::env::var("BEADS_WEB_PORT"))
        .ok()
        .and_then(|port| port.parse().ok())
        .unwrap_or(crate::command_line::PORT)
}

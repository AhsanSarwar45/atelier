//! The HTTP client of the connectors, and which addresses it may reach.
//!
//! An address can come from a file somebody else wrote or from the answer of a
//! service. The link-local range is never reached: on a hosted computer it
//! answers with that computer's own credentials. Plain HTTP is for this
//! computer and its network, since a token sent over it can be read on the way.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures::StreamExt;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{redirect, Client, Response, Url};

/// How long one address is given to accept a connection.
const CONNECT_WITHIN: Duration = Duration::from_secs(15);
/// How long an answer that should be short may take: metadata, tokens.
pub const SHORT: Duration = Duration::from_secs(30);
/// The most of one answer that is read.
pub const MOST: usize = 32 * 1024 * 1024;

fn link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_link_local(),
        IpAddr::V6(ip) => ip.segments()[0] & 0xffc0 == 0xfe80 || ip.to_ipv4_mapped().is_some_and(|ip| ip.is_link_local()),
    }
}

fn nearby(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.segments()[0] & 0xfe00 == 0xfc00,
    }
}

/// Whether an address names this computer or something on its network.
fn is_nearby(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']).to_ascii_lowercase();
    let local_name = || !host.contains('.') || [".localhost", ".local", ".lan", ".internal", ".home.arpa"].iter().any(|end| host.ends_with(end));
    host.parse().map_or_else(|_| local_name(), nearby)
}

pub fn is_loopback(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// The address, when it may be reached, or why not.
pub fn check(address: &str) -> Result<Url, String> {
    let url = Url::parse(address.trim()).map_err(|_| format!("\"{address}\" is not a valid URL."))?;
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']).to_ascii_lowercase();
    let ip = host.parse::<IpAddr>().ok();
    if host.is_empty() || !matches!(url.scheme(), "http" | "https") {
        return Err(format!("\"{address}\" is not an HTTP URL."));
    }
    if ip.is_some_and(link_local) {
        return Err(format!("{host} is a link-local address, which Atelier does not connect to."));
    }
    if url.scheme() == "http" && !is_nearby(&url) {
        return Err(format!("{host} needs an https:// URL. Only a server on this network can use http://."));
    }
    Ok(url)
}

/// An address that the server at `from` gave. One on the internet cannot send
/// Atelier to a plain HTTP server of this computer or its network.
pub fn check_from(from: &Url, address: &str) -> Result<Url, String> {
    let url = check(address)?;
    if url.scheme() == "http" && !is_nearby(from) {
        let host = |url: &Url| url.host_str().unwrap_or_default().to_string();
        return Err(format!("{} is on this network, and {} is not.", host(&url), host(from)));
    }
    Ok(url)
}

struct Resolver;

impl Resolve for Resolver {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.filter(|address| !link_local(address.ip())).collect();
            if found.is_empty() {
                return Err(format!("{} has no address Atelier can connect to", name.as_str()).into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

fn build(redirects: redirect::Policy) -> Client {
    Client::builder()
        .user_agent(concat!("Atelier/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(CONNECT_WITHIN)
        .redirect(redirects)
        .dns_resolver(Arc::new(Resolver))
        .build()
        .expect("the client has only fixed settings")
}

/// For requests with a token in them, which must not follow a redirect.
pub fn client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| build(redirect::Policy::none()))
}

/// For public documents.
pub fn reader() -> &'static Client {
    static READER: OnceLock<Client> = OnceLock::new();
    READER.get_or_init(|| {
        build(redirect::Policy::custom(|attempt| {
            let allowed = attempt.previous().first().is_some_and(|from| check_from(from, attempt.url().as_str()).is_ok());
            if attempt.previous().len() > 3 || !allowed { attempt.stop() } else { attempt.follow() }
        }))
    })
}

/// Why a request got no answer, as a sentence that names the host.
pub fn unreachable(url: &str, error: &reqwest::Error) -> String {
    let host = Url::parse(url).ok().and_then(|url| url.host_str().map(str::to_string)).unwrap_or_else(|| url.to_string());
    if error.is_timeout() {
        return format!("{host} did not answer in time.");
    }
    let mut cause: &dyn std::error::Error = error;
    while let Some(deeper) = cause.source() {
        cause = deeper;
    }
    format!("Could not connect to {host}: {cause}.")
}

/// The body, up to `most` bytes.
pub async fn body(response: Response, most: usize) -> Result<Vec<u8>, String> {
    let url = response.url().to_string();
    let mut stream = response.bytes_stream();
    let mut body = Vec::new();
    while let Some(piece) = stream.next().await {
        body.extend_from_slice(&piece.map_err(|error| unreachable(&url, &error))?);
        if body.len() > most {
            return Err("The answer is too large.".into());
        }
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::{check, check_from};

    #[test]
    fn plain_http_stays_on_this_network_and_link_local_is_never_reached() {
        for allowed in ["https://mcp.slack.com/mcp", "http://127.0.0.1:9/x", "http://localhost/x", "http://192.168.1.4/mcp", "http://nas.local/mcp", "http://[::1]:3/"] {
            assert!(check(allowed).is_ok(), "{allowed}");
        }
        for refused in ["http://mcp.slack.com/mcp", "http://169.254.169.254/latest", "https://169.254.1.1/", "https://[fe80::1]/", "file:///etc/passwd", "nonsense"] {
            assert!(check(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn a_server_on_the_internet_cannot_name_one_on_this_network() {
        let (far, near) = (check("https://mcp.example.com/mcp").unwrap(), check("http://127.0.0.1:9/mcp").unwrap());
        assert!(check_from(&far, "https://login.example.com/token").is_ok());
        for local in ["http://127.0.0.1:3008/api", "http://192.168.1.1/", "http://nas.local/token", "http://[::1]:3/"] {
            assert!(check_from(&far, local).is_err(), "{local}");
            assert!(check_from(&near, local).is_ok(), "{local}");
        }
    }
}

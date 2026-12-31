//! Who is allowed to open a shell on this machine.
//!
//! The terminal hands out a real login shell over a socket, and this server
//! binds every interface by default (`app.rs`, `ATELIER_HOST`) with no
//! password on anything. The manager wants that: they open `nobara.local:3008`
//! from their phone and expects a shell. So the question is not "is this
//! loopback" but "is the caller talking to *this machine*, by one of the names
//! this machine actually answers to".
//!
//! ## Why `Host` decides, and `Origin` only ever adds to it
//!
//! A WebSocket handshake is not governed by the same-origin policy. RFC 6455
//! leaves the decision entirely to the server — the browser sends `Origin` as
//! information and "the server MAY use this information as part of a
//! determination of whether to accept the incoming connection". If we answer
//! `101`, the socket opens, no matter which page opened it. The permissive CORS
//! layer this server already installs is not the control surface here; it never
//! sees the handshake.
//!
//! Which is why `Origin` cannot be the defence on its own. The obvious guard —
//! check that `Origin` matches `Host` — is what ttyd (`check_host_origin()`)
//! and code-server (`authenticateOrigin()`) both do, and DNS rebinding walks
//! straight through it. The attacker serves the page from the very name they are
//! about to rebind, so when the rebind lands on this box the browser sends
//! `Origin: http://rebind.evil.com` *and* `Host: rebind.evil.com:3008`. They
//! agree perfectly. Neither header carries any sign that the connection arrived
//! here.
//!
//! What they cannot do is make the victim's browser claim to be visiting a name
//! *we* answer to. So the rule that decides is an allowlist of what this machine
//! is, applied to `Host`, which is what Vite shipped as `server.allowedHosts`
//! after its own rebinding advisory (GHSA-vg6x-rcgg-rjx6) and what GitHub's
//! security team recommends. Rebinding is defeated there and nowhere else.
//!
//! `Host` alone, though, answers a narrower question than a browser on a LAN
//! raises. `Host` names the destination, so a page served by `evil.example.com`
//! and open on the manager's phone can aim a request — or a handshake, which
//! CORS never sees — at `nobara.local:3008`, and the `Host` it carries passes
//! honestly. A stated `Origin` names the page that asked, a browser fills it in
//! itself and script cannot forge it, so checking it against the same allowlist turns
//! that request away. It is a second layer and never the first: any caller that
//! is not a browser simply sends no `Origin` at all, so only requests that state
//! one are judged by it, and curl, a same-origin `GET` and an address-bar
//! navigation are unchanged.
//!
//! ## Why a tailnet name is admitted, and only this machine's own
//!
//! A phone away from the house reaches the board over Tailscale, which
//! terminates TLS and proxies to this server, and the name it states is this
//! machine's MagicDNS name — `nobara.tail58b026.ts.net`. That is a name this
//! machine genuinely answers to, but nothing in the list above knows it: it is
//! not the hostname, not under `.local`, and the address behind it is in the
//! carrier-grade range, which is neither private nor loopback. So every route
//! guarded here was refused at it — the terminal, a new chat, and the push
//! endpoints a phone needs before a closed app can be notified at all, which
//! is the purpose of remote access (bw-ndlu.4).
//!
//! The allowlist is the machine's own name and its own addresses, read from
//! the daemon, and never the `.ts.net` suffix. Every tailnet in the world sits
//! under that suffix, so allowing it would admit a name somebody else controls
//! — the one thing this module exists to refuse. It is the same rule as the
//! rest of the file, asked of one more place this machine is.
//!
//! ## Why the address is parsed and never string-matched
//!
//! `127.0.0.1` can be spelled `2130706433`, `0x7f000001`, `017700000001`, or
//! `::ffff:127.0.0.1`, and a guard that compares text misses all four. Two
//! behaviours in the standard library do the work instead: `parse::<IpAddr>()`
//! has rejected octal and hexadecimal forms outright since Rust 1.58, so an
//! obfuscated literal simply is not an address and falls through to the name
//! branch where it matches nothing; and `to_canonical()` folds a four-part
//! address written inside a six-part one back down before the predicates run.

use axum::{
    body::Body,
    extract::Request,
    http::{header, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::net::IpAddr;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex, OnceLock,
};
use std::time::{Duration, Instant};

/// The names this machine answers to besides `localhost` and its addresses.
///
/// Read once. A hostname does not change under a running server, and asking the
/// operating system on every request would put a file read in front of every
/// keystroke typed into a shell.
fn own_names() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let raw = std::fs::read_to_string("/proc/sys/kernel/hostname")
            .or_else(|_| std::fs::read_to_string("/etc/hostname"))
            .ok()
            .or_else(|| {
                // macOS has neither file. The server already shells out for git,
                // so one more at startup is in keeping.
                crate::launch::blocking(crate::launch::Purpose::Probe, "hostname")
                    .output()
                    .ok()
                    .filter(|out| out.status.success())
                    .and_then(|out| String::from_utf8(out.stdout).ok())
            })
            .unwrap_or_default();

        let mut names = Vec::new();
        for name in raw.split_whitespace() {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            if name.is_empty() {
                continue;
            }
            // `nobara.local` is already covered by the mDNS rule below, but a
            // machine whose hostname carries some other domain answers to both
            // the full name and the bare label, and people type the bare one.
            if let Some((label, _)) = name.split_once('.') {
                if !label.is_empty() {
                    names.push(label.to_string());
                }
            }
            names.push(name);
        }
        names.sort();
        names.dedup();
        names
    })
}

/// The host a caller claims to be visiting, with its port and its dressing off.
///
/// Returns `None` for anything a browser would never send, which is the whole
/// point of the function: a `Host` header carrying userinfo, whitespace, a
/// control character or a stray bracket is not a hostname this server should be
/// reasoning about, and the safe answer to a shape we do not understand is no.
fn bare_host(host: &str) -> Option<String> {
    if host.is_empty() || host.len() > 253 + 6 {
        return None;
    }
    // `evil.com` glued on after an at-sign is the oldest trick for making one
    // string look like two different places to two different readers.
    if host
        .bytes()
        .any(|b| b == b'@' || b == b'/' || b == b'\\' || b <= b' ' || b == 0x7f)
    {
        return None;
    }

    let name = if let Some(rest) = host.strip_prefix('[') {
        // `[::1]:3008` — the brackets exist precisely so the colons inside are
        // not read as a port separator.
        let (inside, after) = rest.split_once(']')?;
        if !(after.is_empty() || after.starts_with(':')) {
            return None;
        }
        if after.len() > 1 && after[1..].parse::<u16>().is_err() {
            return None;
        }
        inside
    } else {
        match host.rsplit_once(':') {
            // More than one colon and no brackets is a bare six-part address.
            // A browser always brackets, but the string still has to be judged,
            // and parsing it is safer than guessing where a port begins.
            Some(_) if host.matches(':').count() > 1 => host,
            Some((before, port)) if port.parse::<u16>().is_ok() && !before.is_empty() => before,
            Some(_) => return None,
            None => host,
        }
    };

    if name.is_empty() {
        return None;
    }
    // A trailing dot is a legitimate way to write a fully qualified name and
    // means the same place, so it must not be a way to slip past a suffix test.
    Some(name.trim_end_matches('.').to_ascii_lowercase())
}

/// The host configured via `ATELIER_PUBLIC_URL` / `BEADS_WEB_PUBLIC_URL`,
/// normalized with [`bare_host`]. Read once at process startup.
fn published_host() -> Option<&'static str> {
    static PUBLISHED: OnceLock<Option<String>> = OnceLock::new();
    PUBLISHED
        .get_or_init(|| {
            crate::reachable::published_url()
                .as_deref()
                .and_then(published_host_from)
        })
        .as_deref()
}

/// Extract and normalize the host from a published URL such as
/// `https://board.example.com:8443/app`.
fn published_host_from(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    bare_host(authority)
}

/// The domains a home router gives the computers on its network names under.
/// None of them exists on the internet, so nobody else can hold a name there.
const ROUTER_DOMAINS: [&str; 5] = ["home", "home.arpa", "internal", "lan", "localdomain"];

/// Whether `name` (already normalized by [`bare_host`]) is a local, LAN, own
/// hostname, or explicitly configured published host. No locks and no
/// subprocess.
fn is_plain_local(name: &str, published: Option<&str>) -> bool {
    if let Ok(address) = name.parse::<IpAddr>() {
        if address_is_local(address) {
            return true;
        }
        return published
            .and_then(|host| host.parse::<IpAddr>().ok())
            .is_some_and(|own| canonical_ip(own) == canonical_ip(address));
    }

    if published == Some(name) {
        return true;
    }

    if name == "localhost" || name.ends_with(".localhost") {
        return true;
    }
    // `.local` is reserved to multicast DNS by RFC 6762 and answered by the
    // machine itself through Avahi, so no one can hold authoritative DNS for a
    // name under it the way an attacker holds it for their own domain. That is
    // what makes a whole-suffix allowlist entry safe here and nowhere else.
    if name.ends_with(".local") {
        return true;
    }

    is_own_name(name, own_names())
}

/// Whether this is one of the machine's own names, bare or as its router
/// serves it: `nobara`, `nobara.lan`.
fn is_own_name(name: &str, own: &[String]) -> bool {
    let bare = ROUTER_DOMAINS.iter().find_map(|domain| name.strip_suffix(domain)?.strip_suffix('.')).unwrap_or(name);
    own.iter().any(|one| one == bare)
}

/// Whether `name` is local by the rule, or is an address this machine has now.
///
/// A network can hand out addresses that are not private, and the app shows
/// this computer's own one as the address to open.
fn is_this_machine(name: &str) -> bool {
    is_plain_local(name, published_host())
        || name.parse::<IpAddr>().is_ok_and(|address| crate::reachable::is_own(canonical_ip(address)))
}

fn canonical_ip(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(six) => six.to_canonical(),
        other => other,
    }
}

/// Whether `name` (already normalized by [`bare_host`]) matches this machine's
/// tailnet name or assigned tailnet IP addresses.
fn is_tailnet_host(name: &str, tailnet: &crate::remote::OnTheTailnet) -> bool {
    if let Ok(address) = name.parse::<IpAddr>() {
        // A tailnet address is in the carrier-grade range, which is neither
        // private nor loopback, so it reaches here. Only the addresses this
        // machine was itself handed are admitted — the range as a whole
        // belongs to every other machine on every other tailnet too.
        return tailnet
            .addresses
            .iter()
            .filter_map(|own| own.parse::<IpAddr>().ok())
            .any(|own| own == address);
    }

    // The one name a phone coming in over Tailscale states. `.ts.net` is not
    // allowed as a suffix: every tailnet in the world is under it, and a name
    // in somebody else's is exactly the name this module exists to refuse. The
    // machine's own name, whole or its first label alone, which MagicDNS
    // answers to as well, and nothing else beside it.
    tailnet.name.as_deref().is_some_and(|own| own == name || own.split('.').next() == Some(name))
}

/// Whether a caller claiming this host is talking to this machine.
///
/// Fast-paths loopback, private/link-local IPs, `.local`, own hostnames, and
/// `ATELIER_PUBLIC_URL` without touching the tailnet cache or spawning any
/// subprocess. Only consults the non-blocking tailnet cache when needed.
pub fn host_is_local(host: &str) -> bool {
    let Some(name) = bare_host(host) else {
        return false;
    };
    if is_this_machine(&name) {
        return true;
    }
    let tailnet = cached_tailnet();
    is_tailnet_host(&name, &tailnet)
}

/// Async version of [`host_is_local`] used by [`require_local_host`]: fast-paths
/// plain local hosts with zero I/O, and if a tailnet check misses a cold/stale
/// cache it refreshes `tailscale status` via `spawn_blocking` without holding
/// the cache mutex across the subprocess.
async fn host_is_local_async(host: &str) -> bool {
    let Some(name) = bare_host(host) else {
        return false;
    };
    if is_this_machine(&name) {
        return true;
    }
    let (tailnet, stale) = read_tailnet_cache();
    if is_tailnet_host(&name, &tailnet) {
        if stale {
            spawn_tailnet_refresh();
        }
        return true;
    }
    if !stale {
        return false;
    }
    // Cold or stale cache on an unrecognized host: serialize concurrent
    // refreshes with an async mutex (never blocking a Tokio worker) and run
    // `tailscale status` on the blocking pool.
    static ASYNC_REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = ASYNC_REFRESH.lock().await;
    let (rechecked, still_stale) = read_tailnet_cache();
    if is_tailnet_host(&name, &rechecked) {
        return true;
    }
    if !still_stale {
        return false;
    }
    let refreshed = tokio::task::spawn_blocking(refresh_tailnet_now)
        .await
        .unwrap_or(rechecked);
    is_tailnet_host(&name, &refreshed)
}

/// The rule itself, given what this machine is on the tailnet and any
/// configured published URL host.
///
/// Split out from `host_is_local` so every case below is decided by values a
/// test can hand it, rather than by whatever daemon or environment happens to
/// be running on the machine the tests are run on.
#[cfg(test)]
fn answers_to(
    host: &str,
    tailnet: &crate::remote::OnTheTailnet,
    published: Option<&str>,
) -> bool {
    let Some(name) = bare_host(host) else {
        return false;
    };
    is_plain_local(&name, published) || is_tailnet_host(&name, tailnet)
}

/// How long this machine's tailnet identity is trusted before asking again.
///
/// Asking costs a subprocess, so it cannot happen per request. It cannot be
/// read once either: Tailscale is routinely installed and signed in while the
/// board is already running — the whole of bw-l70z — and a name read at
/// startup would be missing for as long as the app stayed up.
const TAILNET_IS_FRESH_FOR: Duration = Duration::from_secs(10);

static TAILNET_CACHE: OnceLock<Mutex<Option<(Instant, crate::remote::OnTheTailnet)>>> =
    OnceLock::new();
static TAILNET_REFRESHING: AtomicBool = AtomicBool::new(false);

fn tailnet_slot() -> &'static Mutex<Option<(Instant, crate::remote::OnTheTailnet)>> {
    TAILNET_CACHE.get_or_init(|| Mutex::new(None))
}

fn read_tailnet_cache() -> (crate::remote::OnTheTailnet, bool) {
    let guard = match tailnet_slot().lock() {
        Ok(guard) => guard,
        Err(_) => return (crate::remote::OnTheTailnet::default(), false),
    };
    match *guard {
        Some((read, ref what)) => (what.clone(), read.elapsed() >= TAILNET_IS_FRESH_FOR),
        None => (crate::remote::OnTheTailnet::default(), true),
    }
}

fn refresh_tailnet_now() -> crate::remote::OnTheTailnet {
    let now = crate::remote::on_the_tailnet();
    if let Ok(mut guard) = tailnet_slot().lock() {
        *guard = Some((Instant::now(), now.clone()));
    }
    now
}

fn spawn_tailnet_refresh() {
    if TAILNET_REFRESHING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("atelier-tailnet-refresh".to_string())
        .spawn(|| {
            let _ = std::panic::catch_unwind(refresh_tailnet_now);
            TAILNET_REFRESHING.store(false, Ordering::Release);
        });
}

/// Non-blocking cache read used by synchronous callers such as the CORS origin
/// predicate. Returns the last known tailnet state immediately and kicks off a
/// background refresh when stale.
fn cached_tailnet() -> crate::remote::OnTheTailnet {
    let (tailnet, stale) = read_tailnet_cache();
    if stale {
        spawn_tailnet_refresh();
    }
    tailnet
}

/// Whether the page a caller says it is acting for was served by this machine.
///
/// An origin is `scheme://host[:port]` and nothing more — no userinfo, no path
/// — so with the scheme off, what remains is the shape `Host` carries and is
/// judged by exactly the same parser, down to the obfuscated-address handling.
/// Anything that is not that shape is refused, which is also how the literal
/// `null` a sandboxed frame or a `data:` URL sends is answered: it has no `://`
/// to split on, and an origin that names no place is not this machine.
pub fn origin_is_local(origin: &str) -> bool {
    match origin.split_once("://") {
        Some((_scheme, authority)) => host_is_local(authority),
        None => false,
    }
}

async fn origin_is_local_async(origin: &str) -> bool {
    match origin.split_once("://") {
        Some((_scheme, authority)) => host_is_local_async(authority).await,
        None => false,
    }
}

/// Whether an address belongs to this machine or to the network it sits on.
fn address_is_local(address: IpAddr) -> bool {
    // A four-part address written inside a six-part one is the same address,
    // and only the folded form answers the four-part questions correctly.
    let address = match address {
        IpAddr::V6(six) => six.to_canonical(),
        other => other,
    };
    match address {
        IpAddr::V4(four) => four.is_loopback() || four.is_private() || four.is_link_local(),
        IpAddr::V6(six) => {
            six.is_loopback() || six.is_unique_local() || six.is_unicast_link_local()
        }
    }
}

/// Turns away anything that is not talking to this machine, before it is served.
///
/// Applied across `/api` by default in `app.rs` (and kept directly on
/// `terminal::routes::router` as defense in depth) so DNS rebinding and
/// cross-origin pages cannot reach agent commands, file writes, git actions,
/// settings, or terminal shells.
///
/// A missing `Host` is a refusal too. Every browser sends one and HTTP/1.1
/// requires it, so its absence means the caller is not the kind of client this
/// route is for. A missing `Origin` is not: most callers that belong here send
/// none, and only a stated one is checked against the allowlist.
pub async fn require_local_host(request: Request<Body>, next: Next) -> Response {
    let claimed = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();

    if !host_is_local_async(claimed).await {
        tracing::warn!(
            host = %claimed,
            "Rejected API request with an unrecognized Host header"
        );
        return (
            StatusCode::FORBIDDEN,
            "Access is only allowed from this machine.",
        )
            .into_response();
    }

    // A `Host` this machine answers to says where the request went, not who
    // sent it, and a page on someone else's site can write a good one. Where
    // the browser has said which page is asking, that has to be one of our
    // names too — including on the handshake, which CORS never reaches.
    if let Some(stated) = request.headers().get(header::ORIGIN) {
        // A header that is not even text names nothing, so it is refused with
        // the rest rather than skipped.
        let stated = stated.to_str().unwrap_or_default();
        if !origin_is_local_async(stated).await {
            tracing::warn!(
                origin = %stated,
                "Refused an API request made on behalf of a page this machine did not serve"
            );
            return (
                StatusCode::FORBIDDEN,
                "Requests must come from this app's origin.",
            )
                .into_response();
        }
    }

    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_names_and_addresses_this_machine_answers_to() {
        for host in [
            "localhost",
            "localhost:3008",
            "[::1]:3008",
            "[::1]",
            "127.0.0.1:3008",
            "nobara.local",
            "nobara.local.",
            "nobara.local:3008",
            "NOBARA.LOCAL:3008",
            "192.168.1.5:3008",
            "10.0.0.7",
            "172.16.4.2:3008",
            "169.254.1.1",
            "::ffff:192.168.1.5",
            "[::ffff:192.168.1.5]:3008",
            "[fe80::1]:3008",
            "[fd00::1]:3008",
        ] {
            assert!(host_is_local(host), "should have accepted {host}");
        }
    }

    #[test]
    fn refuses_a_name_someone_else_controls() {
        for host in [
            // The rebinding case the whole module exists for: the attacker owns
            // this name and can point it at this machine, but they can never make
            // the browser claim a name we answer to.
            "rebind.evil.com",
            "rebind.evil.com:3008",
            "evil.com",
            "localhost.evil.com",
            "nobara.local.evil.com",
            // A public address is not this network.
            "8.8.8.8",
            "93.184.216.34:3008",
            "[2606:4700:4700::1111]:3008",
            // What this server binds is not a way to reach it.
            "0.0.0.0:3008",
        ] {
            assert!(!host_is_local(host), "should have refused {host}");
        }
    }

    /// A daemon reporting this machine the way a real one does.
    fn this_machine() -> crate::remote::OnTheTailnet {
        crate::remote::OnTheTailnet {
            name: Some("nobara.tail58b026.ts.net".to_string()),
            addresses: vec!["100.70.11.94".to_string(), "fd7a:115c:a1e0::1701:b5e".to_string()],
        }
    }

    #[test]
    fn accepts_the_name_and_addresses_this_machine_has_on_the_tailnet() {
        // What a phone away from the house states, having come in over
        // Tailscale: without these the push endpoints are refused and a closed
        // app is never notified.
        for host in [
            "nobara.tail58b026.ts.net",
            "nobara.tail58b026.ts.net.",
            "nobara.tail58b026.ts.net:3008",
            "NOBARA.TAIL58B026.TS.NET",
            "100.70.11.94",
            "100.70.11.94:3008",
            "[fd7a:115c:a1e0::1701:b5e]:3008",
        ] {
            assert!(answers_to(host, &this_machine(), None), "should have accepted {host}");
        }
    }

    #[test]
    fn accepts_the_short_name_this_machine_has_on_the_tailnet() {
        // Tailscale numbers a second machine of the same name.
        let numbered = crate::remote::OnTheTailnet { name: Some("board-1.tail58b026.ts.net".into()), addresses: Vec::new() };
        assert!(answers_to("board-1:3008", &numbered, None));
        assert!(!answers_to("board-2:3008", &numbered, None));
        assert!(!answers_to("board-1.evil.com", &numbered, None));
    }

    #[test]
    fn accepts_this_machines_name_under_a_routers_domain() {
        let own = ["board".to_string(), "board.example.com".to_string()];
        for name in ["board", "board.lan", "board.home", "board.home.arpa", "board.internal", "board.localdomain", "board.example.com"] {
            assert!(is_own_name(name, &own), "should have accepted {name}");
        }
        for name in ["other.lan", "lan", "boardlan", "evil.board.lan", "board.lan.evil.com", "board.com", "board.evil.com"] {
            assert!(!is_own_name(name, &own), "should have refused {name}");
        }
    }

    #[test]
    fn accepts_the_address_the_app_shows() {
        // Whatever the network handed out, private or not.
        if let Some(address) = crate::reachable::on_this_network() {
            assert!(crate::reachable::is_own(address));
            assert!(host_is_local(&format!("{address}:3008")));
        }
        assert!(!crate::reachable::is_own("203.0.113.1".parse().unwrap()));
    }

    #[test]
    fn refuses_a_tailnet_that_is_not_this_one() {
        for host in [
            // Every tailnet in the world is under this suffix. Allowing the
            // suffix would admit a name its owner points wherever they like.
            "nobara.tail99z999.ts.net",
            "evil.tail58b026.ts.net",
            "nobara.tail58b026.ts.net.evil.com",
            "ts.net",
            // The carrier-grade range belongs to every other tailnet too, so
            // only the addresses this machine was handed are admitted.
            "100.70.11.95",
            "100.64.0.1:3008",
        ] {
            assert!(!answers_to(host, &this_machine(), None), "should have refused {host}");
        }
    }

    #[test]
    fn refuses_a_tailnet_name_when_this_machine_is_on_no_tailnet() {
        // Tailscale not installed, stopped, or signed out: the name is nobody's
        // here, and the rest of the allowlist still stands.
        let nowhere = crate::remote::OnTheTailnet::default();
        assert!(!answers_to("nobara.tail58b026.ts.net", &nowhere, None));
        assert!(!answers_to("100.70.11.94", &nowhere, None));
        assert!(answers_to("nobara.local", &nowhere, None), "the LAN rule is untouched");
        assert!(answers_to("127.0.0.1:3008", &nowhere, None), "loopback is untouched");
    }

    #[test]
    fn accepts_the_exact_configured_published_url_host_and_refuses_others() {
        let nowhere = crate::remote::OnTheTailnet::default();
        let published = published_host_from("https://board.example.com:8443/atelier");
        assert_eq!(published.as_deref(), Some("board.example.com"));

        for host in [
            "board.example.com",
            "BOARD.EXAMPLE.COM:443",
            "board.example.com.",
        ] {
            assert!(
                answers_to(host, &nowhere, published.as_deref()),
                "configured ATELIER_PUBLIC_URL host must be accepted: {host}"
            );
        }
        for host in [
            "other.example.com",
            "sub.board.example.com",
            "board.example.com.evil.com",
        ] {
            assert!(
                !answers_to(host, &nowhere, published.as_deref()),
                "other public hosts must still be refused: {host}"
            );
        }

        let published_v4 = published_host_from("https://203.0.113.5:8443");
        assert_eq!(published_v4.as_deref(), Some("203.0.113.5"));
        assert!(answers_to("203.0.113.5", &nowhere, published_v4.as_deref()));
        assert!(answers_to("203.0.113.5:8443", &nowhere, published_v4.as_deref()));
        assert!(!answers_to("203.0.113.6", &nowhere, published_v4.as_deref()));

        let published_v6 = published_host_from("https://[2001:db8::1]:8443/app");
        assert_eq!(published_v6.as_deref(), Some("2001:db8::1"));
        assert!(answers_to("[2001:db8::1]:8443", &nowhere, published_v6.as_deref()));
        assert!(answers_to("[2001:db8:0:0::1]:8443", &nowhere, published_v6.as_deref()));
        assert!(!answers_to("[2001:db8::2]:8443", &nowhere, published_v6.as_deref()));
    }

    #[test]
    fn refuses_an_address_dressed_up_to_look_like_a_name() {
        // Every one of these is 127.0.0.1 to some resolver somewhere. None of
        // them is an address to `parse`, so each falls through to the name
        // branch and matches nothing there.
        for host in [
            "2130706433",
            "2130706433:3008",
            "0x7f000001",
            "0x7f.0x0.0x0.0x1",
            "017700000001",
            "0177.0.0.01",
            "127.0.0.01",
        ] {
            assert!(!host_is_local(host), "should have refused {host}");
        }
    }

    #[test]
    fn refuses_a_host_wearing_two_names_at_once() {
        for host in [
            "nobara.local:3008@evil.com",
            "localhost@evil.com",
            "evil.com@nobara.local",
            "nobara.local/../evil.com",
            "nobara.local\nHost: evil.com",
            "nobara.local evil.com",
            "",
            ":3008",
            "nobara.local:notaport",
            "[::1",
            "[::1]x",
            "[::1]:notaport",
        ] {
            assert!(!host_is_local(host), "should have refused {host:?}");
        }
    }

    #[test]
    fn a_trailing_dot_does_not_change_where_a_name_points() {
        assert_eq!(host_is_local("nobara.local"), host_is_local("nobara.local."));
        assert_eq!(host_is_local("evil.com"), host_is_local("evil.com."));
        // And it cannot be used to dodge the suffix test the other way.
        assert!(!host_is_local("evil.com.local.evil.com"));
    }

    #[tokio::test]
    async fn the_guard_turns_a_foreign_caller_away_before_the_route_runs() {
        use axum::{routing::get, Router};
        use tower::ServiceExt;

        // Stands in for a terminal route. If the guard lets this run, a page on
        // someone else's site just reached a shell.
        let app = Router::new()
            .route("/probe", get(|| async { "a shell would be here" }))
            .layer(axum::middleware::from_fn(require_local_host));

        let ask = |host: Option<&str>| {
            let mut request = Request::builder().uri("/probe");
            if let Some(host) = host {
                request = request.header(header::HOST, host);
            }
            app.clone().oneshot(request.body(Body::empty()).unwrap())
        };

        assert_eq!(
            ask(Some("rebind.evil.com:3008")).await.unwrap().status(),
            StatusCode::FORBIDDEN,
            "the rebinding case has to be refused before the route runs"
        );
        assert_eq!(
            ask(None).await.unwrap().status(),
            StatusCode::FORBIDDEN,
            "no stated host is not a caller this route is for"
        );
        assert_eq!(
            ask(Some("localhost:3008")).await.unwrap().status(),
            StatusCode::OK
        );
        assert_eq!(
            ask(Some("nobara.local:3008")).await.unwrap().status(),
            StatusCode::OK,
            "the phone on the network is the case this whole feature is for"
        );
    }

    #[tokio::test]
    async fn a_stated_origin_has_to_be_local_too() {
        use axum::{routing::get, Router};
        use tower::ServiceExt;

        let app = Router::new()
            .route("/probe", get(|| async { "a shell would be here" }))
            .layer(axum::middleware::from_fn(require_local_host));

        let ask = |origin: Option<&str>| {
            let mut request = Request::builder()
                .uri("/probe")
                .header(header::HOST, "nobara.local:3008");
            if let Some(origin) = origin {
                request = request.header(header::ORIGIN, origin);
            }
            app.clone().oneshot(request.body(Body::empty()).unwrap())
        };

        assert_eq!(
            ask(Some("https://evil.example.com")).await.unwrap().status(),
            StatusCode::FORBIDDEN,
            "a page on someone else's site cannot borrow the browser's good Host"
        );
        assert_eq!(
            ask(Some("null")).await.unwrap().status(),
            StatusCode::FORBIDDEN,
            "an opaque origin names no place we answer to"
        );
        assert_eq!(
            ask(Some("http://nobara.local:3008")).await.unwrap().status(),
            StatusCode::OK,
            "the app's own page is the case this route is for"
        );
        assert_eq!(
            ask(None).await.unwrap().status(),
            StatusCode::OK,
            "curl and a navigation send no Origin and are unchanged"
        );
    }

    #[test]
    fn this_machine_answers_to_its_own_hostname() {
        // Read from the operating system rather than written down, so the test
        // proves the lookup works on whatever box it runs on.
        let Some(own) = own_names().first().cloned() else {
            return;
        };
        assert!(host_is_local(&own), "should have accepted its own {own}");
        assert!(host_is_local(&format!("{own}:3008")));
    }
}

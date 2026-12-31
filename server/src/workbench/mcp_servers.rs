//! MCP servers per account and per project, read from and written into the
//! files the providers themselves read.
//!
//! What a provider prints about its servers is slow or meant for people, so an
//! adapter reads the files directly and writes them the way a settings write
//! does: the whole document parsed, one entry changed, a backup kept, the file
//! replaced atomically.

use portable_pty::{native_pty_system, PtySize};
use serde::Serialize;
use serde_json::{Map, Value};
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use crate::provider_cli::mcp::{check_id, filled, McpPlace, McpSignIn, Server, SignInCommand};
use crate::provider_cli::{self, CliAdapter, Run, Site};

/// How long a login is watched for the address it prints before the browser
/// is answered. The flow itself keeps running after that. Long enough that a
/// command failing while it starts is reported as a failure; short enough that
/// a command opening the browser itself, printing no address, is not a long wait.
const URL_WITHIN: Duration = Duration::from_secs(8);

/// A server one of this provider's OTHER accounts defines.
///
/// Each account keeps its own servers, and a chat loads only those of its own
/// account, so a server added on one is not there on the next. The panel names
/// them, and offers to add one where it is wanted.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Elsewhere {
    /// The account it is defined on.
    pub account: String,
    /// That account's name, as the picker shows it.
    pub account_name: String,
    pub server: Server,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub servers: Vec<Server>,
    /// Where a server can be added here.
    pub places: &'static [McpPlace],
    /// Servers the other accounts of this provider define, which this account's
    /// agents do not load. Empty for a project scope, where the account is not
    /// what decides.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elsewhere: Vec<Elsewhere>,
}

/// What a login, or a logout with a command, answered with once it was under
/// way.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    pub started: bool,
    /// The page to finish signing in on: of a command, the first `https://`
    /// address it printed, when it printed one in time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The page gives a code, which `mcp.login.code` takes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub asks_for_code: bool,
}

/// Gives a server the catalogue's name, line and icon, when the catalogue has
/// a record of what starts it.
fn named(mut server: Server) -> Server {
    let args = server.args.clone().unwrap_or_default();
    if let Some(entry) = super::mcp_catalogue::identify(server.command.as_deref(), &args, server.url.as_deref()) {
        server.title = Some(entry.title.clone());
        if !entry.description.is_empty() {
            server.description = Some(entry.description.clone());
        }
        server.icon = entry.icon.clone();
        server.repository = entry.repository.clone();
    }
    server
}

/// Every server a chat there loads.
pub fn list(cli: &dyn CliAdapter, site: &Site) -> Result<Listing, String> {
    let mcp = cli.mcp().or_refuse()?;
    Ok(Listing {
        servers: mcp.list(site)?.into_iter().map(named).collect(),
        places: mcp.places(site.project().is_some()),
        elsewhere: Vec::new(),
    })
}

/// The servers someone added there, without those that come with a plugin or
/// a sign-in.
pub fn defined(cli: &dyn CliAdapter, site: &Site) -> Result<Vec<Server>, String> {
    Ok(cli.mcp().or_refuse()?.defined(site)?.into_iter().map(named).collect())
}

/// Puts one server into the file `source` names, and answers the list as it
/// now reads.
pub fn add(cli: &dyn CliAdapter, site: &Site, source: &str, id: &str, config: &Map<String, Value>) -> Result<Listing, String> {
    let mcp = cli.mcp().or_refuse()?;
    check_id(id)?;
    if !filled(config.get("command")) && !filled(config.get("url")) {
        return Err("a server needs a command to run or a url to reach".into());
    }
    mcp.add(site, source, id, config)?;
    list(cli, site)
}

pub fn remove(cli: &dyn CliAdapter, site: &Site, source: &str, id: &str) -> Result<Listing, String> {
    cli.mcp().or_refuse()?.remove(site, source, id)?;
    list(cli, site)
}

pub fn set_enabled(cli: &dyn CliAdapter, site: &Site, source: &str, id: &str, enabled: bool) -> Result<Listing, String> {
    cli.mcp().or_refuse()?.switch(site, source, id, enabled)?;
    list(cli, site)
}

/// Starts the provider's own sign-in (or sign-out) for a server, and answers
/// as soon as it has printed the page to open or `URL_WITHIN` has passed. The
/// command keeps running on its own: the user finishes in the browser, which
/// calls back to the command and not to this server.
pub async fn login(cli: &'static dyn CliAdapter, site: &Site, id: &str, out: bool) -> Result<Started, String> {
    login_tracked(cli, command_of(cli)?, site, id, out).await.map(|(started, _)| started)
}

fn command_of(cli: &dyn CliAdapter) -> Result<&'static dyn SignInCommand, String> {
    match cli.mcp().and(|mcp| mcp.sign_in()).or_refuse()? {
        McpSignIn::Command(command) => Ok(*command),
        McpSignIn::Code(_) => Err(format!("{} has no command to sign in to an MCP server.", cli.about().cli_name)),
    }
}

// A URL starts authorization. The terminal process confirms success later.
type Login = (Started, tokio::sync::oneshot::Receiver<()>);

pub(super) async fn login_tracked(
    cli: &'static dyn CliAdapter,
    sign_in: &dyn SignInCommand,
    site: &Site,
    id: &str,
    out: bool,
) -> Result<Login, String> {
    login_program(&provider_cli::program(cli)?, cli, sign_in, site, id, out).await
}

/// Signs in with `program`. A server that another entry also starts may exist
/// to the provider under one name only, so each name it goes by is tried until
/// one is known.
async fn login_program(
    program: &Path,
    cli: &'static dyn CliAdapter,
    sign_in: &dyn SignInCommand,
    site: &Site,
    id: &str,
    out: bool,
) -> Result<Login, String> {
    let mut refused = None;
    for name in sign_in.names(site, id)? {
        match login_once(program, cli, sign_in, site, &name, out).await {
            Err(why) if sign_in.unknown(&why) => {
                refused.get_or_insert(why);
            }
            answer => return answer,
        }
    }
    Err(sign_in.refused(site, id, refused.unwrap_or_default()))
}

/// `login` with a stand-in program.
#[cfg(test)]
pub(crate) async fn login_with(program: &Path, cli: &'static dyn CliAdapter, site: &Site, id: &str, out: bool) -> Result<Started, String> {
    login_program(program, cli, command_of(cli)?, site, id, out).await.map(|(started, _)| started)
}

async fn login_once(
    program: &Path,
    cli: &'static dyn CliAdapter,
    sign_in: &dyn SignInCommand,
    site: &Site,
    id: &str,
    out: bool,
) -> Result<Login, String> {
    let verb = sign_in.verb(out);
    let command_name = format!("{} {}", cli.about().program.as_ref().map_or(cli.about().cli_name, |program| program.name), verb.join(" "));
    // On a terminal of its own: a command may refuse to sign in without one,
    // so that it can ask for a pasted redirect address if the browser cannot
    // call back.
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 40,
            cols: 400,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| format!("{command_name} could not open a terminal: {error}"))?;
    let mut run = Run::of(cli, program);
    run.args(sign_in.approving(site, id)).args(verb.iter().copied().chain([id])).env("NO_COLOR", "1").env("TERM", "xterm-256color");
    let mut command = run.on(&site.account).await?.in_a_terminal(crate::launch::Purpose::Agent);
    command.cwd(site.run_in());
    let mut child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| format!("{command_name} could not start: {error}"))?;
    drop(pair.slave);
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| format!("{command_name} could not be loaded: {error}"))?;
    let writer = pair.master.take_writer().ok();
    let (success, completed) = tokio::sync::oneshot::channel();
    let (said_send, mut heard) = tokio::sync::mpsc::unbounded_channel::<Heard>();
    // A thread of its own rather than a blocking task: it lasts as long as the
    // sign-in, and the runtime waits for its blocking tasks before it stops.
    std::thread::spawn(move || {
        // The terminal stays open until the command ends, however long the
        // browser takes: closing it would send the command a hangup, and its input
        // stays open so a prompt for a pasted address waits rather than ends.
        let _terminal = (pair.master, writer);
        let mut pending = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => pending.extend_from_slice(&chunk[..n]),
            }
            while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                // Nobody listening once the answer is given; the terminal is
                // still read so the command never blocks on a full one.
                let _ = said_send.send(Heard::Line(String::from_utf8_lossy(&line).into_owned()));
            }
        }
        if !pending.is_empty() {
            let _ = said_send.send(Heard::Line(String::from_utf8_lossy(&pending).into_owned()));
        }
        let status = child.wait().ok();
        if status.as_ref().is_some_and(|status| status.success()) {
            let _ = success.send(());
        }
        let _ = said_send.send(Heard::Ended(status));
    });
    let deadline = tokio::time::Instant::now() + URL_WITHIN;
    let mut said = Vec::new();
    let mut url = None;
    loop {
        tokio::select! {
            heard = heard.recv() => match heard {
                Some(Heard::Line(line)) => {
                    for line in super::signin::plain(&line).lines() {
                        if url.is_none() {
                            url = first_url(line);
                        }
                        said.push(line.to_string());
                    }
                    if url.is_some() {
                        break;
                    }
                }
                // The output closing is not the answer: the exit status is.
                Some(Heard::Ended(status)) => {
                    if let Some(status) = status {
                        if !status.success() {
                            // An unknown name is said first, with the known ones after it.
                            let last = said
                                .iter()
                                .find(|line| sign_in.unknown(line))
                                .or_else(|| said.iter().rev().find(|line| !line.trim().is_empty()));
                            return Err(match last {
                                Some(line) => format!("{command_name} failed: {}", line.trim()),
                                None => format!("{command_name} failed with exit code {}", status.exit_code()),
                            });
                        }
                    }
                    break;
                }
                None => break,
            },
            _ = tokio::time::sleep_until(deadline) => break,
        }
    }
    Ok((Started { started: true, url, asks_for_code: false }, completed))
}

/// What the terminal a login runs on hands back: a line it printed, or the
/// command's end with its exit status.
enum Heard {
    Line(String),
    Ended(Option<portable_pty::ExitStatus>),
}

fn first_url(line: &str) -> Option<String> {
    let start = line.find("https://")?;
    let rest = &line[start..];
    let end = rest
        .find(|c: char| {
            c.is_whitespace() || c.is_control() || c == '"' || c == '\'' || c == '>' || c == ')'
        })
        .unwrap_or(rest.len());
    let url = rest[..end].trim_end_matches(['.', ',']);
    (url.len() > "https://".len()).then(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_cli::mcp::{Action, Auth};
    use serde_json::json;

    #[test]
    fn native_workbench_services_mcp_wire_shapes_and_url_reading() {
        let place = McpPlace { source: "project", label: "Project" };
        let listing = Listing {
            servers: vec![Server {
                id: "a".into(),
                name: "a".into(),
                source: place.source,
                from: place.label.into(),
                actions: vec![Action::Switch, Action::SignIn],
                via: None,
                path: "/p/.mcp.json".into(),
                enabled: true,
                approval: Some("pending"),
                transport: "http".into(),
                command: None,
                args: None,
                url: Some("https://a".into()),
                env: None,
                headers: None,
                auth: Some(Auth::Expired),
                config: json!({"type": "http", "url": "https://a"}),
                title: None,
                description: None,
                icon: None,
                plugin: None,
                repository: None,
                duplicate_of: None,
                not_loaded: None,
            }],
            places: &[McpPlace { source: "project", label: "Project" }],
            // Empty, and the shape below says so: an account with nothing to
            // report elsewhere sends no `elsewhere` key at all.
            elsewhere: Vec::new(),
        };
        assert_eq!(
            serde_json::to_value(&listing).unwrap(),
            json!({"servers": [{"id": "a", "name": "a", "source": "project", "from": "Project", "actions": ["switch", "signIn"], "path": "/p/.mcp.json", "enabled": true, "approval": "pending", "transport": "http", "url": "https://a", "auth": "expired", "config": {"type": "http", "url": "https://a"}}], "places": [{"source": "project", "label": "Project"}]})
        );
        assert_eq!(
            serde_json::to_value(Auth::SignedIn).unwrap(),
            json!("signedIn")
        );
        assert_eq!(
            serde_json::to_value(Auth::NotSignedIn).unwrap(),
            json!("notSignedIn")
        );
        assert_eq!(
            serde_json::to_value(Started {
                started: true,
                url: None,
                asks_for_code: false,
            })
            .unwrap(),
            json!({"started": true})
        );
        assert_eq!(
            first_url("Open this: https://auth.example.com/authorize?x=1&y=2 and wait."),
            Some("https://auth.example.com/authorize?x=1&y=2".into())
        );
        assert_eq!(
            first_url("\u{1b}[1mhttps://a.b/c\u{1b}[0m"),
            Some("https://a.b/c".into())
        );
        assert_eq!(first_url("nothing here"), None);
        assert_eq!(first_url("https://"), None);
    }
}

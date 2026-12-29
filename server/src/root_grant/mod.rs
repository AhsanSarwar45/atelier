//! Root access for a chat (`atelier sudo`).
//!
//! An agent fixing the user's computer used to stop at every `sudo` and wait
//! for the user to come and type a password. Now it asks once for a grant
//! that lists the packages, services and files it needs, and for how long.
//! The user approves that grant in the chat with a passkey, from the computer
//! or a phone. A root helper (`root_helper.rs`) then does what the grant lists, and
//! only that, until the grant ends; logs every action, allowed or refused;
//! and can undo the grant's changes.
//!
//! Full access to any command is a separate choice. It cannot be rolled back:
//! the root helper takes no snapshot.

pub mod elevate;
pub mod grant;
pub mod root_helper;
pub mod passkey;
pub mod password;
pub mod setup;
pub mod system;

use std::{
    io::{BufRead as _, BufReader, Read as _, Write as _},
    os::unix::net::UnixStream,
    path::PathBuf,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

/// Where the root helper listens: `ATELIER_SUDO_SOCKET`, else where setup put it.
pub fn socket() -> PathBuf {
    std::env::var_os("ATELIER_SUDO_SOCKET").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(root_helper::SOCKET))
}

/// How long the root helper has to answer a request that changes nothing on
/// the machine. It answers those at once; one that takes longer is stuck.
const ANSWER_WAIT: Duration = Duration::from_secs(30);

/// How long `op` may take: a request that runs something on the machine
/// (a package transaction, a command) takes as long as that does, and the
/// root helper stops each one after an hour.
fn answer_wait(op: &str) -> Option<Duration> {
    match op {
        "package" | "service" | "write" | "run" | "undo" => None,
        _ => Some(ANSWER_WAIT),
    }
}

/// Ask the root helper one thing and read its answer.
pub fn call(request: Value) -> Result<Value, String> {
    let wait = answer_wait(request["op"].as_str().unwrap_or(""));
    call_within(request, wait)
}

/// Ask the root helper one thing, and give up if it has not answered within `wait`.
pub fn call_within(request: Value, wait: Option<Duration>) -> Result<Value, String> {
    let at = socket();
    let mut stream = UnixStream::connect(&at).map_err(|e| {
        format!("root access is not set up here ({}: {e}). The user enables it in Settings > Access > Root access.", at.display())
    })?;
    stream.set_read_timeout(wait).map_err(|e| e.to_string())?;
    stream.set_write_timeout(Some(ANSWER_WAIT)).map_err(|e| e.to_string())?;
    writeln!(stream, "{request}").map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).map_err(|e| match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => format!(
            "the root helper did not answer in {}s. Check it with `systemctl status atelier-sudo`.",
            wait.map(|w| w.as_secs()).unwrap_or_default()
        ),
        _ => e.to_string(),
    })?;
    let reply: Value = serde_json::from_str(&line).map_err(|_| "the root helper gave no answer".to_string())?;
    if reply["ok"] == true {
        Ok(reply)
    } else {
        Err(reply["error"].as_str().unwrap_or("the root helper refused").to_string())
    }
}

/// The card the chat draws for a grant.
pub fn card(id: &str) -> String {
    format!("```atelier-widget\n{}\n```\n", json!({ "type": "root-grant", "id": id }))
}

fn stdin_text() -> Result<String, String> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())?;
    Ok(text)
}

fn stdin_json() -> Result<Value, String> {
    let text = stdin_text()?;
    serde_json::from_str(&text).map_err(|e| format!("stdin is not JSON: {e}"))
}

fn id_at(args: &[String], index: usize) -> Result<&str, String> {
    args.get(index).map(String::as_str).filter(|s| !s.starts_with('-')).ok_or_else(|| "name a grant: atelier sudo list shows them".to_string())
}

fn print_output(reply: &Value) {
    if let Some(out) = reply["output"].as_str().filter(|s| !s.is_empty()) {
        print!("{out}");
        if !out.ends_with('\n') {
            println!();
        }
    }
}

/// The installed root helper's version, from its `keys` answer. Versions
/// before the field existed count as 1.
fn installed_helper_version() -> Result<u32, String> {
    Ok(call(json!({ "op": "keys" }))?["helper"].as_u64().unwrap_or(1) as u32)
}

/// Refuses a request an out-of-date root helper would get wrong. An older
/// root helper drops the commands a listed grant names without saying so,
/// and takes a system snapshot for a grant for any command. Other requests
/// go ahead with a warning.
fn require_current_helper(request: &Value) -> Result<(), String> {
    let installed = installed_helper_version()?;
    if installed >= root_helper::ROOT_HELPER_VERSION {
        return Ok(());
    }
    let names_commands = request["commands"].as_array().is_some_and(|c| !c.is_empty());
    let any_command = request["scope"] == "anything";
    let message = format!(
        "the installed root helper is out of date (version {installed}, this Atelier needs {}). \
         Ask the user to click Update in Settings > Access > Root access, then ask again.",
        root_helper::ROOT_HELPER_VERSION
    );
    if names_commands || any_command {
        return Err(message);
    }
    eprintln!("warning: {message}");
    Ok(())
}

/// `atelier sudo …`, with the words after `sudo`.
pub fn cli(args: &[String]) -> Result<i32, String> {
    let json_out = args.iter().any(|a| a == "--json");
    let verb = args.first().map(String::as_str).unwrap_or("");
    match verb {
        // Runs the root helper (the systemd service, `setup::SERVE`). The
        // second name is the subcommand older versions wrote into the unit.
        "serve" | "helper" => { // the root helper
            let config = root_helper::Config::from_args(&args[1..])?;
            root_helper::serve(config)?;
            Ok(0)
        }
        "disable" => setup::disable(args.iter().any(|a| a == "--yes")),
        "setup" => setup::run(args.iter().any(|a| a == "--yes"), args.iter().any(|a| a == "--json")),
        "request" => {
            let mut request = stdin_json()?;
            request["op"] = json!("request");
            require_current_helper(&request)?;
            let reply = call(request)?;
            let id = reply["id"].as_str().unwrap_or_default();
            if json_out {
                println!("{}", json!({ "id": id, "challenge": reply["challenge"], "rollback": reply["rollback"] }));
            } else {
                print!("{}", card(id));
                println!("Asked the user for root access as grant {id}. Wait for the answer: atelier sudo wait {id}");
                if reply["rollback"] == "none" {
                    println!("Full access cannot be rolled back.");
                }
            }
            Ok(0)
        }
        "extend" => {
            let id = id_at(args, 1)?;
            let mut request = stdin_json()?;
            request["op"] = json!("extend");
            request["id"] = json!(id);
            require_current_helper(&request)?;
            let reply = call(request)?;
            if json_out {
                println!("{}", json!({ "id": id, "challenge": reply["challenge"] }));
            } else {
                print!("{}", card(id));
                println!("Asked the user for the added items. Wait for the answer: atelier sudo wait {id}");
            }
            Ok(0)
        }
        "wait" => {
            let id = id_at(args, 1)?;
            let limit = args.iter().position(|a| a == "--timeout")
                .and_then(|i| args.get(i + 1)).and_then(|s| s.parse::<u64>().ok()).unwrap_or(30 * 60);
            let started = Instant::now();
            loop {
                // Each read gets only the time left, so a root helper that
                // does not answer cannot hold the wait past its limit.
                let left = Duration::from_secs(limit).saturating_sub(started.elapsed()).clamp(Duration::from_secs(1), ANSWER_WAIT);
                let grant = call_within(json!({ "op": "status", "id": id }), Some(left))?["grant"].clone();
                let state = grant["state"].as_str().unwrap_or("");
                let waiting = state == "waiting" || (state == "approved" && !grant["added"].is_null());
                if !waiting {
                    println!("{state}");
                    if state == "approved" {
                        println!("Ends {}", grant["endsAt"].as_str().unwrap_or("when revoked"));
                    }
                    return Ok(if state == "approved" { 0 } else { 1 });
                }
                if started.elapsed() > Duration::from_secs(limit) {
                    println!("still waiting for the user");
                    return Ok(1);
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        }
        "status" => {
            let id = id_at(args, 1)?;
            let grant = &call(json!({ "op": "status", "id": id }))?["grant"];
            println!("{}", serde_json::to_string_pretty(grant).unwrap_or_default());
            Ok(0)
        }
        "list" => {
            let grants = &call(json!({ "op": "list" }))?["grants"];
            println!("{}", serde_json::to_string_pretty(grants).unwrap_or_default());
            Ok(0)
        }
        "approve" => {
            let id = id_at(args, 1)?;
            // `--challenge C`: approved with the password window, as root, for
            // the grant exactly as it was shown. Otherwise a passkey assertion
            // comes on stdin.
            let request = match args.iter().position(|a| a == "--challenge") {
                Some(at) => {
                    let challenge = args.get(at + 1).ok_or("usage: atelier sudo approve ID --challenge CHALLENGE")?;
                    json!({ "op": "approve", "id": id, "challenge": challenge })
                }
                None => json!({ "op": "approve", "id": id, "assertion": stdin_json()? }),
            };
            call(request)?;
            println!("Approved grant {id}.");
            Ok(0)
        }
        "deny" | "revoke" | "undo" => {
            let id = id_at(args, 1)?;
            call(json!({ "op": verb, "id": id }))?;
            println!("{} grant {id}.", match verb { "deny" => "Denied", "revoke" => "Revoked", _ => "Undid" });
            Ok(0)
        }
        "package" => {
            let action = args.get(1).map(String::as_str).unwrap_or("");
            if !["install", "reinstall", "remove"].contains(&action) {
                return Err("usage: atelier sudo package install|reinstall|remove ID PACKAGE...".into());
            }
            let id = id_at(args, 2)?;
            let names: Vec<&String> = args[3..].iter().collect();
            print_output(&call(json!({ "op": "package", "id": id, "verb": action, "names": names }))?);
            Ok(0)
        }
        "service" => {
            let (Some(id), Some(action), Some(name)) = (args.get(1), args.get(2), args.get(3)) else {
                return Err("usage: atelier sudo service ID ACTION NAME".into());
            };
            print_output(&call(json!({ "op": "service", "id": id, "action": action, "name": name }))?);
            Ok(0)
        }
        "write" => {
            let (Some(id), Some(path)) = (args.get(1), args.get(2)) else {
                return Err("usage: atelier sudo write ID PATH < content".into());
            };
            let content = stdin_text()?;
            call(json!({ "op": "write", "id": id, "path": path, "content": content }))?;
            println!("Wrote {path}.");
            Ok(0)
        }
        "run" => {
            let id = id_at(args, 1)?;
            let command: Vec<&String> = match args.iter().position(|a| a == "--") {
                Some(at) => args[at + 1..].iter().collect(),
                None => args[2..].iter().collect(),
            };
            print_output(&call(json!({ "op": "run", "id": id, "command": command }))?);
            Ok(0)
        }
        "log" => {
            let id = id_at(args, 1)?;
            for line in call(json!({ "op": "log", "id": id }))?["log"].as_array().cloned().unwrap_or_default() {
                println!("{line}");
            }
            Ok(0)
        }
        "enroll-code" => {
            let reply = call(json!({ "op": "enroll-code" }))?;
            if json_out {
                println!("{}", json!({ "code": reply["code"], "minutes": reply["minutes"] }));
            } else {
                println!("Setup code: {}", reply["code"].as_str().unwrap_or(""));
                println!("In Atelier, open Settings > Access > Root access, choose Use setup code and enter it. It expires in {} minutes.", reply["minutes"]);
            }
            Ok(0)
        }
        other => Err(format!("unknown command `atelier sudo {other}`")),
    }
}

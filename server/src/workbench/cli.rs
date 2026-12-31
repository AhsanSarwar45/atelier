//! CLI adapters for presentation and screen-check requests.
//!
//! The CLI sends uploads to the already-running Rust server so durable media
//! remains owned by that process. It contains no provider runtime or sidecar.

use base64::Engine;
use serde::Serialize;

#[derive(Serialize)]
struct UploadedRequest<'a> {
    args: &'a [String],
    stdin: String,
    files: std::collections::BTreeMap<String, String>,
    /// Only the app's E2E harness sets this. Ordinary tool calls are durable.
    ephemeral: bool,
}

fn uploaded_request<'a>(
    rest: &'a [String],
    stdin: String,
    upload_flags: &[&str],
) -> Result<UploadedRequest<'a>, String> {
    let mut files = std::collections::BTreeMap::new();
    for (at, word) in rest.iter().enumerate() {
        if !upload_flags.contains(&word.as_str()) {
            continue;
        }
        let path = rest
            .get(at + 1)
            .ok_or_else(|| format!("missing value for {word}"))?;
        let bytes = std::fs::read(path).map_err(|error| format!("{path}: {error}"))?;
        files.insert(
            path.clone(),
            base64::engine::general_purpose::STANDARD.encode(bytes),
        );
    }
    Ok(UploadedRequest {
        args: rest,
        stdin,
        files,
        ephemeral: std::env::var("ATELIER_PRESENTATION_EPHEMERAL").as_deref() == Ok("1"),
    })
}

fn presentation_request(rest: &[String], stdin: String) -> Result<UploadedRequest<'_>, String> {
    uploaded_request(rest, stdin, &["--file", "--input", "--before", "--after"])
}

fn screen_check_request(rest: &[String]) -> Result<UploadedRequest<'_>, String> {
    let mut request = uploaded_request(
        rest,
        String::new(),
        &[
            "--target",
            "--before",
            "--after",
            "--recipe",
            "--before-recipe",
            "--after-recipe",
        ],
    )?;
    for (at, word) in rest.iter().enumerate() {
        if !matches!(
            word.as_str(),
            "--recipe" | "--before-recipe" | "--after-recipe"
        ) {
            continue;
        }
        let path = rest
            .get(at + 1)
            .ok_or_else(|| format!("missing value for {word}"))?;
        let bytes = std::fs::read(path).map_err(|error| format!("{path}: {error}"))?;
        let recipe: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|error| format!("{path}: {error}"))?;
        let mut references = Vec::new();
        if let Some(state) = recipe
            .pointer("/auth/storage_state")
            .and_then(|value| value.as_str())
        {
            references.push(state.to_string());
        }
        references.extend(
            recipe["actions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|action| action["file"].as_str().map(str::to_string)),
        );
        let directory = std::path::Path::new(path)
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .canonicalize()
            .map_err(|error| format!("{path}: {error}"))?;
        for reference in references {
            let candidate = if std::path::Path::new(&reference).is_absolute() {
                std::path::PathBuf::from(&reference)
            } else {
                directory.join(&reference)
            };
            let canonical = candidate
                .canonicalize()
                .map_err(|error| format!("{reference}: {error}"))?;
            if !canonical.starts_with(&directory) {
                return Err(format!(
                    "{reference}: recipe files must stay beside the recipe"
                ));
            }
            let data =
                std::fs::read(&canonical).map_err(|error| format!("{reference}: {error}"))?;
            let key = if word == "--recipe" {
                reference
            } else {
                format!("{path}::{reference}")
            };
            request
                .files
                .insert(key, base64::engine::general_purpose::STANDARD.encode(data));
        }
    }
    Ok(request)
}

pub(crate) fn server_url(path: &str) -> String {
    let port = std::env::var("ATELIER_PORT")
        .or_else(|_| std::env::var("BEADS_WEB_PORT"))
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(crate::command_line::PORT);
    format!("http://127.0.0.1:{port}{path}")
}

/// The error of a command that got no answer from the app. An agent whose
/// commands run in a sandbox without network access can run it outside.
pub(crate) fn unreachable(error: reqwest::Error) -> String {
    let sandbox = if error.is_connect() { " If this command ran in a sandbox without network access, run it again outside the sandbox." } else { "" };
    format!("Could not reach Atelier: {error}.{sandbox}")
}

/// Only `present widget` without `--input` takes its JSON from stdin. Every
/// other form must not read it: an agent shell can hand over a stdin that
/// never closes, and reading it to the end would hang the call forever.
fn reads_stdin(rest: &[String]) -> bool {
    rest.first().map(String::as_str) == Some("widget") && !rest.iter().any(|word| word == "--input")
}

/// What the presenter adds under its block, for the agent that ran it.
pub const PRESENTED: &str = "Shown in the chat. Do not paste this block into your reply.\n";

pub async fn present(rest: &[String]) -> Result<i32, String> {
    use std::io::Read;
    let mut stdin = String::new();
    if reads_stdin(rest) {
        std::io::stdin()
            .read_to_string(&mut stdin)
            .map_err(|error| format!("stdin: {error}"))?;
    }
    let response = reqwest::Client::new()
        .post(server_url("/api/workbench/present"))
        .json(&presentation_request(rest, stdin)?)
        .send()
        .await
        .map_err(unreachable)?;
    let status = response.status();
    let value: serde_json::Value = response
        .json()
        .await
        .map_err(|error| format!("Invalid presentation response: {error}"))?;
    if !status.is_success() {
        return Err(value["error"]
            .as_str()
            .unwrap_or("Atelier refused the presentation")
            .to_string());
    }
    // The chat draws the block from this output, at this call. Said here,
    // where the agent reads it, because a paste it was told to make was the
    // step a quarter of presented widgets never got (bw-yh4nu).
    print!(
        "{}{PRESENTED}",
        value["output"]
            .as_str()
            .ok_or_else(|| "Atelier returned no presentation output".to_string())?
    );
    Ok(0)
}

/// `atelier tool chat read CHAT-ID [--message ITEM-ID]`: a whole chat, or one
/// item of it (a message, `tool:<id>`, …), printed from the running app — what an agent handed
/// `@chat:<id>` or `@chat:<id>#<item>` runs to read it (bw-mi3s.3). The
/// reference itself, `CHAT-ID#ITEM-ID`, reads the same as the flag.
pub async fn chat(rest: &[String]) -> Result<i32, String> {
    const USAGE: &str = "usage: atelier tool chat read CHAT-ID [--message ITEM-ID]";
    let words: Vec<&str> = rest.iter().map(String::as_str).collect();
    let (id, message) = match words.as_slice() {
        ["read", id] => crate::workbench::references::chat_parts(id),
        ["read", id, "--message", message] => (*id, Some(*message)),
        _ => return Err(USAGE.into()),
    };
    let mut query = vec![("session", id)];
    if let Some(message) = message {
        query.push(("message", message));
    }
    let response = reqwest::Client::new()
        .get(server_url("/api/workbench/chat-text"))
        .query(&query)
        .send()
        .await
        .map_err(unreachable)?;
    let status = response.status();
    let body = response.text().await.map_err(|error| format!("Invalid response: {error}"))?;
    if !status.is_success() {
        let reason = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|value| value["error"].as_str().map(str::to_string))
            .unwrap_or(body);
        return Err(reason);
    }
    print!("{body}");
    Ok(0)
}

const WORKER_USAGE: &str = "usage:
  atelier tool worker start --title TITLE [--brief FILE | --text TEXT] [--despite N --reason TEXT]
  atelier tool worker send ID [--urgent | --queue] [--message FILE | --text TEXT] [--despite N --reason TEXT]
                    the brief or message from stdin when no --brief, --message or --text is given
  atelier tool worker cancel ID [MESSAGE_ID]                             all your queued messages when no ID is given
  atelier tool worker list
  atelier tool worker read ID [--all]
  atelier tool worker stop ID
  atelier tool worker close ID

Workers run on the provider and account the user chose for this chat.
A message to a worker mid-turn goes in after its current tool call. --urgent
interrupts the turn now; --queue waits until the turn ends. cancel takes back
messages you queued.
stop ends the worker's turn without a message and keeps its process running.
close ends its process too, which frees its memory. Close each worker you are
done with; a message to a closed worker starts it again.
A brief that repeats a settled ledger entry is refused; --despite N --reason
sends it anyway and keeps the reason in entry #N's history.
After start or send, end your turn: Atelier tells you when the worker's turn
ends, and when it stops to wait for an answer.
";

/// The value after `flag` in `rest`.
fn flag<'a>(rest: &'a [String], flag: &str) -> Option<&'a str> {
    rest.iter().position(|word| word == flag).and_then(|at| rest.get(at + 1)).map(String::as_str)
}

/// `--despite N --reason TEXT`: send a brief repeating ledger entry N anyway.
fn despite(rest: &[String]) -> serde_json::Value {
    match flag(rest, "--despite") {
        Some(entry) => serde_json::json!({"entry": entry, "reason": flag(rest, "--reason").unwrap_or("")}),
        None => serde_json::Value::Null,
    }
}

/// Text from `--text`, the file after `file_flag`, or standard input.
fn worker_text(rest: &[String], file_flag: &str) -> Result<String, String> {
    if let Some(text) = flag(rest, "--text") {
        return Ok(text.to_string());
    }
    if let Some(path) = flag(rest, file_flag) {
        return std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"));
    }
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).map_err(|error| format!("stdin: {error}"))?;
    Ok(text)
}

/// How `send` delivers to a chat mid-turn: `(urgent, queue)`. Neither means
/// after its current tool call. Both together, and the old `--now`, are refused.
pub(crate) fn delivery_flags(rest: &[String]) -> Result<(bool, bool), String> {
    if rest.iter().any(|word| word == "--now") {
        return Err("--now is gone: use --urgent to interrupt the turn now".into());
    }
    let urgent = rest.iter().any(|word| word == "--urgent");
    let queue = rest.iter().any(|word| word == "--queue");
    if urgent && queue {
        return Err("choose one of --urgent and --queue, not both".into());
    }
    Ok((urgent, queue))
}

/// `atelier tool worker`: an orchestrator chat starting and steering its
/// worker chats (docs/designs/orchestrator-workers.md).
pub async fn worker(rest: &[String]) -> Result<i32, String> {
    let action = rest.first().map(String::as_str).unwrap_or("help");
    if matches!(action, "help" | "--help" | "-h") {
        print!("{WORKER_USAGE}");
        return Ok(0);
    }
    let session = std::env::var("ATELIER_CHAT_SESSION_ID")
        .map_err(|_| "atelier tool worker runs inside an Atelier chat (ATELIER_CHAT_SESSION_ID is not set)".to_string())?;
    // The chat ID follows the action; a switch such as --queue may come first.
    let plain: Vec<&String> = rest.iter().skip(1).filter(|word| !matches!(word.as_str(), "--queue" | "--urgent" | "--all")).collect();
    let id = || plain.first().filter(|word| !word.starts_with("--")).map(|word| word.to_string()).ok_or_else(|| WORKER_USAGE.to_string());
    let body = match action {
        "start" => serde_json::json!({
            "action": "start", "session": session,
            "title": flag(rest, "--title").ok_or_else(|| WORKER_USAGE.to_string())?,
            "text": worker_text(rest, "--brief")?, "despite": despite(rest),
        }),
        "send" => {
            let (urgent, queue) = delivery_flags(rest)?;
            serde_json::json!({
                "action": "send", "session": session, "worker": id()?,
                "text": worker_text(rest, "--message")?, "urgent": urgent, "queue": queue,
                "despite": despite(rest),
            })
        }
        "cancel" => serde_json::json!({
            "action": "cancel", "session": session, "worker": id()?,
            "message": plain.get(1).filter(|word| !word.starts_with("--")),
        }),
        "list" => serde_json::json!({"action": "list", "session": session}),
        "read" => serde_json::json!({"action": "read", "session": session, "worker": id()?, "all": rest.iter().any(|w| w == "--all")}),
        "stop" | "close" => serde_json::json!({"action": action, "session": session, "worker": id()?}),
        _ => return Err(WORKER_USAGE.to_string()),
    };
    let response = reqwest::Client::new()
        .post(server_url("/api/workbench/workers"))
        .json(&body)
        .send()
        .await
        .map_err(unreachable)?;
    let status = response.status();
    let value: serde_json::Value = response.json().await.map_err(|error| format!("Invalid response: {error}"))?;
    if !status.is_success() {
        return Err(value["error"].as_str().unwrap_or("Atelier refused the worker request").to_string());
    }
    match action {
        "start" => {
            println!(
                "Started worker {}. End your turn; Atelier tells you when its turn ends.",
                value["workerId"].as_str().unwrap_or_default()
            );
            if let Some(note) = value["note"].as_str() {
                println!("From the ledger: {note}");
            }
        }
        "send" => {
            let said = match value["delivery"].as_str() {
                Some("queued" | "stopped") => "Queued",
                Some("interrupted") => "Interrupted",
                Some("afterToolCall") => "Sent; the worker reads it after its current tool call",
                _ => "Sent",
            };
            println!("{said}. End your turn; Atelier tells you when the worker's turn ends.");
            if let Some(message) = value["messageId"].as_str() {
                println!("Message ID: {message}");
            }
            if let Some(note) = value["note"].as_str() {
                println!("{note}");
            }
        }
        "list" => {
            let workers = value["workers"].as_array().cloned().unwrap_or_default();
            if workers.is_empty() {
                println!("No workers yet.");
            }
            for worker in workers {
                println!(
                    "{}  {}  {}",
                    worker["id"].as_str().unwrap_or_default(),
                    worker["state"].as_str().unwrap_or_default(),
                    worker["title"].as_str().unwrap_or_default()
                );
            }
        }
        "read" => print!("{}", value["text"].as_str().unwrap_or_default()),
        "cancel" => println!("Cancelled {} queued message(s).", value["cancelled"].as_u64().unwrap_or(0)),
        _ => println!("Stopped."),
    }
    Ok(0)
}

pub async fn screen_check(rest: &[String]) -> Result<i32, String> {
    let response = reqwest::Client::new()
        .post(server_url("/api/workbench/screen-check"))
        .json(&screen_check_request(rest)?)
        .send()
        .await
        .map_err(unreachable)?;
    let status = response.status();
    let value: serde_json::Value = response
        .json()
        .await
        .map_err(|error| format!("Invalid screen-check response: {error}"))?;
    if !status.is_success() {
        return Err(value["error"]
            .as_str()
            .unwrap_or("Atelier refused the screen check")
            .to_string());
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&value["result"]).map_err(|error| error.to_string())?
    );
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::reads_stdin;

    #[test]
    fn the_send_flags_choose_how_a_message_is_delivered() {
        let flags = |line: &str| super::delivery_flags(&words(line));
        assert_eq!(flags("send chat-2 --text hi"), Ok((false, false)), "no flag is not after the tool call");
        assert_eq!(flags("send chat-2 --urgent --text hi"), Ok((true, false)), "--urgent does not interrupt");
        assert_eq!(flags("send chat-2 --queue --text hi"), Ok((false, true)), "--queue does not queue");
        assert!(flags("send chat-2 --urgent --queue").is_err(), "--urgent with --queue was not refused");
        let now = flags("send chat-2 --now --text hi");
        assert!(now.as_ref().is_err_and(|error| error.contains("--urgent")), "--now was not refused with --urgent named: {now:?}");
    }

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn only_a_widget_without_input_reads_stdin() {
        assert!(reads_stdin(&words("widget")));
        assert!(!reads_stdin(&words("widget --input w.json")));
        assert!(!reads_stdin(&words("image --file a.png --alt A")));
        assert!(!reads_stdin(&words("compare --before a.png --after b.png")));
        assert!(!reads_stdin(&words("artifact --file a.json")));
    }
}

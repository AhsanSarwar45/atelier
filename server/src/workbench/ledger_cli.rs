//! `atelier tool ledger` and `atelier tool watcher`: a chat's topic ledgers
//! and watchers (docs/designs/ledgers-and-watchers.md). Both post to
//! the running app, naming the chat that asks.

use super::ledger;
use serde_json::{json, Value};

const LEDGER_USAGE: &str = "usage:
  atelier tool ledger topic create SLUG --name NAME [--summary TEXT]
  atelier tool ledger topic list
  atelier tool ledger attach SLUG | detach SLUG
  atelier tool ledger add SLUG [--file FILE]          the entry as JSON, from stdin without --file
  atelier tool ledger fields [TYPE]                   the fields each entry type takes
  atelier tool ledger list SLUG [--type TYPE]
  atelier tool ledger search SLUG WORDS [--type TYPE]
  atelier tool ledger contest SLUG N --reason TEXT --evidence TEXT
  atelier tool ledger explain SLUG N --explanation TEXT --evidence TEXT
  atelier tool ledger finish SLUG N [--file FILE]     the tried entry it became, as JSON
  atelier tool ledger context
  atelier tool ledger suggest TEXT

Entry types: tried, measured, decided, researched, ruled-out, in-progress.
`atelier tool ledger fields TYPE` lists each type's fields; the atelier-ledger skill explains them.
";

const WATCHER_USAGE: &str = "usage:
  atelier tool watcher presets
  atelier tool watcher preset show ID
  atelier tool watcher preset save --scope project|install [--file FILE]   (preset JSON, or stdin)
  atelier tool watcher preset delete ID --scope project|install
  atelier tool watcher add PRESET [--cooldown SECONDS]
  atelier tool watcher list
  atelier tool watcher pause ID | resume ID | run ID | stop ID | remove ID
  atelier tool watcher runs ID
  atelier tool watcher notes [--all]
  atelier tool watcher dismiss NOTE --reason TEXT
";

fn flag<'a>(rest: &'a [String], name: &str) -> Option<&'a str> {
    rest.iter().position(|word| word == name).and_then(|at| rest.get(at + 1)).map(String::as_str)
}

/// The words of `rest` that are neither flags nor their values.
fn plain(rest: &[String]) -> Vec<String> {
    let mut words = Vec::new();
    let mut skip = false;
    for word in rest {
        if skip {
            skip = false;
        } else if word.starts_with("--") {
            skip = true;
        } else {
            words.push(word.clone());
        }
    }
    words
}

/// JSON from `--file` or standard input.
fn json_input(rest: &[String]) -> Result<Value, String> {
    let text = match flag(rest, "--file") {
        Some(path) => std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?,
        None => {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).map_err(|error| format!("stdin: {error}"))?;
            text
        }
    };
    serde_json::from_str(&text).map_err(|error| format!("the input is not JSON: {error}"))
}

fn session() -> Result<String, String> {
    std::env::var("ATELIER_CHAT_SESSION_ID")
        .map_err(|_| "this command must be run inside an Atelier chat (ATELIER_CHAT_SESSION_ID is not set)".to_string())
}

async fn post(path: &str, body: &Value) -> Result<Value, String> {
    let response = reqwest::Client::new()
        .post(super::cli::server_url(path))
        .json(body)
        .send()
        .await
        .map_err(|error| format!("Could not reach Atelier: {error}"))?;
    let status = response.status();
    let value: Value = response.json().await.map_err(|error| format!("Invalid response: {error}"))?;
    if !status.is_success() {
        return Err(value["error"].as_str().unwrap_or("Atelier rejected the request").to_string());
    }
    Ok(value)
}

fn entry_line(entry: &Value) -> String {
    let mut line = format!(
        "#{} {} [{}] {}",
        entry["id"],
        entry["type"].as_str().unwrap_or(""),
        entry["status"].as_str().unwrap_or(""),
        entry["title"].as_str().unwrap_or("")
    );
    if entry["review"] == true {
        line.push_str(" (needs review)");
    }
    if let Some(because) = entry["because"].as_str() {
        line.push_str(&format!(": {because}"));
    }
    line
}

pub async fn ledger(rest: &[String]) -> Result<i32, String> {
    let action = rest.first().map(String::as_str).unwrap_or("help");
    if matches!(action, "help" | "--help" | "-h") {
        print!("{LEDGER_USAGE}");
        return Ok(0);
    }
    if action == "fields" {
        // Needs no app: the fields come from the ledger's own list.
        let kinds: Vec<&str> = match rest.get(1).map(String::as_str) {
            Some(kind) if ledger::TYPES.contains(&kind) => vec![kind],
            Some(kind) => return Err(format!("{kind} is not an entry type; the types are {}", ledger::TYPES.join(", "))),
            None => ledger::TYPES.to_vec(),
        };
        for kind in kinds {
            print!("{}", ledger::fields_text(kind));
        }
        return Ok(0);
    }
    let session = session()?;
    let words = plain(&rest[1..]);
    let word = |at: usize| words.get(at).cloned().ok_or_else(|| LEDGER_USAGE.to_string());
    let number = |at: usize| word(at).and_then(|n| n.trim_start_matches('#').parse::<i64>().map_err(|_| LEDGER_USAGE.to_string()));
    let body = match action {
        "topic" => match word(0)?.as_str() {
            "create" => json!({"action": "topic.create", "session": session, "slug": word(1)?,
                "name": flag(rest, "--name").ok_or_else(|| LEDGER_USAGE.to_string())?, "summary": flag(rest, "--summary")}),
            "list" => json!({"action": "topic.list", "session": session}),
            _ => return Err(LEDGER_USAGE.to_string()),
        },
        "attach" | "detach" => json!({"action": action, "session": session, "topic": word(0)?}),
        "add" => json!({"action": "add", "session": session, "topic": word(0)?, "entry": json_input(rest)?}),
        "list" => json!({"action": "list", "session": session, "topic": word(0)?, "type": flag(rest, "--type")}),
        "search" => json!({"action": "search", "session": session, "topic": word(0)?, "query": words[1..].join(" "), "type": flag(rest, "--type")}),
        "contest" => json!({"action": "contest", "session": session, "topic": word(0)?, "entry": number(1)?,
            "reason": flag(rest, "--reason"), "evidence": flag(rest, "--evidence")}),
        "explain" => json!({"action": "explain", "session": session, "topic": word(0)?, "entry": number(1)?,
            "explanation": flag(rest, "--explanation"), "evidence": flag(rest, "--evidence")}),
        "finish" => json!({"action": "finish", "session": session, "topic": word(0)?, "entry": number(1)?, "outcome": json_input(rest)?}),
        "context" => json!({"action": "context", "session": session}),
        "suggest" => json!({"action": "suggest", "session": session, "text": words.join(" ")}),
        _ => return Err(LEDGER_USAGE.to_string()),
    };
    let value = post("/api/workbench/ledger", &body).await?;
    match body["action"].as_str().unwrap_or("") {
        "topic.create" => println!("Created topic {}. Attach to it with: atelier tool ledger attach {}", word(1)?, word(1)?),
        "topic.list" | "suggest" => {
            let topics = value["topics"].as_array().cloned().unwrap_or_default();
            if topics.is_empty() {
                println!("No topics.");
            }
            for topic in topics {
                let summary = topic["summary"].as_str().filter(|s| !s.is_empty()).map(|s| format!(": {s}")).unwrap_or_default();
                let entries = topic["entries"].as_i64().map(|n| format!(" ({n} entries)")).unwrap_or_default();
                println!("{}  {}{summary}{entries}", topic["slug"].as_str().unwrap_or(""), topic["name"].as_str().unwrap_or(""));
            }
        }
        "attach" => println!("Attached to {}.", word(0)?),
        "detach" => println!("Detached from {}.", word(0)?),
        "add" | "contest" | "explain" | "finish" => println!("{}", entry_line(&value["entry"])),
        "list" | "search" => {
            let entries = value["entries"].as_array().cloned().unwrap_or_default();
            if entries.is_empty() {
                println!("No entries.");
            }
            for entry in entries {
                println!("{}", entry_line(&entry));
            }
        }
        "context" => {
            let text = value["text"].as_str().unwrap_or("");
            println!("{}", if text.is_empty() { "This chat's ledger is empty." } else { text });
        }
        _ => {}
    }
    Ok(0)
}

/// Where a preset comes from, as `presets` prints it.
fn source(preset: &Value) -> String {
    let saved = match preset["savedIn"].as_str() {
        Some("project") => "project preset",
        Some("install") => "global preset",
        _ => return "built in".into(),
    };
    match preset["replaces"]["savedIn"].as_str() {
        Some("install") => format!("{saved}, overrides the global preset"),
        _ if preset["replaces"].is_object() => format!("{saved}, overrides the built-in preset"),
        _ => saved.into(),
    }
}

/// `atelier tool watcher preset show|save|delete`.
async fn preset(session: &str, rest: &[String]) -> Result<i32, String> {
    let action = rest.first().map(String::as_str).unwrap_or("help");
    let words = plain(rest.get(1..).unwrap_or_default());
    let id = || words.first().cloned().ok_or_else(|| WATCHER_USAGE.to_string());
    let scope = || flag(rest, "--scope").map(str::to_string).ok_or_else(|| "--scope project|install is required".to_string());
    match action {
        "show" => {
            let id = id()?;
            let value = post("/api/workbench/watchers", &json!({"action": "presets", "session": session})).await?;
            let found = value["presets"].as_array().into_iter().flatten().find(|p| p["id"] == id.as_str()).cloned()
                .ok_or_else(|| format!("{id} is not a preset; atelier tool watcher presets lists them"))?;
            let mut shown = found.clone();
            if let Some(fields) = shown.as_object_mut() {
                for key in ["savedIn", "replaces", "builtIn"] {
                    fields.remove(key);
                }
            }
            println!("{}", serde_json::to_string_pretty(&shown).unwrap_or_default());
            eprintln!("({})", source(&found));
        }
        "save" => {
            let preset = json_input(rest)?;
            let value = post("/api/workbench/watchers", &json!({"action": "preset.save", "session": session, "scope": scope()?, "preset": preset})).await?;
            println!("Saved {}.", value["preset"]["id"].as_str().unwrap_or(""));
        }
        "delete" => {
            let id = id()?;
            let value = post("/api/workbench/watchers", &json!({"action": "preset.delete", "session": session, "scope": scope()?, "id": id})).await?;
            match value["preset"].as_object() {
                Some(_) => println!("Deleted. {id} is now {}.", source(&value["preset"])),
                None => println!("Deleted {id}."),
            }
        }
        _ => return Err(WATCHER_USAGE.to_string()),
    }
    Ok(0)
}

pub async fn watcher(rest: &[String]) -> Result<i32, String> {
    let action = rest.first().map(String::as_str).unwrap_or("help");
    if matches!(action, "help" | "--help" | "-h") {
        print!("{WATCHER_USAGE}");
        return Ok(0);
    }
    let session = session()?;
    let words = plain(&rest[1..]);
    let id = || words.first().cloned().ok_or_else(|| WATCHER_USAGE.to_string());
    if action == "preset" {
        return preset(&session, &rest[1..]).await;
    }
    let body = match action {
        "presets" | "list" => json!({"action": action, "session": session}),
        "add" => {
            let mut triggers = serde_json::Map::new();
            if let Some(seconds) = flag(rest, "--cooldown") {
                triggers.insert("cooldownSeconds".into(), json!(seconds.parse::<u64>().map_err(|_| WATCHER_USAGE.to_string())?));
            }
            json!({"action": "add", "session": session, "preset": id()?, "triggers": triggers})
        }
        "notes" => json!({"action": "notes", "session": session, "all": rest.iter().any(|word| word == "--all")}),
        "dismiss" => {
            let note = id()?.trim_start_matches('#').parse::<i64>().map_err(|_| WATCHER_USAGE.to_string())?;
            let reason = flag(rest, "--reason").map(str::trim).filter(|r| !r.is_empty())
                .ok_or_else(|| "say why the note is wrong or not needed: --reason TEXT".to_string())?;
            json!({"action": "dismiss", "session": session, "note": note, "reason": reason})
        }
        "pause" | "resume" | "run" | "stop" | "remove" | "runs" => json!({"action": action, "session": session, "watcher": id()?}),
        _ => return Err(WATCHER_USAGE.to_string()),
    };
    let value = post("/api/workbench/watchers", &body).await?;
    match action {
        "presets" => {
            for preset in value["presets"].as_array().cloned().unwrap_or_default() {
                println!("{}  {}  ({})", preset["id"].as_str().unwrap_or(""), preset["name"].as_str().unwrap_or(""), source(&preset));
            }
        }
        "list" => {
            let watchers = value["watchers"].as_array().cloned().unwrap_or_default();
            if watchers.is_empty() {
                println!("No watchers.");
            }
            for watcher in watchers {
                let status = if watcher["paused"] == true { "paused" } else { watcher["status"].as_str().unwrap_or("") };
                println!(
                    "{}  {}  {} warning(s)  last run {}",
                    watcher["id"].as_str().unwrap_or(""),
                    status,
                    watcher["warnings"],
                    watcher["lastRun"].as_str().unwrap_or("never")
                );
            }
        }
        "runs" => {
            let runs = value["runs"].as_array().cloned().unwrap_or_default();
            if runs.is_empty() {
                println!("No runs yet.");
            }
            for run in runs {
                println!("{}  {}  {}  {}", run["at"].as_str().unwrap_or(""), run["trigger"].as_str().unwrap_or(""), run["status"].as_str().unwrap_or(""), run["chat"].as_str().unwrap_or(""));
                for warning in run["warnings"].as_array().into_iter().flatten() {
                    println!("  #{} {}: {}", warning["entry"], warning["topic"].as_str().unwrap_or(""), warning["text"].as_str().unwrap_or(""));
                }
                for drift in run["drift"].as_array().into_iter().flatten() {
                    println!("  asked \"{}\": {}", drift["asked"].as_str().unwrap_or(""), drift["text"].as_str().unwrap_or(""));
                }
                for concern in run["concerns"].as_array().into_iter().flatten() {
                    println!("  \"{}\": {}", concern["quote"].as_str().unwrap_or(""), concern["text"].as_str().unwrap_or(""));
                }
                if let Some(error) = run["error"].as_str() {
                    println!("  error: {error}");
                }
            }
        }
        "notes" => {
            let notes = value["notes"].as_array().cloned().unwrap_or_default();
            if notes.is_empty() {
                println!("No notes.");
            }
            for note in notes {
                let outcome = note["outcome"].as_str().unwrap_or("waiting");
                println!("#{}  {}  {}: {}", note["id"], outcome, note["watcher"].as_str().unwrap_or(""), note["text"].as_str().unwrap_or(""));
            }
        }
        "dismiss" => println!("Dismissed note #{}. A watcher raises it again only with new evidence.", value["note"]),
        "add" => println!("Added watcher {}.", id()?),
        "run" => println!("Running {}. Its notes come with this chat's next message, or at once when they cannot wait.", id()?),
        _ => println!("Done."),
    }
    Ok(0)
}

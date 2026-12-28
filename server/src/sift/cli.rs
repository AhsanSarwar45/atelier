//! `atelier sift`: what any chat can read and change in Sift, through the same
//! addresses that the pages use.

use reqwest::Method;
use serde_json::{json, Value};

use super::clock;
use crate::workbench::app_cli::{flag, get, input, positional, send};

const VALUED: [&str; 7] = ["--search", "--list", "--topic", "--limit", "--notes", "--name", "--input"];

pub async fn run(rest: &[String]) -> Result<i32, String> {
    let has = |name: &str| rest.iter().any(|word| word == name);
    let words = positional(rest, &VALUED);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let said = match words.as_slice() {
        ["videos"] => videos(rest).await?,
        ["show", id] => whole(&ask(&["videos", id]).await?),
        ["transcript", id] => transcript(&ask(&["videos", id, "captions"]).await?, has("--original")),
        ["rate", id, rating] => {
            let rating = match *rating {
                "like" => 1,
                "dislike" => -1,
                "none" => 0,
                other => return Err(format!("`{other}` is not a rating: use like, dislike or none")),
            };
            line(&change(Method::PATCH, &["videos", id], json!({"rating": rating})).await?)
        }
        ["save", id] => line(&change(Method::PATCH, &["videos", id], json!({"saved": !has("--remove")})).await?),
        ["score", id] => line(&change(Method::POST, &["videos", id, "score"], json!({})).await?),
        ["topic", "list"] => ask(&["topics"]).await?.as_array().into_iter().flatten().map(topic).collect(),
        ["topic", "add", name @ ..] if !name.is_empty() => {
            topic(&change(Method::POST, &["topics"], json!({"name": name.join(" "), "notes": flag(rest, "--notes").unwrap_or_default()})).await?)
        }
        ["topic", "edit", name @ ..] if !name.is_empty() => {
            let mut wanted = serde_json::Map::new();
            for (key, name) in [("name", "--name"), ("notes", "--notes")] {
                if let Some(text) = flag(rest, name) {
                    wanted.insert(key.into(), json!(text));
                }
            }
            if has("--enable") || has("--disable") {
                wanted.insert("enabled".into(), json!(has("--enable")));
            }
            topic(&change(Method::PUT, &["topics", &topic_id(&name.join(" ")).await?], Value::Object(wanted)).await?)
        }
        ["topic", "delete", name @ ..] if !name.is_empty() => {
            let name = name.join(" ");
            change(Method::DELETE, &["topics", &topic_id(&name).await?], json!({})).await?;
            format!("Deleted the topic {name}\n")
        }
        ["settings", "show"] => pretty(&ask(&["settings"]).await?),
        ["settings", "set"] => pretty(&change(Method::PUT, &["settings"], input(rest)?).await?),
        _ => return Err("Unknown arguments. Run `atelier sift --help`.".into()),
    };
    print!("{said}");
    Ok(0)
}

/// The address of `parts`. An ID is one part, whatever is in it.
fn address(parts: &[&str]) -> String {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte);
    let parts: Vec<String> = parts.iter().map(|part| part.bytes().map(|byte| if plain(byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") }).collect()).collect();
    format!("/api/sift/{}", parts.join("/"))
}

async fn ask(parts: &[&str]) -> Result<Value, String> {
    get(&address(parts), &[]).await
}

async fn change(method: Method, parts: &[&str], body: Value) -> Result<Value, String> {
    send(method, &address(parts), &[], &body).await
}

async fn topic_id(name: &str) -> Result<String, String> {
    let topics = ask(&["topics"]).await?;
    let found = topics.as_array().into_iter().flatten().find(|topic| text(topic, "name").to_lowercase() == name.to_lowercase());
    found.map(|topic| topic["id"].to_string()).ok_or_else(|| format!("There is no topic \"{name}\""))
}

async fn videos(rest: &[String]) -> Result<String, String> {
    let search = flag(rest, "--search").unwrap_or_default();
    let list = flag(rest, "--list").unwrap_or(if search.is_empty() { "for-you" } else { "all" });
    let (view, filter) = match list {
        "for-you" => ("forYou", ""),
        "all" => ("all", ""),
        "scored" | "queued" | "failed" => ("all", list),
        "saved" | "continue" | "watched" => ("library", list),
        other => return Err(format!("`{other}` is not a list: use for-you, all, scored, queued, failed, saved, continue or watched")),
    };
    let mut query = vec![("view", view.to_string()), ("filter", filter.to_string()), ("q", search.to_string()), ("limit", flag(rest, "--limit").unwrap_or("20").to_string())];
    if let Some(name) = flag(rest, "--topic") {
        query.push(("topic", topic_id(name).await?));
    }
    let found = get("/api/sift/videos", &query).await?;
    let items = found["items"].as_array().cloned().unwrap_or_default();
    let mut said: String = items.iter().map(line).collect();
    said.push_str(&format!("{} of {}\n", items.len(), found["total"]));
    Ok(said)
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_default()
}

fn title(video: &Value) -> &str {
    video["titleEn"].as_str().unwrap_or(text(video, "title"))
}

/// One video in one line.
fn line(video: &Value) -> String {
    let score = match video["score"].as_f64() {
        Some(score) => format!("{score:.0}"),
        None if video["scoring"] == true => "scoring".into(),
        None => text(video, "status").into(),
    };
    let marks: String = [(video["rating"] == 1, "liked"), (video["rating"] == -1, "disliked"), (video["saved"] == true, "saved"), (video["watched"] == true, "watched")]
        .iter().filter(|(is, _)| *is).map(|(_, mark)| format!(" · {mark}")).collect();
    let length = clock::position(video["duration"].as_f64().unwrap_or_default());
    format!("{}  {score}  {} · {} · {length} · {}{marks}\n", text(video, "id"), title(video), text(video, "channel"), text(video, "published"))
}

fn topic(topic: &Value) -> String {
    let mut said = format!("{}{}: {} scored, {} queued\n", text(topic, "name"), if topic["enabled"] == false { " (disabled)" } else { "" }, topic["videos"]["scored"], topic["videos"]["queued"]);
    if !text(topic, "notes").is_empty() {
        said.push_str(&format!("  {}\n", text(topic, "notes")));
    }
    said
}

/// Everything known about a video: the summary, the points and the claims.
fn whole(video: &Value) -> String {
    let mut said = line(video);
    if !video["titleEn"].is_null() {
        said.push_str(&format!("Original title: {}\n", text(video, "title")));
    }
    for (name, field) in [
        ("Error", "error"), ("Verdict", "verdict"), ("Summary", "summary"), ("Speaker", "speaker"), ("Stance", "stanceNote"), ("Presentation", "presentation"),
        ("Reasoning", "reasoningNote"), ("AI use", "aiUse"),
    ] {
        if let Some(value) = video[field].as_str().filter(|value| !value.is_empty()) {
            said.push_str(&format!("{name}: {value}\n"));
        }
    }
    let list = |name: &str| video[name].as_array().cloned().unwrap_or_default();
    let points = |point: &Value| format!("{:+.0}", point["points"].as_f64().unwrap_or_default());
    let mut section = |heading: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            said.push_str(&format!("\n{heading}\n{}\n", lines.join("\n")));
        }
    };
    section("Points", list("criteria").iter().map(|one| format!("  {} {}", points(one), text(one, "name")))
        .chain(list("own").iter().map(|one| format!("  {} {}: {}", points(one), text(one, "text"), text(one, "note")))).collect());
    section("Claims", list("claims").iter().map(|one| {
        let check = &one["check"];
        let links: String = check["links"].as_array().into_iter().flatten().map(|link| format!("\n    {} ({}, {}) {} {}", text(link, "title"), text(link, "type"), text(link, "shows"), text(link, "url"), text(link, "basis"))).collect();
        let checked = if check["verdict"].is_string() { format!("{}. {}", text(check, "verdict"), text(check, "finding")) } else { "not checked".into() };
        format!("  {} {}\n    Support in the video: {}. {}\n    Web check: {checked}{links}", clock::position(one["at"].as_f64().unwrap_or_default()), text(one, "claim"), text(one, "support"), text(one, "note"))
    }).collect());
    section("Sources of the video", list("sources").iter().map(|one| {
        let origin = Some(text(one, "origin")).filter(|origin| !origin.is_empty()).map(|origin| format!(", from {origin}")).unwrap_or_default();
        format!("  {} ({}){origin}. {}", text(one, "name"), text(one, "type"), text(one, "note"))
    }).collect());
    section("Chapters", list("chapters").iter().map(|one| {
        let summary = Some(text(one, "summary")).filter(|summary| !summary.is_empty()).map(|summary| format!(": {summary}")).unwrap_or_default();
        format!("  {} {}{summary}", clock::position(one["at"].as_f64().unwrap_or_default()), text(one, "name"))
    }).collect());
    said
}

fn transcript(captions: &Value, original: bool) -> String {
    let lines = captions["lines"].as_array().cloned().unwrap_or_default();
    if lines.is_empty() {
        return "This video has no transcript\n".into();
    }
    lines.iter().map(|line| {
        let said = line["en"].as_str().filter(|_| !original).unwrap_or(text(line, "text"));
        format!("{} {said}\n", clock::position(line["start"].as_f64().unwrap_or_default()))
    }).collect()
}

fn pretty(value: &Value) -> String {
    format!("{value:#}\n")
}

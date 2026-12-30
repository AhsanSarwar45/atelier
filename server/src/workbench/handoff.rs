//! A chat's past as text, for an agent that takes the chat over without the
//! provider's own conversation: after a change of account or provider, when the
//! provider lost the conversation, and in a fork (`store/fork.rs`).
//!
//! It is written from the stored items, so it is the same for every provider.

use rusqlite::{params, OptionalExtension};
use serde_json::Value;

use super::item_text;
use super::metadata::{added_by_atelier, conversation_words, HANDOFF};
use super::store::Store;

/// The most text a handoff holds. The first request and the latest items are
/// kept; what is between them is left out.
const MOST: usize = 100_000;
/// The most one message takes. A longer one keeps its start and its end.
const MESSAGE_MOST: usize = 20_000;
/// The most one tool call, permission request, question or plan takes.
const OTHER_MOST: usize = 2_000;
/// Once the tool calls have taken this much, older ones are given by name.
const TOOLS_MOST: usize = 40_000;

/// `text`, with its middle left out when it is longer than `most` bytes.
fn clipped(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_string();
    }
    let head = (0..=most / 3 * 2).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0);
    let tail = (text.len() - most / 3..=text.len()).find(|at| text.is_char_boundary(*at)).unwrap_or(text.len());
    format!("{}\n[{} bytes left out]\n{}", &text[..head], tail - head, &text[tail..])
}

/// A message or another item, for the agent. None for one it need not know of.
fn told(item: &Value, words: &str) -> Option<String> {
    let kind = item["kind"].as_str().unwrap_or_default();
    let (who, body, most) = match kind {
        "message" if item["role"] == "assistant" => ("Assistant", item_text::message(words, item), MESSAGE_MOST),
        "message" => ("User", item_text::message(&conversation_words(words), item), MESSAGE_MOST),
        "tool" => ("Tool call", item_text::other(item), OTHER_MOST),
        "ask" => ("Permission request", item_text::other(item), OTHER_MOST),
        "question" => ("Question to the user", item_text::other(item), OTHER_MOST),
        "plan" => ("Plan", item_text::other(item), MESSAGE_MOST),
        _ => return None,
    };
    let body = body.trim();
    (!body.is_empty()).then(|| format!("{who}: {}", clipped(body, most)))
}

/// A tool call by its name alone.
fn named(item: &Value) -> String {
    let title = item["title"].as_str().filter(|title| !title.is_empty()).or(item["name"].as_str()).unwrap_or_default();
    format!("Tool call: {} ({})", clipped(title, 200), item["status"].as_str().unwrap_or_default())
}

/// The past of a chat, oldest first. Empty for a chat in which nothing was said.
/// Read from the end, so its cost does not grow with the chat.
pub fn of(store: &Store, session_id: &str) -> rusqlite::Result<String> {
    let connection = store.connection();
    let mut message = connection.prepare_cached("SELECT text FROM message WHERE session_id=?1 AND message_id=?2")?;
    let mut words = |item: &Value| -> rusqlite::Result<String> {
        if item["kind"] != "message" {
            return Ok(String::new());
        }
        // An item's own text is cut to what a page shows.
        let whole: Option<String> =
            message.query_row(params![session_id, item["id"].as_str()], |row| row.get(0)).optional()?;
        Ok(whole.filter(|text| !text.is_empty()).unwrap_or_else(|| item["text"].as_str().unwrap_or_default().to_string()))
    };
    let read = |row: &rusqlite::Row<'_>| -> rusqlite::Result<(i64, String)> { Ok((row.get(0)?, row.get(1)?)) };

    // What the chat is about is kept whatever else is left out.
    let first = connection
        .prepare_cached(
            "SELECT position, json FROM transcript_item INDEXED BY transcript_item_by_nesting
              WHERE session_id=?1 AND visible=1 AND nested=0
                AND item_key >= 'message:' AND item_key < 'message;' AND json_extract(json,'$.role')='user'
              ORDER BY position LIMIT 1",
        )?
        .query_row([session_id], read)
        .optional()?;
    let first = match first {
        Some((position, json)) => {
            let item: Value = serde_json::from_str(&json).unwrap_or_default();
            told(&item, &words(&item)?).map(|text| (position, text))
        }
        None => None,
    };

    let mut left = MOST - first.as_ref().map_or(0, |(_, text)| text.len());
    let mut for_tools = TOOLS_MOST;
    let mut kept = Vec::new();
    let mut cut = false;
    let mut items = connection.prepare_cached(
        "SELECT position, json FROM transcript_item INDEXED BY transcript_item_by_nesting
          WHERE session_id=?1 AND visible=1 AND nested=0 ORDER BY position DESC",
    )?;
    let mut rows = items.query([session_id])?;
    while let Some(row) = rows.next()? {
        let (position, json) = read(row)?;
        if first.as_ref().is_some_and(|(at, _)| *at == position) {
            continue;
        }
        let item: Value = serde_json::from_str(&json).unwrap_or_default();
        // What a subagent did is in the answer of the call that started it.
        if item["parentId"].is_string() {
            continue;
        }
        let Some(mut text) = told(&item, &words(&item)?) else { continue };
        if item["kind"] == "tool" {
            if text.len() > for_tools {
                for_tools = 0;
                text = named(&item);
            } else {
                for_tools -= text.len();
            }
        }
        if text.len() > left {
            cut = true;
            break;
        }
        left -= text.len();
        kept.push(text);
    }
    if cut {
        kept.push("[Older messages and tool calls left out]".into());
    }
    kept.extend(first.map(|(_, text)| text));
    kept.reverse();
    Ok(kept.join("\n\n"))
}

/// The block an agent reads the past of its chat in.
pub fn block(session_id: &str, past: &str) -> String {
    added_by_atelier(
        HANDOFF,
        &format!(
            "This chat continues in a new conversation with you. What was said and done before follows, oldest first, with long parts shortened. Continue from it without repeating it. Files may have changed since. `atelier tool chat read {session_id}` prints every message in full.\n\n{past}"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_long_text_keeps_its_start_and_its_end() {
        let text = format!("start {} end", "é".repeat(5_000));
        let short = clipped(&text, 1_000);
        assert!(short.starts_with("start") && short.ends_with("end"), "{short}");
        assert!(short.len() < 1_100, "{}", short.len());
        assert_eq!(clipped("as it is", 1_000), "as it is");
    }

    #[test]
    fn a_tool_call_is_told_with_its_input_and_a_thought_is_not() {
        let call = json!({"kind": "tool", "name": "Bash", "title": "List files", "status": "ok", "input": {"command": "ls"}, "output": "a.txt"});
        let text = told(&call, "").unwrap();
        assert!(text.contains("List files") && text.contains("ls") && text.contains("a.txt"), "{text}");
        assert_eq!(named(&call), "Tool call: List files (ok)");
        assert_eq!(told(&json!({"kind": "thinking", "text": "hm"}), ""), None);
    }
}

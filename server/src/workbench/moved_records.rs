//! Corrects, once, the chats whose record was copied when they moved.
//!
//! A provider can keep a chat's record in a folder of its project. When the
//! chat moves, the record is copied and the old copy stays behind. Versions
//! before 0.26.12 looked at the old copy when an agent stopped, so they saved
//! its end as the place the chat was read to. 0.26.12 looks at the newest copy.
//! From the old place on it read everything the agent had told since the move
//! once more, and added it at the end of the chat.
//!
//! New places are right. This corrects the saved ones, and takes out what
//! 0.26.12 added.
//!
//! It also gives the past to the agents that went on without it, because the
//! provider had deleted the chat's record.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use rusqlite::{params, OptionalExtension};
use serde_json::json;

use super::actor::ChatDb;
use super::handback;
use super::profiles::Profiles;
use super::protocol::Event;
use super::provider_messages::CONVERSATION_IS_GONE;
use super::records;
use super::store::Store;
use crate::provider_cli;

const NAME: &str = "moved-records";

/// The release of 0.26.12. Everything it added comes after the last message
/// the user sent before it.
const SINCE: &str = "2026-12-29T06:20";

/// Starts the id of every message that an agent told while it ran here. One
/// read from a record has the record's id.
const TOLD: &str = "acp-";

/// Call it before a chat can be opened.
pub async fn correct(database: &ChatDb, accounts: &Profiles) -> Result<(), String> {
    if database.read_tasks(|store| is_done(store, NAME)).await? {
        return Ok(());
    }
    correct_places(database, accounts).await?;
    remove_repeats(database).await?;
    hand_over_the_past(database).await?;
    database.write_tasks(|store| set_done(store, NAME)).await?.map_err(|error| error.to_string())
}

/// Whether the one-time correction of this name has run.
pub(super) fn is_done(store: &Store, name: &str) -> rusqlite::Result<bool> {
    let connection = store.connection();
    let kept: bool = connection
        .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name='correction'")?
        .exists([])?;
    Ok(kept && connection.prepare("SELECT 1 FROM correction WHERE name=?1")?.exists([name])?)
}

pub(super) fn set_done(store: &Store, name: &str) -> rusqlite::Result<()> {
    let connection = store.connection();
    connection.execute_batch("CREATE TABLE IF NOT EXISTS correction (name TEXT PRIMARY KEY)")?;
    connection.execute("INSERT OR IGNORE INTO correction VALUES (?1)", [name]).map(drop)
}

/// A chat that has a saved place in its record.
struct Placed {
    id: String,
    provider: String,
    profile: Option<String>,
    external: String,
    at: u64,
    told: DateTime<Utc>,
}

async fn correct_places(database: &ChatDb, accounts: &Profiles) -> Result<(), String> {
    let chats = database.read_tasks(placed).await?;
    let folders = provider_cli::all()
        .iter()
        .map(|cli| cli.about().id)
        .flat_map(|provider| accounts.everywhere(provider).into_iter().map(move |(_, folder)| (provider, folder)))
        .collect::<Vec<_>>();
    let at_risk = {
        let accounts = accounts.clone();
        tokio::task::spawn_blocking(move || {
            let copies = copies(&folders);
            chats.into_iter().filter(|chat| was_read_in_an_old_copy(chat, &accounts, &copies)).map(|chat| chat.id).collect::<Vec<_>>()
        })
        .await
        .map_err(|error| error.to_string())?
    };
    for id in at_risk {
        tracing::info!("Chat {id} was read in an old copy of its record; its place is corrected");
        handback::hand_back(database, &id, accounts).await;
    }
    Ok(())
}

/// The chats with a saved place that an agent told something in. One that an
/// agent still has to hand back gets its place then.
fn placed(store: &Store) -> rusqlite::Result<Vec<Placed>> {
    let mut found = store.connection().prepare(
        "SELECT id, provider, profile, external_id,
                (SELECT MAX(at) FROM message WHERE session_id=session.id AND message_id LIKE ?1)
         FROM session WHERE followed_to IS NOT NULL AND driven_from IS NULL AND external_id IS NOT NULL",
    )?;
    let rows = found.query_map([format!("{TOLD}%")], |row| {
        Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get::<_, Option<String>>(4)?))
    })?;
    let mut chats = Vec::new();
    for row in rows {
        let (id, provider, profile, external, told) = row?;
        let told = told.and_then(|at| DateTime::parse_from_rfc3339(&at).ok());
        if let (Some(told), Some(at)) = (told, store.followed_to(&id)?) {
            chats.push(Placed { id, provider, profile, external, at: at.max(0) as u64, told: told.to_utc() });
        }
    }
    Ok(chats)
}

type Copies = HashMap<(&'static str, String), Vec<PathBuf>>;

/// Every record of every account, by its provider and its chat.
fn copies(folders: &[(&'static str, PathBuf)]) -> Copies {
    let mut copies = Copies::new();
    for (provider, folder) in folders {
        for (chat, record) in records::of(provider).map(|records| records.every(folder)).unwrap_or_default() {
            copies.entry((provider, chat)).or_default().push(record);
        }
    }
    copies
}

/// The place is the very end of a copy that was last written before the agent
/// told its newest message, and the record goes on in another one.
fn was_read_in_an_old_copy(chat: &Placed, accounts: &Profiles, copies: &Copies) -> bool {
    let measure = |record: &Path| {
        let file = record.metadata().ok()?;
        Some((file.len(), DateTime::<Utc>::from(file.modified().unwrap_or(SystemTime::UNIX_EPOCH))))
    };
    let Some((_, copies)) = copies.iter().find(|((provider, id), copies)| {
        copies.len() > 1 && *provider == chat.provider && *id == chat.external.to_lowercase()
    }) else {
        return false;
    };
    let account = accounts.chat_dir(&chat.provider, chat.profile.as_deref());
    let Some(record) = records::find(&chat.provider, &account, &chat.external) else { return false };
    measure(&record).is_some_and(|(size, _)| size > chat.at)
        && copies
            .iter()
            .filter(|copy| **copy != record)
            .filter_map(|copy| measure(copy))
            .any(|(size, written)| size == chat.at && written < chat.told)
}

/// What was added to one chat a second time.
#[derive(Default)]
struct Repeats {
    messages: Vec<String>,
    turns: i64,
    /// Whether any of them has the words of a message the agent told. Without
    /// one there is no sign that the chat was read again.
    exact: bool,
}

async fn remove_repeats(database: &ChatDb) -> Result<(), String> {
    for (id, repeats) in database.read_tasks(repeats).await? {
        let Some(session) = database.get_session(id.clone()).await? else { continue };
        tracing::info!("{} repeated messages are taken out of chat {id}", repeats.messages.len());
        let events = repeats
            .messages
            .iter()
            .map(|message| {
                serde_json::from_value::<Event>(json!({
                    "type":"message.retracted", "sessionId":id, "seq":0, "at":session.last_active_at,
                    "messageId":message, "source":"correction",
                }))
                .map_err(|error| error.to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        database.append_many(events).await?;
        database
            .write_tasks(move |store| {
                store
                    .connection()
                    .execute("UPDATE transcript_projection SET turns=MAX(0, turns-?2) WHERE session_id=?1", params![id, repeats.turns])
            })
            .await?
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The agent of such a chat gets its past with the user's next message.
async fn hand_over_the_past(database: &ChatDb) -> Result<(), String> {
    let chats = database
        .read_tasks(|store| {
            store
                .connection()
                .prepare("SELECT DISTINCT session_id FROM chat_notice WHERE json_extract(json,'$.text')=?1")?
                .query_map([CONVERSATION_IS_GONE], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .await?;
    for id in chats {
        let past = database.account_handoff(id.clone()).await?;
        if !past.is_empty() {
            database.save_account_handoff(id, past).await?;
        }
    }
    Ok(())
}

/// One row of the messages, as far as a repeat is told by it.
struct Row {
    message: String,
    at: String,
    text: String,
    sent_here: bool,
    answered: bool,
}

fn repeats(store: &Store) -> rusqlite::Result<Vec<(String, Repeats)>> {
    let connection = store.connection();
    let mut newest_first = connection.prepare(
        "SELECT m.rowid, m.session_id, m.message_id, m.at, m.text,
                COALESCE(json_extract(t.json,'$.composedHere'),0),
                m.role='assistant' AND COALESCE(json_extract(t.json,'$.done'),0)
         FROM message m LEFT JOIN transcript_item t
           ON t.session_id=m.session_id AND t.item_key='message:'||m.message_id
         ORDER BY m.rowid DESC",
    )?;
    let mut rows = newest_first.query([])?;
    let mut added: HashMap<String, Vec<(i64, Row)>> = HashMap::new();
    while let Some(row) = rows.next()? {
        let entry = Row { message: row.get(2)?, at: row.get(3)?, text: row.get(4)?, sent_here: row.get(5)?, answered: row.get(6)? };
        if entry.sent_here && entry.at.as_str() < SINCE {
            break;
        }
        added.entry(row.get(1)?).or_default().push((row.get(0)?, entry));
    }
    let mut found = Vec::new();
    for (chat, mut rows) in added {
        rows.reverse();
        if rows.iter().all(|(_, row)| row.sent_here || row.message.starts_with(TOLD)) {
            continue;
        }
        let repeats = repeats_of(store, &chat, rows)?;
        if repeats.exact {
            found.push((chat, repeats));
        }
    }
    Ok(found)
}

/// The rows from a record that are older than what the agent had already told
/// when they were added. The last one can be a moment newer than the agent's
/// own copy of it, and has the same words.
fn repeats_of(store: &Store, chat: &str, rows: Vec<(i64, Row)>) -> rusqlite::Result<Repeats> {
    let connection = store.connection();
    let first = rows.first().map_or(0, |(id, _)| *id);
    let told = format!("{TOLD}%");
    let mut newest: String = connection.query_row(
        "SELECT COALESCE(MAX(at),'') FROM message WHERE session_id=?1 AND message_id LIKE ?2 AND rowid<?3",
        params![chat, told, first],
        |row| row.get(0),
    )?;
    let mut last: String = connection
        .query_row(
            "SELECT text FROM message WHERE session_id=?1 AND message_id LIKE ?2 AND rowid<?3 ORDER BY rowid DESC LIMIT 1",
            params![chat, told, first],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_default();
    let mut same_words = connection.prepare(
        "SELECT 1 FROM message WHERE session_id=?1 AND message_id LIKE ?2 AND rowid<?3 AND text=?4",
    )?;
    let mut repeats = Repeats::default();
    let mut after_a_repeat = false;
    for (id, row) in rows {
        if row.message.starts_with(TOLD) {
            newest = newest.max(row.at);
            last = row.text;
            after_a_repeat = false;
            continue;
        }
        let has_words = !row.text.is_empty();
        after_a_repeat = !row.sent_here && (row.at <= newest || (after_a_repeat && has_words && row.text == last));
        if after_a_repeat {
            repeats.exact |= has_words && same_words.exists(params![chat, told, id, row.text])?;
            repeats.turns += i64::from(row.answered);
            repeats.messages.push(row.message);
        }
    }
    Ok(repeats)
}

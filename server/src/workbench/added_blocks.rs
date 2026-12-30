//! Takes out, once, the blocks Atelier added that older versions saved as part
//! of the user's message.
//!
//! Atelier sends guidance, or an earlier account's conversation, in front of
//! what the user typed. The saved message is the user's words alone, but some
//! older versions kept the block too, so the chat shows it as if the user had
//! written it.

use rusqlite::params;

use super::actor::ChatDb;
use super::metadata::{persons_words, GUIDANCE, HANDOFF};
use super::moved_records::{is_done, set_done};
use super::store::Store;

const NAME: &str = "added-blocks";

/// Call it before a chat can be opened.
pub async fn correct(database: &ChatDb) -> Result<(), String> {
    if database.read_tasks(|store| is_done(store, NAME)).await? {
        return Ok(());
    }
    let corrected = database
        .write_tasks(|store| {
            let corrected = take_out(store)?;
            set_done(store, NAME)?;
            Ok::<_, rusqlite::Error>(corrected)
        })
        .await?
        .map_err(|error| error.to_string())?;
    if corrected > 0 {
        tracing::info!("Atelier's own text is taken out of {corrected} saved messages");
    }
    Ok(())
}

/// A message without any words of the user stays as it is.
fn take_out(store: &Store) -> rusqlite::Result<usize> {
    let connection = store.connection();
    let saved = connection
        .prepare("SELECT session_id, message_id, text FROM message WHERE role='user' AND (text LIKE ?1 OR text LIKE ?2)")?
        .query_map([GUIDANCE, HANDOFF].map(|tag| format!("<{tag}>%</{tag}>%")), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut corrected = 0;
    for (chat, message, text) in saved {
        let words = persons_words(&text);
        if words.is_empty() {
            continue;
        }
        connection.execute(
            "UPDATE transcript_item SET json=json_set(json,'$.text',?3)
             WHERE session_id=?1 AND item_key='message:'||?2 AND json_extract(json,'$.text')=?4",
            params![chat, message, words, text],
        )?;
        corrected += connection.execute("UPDATE message SET text=?3 WHERE session_id=?1 AND message_id=?2", params![chat, message, words])?;
    }
    Ok(corrected)
}

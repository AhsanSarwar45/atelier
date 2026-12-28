//! The agent's list of its conversations: a database beside them that has their
//! titles and folders, which their transcripts do not say.

use std::collections::HashMap;
use std::path::Path;

use chrono::{DateTime, Datelike, SecondsFormat, Utc};
use rusqlite::{Connection, OpenFlags, Row};

use super::transcript::file_at;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub name: Option<String>,
    /// The folder it was begun in.
    pub cwd: Option<String>,
    /// When something last happened in it.
    pub active: Option<String>,
    /// When the user last wrote in it.
    pub spoke: Option<String>,
    /// It is a subagent's.
    pub of_subagent: bool,
}

const COLUMNS: &str = "conversation_id, title, preview, workspace_uris, last_modified_time, last_user_input_time, \
    COALESCE(parent_conversation_id, '') || COALESCE(spawner_conversation_id, '')";

/// Every conversation of an account that the list has, by its id. An account
/// without a list has none.
pub fn all(account: &Path) -> rusqlite::Result<HashMap<String, Summary>> {
    read(account, "", [])
}

/// The folder a conversation was begun in.
pub fn folder_of(account: &Path, conversation: &str) -> Option<String> {
    read(account, " WHERE conversation_id = ?1", [conversation]).ok()?.remove(conversation)?.cwd
}

fn read(account: &Path, which: &str, of: impl rusqlite::Params) -> rusqlite::Result<HashMap<String, Summary>> {
    let list = account.join("antigravity-cli/conversation_summaries.db");
    if !list.is_file() {
        return Ok(HashMap::new());
    }
    let list = Connection::open_with_flags(list, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut query = list.prepare(&format!("SELECT {COLUMNS} FROM conversation_summaries{which}"))?;
    let rows = query.query_map(of, summary)?;
    rows.collect()
}

fn summary(row: &Row) -> rusqlite::Result<(String, Summary)> {
    let text = |column: usize| Ok::<_, rusqlite::Error>(row.get::<_, Option<String>>(column)?.unwrap_or_default());
    // The title is written after the first answer.
    let first_line = |text: String| text.lines().map(str::trim).find(|line| !line.is_empty()).map(str::to_string);
    let folders: Vec<String> = serde_json::from_str(&text(3)?).unwrap_or_default();
    Ok((text(0)?.to_lowercase(), Summary {
        name: first_line(text(1)?).or(first_line(text(2)?)),
        cwd: folders.first().and_then(|folder| file_at(folder)).map(|folder| folder.to_string_lossy().into_owned()),
        active: time(&text(4)?),
        spoke: time(&text(5)?),
        of_subagent: !text(6)?.is_empty(),
    }))
}

/// A time as the list has it. The year 1 stands for never.
fn time(written: &str) -> Option<String> {
    let time = DateTime::parse_from_str(written, "%Y-%m-%d %H:%M:%S%.f%:z").ok().filter(|time| time.year() > 1)?;
    Some(time.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis, true))
}

/// A list with these conversations: the id, title, preview, folders, last
/// change, last message and parent of each.
#[cfg(test)]
pub fn write(account: &Path, rows: &[[&str; 7]]) {
    std::fs::create_dir_all(account.join("antigravity-cli")).unwrap();
    let list = Connection::open(account.join("antigravity-cli/conversation_summaries.db")).unwrap();
    list.execute_batch("CREATE TABLE conversation_summaries (conversation_id TEXT, title TEXT, preview TEXT, workspace_uris TEXT, \
        last_modified_time datetime, last_user_input_time datetime, parent_conversation_id TEXT, spawner_conversation_id TEXT)").unwrap();
    for row in rows {
        list.execute("INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)", row).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conversation_has_its_title_folder_and_times() {
        let account = tempfile::tempdir().unwrap();
        assert_eq!(all(account.path()), Ok(HashMap::new()), "an account that ran nothing yet");
        write(account.path(), &[
            ["a", "Tidy the shed", "tidy the garden shed please", "[\"file:///work/my%20shed\"]", "2026-12-27 14:51:26.80249131+00:00", "2026-12-27 19:50:00+05:00", ""],
            ["b", "", "\nLook for a kiwi\nand more", "null", "2026-12-27 14:52:00+00:00", "0001-01-01 00:00:00+00:00", "a"],
        ]);
        let known = all(account.path()).unwrap();
        assert_eq!(known["a"], Summary {
            name: Some("Tidy the shed".into()), cwd: Some("/work/my shed".into()),
            active: Some("2026-12-27T14:51:26.802Z".into()), spoke: Some("2026-12-27T14:50:00.000Z".into()), of_subagent: false,
        });
        assert_eq!(known["b"], Summary { name: Some("Look for a kiwi".into()), active: Some("2026-12-27T14:52:00.000Z".into()), of_subagent: true, ..Summary::default() });
        assert_eq!([folder_of(account.path(), "a").as_deref(), folder_of(account.path(), "b").as_deref()], [Some("/work/my shed"), None]);
    }
}

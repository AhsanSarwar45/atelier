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

/// Which conversation started which other one: the subagents, and the agents of
/// workflows, which the program describes nowhere else.
pub fn started(account: &Path) -> rusqlite::Result<Vec<(String, String)>> {
    let Some(list) = open(account)? else { return Ok(Vec::new()) };
    let mut query = list.prepare(
        "SELECT lower(COALESCE(NULLIF(spawner_conversation_id, ''), parent_conversation_id)) AS by, lower(conversation_id) \
         FROM conversation_summaries WHERE COALESCE(by, '') != ''",
    )?;
    let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect()
}

/// Whether a conversation, or an agent it started, waits for the user's answer.
/// Its transcript does not say so.
pub fn waits(account: &Path, conversation: &str) -> bool {
    let asked = || {
        let Some(list) = open(account)? else { return Ok(false) };
        let mut query = list.prepare(
            "SELECT 1 FROM conversation_summaries WHERE has_waiting_steps = 1 \
             AND ?1 IN (lower(conversation_id), lower(parent_conversation_id), lower(spawner_conversation_id))",
        )?;
        query.exists([conversation.to_lowercase()])
    };
    asked().unwrap_or_else(|error: rusqlite::Error| {
        tracing::debug!(%error, "could not read whether an Antigravity CLI conversation waits");
        false
    })
}

fn open(account: &Path) -> rusqlite::Result<Option<Connection>> {
    let list = account.join("antigravity-cli/conversation_summaries.db");
    list.is_file().then(|| Connection::open_with_flags(list, OpenFlags::SQLITE_OPEN_READ_ONLY)).transpose()
}

fn read(account: &Path, which: &str, of: impl rusqlite::Params) -> rusqlite::Result<HashMap<String, Summary>> {
    let Some(list) = open(account)? else { return Ok(HashMap::new()) };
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
/// change, last message and starter of each.
#[cfg(test)]
pub fn write(account: &Path, rows: &[[&str; 7]]) {
    std::fs::create_dir_all(account.join("antigravity-cli")).unwrap();
    let list = Connection::open(account.join("antigravity-cli/conversation_summaries.db")).unwrap();
    list.execute_batch("CREATE TABLE conversation_summaries (conversation_id TEXT, title TEXT, preview TEXT, workspace_uris TEXT, \
        last_modified_time datetime, last_user_input_time datetime, parent_conversation_id TEXT, \
        spawner_conversation_id TEXT, has_waiting_steps INTEGER DEFAULT 0)").unwrap();
    for row in rows {
        list.execute("INSERT INTO conversation_summaries VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', ?7, 0)", row).unwrap();
    }
}

/// Have a conversation of the list wait for the user's answer, or no longer.
#[cfg(test)]
pub fn wait(account: &Path, conversation: &str, waits: bool) {
    let list = Connection::open(account.join("antigravity-cli/conversation_summaries.db")).unwrap();
    let changed = list.execute("UPDATE conversation_summaries SET has_waiting_steps = ?2 WHERE conversation_id = ?1", (conversation, waits)).unwrap();
    assert_eq!(changed, 1);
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

    #[test]
    fn a_conversation_waits_when_an_agent_it_started_does() {
        let account = tempfile::tempdir().unwrap();
        let waiting = || ["a", "b", "c"].map(|id| waits(account.path(), id));
        assert_eq!(waiting(), [false; 3], "an account that ran nothing yet");
        write(account.path(), &[["a", "", "", "", "", "", ""], ["b", "", "", "", "", "", "a"], ["c", "", "", "", "", "", ""]]);
        assert_eq!(waiting(), [false; 3]);
        wait(account.path(), "b", true);
        assert_eq!(waiting(), [true, true, false]);
        wait(account.path(), "b", false);
        assert_eq!(waiting(), [false; 3]);
    }
}

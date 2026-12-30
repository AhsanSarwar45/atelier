//! Everything that needs the user, as one list.
//!
//! A task in review, a merge permission request, a task proposal, a plan
//! change, a tool permission, a question, a proposed plan and root access each
//! need the user's answer, and each is on this list, read from the database as
//! it stands. The composer bar, the sidebar, the tray, the Tasks tab and the
//! push to a phone all draw this list, so they name the same items in the same
//! words.
//!
//! An item says only how important it is (`Importance`). Where it is shown
//! follows from that by one rule (`Importance::shows`), so a new kind of
//! request is pinned, counted and announced without anything else knowing it
//! exists. `tests/fixtures/pins.json` holds the rule and one item of every
//! kind, for this side and the front end.
//!
//! Each item has a key that names one occurrence of it, not the thing it is
//! about: a task sent back and handed in again is a new review. What the user
//! has read and what a device has been told are written against that key
//! (`waiting_notice`), so a second occurrence is news again while the first is
//! said once.

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

use super::actor::ChatDb;

/// `CREATE`d from `store.rs`, beside the tables it is about.
///
/// `root_grant_chat` is which chat asked for each root grant, written as the
/// request enters the transcript (`note_root_grants`). The root helper holds
/// the grants and knows nothing of chats. `state` is the grant's state when it
/// was last read, so a change of it is a change to this table that a window
/// hears about (`changes.rs`).
pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS waiting_notice (
  key TEXT PRIMARY KEY,
  read_at TEXT,
  announced_at TEXT
);
CREATE TABLE IF NOT EXISTS root_grant_chat (
  grant_id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT '',
  at INTEGER NOT NULL
);
"#;

pub fn ensure_schema(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(SCHEMA)
}

/// The change topics (`changes.rs`) that can start or end a wait. The front
/// end's `changesWaiting` names the same ones.
pub const TOPICS: &[&str] = &["tasks", "grids", "asks", "rootAccess"];

/// How much an item needs the user. This is all an item says about where it
/// is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Importance {
    /// An agent is stopped until the user answers, or ended before they did.
    Blocking,
    /// Finished work, or a change to it, for the user to decide on.
    Important,
    /// Nothing to answer, but live and theirs to end.
    Ongoing,
    /// On the list for whoever reads it, and shown nowhere by itself.
    Low,
}

/// Where an item is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shows {
    /// Pinned above the composer of its chat.
    pub pinned: bool,
    /// Counted in the chat's badge and the project's number.
    pub counted: bool,
    /// In the tray, and pushed to the user's devices.
    pub announced: bool,
}

impl Importance {
    /// The one rule from how important an item is to where it is shown.
    pub fn shows(self) -> Shows {
        let (pinned, counted, announced) = match self {
            Importance::Blocking | Importance::Important => (true, true, true),
            Importance::Ongoing => (true, false, false),
            Importance::Low => (false, false, false),
        };
        Shows { pinned, counted, announced }
    }
}

/// One thing that needs the user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    /// One occurrence: `review:PROJECT:N:SEQ`, `merge:PROJECT:N:REQUEST` for a
    /// task's merge, `merge:CHAT:REQUEST` for a chat's own,
    /// `proposal:PROJECT:ID`, `permission:CHAT:ASK`, `root-access:GRANT:STATE`.
    pub key: String,
    /// `review`, `amend`, `merge`, `proposal`, `permission`, `question`,
    /// `plan` or `root-access`.
    pub kind: String,
    pub importance: Importance,
    pub shows: Shows,
    pub project_id: String,
    /// The chat the answer goes back to, when one does.
    pub session_id: Option<String>,
    pub task: Option<i64>,
    pub proposal: Option<i64>,
    pub grid: Option<String>,
    pub row: Option<String>,
    pub col: Option<String>,
    /// The permission, question or plan itself, as the transcript holds it.
    pub ask: Option<Value>,
    /// The root grant's id.
    pub grant: Option<String>,
    /// A chat's own merge request (`merge_request.rs`): its `id` and the target
    /// `branch`. A task's merge request is on the task.
    pub merge: Option<Value>,
    /// The task's, proposal's or grant's title, or what the chat asks about.
    pub title: String,
    /// The line the composer bar and the Tasks tab draw.
    pub says: String,
    /// The shorter line the tray and a phone draw beside the chat's name.
    pub short: String,
    /// When it started waiting, in milliseconds.
    pub since: i64,
}

impl Waiting {
    /// An item with the fields every kind has. Each kind fills in its own;
    /// none can leave out how important it is.
    fn new(kind: &str, importance: Importance, key: String, project_id: &str, session_id: Option<&str>, title: &str, says: String, since: i64) -> Self {
        Waiting {
            key,
            kind: kind.into(),
            importance,
            shows: importance.shows(),
            project_id: project_id.into(),
            session_id: session_id.map(str::to_string),
            task: None,
            proposal: None,
            grid: None,
            row: None,
            col: None,
            ask: None,
            grant: None,
            merge: None,
            title: title.into(),
            short: says.clone(),
            says,
            since,
        }
    }

    /// Whether this is about a task, so a project with tasks off has none.
    pub fn of_tasks(&self) -> bool {
        self.task.is_some() || self.proposal.is_some() || self.grid.is_some()
    }
}

/// Everything that needs the user, in one project or all of them, oldest
/// first so a list reads in the order things were asked.
pub async fn all(database: &ChatDb, project: Option<String>) -> Result<Vec<Waiting>, String> {
    let (mut found, chats) = database
        .read_tasks(move |store| {
            let connection = store.connection();
            Ok((list(connection, project.as_deref())?, root_grant_chats(connection, project.as_deref())?))
        })
        .await?;
    if !chats.is_empty() {
        // Without the root helper there is no grant to answer.
        if let Ok(grants) = root_grants().await {
            found.extend(root_access(&chats, &grants));
            oldest_first(&mut found);
        }
    }
    Ok(found)
}

/// `all`, but for root access, whose state is the root helper's to say.
pub fn list(connection: &Connection, project: Option<&str>) -> rusqlite::Result<Vec<Waiting>> {
    let mut found = tasks(connection, project)?;
    found.extend(proposals(connection, project)?);
    found.extend(asks(connection, project)?);
    found.extend(merges(connection, project)?);
    oldest_first(&mut found);
    Ok(found)
}

fn oldest_first(items: &mut [Waiting]) {
    items.sort_by_key(|item| item.since);
}

fn latest_event(connection: &Connection, project: &str, number: i64, kind: &str) -> rusqlite::Result<Option<(i64, i64)>> {
    connection
        .query_row(
            "SELECT seq, at FROM task_event WHERE project_id = ? AND number = ? AND kind = ? ORDER BY seq DESC LIMIT 1",
            params![project, number, kind],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

/// Tasks in review, plan changes, and merge permission requests.
fn tasks(connection: &Connection, project: Option<&str>) -> rusqlite::Result<Vec<Waiting>> {
    struct Row {
        project_id: String,
        number: i64,
        title: String,
        review: bool,
        session_id: Option<String>,
        amend: bool,
        merge: Option<String>,
        updated: i64,
    }
    // A granted permission is the agent's to use, and one whose task has moved
    // on is nobody's to answer.
    let mut statement = connection.prepare(
        "SELECT project_id, number, title, status = 'review', session_id, pending_amend IS NOT NULL,
                CASE WHEN status IN ('todo', 'in_progress') AND session_id IS NOT NULL
                      AND NOT json_extract(merge_permission, '$.granted')
                     THEN json_extract(merge_permission, '$.id') END AS merge, updated_at
           FROM task
          WHERE (?1 IS NULL OR project_id = ?1)
            AND (status = 'review' OR pending_amend IS NOT NULL OR merge IS NOT NULL)",
    )?;
    let rows: Vec<Row> = statement
        .query_map([project], |row| {
            Ok(Row {
                project_id: row.get(0)?,
                number: row.get(1)?,
                title: row.get(2)?,
                review: row.get(3)?,
                session_id: row.get(4)?,
                amend: row.get(5)?,
                merge: row.get(6)?,
                updated: row.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut found = Vec::new();
    for Row { project_id, number, title, review, session_id, amend, merge, updated } in rows {
        let item = |kind: &str, importance, occurrence: String, says: String, at| Waiting {
            task: Some(number),
            ..Waiting::new(kind, importance, format!("{kind}:{project_id}:{number}:{occurrence}"), &project_id, session_id.as_deref(), &title, says, at)
        };
        if review {
            let (seq, at) = latest_event(connection, &project_id, number, "submitted")?.unwrap_or((0, updated));
            found.push(Waiting {
                short: format!("#{number} ready for review"),
                ..item("review", Importance::Important, seq.to_string(), format!("#{number} is ready for review"), at)
            });
        }
        if amend {
            let (seq, at) = latest_event(connection, &project_id, number, "amend_proposed")?.unwrap_or((0, updated));
            found.push(item("amend", Importance::Important, seq.to_string(), format!("Plan change for #{number}"), at));
        }
        if let Some(request) = merge {
            let (_, at) = latest_event(connection, &project_id, number, "merge_requested")?.unwrap_or((0, updated));
            found.push(item("merge", Importance::Blocking, request, format!("#{number} needs permission to merge"), at));
        }
    }
    Ok(found)
}

fn proposals(connection: &Connection, project: Option<&str>) -> rusqlite::Result<Vec<Waiting>> {
    let mut statement = connection.prepare(
        "SELECT project_id, id, session_id, title, created_at FROM task_proposal
          WHERE (?1 IS NULL OR project_id = ?1) AND status = 'pending'",
    )?;
    let rows = statement.query_map([project], |row| {
        let (project_id, id, session_id, title): (String, i64, String, String) = (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
        Ok(Waiting {
            proposal: Some(id),
            short: "Proposal waiting".into(),
            ..Waiting::new("proposal", Importance::Blocking, format!("proposal:{project_id}:{id}"), &project_id, Some(&session_id), &title, format!("Proposal: {title}"), row.get(4)?)
        })
    })?;
    rows.collect()
}

/// The merges chats ask for with `@merge`.
fn merges(connection: &Connection, project: Option<&str>) -> rusqlite::Result<Vec<Waiting>> {
    let open = super::merge_request::open(connection, project)?;
    Ok(open
        .into_iter()
        .map(|request| {
            let says = format!("Merge into {} needs permission", request.base);
            let title = request.title.as_deref().unwrap_or(&says);
            Waiting {
                merge: Some(json!({ "id": request.id, "branch": request.base })),
                ..Waiting::new("merge", Importance::Blocking, ask_key("merge", &request.session_id, &request.id), &request.project_id, Some(&request.session_id), title, says.clone(), request.at)
            }
        })
        .collect())
}

/// The open permissions and plans of every chat stopped on one, and the open
/// questions of every chat.
///
/// A permission or plan is open to answer only while the provider that asked
/// is attached, which is when its chat is `waiting_permission`
/// (`status::resolve`). A question can be answered whether or not its agent
/// still runs (`WorkbenchRegistry::answer_question`).
fn asks(connection: &Connection, project: Option<&str>) -> rusqlite::Result<Vec<Waiting>> {
    asks_of(connection, project, None)
}

/// The kind of the latest request chat `session` waits on, if any.
pub fn open_ask(connection: &Connection, session: &str) -> rusqlite::Result<Option<String>> {
    Ok(asks_of(connection, None, Some(session))?.pop().map(|ask| ask.kind))
}

fn asks_of(connection: &Connection, project: Option<&str>, session: Option<&str>) -> rusqlite::Result<Vec<Waiting>> {
    let mut statement = connection.prepare(
        "SELECT s.project_id, s.id, i.json,
                COALESCE(CASE WHEN n.since_state = chat_state(s.id) THEN n.since END, s.last_active_at)
           FROM session s
           CROSS JOIN (SELECT 'ask' AS kind UNION ALL SELECT 'question' UNION ALL SELECT 'plan') k
           CROSS JOIN transcript_item i
             ON i.session_id = s.id AND i.item_key >= k.kind || ':' AND i.item_key < k.kind || ';'
           LEFT JOIN session_notice n ON n.session_id = s.id
          WHERE (k.kind = 'question' OR chat_state(s.id) = 'waiting_permission') AND (?1 IS NULL OR s.project_id = ?1) AND (?2 IS NULL OR s.id = ?2)
          ORDER BY i.position",
    )?;
    let rows: Vec<(String, String, String, String)> = statement
        .query_map([project, session], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(project_id, session_id, json, at)| {
            let ask: Value = serde_json::from_str(&json).ok()?;
            let since = chrono::DateTime::parse_from_rfc3339(&at).map(|at| at.timestamp_millis()).unwrap_or_default();
            let (kind, title, says) = asked(&ask)?;
            let key = ask_key(kind, &session_id, ask["id"].as_str()?);
            Some(Waiting { ask: Some(ask), ..Waiting::new(kind, Importance::Blocking, key, &project_id, Some(&session_id), &title, says, since) })
        })
        .collect())
}

/// The key of what chat `session_id` asks: a `kind` of request with the id `ask`.
pub fn ask_key(kind: &str, session_id: &str, ask: &str) -> String {
    format!("{kind}:{session_id}:{ask}")
}

/// What an unanswered permission, question or plan is called, or `None` for
/// one that is settled. The words are the ones its card starts with.
fn asked(ask: &Value) -> Option<(&'static str, String, String)> {
    let named = |value: &Value| value.as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string);
    match ask["kind"].as_str()? {
        "ask" if ask["chosen"].is_null() => {
            let tool = named(&ask["toolName"]).unwrap_or_else(|| "tool".into());
            // A provider's own question comes as an ask with its words as the name.
            let says = if ask["question"] == true { tool.clone() } else { format!("Allow {tool}?") };
            Some(("permission", tool, says))
        }
        "question" if ask["answers"].is_null() && ask["unanswered"] != true => {
            let header = named(&ask["questions"][0]["header"]).or_else(|| named(&ask["questions"][0]["prompt"])).unwrap_or_else(|| "Question".into());
            // A folded pin is all the user sees of it, so it says the question
            // itself; the header is only a short tag for it.
            let says = named(&ask["questions"][0]["prompt"]).unwrap_or_else(|| format!("Question: {header}"));
            Some(("question", header, says))
        }
        // A plan with nothing to choose is only published.
        "plan" if ask["status"] == "proposed" && ask["actions"].as_array().is_some_and(|actions| !actions.is_empty()) => {
            Some(("plan", "Proposed plan".into(), "Proposed plan".into()))
        }
        _ => None,
    }
}

/// A chat that asked for a root grant: the grant, its project and chat, and
/// when it asked.
pub struct RootGrantChat {
    grant: String,
    project_id: String,
    session_id: String,
    state: String,
    at: i64,
}

pub fn root_grant_chats(connection: &Connection, project: Option<&str>) -> rusqlite::Result<Vec<RootGrantChat>> {
    let mut statement = connection.prepare_cached(
        "SELECT g.grant_id, s.project_id, g.session_id, g.state, g.at
           FROM root_grant_chat g JOIN session s ON s.id = g.session_id
          WHERE ?1 IS NULL OR s.project_id = ?1",
    )?;
    let rows = statement.query_map([project], |row| {
        Ok(RootGrantChat { grant: row.get(0)?, project_id: row.get(1)?, session_id: row.get(2)?, state: row.get(3)?, at: row.get(4)? })
    })?;
    rows.collect()
}

/// Write down which chat asked for each root grant a transcript item shows.
pub fn note_root_grants(connection: &Connection, session_id: &str, item: &Value) -> rusqlite::Result<()> {
    for widget in ["presented", "widgets"].iter().filter_map(|field| item[field].as_array()).flatten() {
        if let (Some("root-grant"), Some(id)) = (widget["type"].as_str(), widget["id"].as_str()) {
            connection
                .prepare_cached("INSERT OR IGNORE INTO root_grant_chat (grant_id, session_id, at) VALUES (?1, ?2, ?3)")?
                .execute(params![id, session_id, chrono::Utc::now().timestamp_millis()])?;
        }
    }
    Ok(())
}

/// Every root grant the root helper holds, as its card shows it.
async fn root_grants() -> Result<Vec<Value>, String> {
    let reply = tokio::task::spawn_blocking(|| {
        crate::root_grant::call_within(json!({ "op": "list" }), Some(Duration::from_secs(5)))
    })
    .await
    .map_err(|error| error.to_string())??;
    Ok(reply["grants"].as_array().cloned().unwrap_or_default())
}

/// What a grant needs of the user now, as its item's occurrence and
/// importance; `None` once it is answered no or over.
fn standing(grant: &Value) -> Option<(String, Importance)> {
    match grant["state"].as_str()? {
        "waiting" => Some(("waiting".into(), Importance::Blocking)),
        // More was asked for while it runs. The challenge names what.
        "approved" if !grant["added"].is_null() => {
            Some((format!("added:{}", grant["added"]["challenge"].as_str().unwrap_or_default()), Importance::Blocking))
        }
        "approved" => Some(("approved".into(), Importance::Ongoing)),
        _ => None,
    }
}

fn root_access(chats: &[RootGrantChat], grants: &[Value]) -> Vec<Waiting> {
    chats
        .iter()
        .filter_map(|chat| {
            let grant = grants.iter().find(|grant| grant["id"] == chat.grant.as_str())?;
            let (occurrence, importance) = standing(grant)?;
            let title = grant["title"].as_str().unwrap_or_default();
            Some(Waiting {
                grant: Some(chat.grant.clone()),
                ..Waiting::new("root-access", importance, format!("root-access:{}:{occurrence}", chat.grant), &chat.project_id, Some(&chat.session_id), title, format!("Root access: {title}"), chat.at)
            })
        })
        .collect()
}

/// How often live grants are read. `atelier sudo` and the helper's own clock
/// change them without this process hearing of it.
const ROOT_GRANT_POLL: Duration = Duration::from_secs(3);

/// Follow the root grants chats asked for, writing down each change of state,
/// which is what tells the windows and the push (`changes.rs`). Grants that
/// are over are forgotten, so with none live nothing is read.
pub fn watch_root_grants(database: ChatDb) {
    tokio::spawn(async move {
        let mut revisions = database.watch_changes();
        loop {
            revisions.borrow_and_update();
            let chats = match database.read_tasks(|store| root_grant_chats(store.connection(), None)).await {
                Ok(chats) => chats,
                Err(error) => {
                    tracing::warn!(error, "could not load the chats' root grants");
                    Vec::new()
                }
            };
            if chats.is_empty() {
                if revisions.changed().await.is_err() {
                    return;
                }
                continue;
            }
            if let Ok(grants) = root_grants().await {
                let moved: Vec<(String, Option<String>)> = chats
                    .into_iter()
                    .filter_map(|chat| {
                        let grant = grants.iter().find(|grant| grant["id"] == chat.grant.as_str());
                        let now = grant.and_then(standing).map(|(occurrence, _)| occurrence);
                        (now.as_deref() != Some(chat.state.as_str())).then_some((chat.grant, now))
                    })
                    .collect();
                if !moved.is_empty() {
                    let written = database.write_tasks(move |store| follow(store.connection(), &moved)).await;
                    if !matches!(written, Ok(Ok(()))) {
                        tracing::warn!("could not record the state of a root grant");
                    }
                }
            }
            tokio::time::sleep(ROOT_GRANT_POLL).await;
        }
    });
}

fn follow(connection: &Connection, moved: &[(String, Option<String>)]) -> rusqlite::Result<()> {
    for (grant, state) in moved {
        match state {
            Some(state) => connection.execute("UPDATE root_grant_chat SET state = ?2 WHERE grant_id = ?1", params![grant, state])?,
            None => connection.execute("DELETE FROM root_grant_chat WHERE grant_id = ?1", [grant])?,
        };
    }
    Ok(())
}

/// What has been read and announced, by key.
#[derive(Clone, Debug, Default)]
pub struct Noticed {
    pub read: bool,
    pub announced: bool,
}

pub fn noticed(connection: &Connection) -> rusqlite::Result<HashMap<String, Noticed>> {
    let mut statement = connection.prepare("SELECT key, read_at IS NOT NULL, announced_at IS NOT NULL FROM waiting_notice")?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, String>(0)?, Noticed { read: row.get(1)?, announced: row.get(2)? })))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// The user has read these items in the tray.
pub fn mark_read(connection: &Connection, keys: &[String], at: &str) -> rusqlite::Result<()> {
    for key in keys {
        connection.execute(
            "INSERT INTO waiting_notice (key, read_at) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET read_at = excluded.read_at",
            params![key, at],
        )?;
    }
    Ok(())
}

/// A device has been told about this item, or it was already waiting when
/// the watcher started and is not news.
pub fn mark_announced(connection: &Connection, key: &str, at: &str) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO waiting_notice (key, announced_at) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET announced_at = excluded.announced_at",
        params![key, at],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "waiting_tests.rs"]
mod tests;

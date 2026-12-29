//! Fills a saved chat that is opened here: its agent sends the chat again, or
//! the record that its provider keeps is read.

use std::path::{Path, PathBuf};
use std::time::Instant;

use chrono::Utc;
use serde_json::{json, Value};

use super::acp::client;
use super::actor::ChatDb;
use super::provider::reset_event;
use super::provider_reconciliation::{complete_history_choice, HistoryChoice};
use super::protocol::{record_event_id_at, Event};
use super::store::{Session, SessionPatch};
use super::{library, records, repository_trust};
use crate::provider_cli::records::{CallTimes, Records, SavedChat};
use crate::provider_cli::{self, ProviderId};

/// From this many events on, several threads type them.
const MANY_EVENTS: usize = 512;

/// Fill a chat that no agent runs for. `account` is the folder of the account
/// that it runs on.
pub async fn fill(database: ChatDb, session: Session, account: PathBuf) {
    let Some(reader) = records::of(&session.provider) else {
        return refresh_models(&database, &session).await;
    };
    let (more, times) = {
        let (session, account) = (session.clone(), account.clone());
        let look = move || {
            let record = records::find(&session.provider, &account, session.external_id.as_deref()?)?;
            let more = reader.says_more_than_the_agent(&record);
            Some((more, if more { CallTimes::new() } else { reader.call_times(&record) }))
        };
        tokio::task::spawn_blocking(look).await.ok().flatten().unwrap_or_default()
    };
    // A record that tells nothing is in a form that is not known here. The
    // agent wrote it, so it can still tell the chat.
    if more && from_record(&database, &session, &account).await == Ok(true) {
        return;
    }
    if complete_history_choice(&database, &session.id).await == Ok(HistoryChoice::Leave) {
        return;
    }
    let asked = Instant::now();
    let elsewhere = open_elsewhere(&account, &session);
    let Err(error) = ask_the_agent(&database, &session, &times, elsewhere).await else { return };
    let agent_ms = asked.elapsed().as_millis();
    let read = Instant::now();
    let _ = from_record(&database, &session, &account).await;
    tracing::warn!(
        provider = %session.provider, %error, agent_ms, record_ms = read.elapsed().as_millis(),
        "The agent could not load a saved chat, so its record was read"
    );
}

/// Ask the agent to send a saved chat again, unless its adapter has just
/// refused this account, on this endpoint or on any other. The adapter remembers
/// the refusal (`acp::client::adapter_refused_recently`), because the discovery
/// that fills the chat list runs a moment before the click that opens a chat,
/// and paying twice for the same "Authentication required" was most of an
/// 800 ms click-to-transcript against a 500 ms budget (bw-t26l.20).
async fn ask_the_agent(database: &ChatDb, session: &Session, times: &CallTimes, elsewhere: bool) -> Result<(), String> {
    if client::adapter_refused_recently(&session.provider, session.profile.as_deref()).await {
        return Err(format!("{} rejected the connection. Try again in a moment.", provider_cli::name_of(&session.provider)));
    }
    let cli = provider_cli::find(&ProviderId::stored(&session.provider))?;
    let cleared = repository_trust::look(database, cli, Path::new(&session.cwd)).await?.cleared()?;
    let loaded = client::load_history(database, session, times, elsewhere, &cleared).await;
    client::note_adapter_answer(&session.provider, session.profile.as_deref(), client::is_refusal(&loaded)).await;
    loaded
}

/// Whether the chat is open in another program, so that a call with no answer
/// yet is still running rather than over.
fn open_elsewhere(account: &Path, session: &Session) -> bool {
    let Some(id) = session.external_id.as_deref() else { return false };
    let Some(chats) = provider_cli::find(&ProviderId::stored(&session.provider)).ok().and_then(|cli| cli.terminal_chats().yes()) else {
        return false;
    };
    chats
        .open_now(&[account.to_path_buf()], Path::new("/proc"), Utc::now().timestamp_millis())
        .iter()
        .any(|open| open.id.eq_ignore_ascii_case(id))
}

/// A reopened chat lists the models that its provider serves now.
async fn refresh_models(database: &ChatDb, session: &Session) {
    let Some(cli) = provider_cli::find(&ProviderId::stored(&session.provider)).ok().filter(|cli| cli.models().one_to_start()) else {
        return;
    };
    let models = cli.availability().await.models;
    let Ok(menu) = database.steering_menu(session.id.clone()).await else { return };
    if let Some(event) = with_served_models(menu, &session.id, models) {
        let _ = database.append(event).await;
    }
}

/// A chat's menu with the models its provider serves now, when they are others
/// than it lists.
fn with_served_models(mut menu: Value, session_id: &str, models: Vec<Value>) -> Option<Event> {
    if models.is_empty() || menu["models"].as_array() == Some(&models) {
        return None;
    }
    menu["models"] = json!(models);
    menu["type"] = json!("session.menu");
    menu["sessionId"] = json!(session_id);
    menu["seq"] = json!(0);
    menu["at"] = json!(super::provider::now());
    serde_json::from_value(menu).ok()
}

/// Read a chat from its provider's record. Whether the chat has now what the
/// record says.
async fn from_record(database: &ChatDb, session: &Session, account: &Path) -> Result<bool, String> {
    let (Some(reader), Some(id)) = (records::of(&session.provider), session.external_id.as_deref()) else {
        return Ok(false);
    };
    let chat = SavedChat { session, id, account };
    let choice = complete_history_choice(database, &session.id).await?;
    if choice == HistoryChoice::Read {
        return read_whole(database, reader, chat).await;
    }
    // The choices are useful also when the messages are already stored. They do
    // not need the whole record.
    append_menu(database, session, reader.menu(chat).await?).await?;
    if choice == HistoryChoice::KeepLocal {
        database.mark_imported(session.id.clone()).await?;
        let size = records::find(&session.provider, account, id).and_then(|record| Some(record.metadata().ok()?.len()));
        follow_from(database, session, size).await?;
    }
    Ok(true)
}

async fn read_whole(database: &ChatDb, reader: &'static dyn Records, chat: SavedChat<'_>) -> Result<bool, String> {
    let session = chat.session;
    let began = Instant::now();
    let past = match reader.read(chat).await {
        Ok(Some(past)) if past.events.is_empty() => {
            append_menu(database, session, past.menu).await?;
            return Ok(false);
        }
        Ok(Some(past)) => past,
        Ok(None) => return Ok(false),
        Err(error) => {
            // The chat can still be continued, so it still has its choices.
            if let Ok(menu) = reader.menu(chat).await {
                append_menu(database, session, menu).await?;
            }
            return Err(error);
        }
    };
    let read_ms = began.elapsed().as_millis();
    // A record that names no model or effort does not say that the chat has
    // none. Reading it that way cleared what the chat had been set to
    // (bw-l4fr.2).
    let set = past.settings;
    let model = set.model.or_else(|| session.model.clone());
    let effort = set.effort.or_else(|| session.effort.clone());
    let mut pinned = json!({"type":"session.pinned", "model":model, "effort":effort});
    if let Some(mode) = &set.permission_mode {
        pinned["permissionMode"] = json!(mode);
    }
    if let Some(mode) = &set.collaboration_mode {
        pinned["collaborationMode"] = json!(mode);
    }
    let patch = SessionPatch {
        model: Some(model),
        effort: Some(effort),
        permission_mode: set.permission_mode,
        collaboration_mode: set.collaboration_mode,
        ..SessionPatch::default()
    };
    database.update_session(session.id.clone(), patch, None).await?;

    let version = reader.version();
    let mut events = Vec::with_capacity(past.events.len() + 3);
    events.push(menu_event(session, past.menu).await?);
    if database.timeline_count(session.id.clone()).await? > 0 {
        events.push(reset_event(&session.id)?);
    }
    events.push(event(session, version, pinned)?);
    events.extend(typed(session, version, past.events)?);
    let typed_ms = began.elapsed().as_millis();
    let count = events.len();
    database.append_replay(events).await?;
    tracing::info!(
        session_id = %session.id, provider = %session.provider, read_ms, events = count,
        normalize_ms = typed_ms - read_ms, store_ms = began.elapsed().as_millis() - typed_ms,
        "Read a saved chat's record"
    );
    // Said once it is read, or the next open reads the whole record again: a
    // reset, then every row dropped as one already stored, and the reset left
    // hiding the only copy, so that the chat went blank on its second open.
    // Before the followed size, which this clears.
    database.mark_imported(session.id.clone()).await?;
    follow_from(database, session, past.through).await?;
    Ok(true)
}

async fn follow_from(database: &ChatDb, session: &Session, through: Option<u64>) -> Result<(), String> {
    match through.and_then(|size| i64::try_from(size).ok()) {
        Some(size) => database.remember_followed(session.id.clone(), size).await,
        None => Ok(()),
    }
}

async fn append_menu(database: &ChatDb, session: &Session, menu: Value) -> Result<(), String> {
    database.append(menu_event(session, menu).await?).await?;
    Ok(())
}

/// A menu read from a record is the chat's menu until an agent runs for it, so
/// it lists Atelier's commands beside the provider's, as a running one does
/// (bw-zldt.2). They are added after the event has its id: a change to the
/// library is not another record.
async fn menu_event(session: &Session, mut menu: Value) -> Result<Event, String> {
    menu["type"] = json!("session.menu");
    let mut event = event(session, records::version(&session.provider), menu)?;
    let root = PathBuf::from(&session.cwd);
    let shared = tokio::task::spawn_blocking(move || library::commands_for(&root)).await.map_err(|error| error.to_string())?;
    if !shared.is_empty() {
        let mut commands = event.fields.get("commands").and_then(Value::as_array).cloned().unwrap_or_default();
        commands.retain(|command| command["execution"] != "shared");
        commands.extend(shared);
        event.fields.insert("commands".into(), json!(commands));
    }
    Ok(event)
}

/// One thing a record says, as an event of the chat. Its id is made of what it
/// says and the version of the reader, so that the same thing read twice is
/// stored once.
fn event(session: &Session, version: i64, mut value: Value) -> Result<Event, String> {
    let event_id = record_event_id_at(&value, version);
    let fields = value.as_object_mut().ok_or("An event in a record is not an object.")?;
    fields.insert(
        "providerEvent".into(),
        json!({"provider":session.provider, "threadId":session.external_id, "eventId":event_id, "delivery":"replay"}),
    );
    fields.insert("sessionId".into(), json!(session.id));
    fields.insert("seq".into(), json!(0));
    fields.entry("at").or_insert_with(|| json!(session.last_active_at));
    serde_json::from_value(value).map_err(|error| error.to_string())
}

/// The events of a whole chat. A long one has thousands, and none of them needs
/// another, so several threads share the work (bw-t26l.20).
fn typed(session: &Session, version: i64, mut values: Vec<Value>) -> Result<Vec<Event>, String> {
    values.retain(Value::is_object);
    let threads = std::thread::available_parallelism().map_or(1, |threads| threads.get()).min(8);
    if threads == 1 || values.len() < MANY_EVENTS {
        return values.into_iter().map(|value| event(session, version, value)).collect();
    }
    let share = values.len().div_ceil(threads);
    // Split, never copied: these values carry whole messages.
    let mut shares = Vec::with_capacity(threads);
    while !values.is_empty() {
        let rest = values.split_off(share.min(values.len()));
        shares.push(std::mem::replace(&mut values, rest));
    }
    std::thread::scope(|scope| {
        let working: Vec<_> = shares
            .into_iter()
            .map(|share| scope.spawn(move || share.into_iter().map(|value| event(session, version, value)).collect::<Result<Vec<_>, _>>()))
            .collect();
        let mut all = Vec::new();
        for share in working {
            all.extend(share.join().map_err(|_| "Typing the events of a record failed.")??);
        }
        Ok(all)
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::workbench::protocol::EventKind;

    fn saved(provider: &str, external_id: &str) -> Session {
        Session {
            id: "chat-1".into(),
            provider: provider.into(),
            external_id: Some(external_id.into()),
            project_id: "project-1".into(),
            project_path: "/project".into(),
            cwd: "/project".into(),
            model: Some("gpt-5".into()),
            permission_mode: "on-request".into(),
            effort: Some("high".into()),
            collaboration_mode: None,
            profile: None,
            title: Some("Imported chat".into()),
            state: "idle".into(),
            origin: "terminal".into(),
            created_at: "2026-08-31T00:00:00Z".into(),
            last_active_at: "2026-08-31T00:00:00Z".into(),
            last_spoke_at: None,
            begun_by: None,
            named_by_owner: false,
            auto_approve: false,
            parent_session_id: None,
            workers: None,
        }
    }

    async fn stored(session: &Session) -> (TempDir, ChatDb) {
        let folder = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&folder.path().join("workbench.db")).unwrap();
        database.create_session(session.clone()).await.unwrap();
        (folder, database)
    }

    /// An account with one Claude chat that has these rows.
    fn account_with(chat: &str, rows: &[Value]) -> TempDir {
        let account = tempfile::tempdir().unwrap();
        let project = account.path().join("projects/a-project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join(format!("{chat}.jsonl")), rows.iter().map(|row| format!("{row}\n")).collect::<String>()).unwrap();
        account
    }

    /// Reading a record's silence as a clearing wiped the effort the chat had
    /// been set to, and emptied its effort menu with it (bw-l4fr.2).
    #[tokio::test]
    async fn a_silent_record_does_not_clear_what_the_chat_was_set_to() {
        let id = "11111111-2222-3333-4444-555555555555";
        // One ordinary turn. It names a model, because a record always does,
        // and says nothing about the effort or the permission mode.
        let account = account_with(
            id,
            &[
                json!({"type":"user","uuid":"u1","parentUuid":null,"message":{"role":"user","content":"What is the effort here?"}}),
                json!({"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"id":"turn-1","model":"claude-from-the-record","content":[{"type":"text","text":"It is whatever you set."}]}}),
            ],
        );
        let mut session = saved("claude", id);
        session.permission_mode = "bypassPermissions".into();
        session.model = Some("a-model-the-user-picked".into());
        let (_folder, database) = stored(&session).await;

        from_record(&database, &session, account.path()).await.unwrap();

        let after = database.get_session(session.id.clone()).await.unwrap().expect("the chat is still there");
        assert_eq!(after.effort.as_deref(), Some("high"), "a record that names no effort cleared the one the chat was set to");
        assert_eq!(after.permission_mode, "bypassPermissions", "a record that names no mode cleared the one the chat was set to");
        assert_eq!(after.model.as_deref(), Some("claude-from-the-record"));

        // The chips are told the same, not a null that leaves them on the
        // default until something else corrects them.
        let events = database.events_since(session.id.clone(), 0).await.unwrap();
        let pinned = events.iter().find(|event| event.kind == EventKind::SessionPinned).expect("reading a record pins what the chat runs as");
        assert_eq!(pinned.fields["effort"], "high");
        assert!(!pinned.fields.contains_key("permissionMode"));
        assert!(!pinned.fields.contains_key("collaborationMode"));
    }

    /// Reading never said that it had read, so each open read the record again,
    /// and the chat went blank on its second open.
    #[tokio::test]
    async fn a_saved_claude_chat_opened_twice_is_read_once_and_stays_drawn() {
        let id = "22222222-3333-4444-5555-666666666666";
        let account = account_with(
            id,
            &[
                json!({"type":"user","uuid":"u1","parentUuid":null,"message":{"role":"user","content":"Hello"}}),
                json!({"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"id":"turn-1","model":"m","content":[{"type":"text","text":"Hi there."}]}}),
            ],
        );
        let session = saved("claude", id);
        let (_folder, database) = stored(&session).await;

        for _ in 0..2 {
            from_record(&database, &session, account.path()).await.unwrap();
        }

        assert!(database.imported_by(session.id.clone()).await.unwrap().is_some(), "reading the record did not say it was read");
        let events = database.events_since(session.id.clone(), 0).await.unwrap();
        assert!(!events.iter().any(|event| event.kind == EventKind::TranscriptReset), "the second open read the record again and reset the chat");
        assert!(events.iter().any(|event| event.kind == EventKind::MessageCompleted), "the chat's messages are not there after two opens");
    }

    #[tokio::test]
    async fn imported_menu_is_live_and_refreshable() {
        let session = saved("codex", "thread-1");
        let (_folder, database) = stored(&session).await;
        let menu = json!({
            "models": [{"id": "gpt-5", "label": "GPT-5"}],
            "permissionModes": [{"id": "on-request", "label": "Ask"}],
            "efforts": [{"id": "high", "label": "High"}]
        });

        append_menu(&database, &session, menu.clone()).await.unwrap();
        append_menu(&database, &session, menu).await.unwrap();
        assert_eq!(database.events_since(session.id.clone(), 0).await.unwrap().len(), 1);

        append_menu(&database, &session, json!({"models": [{"id": "gpt-6", "label": "GPT-6"}]})).await.unwrap();
        let events = database.events_since(session.id.clone(), 0).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].fields["models"][0]["id"], "gpt-6");
    }

    #[tokio::test]
    async fn imported_settings_are_durable_visible_and_deduplicated() {
        let session = saved("codex", "thread-1");
        let (_folder, database) = stored(&session).await;
        let pinned = json!({"type":"session.pinned", "model":"gpt-5.4", "permissionMode":"never", "collaborationMode":"plan"});

        for _ in 0..2 {
            database.append(event(&session, 11, pinned.clone()).unwrap()).await.unwrap();
        }

        let events = database.events_since(session.id, 0).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, EventKind::SessionPinned);
        let view = crate::workbench::projection::fold_all(&events).view;
        assert_eq!(view["model"], "gpt-5.4");
        assert_eq!(view["permissionMode"], "never");
        assert_eq!(view["collaborationMode"], "plan");
    }

    #[test]
    fn a_reopened_chat_lists_the_models_served_now_only_when_there_are_others() {
        let menu = json!({
            "models":[{"value":"ollama::old","displayName":"old"}],
            "permissionModes":["on-request"], "currentMode":"on-request",
            "commands":[], "skills":[], "agentDefinitions":[], "agentControls":[],
            "efforts":[], "collaborationModes":[], "configOptions":[]
        });
        assert!(with_served_models(menu.clone(), "local-1", Vec::new()).is_none());
        assert!(with_served_models(menu.clone(), "local-1", menu["models"].as_array().unwrap().clone()).is_none());
        let event = with_served_models(menu, "local-1", vec![json!({"value":"ollama::new","displayName":"new"})]).unwrap();
        assert_eq!(event.fields["models"][0]["value"], "ollama::new");
    }

    /// A long chat is typed by several threads, and its events keep their
    /// order.
    #[test]
    fn a_long_chat_keeps_its_order() {
        let session = saved("codex", "thread-1");
        let values = (0..2_000).map(|n| json!({"type":"notice", "text":n.to_string()})).collect();
        let events = typed(&session, 11, values).unwrap();
        assert!(events.iter().enumerate().all(|(n, event)| event.fields["text"] == n.to_string()));
        assert_eq!(events.len(), 2_000);
    }

    /// The same words read twice are one event, whichever way they came.
    #[test]
    fn one_line_of_a_record_has_one_id() {
        let session = saved("claude", "outside");
        let source = json!({"type":"notice", "text":"Hello", "at":"2026-09-01T00:00:00Z"});
        let read = event(&session, records::version("claude"), source.clone()).unwrap();
        assert_eq!(read.fields["providerEvent"]["eventId"], json!(crate::workbench::protocol::provider_record_event_id("claude", &source)));
        assert_eq!(read.fields["providerEvent"]["threadId"], "outside");
        assert_eq!(read.fields["at"], "2026-09-01T00:00:00Z");
    }
}

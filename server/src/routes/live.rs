//! One stream for a whole browser window.
//!
//! A window used to open a permanent connection per feed: the server's own
//! stream from the top bar and the open chat. A browser allows six connections to one
//! address across every window it has, and a stream never ends — so two or
//! three windows of the app spent the whole budget, and every ordinary read
//! then queued behind streams that would never give a slot back. That is what
//! a screen stuck on loading was, and why reloading it worked: a reload frees
//! that window's streams, and the reads go out before the streams reopen
//! (bw-zkh4).
//!
//! So the fanning-in happens here instead. This route takes what the window is
//! watching and reads the server's two streams
//! over its own connections — server to server, where no six-connection budget
//! applies — handing the browser one stream with every event tagged by the
//! feed it came from.
//!
//! The tags, which are the contract with `src/workbench/live-wire.ts`:
//!
//! | tag              | what it carries                                    |
//! |------------------|----------------------------------------------------|
//! | `server`         | the server's version, first on every connection    |
//! | `workbench`      | one frame of the server's all-sessions stream      |
//! | `chat`           | one event in the open chat                         |
//! | `chat.snapshot`  | the open chat's conversation as it stands          |
//! | `chat.error`     | a readable snapshot failure while retrying          |
//! | `bootstrap`      | dependency installation progress                   |
//! | `update`         | how far the running update has got                 |
//! | `changes`        | what changed among the things a window has copied  |
//! | `git`            | this repository's git directory moved              |
//! | `fs`             | files moved in the folder a file tree draws        |
//!
//! A named upstream event keeps its name after the tag, which is where
//! `chat.snapshot` comes from: the server names that frame `snapshot`.

use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Query,
    },
    response::{
        sse::{Event, Sse},
        IntoResponse, Response,
    },
    Extension,
};
use futures::{sink::SinkExt, stream::StreamExt};
use serde::{Deserialize, Serialize};
use std::{
    convert::Infallible,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use super::environment::BootstrapBus;
use super::workbench;
use crate::workbench::handback::record_event;
use crate::workbench::provider::reset_event;
use crate::workbench::records;

/// One thing a feed said, and which feed said it.
///
/// Every feed this route fans in writes these, and the two ways out of here
/// dress them differently: a WebSocket sends the whole thing as one JSON
/// object, an event stream sends the data with the tag as the event's name.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Tagged {
    /// The feed it belongs to. `None` on a connection carrying one feed only,
    /// where naming it would say nothing (watch.rs).
    pub tag: Option<String>,
    /// Which chat produced this frame. Chat data is never routed by whichever
    /// conversation the browser happens to call current when it arrives.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// What the feed said, exactly as it said it.
    pub data: String,
}
impl Tagged {
    pub(super) fn new(tag: Option<&str>, data: String) -> Self {
        Tagged {
            tag: tag.map(str::to_string),
            scope: None,
            data,
        }
    }

    fn scoped(tag: &str, scope: &str, data: String) -> Self {
        Tagged {
            tag: Some(tag.to_string()),
            scope: Some(scope.to_string()),
            data,
        }
    }

    /// The same thing on an event stream, where the tag is the event's name.
    pub(super) fn as_event(&self) -> Event {
        let said = Event::default().data(self.data.clone());
        match &self.tag {
            Some(tag) => said.event(tag),
            None => said,
        }
    }

    /// The same thing on a WebSocket, where nothing names a frame for us.
    fn as_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// What this window is watching. Everything is optional, and a window pays
/// only for what it asks for.
#[derive(Debug, Deserialize, Default)]
pub struct LiveParams {
    /// The chat that is open, if one is.
    pub chat: Option<String>,
    /// The last chat event this window has already drawn, so a re-ask never
    /// folds a conversation onto itself.
    pub since: Option<u64>,
    /// Whether anything on screen reads the server's all-sessions feed.
    pub workbench: Option<String>,
    /// Whether anything on screen keeps a copy of tasks, grids, workflow
    /// runs or what waits on the user (src/workbench/synced.ts).
    pub changes: Option<String>,
    /// The last change revision this window has heard, so a window coming
    /// back is told exactly what changed while it was away.
    pub changes_from: Option<i64>,
    /// Whether this screen is showing dependency installation progress.
    pub bootstrap: Option<String>,
    /// Whether anything on screen is watching an update run — the About
    /// section, or the notice that offers the update.
    pub update: Option<String>,
    /// The repository the Git panel is open on, if it is open. One at a time:
    /// the panel is drawn beside one chat, and a chat has one project
    /// (src/workbench/git-view.tsx, bw-8nwh.2).
    pub git: Option<String>,
    /// The folder an open file tree is drawn from, absolute. One at a time,
    /// for the same reason the repository is: the Files tab shows one project
    /// or one of its worktrees (src/workbench/live-wire.ts, bw-g3o3.3).
    pub fs: Option<String>,
    /// `gzip` when the window can unpack a compressed frame. Frames over a
    /// kilobyte are then sent gzipped; a window that does not ask — one loaded
    /// before this, or curl — is sent text as it always was.
    pub pack: Option<String>,
}

/// Whether a query flag was written as a yes.
fn asked(flag: &Option<String>) -> bool {
    matches!(
        flag.as_deref(),
        Some("1") | Some("true") | Some("yes") | Some("on")
    )
}

/// Feed the combined browser connection from the in-process database. This is
/// the one app-wide feed; nothing else streams every chat.
async fn send_native_watch_snapshot(
    state: &workbench::WorkbenchState,
    tx: &mpsc::Sender<Tagged>,
) -> Option<serde_json::Value> {
    let sessions = workbench::session_summaries(state.database(), None)
        .await
        .ok()?;
    let holds = serde_json::to_value(state.external_sessions().await).ok()?;
    for frame in [
        serde_json::json!({"kind":"snapshot","sessions":sessions}),
        serde_json::json!({"kind":"running","sessions":holds}),
        crate::workbench::usage_stop::stopped_frame(),
    ] {
        tx.send(Tagged::new(Some("workbench"), frame.to_string()))
            .await
            .ok()?;
    }
    Some(holds)
}

async fn relay_native_watch(state: workbench::WorkbenchState, tx: mpsc::Sender<Tagged>) {
    let mut updates = state.database().subscribe_all();
    let (mut polls, _poll_lease) = state.watch_poll_subscription().await;
    let Some(_) = send_native_watch_snapshot(&state, &tx).await else {
        return;
    };
    loop {
        tokio::select! {
        polled = polls.recv() => match polled {
            Ok(frame) => if tx.send(Tagged::new(Some("workbench"), frame.to_string())).await.is_err() { return; },
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                if send_native_watch_snapshot(&state, &tx).await.is_none() { return; }
            },
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        },
        received = updates.recv() => match received {
            Ok(update) => {
                // A batch of a chat's history changes that chat's row and no
                // other: send its row, not every chat's again (it was sent
                // for every batch, each one reading every chat ever kept).
                if update.batch_from.is_some() {
                    match workbench::session_summary(state.database(), &update.session_id).await {
                        Ok(Some(session)) => {
                            let frame = serde_json::json!({"kind":"row","session":session});
                            if tx.send(Tagged::new(Some("workbench"), frame.to_string())).await.is_err() { return; }
                        }
                        Ok(None) => {}
                        Err(_) => if send_native_watch_snapshot(&state, &tx).await.is_none() { return; },
                    }
                    continue;
                }
                // What the chat is called now is the database's to say: a
                // title the user chose stays when the agent sends another.
                let titled = update.event.kind == crate::workbench::protocol::EventKind::SessionPinned
                    && update.event.fields.get("title").is_some_and(serde_json::Value::is_string);
                if titled || update.event.kind == crate::workbench::protocol::EventKind::SessionStarted {
                    if let Ok(Some(session)) = state.database().get_session(update.session_id.clone()).await {
                        let name = crate::workbench::chat_name::name_session(&session);
                        let frame = serde_json::json!({"kind":"opened","session":{
                            "name":name,
                            "id":session.id,"provider":session.provider,"externalId":session.external_id,
                            "projectId":session.project_id,"projectPath":session.project_path,"cwd":session.cwd,
                            "model":session.model,"permissionMode":session.permission_mode,"autoApprove":session.auto_approve,"effort":session.effort,
                            "collaborationMode":session.collaboration_mode,"title":session.title,"state":session.state,
                            "origin":session.origin,"createdAt":session.created_at,"lastActiveAt":session.last_active_at,
                            "lastSpokeAt":session.last_spoke_at,"activity":"","busySince":serde_json::Value::Null
                        }});
                        if tx.send(Tagged::new(Some("workbench"), frame.to_string())).await.is_err() { return; }
                    }
                }
                let frame = serde_json::json!({"kind":"event","event":update.event});
                if tx
                    .send(Tagged::new(Some("workbench"), frame.to_string()))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            // A complete-history import can publish tens of thousands of
            // events in one actor turn. If the bounded all-chat receiver falls
            // behind that burst, replace its summaries and live ownership in
            // one shot; silently continuing can strand a newly discovered
            // external chat or its final rich state until the page reloads.
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                if send_native_watch_snapshot(&state, &tx).await.is_none() { return; }
            },
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        }}
    }
}

/// Tell a window what changed among the things it keeps copies of, from the
/// revision it last heard until it goes away (workbench/changes.rs).
///
/// Nothing here can be lost. The revision is a watch, which holds only the
/// newest value, and what changed since the window's place is read from the
/// database each time. A window too slow to read is not dropped from: while
/// it catches up the revision moves on, and its next frame names everything
/// that changed in between, each thing once.
///
/// A window that names no place, or a place this database never reached
/// (one restored from a backup), cannot be caught up change by change: it is
/// told to read everything again (`reset`), from the latest revision.
pub(super) async fn relay_changes(state: workbench::WorkbenchState, from: Option<i64>, tx: mpsc::Sender<Tagged>) {
    let mut revisions = state.database().watch_changes();
    let now = *revisions.borrow_and_update();
    let mut told = match from {
        Some(from) if from <= now => from,
        _ => {
            let frame = serde_json::json!({"rev": now, "reset": true});
            if tx.send(Tagged::new(Some("changes"), frame.to_string())).await.is_err() {
                return;
            }
            now
        }
    };
    loop {
        let now = *revisions.borrow_and_update();
        if now > told {
            match state.database().changes_since(told).await {
                Ok(changed) => {
                    let rev = changed.iter().map(|change| change.rev).max().unwrap_or(now).max(now);
                    let frame = serde_json::json!({"rev": rev, "changed": changed});
                    if tx.send(Tagged::new(Some("changes"), frame.to_string())).await.is_err() {
                        return;
                    }
                    told = rev;
                    continue;
                }
                // Asked again at the next change; the window's place stands.
                Err(error) => tracing::warn!(error, "could not read what changed"),
            }
        }
        if revisions.changed().await.is_err() {
            return;
        }
    }
}

#[derive(Clone, Copy)]
struct SentSnapshot {
    watermark: i64,
    awaiting_history: bool,
}

async fn send_chat_snapshot(
    state: &workbench::WorkbenchState,
    session_id: &str,
    tx: &mpsc::Sender<Tagged>,
    opening: bool,
) -> Result<SentSnapshot, String> {
    let started = std::time::Instant::now();
    state.reconcile_status(session_id).await?;
    let reconciled = started.elapsed();
    let mut snapshot = workbench::snapshot(state, session_id)
        .await
        .map_err(|error| format!("Could not load this conversation: {error}"))?;
    tracing::info!(
        session_id,
        status_ms = reconciled.as_millis(),
        snapshot_ms = (started.elapsed() - reconciled).as_millis(),
        "chat snapshot built"
    );
    let watermark = snapshot["lastSeq"].as_i64().unwrap_or_default();
    let awaiting_history = snapshot["state"] == "dormant"
        && snapshot["items"].as_array().is_some_and(Vec::is_empty);
    if awaiting_history {
        snapshot["historyPending"] = serde_json::json!(opening);
    }
    tx.send(Tagged::scoped(
        "chat.snapshot",
        session_id,
        snapshot.to_string(),
    ))
    .await
    .map_err(|_| "conversation reader closed".to_string())?;
    Ok(SentSnapshot { watermark, awaiting_history })
}

/// A transient database or projection failure must neither disappear nor
/// strand the browser on an eternal loading shell. Say what failed, then keep
/// retrying the bounded snapshot while the window is still listening.
async fn recover_chat_snapshot(
    state: &workbench::WorkbenchState,
    session_id: &str,
    tx: &mpsc::Sender<Tagged>,
    opening: bool,
) -> Option<SentSnapshot> {
    loop {
        match send_chat_snapshot(state, session_id, tx, opening).await {
            Ok(watermark) => return Some(watermark),
            Err(error) => {
                tracing::warn!(session_id, error, "bounded chat snapshot failed; retrying");
                if tx
                    .send(Tagged::scoped(
                        "chat.error",
                        session_id,
                        serde_json::json!({"error":error}).to_string(),
                    ))
                    .await
                    .is_err()
                {
                    return None;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }
}

/// Follow one provider record into the durable event stream. Browser windows
/// never receive from this task directly: they all consume the same committed
/// per-session broadcast, so one normalization cannot be delivered twice.
///
/// Started by a browser opening the chat, and by the watch poller for a chat
/// somebody else is working in right now whether or not anybody is looking at
/// it (workbench.rs, `keep_following_the_worked_in`).
pub(crate) async fn follow_native_record(
    state: workbench::WorkbenchState,
    session_id: String,
    control: Arc<workbench::ChatFollowControl>,
) {
    let followed = state
        .database()
        .get_session(session_id.clone())
        .await
        .ok()
        .flatten()
        .and_then(|session| {
            let record = records::find(&session.provider, &state.account_dir(&session), session.external_id.as_deref()?)?;
            let reader = records::of(&session.provider)?;
            Some((session, record, reader))
        });
    let Some((session, record, reader)) = followed else {
        state.finish_chat_follow(&session_id, &control).await;
        return;
    };
    // A driver that died with the last run of the server left its stretch
    // ahead of the cursor; it is handed back before this reads from there.
    state.hand_back_if_orphaned(&session.id).await;
    // With no cursor, a follower starts at the record's end, except beside a
    // driver: there it starts where the driver began, so a note already in
    // the driver's stretch is not skipped.
    let followed_to = match state.database().followed_to(session_id.clone()).await {
        Ok(Some(at)) => Some(at),
        _ => state
            .database()
            .driven_from(session_id.clone())
            .await
            .ok()
            .flatten(),
    };
    let mut tail = crate::workbench::external::LineTail::new(&record);
    match followed_to {
        Some(at) => tail.seek(at.max(0) as u64),
        None => tail.to_end(),
    }
    // Starting one can read through the whole record, which is hundreds of
    // megabytes on a long chat; that is file work, kept off the async workers.
    let driven_here = state.database().was_driven_here(session.id.clone()).await.unwrap_or(true);
    let Ok(mut follower) = tokio::task::spawn_blocking(move || reader.follow(&record, driven_here)).await else {
        state.finish_chat_follow(&session_id, &control).await;
        return;
    };
    let mut record_tick = tokio::time::interval(Duration::from_millis(250));
    // Where the record was last remembered as read to. A tick that read nothing
    // new has nothing to remember, and writing the same number four times a
    // second is a database write per chat per quarter second (bw-fbzd.5).
    let mut remembered: Option<i64> = None;
    let mut was_supervised = false;

    loop {
        tokio::select! {
        _ = control.stopped() => break,
        _ = record_tick.tick() => {
            // A native driver is the sole live source for the conversation
            // while Atelier owns the provider, so beside one this follower
            // reads the record only for what the wire never carries, such as
            // the ending of a command that the chat left running
            // (workbench/handback.rs), and keeps its place, so nothing the
            // driver wrote is read again as new once it goes (bw-6n29).
            //
            // The registry counts a driver as running until its process is
            // closed and its stretch handed back. The first tick after that
            // reads the same way once more: this follower may have read part
            // of the stretch before the driver went, and the rest is still
            // the driver's.
            let supervised = state.is_supervising(&session.id).await;
            let beside_a_driver = supervised || was_supervised;
            was_supervised = supervised;
            if beside_a_driver {
                match reader.notes().yes() {
                    None => {
                        tail.to_end();
                        follower.forget();
                    }
                    Some(notes) => {
                        let Ok(growth) = tail.grown() else { continue; };
                        if growth.rewritten { follower.forget(); continue; }
                        let rows: Vec<serde_json::Value> = growth.lines.iter()
                            .filter(|line| notes.in_line(line))
                            .filter_map(|line| serde_json::from_str(line).ok())
                            .collect();
                        for note in notes.read(&rows) {
                            if let Some(event) = record_event(&session.provider, &session.id, session.external_id.as_deref(), note) {
                                let _ = state.database().append(event).await;
                            }
                        }
                    }
                }
                let at = tail.through_line() as i64;
                if Some(at) != remembered {
                    let _ = state.database().remember_followed(session.id.clone(), at).await;
                    remembered = Some(at);
                }
                continue;
            }
            let mut growth = tail.grown().unwrap_or_default();
            if growth.rewritten {
                growth.lines.clear();
                if state.database().was_driven_here(session.id.clone()).await.unwrap_or(true) {
                    tail.to_end();
                } else {
                    if let Ok(reset) = reset_event(&session.id) {
                        let _ = state.database().append(reset).await;
                    }
                    tail.seek(0);
                    follower.start_again();
                }
            }
            // This too can read whole records.
            let read = tokio::task::spawn_blocking(move || {
                let events = follower.read(growth.lines);
                (follower, events)
            });
            let events;
            (follower, events) = match read.await {
                Ok(read) => read,
                Err(error) => {
                    tracing::warn!(%error, chat = %session_id, "stopped following a chat's record");
                    break;
                }
            };
            for value in events {
                let Some(event) = record_event(&session.provider, &session.id, session.external_id.as_deref(), value) else { continue };
                if let Ok(Some(event)) = state.database().append(event).await {
                    state.registry().read_elsewhere(&event).await;
                }
            }
            let at = tail.through_line() as i64;
            if Some(at) != remembered {
                let _ = state.database().remember_followed(session.id.clone(), at).await;
                remembered = Some(at);
            }
        }}
    }
    state.finish_chat_follow(&session_id, &control).await;
}

/// Feed one open chat into `/api/live` without a loopback HTTP hop.
async fn relay_native_chat(
    state: workbench::WorkbenchState,
    session_id: String,
    since: i64,
    mut updates: tokio::sync::broadcast::Receiver<crate::workbench::actor::SessionUpdate>,
    prepared_watermark: Option<SentSnapshot>,
    tx: mpsc::Sender<Tagged>,
) {
    // The stored bounded page is the click's critical path. Send it before
    // reconciling provider files or healing stale state; those operations
    // append onto the subscribed live tail and must never hold first paint.
    let opening_watermark = if prepared_watermark.is_some() {
        prepared_watermark
    } else if since == 0 {
        let Some(sent) = recover_chat_snapshot(&state, &session_id, &tx, true).await else {
            return;
        };
        Some(sent)
    } else {
        None
    };
    // A copied URL and a sidebar click are the same cold read. This is
    // reconciled immediately after its opening page. Any healed state or
    // imported provider history arrives through `updates`; a resumed wire
    // already reconciled this chat and must not start another import.
    if since == 0 {
        // In a task of its own: opening another chat drops this relay, and the
        // import has to run to its end all the same.
        let (looking, looked) = (state.clone(), session_id.clone());
        let _ = tokio::spawn(async move { looking.looked_at(&looked).await }).await;
    }
    let (_follow_lease, start_follower) = state.chat_follow_subscription(&session_id).await;
    if let Some(control) = start_follower {
        let follow_state = state.clone();
        let followed_session = session_id.clone();
        tokio::spawn(async move {
            follow_native_record(follow_state, followed_session, control).await;
        });
    }
    // A window that comes back after a moment away says the last seq it
    // has. If the chat has moved on since, it is sent the chat's newest page
    // again: what it missed is in the stored items, not in a list of events.
    let mut watermark;
    if let Some(sent) = opening_watermark {
        watermark = sent.watermark;
    } else {
        match state.database().newest_seq(session_id.clone()).await {
            Ok(newest) if newest == since => {
                watermark = since;
                if tx.send(Tagged::scoped("chat.current", &session_id, since.to_string())).await.is_err() {
                    return;
                }
            }
            _ => {
                let Some(sent) = recover_chat_snapshot(&state, &session_id, &tx, false).await else {
                    return;
                };
                watermark = sent.watermark;
            }
        }
    }
    // A newly discovered chat can have no stored events yet. The initial
    // snapshot is provisional until its import commits or finishes empty.
    // Keep delivering live events while the history reader runs.
    let mut opening_empty = opening_watermark.is_some_and(|page| page.awaiting_history);
    let ready = state.registry().history_ready(&session_id);
    tokio::pin!(ready);
    loop {
        tokio::select! {
        _ = &mut ready, if opening_empty => {
            opening_empty = false;
            // The import can commit before its broadcast is read here.
            if state.database().newest_seq(session_id.clone()).await.ok() != Some(watermark) {
                let Some(sent) = recover_chat_snapshot(&state, &session_id, &tx, false).await else { return; };
                watermark = sent.watermark;
            }
            if tx.send(Tagged::scoped("chat.current", &session_id, watermark.to_string())).await.is_err() {
                return;
            }
        }
        received = updates.recv() => match received {
            Ok(crate::workbench::actor::SessionUpdate::ReplayCommitted { through, .. }) => {
                if through <= watermark { continue; }
                let Some(sent) = recover_chat_snapshot(&state, &session_id, &tx, false).await else { return; };
                watermark=sent.watermark;
            }
            Ok(crate::workbench::actor::SessionUpdate::Event(event)) => {
                let seq = event.fields.get("seq").and_then(serde_json::Value::as_i64).unwrap_or_default();
                if seq <= watermark { continue; }
                // A replay import is committed and published as one batch. If
                // this receiver falls behind that burst, replace its bounded
                // newest page instead of streaming thousands of stale rows or
                // silently accepting a hole in the durable sequence.
                if seq > watermark.saturating_add(1) {
                    let Some(sent) = recover_chat_snapshot(&state, &session_id, &tx, false).await else { return; };
                    watermark=sent.watermark;
                    continue;
                }
                let Ok(data) = serde_json::to_string(&event) else {
                    continue;
                };
                if tx
                    .send(Tagged::scoped("chat", &session_id, data))
                    .await
                    .is_err()
                {
                    return;
                }
                watermark=seq;
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                let Some(sent) = recover_chat_snapshot(&state, &session_id, &tx, false).await else { return; };
                watermark=sent.watermark;
            },
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        }}
    }
}

/// One connection carrying every feed this window needs.
pub async fn live(
    Extension(native): Extension<workbench::WorkbenchState>,
    Extension(bootstrap): Extension<BootstrapBus>,
    Extension(updating): Extension<crate::routes::update_run::UpdateWatch>,
    Query(params): Query<LiveParams>,
    upgrade: Option<WebSocketUpgrade>,
) -> Response {
    let (tx, rx) = mpsc::channel::<Tagged>(100);
    // First, so a window still running an older front end reloads before it
    // is told anything that front end may not understand.
    let version = serde_json::json!({"version": env!("CARGO_PKG_VERSION"), "chatSwitch": true});
    let _ = tx.send(Tagged::new(Some("server"), version.to_string())).await;

    // Reserve and construct the selected chat before starting lower-priority
    // board and sidebar snapshots. All of those reads share one SQLite actor;
    // racing them let a fresh sidebar projection sit in front of the click.
    let prepared_chat = if let Some(chat) = params.chat.filter(|c| !c.is_empty()) {
        let since = params.since.unwrap_or(0) as i64;
        let updates = native.database().subscribe_session(&chat);
        let watermark = if since == 0 {
            let started = std::time::Instant::now();
            match send_chat_snapshot(&native, &chat, &tx, true).await {
                Ok(watermark) => {
                    tracing::info!(session_id = %chat, elapsed_ms = started.elapsed().as_millis(), "priority chat snapshot ready");
                    Some(watermark)
                }
                Err(error) => {
                    tracing::warn!(session_id = %chat, error, "priority chat snapshot failed; relay will retry");
                    None
                }
            }
        } else {
            None
        };
        Some((chat, since, updates, watermark))
    } else {
        None
    };

    // The Git panel, while it is on screen: its repository's git directory
    // watched, so a commit or a push made in a terminal reaches the counts the
    // panel is drawing without anybody pressing refresh (bw-8nwh.2).
    if let Some(repo) = params.git.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        let repo = PathBuf::from(repo);
        let tx = tx.clone();
        tokio::spawn(async move {
            super::git_watch::watch_repo(repo, tx, Some("git")).await;
        });
    }

    // The Files tab, while it is on screen: the folder it is drawing watched,
    // so a file written from a terminal or by an agent appears in the tree
    // without anybody reopening the folder (bw-g3o3.3).
    if let Some(root) = params.fs.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        let root = PathBuf::from(root);
        let tx = tx.clone();
        tokio::spawn(async move {
            super::fs_watch::watch_folder(root, tx, Some("fs")).await;
        });
    }

    if asked(&params.workbench) {
        tokio::spawn(relay_native_watch(native.clone(), tx.clone()));
    }

    if asked(&params.changes) {
        tokio::spawn(relay_changes(native.clone(), params.changes_from, tx.clone()));
    }

    if asked(&params.bootstrap) {
        let mut updates = bootstrap.0.subscribe();
        let bootstrap_tx = tx.clone();
        tokio::spawn(async move {
            loop {
                match updates.recv().await {
                    Ok(value) => {
                        if bootstrap_tx
                            .send(Tagged::new(Some("bootstrap"), value.to_string()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                }
            }
        });
    }

    // An update carries its own state, not just its changes: a screen that
    // opens halfway through one has to draw where it has got to, and the next
    // chunk might be a second away. The state as it stands goes first, then
    // every change after it (routes/update_run.rs).
    if asked(&params.update) {
        let mut changes = updating.watch();
        let opening = updating.now().await;
        let update_tx = tx.clone();
        tokio::spawn(async move {
            let say = |run: &crate::routes::update_run::UpdateRun| {
                serde_json::to_string(run).unwrap_or_default()
            };
            if update_tx
                .send(Tagged::new(Some("update"), say(&opening)))
                .await
                .is_err()
            {
                return;
            }
            loop {
                match changes.recv().await {
                    Ok(run) => {
                        if update_tx
                            .send(Tagged::new(Some("update"), say(&run)))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    // A screen too slow to keep up is caught up to the newest
                    // state rather than dropped: a progress bar only ever
                    // wants the latest figure, never the ones it missed.
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                }
            }
        });
    }

    // One relay owns the ordered chat frames. A switch cancels the old
    // subscription before acknowledging the new one on the same queue.
    let (select_chat, mut selections) = tokio::sync::watch::channel(None::<ChatSelection>);
    let interactive = upgrade.is_some();
    if interactive || prepared_chat.is_some() {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut selected = prepared_chat;
            loop {
                let relay = async {
                    if let Some((chat, since, updates, watermark)) = selected.take() {
                        relay_native_chat(native.clone(), chat, since, updates, watermark, tx.clone()).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                };
                if !interactive {
                    relay.await;
                    return;
                }
                tokio::select! {
                    _ = tx.closed() => return,
                    changed = selections.changed() => if changed.is_err() { return; },
                    _ = relay => if selections.changed().await.is_err() { return; },
                }
                let Some(next) = selections.borrow_and_update().clone() else { return };
                if tx.send(Tagged::new(Some("chat.selected"), next.request.to_string())).await.is_err() {
                    return;
                }
                selected = next.chat.map(|id| {
                    let updates = native.database().subscribe_session(&id);
                    (id, next.since, updates, None)
                });
            }
        });
    }
    drop(tx);

    match upgrade {
        Some(upgrade) => {
            let gzip = params.pack.as_deref() == Some("gzip");
            upgrade.on_upgrade(move |socket| carry(socket, rx, gzip, select_chat))
        }
        // Nothing in the app asks this way any more. It is kept because a
        // stream is what a person with curl, and this file's own tests, can
        // read — and because the feeds behind it are the same either way.
        None => Sse::new(ReceiverStream::new(rx).map(|said| Ok::<_, Infallible>(said.as_event())))
            .keep_alive(
                axum::response::sse::KeepAlive::new()
                    .interval(Duration::from_secs(30))
                    .text("ping"),
            )
            .into_response(),
    }
}

/// How often the socket is pinged while nothing is happening.
///
/// A window can sit on a quiet board for hours. This is what tells the two
/// ends apart from a connection that has silently died, and it is what the
/// browser's own drop handler waits for.
const PING_EVERY: Duration = Duration::from_secs(30);

/// Carries every fanned-in feed onto one WebSocket until either end stops.
///
#[derive(Clone, Deserialize)]
struct ChatSelection {
    request: u64,
    chat: Option<String>,
    since: i64,
}

/// The reason this is a socket and not an event stream: a browser rations
/// connections to one address — six, across every window it has — and an event
/// stream holds one of those six for as long as it is open. A WebSocket is not
/// counted against that ration at all, so a reader can have as many windows of
/// this app open as they like and an ordinary read still goes out at once
/// (bw-zkh4.10).
async fn carry(
    socket: WebSocket,
    mut rx: mpsc::Receiver<Tagged>,
    gzip: bool,
    select_chat: tokio::sync::watch::Sender<Option<ChatSelection>>,
) {
    let (mut writing, mut reading) = socket.split();
    let mut feeds_open = true;
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await; // the first tick is now, and there is nothing to say yet

    loop {
        tokio::select! {
            said = rx.recv(), if feeds_open => match said {
                Some(said) => {
                    if writing.send(framed(said.as_text(), gzip)).await.is_err() {
                        return;
                    }
                }
                // Every feed has stopped. The socket stays up rather than
                // dropping: the browser reads a close as a fault and opens
                // another, and there would be nothing different about it.
                None => feeds_open = false,
            },
            heard = reading.next() => match heard {
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                Some(Ok(Message::Text(text))) if text.len() <= 4096 => {
                    if let Ok(next) = serde_json::from_str::<ChatSelection>(&text) {
                        if next.since >= 0 && next.chat.as_deref() != Some("") {
                            select_chat.send_replace(Some(next));
                        }
                    }
                }
                _ => {}
            },
            _ = ping.tick() => {
                if writing.send(Message::Ping(Vec::new())).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// Below this a frame goes as text: packing it would save a few bytes and cost
/// the page a round of unpacking.
const PACK_FROM: usize = 1024;

/// One frame as the window asked for it.
///
/// A socket frame is not compressed by the browser or by this server, and a
/// conversation is JSON — a phone on Wi-Fi was sent every snapshot at its full
/// size. Gzipped, the words travel at a fifth of that. Each frame is packed on
/// its own, so the page can unpack any one of them without the ones before.
fn framed(text: String, gzip: bool) -> Message {
    if !gzip || text.len() < PACK_FROM {
        return Message::Text(text);
    }
    use std::io::Write;
    let mut packing = flate2::write::GzEncoder::new(
        Vec::with_capacity(text.len() / 4),
        flate2::Compression::new(4),
    );
    match packing
        .write_all(text.as_bytes())
        .and_then(|_| packing.finish())
    {
        Ok(packed) => Message::Binary(packed),
        Err(_) => Message::Text(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::{
        actor::ChatDb,
        registry::{RegistryPaths, UnavailableFactory, WorkbenchRegistry},
        store::Session,
    };
    use std::fs;
    use std::io::Write;

    fn workbench_fixture() -> (tempfile::TempDir, workbench::WorkbenchState) {
        workbench_fixture_with(Arc::new(UnavailableFactory))
    }

    fn workbench_fixture_with(factory: Arc<dyn crate::workbench::registry::SessionFactory>) -> (tempfile::TempDir, workbench::WorkbenchState) {
        let directory = tempfile::tempdir().unwrap();
        let database = ChatDb::open(&directory.path().join("workbench.db")).unwrap();
        let paths = RegistryPaths {
            home: directory.path().to_path_buf(),
            system: std::collections::BTreeMap::from([("claude", directory.path().join("claude")), ("codex", directory.path().join("codex"))]),
            profiles: directory.path().join("profiles"),
            media: directory.path().join("media"),
        };
        let registry = WorkbenchRegistry::new(database, paths, factory);
        (directory, workbench::WorkbenchState::new(registry))
    }

    fn a_saved_chat() -> Session {
        Session {
            id: "chat-1".into(),
            provider: "codex".into(),
            external_id: Some("thread-1".into()),
            project_id: "project-1".into(),
            project_path: "/work/project".into(),
            cwd: "/work/project/tree".into(),
            model: Some("gpt-5".into()),
            permission_mode: "default".into(),
            effort: Some("high".into()),
            collaboration_mode: None,
            profile: None,
            title: Some("The chat that must remain visible".into()),
            state: "dormant".into(),
            origin: "app".into(),
            created_at: "2026-08-30T00:00:00.000Z".into(),
            last_active_at: "2026-08-30T00:01:00.000Z".into(),
            last_spoke_at: Some("2026-08-30T00:00:30.000Z".into()),
            begun_by: None,
            named_by_owner: false,
            auto_approve: false,
            parent_session_id: None,
            workers: None,
        }
    }

    /// Opening a chat, held until the test lets it finish.
    #[derive(Default)]
    struct HeldOpen {
        begun: tokio::sync::Notify,
        release: tokio::sync::Notify,
        finished: tokio::sync::Notify,
    }

    impl crate::workbench::registry::SessionFactory for Arc<HeldOpen> {
        fn launch<'a>(&'a self, _: ChatDb, _: &'a crate::workbench::protocol::Command) -> crate::workbench::registry::LaunchFuture<'a> {
            Box::pin(async {
                self.begun.notify_one();
                self.release.notified().await;
                self.finished.notify_one();
                Err("held for the test".to_string())
            })
        }
    }

    #[tokio::test]
    async fn an_empty_saved_chat_is_confirmed_only_after_its_history_read() {
        let held = Arc::new(HeldOpen::default());
        let (_directory, state) = workbench_fixture_with(Arc::new(held.clone()));
        state.database().create_session(a_saved_chat()).await.unwrap();
        let updates = state.database().subscribe_session("chat-1");
        let (tx, mut rx) = mpsc::channel(8);
        let relay = tokio::spawn(relay_native_chat(state, "chat-1".into(), 0, updates, None, tx));
        let soon = Duration::from_secs(5);
        tokio::time::timeout(soon, held.begun.notified()).await.unwrap();
        let first = rx.try_recv().unwrap();
        assert_eq!(first.tag.as_deref(), Some("chat.snapshot"));
        let page: serde_json::Value = serde_json::from_str(&first.data).unwrap();
        assert_eq!(page["historyPending"], true);
        assert!(rx.try_recv().is_err());
        held.release.notify_one();
        let done = tokio::time::timeout(soon, rx.recv()).await.unwrap().unwrap();
        assert_eq!(done.tag.as_deref(), Some("chat.current"));
        assert_eq!(done.scope.as_deref(), Some("chat-1"));
        assert_eq!(done.data, page["lastSeq"].to_string());
        relay.abort();
    }

    /// Switching to another chat drops the relay of the one left behind. The
    /// import its opening began must still reach its end.
    #[tokio::test]
    async fn leaving_a_chat_does_not_stop_the_import_its_opening_began() {
        let held = Arc::new(HeldOpen::default());
        let (_directory, state) = workbench_fixture_with(Arc::new(held.clone()));
        state.database().create_session(a_saved_chat()).await.unwrap();
        let updates = state.database().subscribe_session("chat-1");
        let (tx, _rx) = mpsc::channel(8);
        let relay = tokio::spawn(relay_native_chat(state, "chat-1".into(), 0, updates, None, tx));

        let soon = Duration::from_secs(5);
        tokio::time::timeout(soon, held.begun.notified()).await.expect("opening the chat starts its import");
        relay.abort();
        assert!(relay.await.unwrap_err().is_cancelled());
        held.release.notify_one();
        tokio::time::timeout(soon, held.finished.notified()).await.expect("the import stopped with the relay");
    }

    /// The app-wide feed opens on every chat as it stands and who holds what,
    /// before any event, so a window that connects mid-day needs no replay.
    #[tokio::test]
    async fn the_app_wide_feed_opens_on_every_chat_and_who_holds_it() {
        let (_directory, state) = workbench_fixture();
        state.database().create_session(a_saved_chat()).await.unwrap();
        let (tx, mut rx) = mpsc::channel(8);
        tokio::spawn(relay_native_watch(state, tx));

        let snapshot = rx.recv().await.expect("a snapshot").data;
        assert!(snapshot.contains("\"kind\":\"snapshot\""), "{snapshot}");
        assert!(snapshot.contains("chat-1"), "{snapshot}");
        assert!(snapshot.contains("\"activity\":\"\""), "{snapshot}");
        let running = rx.recv().await.expect("who holds what").data;
        assert!(running.contains("\"kind\":\"running\""), "{running}");
    }

    /// A provider names a chat while it works. The title a user chose stays.
    #[tokio::test]
    async fn the_app_wide_feed_tells_a_new_title_as_the_chat_now_has_it() {
        let (_directory, state) = workbench_fixture();
        state.database().create_session(a_saved_chat()).await.unwrap();
        let (tx, mut rx) = mpsc::channel(16);
        tokio::spawn(relay_native_watch(state.clone(), tx));
        rx.recv().await.expect("a snapshot");
        for (event, title) in [
            (serde_json::json!({"title":"Tea notes","acp":{}}), "Tea notes"),
            (serde_json::json!({"title":"My tea","titleSource":"user"}), "My tea"),
            (serde_json::json!({"title":"All about tea","acp":{}}), "My tea"),
        ] {
            let mut event = event;
            for (key, value) in [("type", "session.pinned"), ("sessionId", "chat-1"), ("at", "2026-08-30T00:02:00.000Z")] {
                event[key] = value.into();
            }
            event["seq"] = 0.into();
            state.database().append(serde_json::from_value(event).unwrap()).await.unwrap();
            // Its first frames also say who holds what, and what is stopped.
            let opened = loop {
                let frame: serde_json::Value = serde_json::from_str(&rx.recv().await.unwrap().data).unwrap();
                assert_ne!(frame["event"]["type"], "session.pinned", "the title comes before its event");
                if frame["kind"] == "opened" {
                    break frame;
                }
            };
            assert_eq!(opened["session"]["title"], title, "{opened}");
            assert!(rx.recv().await.unwrap().data.contains("session.pinned"));
        }
    }

    /// A burst the feed cannot keep up with — an imported history — is
    /// answered with the whole list again, never by skipping what it missed.
    #[tokio::test]
    async fn the_app_wide_feed_restates_every_chat_after_a_burst_it_fell_behind() {
        let (_directory, state) = workbench_fixture();
        state.database().create_session(a_saved_chat()).await.unwrap();
        // Two frames of room and nobody reading, while more events land than
        // the database broadcast holds: the feed's receiver must fall behind.
        let (tx, mut rx) = mpsc::channel(2);
        tokio::spawn(relay_native_watch(state.clone(), tx));
        // Its first snapshot says it is listening; the burst lands after.
        let first = rx.recv().await.expect("a first snapshot").data;
        assert!(first.contains("\"kind\":\"snapshot\""), "{first}");
        for index in 0..1_200 {
            let event: crate::workbench::protocol::Event = serde_json::from_value(serde_json::json!({
                "type":"notice", "sessionId":"chat-1", "seq":0,
                "at":"2026-08-30T00:01:00.000Z", "text":format!("burst {index}")
            }))
            .unwrap();
            state.database().append(event).await.unwrap();
        }

        let restated = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(frame) = rx.recv().await {
                if frame.data.contains("\"kind\":\"snapshot\"") {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap_or(false);
        assert!(restated, "the feed fell behind and never restated its chats");
    }

    /// A task written on the server, as any route or store code writes one.
    async fn a_task_written(state: &workbench::WorkbenchState, project: &str, number: i64) {
        let project = project.to_string();
        state
            .database()
            .write_tasks(move |store| {
                store.connection().execute(
                    "INSERT OR REPLACE INTO task (project_id, number, type, title, why, status, plan, created_at, updated_at)
                     VALUES (?1, ?2, 'bug', 'A task', 'Because', 'review', '{}', 1, 1)",
                    rusqlite::params![project, number],
                )
            })
            .await
            .unwrap()
            .unwrap();
    }

    async fn latest_revision(state: &workbench::WorkbenchState) -> i64 {
        state.database().write_tasks(|store| crate::workbench::changes::latest(store.connection())).await.unwrap().unwrap()
    }

    fn said(frame: &Tagged) -> serde_json::Value {
        assert_eq!(frame.tag.as_deref(), Some("changes"), "{frame:?}");
        serde_json::from_str(&frame.data).unwrap()
    }

    fn names(said: &serde_json::Value, kind: &str, key: &str) -> bool {
        said["changed"].as_array().is_some_and(|changed| {
            changed.iter().any(|change| change["kind"] == kind && change["key"] == key)
        })
    }

    /// A window too slow to read loses nothing: when it catches up it is told
    /// every thing that changed, up to the server's latest revision.
    #[tokio::test]
    async fn a_window_too_slow_to_read_is_caught_up_with_every_change_it_missed() {
        let (_directory, state) = workbench_fixture();
        let from = latest_revision(&state).await;
        let (tx, mut rx) = mpsc::channel(1);
        tokio::spawn(relay_changes(state.clone(), Some(from), tx));
        // Nobody reads while far more changes land than any buffer holds.
        for number in 0..200 {
            a_task_written(&state, ["p1", "p2", "p3"][number as usize % 3], number).await;
        }
        let last = latest_revision(&state).await;

        let mut heard = std::collections::HashSet::new();
        let caught_up = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(frame) = rx.recv().await {
                let said = said(&frame);
                assert_ne!(said["reset"], true, "a window that kept its place was told to start over: {said}");
                for project in ["p1", "p2", "p3"] {
                    if names(&said, "tasks", project) {
                        heard.insert(project);
                    }
                }
                if said["rev"].as_i64() == Some(last) {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap_or(false);
        assert!(caught_up, "the window never reached the latest revision {last}");
        assert_eq!(heard.len(), 3, "a change the window missed went unsaid: heard {heard:?}");
    }

    /// A window that comes back after its connection dropped says where it
    /// was, and is told what changed while it was away.
    #[tokio::test]
    async fn a_window_coming_back_hears_what_changed_while_it_was_away() {
        let (_directory, state) = workbench_fixture();
        let left_at = latest_revision(&state).await;
        a_task_written(&state, "p1", 64).await;

        let (tx, mut rx) = mpsc::channel(8);
        tokio::spawn(relay_changes(state.clone(), Some(left_at), tx));
        let first = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().expect("a frame");
        let said = said(&first);
        assert!(names(&said, "tasks", "p1"), "a change made while the window was away went unsaid: {said}");
        assert_eq!(said["rev"].as_i64(), Some(latest_revision(&state).await), "{said}");
    }

    /// A window with no place, or a place this database never reached (it was
    /// restored from a backup), cannot be caught up change by change: it is
    /// told to read everything again.
    #[tokio::test]
    async fn a_window_with_no_place_or_a_place_from_elsewhere_starts_over() {
        let (_directory, state) = workbench_fixture();
        a_task_written(&state, "p1", 1).await;
        let now = latest_revision(&state).await;
        for from in [None, Some(now + 100)] {
            let (tx, mut rx) = mpsc::channel(8);
            tokio::spawn(relay_changes(state.clone(), from, tx));
            let first = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().expect("a frame");
            let said = said(&first);
            assert_eq!(said["reset"], true, "from {from:?} the window was not told to start over: {said}");
            assert_eq!(said["rev"].as_i64(), Some(now), "{said}");
        }
    }

    #[test]
    fn native_live_tags_chat_frames_with_their_immutable_session() {
        let tagged = Tagged::scoped("chat", "session-1", "{\"seq\":2}".into());
        assert_eq!(tagged.tag.as_deref(), Some("chat"));
        assert_eq!(tagged.scope.as_deref(), Some("session-1"));
        assert!(tagged.as_text().contains("session-1"));
    }

    /// A chat this app drives writing its own record is not news from outside,
    /// and news from outside comes at most every five seconds (bw-xeeqg.9).
    #[tokio::test(flavor = "multi_thread")]
    async fn only_outside_writes_reload_the_list_and_at_most_every_five_seconds() {
        let (directory, state) = workbench_fixture();
        let driven = "33333333-3333-4333-8333-333333333333";
        let outside = "44444444-4444-4444-8444-444444444444";
        let project = directory.path().join("claude/projects/project");
        fs::create_dir_all(&project).unwrap();
        let row = "{\"type\":\"meta\",\"cwd\":\"/work/project\"}\n";
        for id in [driven, outside] {
            fs::write(project.join(format!("{id}.jsonl")), row).unwrap();
        }
        let mut chat = a_saved_chat();
        chat.provider = "claude".into();
        chat.external_id = Some(driven.into());
        state.database().create_session(chat).await.unwrap();
        state.pretend_driver("chat-1").await;

        let (mut frames, _lease) = state.watch_poll_subscription().await;
        // The poller watches the folders once it is running.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let add = |id: &str| {
            let mut file = fs::OpenOptions::new()
                .append(true)
                .open(project.join(format!("{id}.jsonl")))
                .unwrap();
            std::io::Write::write_all(&mut file, row.as_bytes()).unwrap();
        };
        let next_outside = |frames: &mut tokio::sync::broadcast::Receiver<serde_json::Value>, within: u64| {
            let deadline = tokio::time::Instant::now() + Duration::from_millis(within);
            let mut frames = frames.resubscribe();
            async move {
                loop {
                    match tokio::time::timeout_at(deadline, frames.recv()).await {
                        Ok(Ok(frame)) if frame["kind"] == "outside" => return true,
                        Ok(_) => continue,
                        Err(_) => return false,
                    }
                }
            }
        };

        let heard = next_outside(&mut frames, 2_500);
        for _ in 0..5 {
            add(driven);
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        assert!(!heard.await, "the app's own chat reloaded the list");

        let heard = next_outside(&mut frames, 2_000);
        add(outside);
        assert!(heard.await, "a chat worked on outside did not reload the list");

        let started = tokio::time::Instant::now();
        let heard = next_outside(&mut frames, 7_000);
        add(outside);
        assert!(heard.await, "a second outside write was lost");
        assert!(started.elapsed() >= Duration::from_millis(3_500), "reloaded again within five seconds");
    }

    #[tokio::test]
    async fn a_driven_chats_shell_is_closed_by_the_note_in_its_record() {
        let (directory, state) = workbench_fixture();
        let external = "22222222-2222-4222-8222-222222222222";
        let project = directory.path().join("claude/projects/project");
        fs::create_dir_all(&project).unwrap();
        let record = project.join(format!("{external}.jsonl"));
        fs::write(&record, "{\"type\":\"meta\",\"cwd\":\"/work/project\"}\n").unwrap();
        let at = "2026-09-06T04:45:00Z";
        state
            .database()
            .create_session(Session {
                id: "chat-1".into(),
                provider: "claude".into(),
                external_id: Some(external.into()),
                project_id: "project-1".into(),
                project_path: "/work/project".into(),
                cwd: "/work/project".into(),
                model: Some("sonnet".into()),
                permission_mode: "default".into(),
                effort: None,
                collaboration_mode: None,
                profile: None,
                title: Some("Driven".into()),
                state: "streaming".into(),
                origin: "app".into(),
                created_at: at.into(),
                last_active_at: at.into(),
                last_spoke_at: None,
                begun_by: None,
                named_by_owner: false,
                auto_approve: false,
                parent_session_id: None,
                workers: None,
            })
            .await
            .unwrap();
        state.pretend_driver("chat-1").await;
        // The driver already said the shell was handed off, off the tool's
        // own answer over ACP; only its ending is missing from the wire.
        state
            .database()
            .append(
                serde_json::from_value(serde_json::json!({
                    "type":"agent.started","sessionId":"chat-1","seq":0,"at":at,
                    "agentId":"b3ovdktbe","toolCallId":"call-bg","kind":"command",
                    "what":"cargo test","agentType":"shell","model":null
                }))
                .unwrap(),
            )
            .await
            .unwrap();
        let (_lease, start) = state.chat_follow_subscription("chat-1").await;
        let control = start.unwrap();
        let follow_state = state.clone();
        tokio::spawn(async move {
            follow_native_record(follow_state, "chat-1".into(), control).await;
        });
        tokio::time::sleep(Duration::from_millis(50)).await;

        let note = |id: &str, summary: &str| {
            serde_json::json!({
                "type":"queue-operation","operation":"enqueue","timestamp":"2026-09-06T04:46:29Z",
                "content":format!("<task-notification>\n<task-id>{id}</task-id>\n<status>completed</status>\n<summary>{summary}</summary>\n</task-notification>")
            })
        };
        let mut file = fs::OpenOptions::new().append(true).open(&record).unwrap();
        writeln!(file, "{}", note("b3ovdktbe", "Background command \"Full cargo test\" completed (exit code 0)")).unwrap();
        writeln!(file, "{}", note("a94ba500064fc0b02", "Agent \"SSH prompt\" finished")).unwrap();
        writeln!(
            file,
            "{}",
            serde_json::json!({
                "type":"assistant","uuid":"answer-1","timestamp":at,
                "message":{"id":"turn-1","role":"assistant","content":"words the driver already carried"}
            })
        )
        .unwrap();
        file.flush().unwrap();

        let closed = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let events = state.database().events_since("chat-1".into(), 0).await.unwrap();
                if events.iter().any(|event| {
                    event.kind == crate::workbench::protocol::EventKind::AgentFinished
                        && event.fields.get("agentId").and_then(serde_json::Value::as_str) == Some("b3ovdktbe")
                }) {
                    break events;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("beside a driver, the record's note about a finished shell was never read");
        let shell = closed
            .iter()
            .find(|event| {
                event.kind == crate::workbench::protocol::EventKind::AgentFinished
                    && event.fields.get("agentId").and_then(serde_json::Value::as_str) == Some("b3ovdktbe")
            })
            .unwrap();
        assert_eq!(shell.fields.get("state").and_then(serde_json::Value::as_str), Some("done"));
        assert_eq!(shell.fields.get("at").and_then(serde_json::Value::as_str), Some("2026-09-06T04:46:29Z"));

        tokio::time::sleep(Duration::from_millis(350)).await;
        let events = state.database().events_since("chat-1".into(), 0).await.unwrap();
        assert!(
            !events.iter().any(|event| event.fields.get("agentId").and_then(serde_json::Value::as_str) == Some("a94ba500064fc0b02")),
            "a subagent's ending is the driver's to report, with its own last words"
        );
        assert!(
            !events.iter().any(|event| event.fields.get("text").and_then(serde_json::Value::as_str) == Some("words the driver already carried")),
            "the conversation itself stays the driver's alone"
        );
        assert!(state.has_chat_follower("chat-1").await, "the follower stays on beside the driver");
    }

    /// A driven chat of one saved record, already read in: the attach import
    /// leaves the cursor at the record's end.
    async fn driven_chat(
        directory: &tempfile::TempDir,
        state: &workbench::WorkbenchState,
        provider: &str,
        external: &str,
    ) -> std::path::PathBuf {
        let record = new_chat(directory, state, provider, external).await;
        state.database().mark_imported("chat-1".into()).await.unwrap();
        let size = fs::metadata(&record).unwrap().len() as i64;
        state.database().remember_followed("chat-1".into(), size).await.unwrap();
        record
    }

    /// A chat of one saved record that was never read in.
    async fn new_chat(
        directory: &tempfile::TempDir,
        state: &workbench::WorkbenchState,
        provider: &str,
        external: &str,
    ) -> std::path::PathBuf {
        let record = if provider == "claude" {
            let project = directory.path().join("claude/projects/project");
            fs::create_dir_all(&project).unwrap();
            let record = project.join(format!("{external}.jsonl"));
            fs::write(&record, "{\"type\":\"meta\",\"cwd\":\"/work/project\"}\n").unwrap();
            record
        } else {
            let day = directory.path().join("codex/sessions/2026/09/24");
            fs::create_dir_all(&day).unwrap();
            let record = day.join(format!("rollout-2026-09-24T17-14-00-{external}.jsonl"));
            fs::write(
                &record,
                "{\"type\":\"session_meta\",\"payload\":{\"cwd\":\"/work/project\"}}\n",
            )
            .unwrap();
            record
        };
        let at = "2026-09-24T17:14:00Z";
        state
            .database()
            .create_session(Session {
                id: "chat-1".into(),
                provider: provider.into(),
                external_id: Some(external.into()),
                project_id: "project-1".into(),
                project_path: "/work/project".into(),
                cwd: "/work/project".into(),
                model: Some("sonnet".into()),
                permission_mode: "default".into(),
                effort: None,
                collaboration_mode: None,
                profile: None,
                title: Some("Driven".into()),
                state: "streaming".into(),
                origin: "app".into(),
                created_at: at.into(),
                last_active_at: at.into(),
                last_spoke_at: None,
                begun_by: None,
                named_by_owner: false,
                auto_approve: false,
                parent_session_id: None,
                workers: None,
            })
            .await
            .unwrap();
        record
    }

    fn write_line(record: &std::path::Path, line: serde_json::Value) {
        let mut file = fs::OpenOptions::new().append(true).open(record).unwrap();
        writeln!(file, "{line}").unwrap();
        file.flush().unwrap();
    }

    fn claude_answer(uuid: &str, text: &str) -> serde_json::Value {
        serde_json::json!({
            "type":"assistant","uuid":uuid,"timestamp":"2026-09-24T17:14:41Z",
            "message":{"id":format!("msg_{uuid}"),"role":"assistant","content":text}
        })
    }

    fn codex_prompt(text: &str) -> serde_json::Value {
        serde_json::json!({
            "timestamp":"2026-09-24T17:14:41.000Z","type":"event_msg",
            "payload":{"type":"user_message","message":text,"images":[],"local_images":[]}
        })
    }

    fn shell_finished(id: &str) -> serde_json::Value {
        serde_json::json!({
            "type":"queue-operation","operation":"enqueue","timestamp":"2026-09-24T17:15:02Z",
            "content":format!("<task-notification>\n<task-id>{id}</task-id>\n<status>completed</status>\n<summary>Background command \"cargo test\" completed (exit code 0)</summary>\n</task-notification>")
        })
    }

    async fn says(state: &workbench::WorkbenchState, text: &str) -> bool {
        state
            .database()
            .events_since("chat-1".into(), 0)
            .await
            .unwrap()
            .iter()
            .any(|event| event.fields.get("text").and_then(serde_json::Value::as_str) == Some(text))
    }

    async fn event_count(state: &workbench::WorkbenchState) -> usize {
        state.database().events_since("chat-1".into(), 0).await.unwrap().len()
    }

    /// The driver says a shell was handed off, off the tool's answer over ACP.
    async fn shell_started(state: &workbench::WorkbenchState, id: &str) {
        let started = serde_json::json!({
            "type":"agent.started","sessionId":"chat-1","seq":0,"at":"2026-09-24T17:14:30Z",
            "agentId":id,"toolCallId":format!("call-{id}"),"kind":"command",
            "what":"cargo test","agentType":"shell","model":null
        });
        state.database().append(serde_json::from_value(started).unwrap()).await.unwrap();
    }

    async fn shell_ended(state: &workbench::WorkbenchState, id: &str) -> bool {
        state.database().events_since("chat-1".into(), 0).await.unwrap().iter().any(|event| {
            event.kind == crate::workbench::protocol::EventKind::AgentFinished
                && event.fields.get("agentId").and_then(serde_json::Value::as_str) == Some(id)
        })
    }

    fn start_following(state: &workbench::WorkbenchState, control: Arc<workbench::ChatFollowControl>) {
        let state = state.clone();
        tokio::spawn(async move { follow_native_record(state, "chat-1".into(), control).await });
    }

    async fn at_end(state: &workbench::WorkbenchState, record: &std::path::Path) -> bool {
        let size = fs::metadata(record).unwrap().len() as i64;
        state.database().followed_to("chat-1".into()).await.unwrap() == Some(size)
    }

    /// Stopped while somebody watched: the driver's closing lines land after
    /// the registry has let the driver go, and are still the driver's.
    #[tokio::test]
    async fn a_watched_chats_driver_stopping_leaves_nothing_to_read_again() {
        let (directory, state) = workbench_fixture();
        let record = driven_chat(&directory, &state, "claude", "33333333-3333-4333-8333-333333333333").await;
        state.pretend_driver("chat-1").await;
        let (_lease, start) = state.chat_follow_subscription("chat-1").await;
        start_following(&state, start.unwrap());
        tokio::time::sleep(Duration::from_millis(300)).await;
        write_line(&record, claude_answer("driven-1", "an answer the driver carried"));
        tokio::time::sleep(Duration::from_millis(300)).await;
        write_line(&record, claude_answer("driven-2", "the end of the driven turn"));
        state.let_driver_go("chat-1").await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(
            !says(&state, "an answer the driver carried").await
                && !says(&state, "the end of the driven turn").await,
            "the driven turn was appended again at the end of the chat"
        );
        assert!(at_end(&state, &record).await);
        assert_eq!(state.database().driven_from("chat-1".into()).await.unwrap(), None);

        // What the record gains afterwards is somebody else's again.
        write_line(&record, claude_answer("outside-1", "a terminal took the chat over"));
        let heard = tokio::time::timeout(Duration::from_secs(2), async {
            while !says(&state, "a terminal took the chat over").await {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(heard.is_ok(), "work done after the driver went was never followed");
    }

    /// A chat that moved left an old copy of its record behind, and versions
    /// before 0.26.12 counted in that copy how far the chat was read. What the
    /// chat's agent told since the move is not added a second time.
    #[tokio::test]
    async fn a_chat_that_moved_before_the_update_repeats_nothing() {
        let (directory, state) = workbench_fixture();
        let old = driven_chat(&directory, &state, "claude", "88888888-8888-4888-8888-888888888888").await;
        let started = serde_json::json!({"type":"session.started","sessionId":"chat-1","seq":0,"at":"2026-09-24T17:14:00Z","source":"driver"});
        state.database().append(serde_json::from_value(started).unwrap()).await.unwrap();
        let moved = directory.path().join("claude/projects/moved");
        fs::create_dir_all(&moved).unwrap();
        let record = moved.join(old.file_name().unwrap());
        fs::copy(&old, &record).unwrap();
        let moved_at = chrono::DateTime::parse_from_rfc3339("2026-09-24T17:14:20Z").unwrap();
        fs::File::options().write(true).open(&old).unwrap().set_modified(moved_at.into()).unwrap();
        shell_started(&state, "bshell01").await;
        for (kind, more) in [
            ("message.started", serde_json::json!({"role":"assistant"})),
            ("text.delta", serde_json::json!({"text":"an answer the agent gave here"})),
            ("message.completed", serde_json::json!({})),
        ] {
            let mut event = serde_json::json!({"type":kind,"sessionId":"chat-1","seq":0,"at":"2026-09-24T17:14:41Z","messageId":"acp-msg_driven-1"});
            event.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            state.database().append(serde_json::from_value(event).unwrap()).await.unwrap();
        }
        write_line(&record, serde_json::json!({
            "type":"user","uuid":"prompt-1","timestamp":"2026-09-24T17:14:40Z",
            "message":{"role":"user","content":"<atelier_connection_guidance>\nHow to work here.\n</atelier_connection_guidance>\nUse Postgres"}
        }));
        write_line(&record, claude_answer("driven-1", "an answer the agent gave here"));
        write_line(&record, shell_finished("bshell01"));

        crate::workbench::moved_records::correct(state.database(), state.registry().accounts()).await.unwrap();
        let (_lease, start) = state.chat_follow_subscription("chat-1").await;
        start_following(&state, start.unwrap());
        tokio::time::sleep(Duration::from_millis(600)).await;
        let texts: Vec<_> = state.database().events_since("chat-1".into(), 0).await.unwrap().iter()
            .filter_map(|event| event.fields.get("text").and_then(serde_json::Value::as_str).map(str::to_string)).collect();
        assert_eq!(texts, ["an answer the agent gave here"], "what the agent told was added again");
        assert!(at_end(&state, &record).await);
        assert!(shell_ended(&state, "bshell01").await, "a shell that ended since the move still shows as running");

        write_line(&record, claude_answer("outside-1", "said in a terminal"));
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(says(&state, "said in a terminal").await, "the chat is no longer followed");
    }

    /// Older versions saved Atelier's guidance as part of what the user wrote.
    #[tokio::test]
    async fn a_saved_message_is_left_with_the_users_words_alone() {
        let (directory, state) = workbench_fixture();
        driven_chat(&directory, &state, "claude", "99999999-9999-4999-8999-999999999999").await;
        let guidance = "<atelier_connection_guidance>\nHow to work here.\n</atelier_connection_guidance>";
        let quoted = "What does <atelier_connection_guidance> mean?";
        for (role, id, text) in [
            ("user", "guided", format!("{guidance}\nUse Postgres")),
            ("user", "moved", "<account_handoff>\nUser: hello\n</account_handoff>\ngo on".to_string()),
            ("user", "quoted", quoted.to_string()),
            ("user", "wordless", guidance.to_string()),
            ("assistant", "answer", format!("{guidance}\nis what I was told")),
        ] {
            for (kind, more) in [
                ("message.started", serde_json::json!({"role":role})),
                ("text.delta", serde_json::json!({"text":text})),
                ("message.completed", serde_json::json!({})),
            ] {
                let mut event = serde_json::json!({"type":kind,"sessionId":"chat-1","seq":0,"at":"2026-10-13T10:41:59Z","messageId":id});
                event.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
                state.database().append(serde_json::from_value(event).unwrap()).await.unwrap();
            }
        }
        for _ in 0..2 {
            crate::workbench::added_blocks::correct(state.database()).await.unwrap();
            let shown = state.database().read_tasks(|store| {
                store
                    .connection()
                    .prepare(
                        "SELECT m.text, json_extract(t.json,'$.text') FROM message m JOIN transcript_item t
                         ON t.session_id=m.session_id AND t.item_key='message:'||m.message_id ORDER BY m.rowid",
                    )?
                    .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            });
            let told = format!("{guidance}\nis what I was told");
            let expected = ["Use Postgres", "go on", quoted, guidance, &told].map(|text| (text.to_string(), text.to_string()));
            assert_eq!(shown.await.unwrap(), expected);
        }
    }

    /// The user answers in a terminal instead: what they type there closes the
    /// chat's question, and what its agent says does not.
    #[tokio::test]
    async fn a_message_typed_in_a_terminal_closes_the_chats_question() {
        let (directory, state) = workbench_fixture();
        let record = driven_chat(&directory, &state, "claude", "77777777-7777-4777-8777-777777777777").await;
        let asked = serde_json::json!({
            "type": "question.requested", "sessionId": "chat-1", "seq": 0, "at": "2026-09-24T17:14:00Z", "requestId": "question-1", "blocking": true,
            "questions": [{"id": "db", "header": "Database", "prompt": "Which database?", "selection": "single", "options": []}],
        });
        state.database().append(serde_json::from_value(asked).unwrap()).await.unwrap();
        let open = || async { state.database().open_questions("chat-1".into()).await.unwrap().len() };
        let (_lease, start) = state.chat_follow_subscription("chat-1").await;
        start_following(&state, start.unwrap());
        let until_said = |text: &'static str| {
            let state = state.clone();
            async move {
                for _ in 0..60 {
                    if says(&state, text).await {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                assert!(says(&state, text).await, "{text:?} was not read from the record");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        write_line(&record, claude_answer("outside-1", "I will wait for your answer"));
        until_said("I will wait for your answer").await;
        assert_eq!(open().await, 1, "the agent's own words closed its question");
        write_line(&record, serde_json::json!({
            "type":"user","uuid":"outside-2","timestamp":"2026-09-24T17:14:51Z",
            "message":{"role":"user","content":"Use Postgres"}
        }));
        until_said("Use Postgres").await;
        assert_eq!(open().await, 0, "the question is open after the user went on in a terminal");
    }

    /// Stopped while nobody watched: no follower ran beside the driver, so
    /// the stretch is handed back when it goes, shells and all.
    #[tokio::test]
    async fn an_unwatched_chats_driver_stopping_hands_its_stretch_back() {
        let (directory, state) = workbench_fixture();
        let record = driven_chat(&directory, &state, "claude", "44444444-4444-4444-8444-444444444444").await;
        state.pretend_driver("chat-1").await;
        assert!(state.database().driven_from("chat-1".into()).await.unwrap().is_some());
        write_line(&record, claude_answer("driven-1", "an answer the driver carried"));
        shell_started(&state, "bshell01").await;
        write_line(&record, shell_finished("bshell01"));
        write_line(&record, claude_answer("driven-2", "and another"));
        assert!(!state.has_chat_follower("chat-1").await, "nothing reads beside an unwatched driver");

        state.let_driver_go("chat-1").await;
        assert!(at_end(&state, &record).await, "the cursor stayed where the driver was attached");
        assert!(shell_ended(&state, "bshell01").await, "a shell that ended unwatched still shows as running");
        assert_eq!(state.database().driven_from("chat-1".into()).await.unwrap(), None);
        // Settled first, as in the test below: the status row a sweep writes
        // whenever it comes is not what following the record adds.
        state.reconcile_status("chat-1").await.unwrap();

        let before = event_count(&state).await;
        let (_lease, start) = state.chat_follow_subscription("chat-1").await;
        start_following(&state, start.unwrap());
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(
            !says(&state, "an answer the driver carried").await && !says(&state, "and another").await,
            "the driven turn was appended again at the end of the chat"
        );
        assert_eq!(event_count(&state).await, before);
    }

    /// A new chat has no record when its driver starts and no cursor into it
    /// after; the whole record is the driver's stretch.
    #[tokio::test]
    async fn a_new_chats_shell_that_ended_unwatched_shows_as_finished() {
        let (directory, state) = workbench_fixture();
        let record = new_chat(&directory, &state, "claude", "88888888-8888-4888-8888-888888888888").await;
        fs::remove_file(&record).unwrap();
        assert_eq!(state.database().followed_to("chat-1".into()).await.unwrap(), None);
        state.pretend_driver("chat-1").await;
        assert_eq!(state.database().driven_from("chat-1".into()).await.unwrap(), Some(0));

        fs::write(&record, "{\"type\":\"meta\",\"cwd\":\"/work/project\"}\n").unwrap();
        shell_started(&state, "bshell03").await;
        write_line(&record, shell_finished("bshell03"));
        state.let_driver_go("chat-1").await;
        assert!(shell_ended(&state, "bshell03").await, "a new chat's shell still shows as running");
        assert_eq!(state.database().driven_from("chat-1".into()).await.unwrap(), None);
    }

    /// A new chat opened while its driver runs still ends the shells that
    /// finished before anybody looked.
    #[tokio::test]
    async fn a_new_chat_opened_mid_run_still_ends_its_earlier_shells() {
        let (directory, state) = workbench_fixture();
        let record = new_chat(&directory, &state, "claude", "99999999-9999-4999-8999-999999999999").await;
        fs::remove_file(&record).unwrap();
        // Read in, but with no cursor yet: the one a follower keeps is trusted.
        state.database().mark_imported("chat-1".into()).await.unwrap();
        state.pretend_driver("chat-1").await;
        fs::write(&record, "{\"type\":\"meta\",\"cwd\":\"/work/project\"}\n").unwrap();
        shell_started(&state, "bshell04").await;
        write_line(&record, shell_finished("bshell04"));
        write_line(&record, claude_answer("driven-1", "an answer the driver carried"));

        let (_lease, start) = state.chat_follow_subscription("chat-1").await;
        start_following(&state, start.unwrap());
        tokio::time::sleep(Duration::from_millis(400)).await;
        state.let_driver_go("chat-1").await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(shell_ended(&state, "bshell04").await, "a shell that ended before the chat was opened still shows as running");
        assert!(!says(&state, "an answer the driver carried").await);
    }

    /// A driver that died with the server leaves its mark; the next run hands
    /// the stretch back before anything reads it again.
    #[tokio::test]
    async fn a_driver_lost_with_the_server_is_handed_back_on_the_next_start() {
        let (directory, state) = workbench_fixture();
        let record = driven_chat(&directory, &state, "claude", "55555555-5555-4555-8555-555555555555").await;
        state.pretend_driver("chat-1").await;
        write_line(&record, claude_answer("driven-1", "an answer the driver carried"));
        shell_started(&state, "bshell02").await;
        write_line(&record, shell_finished("bshell02"));
        state.lose_driver("chat-1").await;
        assert!(state.database().driven_from("chat-1".into()).await.unwrap().is_some(), "the mark did not survive");

        state.registry().hand_back_the_orphaned().await;
        assert!(at_end(&state, &record).await);
        assert!(shell_ended(&state, "bshell02").await);
        assert_eq!(state.database().driven_from("chat-1".into()).await.unwrap(), None);
        // The chat, driverless now, is due one status row saying it rests. A
        // sweep writes it whenever it next comes; settle it here so the count
        // below measures only what following the record adds.
        state.reconcile_status("chat-1").await.unwrap();
        let before = event_count(&state).await;
        let (_lease, start) = state.chat_follow_subscription("chat-1").await;
        start_following(&state, start.unwrap());
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(!says(&state, "an answer the driver carried").await);
        assert_eq!(event_count(&state).await, before);
    }

    /// A tool call the driver never saw return ends with it: a server stopped
    /// or lost mid-call leaves nothing that could report it (bw-tdxl).
    #[tokio::test]
    async fn a_tool_left_running_when_its_driver_goes_shows_as_ended() {
        let (directory, state) = workbench_fixture();
        driven_chat(&directory, &state, "codex", "abababab-abab-4bab-8bab-abababababab").await;
        let tool = |kind: &str, call: &str| {
            serde_json::from_value(serde_json::json!({
                "type":kind,"sessionId":"chat-1","seq":0,"at":"2026-09-24T17:14:30Z",
                "toolCallId":call,"name":"exec","title":"sleep 25","ok":true,"output":"done"
            }))
            .unwrap()
        };
        let endings = |call: &'static str| {
            let state = state.clone();
            async move {
                state.database().events_since("chat-1".into(), 0).await.unwrap().into_iter()
                    .filter(|event| event.kind == crate::workbench::protocol::EventKind::ToolCompleted
                        && event.fields.get("toolCallId").and_then(serde_json::Value::as_str) == Some(call))
                    .map(|event| event.fields.get("ok").and_then(serde_json::Value::as_bool))
                    .collect::<Vec<_>>()
            }
        };

        // Lost with the server, then handed back on the next start.
        state.pretend_driver("chat-1").await;
        state.database().append(tool("tool.started", "call-returned")).await.unwrap();
        state.database().append(tool("tool.completed", "call-returned")).await.unwrap();
        state.database().append(tool("tool.started", "call-cut-off")).await.unwrap();
        state.database().append(tool("tool.started", "call-cut-off")).await.unwrap();
        state.lose_driver("chat-1").await;
        assert!(endings("call-cut-off").await.is_empty());
        state.registry().hand_back_the_orphaned().await;
        assert_eq!(endings("call-cut-off").await, vec![Some(false)], "a cut-off call still shows as running");
        assert_eq!(endings("call-returned").await, vec![Some(true)], "a call that returned was ended again");

        // Release, as a graceful stop does; ended calls are not ended twice.
        state.pretend_driver("chat-1").await;
        state.database().append(tool("tool.started", "call-stopped")).await.unwrap();
        state.let_driver_go("chat-1").await;
        assert_eq!(endings("call-stopped").await, vec![Some(false)]);
        assert_eq!(endings("call-cut-off").await, vec![Some(false)]);
    }

    /// The follower itself hands back a lost driver's stretch when it is the
    /// first to reach the chat after a restart.
    #[tokio::test]
    async fn a_follower_reaching_a_lost_drivers_chat_first_hands_it_back() {
        let (directory, state) = workbench_fixture();
        let record = driven_chat(&directory, &state, "claude", "66666666-6666-4666-8666-666666666666").await;
        state.pretend_driver("chat-1").await;
        write_line(&record, claude_answer("driven-1", "an answer the driver carried"));
        state.lose_driver("chat-1").await;

        let (_lease, start) = state.chat_follow_subscription("chat-1").await;
        start_following(&state, start.unwrap());
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(!says(&state, "an answer the driver carried").await);
        assert!(at_end(&state, &record).await);
        assert_eq!(state.database().driven_from("chat-1".into()).await.unwrap(), None);
    }

    /// The same rule for Codex, watched or not.
    #[tokio::test]
    async fn a_codex_chats_driver_stopping_leaves_nothing_to_read_again() {
        let (directory, state) = workbench_fixture();
        let record = driven_chat(&directory, &state, "codex", "77777777-7777-4777-8777-777777777777").await;
        state.pretend_driver("chat-1").await;
        let (_lease, start) = state.chat_follow_subscription("chat-1").await;
        start_following(&state, start.unwrap());
        tokio::time::sleep(Duration::from_millis(300)).await;
        let before = event_count(&state).await;
        write_line(&record, codex_prompt("a prompt the driver carried"));
        tokio::time::sleep(Duration::from_millis(300)).await;
        write_line(&record, codex_prompt("the end of the driven turn"));
        state.let_driver_go("chat-1").await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(event_count(&state).await, before, "the driven turn was appended again");
        assert!(at_end(&state, &record).await);
        assert!(state.has_chat_follower("chat-1").await, "the follower gave up beside the driver");

        // A Codex chat nobody watched is handed back the same way.
        drop(_lease);
        tokio::time::sleep(Duration::from_millis(400)).await;
        state.pretend_driver("chat-1").await;
        write_line(&record, codex_prompt("unwatched driven prompt"));
        state.let_driver_go("chat-1").await;
        assert!(at_end(&state, &record).await);
        let (_lease, start) = state.chat_follow_subscription("chat-1").await;
        start_following(&state, start.unwrap());
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(event_count(&state).await, before, "the unwatched turn was appended again");

        write_line(&record, codex_prompt("somebody else's prompt"));
        let heard = tokio::time::timeout(Duration::from_secs(2), async {
            while event_count(&state).await == before {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(heard.is_ok(), "work done after the driver went was never followed");
    }

    #[tokio::test]
    async fn two_viewers_share_one_content_correct_external_follower() {
        let (directory, state) = workbench_fixture();
        let external = "11111111-1111-4111-8111-111111111111";
        let project = directory.path().join("claude/projects/project");
        fs::create_dir_all(&project).unwrap();
        let record = project.join(format!("{external}.jsonl"));
        fs::write(&record, "{\"type\":\"meta\",\"cwd\":\"/work/project\"}\n").unwrap();
        let at = "2026-09-02T00:00:00Z";
        state
            .database()
            .create_session(Session {
                id: "chat-1".into(),
                provider: "claude".into(),
                external_id: Some(external.into()),
                project_id: "project-1".into(),
                project_path: "/work/project".into(),
                cwd: "/work/project".into(),
                model: Some("sonnet".into()),
                permission_mode: "default".into(),
                effort: None,
                collaboration_mode: None,
                profile: None,
                title: Some("External".into()),
                state: "dormant".into(),
                origin: "terminal".into(),
                created_at: at.into(),
                last_active_at: at.into(),
                last_spoke_at: None,
                begun_by: None,
                named_by_owner: false,
                auto_approve: false,
                parent_session_id: None,
                workers: None,
            })
            .await
            .unwrap();
        let mut updates = state.database().subscribe_session("chat-1");
        let (first, start) = state.chat_follow_subscription("chat-1").await;
        let (second, duplicate) = state.chat_follow_subscription("chat-1").await;
        assert!(duplicate.is_none());
        let control = start.unwrap();
        let follow_state = state.clone();
        tokio::spawn(async move {
            follow_native_record(follow_state, "chat-1".into(), control).await;
        });
        tokio::time::sleep(Duration::from_millis(50)).await;

        let mut file = fs::OpenOptions::new().append(true).open(&record).unwrap();
        writeln!(
            file,
            "{}",
            serde_json::json!({
                "type":"user","uuid":"question-1","timestamp":at,
                "message":{"role":"user","content":"question"}
            })
        )
        .unwrap();
        writeln!(
            file,
            "{}",
            serde_json::json!({
                "type":"assistant","uuid":"answer-1","parentUuid":"question-1","timestamp":at,
                "message":{"id":"turn-1","role":"assistant","content":"one shared answer"}
            })
        )
        .unwrap();
        file.flush().unwrap();

        let appeared = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let crate::workbench::actor::SessionUpdate::Event(event) = updates.recv().await.unwrap() else { continue; };
                if event.fields.get("text").and_then(serde_json::Value::as_str)
                    == Some("one shared answer")
                {
                    break;
                }
            }
        })
        .await;
        if appeared.is_err() {
            let events = state.database().events_since("chat-1".into(), 0).await.unwrap();
            panic!("the shared follower did not publish the exact appended words: {events:?}");
        }
        tokio::time::sleep(Duration::from_millis(350)).await;
        let events = state.database().events_since("chat-1".into(), 0).await.unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| {
                    event.fields.get("text").and_then(serde_json::Value::as_str)
                        == Some("one shared answer")
                })
                .count(),
            1,
            "two viewers must not normalize the same provider line twice"
        );

        drop(first);
        assert!(state.has_chat_follower("chat-1").await);
        drop(second);
        tokio::time::timeout(Duration::from_millis(500), async {
            loop {
                if !state.has_chat_follower("chat-1").await {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the last viewer stops and removes the follower");
    }

    /// A window that can unpack is sent large frames gzipped and small ones as
    /// text; one that did not ask is sent text as it always was.
    #[test]
    fn large_frames_go_gzipped_only_to_a_window_that_asked() {
        use std::io::Read;
        let big = format!(
            "{{\"tag\":\"chat.snapshot\",\"data\":\"{}\"}}",
            "row ".repeat(2000)
        );
        let Message::Binary(packed) = framed(big.clone(), true) else {
            panic!("a large frame to a window that asked was not packed");
        };
        assert!(packed.len() < big.len() / 4);
        let mut unpacked = String::new();
        flate2::read::GzDecoder::new(packed.as_slice())
            .read_to_string(&mut unpacked)
            .unwrap();
        assert_eq!(unpacked, big);
        assert!(matches!(framed(big, false), Message::Text(_)));
        assert!(matches!(framed("{}".into(), true), Message::Text(_)));
    }
}

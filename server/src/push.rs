//! Reaching a device whose app is closed.
//!
//! The open page can draw a notification for as long as it is running, which
//! on a phone is a few seconds after you look away: the operating system
//! freezes a backgrounded web app, and a frozen page notices nothing. So the
//! browser's own push service is told where this device lives, that address is
//! kept here, and the notification is encrypted and posted to it by the server
//! instead — which works whether or not any window is left (bw-ndlu.3).
//!
//! The crypto is `web-push`: RFC 8291 for the message encryption and RFC 8292
//! for the VAPID signature. Every HTTP client that crate ships is built on
//! OpenSSL, so only its message building is used and the send is done with the
//! `reqwest` this server already has, which is rustls.
//!
//! The Android app is reached without any of that: it keeps a connection to
//! this server open ([`phones`]).

pub mod phones;

use std::sync::Arc;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use jwt_simple::prelude::ES256KeyPair;
use serde::{Deserialize, Serialize};
use web_push::{
    ContentEncoding, SubscriptionInfo, VapidSignatureBuilder, WebPushMessage, WebPushMessageBuilder,
};

use crate::db::Database;

/// The server's half of the VAPID pair, base64url, made once and kept.
const PRIVATE_KEY: &str = "notifications.push.vapid-key";
/// Every device that asked to be pushed to, as a JSON array.
const REGISTRATIONS: &str = "notifications.push.devices";

/// Who a push service should complain to about this application server. VAPID
/// requires the claim; nothing reads it here, and it names the product rather
/// than whoever happens to be running this copy.
const CONTACT: &str = "mailto:atelier@localhost";

/// How long a push service should hold a notification for a device that is
/// off. A day: longer than a phone spends in a pocket, short enough that
/// nobody is told about a chat from last week.
const TTL_SECONDS: u32 = 60 * 60 * 24;

/// One browser on one device, and what it asked to hear about.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Registration {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    #[serde(flatten)]
    pub wants: Wants,
}

/// The notification kinds a device wants: the checkboxes in Settings >
/// Notifications, for a browser and a phone alike.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Wants {
    /// The two choices there were before each kind had its own. A device that
    /// has not been updated still sends only these.
    #[serde(default = "yes")]
    pub needs_action: bool,
    #[serde(default = "yes")]
    pub updates: bool,
    /// The kinds that are off (`tests/fixtures/notification-kinds.json`).
    /// `None` from a device that has not chosen: `OFF_BY_DEFAULT`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off: Option<Vec<String>>,
}

/// A worker's request reaches its orchestrator, so it does not notify the user
/// until they enable it.
const OFF_BY_DEFAULT: &[&str] = &["worker"];

fn yes() -> bool {
    true
}

impl Wants {
    pub fn wants(&self, note: &Note) -> bool {
        let off = match &self.off {
            Some(off) => off.contains(&note.kind),
            None => OFF_BY_DEFAULT.contains(&note.kind.as_str()),
        };
        !off && if note.needs_action { self.needs_action } else { self.updates }
    }
}

/// What to say, and which kind of notification it is.
#[derive(Clone, Debug, Serialize)]
pub struct Note {
    pub title: String,
    pub body: String,
    pub href: String,
    /// What replaces what on the device; the link when not given, so one
    /// chat keeps one notification. A waiting item gives its own, so it does
    /// not replace the chat's permission question or another item.
    #[serde(skip)]
    pub tag: Option<String>,
    /// When it happened (RFC 3339), which is how a phone that was away says
    /// what it has already heard.
    #[serde(skip)]
    pub at: String,
    /// Its kind, by the names in `tests/fixtures/notification-kinds.json`.
    #[serde(skip)]
    pub kind: String,
    /// True when this is a chat stopped for the user rather than one that
    /// merely finished, which is the line between the two groups of kinds.
    #[serde(skip)]
    pub needs_action: bool,
    /// Whether the tray lists it too, and so knows if it has been read.
    #[serde(skip)]
    pub in_tray: bool,
}

/// The most of a note's text a push carries. The push service refuses a message
/// over about 3 KB, and a note may name a permission after a whole command. It
/// is more than a device shows, and fits even where each character takes six bytes.
const PUSHED_TEXT: usize = 400;

impl Note {
    /// The payload the worker reads. `tag` is the chat, so a chat that changes
    /// twice replaces its own notification instead of stacking a second one.
    fn body_json(&self) -> Vec<u8> {
        let mut body: String = self.body.chars().take(PUSHED_TEXT).collect();
        if body.len() < self.body.len() {
            body.push('…');
        }
        serde_json::json!({
            "title": self.title,
            "body": body,
            "href": self.href,
            "tag": self.tag(),
        })
        .to_string()
        .into_bytes()
    }

    pub fn tag(&self) -> &str {
        self.tag.as_deref().unwrap_or(&self.href)
    }

    /// What a listening phone is sent (`routes/push.rs`).
    pub fn phone_json(&self) -> serde_json::Value {
        serde_json::json!({
            "title": self.title,
            "body": self.body,
            "href": self.href,
            "tag": self.tag(),
            "at": self.at,
            "needsAction": self.needs_action,
        })
    }
}

/// The private key, made and stored the first time it is asked for.
///
/// Generating it lazily rather than at startup means a copy of Atelier that
/// nobody ever turns notifications on for never grows a key it does not use.
fn private_key(db: &Database) -> Result<String, String> {
    if let Some(stored) = db.setting(PRIVATE_KEY).map_err(|e| e.to_string())? {
        if !stored.trim().is_empty() {
            return Ok(stored);
        }
    }
    let made = URL_SAFE_NO_PAD.encode(ES256KeyPair::generate().to_bytes());
    db.set_setting(PRIVATE_KEY, Some(&made))
        .map_err(|e| e.to_string())?;
    Ok(made)
}

/// The half of the pair a browser needs to subscribe, as base64url.
pub fn public_key(db: &Database) -> Result<String, String> {
    let private = private_key(db)?;
    let builder = VapidSignatureBuilder::from_base64_no_sub(&private)
        .map_err(|e| format!("the stored push key cannot be read: {e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(builder.get_public_key()))
}

pub fn registrations(db: &Database) -> Result<Vec<Registration>, String> {
    let stored = db.setting(REGISTRATIONS).map_err(|e| e.to_string())?;
    let Some(stored) = stored.filter(|s| !s.trim().is_empty()) else {
        return Ok(Vec::new());
    };
    // A device whose record cannot be read is dropped rather than taking the
    // whole list with it: the browser will register again next time.
    Ok(serde_json::from_str(&stored).unwrap_or_default())
}

fn store(db: &Database, devices: &[Registration]) -> Result<(), String> {
    let written = serde_json::to_string(devices).map_err(|e| e.to_string())?;
    db.set_setting(REGISTRATIONS, Some(&written))
        .map_err(|e| e.to_string())
}

/// Remember a device, replacing any earlier record of the same endpoint —
/// which is what a browser sends when only the preferences changed.
pub fn remember(db: &Database, device: Registration) -> Result<(), String> {
    let mut devices = registrations(db)?;
    devices.retain(|d| d.endpoint != device.endpoint);
    devices.push(device);
    store(db, &devices)
}

pub fn forget(db: &Database, endpoint: &str) -> Result<(), String> {
    let mut devices = registrations(db)?;
    devices.retain(|d| d.endpoint != endpoint);
    store(db, &devices)
}

/// Encrypt one note for one device. Separated from the send so a test can
/// check what would go on the wire without a push service to send it to.
pub fn seal(private_key_base64: &str, device: &Registration, note: &Note) -> Result<WebPushMessage, String> {
    let info = SubscriptionInfo::new(&device.endpoint, &device.p256dh, &device.auth);
    let mut signature = VapidSignatureBuilder::from_base64(private_key_base64, &info)
        .map_err(|e| format!("the stored push key cannot be read: {e}"))?;
    signature.add_claim("sub", CONTACT);
    let signature = signature
        .build()
        .map_err(|e| format!("the push signature could not be created: {e}"))?;

    let mut message = WebPushMessageBuilder::new(&info);
    let payload = note.body_json();
    message.set_payload(ContentEncoding::Aes128Gcm, &payload);
    message.set_vapid_signature(signature);
    message.set_ttl(TTL_SECONDS);
    message
        .build()
        .map_err(|e| format!("the push message could not be built: {e}"))
}

/// Post one sealed message, mirroring the headers `web_push`'s own
/// `request_builder` sets, because the send is ours rather than the crate's.
async fn post(http: &reqwest::Client, message: WebPushMessage) -> Result<reqwest::StatusCode, String> {
    let mut request = http
        .post(message.endpoint.to_string())
        .header("TTL", message.ttl.to_string());
    if let Some(payload) = message.payload {
        request = request
            .header("Content-Encoding", payload.content_encoding.to_str())
            .header("Content-Length", payload.content.len().to_string())
            .header("Content-Type", "application/octet-stream");
        for (name, value) in payload.crypto_headers {
            request = request.header(name, value);
        }
        request = request.body(payload.content);
    }
    let answer = request.send().await.map_err(|e| e.to_string())?;
    Ok(answer.status())
}

/// Send one note to every device that asked for its kind, and to every phone
/// that is listening for it.
///
/// A device the push service has retired answers 404 or 410; that is the only
/// signal a browser ever gives that a subscription is dead, so it is taken and
/// the record dropped. Every other failure is left alone — a push service that
/// is briefly down must not cost the user their phone.
pub async fn deliver(db: &Database, http: &reqwest::Client, note: &Note) -> Result<usize, String> {
    send(db, http, note, false).await
}

/// Send a test notification to every device and phone, whatever kinds each
/// asked for, and say how many took it.
pub async fn send_test(db: &Database, http: &reqwest::Client) -> Result<usize, String> {
    let note = Note {
        title: "Test notification".into(),
        body: "Notifications are on".into(),
        href: "/".into(),
        tag: Some("test".into()),
        at: chrono::Utc::now().to_rfc3339(),
        kind: "test".into(),
        needs_action: false,
        in_tray: false,
    };
    send(db, http, &note, true).await
}

async fn send(db: &Database, http: &reqwest::Client, note: &Note, to_all: bool) -> Result<usize, String> {
    let mut sent = db.phones.send(note, to_all);
    let devices = registrations(db)?;
    if devices.is_empty() {
        return Ok(sent);
    }
    let private = private_key(db)?;

    let mut retired = Vec::new();
    for device in &devices {
        if !to_all && !device.wants.wants(note) {
            continue;
        }
        let message = match seal(&private, device, note) {
            Ok(message) => message,
            Err(why) => {
                tracing::warn!("a push could not be locked for {}: {why}", device.endpoint);
                continue;
            }
        };
        match post(http, message).await {
            Ok(status) if status.is_success() => sent += 1,
            Ok(status) if status == 404 || status == 410 => retired.push(device.endpoint.clone()),
            Ok(status) => tracing::warn!("push service returned {status} for {}", device.endpoint),
            Err(why) => tracing::warn!("a push could not be sent to {}: {why}", device.endpoint),
        }
    }

    if !retired.is_empty() {
        let mut left = registrations(db)?;
        left.retain(|d| !retired.contains(&d.endpoint));
        store(db, &left)?;
    }
    Ok(sent)
}

/// Watch every chat's state and push what the open page would have drawn.
///
/// The page does this too, in `WorkbenchStatus`, and the two overlap while a
/// window happens to be open — the notification carries the chat as its `tag`,
/// so the second one drawn replaces the first rather than doubling it. What
/// the page cannot do is this with no window, which is the whole point.
///
/// Sent notifications are recorded in the database (`session_notice`), not
/// in memory here. It used to be a `HashMap` seeded at startup from the board as it
/// stood — which made the record only as durable as the process, and only as
/// correct as that one read. A restart after the read failed announced every
/// chat on the board a second time, and the user had no way to stop it: the
/// notifications they had already cleared were stored somewhere else (bw-altj).
pub fn watch(db: Arc<Database>, workbench: crate::routes::workbench::WorkbenchState) {
    watch_waiting(db.clone(), workbench.clone());
    tokio::spawn(async move {
        use tokio::sync::broadcast::error::RecvError;

        let http = reqwest::Client::new();
        let mut updates = workbench.database().subscribe_all();

        loop {
            let update = match updates.recv().await {
                Ok(update) => update,
                // Falling behind loses notifications, not correctness: the
                // next change for that chat is still announced.
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!("push subscriber lagged; skipped {missed} events");
                    continue;
                }
                Err(RecvError::Closed) => break,
            };

            if update.event.kind != crate::workbench::protocol::EventKind::SessionState {
                continue;
            }
            let Some(state) = update.event.fields.get("state").and_then(serde_json::Value::as_str) else {
                continue;
            };

            // Whether there is anything to say is one question with one answer,
            // asked here and on the page's behalf by the notifications route.
            let Some(projects) = workbench.projects() else {
                continue;
            };
            let row = match crate::workbench::notice::worth_pushing(
                workbench.database(),
                projects,
                &update.session_id,
                state,
            )
            .await
            {
                Ok(Some(row)) => row,
                Ok(None) => continue,
                Err(why) => {
                    tracing::warn!("a chat could not be loaded to push about it: {why}");
                    continue;
                }
            };

            // Written down before it is sent, not after. A push service that is
            // briefly refusing must not turn into the same chat announced over
            // and over, which is the complaint this whole job is about; a send
            // that fails is one notification missed, and the chat's next change
            // says so again.
            if let Err(why) = workbench
                .database()
                .mark_announced(
                    update.session_id.clone(),
                    state.to_string(),
                    chrono::Utc::now().to_rfc3339(),
                )
                .await
            {
                tracing::warn!("failed to record notification state: {why}");
            }

            if let Err(why) = deliver(&db, &http, &note_for(row)).await {
                tracing::warn!("a push could not be delivered: {why}");
            }
        }
    });
}

/// Push each new thing that needs the user (`workbench::waiting`) once, as a
/// chat's own question is pushed (`watch`).
///
/// The change log (`workbench::changes`) names every change that can start a
/// wait (`waiting::TOPICS`); each revision that names one asks which items no
/// device has heard of yet. The revision is a watch, so a burst of
/// changes is one read, never a lost one.
/// What was already waiting when the watcher starts is written down as told
/// without a push, so a restart, or the first start of a copy that never
/// pushed these, does not send the whole backlog at once.
fn watch_waiting(db: Arc<Database>, workbench: crate::routes::workbench::WorkbenchState) {
    tokio::spawn(async move {
        let http = reqwest::Client::new();
        let mut revisions = workbench.database().watch_changes();
        let mut heard = *revisions.borrow_and_update();
        let mut quiet = true;

        loop {
            if !quiet {
                if revisions.changed().await.is_err() {
                    break;
                }
                let now = *revisions.borrow_and_update();
                // A failed read of what changed still reads below: that sees everything.
                let changed = workbench.database().changes_since(heard).await.unwrap_or_default();
                heard = changed.iter().map(|change| change.rev).max().unwrap_or(now).max(now);
                if !changed.is_empty() && !changed.iter().any(|change| crate::workbench::waiting::TOPICS.contains(&change.kind.as_str())) {
                    continue;
                }
            }
            let Some(projects) = workbench.projects() else {
                quiet = false;
                continue;
            };
            let rows = match crate::workbench::notice::waiting_worth_pushing(workbench.database(), projects).await {
                Ok(rows) => rows,
                Err(why) => {
                    tracing::warn!("what waits on the user could not be loaded to push about it: {why}");
                    quiet = false;
                    continue;
                }
            };
            for row in rows {
                let Some(key) = row.item.clone() else { continue };
                // Written down before it is sent, for the reason `watch` gives.
                let at = chrono::Utc::now().to_rfc3339();
                let written = workbench
                    .database()
                    .write_tasks(move |store| crate::workbench::waiting::mark_announced(store.connection(), &key, &at))
                    .await;
                if !matches!(written, Ok(Ok(()))) {
                    tracing::warn!("failed to record notification state for pending item");
                    continue;
                }
                if quiet {
                    continue;
                }
                if let Err(why) = deliver(&db, &http, &note_for(row)).await {
                    tracing::warn!("a push could not be delivered: {why}");
                }
            }
            quiet = false;
        }
    });
}

/// The notification for one row of the tray: the chat's name over what it
/// says. A chat has one notification and so has each waiting item.
pub fn note_for(row: crate::workbench::notice::Row) -> Note {
    Note {
        // Already a name rather than a raw title, and the same name the tray
        // and the rail draw for this chat (notice::naming).
        title: row.name,
        body: row.says,
        href: row.href,
        tag: row.item.map(|key| format!("waiting:{key}")),
        at: row.at,
        kind: row.kind,
        needs_action: row.needs_action,
        in_tray: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_device() -> Registration {
        // A real subscription's shape: the p256dh is an uncompressed P-256
        // point and the auth is sixteen bytes, both base64url.
        Registration {
            endpoint: "https://push.example.com/one".into(),
            p256dh: "BLMbF9ffKBiWQLCKvTHb6LO8Nb6dcUh6TItC455vu2kElga6PQvUmaFyCdykxY2nOSSL3yKgfbmFLRTUaGv4yV8".into(),
            auth: "xS03Fi5ErfTNH_l9WHE9Ig".into(),
            wants: Wants { needs_action: true, updates: true, off: None },
        }
    }

    fn a_note() -> Note {
        Note {
            title: "A chat".into(),
            body: "needs input".into(),
            href: "/chat/7".into(),
            tag: None,
            at: String::new(),
            kind: "permission".into(),
            needs_action: true,
            in_tray: true,
        }
    }

    #[test]
    fn a_note_goes_only_to_a_device_that_asked_for_its_kind() {
        let note = Note { kind: "finished".into(), needs_action: false, ..a_note() };
        let mut device = a_device();
        device.wants.updates = false;
        assert!(!device.wants.wants(&note), "an update reached a device that disabled updates");
        device.wants.updates = true;
        assert!(device.wants.wants(&note));

        let urgent = a_note();
        let mut deaf = a_device();
        deaf.wants.needs_action = false;
        assert!(!deaf.wants.wants(&urgent), "a needs-action note reached a device that disabled them");

        device.wants.off = Some(vec!["finished".into()]);
        assert!(!device.wants.wants(&note), "a finished response reached a device with that kind off");
        assert!(device.wants.wants(&urgent), "one kind being off kept another from a device");
    }

    /// A browser that subscribed before there were kinds gets the default ones.
    #[test]
    fn a_device_that_chose_no_kinds_gets_the_default_ones() {
        let stored = serde_json::json!({"endpoint": "https://push.example.com/one", "p256dh": "a", "auth": "b", "needsAction": true, "updates": true});
        let device: Registration = serde_json::from_value(stored.clone()).unwrap();
        let kinds: serde_json::Value = serde_json::from_str(include_str!("../tests/fixtures/notification-kinds.json")).unwrap();
        for (group, needs_action) in [("needsAction", true), ("updates", false)] {
            for kind in kinds[group].as_array().unwrap() {
                let note = Note { kind: kind["kind"].as_str().unwrap().into(), needs_action, ..a_note() };
                assert_eq!(device.wants.wants(&note), kind["default"], "{kind}");
            }
        }
        assert_eq!(serde_json::to_value(&device).unwrap(), stored, "saving the device again changed what it chose");
    }

    #[test]
    fn a_sealed_message_carries_the_encrypted_body_and_its_vapid_headers() {
        let key = URL_SAFE_NO_PAD.encode(ES256KeyPair::generate().to_bytes());
        let message = seal(&key, &a_device(), &a_note()).expect("the message should seal");
        let payload = message.payload.expect("a note always has a body");

        assert_eq!(payload.content_encoding.to_str(), "aes128gcm");
        assert!(
            !payload.content.is_empty(),
            "the body was not encrypted into the message"
        );
        // The plain text must not survive into what goes on the wire.
        assert!(
            !payload.content.windows(7).any(|w| w == b"waiting"),
            "the note's text was sent unencrypted"
        );
        let names: Vec<&str> = payload.crypto_headers.iter().map(|(n, _)| *n).collect();
        assert!(
            names.contains(&"Authorization"),
            "the VAPID signature is missing: {names:?}"
        );
    }

    #[test]
    fn a_note_about_a_long_command_is_still_sent() {
        let key = URL_SAFE_NO_PAD.encode(ES256KeyPair::generate().to_bytes());
        for line in ["a line of the note\n", "ایک سطر\n", "\"{\\\"\n"] {
            let note = Note { body: format!("Allow notes add <<'EOF'\n{}EOF?", line.repeat(900)), ..a_note() };
            seal(&key, &a_device(), &note).unwrap_or_else(|why| panic!("the note was not sent: {why}"));
            let sent: serde_json::Value = serde_json::from_slice(&note.body_json()).unwrap();
            assert!(sent["body"].as_str().unwrap().starts_with("Allow notes add <<'EOF'"), "it does not say what is asked: {sent}");
        }
        let short = Note { body: "Allow Edit notes.txt?".into(), ..a_note() };
        let sent: serde_json::Value = serde_json::from_slice(&short.body_json()).unwrap();
        assert_eq!(sent["body"], "Allow Edit notes.txt?");
    }

    // Which states are worth a word, and what a chat's link looks like, used to
    // be asserted here as well — because the page and this file each spelled
    // them out, once in TypeScript and once in Rust, and the pair could drift
    // apart without anything failing. There is one spelling now
    // (`workbench::notice`) and it is tested where it lives. A second copy of
    // those assertions would only say the same module agrees with itself.

    #[test]
    fn a_payload_names_the_chat_so_one_chat_keeps_one_notification() {
        let note = a_note();
        let sent: serde_json::Value = serde_json::from_slice(&note.body_json()).unwrap();
        assert_eq!(sent["tag"], "/chat/7");
        assert_eq!(sent["href"], "/chat/7");
        assert_eq!(sent["title"], "A chat");
    }
}

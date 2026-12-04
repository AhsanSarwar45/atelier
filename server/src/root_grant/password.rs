//! Approving a grant with the computer's password, from the app.
//!
//! The password window stays open for as long as the user takes to type,
//! which can be far longer than the app waits for any request. So the app
//! opens the window in the background and answers at once; the grant's
//! status says the approval is waiting for the password, and why it failed
//! if it did. One window per grant: pressing Approve again while one is
//! open joins it.

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard},
};

use serde_json::{json, Value};

#[derive(Default)]
struct Approvals {
    /// Grants whose password window is open now.
    open: HashMap<String, i64>,
    /// Why the last password approval of a grant did not go through.
    problems: HashMap<String, String>,
}

static APPROVALS: Mutex<Option<Approvals>> = Mutex::new(None);

fn approvals() -> MutexGuard<'static, Option<Approvals>> {
    APPROVALS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with<T>(f: impl FnOnce(&mut Approvals) -> T) -> T {
    f(approvals().get_or_insert_with(Approvals::default))
}

/// Opens the password window for grant `id` as it was shown (`challenge`),
/// unless one is open for it already, and returns without waiting for it.
pub fn start(id: &str, challenge: &str) {
    let opened = with(|a| {
        if a.open.contains_key(id) {
            return false;
        }
        a.open.insert(id.to_string(), super::root_helper::now());
        a.problems.remove(id);
        true
    });
    if !opened {
        return;
    }
    let (id, challenge) = (id.to_string(), challenge.to_string());
    std::thread::spawn(move || {
        let result = super::elevate::approve(&id, &challenge);
        with(|a| {
            a.open.remove(&id);
            if let Err(error) = result {
                a.problems.insert(id, error);
            }
        });
    });
}

/// Adds what the app knows about grant view `grant` to it: that its
/// password window is open, or why the last one did not approve it.
pub fn annotate(grant: &mut Value) {
    let Some(id) = grant["id"].as_str().map(str::to_string) else { return };
    with(|a| {
        if grant["state"] != "waiting" {
            a.problems.remove(&id);
            return;
        }
        // Past the password, the root helper's own step (the snapshot) is
        // the one to show.
        if let Some(started) = a.open.get(&id) {
            if grant["approval"].is_null() {
                let at = chrono::DateTime::from_timestamp_millis(*started).map(|t| t.to_rfc3339());
                grant["approval"] = json!({ "step": "password", "startedAt": at });
            }
        } else if let Some(problem) = a.problems.get(&id) {
            if grant["problem"].is_null() {
                grant["problem"] = json!(problem);
            }
        }
    });
}

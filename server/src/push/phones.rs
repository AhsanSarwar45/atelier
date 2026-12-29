//! The phones that keep a connection open to hear notes (`GET /api/push/listen`).
//!
//! The Android app is told by this server itself, over the local network. A
//! browser's push needs a push service on the internet and a secure address;
//! this needs neither.

use std::collections::VecDeque;
use std::sync::Mutex;

use tokio::sync::mpsc;

use super::Note;

/// Notes a phone may have waiting before it counts as gone.
const UNSENT: usize = 64;
/// Notes kept for a phone that is away and that the tray does not list.
const KEPT: usize = 50;

/// Which of the two kinds a phone asked for.
#[derive(Clone, Copy, Debug)]
pub struct Wants {
    pub needs_action: bool,
    pub updates: bool,
}

impl Wants {
    pub fn wants(&self, note: &Note) -> bool {
        if note.needs_action { self.needs_action } else { self.updates }
    }
}

struct Phone {
    wants: Wants,
    notes: mpsc::Sender<Note>,
}

#[derive(Default)]
struct Inner {
    phones: Vec<Phone>,
    kept: VecDeque<Note>,
}

#[derive(Default)]
pub struct Phones(Mutex<Inner>);

impl Phones {
    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Every note from now on, until the receiver is dropped.
    pub fn listen(&self, wants: Wants) -> mpsc::Receiver<Note> {
        let (notes, heard) = mpsc::channel(UNSENT);
        self.inner().phones.push(Phone { wants, notes });
        heard
    }

    /// Send a note to the phones that want it, or to every phone, and say how
    /// many took it. A phone that stopped reading is disconnected, so it
    /// connects again and asks for what it missed.
    pub fn send(&self, note: &Note, to_all: bool) -> usize {
        let mut inner = self.inner();
        let mut sent = 0;
        inner.phones.retain(|phone| {
            if !to_all && !phone.wants.wants(note) {
                return !phone.notes.is_closed();
            }
            let took = phone.notes.try_send(note.clone()).is_ok();
            sent += usize::from(took);
            took
        });
        if !note.in_tray && !to_all {
            inner.kept.push_back(note.clone());
            if inner.kept.len() > KEPT {
                inner.kept.pop_front();
            }
        }
        sent
    }

    /// The notes sent since this start that no tray row stands for.
    pub fn kept(&self) -> Vec<Note> {
        self.inner().kept.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Wants = Wants { needs_action: true, updates: true };

    fn a_note(title: &str, in_tray: bool) -> Note {
        Note {
            title: title.into(),
            body: String::new(),
            href: "/".into(),
            tag: None,
            at: "2026-12-29T10:00:00Z".into(),
            needs_action: false,
            in_tray,
        }
    }

    #[test]
    fn a_phone_that_stopped_reading_is_disconnected() {
        let phones = Phones::default();
        let mut stuck = phones.listen(ALL);
        for _ in 0..UNSENT {
            assert_eq!(phones.send(&a_note("one", true), false), 1);
        }
        assert_eq!(phones.send(&a_note("one more", true), false), 0);
        for _ in 0..UNSENT {
            assert!(stuck.try_recv().is_ok());
        }
        assert_eq!(stuck.try_recv().unwrap_err(), mpsc::error::TryRecvError::Disconnected);
    }

    #[test]
    fn only_what_the_tray_does_not_list_is_kept() {
        let phones = Phones::default();
        phones.send(&a_note("a chat", true), false);
        phones.send(&a_note("a test", false), true);
        for turn in 0..=KEPT {
            phones.send(&a_note(&format!("video {turn}"), false), false);
        }
        let kept = phones.kept();
        assert_eq!(kept.len(), KEPT);
        assert_eq!(kept[0].title, "video 1");
    }
}

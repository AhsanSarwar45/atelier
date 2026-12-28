//! How often a site is asked, and what it last said about it.
//!
//! Each site gets at most 60 requests an hour from the background, 30 of
//! them searches, and they are at least five seconds apart. What the user
//! waits for goes first and is never delayed, but it counts.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::watch;

use super::{Site, Trouble};
use crate::sift::clock::{self, Clock};
use crate::sift::store::Store;

/// An hour and a little more: a request reaches the site some time after it is
/// counted, and not always the same time.
const HOUR: f64 = 3700.0;
const MOST: usize = 60;
const MOST_SEARCHES: usize = 30;
const APART: f64 = 5.0;
/// How long the background waits after a refusal: twice as long each time.
const PAUSE: f64 = 1800.0;
const LONGEST_PAUSE: f64 = 6.0 * HOUR;

/// Who asks. A later one waits for the earlier ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Turn {
    /// The user opened a video. Only this uses the user's account, if any.
    Opened,
    /// The user waits for something else of it.
    Asked,
    /// A new topic, or a video that is likely to be opened next.
    First,
    Background,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Lookup,
    Search,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// The requests of the last hour: (when, whether it was a search).
    made: VecDeque<(f64, bool)>,
    refusals: u32,
    /// The background asks nothing before this.
    until: f64,
    unreadable: bool,
    /// Whoever waits for a turn, in the order they came.
    #[serde(skip)]
    waiting: Vec<Waiter>,
    #[serde(skip)]
    came: u64,
}

#[derive(Clone, Copy, Debug)]
struct Waiter {
    number: u64,
    turn: Turn,
    ask: Ask,
}

pub struct Limiter {
    site: Site,
    state: Mutex<State>,
    moved: watch::Sender<()>,
}

impl Limiter {
    pub fn open(site: Site, store: &Store) -> Self {
        let state = store.kept(&name(site)).ok().flatten().unwrap_or_default();
        Self { site, state: Mutex::new(state), moved: watch::Sender::new(()) }
    }

    fn locked(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wait until a request may be sent, and count it.
    pub async fn turn(&self, clock: &Clock, store: &Store, turn: Turn, ask: Ask) {
        let waiting = Waiting::new(self, turn, ask);
        let mut moved = self.moved.subscribe();
        loop {
            let at = {
                let mut state = self.locked();
                let now = clock.now();
                match state.next(turn, ask, now) {
                    at if at <= now && state.is_first(waiting.1, now) => {
                        state.count(now, ask);
                        self.keep(store, &state);
                        return;
                    }
                    // One that goes first is about to ask.
                    at if at <= now => now + APART,
                    at => at,
                }
            };
            tokio::select! {
                () = clock.until(at) => {}
                _ = moved.changed() => {}
            }
        }
    }

    /// Count a request that belongs to a turn already taken.
    pub fn also(&self, clock: &Clock, store: &Store, ask: Ask) {
        let mut state = self.locked();
        state.count(clock.now(), ask);
        self.keep(store, &state);
    }

    /// When the background may ask next.
    pub fn next(&self, now: f64, ask: Ask) -> f64 {
        self.locked().next(Turn::Background, ask, now)
    }

    /// Whether the site refused a request and this one has to wait for the pause to end.
    pub fn pauses(&self, now: f64, turn: Turn) -> bool {
        turn > Turn::Asked && self.locked().until > now
    }

    /// Remember what the site's answer says about the requests to come.
    /// Whether the site's state changed.
    pub fn heard<T>(&self, clock: &Clock, store: &Store, answer: &Result<T, Trouble>) -> bool {
        let mut state = self.locked();
        let now = clock.now();
        let before = state.shown(now);
        match answer {
            Ok(_) => (state.refusals, state.until, state.unreadable) = (0, 0.0, false),
            Err(Trouble::Refused(_)) => {
                // Several requests refused at the same time are one refusal.
                if state.until <= now {
                    state.refusals += 1;
                }
                state.until = now + (PAUSE * f64::from(1u32 << (state.refusals.clamp(1, 5) - 1))).min(LONGEST_PAUSE);
            }
            Err(Trouble::Unreadable(_)) => state.unreadable = true,
            Err(Trouble::Offline(_) | Trouble::Video(_)) => return false,
        }
        self.keep(store, &state);
        let changed = before != state.shown(now);
        drop(state);
        self.moved.send_replace(());
        changed
    }

    /// What the pages show of it.
    pub fn status(&self, now: f64) -> Value {
        let state = self.locked();
        json!({"state": state.shown(now), "retryAt": (state.until > now).then(|| clock::stamp(state.until))})
    }

    /// The database is asked by nobody who holds this lock, so it cannot wait for itself.
    fn keep(&self, store: &Store, state: &State) {
        let _ = store.keep(&name(self.site), state);
    }
}

fn name(site: Site) -> String {
    format!("requests.{}", site.name())
}

impl State {
    fn count(&mut self, now: f64, ask: Ask) {
        while self.made.front().is_some_and(|(at, _)| *at <= now - HOUR) {
            self.made.pop_front();
        }
        self.made.push_back((now, ask == Ask::Search));
    }

    /// When a request of this kind may be sent.
    fn next(&self, turn: Turn, ask: Ask, now: f64) -> f64 {
        if turn <= Turn::Asked {
            return now;
        }
        let recent = |search: bool| self.made.iter().filter(move |(at, is)| *at > now - HOUR && (*is || !search)).map(|(at, _)| *at);
        // The request that has to be an hour old before there is a place again.
        let place = |search: bool, most: usize| {
            let count = recent(search).count();
            (count >= most).then(|| recent(search).nth(count - most)).flatten().map_or(0.0, |at| at + HOUR)
        };
        let apart = self.made.back().map_or(0.0, |(at, _)| at + APART);
        let searches = if ask == Ask::Search { place(true, MOST_SEARCHES) } else { 0.0 };
        [self.until, apart, place(false, MOST), searches].into_iter().fold(0.0, f64::max)
    }

    fn wait(&mut self, turn: Turn, ask: Ask) -> Waiter {
        self.came += 1;
        let waiter = Waiter { number: self.came, turn, ask };
        self.waiting.push(waiter);
        waiter
    }

    /// Whether nobody goes before this one who could go now.
    fn is_first(&self, one: Waiter, now: f64) -> bool {
        !self.waiting.iter().any(|other| (other.turn, other.number) < (one.turn, one.number) && self.next(other.turn, other.ask, now) <= now)
    }

    fn shown(&self, now: f64) -> &'static str {
        match () {
            () if self.until > now => "refusing",
            () if self.unreadable => "unreadable",
            () => "ok",
        }
    }
}

/// One that waits for its turn, for as long as it does.
struct Waiting<'a>(&'a Limiter, Waiter);

impl<'a> Waiting<'a> {
    fn new(limiter: &'a Limiter, turn: Turn, ask: Ask) -> Self {
        Self(limiter, limiter.locked().wait(turn, ask))
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.locked().waiting.retain(|one| one.number != self.1.number);
        self.0.moved.send_replace(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_798_000_000.0;

    /// given: a background lookup and a search for a new topic
    /// when: the hour still has a place for the search, and when it has none
    /// then: the search goes first, but only while it can go at all
    #[test]
    fn a_search_that_has_to_wait_an_hour_holds_up_nothing() {
        let mut state = State::default();
        let lookup = state.wait(Turn::Background, Ask::Lookup);
        let search = state.wait(Turn::First, Ask::Search);
        assert!(state.is_first(search, NOW) && !state.is_first(lookup, NOW));
        for at in 0..MOST_SEARCHES {
            state.count(NOW - 1000.0 + at as f64, Ask::Search);
        }
        assert!(state.next(Turn::First, Ask::Search, NOW) > NOW + 1000.0);
        assert!(state.is_first(lookup, NOW));
    }

    /// given: a search and then a lookup of the same importance
    /// when: the search went and another one comes
    /// then: the lookup goes before it
    #[test]
    fn those_of_the_same_importance_go_in_the_order_they_came() {
        let mut state = State::default();
        let search = state.wait(Turn::First, Ask::Search);
        let lookup = state.wait(Turn::First, Ask::Lookup);
        assert!(state.is_first(search, NOW) && !state.is_first(lookup, NOW));
        state.waiting.retain(|one| one.number != search.number);
        let next = state.wait(Turn::First, Ask::Search);
        assert!(state.is_first(lookup, NOW) && !state.is_first(next, NOW));
    }
}

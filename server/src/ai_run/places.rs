//! The places an account has for runs at once ([`MOST_AT_ONCE`]), and the
//! runs that wait for one.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex, MutexGuard};

use tokio::sync::oneshot;

use super::MOST_AT_ONCE;

#[derive(Default)]
struct Account {
    taken: usize,
    waited_for: VecDeque<oneshot::Sender<Place>>,
    background: VecDeque<oneshot::Sender<Place>>,
}

static ACCOUNTS: LazyLock<Mutex<HashMap<String, Account>>> = LazyLock::new(Default::default);

fn accounts() -> MutexGuard<'static, HashMap<String, Account>> {
    ACCOUNTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A place on an account. Dropping it gives it to the next run that waits.
pub(super) struct Place {
    /// `None` once the place has been given on.
    account: Option<String>,
}

/// A place on `account`, once there is one. Runs the user waits for go first.
pub(super) async fn take(account: &str, waited_for: bool) -> Place {
    let next = {
        let mut accounts = accounts();
        let places = accounts.entry(account.to_string()).or_default();
        if places.taken < MOST_AT_ONCE {
            places.taken += 1;
            return Place { account: Some(account.to_string()) };
        }
        let (give, next) = oneshot::channel();
        if waited_for { &mut places.waited_for } else { &mut places.background }.push_back(give);
        next
    };
    next.await.expect("a run that waits is given a place or cancelled")
}

impl Drop for Place {
    fn drop(&mut self) {
        let Some(account) = self.account.take() else { return };
        loop {
            let next = {
                let mut accounts = accounts();
                let Some(places) = accounts.get_mut(&account) else { return };
                let Some(next) = places.waited_for.pop_front().or_else(|| places.background.pop_front()) else {
                    places.taken -= 1;
                    if places.taken == 0 {
                        accounts.remove(&account);
                    }
                    return;
                };
                next
            };
            match next.send(Place { account: Some(account.clone()) }) {
                Ok(()) => return,
                // That run was cancelled while it waited.
                Err(mut place) => place.account = None,
            }
        }
    }
}

//! Sift's database: one connection that writes, and a few that read beside it.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::de::DeserializeOwned;
use serde::Serialize;

const SCHEMA: &str = include_str!("schema.sql");
const VERSION: i64 = 2;
/// What brings a database of each earlier version to the next one, version 1 first.
const CHANGES: [&str; VERSION as usize - 1] = [
    // RuTube came: every topic gets a new search plan, as after `topics::ROUNDS` searches.
    "UPDATE phrase SET runs = max(runs, 4);",
];
const READERS: usize = 4;

/// What is said when Sift is disabled while something of it still answers.
pub const CLOSED: &str = "Sift is disabled";

pub struct Store {
    writer: Mutex<Option<Connection>>,
    readers: [Mutex<Option<Connection>>; READERS],
    next: AtomicUsize,
}

impl Store {
    /// The database in `folder`, made when there is none.
    pub fn open(folder: &Path) -> Result<Self, String> {
        let file = folder.join("sift.db");
        let connect = || -> rusqlite::Result<Connection> {
            let connection = Connection::open(&file)?;
            connection.busy_timeout(Duration::from_secs(10))?;
            connection.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; PRAGMA cache_size = -16000; PRAGMA temp_store = MEMORY;")?;
            connection.set_prepared_statement_cache_capacity(64);
            Ok(connection)
        };
        let failed = |error: rusqlite::Error| format!("Sift's database could not be opened: {error}");
        let writer = connect().map_err(failed)?;
        let version: i64 = writer.query_row("PRAGMA user_version", [], |row| row.get(0)).map_err(failed)?;
        if version == 0 {
            writer.execute_batch(&format!("BEGIN; {SCHEMA} PRAGMA user_version = {VERSION}; COMMIT;")).map_err(failed)?;
        } else if version > VERSION {
            return Err("Sift's database is from a newer version of Atelier".into());
        } else {
            for (from, change) in (1..).zip(CHANGES).filter(|(from, _)| *from >= version) {
                writer.execute_batch(&format!("BEGIN; {change} PRAGMA user_version = {}; COMMIT;", from + 1)).map_err(failed)?;
            }
        }
        let mut readers = [(); READERS].map(|_| Mutex::new(None));
        for reader in &mut readers {
            let connection = connect().map_err(failed)?;
            connection.execute_batch("PRAGMA query_only = ON").map_err(failed)?;
            *reader = Mutex::new(Some(connection));
        }
        Ok(Self { writer: Mutex::new(Some(writer)), readers, next: AtomicUsize::new(0) })
    }

    pub fn read<T>(&self, work: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, String> {
        in_place(|| {
            let from = self.next.fetch_add(1, Ordering::Relaxed);
            let free = (0..READERS).find_map(|at| self.readers[(from + at) % READERS].try_lock().ok());
            let reader = free.unwrap_or_else(|| locked(&self.readers[from % READERS]));
            let connection = reader.as_ref().ok_or(CLOSED)?;
            work(connection).map_err(unreadable)
        })
    }

    /// Everything `work` changes is kept, or, when it fails, nothing.
    pub fn write<T>(&self, work: impl FnOnce(&Transaction) -> rusqlite::Result<T>) -> Result<T, String> {
        self.change(|transaction| work(transaction).map_err(unreadable))
    }

    /// Like [`Store::write`], for work that can fail for reasons of its own.
    pub fn change<T>(&self, work: impl FnOnce(&Transaction) -> Result<T, String>) -> Result<T, String> {
        in_place(|| {
            let mut writer = locked(&self.writer);
            let connection = writer.as_mut().ok_or(CLOSED)?;
            let transaction = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(unreadable)?;
            let made = work(&transaction)?;
            transaction.commit().map_err(unreadable)?;
            Ok(made)
        })
    }

    /// Close every connection. What asks afterwards is told that Sift is disabled.
    pub fn close(&self) {
        in_place(|| {
            for reader in &self.readers {
                drop(locked(reader).take());
            }
            drop(locked(&self.writer).take());
        });
    }

    /// Something Sift remembers under `name`.
    pub fn kept<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, String> {
        let text: Option<String> = self.read(|db| db.query_row("SELECT value FROM setting WHERE name = ?1", [name], |row| row.get(0)).optional())?;
        Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
    }

    pub fn keep(&self, name: &str, value: &impl Serialize) -> Result<(), String> {
        let text = serde_json::to_string(value).map_err(|error| error.to_string())?;
        self.write(|db| db.execute("INSERT INTO setting VALUES (?1, ?2) ON CONFLICT DO UPDATE SET value = excluded.value", params![name, text])).map(drop)
    }
}

fn locked<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

fn unreadable(error: rusqlite::Error) -> String {
    format!("Sift's database: {error}")
}

/// The database answers on the thread that asked. The server's other work
/// moves to another thread meanwhile.
fn in_place<T>(work: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) if runtime.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => tokio::task::block_in_place(work),
        _ => work(),
    }
}

/// A column that holds JSON.
pub fn json<T: DeserializeOwned + Default>(row: &rusqlite::Row, column: &str) -> rusqlite::Result<T> {
    Ok(row.get::<_, Option<String>>(column)?.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default())
}

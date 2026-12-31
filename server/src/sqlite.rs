//! Shared SQLite connection openers and PRAGMA defaults across Atelier's
//! databases (`settings.db`, `workbench.db`, `search.db`, `storage.db`, `sift.db`).

use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::time::Duration;

/// Default busy timeout so concurrent readers and background jobs wait cleanly
/// for short writer commits instead of failing with `SQLITE_BUSY`.
pub const DEFAULT_BUSY_TIMEOUT: Duration = Duration::from_secs(10);

/// Open a read-write SQLite database in WAL mode with `synchronous = NORMAL`
/// and [`DEFAULT_BUSY_TIMEOUT`].
pub fn open_wal(path: &Path) -> rusqlite::Result<Connection> {
    crate::io_count::install();
    let connection = Connection::open(path)?;
    connection.busy_timeout(DEFAULT_BUSY_TIMEOUT)?;
    connection.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
    Ok(connection)
}

/// Open a query-only reader connection to a WAL database already initialized by
/// [`open_wal`]. Uses `SQLITE_OPEN_READ_WRITE` with `PRAGMA query_only = 1` so
/// SQLite can initialize WAL shared memory when needed while rejecting any
/// accidental write.
pub fn open_query_only(path: &Path) -> rusqlite::Result<Connection> {
    crate::io_count::install();
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.busy_timeout(DEFAULT_BUSY_TIMEOUT)?;
    connection.execute_batch("PRAGMA query_only = 1;")?;
    Ok(connection)
}

/// Open a strictly read-only SQLite connection (`SQLITE_OPEN_READ_ONLY`) with
/// the given `busy_timeout`.
pub fn open_read_only(path: &Path, busy_timeout: Duration) -> rusqlite::Result<Connection> {
    crate::io_count::install();
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.busy_timeout(busy_timeout)?;
    Ok(connection)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_wal_configures_wal_and_cleans_up_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.db");
        {
            let conn = open_wal(&path).unwrap();
            let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
            assert_eq!(mode.to_lowercase(), "wal");
            let sync: i64 = conn.query_row("PRAGMA synchronous", [], |r| r.get(0)).unwrap();
            assert_eq!(sync, 1); // NORMAL
            conn.execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1);")
                .unwrap();
        }
        assert!(!dir.path().join("sample.db-wal").exists());
    }

    #[test]
    fn query_only_and_read_only_allow_reads_and_refuse_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.db");
        {
            let conn = open_wal(&path).unwrap();
            conn.execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (42);")
                .unwrap();
        }

        let qo = open_query_only(&path).unwrap();
        let v: i64 = qo.query_row("SELECT x FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 42);
        assert!(qo.execute("INSERT INTO t VALUES (7)", []).is_err());

        let ro = open_read_only(&path, DEFAULT_BUSY_TIMEOUT).unwrap();
        let v: i64 = ro.query_row("SELECT x FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 42);
        assert!(ro.execute("INSERT INTO t VALUES (8)", []).is_err());
    }
}

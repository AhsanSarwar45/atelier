//! Every read and write SQLite makes, and every file a job reads through
//! `maintenance::Paced`, counted by the work that made it.
//!
//! `install` puts a SQLite VFS (virtual file system) in front of the
//! platform's own and makes it the default, so every connection the app
//! opens goes through it. The VFS adds the bytes of each read, write and
//! memory-mapped fetch to the counter of the work running on that thread:
//! the job named with `doing`, or else the thread's own name.
//!
//! The counts are what SQLite asked of its files, whether the kernel's page
//! cache answered or the disk did: a job that reads a gigabyte the cache
//! happens to hold has still done a gigabyte of work. `report` lists them,
//! and flags work that did more than `BUDGET` in its last minute.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::ffi;
use serde::Serialize;

/// What one piece of work may read and write together in a minute before it
/// is flagged.
pub const BUDGET: u64 = 4 * 1024 * 1024;
const MINUTE: Duration = Duration::from_secs(60);

pub struct Counter {
    read: AtomicU64,
    written: AtomicU64,
    /// When the current minute began, the total then, and what the last
    /// whole minute did.
    minute: Mutex<(Instant, u64, u64)>,
}

impl Counter {
    fn new() -> Self {
        Self { read: AtomicU64::new(0), written: AtomicU64::new(0), minute: Mutex::new((Instant::now(), 0, 0)) }
    }

    fn total(&self) -> u64 {
        self.read.load(Ordering::Relaxed) + self.written.load(Ordering::Relaxed)
    }

    /// What the last whole minute did, rolling the minute over if it ended.
    fn last_minute(&self) -> u64 {
        let mut minute = self.minute.lock().unwrap_or_else(|p| p.into_inner());
        let elapsed = minute.0.elapsed();
        if elapsed >= MINUTE {
            let total = self.total();
            let did = total - minute.1;
            // A gap of several minutes is shared out over them.
            minute.2 = (did as u128 * MINUTE.as_millis() / elapsed.as_millis().max(1)) as u64;
            *minute = (Instant::now(), total, minute.2);
        }
        minute.2
    }
}

fn counters() -> &'static Mutex<BTreeMap<String, Arc<Counter>>> {
    static COUNTERS: OnceLock<Mutex<BTreeMap<String, Arc<Counter>>>> = OnceLock::new();
    COUNTERS.get_or_init(Default::default)
}

fn counter(name: &str) -> Arc<Counter> {
    counters()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .entry(name.to_string())
        .or_insert_with(|| Arc::new(Counter::new()))
        .clone()
}

thread_local! {
    /// The work this thread is doing now, and the thread's own counter.
    static CURRENT: RefCell<(Option<Arc<Counter>>, Option<Arc<Counter>>)> = const { RefCell::new((None, None)) };
}

fn charge(read: u64, written: u64) {
    let _ = CURRENT.try_with(|current| {
        let mut current = current.borrow_mut();
        if current.0.is_none() && current.1.is_none() {
            let name = std::thread::current().name().map(thread_kind).unwrap_or("unnamed thread").to_string();
            current.1 = Some(counter(&name));
        }
        let counter = current.0.as_ref().or(current.1.as_ref()).expect("set above");
        counter.read.fetch_add(read, Ordering::Relaxed);
        counter.written.fetch_add(written, Ordering::Relaxed);
    });
}

/// Count a file read made outside SQLite, such as a job reading a program
/// file, against the work running on this thread.
pub fn file_read(bytes: u64) {
    charge(bytes, 0);
}

/// A thread's name without the number that tells pool threads apart.
fn thread_kind(name: &str) -> &str {
    name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '-')
}

/// While the guard lives, what this thread reads and writes is `name`'s.
pub struct Doing(Option<Arc<Counter>>);

pub fn doing(name: &str) -> Doing {
    let counter = counter(name);
    Doing(CURRENT.with(|current| current.borrow_mut().0.replace(counter)))
}

impl Drop for Doing {
    fn drop(&mut self) {
        let before = self.0.take();
        let _ = CURRENT.try_with(|current| current.borrow_mut().0 = before);
    }
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Work {
    pub name: String,
    pub read: u64,
    pub written: u64,
    pub last_minute: u64,
    pub over_budget: bool,
}

/// Each piece of work's reads and writes since the app started.
pub fn report() -> Vec<Work> {
    let counters: Vec<(String, Arc<Counter>)> = counters()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .map(|(name, counter)| (name.clone(), counter.clone()))
        .collect();
    counters
        .into_iter()
        .map(|(name, counter)| {
            let last_minute = counter.last_minute();
            Work {
                name,
                read: counter.read.load(Ordering::Relaxed),
                written: counter.written.load(Ordering::Relaxed),
                last_minute,
                over_budget: last_minute > BUDGET,
            }
        })
        .collect()
}

/* ------------------------------------------------------------------ VFS */

const NAME: &CStr = c"atelier-counted";

/// The platform's own VFS, which every call is passed on to.
struct Real(*mut ffi::sqlite3_vfs);
// SAFETY: SQLite's VFS objects are made to be shared by every thread.
unsafe impl Send for Real {}
unsafe impl Sync for Real {}
static REAL: OnceLock<Real> = OnceLock::new();

/// Our file: SQLite's header, then the real file's own state.
#[repr(C)]
struct File {
    base: ffi::sqlite3_file,
}

unsafe fn inner(file: *mut ffi::sqlite3_file) -> *mut ffi::sqlite3_file {
    (file as *mut u8).add(std::mem::size_of::<File>()) as *mut ffi::sqlite3_file
}

unsafe fn methods(file: *mut ffi::sqlite3_file) -> &'static ffi::sqlite3_io_methods {
    &*(*inner(file)).pMethods
}

/// Make every connection opened from now on count its reads and writes.
/// Safe to call more than once.
pub fn install() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| unsafe {
        ffi::sqlite3_initialize();
        let real = ffi::sqlite3_vfs_find(std::ptr::null());
        if real.is_null() {
            return;
        }
        let _ = REAL.set(Real(real));
        // A copy of the platform's VFS: the same functions and their own
        // data, with a larger file and our open.
        let mut vfs: ffi::sqlite3_vfs = std::ptr::read(real);
        vfs.szOsFile = (std::mem::size_of::<File>() as c_int) + (*real).szOsFile;
        vfs.zName = NAME.as_ptr();
        vfs.pNext = std::ptr::null_mut();
        vfs.xOpen = Some(open);
        let vfs = Box::leak(Box::new(vfs));
        ffi::sqlite3_vfs_register(vfs, 1);
    });
}

static METHODS: ffi::sqlite3_io_methods = ffi::sqlite3_io_methods {
    iVersion: 3,
    xClose: Some(close),
    xRead: Some(read),
    xWrite: Some(write),
    xTruncate: Some(truncate),
    xSync: Some(sync),
    xFileSize: Some(file_size),
    xLock: Some(lock),
    xUnlock: Some(unlock),
    xCheckReservedLock: Some(check_reserved_lock),
    xFileControl: Some(file_control),
    xSectorSize: Some(sector_size),
    xDeviceCharacteristics: Some(device_characteristics),
    xShmMap: Some(shm_map),
    xShmLock: Some(shm_lock),
    xShmBarrier: Some(shm_barrier),
    xShmUnmap: Some(shm_unmap),
    xFetch: Some(fetch),
    xUnfetch: Some(unfetch),
};

unsafe extern "C" fn open(
    _vfs: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    file: *mut ffi::sqlite3_file,
    flags: c_int,
    out_flags: *mut c_int,
) -> c_int {
    let real = REAL.get().expect("installed").0;
    let inner = inner(file);
    (*file).pMethods = std::ptr::null();
    let result = ((*real).xOpen.expect("a VFS opens files"))(real, name, inner, flags, out_flags);
    if !(*inner).pMethods.is_null() {
        (*file).pMethods = &METHODS;
    }
    result
}

unsafe extern "C" fn close(file: *mut ffi::sqlite3_file) -> c_int {
    (methods(file).xClose.expect("close"))(inner(file))
}

unsafe extern "C" fn read(file: *mut ffi::sqlite3_file, buffer: *mut c_void, amount: c_int, offset: i64) -> c_int {
    charge(amount.max(0) as u64, 0);
    (methods(file).xRead.expect("read"))(inner(file), buffer, amount, offset)
}

unsafe extern "C" fn write(file: *mut ffi::sqlite3_file, buffer: *const c_void, amount: c_int, offset: i64) -> c_int {
    charge(0, amount.max(0) as u64);
    (methods(file).xWrite.expect("write"))(inner(file), buffer, amount, offset)
}

unsafe extern "C" fn truncate(file: *mut ffi::sqlite3_file, size: i64) -> c_int {
    (methods(file).xTruncate.expect("truncate"))(inner(file), size)
}

unsafe extern "C" fn sync(file: *mut ffi::sqlite3_file, flags: c_int) -> c_int {
    (methods(file).xSync.expect("sync"))(inner(file), flags)
}

unsafe extern "C" fn file_size(file: *mut ffi::sqlite3_file, size: *mut i64) -> c_int {
    (methods(file).xFileSize.expect("file size"))(inner(file), size)
}

unsafe extern "C" fn lock(file: *mut ffi::sqlite3_file, level: c_int) -> c_int {
    (methods(file).xLock.expect("lock"))(inner(file), level)
}

unsafe extern "C" fn unlock(file: *mut ffi::sqlite3_file, level: c_int) -> c_int {
    (methods(file).xUnlock.expect("unlock"))(inner(file), level)
}

unsafe extern "C" fn check_reserved_lock(file: *mut ffi::sqlite3_file, out: *mut c_int) -> c_int {
    (methods(file).xCheckReservedLock.expect("check reserved lock"))(inner(file), out)
}

unsafe extern "C" fn file_control(file: *mut ffi::sqlite3_file, op: c_int, arg: *mut c_void) -> c_int {
    (methods(file).xFileControl.expect("file control"))(inner(file), op, arg)
}

unsafe extern "C" fn sector_size(file: *mut ffi::sqlite3_file) -> c_int {
    (methods(file).xSectorSize.expect("sector size"))(inner(file))
}

unsafe extern "C" fn device_characteristics(file: *mut ffi::sqlite3_file) -> c_int {
    (methods(file).xDeviceCharacteristics.expect("device characteristics"))(inner(file))
}

unsafe extern "C" fn shm_map(
    file: *mut ffi::sqlite3_file,
    region: c_int,
    size: c_int,
    extend: c_int,
    out: *mut *mut c_void,
) -> c_int {
    match methods(file).xShmMap {
        Some(map) if methods(file).iVersion >= 2 => map(inner(file), region, size, extend, out),
        _ => ffi::SQLITE_IOERR,
    }
}

unsafe extern "C" fn shm_lock(file: *mut ffi::sqlite3_file, offset: c_int, n: c_int, flags: c_int) -> c_int {
    match methods(file).xShmLock {
        Some(lock) if methods(file).iVersion >= 2 => lock(inner(file), offset, n, flags),
        _ => ffi::SQLITE_IOERR,
    }
}

unsafe extern "C" fn shm_barrier(file: *mut ffi::sqlite3_file) {
    if let Some(barrier) = methods(file).xShmBarrier.filter(|_| methods(file).iVersion >= 2) {
        barrier(inner(file));
    }
}

unsafe extern "C" fn shm_unmap(file: *mut ffi::sqlite3_file, delete: c_int) -> c_int {
    match methods(file).xShmUnmap {
        Some(unmap) if methods(file).iVersion >= 2 => unmap(inner(file), delete),
        _ => ffi::SQLITE_OK,
    }
}

/// A page read through the file's memory map instead of `read`.
unsafe extern "C" fn fetch(file: *mut ffi::sqlite3_file, offset: i64, amount: c_int, out: *mut *mut c_void) -> c_int {
    match methods(file).xFetch {
        Some(fetch) if methods(file).iVersion >= 3 => {
            let result = fetch(inner(file), offset, amount, out);
            if result == ffi::SQLITE_OK && !(*out).is_null() {
                charge(amount.max(0) as u64, 0);
            }
            result
        }
        _ => {
            *out = std::ptr::null_mut();
            ffi::SQLITE_OK
        }
    }
}

unsafe extern "C" fn unfetch(file: *mut ffi::sqlite3_file, offset: i64, page: *mut c_void) -> c_int {
    match methods(file).xUnfetch {
        Some(unfetch) if methods(file).iVersion >= 3 => unfetch(inner(file), offset, page),
        _ => ffi::SQLITE_OK,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_reading_a_file_through_its_pace_is_counted() {
        use std::io::Read;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("program");
        std::fs::write(&path, vec![7u8; 300_000]).unwrap();
        let name = format!("file work {}", std::process::id());
        {
            let _doing = doing(&name);
            let pace = crate::maintenance::Pace::unlimited();
            let mut file = crate::maintenance::Paced::new(std::fs::File::open(&path).unwrap(), &pace);
            std::io::copy(&mut file.by_ref(), &mut std::io::sink()).unwrap();
        }
        let work = report().into_iter().find(|work| work.name == name).expect("the work is reported");
        assert_eq!(work.read, 300_000);
    }

    #[test]
    fn a_connection_counts_its_reads_and_writes_to_the_work_doing_them() {
        install();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("counted.db");
        let name = format!("test work {}", std::process::id());
        {
            let _doing = doing(&name);
            let connection = rusqlite::Connection::open(&path).unwrap();
            connection
                .execute_batch(
                    "CREATE TABLE t (x TEXT);
                     WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
                     INSERT INTO t SELECT hex(randomblob(500)) FROM n;",
                )
                .unwrap();
            drop(connection);
            let connection = rusqlite::Connection::open(&path).unwrap();
            let _: i64 = connection.query_row("SELECT count(*) FROM t", [], |row| row.get(0)).unwrap();
        }
        let work = report().into_iter().find(|work| work.name == name).expect("the work is listed");
        assert!(work.written > 1_000_000, "{work:?}");
        assert!(work.read > 1_000_000, "{work:?}");
    }
}

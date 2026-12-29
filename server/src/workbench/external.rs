//! Read-only observation of conversations open in another provider process.
//!
//! Atelier must not offer to resume a conversation while a terminal or a
//! different host owns it. How a provider's programs show that is its adapter's
//! answer (`provider_cli::terminal_chats`). Here are what is said of such a
//! chat, whose a process is, and how the end of a record is read.

use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

use crate::provider_cli;

/// Process provenance carried through the ACP adapter into its provider.
///
/// A random value belongs to one running Atelier process. It survives a
/// driver-channel failure and provider reparenting, while a new Atelier process
/// receives a different value and therefore treats survivors from an older
/// instance as external.
pub const OWNER_ENV: &str = "ATELIER_PROVIDER_OWNER";

pub fn owner_token() -> &'static str {
    static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TOKEN.get_or_init(|| uuid::Uuid::new_v4().to_string())
}

pub(super) fn carries_owner_token(pid: u32, proc_root: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        let Ok(environment) = fs::read(proc_root.join(pid.to_string()).join("environ")) else {
            return false;
        };
        environment.split(|byte| *byte == 0).any(|entry| {
            entry
                .strip_prefix(format!("{OWNER_ENV}=").as_bytes())
                .is_some_and(|value| value == owner_token().as_bytes())
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (pid, proc_root);
        false
    }
}

/// Whether a provider belongs to this running Atelier instance.
///
/// The explicit token is authoritative and remains readable after its adapter
/// dies. Process-group ancestry is retained as the startup fallback for an
/// adapter/provider that has not inherited the token yet.
pub fn owned_by_this_process(pid: u32, proc_root: &Path) -> bool {
    carries_owner_token(pid, proc_root) || in_a_group_this_process_started(pid, proc_root)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSession {
    /// The provider's id.
    #[serde(skip)]
    pub provider: &'static str,
    /// The chat's id at the provider.
    pub id: String,
    pub client: ExternalClient,
    pub doing: ExternalDoing,
    pub detail: Option<String>,
    pub told: bool,
    pub since: Option<i64>,
    pub turn_since: Option<i64>,
    pub typical_ms: Option<i64>,
    pub pids: BTreeSet<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExternalClient {
    Terminal,
    Program,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExternalDoing {
    Unknown,
    Idle,
    Working,
    Thinking,
    Answering,
    Running,
    Compacting,
    Waiting,
    Retrying,
    Helping,
}

/** One provider-neutral reading of activity observed in a native record. */
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderActivity {
    pub doing: ExternalDoing,
    pub detail: Option<String>,
    pub since: Option<i64>,
    pub turn_since: Option<i64>,
}

impl ProviderActivity {
    pub fn idle() -> Self {
        Self { doing: ExternalDoing::Idle, detail: None, since: None, turn_since: None }
    }

    pub fn unknown() -> Self {
        Self { doing: ExternalDoing::Unknown, ..Self::idle() }
    }
}

/// What each chat is doing, read from the end of its record. It is asked of
/// every open chat every beat, so a record that has not changed answers what
/// it answered last time instead of being read again (bw-xeeqg.8).
pub struct ActivityAtEnd {
    of: fn(&[String]) -> ProviderActivity,
    seen: Mutex<HashMap<PathBuf, (u64, SystemTime, ProviderActivity)>>,
}

impl ActivityAtEnd {
    /// How much of the end of a record is read.
    const READ: u64 = 256 * 1024;

    /// `of` is given the last lines of a record.
    pub fn new(of: fn(&[String]) -> ProviderActivity) -> Self {
        Self { of, seen: Mutex::default() }
    }

    pub fn read(&self, record: &Path) -> ProviderActivity {
        let stamp = fs::metadata(record).ok().and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
        if let Some((size, moved)) = stamp {
            if let Some((seen_size, seen_moved, activity)) = self.seen.lock().unwrap_or_else(|e| e.into_inner()).get(record) {
                if (*seen_size, *seen_moved) == (size, moved) {
                    return activity.clone();
                }
            }
        }
        let activity = (self.of)(&last_lines(record, Self::READ).unwrap_or_default());
        if let Some((size, moved)) = stamp {
            let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
            if seen.len() >= 512 {
                seen.clear();
            }
            seen.insert(record.to_path_buf(), (size, moved, activity.clone()));
        }
        activity
    }
}

/// The whole lines in the last `most` bytes of a file.
fn last_lines(path: &Path, most: u64) -> std::io::Result<Vec<String>> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let length = size.min(most);
    file.seek(SeekFrom::Start(size - length))?;
    let mut bytes = Vec::with_capacity(length as usize);
    file.read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.lines().skip(usize::from(size > length)).map(str::to_string).collect())
}

/// The first line of what a chat is doing, short enough for a row of the list.
pub fn short_detail(text: &str) -> Option<String> {
    const ROOM: usize = 96;
    let line = text.lines().next()?.trim();
    if line.is_empty() {
        return None;
    }
    if line.chars().count() <= ROOM {
        return Some(line.to_string());
    }
    let mut short = line.chars().take(ROOM).collect::<String>();
    if let Some(end) = short.rfind(char::is_whitespace) {
        short.truncate(end);
    }
    Some(format!("{}…", short.trim_end()))
}

/// When the conversation itself last said anything, from the last line that
/// carries a clock.
///
/// Not the file's modified time. A record collects bookkeeping rows with no
/// timestamp on them — `mode`, `permission-mode`, `bridge-session` — and those
/// move the file without the conversation moving, so an mtime cannot be used to
/// decide whether a state a session announced is over.
pub fn spoke_at(path: &Path) -> Option<i64> {
    record_tail(path).spoke_at
}

/// What a record's last lines say: its last row, and the clock of the last
/// row that carries one.
#[derive(Clone, Default)]
struct RecordTail {
    row: Option<Arc<Value>>,
    spoke_at: Option<i64>,
}

const TAIL_FIRST: u64 = 65_536;
const TAIL_MOST: u64 = 1_048_576;

/// A record's tail, read again only when the file changed.
///
/// The hold beat asks this of every live chat's record and every recent
/// subagent's, every two seconds. Each ask used to read the last megabyte and
/// parse it, twice per record, whether or not a byte had been written since:
/// several megabytes a beat for a few quiet chats (bw-xeeqg.8). An unchanged
/// file now answers from memory, and a changed one is read from a small
/// window that widens only while the rows it needs are not in it yet.
fn record_tail(path: &Path) -> RecordTail {
    static SEEN: LazyLock<Mutex<HashMap<PathBuf, (u64, SystemTime, RecordTail)>>> =
        LazyLock::new(Default::default);
    let Some((size, moved)) = fs::metadata(path)
        .ok()
        .and_then(|meta| Some((meta.len(), meta.modified().ok()?)))
    else {
        return RecordTail::default();
    };
    if let Some((seen_size, seen_moved, tail)) =
        SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(path)
    {
        if (*seen_size, *seen_moved) == (size, moved) {
            return tail.clone();
        }
    }
    let tail = read_record_tail(path, size);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.len() >= 512 {
        seen.clear();
    }
    seen.insert(path.to_path_buf(), (size, moved, tail.clone()));
    tail
}

fn read_record_tail(path: &Path, size: u64) -> RecordTail {
    let mut tail = RecordTail::default();
    let Ok(mut file) = File::open(path) else {
        return tail;
    };
    let most = size.min(TAIL_MOST);
    let mut length = size.min(TAIL_FIRST);
    loop {
        let mut bytes = Vec::with_capacity(length as usize);
        if file.seek(SeekFrom::Start(size - length)).is_err()
            || (&mut file).take(length).read_to_end(&mut bytes).is_err()
        {
            return tail;
        }
        let text = String::from_utf8_lossy(&bytes);
        let mut lines: Vec<&str> = text.lines().collect();
        // A window that starts inside the file starts inside a line.
        if length < size && !lines.is_empty() {
            lines.remove(0);
        }
        for line in lines.into_iter().rev() {
            let Ok(row) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if tail.spoke_at.is_none() {
                tail.spoke_at = row["timestamp"].as_str().and_then(stamp_ms);
            }
            if tail.row.is_none() {
                tail.row = Some(Arc::new(row));
            }
            if tail.spoke_at.is_some() {
                return tail;
            }
        }
        if length >= most {
            return tail;
        }
        length = (length * 4).min(most);
        tail = RecordTail::default();
    }
}

/// An RFC 3339 stamp as milliseconds since the epoch.
pub fn stamp_ms(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|when| when.timestamp_millis())
}

/// The last row of a record.
pub fn last_row(path: &Path) -> Option<Arc<Value>> {
    record_tail(path).row
}

/// When a process started, in the clock ticks of its `/proc` line.
pub fn proc_start(stat: &str) -> Option<&str> {
    let close = stat.rfind(')')?;
    stat[close + 1..].split_whitespace().nth(19)
}

/// One process, told apart from any later process that reuses its pid.
///
/// The start time comes from `/proc` on Linux. Elsewhere only the pid is known,
/// which is enough for the one use this has: remembering a process between
/// scans that are two seconds apart.
pub fn process_identity(pid: u32, proc_root: &Path) -> (u32, Option<String>) {
    #[cfg(target_os = "linux")]
    {
        let started = fs::read_to_string(proc_root.join(pid.to_string()).join("stat"))
            .ok()
            .and_then(|line| proc_start(&line).map(str::to_string));
        (pid, started)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = proc_root;
        (pid, None)
    }
}

/// Whether `pid` runs in a process group this very process started.
///
/// The provider drivers this app attaches go through the ACP adapters, and
/// the adapter crate makes each adapter the leader of its own process group so
/// the whole tree can be torn down together (agent-client-protocol,
/// `spawn_process`). The provider process under it — the one that writes the
/// marker — is therefore in a group whose leader is our own child, and no
/// process anybody else started is: a chat typed at in this app's own terminal
/// pane sits in a job-control group of its own, whose leader is the
/// provider itself and whose parent is the shell, not us.
///
/// This is what tells our own freshly spawned process from a stranger's in the
/// seconds before the driver is registered and the chat's id written down —
/// the seconds a chat opened while it was still starting used to spend drawn as
/// somebody else's (bw-cwap). Read straight off the process table, because the
/// table is the only thing that is true from the first instant the process
/// exists.
///
/// The group leader's own pid is never "ours" by this rule — a direct child is
/// a plain child, and the takeover path counts on a plain child counting as an
/// external session (registry.rs, the takeover test). Only the members under a leader we own.
pub fn in_a_group_this_process_started(pid: u32, proc_root: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        // After the executable's name, the fields resume at 3: state, ppid, pgrp.
        fn fields(proc_root: &Path, pid: u32) -> Option<(u32, u32)> {
            let stat = fs::read_to_string(proc_root.join(pid.to_string()).join("stat")).ok()?;
            let close = stat.rfind(')')?;
            let mut after = stat[close + 1..].split_whitespace().skip(1);
            let ppid = after.next()?.parse::<u32>().ok()?;
            let pgrp = after.next()?.parse::<u32>().ok()?;
            Some((ppid, pgrp))
        }
        let Some((_, group)) = fields(proc_root, pid) else {
            return false;
        };
        if group == pid {
            return false;
        }
        fields(proc_root, group)
            .is_some_and(|(leader_parent, _)| leader_parent == std::process::id())
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let _ = proc_root;
        fn ask(pid: u32, column: &str) -> Option<u32> {
            let out = crate::launch::blocking(crate::launch::Purpose::Probe, "ps")
                .args(["-o", &format!("{column}="), "-p", &pid.to_string()])
                .output()
                .ok()?;
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse::<u32>()
                .ok()
        }
        let Some(group) = ask(pid, "pgid") else {
            return false;
        };
        if group == pid {
            return false;
        }
        ask(group, "ppid").is_some_and(|leader_parent| leader_parent == std::process::id())
    }
    #[cfg(windows)]
    {
        let _ = (pid, proc_root);
        false
    }
}

/// Whether the exact PID of a provider process that has the conversation open
/// still exists. This is intentionally separate from discovery: callers may
/// only use PIDs already attributed to the requested conversation by
/// `external_sessions`.
pub fn pid_alive(pid: u32, proc_root: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        // An exited child remains in `/proc` as `Z` until its parent reaps it,
        // but it no longer owns files, sockets, or a provider conversation.
        // Treating that bookkeeping row as live makes takeover wait three
        // seconds and then fail even though SIGTERM worked.
        fs::read_to_string(proc_root.join(pid.to_string()).join("stat"))
            .ok()
            .is_some_and(|stat| {
                let Some(close) = stat.rfind(')') else {
                    return false;
                };
                stat[close + 1..]
                    .split_whitespace()
                    .next()
                    .is_some_and(|state| state != "Z")
            })
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let _ = proc_root;
        let Some(pid) = i32::try_from(pid).ok() else {
            return false;
        };
        if unsafe { libc::kill(pid, 0) } != 0 {
            return false;
        }
        // As on Linux, an unreaped child no longer owns the conversation.
        // `kill(pid, 0)` alone cannot distinguish that bookkeeping process.
        !crate::launch::blocking(crate::launch::Purpose::Probe, "ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .ok()
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .is_some_and(|state| state.trim_start().starts_with('Z'))
    }
    #[cfg(windows)]
    {
        let _ = proc_root;
        crate::launch::blocking(crate::launch::Purpose::Probe, "tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .ok()
            .is_some_and(|out| String::from_utf8_lossy(&out.stdout).contains(&pid.to_string()))
    }
}

/// Ask the exact provider process with the conversation open to release it.
pub fn terminate_pid(pid: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let pid = i32::try_from(pid).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "PID is outside Unix range",
            )
        })?;
        let result = unsafe { libc::kill(pid, libc::SIGTERM) };
        if result == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        let status = crate::launch::blocking(crate::launch::Purpose::Probe, "taskkill")
            .args(["/PID", &pid.to_string()])
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other(format!(
                "taskkill failed for provider process {pid}"
            )))
        }
    }
}

/// When a process started, in seconds since the epoch, from `/proc`.
pub fn process_started_at(proc_root: &Path, pid: u32) -> Option<i64> {
    let stat = fs::read_to_string(proc_root.join(pid.to_string()).join("stat")).ok()?;
    // The command name can hold spaces and brackets; fields resume after
    // its closing bracket, with the start time the 20th of them.
    let ticks: i64 = stat
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()?;
    let boot: i64 = fs::read_to_string(proc_root.join("stat"))
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()?;
    // SAFETY: sysconf reads a constant and has no preconditions.
    let hertz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    (hertz > 0).then(|| boot + ticks / hertz as i64)
}

/// The chats that programs on this computer have open, of every provider and
/// every account. `accounts` gives the folders of a provider's accounts.
///
/// An id says nothing by its case, and a chat found twice is one chat, open in
/// all the processes that were found: one terminal's chat can turn up under two
/// accounts. Reading only the account the server started with meant that a chat
/// open in a terminal on another account read as nobody's (bw-5ihw.8).
pub fn external_sessions(accounts: impl Fn(&str) -> Vec<PathBuf>, proc_root: &Path, now_ms: i64) -> Vec<ExternalSession> {
    let mut all: BTreeMap<(String, &str), ExternalSession> = BTreeMap::new();
    for cli in provider_cli::all() {
        let Some(chats) = cli.terminal_chats().yes() else { continue };
        for open in chats.open_now(&accounts(cli.about().id), proc_root, now_ms) {
            all.entry((open.id.to_lowercase(), open.provider))
                .and_modify(|known| known.pids.extend(&open.pids))
                .or_insert(open);
        }
    }
    all.into_values().collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineGrowth {
    pub lines: Vec<String>,
    pub rewritten: bool,
    pub bytes_read: u64,
}

/// Reads the lines a JSONL record gains. It emits only newline-terminated
/// records and never duplicates one.
pub struct LineTail {
    path: PathBuf,
    position: u64,
    partial: Vec<u8>,
}

impl LineTail {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            position: 0,
            partial: Vec::new(),
        }
    }
    pub fn position(&self) -> u64 {
        self.position
    }
    pub fn through_line(&self) -> u64 {
        self.position.saturating_sub(self.partial.len() as u64)
    }
    pub fn seek(&mut self, position: u64) {
        self.position = position;
        self.partial.clear();
    }
    pub fn to_end(&mut self) {
        self.position = fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        self.partial.clear();
    }

    pub fn grown(&mut self) -> std::io::Result<LineGrowth> {
        let size = match fs::metadata(&self.path) {
            Ok(metadata) => metadata.len(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(LineGrowth::default())
            }
            Err(error) => return Err(error),
        };
        if size < self.position {
            self.position = size;
            self.partial.clear();
            return Ok(LineGrowth {
                rewritten: true,
                ..LineGrowth::default()
            });
        }
        if size == self.position {
            return Ok(LineGrowth::default());
        }
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(self.position))?;
        let mut fresh = Vec::with_capacity((size - self.position) as usize);
        file.take(size - self.position).read_to_end(&mut fresh)?;
        let bytes_read = fresh.len() as u64;
        self.position += bytes_read;
        self.partial.extend(fresh);
        let whole = self.partial.iter().rposition(|byte| *byte == b'\n').map_or(0, |last| last + 1);
        let rest = self.partial.split_off(whole);
        let whole = std::mem::replace(&mut self.partial, rest);
        let lines = whole
            .split_inclusive(|byte| *byte == b'\n')
            .filter_map(|line| {
                let line = line.strip_suffix(b"\n").unwrap_or(line);
                String::from_utf8(line.strip_suffix(b"\r").unwrap_or(line).to_vec()).ok()
            })
            .collect();
        Ok(LineGrowth {
            lines,
            rewritten: false,
            bytes_read,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_record_tail_is_read_again_only_when_the_file_changed() {
        let directory = tempfile::tempdir().unwrap();
        let record = directory.path().join("chat.jsonl");
        // The clock sits 200 KB back, behind rows that carry none, so the
        // first window misses it and the read must widen to find it.
        let mut text = String::from("{\"type\":\"user\",\"timestamp\":\"2026-09-27T00:00:00Z\"}\n");
        for _ in 0..2_000 {
            text.push_str(&format!("{{\"type\":\"mode\",\"pad\":\"{}\"}}\n", "x".repeat(100)));
        }
        fs::write(&record, &text).unwrap();
        let spoke = stamp_ms("2026-09-27T00:00:00Z");
        assert_eq!(spoke_at(&record), spoke);
        assert_eq!(last_row(&record).unwrap()["type"], "mode");

        // Same size and the same modified time: the answer comes from memory,
        // so even a different clock on disk is not read.
        let moved = fs::metadata(&record).unwrap().modified().unwrap();
        fs::write(&record, text.replacen("2026-09-27", "2026-09-28", 1)).unwrap();
        File::options().write(true).open(&record).unwrap().set_modified(moved).unwrap();
        assert_eq!(spoke_at(&record), spoke);

        // A written line changes the file, and the new last row answers.
        let mut file = File::options().append(true).open(&record).unwrap();
        writeln!(file, "{{\"type\":\"assistant\",\"timestamp\":\"2026-09-27T00:00:05Z\"}}").unwrap();
        drop(file);
        assert_eq!(spoke_at(&record), stamp_ms("2026-09-27T00:00:05Z"));
        assert_eq!(last_row(&record).unwrap()["type"], "assistant");
    }

    const CHAT: &str = "6f729ab8-6b7d-4ad6-a78e-5dc8cc05eddb";

    fn stat(start: &str) -> String {
        let mut fields = vec!["S"; 19];
        fields.push(start);
        format!("42 (codex (worker)) {}", fields.join(" "))
    }

    #[cfg(unix)]
    #[test]
    fn provider_pid_signals_fail_closed_outside_the_unix_pid_range() {
        let error = terminate_pid(u32::MAX).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }

    /// A chat open in a terminal on a second account is still detected.
    ///
    /// Each account keeps its own `sessions/` directory of markers, and the
    /// scan used to be handed one of them — the directory the server booted
    /// with — so a terminal chat on the work account read as nobody's, and the
    /// app would have let a second driver into it (bw-5ihw.8).
    #[test]
    fn a_hold_is_found_under_whichever_account_keeps_it() {
        const WORK_CHAT: &str = "99999999-9999-4999-8999-999999999999";
        let root = tempfile::tempdir().unwrap();
        let proc_root = root.path().join("proc");
        let mine = root.path().join("claude");
        let work = root.path().join("profiles/claude/work");
        for (config, pid, chat) in [(&mine, "42", CHAT), (&work, "43", WORK_CHAT)] {
            let sessions = config.join("sessions");
            fs::create_dir_all(&sessions).unwrap();
            fs::create_dir_all(proc_root.join(pid)).unwrap();
            fs::write(proc_root.join(format!("{pid}/stat")), stat("9001")).unwrap();
            let marker = serde_json::json!({
                "sessionId": chat, "pid": pid.parse::<u32>().unwrap(), "cwd": "/project",
                "startedAt": 100, "procStart": "9001", "entrypoint": "cli",
                "kind": "interactive"
            });
            fs::write(sessions.join(format!("{pid}.json")), marker.to_string()).unwrap();
        }
        let open = |claude: &[&PathBuf]| -> Vec<String> {
            let accounts = |provider: &str| match provider {
                "claude" => claude.iter().map(|folder| folder.to_path_buf()).collect(),
                _ => Vec::new(),
            };
            external_sessions(accounts, &proc_root, 1_000).into_iter().map(|chat| chat.id.to_lowercase()).collect()
        };
        assert_eq!(open(&[&mine]), [CHAT], "only the account the server started with");
        assert_eq!(open(&[&mine, &work]), [CHAT, WORK_CHAT]);

        // The same account named twice is still one chat, which is what makes
        // walking overlapping lists safe.
        let twice = open(&[&mine, &mine]);
        assert_eq!(twice.len(), 1);
    }

    #[test]
    fn native_workbench_services_external_tail_never_duplicates_or_emits_partial_lines() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("record.jsonl");
        let mut file = File::create(&path).unwrap();
        file.write_all("one\ntw".as_bytes()).unwrap();
        file.flush().unwrap();
        let mut tail = LineTail::new(&path);
        let first = tail.grown().unwrap();
        assert_eq!(first.lines, ["one"]);
        assert_eq!(tail.through_line(), 4);
        file.write_all("o\nthree\n".as_bytes()).unwrap();
        file.flush().unwrap();
        assert_eq!(tail.grown().unwrap().lines, ["two", "three"]);
        assert!(tail.grown().unwrap().lines.is_empty());

        fs::write(&path, "x\n").unwrap();
        let rewritten = tail.grown().unwrap();
        assert!(rewritten.rewritten);
        assert!(rewritten.lines.is_empty());
    }

    #[test]
    fn what_a_chat_is_doing_is_read_from_the_whole_lines_at_the_end_of_a_changed_record() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("record.jsonl");
        let at_end = ActivityAtEnd::new(|lines| ProviderActivity { detail: Some(lines.join(" ")), ..ProviderActivity::idle() });
        let write = |text: &str, seconds: u64| {
            fs::write(&path, text).unwrap();
            File::options().write(true).open(&path).unwrap().set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds)).unwrap();
            at_end.read(&path).detail.unwrap()
        };
        assert_eq!(write("one\ntwo\n", 1), "one two");
        assert_eq!(write("six\ntwo\n", 1), "one two", "the same size and time is not read again");
        assert_eq!(write("six\ntwo\n", 2), "six two");
        let long = "x".repeat(ActivityAtEnd::READ as usize);
        assert_eq!(write(&format!("{long}\nlast\n"), 3), "last", "a line cut at its start is left out");
    }

    #[test]
    fn native_workbench_services_external_proc_stat_uses_the_last_parenthesis() {
        assert_eq!(proc_start(&stat("12345")), Some("12345"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn explicit_owner_token_survives_without_process_ancestry() {
        let root = tempfile::tempdir().unwrap();
        let process = root.path().join("42");
        std::fs::create_dir(&process).unwrap();
        std::fs::write(
            process.join("environ"),
            format!("PATH=/bin\0{OWNER_ENV}={}\0", owner_token()),
        )
        .unwrap();

        // There is deliberately no stat file and therefore no parent or group
        // to infer from. The per-instance token alone is sufficient proof.
        assert!(!in_a_group_this_process_started(42, root.path()));
        assert!(owned_by_this_process(42, root.path()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_workbench_services_external_a_member_of_a_group_we_lead_is_ours() {
        use std::io::BufRead as _;
        use std::os::unix::process::CommandExt as _;
        // A leader we started, with a member under it: the shape the ACP
        // adapter and its provider process have.
        let mut leader = std::process::Command::new("sh")
            .args(["-c", "sleep 60 & echo $!; wait"])
            .process_group(0)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(leader.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let member: u32 = line.trim().parse().unwrap();
        let proc_root = Path::new("/proc");
        assert!(
            in_a_group_this_process_started(member, proc_root),
            "the member under our leader"
        );
        assert!(
            !in_a_group_this_process_started(leader.id(), proc_root),
            "the leader itself is a plain child"
        );
        // A plain child in our own group is not ours by this rule either.
        let mut plain = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        assert!(
            !in_a_group_this_process_started(plain.id(), proc_root),
            "a plain child"
        );
        assert!(
            !in_a_group_this_process_started(std::process::id(), proc_root),
            "ourselves"
        );
        let _ = std::process::Command::new("kill")
            .args(["-9", &member.to_string()])
            .status();
        let _ = leader.kill();
        let _ = leader.wait();
        let _ = plain.kill();
        let _ = plain.wait();
    }
}

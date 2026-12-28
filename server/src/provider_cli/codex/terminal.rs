//! Which chats Codex has open, and what each is doing.
//!
//! Codex writes no marker. The chat is named in the arguments of its process,
//! by the rollout the process has open, or by the process's rows in Codex's own
//! log. What the chat is doing is read from the end of its rollout.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use super::{Codex, ABOUT};
use crate::provider_cli::terminal_chats::TerminalChats;
use crate::workbench::external::{process_started_at, stamp_ms, ExternalClient, ExternalDoing, ExternalSession, ProviderActivity};

impl TerminalChats for Codex {
    fn open_now(&self, accounts: &[PathBuf], proc_root: &Path, _now_ms: i64) -> Vec<ExternalSession> {
        let mut open: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
        let mut rollouts: HashMap<String, PathBuf> = HashMap::new();
        for home in accounts {
            let (threads, found) = thread_processes(proc_root, home);
            for (id, pids) in threads {
                open.entry(id).or_default().extend(pids);
            }
            rollouts.extend(found);
        }
        let session = |(id, pids): (String, BTreeSet<u32>)| {
            let activity = rollouts.get(&id).map_or_else(ProviderActivity::unknown, |rollout| activity(rollout));
            ExternalSession {
                provider: ABOUT.id,
                id,
                client: ExternalClient::Terminal,
                doing: activity.doing,
                detail: activity.detail,
                told: false,
                since: activity.since,
                turn_since: activity.turn_since,
                typical_ms: None,
                pids,
            }
        };
        open.into_iter().map(session).collect()
    }

    /// `codex resume` usually has neither the thread's id in its arguments nor
    /// its rollout open: the log says which thread it is, and the rollout is
    /// then found by the id.
    fn doing(&self) -> Option<fn(record: &Path) -> ProviderActivity> {
        Some(activity)
    }

    fn hook(&self, _name: &str) -> Option<fn(event: &str)> {
        None
    }
}

fn uuid_in(text: &str) -> Vec<String> {
    // Deliberately validate each UUID-sized ASCII window instead of carrying a
    // regex engine for one fixed shape. This also finds `rollout-<uuid>` where
    // the prefix's hyphen is directly beside the id.
    let mut found = BTreeSet::new();
    for window in text.as_bytes().windows(36) {
        let Ok(word) = std::str::from_utf8(window) else {
            continue;
        };
        if uuid::Uuid::parse_str(word).is_ok() {
            found.insert(word.to_lowercase());
        }
    }
    found.into_iter().collect()
}

/// Where the process log of one Codex home was last read to, and the newest
/// thread each process named up to there.
#[derive(Default)]
struct LogCursor {
    read_to: i64,
    threads: HashMap<u32, (i64, String)>,
}

/// Each process's newest thread in Codex's process log.
///
/// The log has no index that serves a lookup by process, so asking it afresh
/// read the whole table — about 155 MB on a 440 MB log — for every live
/// process, every two seconds. Rows are only ever added, so this reads what
/// was added since the last call and keeps the answers. The first read starts
/// where the oldest of the processes started, found through the log's time
/// index, since a process cannot have logged before it existed.
fn logged_threads(
    home: &Path,
    proc_root: Option<&Path>,
    pids: &[u32],
) -> HashMap<u32, String> {
    static CURSORS: LazyLock<Mutex<HashMap<PathBuf, LogCursor>>> =
        LazyLock::new(Default::default);
    if pids.is_empty() {
        return HashMap::new();
    }
    let path = home.join("logs_2.sqlite");
    let Ok(db) = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return HashMap::new();
    };
    let mut cursors = CURSORS.lock().unwrap_or_else(|error| error.into_inner());
    let cursor = cursors.entry(path).or_default();
    let newest: i64 = db
        .query_row("SELECT COALESCE(MAX(id), 0) FROM logs", [], |row| row.get(0))
        .unwrap_or(0);
    if newest < cursor.read_to {
        // A log started over reuses ids; what was known of the old one has been removed.
        *cursor = LogCursor::default();
    }
    if cursor.read_to == 0 {
        let started = proc_root
            .and_then(|root| {
                pids.iter()
                    .map(|pid| process_started_at(root, *pid))
                    .collect::<Option<Vec<_>>>()
            })
            .and_then(|starts| starts.into_iter().min());
        if let Some(started) = started {
            cursor.read_to = db
                .query_row(
                    "SELECT id FROM logs WHERE ts >= ?1
                     ORDER BY ts, ts_nanos, id LIMIT 1",
                    [started],
                    |row| row.get::<_, i64>(0),
                )
                .map(|id| id - 1)
                .unwrap_or(newest);
        }
    }
    if newest > cursor.read_to {
        if let Ok(mut query) = db.prepare(
            "SELECT id, process_uuid, thread_id FROM logs
             WHERE id > ?1 AND id <= ?2 AND process_uuid GLOB 'pid:*'
               AND thread_id IS NOT NULL AND thread_id != ''",
        ) {
            if let Ok(rows) = query.query_map([cursor.read_to, newest], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            }) {
                for (id, process, thread) in rows.flatten() {
                    let Some(pid) = process
                        .strip_prefix("pid:")
                        .and_then(|rest| rest.split(':').next())
                        .and_then(|pid| pid.parse::<u32>().ok())
                    else {
                        continue;
                    };
                    let known = cursor.threads.entry(pid).or_insert((id, String::new()));
                    if id >= known.0 {
                        *known = (id, thread.to_lowercase());
                    }
                }
                cursor.read_to = newest;
            }
        }
    }
    pids.iter()
        .filter_map(|pid| {
            let (_, thread) = cursor.threads.get(pid)?;
            (!thread.is_empty()).then(|| (*pid, thread.clone()))
        })
        .collect()
}

/// Codex terminal processes from the native process table used on machines
/// without `/proc`. The first argument must itself be the Codex executable;
/// matching a later word would mistake shells, editors, and this app for the
/// conversation owner. App-server is a reader, not an interactive owner.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn commands_of<'a>(rows: impl IntoIterator<Item = &'a str>) -> Vec<(u32, String)> {
    let mut found = Vec::new();
    for row in rows {
        let row = row.trim();
        let Some(split) = row.find(char::is_whitespace) else {
            continue;
        };
        let Ok(pid) = row[..split].parse::<u32>() else {
            continue;
        };
        let command = row[split..].trim();
        let mut argv = command.split_whitespace();
        let executable = argv
            .next()
            .map(|arg| arg.trim_matches('"'))
            .and_then(|arg| arg.rsplit(['/', '\\']).next());
        if !matches!(executable, Some("codex" | "codex.exe"))
            || argv.next().is_some_and(|arg| arg == "app-server")
        {
            continue;
        }
        found.push((pid, command.to_string()));
    }
    found
}

#[cfg(all(unix, not(target_os = "linux")))]
fn native_commands() -> Vec<(u32, String)> {
    crate::launch::blocking(crate::launch::Purpose::Probe, "ps")
        .args(["-axo", "pid=,args="])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .map(|output| commands_of(output.lines()))
        .unwrap_or_default()
}

#[cfg(windows)]
fn native_commands() -> Vec<(u32, String)> {
    // PowerShell and CIM are part of every Windows version Atelier supports.
    // Tabs make the PID boundary unambiguous even when CommandLine has spaces.
    crate::launch::blocking(crate::launch::Purpose::Probe, "powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId)`t$($_.CommandLine)\" }",
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .map(|output| commands_of(output.lines()))
        .unwrap_or_default()
}

/// What each process was found to be the last time it was looked at: its
/// program and when its command line last changed, and its arguments when it
/// is a Codex terminal.
type ProcessCommands = HashMap<(PathBuf, u32), (ProcessMark, Option<Vec<Vec<u8>>>)>;

#[derive(Clone, PartialEq)]
struct ProcessMark {
    program: Option<PathBuf>,
    changed: Option<SystemTime>,
}

/// Every process's command line, read once.
///
/// The hold beat looks for Codex terminals every two seconds, once for each
/// Codex account, and read every process's command line on the machine to
/// find them: two read calls a process, thousands of processes, three
/// accounts, thirty beats a minute — most of what an idle server read. A
/// process's command line changes only when it starts another program, which
/// changes the program its `exe` link names, so a process is read once and
/// again only after that.
static PROCESS_COMMANDS: LazyLock<Mutex<ProcessCommands>> = LazyLock::new(Default::default);

/// The arguments of process `pid` when it is a Codex terminal (not its app
/// server), from what was read before when the process has not changed.
fn terminal_command(
    known: &mut ProcessCommands,
    proc_root: &Path,
    pid: u32,
    folder: &Path,
) -> Option<Vec<Vec<u8>>> {
    let mark = ProcessMark {
        program: fs::read_link(folder.join("exe")).ok(),
        changed: fs::symlink_metadata(folder.join("cmdline"))
            .and_then(|meta| meta.modified())
            .ok(),
    };
    let key = (proc_root.to_path_buf(), pid);
    if let Some((seen, argv)) = known.get(&key) {
        if *seen == mark {
            return argv.clone();
        }
    }
    let command = fs::read(folder.join("cmdline")).ok()?;
    let argv: Vec<Vec<u8>> = command
        .split(|byte| *byte == 0)
        .filter(|arg| !arg.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    let executable = argv
        .first()
        .and_then(|arg| Path::new(std::str::from_utf8(arg).ok()?).file_name())
        .and_then(|name| name.to_str());
    let codex = executable == Some("codex")
        && argv.get(1).is_none_or(|arg| arg.as_slice() != b"app-server");
    let argv = codex.then_some(argv);
    known.insert(key, (mark, argv.clone()));
    argv
}

/// Live Codex CLI processes grouped by their current thread. App-server is
/// excluded: it can list a thread without owning an interactive turn.
fn thread_processes(
    proc_root: &Path,
    codex_home: &Path,
) -> (BTreeMap<String, BTreeSet<u32>>, HashMap<String, PathBuf>) {
    let mut found: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut rollout_paths = HashMap::new();
    // A thread named on argv is the provider's explicit current selection.
    // Processes started as bare `codex resume` need the latest process-log
    // thread instead; their open descriptors can include old rollouts retained
    // for history and are evidence of access, not current ownership.
    let mut explicit = HashSet::new();
    #[cfg(not(target_os = "linux"))]
    if proc_root == Path::new("/proc") {
        let commands = native_commands();
        let pids: Vec<_> = commands.iter().map(|(pid, _)| *pid).collect();
        for (pid, command) in commands {
            let ids = uuid_in(&command);
            if ids.len() == 1 {
                explicit.insert(pid);
            }
            for id in ids {
                found.entry(id).or_default().insert(pid);
            }
        }
        for (pid, id) in logged_threads(codex_home, None, &pids) {
            if explicit.contains(&pid) {
                continue;
            }
            found.entry(id).or_default().insert(pid);
        }
        return (found, rollout_paths);
    }
    let Ok(entries) = fs::read_dir(proc_root) else {
        return (found, rollout_paths);
    };
    let mut terminal_pids = Vec::new();
    let mut listed = HashSet::new();
    let mut known = PROCESS_COMMANDS.lock().unwrap_or_else(|e| e.into_inner());
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        listed.insert(pid);
        let Some(argv) = terminal_command(&mut known, proc_root, pid, &entry.path()) else {
            continue;
        };
        let argv: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
        terminal_pids.push(pid);
        let mut ids = BTreeSet::new();
        for arg in &argv {
            ids.extend(uuid_in(&String::from_utf8_lossy(arg)));
        }
        if ids.len() == 1 {
            explicit.insert(pid);
        }
        if let Ok(fds) = fs::read_dir(entry.path().join("fd")) {
            for fd in fds.flatten() {
                let Ok(target) = fs::read_link(fd.path()) else {
                    continue;
                };
                let target_text = target.to_string_lossy();
                if !target_text.to_lowercase().contains("rollout-")
                    && !target_text.to_lowercase().contains(".codex/sessions")
                {
                    continue;
                }
                for id in uuid_in(&target_text) {
                    ids.insert(id.clone());
                    rollout_paths.insert(id, target.clone());
                }
            }
        }
        for id in ids {
            found.entry(id).or_default().insert(pid);
        }
    }
    known.retain(|(root, pid), _| root != proc_root || listed.contains(pid));
    drop(known);
    for (pid, id) in logged_threads(codex_home, Some(proc_root), &terminal_pids) {
        if explicit.contains(&pid) {
            continue;
        }
        for pids in found.values_mut() {
            pids.remove(&pid);
        }
        found.retain(|_, pids| !pids.is_empty());
        found.entry(id).or_default().insert(pid);
    }
    (found, rollout_paths)
}

fn stamp_ms_of(row: &Value) -> Option<i64> {
    stamp_ms(row["timestamp"].as_str()?)
}

fn short_detail(text: &str) -> Option<String> {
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

fn item_detail(item: &Value) -> Option<String> {
    let action = item["commandActions"]
        .as_array()
        .and_then(|rows| rows.first());
    if let Some(action) = action {
        let subject = action["query"]
            .as_str()
            .or_else(|| action["path"].as_str())
            .unwrap_or_default();
        let prefix = match action["type"].as_str() {
            Some("search") => "Searching",
            Some("read") => "Reading",
            Some("listFiles") => "Listing",
            _ => "Running",
        };
        if let Some(subject) = short_detail(subject) {
            return Some(format!("{prefix} {subject}"));
        }
    }
    let command = match &item["command"] {
        Value::Array(parts) => {
            let parts: Vec<_> = parts.iter().filter_map(Value::as_str).collect();
            if parts.len() >= 3
                && Path::new(parts[0])
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| matches!(name, "bash" | "sh" | "zsh"))
                && matches!(parts[1], "-c" | "-lc")
            {
                parts[2].to_string()
            } else {
                parts.join(" ")
            }
        }
        Value::String(command) => command.clone(),
        _ => String::new(),
    };
    short_detail(&command)
}

fn tool_detail(payload: &Value) -> Option<String> {
    let name = payload["name"]
        .as_str()
        .or_else(|| payload["item"]["tool"].as_str())?;
    match name.to_ascii_lowercase().as_str() {
        // These are transport method names, not useful activity words. The
        // following CommandExecution row carries the exact command; until it
        // arrives, "Running" is the complete truthful status.
        "exec" | "exec_command" | "write_stdin" | "wait" => None,
        "apply_patch" => Some("Editing files".into()),
        "view_image" => Some("Viewing an image".into()),
        name if name.starts_with("web") => Some("Browsing the web".into()),
        _ => short_detail(name),
    }
}

fn activity_from_lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> ProviderActivity {
    let rows: Vec<Value> = lines
        .into_iter()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let mut started = None;
    let mut turn_since = None;
    let mut ended = None;
    for (at, row) in rows.iter().enumerate() {
        let kind = row
            .pointer("/payload/type")
            .or_else(|| row.get("type"))
            .and_then(Value::as_str);
        if kind == Some("task_started") {
            started = Some(at);
            turn_since = stamp_ms_of(row);
        }
        if matches!(kind, Some("task_complete" | "turn_aborted")) {
            ended = Some(at);
        }
    }
    if ended.is_some_and(|ended| started.is_none_or(|started| ended > started)) {
        return ProviderActivity::idle();
    }
    // Long tool-heavy turns routinely exceed the bounded tail above. Their
    // task_started anchor is then outside the window while current reasoning
    // and command rows remain inside it. A completion is always written at the
    // end and is the decisive idle anchor; without one, classify the activity
    // visible in the tail instead of flattening a live turn to Idle.
    let after = started.map_or(0, |at| at + 1);
    for row in rows[after..].iter().rev() {
        let payload = row.get("payload").unwrap_or(row);
        let kind = payload
            .get("type")
            .or_else(|| row.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        let item_kind = payload
            .pointer("/item/type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        if kind.contains("approval")
            || kind.contains("permission")
            || kind.contains("request_user_input")
            || item_kind.contains("approval")
            || item_kind.contains("permission")
        {
            return ProviderActivity {
                doing: ExternalDoing::Waiting,
                detail: payload["item"]
                    .get("tool")
                    .or_else(|| payload.get("name"))
                    .and_then(Value::as_str)
                    .and_then(short_detail),
                since: stamp_ms_of(row),
                turn_since,
            };
        }
        if kind.contains("compact")
            || kind.contains("summary")
            || item_kind.contains("compact")
            || item_kind.contains("summary")
        {
            return ProviderActivity {
                doing: ExternalDoing::Compacting,
                detail: None,
                since: stamp_ms_of(row),
                turn_since,
            };
        }
        if (kind.contains("custom_tool_call") || kind.contains("function_call"))
            && !kind.ends_with("_output")
            || item_kind.contains("commandexecution")
            || item_kind.contains("filechange")
        {
            let detail = if item_kind.contains("commandexecution") {
                item_detail(&payload["item"])
            } else {
                tool_detail(payload)
            };
            return ProviderActivity {
                doing: ExternalDoing::Running,
                detail,
                since: stamp_ms_of(row),
                turn_since,
            };
        }
        if item_kind.contains("agentmessage") || kind == "message" {
            return ProviderActivity {
                doing: ExternalDoing::Answering,
                detail: None,
                since: stamp_ms_of(row),
                turn_since,
            };
        }
        if kind.contains("reason") || item_kind.contains("reason") {
            return ProviderActivity {
                doing: ExternalDoing::Thinking,
                detail: None,
                since: stamp_ms_of(row),
                turn_since,
            };
        }
    }
    let doing = if rows.is_empty() {
        ExternalDoing::Idle
    } else {
        ExternalDoing::Working
    };
    ProviderActivity {
        doing,
        detail: None,
        since: rows.last().and_then(stamp_ms_of),
        turn_since,
    }
}

fn tail_lines(path: &Path, limit: u64) -> Vec<String> {
    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    let Ok(size) = file.metadata().map(|meta| meta.len()) else {
        return Vec::new();
    };
    let length = size.min(limit);
    if file.seek(SeekFrom::Start(size - length)).is_err() {
        return Vec::new();
    }
    let mut bytes = Vec::with_capacity(length as usize);
    if file.read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<_> = text.lines().map(str::to_string).collect();
    if size > length && !lines.is_empty() {
        lines.remove(0);
    }
    lines
}

/// Honest activity from the bounded tail of one Codex rollout.
///
/// A resumed CLI normally closes its rollout descriptor between writes, so
/// process-FD discovery alone cannot supply this path. The caller also keeps
/// paths learned from the provider index and uses this same bounded reader,
/// matching the former runtime without loading the transcript.
fn activity(path: &Path) -> ProviderActivity {
    // Asked of every live Codex chat every beat; a rollout that has not
    // changed answers what it answered last time instead of its last 256 KB
    // being read and parsed again (bw-xeeqg.8).
    static SEEN: LazyLock<Mutex<HashMap<PathBuf, (u64, SystemTime, ProviderActivity)>>> =
        LazyLock::new(Default::default);
    let stamp = fs::metadata(path)
        .ok()
        .and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
    if let Some((size, moved)) = stamp {
        if let Some((seen_size, seen_moved, activity)) =
            SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(path)
        {
            if (*seen_size, *seen_moved) == (size, moved) {
                return activity.clone();
            }
        }
    }
    let lines = tail_lines(path, 256 * 1024);
    let activity = activity_from_lines(lines.iter().map(String::as_str));
    if let Some((size, moved)) = stamp {
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() >= 512 {
            seen.clear();
        }
        seen.insert(path.to_path_buf(), (size, moved, activity.clone()));
    }
    activity
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: &str = "6f729ab8-6b7d-4ad6-a78e-5dc8cc05eddb";
    const OTHER: &str = "33f85fdf-a589-44df-88d2-46f3ef386dbc";

    fn doing_from_lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> ExternalDoing {
        activity_from_lines(lines).doing
    }

    #[cfg(unix)]
    #[test]
    fn native_workbench_services_external_codex_uses_argv_fds_and_latest_process_log() {
        let root = tempfile::tempdir().unwrap();
        let proc_root = root.path().join("proc");
        let home = root.path().join("codex");
        fs::create_dir_all(&home).unwrap();
        for pid in [51, 52, 53] {
            fs::create_dir_all(proc_root.join(pid.to_string()).join("fd")).unwrap();
        }
        fs::write(
            proc_root.join("51/cmdline"),
            format!("/usr/bin/codex\0resume\0{CHAT}\0"),
        )
        .unwrap();
        fs::write(proc_root.join("52/cmdline"), b"codex\0resume\0").unwrap();
        fs::write(
            proc_root.join("53/cmdline"),
            format!("codex\0app-server\0{OTHER}\0"),
        )
        .unwrap();
        let rollout = home.join(format!("sessions/rollout-{OTHER}.jsonl"));
        fs::create_dir_all(rollout.parent().unwrap()).unwrap();
        fs::write(&rollout, "{}\n").unwrap();
        std::os::unix::fs::symlink(&rollout, proc_root.join("52/fd/7")).unwrap();
        let db = Connection::open(home.join("logs_2.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE logs (id INTEGER, ts INTEGER, ts_nanos INTEGER, process_uuid TEXT, thread_id TEXT);").unwrap();
        db.execute(
            "INSERT INTO logs VALUES (1, 9, 0, ?1, ?2)",
            ("pid:52:process", CHAT),
        )
        .unwrap();
        drop(db);

        let (threads, paths) = thread_processes(&proc_root, &home);
        assert_eq!(threads[&CHAT.to_string()], BTreeSet::from([51, 52]));
        assert!(!threads.contains_key(OTHER));
        assert_eq!(paths[OTHER], rollout);
    }

    /// The process log is read from where it was last read to, and first from
    /// where the process started: a process's newest thread is kept across
    /// calls and moves on when it logs another (bw-xeeqg.6).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_codex_process_log_is_read_only_where_it_grew() {
        let root = tempfile::tempdir().unwrap();
        let proc_root = root.path().join("proc");
        let home = root.path().join("codex");
        fs::create_dir_all(proc_root.join("70")).unwrap();
        fs::create_dir_all(&home).unwrap();
        let hertz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as i64;
        // Booted at 1000, started 50 s later: rows before 1050 cannot be its.
        fs::write(proc_root.join("stat"), "cpu 0\nbtime 1000\n").unwrap();
        let mut fields = vec!["0"; 18];
        let ticks = (50 * hertz).to_string();
        fields.push(&ticks);
        fs::write(
            proc_root.join("70/stat"),
            format!("70 (codex (x)) S {}", fields.join(" ")),
        )
        .unwrap();
        assert_eq!(process_started_at(&proc_root, 70), Some(1050));

        let db = Connection::open(home.join("logs_2.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE logs (id INTEGER PRIMARY KEY, ts INTEGER, ts_nanos INTEGER, process_uuid TEXT, thread_id TEXT);",
        )
        .unwrap();
        let log = |id: i64, ts: i64, thread: &str| {
            db.execute(
                "INSERT INTO logs VALUES (?1, ?2, 0, 'pid:70:p', ?3)",
                (id, ts, thread),
            )
            .unwrap();
        };
        log(1, 1040, CHAT);
        log(2, 1060, "");
        let found = logged_threads(&home, Some(&proc_root), &[70]);
        assert!(found.is_empty(), "a row from before the process started is not its thread");

        log(3, 1070, OTHER);
        assert_eq!(
            logged_threads(&home, Some(&proc_root), &[70]),
            HashMap::from([(70, OTHER.to_string())])
        );
        log(4, 1080, CHAT);
        assert_eq!(
            logged_threads(&home, Some(&proc_root), &[70]),
            HashMap::from([(70, CHAT.to_string())]),
            "the newest thread wins, read from the rows added since"
        );

        db.execute_batch("DELETE FROM logs;").unwrap();
        log(1, 1090, OTHER);
        assert_eq!(
            logged_threads(&home, Some(&proc_root), &[70]),
            HashMap::from([(70, OTHER.to_string())]),
            "a log that started over is read from its start again"
        );
    }

    #[cfg(unix)]
    #[test]
    fn native_workbench_services_external_codex_wires_rich_activity_into_provider_hold() {
        let root = tempfile::tempdir().unwrap();
        let proc_root = root.path().join("proc");
        let codex_home = root.path().join("codex");
        let fd_root = proc_root.join("61/fd");
        fs::create_dir_all(&fd_root).unwrap();
        fs::write(
            proc_root.join("61/cmdline"),
            format!("/usr/bin/codex\0resume\0{CHAT}\0"),
        )
        .unwrap();
        let rollout = codex_home.join(format!("sessions/rollout-{CHAT}.jsonl"));
        fs::create_dir_all(rollout.parent().unwrap()).unwrap();
        fs::write(
            &rollout,
            concat!(
                r#"{"timestamp":"2026-09-02T10:00:00Z","payload":{"type":"task_started"}}"#,
                "\n",
                r#"{"timestamp":"2026-09-02T10:00:03Z","payload":{"type":"item_started","item":{"type":"CommandExecution","commandActions":[{"type":"read","path":"server/src/routes/workbench.rs"}]}}}"#,
                "\n"
            ),
        )
        .unwrap();
        std::os::unix::fs::symlink(&rollout, fd_root.join("7")).unwrap();

        let hold = Codex
            .open_now(std::slice::from_ref(&codex_home), &proc_root, 0)
            .into_iter()
        .find(|hold| hold.id == CHAT)
        .unwrap();
        assert_eq!(hold.doing, ExternalDoing::Running);
        assert_eq!(
            hold.detail.as_deref(),
            Some("Reading server/src/routes/workbench.rs")
        );
        assert_eq!(
            hold.since
                .zip(hold.turn_since)
                .map(|(step, turn)| step - turn),
            Some(3_000)
        );
    }

    #[test]
    fn native_workbench_services_external_codex_reads_non_linux_process_rows() {
        let rows = format!(
            "  41 /opt/homebrew/bin/codex resume {CHAT}\n\
               42 /opt/homebrew/bin/codex resume\n\
               43 /opt/homebrew/bin/codex app-server {OTHER}\n\
               44 /bin/zsh -lc codex resume {OTHER}\n\
               45 C:\\tools\\codex.exe resume {OTHER}\n"
        );
        let commands = commands_of(rows.lines());
        assert_eq!(
            commands.iter().map(|row| row.0).collect::<Vec<_>>(),
            vec![41, 42, 45]
        );
        assert_eq!(uuid_in(&commands[0].1), vec![CHAT.to_string()]);
        assert_eq!(uuid_in(&commands[2].1), vec![OTHER.to_string()]);
    }

    #[test]
    fn native_workbench_services_external_codex_activity_is_bounded_and_honest() {
        assert_eq!(
            doing_from_lines([r#"{"payload":{"type":"task_started"}}"#]),
            ExternalDoing::Working
        );
        assert_eq!(
            doing_from_lines([
                r#"{"payload":{"type":"task_started"}}"#,
                r#"{"payload":{"type":"reasoning"}}"#,
            ]),
            ExternalDoing::Thinking
        );

        let command = activity_from_lines([
            r#"{"timestamp":"2026-09-02T10:00:00Z","payload":{"type":"task_started"}}"#,
            r#"{"timestamp":"2026-09-02T10:00:03Z","payload":{"type":"item_started","item":{"type":"CommandExecution","command":["/bin/bash","-c","rg -n status server/src"],"commandActions":[{"type":"search","query":"status","path":"server/src"}]}}}"#,
        ]);
        assert_eq!(command.doing, ExternalDoing::Running);
        assert_eq!(command.detail.as_deref(), Some("Searching status"));
        assert_eq!(
            command
                .since
                .zip(command.turn_since)
                .map(|(step, turn)| step - turn),
            Some(3_000)
        );

        let shell = activity_from_lines([
            r#"{"timestamp":"2026-09-02T10:00:00Z","payload":{"type":"task_started"}}"#,
            r#"{"timestamp":"2026-09-02T10:00:04Z","payload":{"type":"item_started","item":{"type":"CommandExecution","command":["/bin/bash","-c","cargo test --manifest-path server/Cargo.toml external"]}}}"#,
        ]);
        assert_eq!(
            shell.detail.as_deref(),
            Some("cargo test --manifest-path server/Cargo.toml external")
        );
        let transport = activity_from_lines([
            r#"{"timestamp":"2026-09-02T10:00:00Z","payload":{"type":"task_started"}}"#,
            r#"{"timestamp":"2026-09-02T10:00:04Z","payload":{"type":"custom_tool_call","name":"exec"}}"#,
        ]);
        assert_eq!(transport.doing, ExternalDoing::Running);
        assert_eq!(transport.detail, None);
        assert_eq!(
            doing_from_lines([
                r#"{"payload":{"type":"task_started"}}"#,
                r#"{"payload":{"type":"request_user_input"}}"#,
            ]),
            ExternalDoing::Waiting
        );
        assert_eq!(
            doing_from_lines([
                r#"{"payload":{"type":"task_started"}}"#,
                r#"{"payload":{"type":"task_complete"}}"#,
            ]),
            ExternalDoing::Idle
        );
        // The start of a long turn may be older than the bounded status tail.
        // Current activity without a later completion is still current.
        assert_eq!(
            doing_from_lines([
                r#"{"payload":{"type":"item_completed","item":{"type":"CommandExecution"}}}"#,
                r#"{"payload":{"type":"reasoning"}}"#,
            ]),
            ExternalDoing::Thinking
        );
        assert_eq!(
            doing_from_lines([
                r#"{"payload":{"type":"reasoning"}}"#,
                r#"{"payload":{"type":"task_complete"}}"#,
            ]),
            ExternalDoing::Idle
        );
    }
}

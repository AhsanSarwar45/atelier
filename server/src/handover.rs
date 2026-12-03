//! One copy of the program giving way to another.
//!
//! Two faults sat here, and they are the same fault seen from two sides. A
//! reader who installed a newer build was left looking at the old one: nothing
//! told the running copy anything had changed and nothing restarted it, so the
//! install appeared to do nothing at all. And starting the program manually
//! while that copy was serving died on a bind error and a debugger hint,
//! several healthy lines into a startup it then abandoned — when the honest
//! answer is one short paragraph: it is already running, here is where to open
//! it, and here is which copy that is (bw-8um.3.10).
//!
//! Everything that decides is a plain function over values, so the decisions
//! are tested rather than described.

use serde::Deserialize;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

/// How often the running copy looks at the program it would be restarted from.
const LOOK_EVERY: Duration = Duration::from_secs(10);

/// How long a change has to hold still before it counts.
///
/// An install is not atomic on every platform: for a moment the file can be
/// half written, or briefly absent. Handing over on that would restart into
/// something that cannot run.
const SETTLE: Duration = Duration::from_secs(3);

/// Set while this copy is installing an update of its own.
///
/// `brew upgrade` moves the link to the new build and only then removes the
/// old one. Shutting down on seeing the link move would exit while brew is
/// still at work, and a service manager stops every process the program
/// started when it exits, brew with them (bw-45wvy). The update exits by
/// itself once brew has finished.
static UPDATING: AtomicBool = AtomicBool::new(false);

/// Hold off shutting down for a newer build while an update runs, or release
/// the hold when it did not happen.
pub fn hold_for_update(updating: bool) {
    UPDATING.store(updating, Ordering::SeqCst);
}

/* ------------------------------------------------------------------ *
 * Which build this is.
 * ------------------------------------------------------------------ */

/// The program file this process is running, as this computer names it.
pub fn program() -> Option<PathBuf> {
    std::env::current_exe().ok().map(|path| PathBuf::from(without_the_deleted_mark(&path.display().to_string())))
}

/// Linux answers "where is this program" with the path and, once a newer build
/// has been installed over it, the word `(deleted)` on the end. That is a note
/// about the old file, not part of any path, and printed as one it reads like
/// the program is missing when it is simply out of date.
pub fn without_the_deleted_mark(path: &str) -> &str {
    path.strip_suffix(" (deleted)").unwrap_or(path)
}

/// A short name for the exact file this process is running.
///
/// Two builds of the same version are the case this exists for: the version
/// alone cannot tell them apart, which is how a reader ended up with a build
/// that had no Reports tab and nothing to ask about it. This is a hash of the
/// file's own bytes — enough to say "not the same file", which is the only
/// question ever put to it, and never offered as a certified digest.
///
/// A build is read once, not once a start: what a look found is remembered
/// beside the app's data (`remember_fingerprints_in`), and the first look at a new
/// build is taken by maintenance, at its pace (`learn_the_programs`). Until then
/// the answer is `pending`.
pub fn fingerprint() -> &'static str {
    static PRINT: OnceLock<String> = OnceLock::new();
    if let Some(print) = PRINT.get() {
        return print;
    }
    match program().as_deref().and_then(remembered) {
        Some(seen) => PRINT.get_or_init(|| print_of(&seen)),
        None => "pending",
    }
}

/// When this copy started, in the one format that reads the same everywhere.
pub fn started_at() -> &'static str {
    static SINCE: OnceLock<String> = OnceLock::new();
    SINCE.get_or_init(|| chrono::Utc::now().to_rfc3339())
}

/// What one look at a program file found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Seen {
    pub len: u64,
    pub mark: u64,
}

/// Look at a program file. Nothing if it is not there or cannot be read.
pub fn look(path: &Path) -> Option<Seen> {
    look_at(path, &crate::maintenance::Pace::unlimited())
}

/// `look`, reading no faster than `pace` allows.
fn look_at(path: &Path, pace: &crate::maintenance::Pace) -> Option<Seen> {
    use std::io::Read;
    let mut file = crate::maintenance::Paced::new(std::fs::File::open(path).ok()?, pace);
    let mut hasher = DefaultHasher::new();
    let mut len = 0u64;
    let mut block = vec![0u8; 1 << 20];
    loop {
        // Whole blocks, so the same bytes always reach the hasher the same way.
        let mut filled = 0;
        while filled < block.len() {
            match file.read(&mut block[filled..]).ok()? {
                0 => break,
                read => filled += read,
            }
        }
        if filled == 0 {
            break;
        }
        block[..filled].hash(&mut hasher);
        len += filled as u64;
    }
    Some(Seen { len, mark: hasher.finish() })
}

/* ------------------------------------------------------------------ *
 * Looks, remembered.
 * ------------------------------------------------------------------ */

static LOOKS: OnceLock<PathBuf> = OnceLock::new();

/// Keep what looks found in this file, so a build is read once and not at
/// every start.
pub fn remember_fingerprints_in(store: PathBuf) {
    let _ = LOOKS.set(store);
}

/// One remembered look: the file as it was glanced at, and what reading it
/// found.
type Remembered = (String, u64, Option<(u64, u32)>, Option<(u64, u64)>, u64);

fn remembered_looks() -> Vec<Remembered> {
    LOOKS
        .get()
        .and_then(|store| std::fs::read(store).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn as_remembered(path: &Path, glance: &Glance, mark: u64) -> Remembered {
    let written = glance
        .written_at
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| (since.as_secs(), since.subsec_nanos()));
    (path.display().to_string(), glance.len, written, glance.file, mark)
}

/// What a look at this file found, if the file sits exactly as it did when
/// it was looked at. Costs one question to the file system.
pub fn remembered(path: &Path) -> Option<Seen> {
    remembered_at(path, glance(path)?)
}

fn remembered_at(path: &Path, glance: Glance) -> Option<Seen> {
    let wanted = as_remembered(path, &glance, 0);
    remembered_looks()
        .into_iter()
        .find(|known| (&known.0, known.1, known.2, known.3) == (&wanted.0, wanted.1, wanted.2, wanted.3))
        .map(|known| Seen { len: known.1, mark: known.4 })
}

/// Look at a program file unless a look at it is remembered, and remember
/// what was found. A file that changes while it is read is not remembered.
fn learn(path: &Path, pace: &crate::maintenance::Pace) -> Option<Seen> {
    let before = glance(path)?;
    if let Some(seen) = remembered_at(path, before) {
        return Some(seen);
    }
    let seen = look_at(path, pace)?;
    if glance(path) != Some(before) {
        return None;
    }
    if let Some(store) = LOOKS.get() {
        let name = path.display().to_string();
        let mut looks = remembered_looks();
        looks.retain(|known| known.0 != name);
        looks.push(as_remembered(path, &before, seen.mark));
        let beside = store.with_extension("json.part");
        let written = serde_json::to_vec(&looks)
            .map_err(std::io::Error::other)
            .and_then(|bytes| std::fs::write(&beside, bytes))
            .and_then(|()| std::fs::rename(&beside, store));
        if let Err(error) = written {
            tracing::warn!(%error, "could not save the binary fingerprint for {}", path.display());
        }
    }
    Some(seen)
}

/// The maintenance job that takes the first look at this build and at the program
/// this computer starts at login. Once both are remembered it reads nothing.
pub fn learn_the_programs(registered: Option<PathBuf>) -> crate::maintenance::Job {
    let mut said = false;
    crate::maintenance::Job::new("binary fingerprints", Duration::from_secs(3600), move |pace| {
        if let Some(ours) = program() {
            if learn(&ours, pace).is_some() && !said {
                said = true;
                tracing::info!("this is build {}", fingerprint());
            }
        }
        if let Some(registered) = &registered {
            learn(registered, pace);
        }
        crate::maintenance::Turn::Done
    })
}

/// The short name a look is reported under.
pub fn print_of(seen: &Seen) -> String {
    format!("{:016x}", seen.mark)
}

/// What the file system already knows about a program file, without opening it.
///
/// A build is tens of megabytes. Reading and hashing all of it every ten
/// seconds to ask "has it changed?" costs megabytes a second forever and
/// answers no every single time — on the user's machine that one question was
/// 87 MB of reading in every half minute the app sat idle. Installing a build
/// writes a different file: its length, the time it was last written and its
/// identity on this disk cannot all stay as they were. So the cheap three are
/// asked first, and the whole file is read only once they say something moved
/// (bw-y18u.2).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Glance {
    pub len: u64,
    pub written_at: Option<std::time::SystemTime>,
    pub file: Option<(u64, u64)>,
}

/// Glance at a program file. Nothing if it is not there or cannot be asked
/// about — which is not the same answer as "unchanged", and is never read as
/// one.
pub fn glance(path: &Path) -> Option<Glance> {
    let about = std::fs::metadata(path).ok()?;
    Some(Glance {
        len: about.len(),
        written_at: about.modified().ok(),
        file: file_identity(&about),
    })
}

/// The file's identity on this disk, where the OS reports one. An install
/// that writes a new file and renames it over the old one keeps the name and
/// changes this.
#[cfg(unix)]
fn file_identity(about: &std::fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((about.dev(), about.ino()))
}

#[cfg(not(unix))]
fn file_identity(_about: &std::fs::Metadata) -> Option<(u64, u64)> {
    None
}

/// Whether a glance is worth the price of reading the whole file.
///
/// Anything but the same three facts seen at the same file counts as worth
/// looking at, including a glance that found nothing: a program file that has
/// gone is exactly the case the full look is there to confirm.
pub fn worth_a_look(before: Option<Glance>, now: Option<Glance>) -> bool {
    match (before, now) {
        (Some(was), Some(is)) => was != is,
        (Some(_), None) => true,
        (None, _) => true,
    }
}

/* ------------------------------------------------------------------ *
 * Handing over to a newer build.
 * ------------------------------------------------------------------ */

/// Whether a different program now sits where this copy would be restarted
/// from.
///
/// Never on a first look that found nothing: a path this copy could not read
/// at startup says nothing about what is there now, and guessing would restart
/// a healthy server for no reason.
pub fn a_newer_build_is_there(before: Option<Seen>, now: Option<Seen>) -> bool {
    match (before, now) {
        (Some(was), Some(is)) => was != is,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// Whether the program file that moved is another build than the one this
/// copy started beside.
///
/// The file did move, or nobody would be asking. If its contents at start
/// was never read — it moved in this copy's first minutes, before maintenance got
/// to it — there is nothing to compare with, and a file that can be read now
/// counts as replaced: a restart nobody needed costs a second, a newer build
/// left unnoticed costs the user the update.
fn replaced(before: Option<Seen>, now: Option<Seen>) -> bool {
    match before {
        Some(_) => a_newer_build_is_there(before, now),
        None => true,
    }
}

/// Whether something will start this program again if it stops.
///
/// Handing over is only ever right when somebody is there to catch it. Started
/// manually, exiting would leave the user with nothing running and no word of
/// why — so this copy stays where it is and lets the user restart it.
///
/// Windows keeps its own list and hands out no such mark; a scheduled task does
/// not restart a program that exits, so nothing hands over there.
pub fn something_would_start_it_again(
    label: &str,
    systemd_mark: Option<&str>,
    launchd_mark: Option<&str>,
) -> bool {
    systemd_mark.is_some_and(|mark| !mark.is_empty()) || launchd_mark == Some(label)
}

/// The same question, asked of this process's own environment.
pub fn started_by_this_computer() -> bool {
    let systemd = std::env::var("INVOCATION_ID").ok();
    let launchd = std::env::var("XPC_SERVICE_NAME").ok();
    something_would_start_it_again(
        &crate::service::agent_label(),
        systemd.as_deref(),
        launchd.as_deref(),
    )
}

/// Whether this copy can bring itself back by stopping.
///
/// Two things have to be true: something is watching it, and that something
/// starts it again however it stops rather than only when it crashes. Both are
/// already the conditions for handing over to a newer build, and a restart the
/// reader asked for is the same move made on purpose.
///
/// A copy started manually in a terminal answers false. Exiting there would
/// take the board away and leave nobody to bring it back, which is not a
/// restart — it is a stop with a friendly name on the button.
pub fn can_come_back() -> bool {
    started_by_this_computer()
        && crate::service::registration_comes_back_however_it_stops() == Some(true)
}

/// Stop, so the thing watching starts this program again.
///
/// The wait is for the answer already on its way to the browser: exiting
/// underneath it would show the user a failed request for a restart that
/// actually worked.
pub fn come_back_now() {
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        tracing::info!("restarting at the user's request");
        std::process::exit(0);
    });
}

/// Watch the program this copy would be restarted from, and stand down when a
/// newer one is installed over it.
///
/// The registered path rather than this process's own: an install through a
/// package manager retargets a link and leaves the file this process is
/// running deleted underneath it, so the only path that still names the next
/// build is the one the computer was told to start.
pub fn stand_down_for_a_newer_build(registered: PathBuf) {
    if !started_by_this_computer() {
        return;
    }
    // A registration written by an older build brings the program back only
    // when it dies, so shutting down on purpose under that rule leaves the
    // reader with nothing running — worse than the stale build they had. One
    // line, and they know what to type.
    if crate::service::registration_comes_back_however_it_stops() != Some(true) {
        tracing::warn!(
            "this computer was told to start {} again only if it fails, so a newer build \
             installed over it will not take over on its own — run `{} service install` \
             from the copy you want it to start",
            crate::identity::DISPLAY,
            crate::identity::NAME
        );
        return;
    }
    // What the file was when this copy started. What it holds is read by
    // maintenance, once per build (`learn_the_programs`), and asked for only if the
    // file ever moves.
    let Some(at_start) = glance(&registered) else {
        tracing::warn!(
            "the program this computer starts at login could not be loaded at {}, \
             so a newer build installed over it will not be noticed until the next restart",
            registered.display()
        );
        return;
    };
    let mut quiet = Some(at_start);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(LOOK_EVERY).await;
            if UPDATING.load(Ordering::SeqCst) {
                continue;
            }
            // The cheap question first. While the program file sits exactly as
            // it was, this whole check costs one look at its directory entry.
            let seen_now = glance(&registered);
            if !worth_a_look(quiet, seen_now) {
                continue;
            }
            let before = remembered_at(&registered, at_start);
            let now = look(&registered);
            if !replaced(before, now) {
                // Something about the file moved without the build changing —
                // a touch, a reinstall of the same bytes. Take the new glance
                // as the quiet one, so it is not read again every ten seconds.
                quiet = seen_now;
                continue;
            }
            // Let it settle, then look once more. A half-written file is not a
            // newer build, and restarting into one serves nobody.
            tokio::time::sleep(SETTLE).await;
            let settled = look(&registered);
            if UPDATING.load(Ordering::SeqCst) {
                continue;
            }
            if !replaced(before, settled) {
                // Back to the build already running, whatever happened in
                // between. This is the file to sit quietly on now.
                quiet = glance(&registered);
                continue;
            }
            if settled.is_none() {
                tracing::warn!(
                    "{} has been removed from {}, shutting down so this computer can start whatever replaced it",
                    crate::identity::DISPLAY,
                    registered.display()
                );
            } else {
                tracing::info!(
                    "a newer build of {} was installed at {}, shutting down so it takes over",
                    crate::identity::DISPLAY,
                    registered.display()
                );
            }
            std::process::exit(0);
        }
    });
}

/* ------------------------------------------------------------------ *
 * Finding one already there.
 * ------------------------------------------------------------------ */

/// What a copy already bound to the port reports about itself.
#[derive(Debug, Default, Deserialize)]
pub struct Answering {
    pub product: Option<String>,
    pub version: Option<String>,
    pub build: Option<String>,
    pub program: Option<String>,
    pub since: Option<String>,
}

/// Ask whatever holds the port who it is. Nothing if it is not this product.
pub async fn who_is_there(port: u16) -> Option<Answering> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(1500))
        .build()
        .ok()?;
    let said: Answering = client
        .get(format!("http://127.0.0.1:{port}/api/health"))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    (said.product.as_deref() == Some(crate::identity::NAME)).then_some(said)
}

/// What to say, and what to exit with, when the port is already taken.
///
/// Exit 0 when it is this product: nothing is wrong, the thing the user
/// wanted running is running, and a failing exit code in a login script would
/// turn that into an error report. A stranger on the port is a real failure and
/// says so.
pub fn already_serving(
    who: Option<&Answering>,
    ours: Option<&str>,
    port: u16,
    openable: &[String],
) -> (String, i32) {
    let display = crate::identity::DISPLAY;
    let name = crate::identity::NAME;
    let Some(who) = who else {
        return (
            format!(
                "Something that is not {display} is already using port {port}, so nothing was started.\n\
                 Stop it, or start {name} on another port with ATELIER_PORT.\n"
            ),
            1,
        );
    };

    let mut said = format!("{display} is already running.\n");
    for line in openable {
        said.push_str(&format!("  {line}\n"));
    }
    said.push_str(&format!(
        "The running instance is {} ({}), {}.\n",
        who.version.as_deref().unwrap_or("of an unknown version"),
        who.build
            .as_deref()
            .map(|b| format!("build {b}"))
            .unwrap_or_else(|| "build unknown".to_string()),
        who.since
            .as_deref()
            .and_then(|since| started_ago(since, chrono::Utc::now()))
            .unwrap_or_else(|| "started at an unknown time".to_string()),
    ));

    if let Some(note) = a_different_copy(who.program.as_deref(), ours) {
        said.push_str(&note);
    }
    said.push_str("Nothing new was started.\n");
    (said, 0)
}

/// How long the copy on the port has been up, in words.
///
/// A machine-readable moment, to the nanosecond, is the wrong answer to "how
/// long has this been running" — the user has to subtract it from the clock
/// themselves. Nothing when the moment cannot be read, rather than a wrong
/// number.
pub fn started_ago(since: &str, now: chrono::DateTime<chrono::Utc>) -> Option<String> {
    let then = chrono::DateTime::parse_from_rfc3339(since).ok()?;
    let seconds = now.signed_duration_since(then.with_timezone(&chrono::Utc)).num_seconds();
    if seconds < 0 {
        return None;
    }
    let (count, unit) = match seconds {
        s if s < 90 => (s, "second"),
        s if s < 5400 => (s / 60, "minute"),
        s if s < 172_800 => (s / 3600, "hour"),
        s => (s / 86_400, "day"),
    };
    Some(format!("running for {count} {unit}{}", if count == 1 { "" } else { "s" }))
}

/// The paragraph printed when the copy that is serving is a different program
/// from the one just run.
///
/// This is the case that cost a reader an afternoon: the computer was told to
/// start one file at login, a newer build was installed somewhere else
/// entirely, and neither of them ever mentioned the other. Naming both paths
/// and the one command that repoints the computer is the whole fix.
pub fn a_different_copy(serving: Option<&str>, ours: Option<&str>) -> Option<String> {
    let (serving, ours) = (serving?, ours?);
    if same_program(serving, ours) {
        return None;
    }
    let name = crate::identity::NAME;
    Some(format!(
        "It is a different copy of the program from the one you just ran:\n\
         \x20 this computer starts  {serving}\n\
         \x20 you ran               {ours}\n\
         To have it start yours instead, run `{name} service install` from yours.\n"
    ))
}

/// Whether two paths name the same program, following links where it can.
fn same_program(one: &str, two: &str) -> bool {
    if one == two {
        return true;
    }
    match (std::fs::canonicalize(one), std::fs::canonicalize(two)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answering(program: &str, version: &str) -> Answering {
        Answering {
            product: Some(crate::identity::NAME.to_string()),
            version: Some(version.to_string()),
            build: Some("0123456789abcdef".to_string()),
            program: Some(program.to_string()),
            since: Some("2026-08-23T10:00:00Z".to_string()),
        }
    }

    #[test]
    fn handover_happens_when_a_different_program_sits_where_this_one_started() {
        let was = Seen { len: 10, mark: 1 };
        assert!(a_newer_build_is_there(Some(was), Some(Seen { len: 11, mark: 2 })));
        assert!(!a_newer_build_is_there(Some(was), Some(was)));
    }

    #[test]
    fn handover_happens_when_the_program_it_would_restart_from_is_taken_away() {
        // A package manager that replaces a link leaves the file this process
        // is running deleted underneath it.
        assert!(a_newer_build_is_there(Some(Seen { len: 10, mark: 1 }), None));
    }

    #[test]
    fn handover_never_happens_on_a_path_that_was_unreadable_to_begin_with() {
        assert!(!a_newer_build_is_there(None, Some(Seen { len: 10, mark: 1 })));
        assert!(!a_newer_build_is_there(None, None));
    }

    #[test]
    fn handover_only_where_something_would_start_it_again() {
        assert!(something_would_start_it_again("com.example.atelier", Some("abc123"), None));
        assert!(something_would_start_it_again("com.example.atelier", None, Some("com.example.atelier")));
        // A terminal on macOS carries this mark too, naming something else.
        assert!(!something_would_start_it_again(
            "com.example.atelier",
            None,
            Some("application.com.apple.Terminal.1.2")
        ));
        assert!(!something_would_start_it_again("com.example.atelier", None, None));
        assert!(!something_would_start_it_again("com.example.atelier", Some(""), None));
    }

    #[test]
    fn already_serving_names_where_to_open_it_and_calls_it_no_failure() {
        let who = answering("/usr/bin/atelier", "0.13.0");
        let (said, code) = already_serving(
            Some(&who),
            Some("/usr/bin/atelier"),
            3008,
            &["http://desk.local:3008".to_string(), "http://192.168.1.11:3008".to_string()],
        );
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("http://192.168.1.11:3008"), "{said}");
        assert!(said.contains("0.13.0"), "{said}");
        assert!(said.contains("build 0123456789abcdef"), "{said}");
        assert!(!said.contains("service install"), "same program, nothing to repoint: {said}");
    }

    #[test]
    fn already_serving_a_stranger_on_the_port_is_a_failure_and_names_the_way_out() {
        let (said, code) = already_serving(None, Some("/usr/bin/atelier"), 3008, &[]);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("3008"), "{said}");
        assert!(said.contains("ATELIER_PORT"), "{said}");
    }

    #[test]
    fn already_serving_an_older_copy_names_both_programs_and_the_one_command() {
        let who = answering("/home/me/.local/bin/atelier", "0.12.2");
        let (said, code) = already_serving(
            Some(&who),
            Some("/home/linuxbrew/.linuxbrew/bin/atelier"),
            3008,
            &["http://192.168.1.11:3008".to_string()],
        );
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("/home/me/.local/bin/atelier"), "{said}");
        assert!(said.contains("/home/linuxbrew/.linuxbrew/bin/atelier"), "{said}");
        assert!(said.contains("service install"), "{said}");
    }

    #[test]
    fn registered_elsewhere_says_nothing_when_the_two_paths_are_the_same_program() {
        assert!(a_different_copy(Some("/usr/bin/atelier"), Some("/usr/bin/atelier")).is_none());
    }

    #[test]
    fn registered_elsewhere_says_nothing_when_either_side_is_unknown() {
        assert!(a_different_copy(None, Some("/usr/bin/atelier")).is_none());
        assert!(a_different_copy(Some("/usr/bin/atelier"), None).is_none());
    }

    #[test]
    fn already_serving_says_how_long_it_has_been_up_in_words() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-08-23T12:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert_eq!(started_ago("2026-08-23T11:59:59Z", now).as_deref(), Some("running for 1 second"));
        assert_eq!(started_ago("2026-08-23T11:50:00Z", now).as_deref(), Some("running for 10 minutes"));
        assert_eq!(started_ago("2026-08-23T09:00:00Z", now).as_deref(), Some("running for 3 hours"));
        assert_eq!(started_ago("2026-08-18T12:00:00Z", now).as_deref(), Some("running for 5 days"));
        // A clock that disagrees is not turned into a negative age.
        assert!(started_ago("2026-08-24T12:00:00Z", now).is_none());
        assert!(started_ago("some time last week", now).is_none());
    }

    #[test]
    fn a_look_tells_two_files_of_the_same_size_apart() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let one = dir.path().join("one");
        let two = dir.path().join("two");
        std::fs::write(&one, b"aaaa").unwrap();
        std::fs::write(&two, b"bbbb").unwrap();
        let one = look(&one).expect("one is readable");
        let two = look(&two).expect("two is readable");
        assert_eq!(one.len, two.len);
        assert_ne!(one.mark, two.mark, "two different builds must not share a fingerprint");
        assert_ne!(print_of(&one), print_of(&two));
    }

    #[test]
    fn the_program_behind_a_copy_is_named_without_the_note_about_the_old_file() {
        assert_eq!(without_the_deleted_mark("/usr/bin/atelier (deleted)"), "/usr/bin/atelier");
        assert_eq!(without_the_deleted_mark("/usr/bin/atelier"), "/usr/bin/atelier");
        // A folder somebody really did call that keeps its name.
        assert_eq!(without_the_deleted_mark("/home/me/(deleted)/atelier"), "/home/me/(deleted)/atelier");
    }

    #[test]
    fn a_look_at_nothing_is_nothing() {
        assert!(look(Path::new("/nowhere/at/all/atelier")).is_none());
    }

    #[test]
    fn a_program_file_nobody_has_touched_is_not_worth_reading_again() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let build = dir.path().join("atelier");
        std::fs::write(&build, b"a build").unwrap();
        let quiet = glance(&build).expect("the build is there");
        assert_eq!(glance(&build), Some(quiet), "nothing happened to it");
        assert!(!worth_a_look(Some(quiet), glance(&build)));
    }

    #[test]
    fn a_build_installed_over_the_old_one_is_worth_reading() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let build = dir.path().join("atelier");
        std::fs::write(&build, b"the old build").unwrap();
        let quiet = glance(&build).expect("the build is there");

        // How an install arrives: the new program is written beside the old
        // one and renamed over it, so the name is the same file no longer.
        let arriving = dir.path().join("atelier.new");
        std::fs::write(&arriving, b"the new build").unwrap();
        std::fs::rename(&arriving, &build).unwrap();

        assert!(
            worth_a_look(Some(quiet), glance(&build)),
            "a newer build must not be able to hide behind a cheap glance"
        );
    }

    #[test]
    fn a_program_file_that_has_gone_is_worth_reading() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let build = dir.path().join("atelier");
        std::fs::write(&build, b"a build").unwrap();
        let quiet = glance(&build).expect("the build is there");
        std::fs::remove_file(&build).unwrap();

        assert_eq!(glance(&build), None);
        assert!(worth_a_look(Some(quiet), None), "gone is a change, not a silence");
        assert!(
            worth_a_look(None, glance(&build)),
            "a glance that never landed can settle nothing, so the full look decides"
        );
    }
}

//! Where the program finds its login.
//!
//! The program looks for its login in the system keyring first, under one name
//! for every folder, so two folders would share one login. An empty file in a
//! folder tells it that there is no keyring, and it then keeps the login in
//! that folder. It deletes that file once it is about an hour old and goes back
//! to the keyring. So the file is dated years ahead before every start, and who
//! is signed in is asked again before every start.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use crate::launch::{blocking, Purpose};
use crate::provider_cli::account::Run;
use crate::provider_cli::plain;

use super::signin::system_folder;

/// The login of an added account, in its folder.
pub const TOKEN: &str = "antigravity-cli/antigravity-oauth-token-unified";

const NO_KEYRING: &str = "antigravity-cli/cache/antigravity-keyring-unavailable";

/// In the folder of an account whose login is in the keyring.
pub const IN_KEYRING: &str = "antigravity-unified-session";

pub const UNREACHABLE: &str = "The system keyring with this login isn't available. Log in to the desktop, or add an account.";

/// What it runs without a login.
const NEEDS_NO_LOGIN: &[&[&str]] = &[
    &["--version"],
    &["update"],
    &["conversations"],
    &["plugin", "list"],
    &["plugin", "enable"],
    &["plugin", "disable"],
    &["plugin", "uninstall"],
];

pub fn login_is_in_the_keyring(folder: &Path) -> bool {
    folder.join(IN_KEYRING).exists() && !folder.join(NO_KEYRING).exists() && !folder.join(TOKEN).exists()
}

/// Have the program keep the login of this folder in the folder.
pub fn keep_login_in(folder: &Path) -> std::io::Result<()> {
    const YEARS: Duration = Duration::from_secs(10 * 365 * 24 * 60 * 60);
    let mark = folder.join(NO_KEYRING);
    fs::create_dir_all(mark.parent().unwrap_or(folder))?;
    fs::File::options().create(true).truncate(false).write(true).open(mark)?.set_modified(SystemTime::now() + YEARS)
}

/// Why the user's own login cannot be read now. The server goes on when the
/// user logs out of the desktop, and the keyring ends with that session.
/// Asked for the login then, D-Bus would start another keyring program, with
/// nothing in it, in place of the real one.
pub fn unreachable(run: &Run) -> Result<(), String> {
    if cfg!(target_os = "linux") && needs_the_keyring(&run.args, &system_folder()) && !keyring_runs() {
        return Err(UNREACHABLE.into());
    }
    Ok(())
}

/// Whether this command looks for the login, and the login is in the keyring.
fn needs_the_keyring(args: &[OsString], folder: &Path) -> bool {
    let needs_no_login = |command: &&[&str]| args.len() >= command.len() && args.iter().zip(*command).all(|(arg, word)| arg == word);
    !NEEDS_NO_LOGIN.iter().any(needs_no_login) && login_is_in_the_keyring(folder)
}

/// Whether a keyring is running or a desktop is there to start one, as it was
/// a few seconds ago at most.
fn keyring_runs() -> bool {
    // Unit tests start no program, and must not depend on this machine's keyring.
    if cfg!(test) {
        return true;
    }
    static LAST: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match *last {
        Some((at, runs)) if at.elapsed() < Duration::from_secs(5) => runs,
        _ => {
            let running = &["--user", "call", "org.freedesktop.DBus", "/", "org.freedesktop.DBus", "NameHasOwner", "s", "org.freedesktop.secrets"];
            let runs = asked("busctl", running).is_none_or(|said| said == "b true") || at_the_computer();
            *last = Some((Instant::now(), runs));
            runs
        }
    }
}

/// Whether the user is logged in at the computer itself, where a keyring is
/// started when it is needed.
fn at_the_computer() -> bool {
    let Some(session) = user().and_then(|user| asked("loginctl", &["show-user", &user, "--property=Display", "--value"])) else { return true };
    !session.is_empty() && asked("loginctl", &["show-session", &session, "--property=Remote", "--value"]).is_none_or(|remote| remote == "no")
}

#[cfg(unix)]
fn user() -> Option<String> {
    // SAFETY: it only reads the id of this process's user, and cannot fail.
    Some(unsafe { libc::getuid() }.to_string())
}

#[cfg(not(unix))]
fn user() -> Option<String> {
    None
}

/// What a program of the system says. None when it cannot be asked or does not
/// answer soon: that counts as yes, and it is then Antigravity that says what
/// is wrong.
fn asked(program: &str, args: &[&str]) -> Option<String> {
    const WITHIN: Duration = Duration::from_secs(1);
    let mut command = blocking(Purpose::Probe, program);
    command.args(args);
    Some(String::from_utf8_lossy(&plain::answered(command, WITHIN)?.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_kept_in_the_keyring_is_known_by_the_files_beside_it() {
        let folder = tempfile::tempdir().unwrap();
        assert!(!login_is_in_the_keyring(folder.path()), "nobody signed in");
        fs::write(folder.path().join(IN_KEYRING), "").unwrap();
        assert!(login_is_in_the_keyring(folder.path()));
        keep_login_in(folder.path()).unwrap();
        assert!(!login_is_in_the_keyring(folder.path()), "the login is in the folder");
    }

    #[test]
    fn only_a_command_that_looks_for_the_login_needs_the_keyring() {
        let folder = tempfile::tempdir().unwrap();
        let needs = |args: &[&str]| needs_the_keyring(&args.iter().map(OsString::from).collect::<Vec<_>>(), folder.path());
        assert!(!needs(&["acp"]), "the login is not in the keyring");
        fs::write(folder.path().join(IN_KEYRING), "").unwrap();
        for args in [&["acp"][..], &["login", "--status"], &["models"], &["plugin", "install", "x"]] {
            assert!(needs(args), "{args:?}");
        }
        for args in [&["--version"][..], &["conversations", "clean", "--yes", "x"], &["plugin", "list", "--json"]] {
            assert!(!needs(args), "{args:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_does_not_answer_is_not_waited_for() {
        assert_eq!(asked("echo", &["b true"]).as_deref(), Some("b true"));
        assert_eq!(asked("there-is-no-such-program", &[]), None);
        let begun = Instant::now();
        assert_eq!(asked("sleep", &["20"]), None);
        assert!(begun.elapsed() < Duration::from_secs(10));
    }
}

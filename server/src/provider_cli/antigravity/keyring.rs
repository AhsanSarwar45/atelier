//! Where the program finds its login.
//!
//! The program looks for its login in the system keyring first, under one name
//! for every folder, so two folders would share one login. An empty file in a
//! folder tells it that there is no keyring, and it then keeps the login in
//! that folder. It deletes that file once it is about an hour old and goes back
//! to the keyring. So the file is dated years ahead before every start, and who
//! is signed in is asked again before every start.
//!
//! The login of the user's own account is in the keyring, which may be locked:
//! after a login to the desktop without a password it is, until a program asks
//! for a secret and the user enters the password. This program waits five
//! seconds for that. Then it leaves the same file, dated now, and is signed out
//! for the next hour. So it is not started before the keyring is unlocked, and
//! only what the user starts asks for the password.
//!
//! It asks for the password even where nobody signed in, and nothing in the
//! keyring is worth it. That file, dated now, keeps it from asking. A login made
//! then stays in the folder, where the program finds it later as well.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime};

use futures::future::BoxFuture;

use crate::launch::{blocking, command, Purpose};
use crate::provider_cli::account::Run;
use crate::provider_cli::capabilities::{Keyring, LoginState, LoginUse};
use crate::provider_cli::plain;

use super::signin::system_folder;
use super::Antigravity;

/// The login of an added account, in its folder.
pub const TOKEN: &str = "antigravity-cli/antigravity-oauth-token-unified";

const NO_KEYRING: &str = "antigravity-cli/cache/antigravity-keyring-unavailable";

/// In the folder of an account whose login is in the keyring.
pub const IN_KEYRING: &str = "antigravity-unified-session";

pub const UNREACHABLE: &str = "The system keyring with this login isn't available. Log in to the desktop, or add an account.";

const LOCKED: &str = "The system keyring with this login is locked. Start a chat to unlock it.";

const NOT_UNLOCKED: &str = "The system keyring with this login is locked. Unlock it on the computer and try again.";

/// Removes the login.
pub const SIGN_OUT: &[&str] = &["logout"];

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
    may_be_in_the_keyring(folder) && !folder.join(TOKEN).exists()
}

/// A login made while the keyring was locked is in the folder, and there may be
/// an older one in the keyring.
fn may_be_in_the_keyring(folder: &Path) -> bool {
    folder.join(IN_KEYRING).exists() && !is_told_to_keep_it(folder)
}

/// Whether the program needs the keyring for this. One that cannot ask it for
/// the login to remove removes the one in the folder, and then fails.
fn needs_the_keyring(used: LoginUse, folder: &Path) -> bool {
    match used {
        LoginUse::Read => login_is_in_the_keyring(folder),
        LoginUse::Remove => may_be_in_the_keyring(folder),
    }
}

/// Whether [`keep_login_in`] was done for the folder. The file the program
/// leaves itself is not dated ahead.
fn is_told_to_keep_it(folder: &Path) -> bool {
    fs::metadata(folder.join(NO_KEYRING)).and_then(|mark| mark.modified()).is_ok_and(|dated| dated > SystemTime::now())
}

/// Have the program keep the login of this folder in the folder.
pub fn keep_login_in(folder: &Path) -> std::io::Result<()> {
    const YEARS: Duration = Duration::from_secs(10 * 365 * 24 * 60 * 60);
    leave_the_mark(folder, SystemTime::now() + YEARS)
}

fn leave_the_mark(folder: &Path, dated: SystemTime) -> std::io::Result<()> {
    let mark = folder.join(NO_KEYRING);
    fs::create_dir_all(mark.parent().unwrap_or(folder))?;
    fs::File::options().create(true).truncate(false).write(true).open(mark)?.set_modified(dated)
}

/// Have `run` find the user's own login, or say why it cannot now. The server
/// goes on when the user logs out of the desktop, and the keyring ends with
/// that session. Asked for the login then, D-Bus would start another keyring
/// program, with nothing in it, in place of the real one.
pub fn ready_for(run: &Run) -> Result<(), String> {
    let folder = system_folder();
    if !asks_the_system() || !looks_for_the_login(&run.args) || is_told_to_keep_it(&folder) {
        return Ok(());
    }
    let cannot_be_read = match keyring() {
        LoginState::Gone => UNREACHABLE,
        LoginState::Locked => LOCKED,
        LoginState::Ready => {
            // Left when the keyring was locked, it would hide the login for an hour.
            let _ = fs::remove_file(folder.join(NO_KEYRING));
            return Ok(());
        }
    };
    let used = if starts_with(&run.args, SIGN_OUT) { LoginUse::Remove } else { LoginUse::Read };
    if needs_the_keyring(used, &folder) {
        return Err(cannot_be_read.into());
    }
    leave_the_mark(&folder, SystemTime::now()).map_err(|why| format!("{} could not be written: {why}", folder.join(NO_KEYRING).display()))
}

/// Whether the state of the keyring is looked up at all. Unit tests start no
/// program, and must not depend on this machine's keyring.
fn asks_the_system() -> bool {
    cfg!(target_os = "linux") && !cfg!(test)
}

/// Whether a login in the keyring could be used now.
fn keyring() -> LoginState {
    if !asks_the_system() {
        LoginState::Ready
    } else if !keyring_runs() {
        LoginState::Gone
    } else if is_locked() {
        LoginState::Locked
    } else {
        LoginState::Ready
    }
}

impl Keyring for Antigravity {
    fn login(&self, used: LoginUse) -> BoxFuture<'_, LoginState> {
        Box::pin(async move {
            let state = move || if needs_the_keyring(used, &system_folder()) { keyring() } else { LoginState::Ready };
            tokio::task::spawn_blocking(state).await.unwrap_or(LoginState::Ready)
        })
    }

    fn unlock(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(asked_to_unlock())
    }
}

/// Have the keyring ask the user for its password, and wait until it is
/// unlocked. Several who wait for that at once ask the user once.
async fn asked_to_unlock() -> Result<(), String> {
    /// A person looks for the password, and the prompt may be behind another
    /// window.
    const WITHIN: Duration = Duration::from_secs(120);
    static ENDED: tokio::sync::Mutex<Option<Instant>> = tokio::sync::Mutex::const_new(None);
    let locked = async || tokio::task::spawn_blocking(keyring).await.is_ok_and(|keyring| keyring == LoginState::Locked);
    let came = Instant::now();
    let mut ended = ENDED.lock().await;
    if ended.is_none_or(|ended| ended < came) && locked().await {
        // Reading a secret is what makes a keyring ask. What it reads is not
        // looked at.
        let mut reading = command(Purpose::Desktop, "secret-tool");
        reading.args(["lookup", "service", "gemini", "username", "antigravity-unified"]).kill_on_drop(true);
        reading.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // However it ends, and where it is not installed, what counts is
        // whether the keyring is unlocked then.
        if let Ok(mut reading) = reading.spawn() {
            let _ = tokio::time::timeout(WITHIN, reading.wait()).await;
        }
        *ended = Some(Instant::now());
    }
    drop(ended);
    if locked().await { Err(NOT_UNLOCKED.into()) } else { Ok(()) }
}

fn looks_for_the_login(args: &[OsString]) -> bool {
    !NEEDS_NO_LOGIN.iter().any(|command| starts_with(args, command))
}

fn starts_with(args: &[OsString], command: &[&str]) -> bool {
    args.len() >= command.len() && args.iter().zip(command).all(|(arg, word)| arg == word)
}

/// Whether a keyring is running or a desktop is there to start one. It is not
/// kept: the next question to a keyring that has just ended would start another.
fn keyring_runs() -> bool {
    let running = &["--user", "call", "org.freedesktop.DBus", "/", "org.freedesktop.DBus", "NameHasOwner", "s", "org.freedesktop.secrets"];
    asked("busctl", running, SOON).is_none_or(|said| said == "b true") || at_the_computer()
}

/// Whether the part of the keyring that has the login is locked. Asking that
/// does not show a prompt. It is not kept: the user may have just unlocked it.
fn is_locked() -> bool {
    /// D-Bus may have to start the keyring first.
    const WITHIN: Duration = Duration::from_secs(5);
    const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
    let property = |path, of, name| asked("busctl", &["--user", "get-property", "org.freedesktop.secrets", path, of, name], WITHIN);
    // The program looks in the collection "login", and in the default one
    // where there is none.
    let collections = property("/org/freedesktop/secrets", "org.freedesktop.Secret.Service", "Collections").unwrap_or_default();
    let collection = if collections.contains(&format!("\"{LOGIN}\"")) { LOGIN } else { "/org/freedesktop/secrets/aliases/default" };
    property(collection, "org.freedesktop.Secret.Collection", "Locked").is_some_and(|said| said == "b true")
}

/// Whether the user is logged in at the computer itself, where a keyring is
/// started when it is needed.
fn at_the_computer() -> bool {
    let Some(session) = user().and_then(|user| asked("loginctl", &["show-user", &user, "--property=Display", "--value"], SOON)) else { return true };
    !session.is_empty() && asked("loginctl", &["show-session", &session, "--property=Remote", "--value"], SOON).is_none_or(|remote| remote == "no")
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

const SOON: Duration = Duration::from_secs(1);

/// What a program of the system says. None when it cannot be asked or does not
/// answer in time: the keyring then counts as there and unlocked, and it is
/// Antigravity that says what is wrong.
fn asked(program: &str, args: &[&str], within: Duration) -> Option<String> {
    let mut command = blocking(Purpose::Probe, program);
    command.args(args);
    Some(String::from_utf8_lossy(&plain::answered(command, within)?.stdout).trim().to_string())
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
    fn a_file_the_program_left_itself_does_not_say_where_the_login_is() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join(IN_KEYRING), "").unwrap();
        fs::create_dir_all(folder.path().join(NO_KEYRING).parent().unwrap()).unwrap();
        fs::write(folder.path().join(NO_KEYRING), "2026-12-28T10:35:05Z").unwrap();
        assert!(login_is_in_the_keyring(folder.path()));
    }

    #[test]
    fn signing_out_needs_the_keyring_with_a_login_in_the_folder_too() {
        let folder = tempfile::tempdir().unwrap();
        let needs = || (needs_the_keyring(LoginUse::Read, folder.path()), needs_the_keyring(LoginUse::Remove, folder.path()));
        fs::create_dir_all(folder.path().join(TOKEN).parent().unwrap()).unwrap();
        fs::write(folder.path().join(TOKEN), "").unwrap();
        assert_eq!(needs(), (false, false));
        fs::write(folder.path().join(IN_KEYRING), "").unwrap();
        assert_eq!(needs(), (false, true));
        fs::remove_file(folder.path().join(TOKEN)).unwrap();
        assert_eq!(needs(), (true, true));
    }

    #[test]
    fn some_commands_run_without_a_login() {
        let looks = |args: &[&str]| looks_for_the_login(&args.iter().map(OsString::from).collect::<Vec<_>>());
        for args in [&["acp"][..], &["login", "--status"], &["models"], &["plugin", "install", "x"]] {
            assert!(looks(args), "{args:?}");
        }
        for args in [&["--version"][..], &["conversations", "clean", "--yes", "x"], &["plugin", "list", "--json"]] {
            assert!(!looks(args), "{args:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_does_not_answer_is_not_waited_for() {
        assert_eq!(asked("echo", &["b true"], SOON).as_deref(), Some("b true"));
        assert_eq!(asked("there-is-no-such-program", &[], SOON), None);
        let begun = Instant::now();
        assert_eq!(asked("sleep", &["20"], SOON), None);
        assert!(begun.elapsed() < Duration::from_secs(10));
    }
}

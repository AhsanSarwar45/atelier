//! `agy login`, who it says is signed in, and where it finds the login.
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
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use crate::launch::{blocking, Purpose};
use crate::provider_cli::account::{Account, Run, Standing};
use crate::provider_cli::capabilities::{Accounts, SignIn, Who};

use super::Antigravity;

/// The variable that names another folder for the user's own account. The
/// program has no variable of its own for it.
pub const HOME: &str = "ATELIER_ANTIGRAVITY_HOME";

/// The login of an added account, in its folder.
pub const TOKEN: &str = "antigravity-cli/antigravity-oauth-token-unified";

const NO_KEYRING: &str = "antigravity-cli/cache/antigravity-keyring-unavailable";

/// In the folder of an account whose login is in the keyring.
const IN_KEYRING: &str = "antigravity-unified-session";

const UNREACHABLE: &str = "The system keyring with this login isn't available. Log in to the desktop, or add an account.";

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

pub static SIGN_IN: SignIn = SignIn {
    args: &["login", "--no-browser"],
    page: "https://accounts.google.com/",
    one_time_code: |_| None,
    asks_for_code: Some("Paste the authorization code"),
};

pub static WHO: Who = Who { args: &["login", "--status"], in_a_terminal: false, read };

/// "Signed in as someone@example.com (Google OAuth)."
fn read(said: &str, account: &Account) -> Standing {
    read_in(&system_folder(), said, account)
}

fn read_in(system: &Path, said: &str, account: &Account) -> Standing {
    let who = said.lines().find_map(|line| line.trim().strip_prefix("Signed in as ")?.split_whitespace().next());
    match who {
        Some(who) => Standing::SignedIn { who: Some(who.trim_end_matches('.').into()), plan: None, how: None },
        None if !said.contains("not signed in") => Standing::Unknown("Antigravity did not say whether it is signed in.".into()),
        None if *account == Account::System && login_is_in_the_keyring(system) => Standing::Unknown(UNREACHABLE.into()),
        None => Standing::SignedOut,
    }
}

/// The folder of the user's own account.
pub fn system_folder() -> std::path::PathBuf {
    let home = directories::BaseDirs::new().map(|base| base.home_dir().to_path_buf()).unwrap_or_default();
    Accounts::system_folder(&Antigravity, &home)
}

fn login_is_in_the_keyring(folder: &Path) -> bool {
    folder.join(IN_KEYRING).exists() && !folder.join(NO_KEYRING).exists() && !folder.join(TOKEN).exists()
}

/// Have `run` use this folder. The flag has another spelling and place for the
/// agent than for every other command.
pub fn use_folder(folder: &Path, run: &mut Run) {
    let agent = run.args.first().is_some_and(|first| first == "acp");
    let mut flag = OsString::from(if agent { "--gemini-dir=" } else { "--gemini_dir=" });
    flag.push(folder);
    run.args.insert(usize::from(agent), flag);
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
    static LAST: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match *last {
        Some((at, runs)) if at.elapsed() < Duration::from_secs(5) => runs,
        _ => {
            let runs = answers(
                "busctl",
                &["--user", "call", "org.freedesktop.DBus", "/", "org.freedesktop.DBus", "NameHasOwner", "s", "org.freedesktop.secrets"],
                "b true",
            ) || answers("systemctl", &["--user", "is-active", "graphical-session.target"], "active");
            *last = Some((Instant::now(), runs));
            runs
        }
    }
}

/// Whether a program answers this. One that cannot be asked counts as yes: it
/// is then Antigravity that says what is wrong.
fn answers(program: &str, args: &[&str], wanted: &str) -> bool {
    match blocking(Purpose::Probe, program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output() {
        Ok(output) => String::from_utf8_lossy(&output.stdout).trim() == wanted,
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_cli::account::Added;

    fn added() -> Account {
        Account::Added(Added { id: "work".into(), name: "Work".into(), folder: "/accounts/work".into(), person: None })
    }

    #[test]
    fn it_says_who_is_signed_in() {
        let someone = Standing::SignedIn { who: Some("someone@example.com".into()), plan: None, how: None };
        assert_eq!(read("Signed in as someone@example.com (Google OAuth).\n", &added()), someone);
        assert_eq!(read("Signed in as someone@example.com.\n", &added()), someone);
        assert_eq!(read("\nError: not signed in; run agy login\n", &added()), Standing::SignedOut);
        assert!(matches!(read("command not found", &added()), Standing::Unknown(_)));
    }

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
    fn a_login_in_a_keyring_that_is_gone_is_not_a_missing_login() {
        let folder = tempfile::tempdir().unwrap();
        let read = |account: &Account| read_in(folder.path(), "Error: not signed in; run agy login", account);
        assert_eq!(read(&Account::System), Standing::SignedOut, "nobody signed in");
        fs::write(folder.path().join(IN_KEYRING), "").unwrap();
        assert_eq!(read(&Account::System), Standing::Unknown(UNREACHABLE.into()));
        assert_eq!(read(&added()), Standing::SignedOut, "an added account keeps its login in its folder");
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

    #[test]
    fn the_folder_is_named_where_each_command_takes_it() {
        let told = |args: &[&str]| {
            let mut run = Run::of(&Antigravity, "agy");
            run.args(args);
            use_folder(Path::new("/accounts/work"), &mut run);
            run.args.into_iter().map(|arg| arg.into_string().unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(told(&["acp", "--dangerously-skip-permissions"]), ["acp", "--gemini-dir=/accounts/work", "--dangerously-skip-permissions"]);
        assert_eq!(told(&["login", "--status"]), ["--gemini_dir=/accounts/work", "login", "--status"]);
    }
}

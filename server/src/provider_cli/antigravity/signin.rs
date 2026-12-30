//! `agy login`, where it keeps the login, and who it says is signed in.
//!
//! `agy` keeps a login in a place of the computer that is one for all folders,
//! or in the folder itself. An empty file in the folder tells it to do the
//! second. Every login made in Atelier is kept that way, so that it needs
//! nothing of the desktop and belongs to one account. A login the user made in
//! a terminal stays where `agy` put it.
//!
//! `agy` deletes that file once it is an hour or two old. So the file is dated
//! years ahead for as long as the login is to stay in the folder.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::provider_cli::account::{Account, Run, Standing};
use crate::provider_cli::capabilities::{Accounts, AfterSignIn, Choice, ChoiceOption, SignIn, Who};

use super::{marketplaces, Antigravity};

/// The variable that names another folder for the user's own account. The
/// program has no variable of its own for it.
pub const HOME: &str = "ATELIER_ANTIGRAVITY_HOME";

/// The login that is kept in a folder.
pub const TOKEN: &str = "antigravity-cli/antigravity-oauth-token-unified";

/// The file that has it kept there.
const MARK: &str = "antigravity-cli/cache/antigravity-keyring-unavailable";

pub static SIGN_IN: SignIn = SignIn {
    args: &["login", "--no-browser"],
    prepare: Some(prepare),
    page: "https://accounts.google.com/",
    one_time_code: |_| None,
    asks_for_code: Some("Paste the authorization code"),
    choice: plan_to_choose,
};

/// Have the program keep the login of this folder in the folder.
pub fn keep_login_in(folder: &Path) -> io::Result<()> {
    const YEARS: Duration = Duration::from_secs(10 * 365 * 24 * 60 * 60);
    date_the_mark(folder, SystemTime::now() + YEARS)
}

fn date_the_mark(folder: &Path, at: SystemTime) -> io::Result<()> {
    let mark = folder.join(MARK);
    fs::create_dir_all(mark.parent().unwrap_or(folder))?;
    fs::File::options().create(true).truncate(false).write(true).open(mark)?.set_modified(at)
}

/// Have the sign-in keep its login in the account's folder. The file is dated
/// ahead only once there is a login. Should Atelier end before that, `agy`
/// deletes the file by itself and finds the login it had before.
fn prepare(account: &Account) -> io::Result<AfterSignIn> {
    let folder = folder_of(account);
    let mark = folder.join(MARK);
    let before = match fs::metadata(&mark) {
        Ok(found) => Some(found.modified()?),
        Err(why) if why.kind() == io::ErrorKind::NotFound => None,
        Err(why) => return Err(why),
    };
    date_the_mark(&folder, before.unwrap_or(SystemTime::UNIX_EPOCH).max(SystemTime::now()))?;
    Ok(Box::new(move |signed_in| match before {
        _ if signed_in => {
            marketplaces::forget(&folder);
            keep_login_in(&folder)
        }
        Some(at) => date_the_mark(&folder, at),
        None => fs::remove_file(&mark).or_else(|why| if why.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(why) }),
    }))
}

/// The plans it lists after the code, while it waits for the number of one:
///
/// ```text
/// Select a plan for someone@example.com:
///   1. g1-pro-tier
/// Enter plan number (1-1, or q to cancel):
/// ```
///
/// An answer shows up behind the last line, so nothing is waited for then.
fn plan_to_choose(said: &str) -> Option<Choice> {
    if !said.trim_end().ends_with("or q to cancel):") {
        return None;
    }
    let mut lines = said.lines().map(str::trim).skip_while(|line| !line.starts_with("Select a plan"));
    let question = lines.next()?.trim_end_matches(':').to_string();
    let options: Vec<ChoiceOption> = lines
        .take_while(|line| !line.starts_with("Enter plan number"))
        .filter_map(|line| {
            let (number, plan) = line.split_once(". ")?;
            number.parse::<u32>().ok()?;
            Some(ChoiceOption { answer: number.to_string(), label: plan.trim().to_string() })
        })
        .collect();
    (!options.is_empty()).then_some(Choice { question, options })
}

pub static WHO: Who = Who { args: &["login", "--status"], in_a_terminal: false, read };

/// "Signed in as someone@example.com (Google OAuth)."
fn read(said: &str, _: &Account) -> Standing {
    let who = said.lines().find_map(|line| line.trim().strip_prefix("Signed in as ")?.split_whitespace().next());
    match who {
        Some(who) => Standing::SignedIn { who: Some(who.trim_end_matches('.').into()), plan: None, how: None },
        None if said.contains("not signed in") => Standing::SignedOut,
        None => Standing::Unknown("Antigravity CLI did not say whether it is signed in.".into()),
    }
}

/// The folder of an account.
pub fn folder_of(account: &Account) -> PathBuf {
    match account {
        Account::Added(added) => added.folder.clone(),
        Account::System => system_folder(),
    }
}

/// The folder of the user's own account.
pub fn system_folder() -> PathBuf {
    let home = directories::BaseDirs::new().map(|base| base.home_dir().to_path_buf()).unwrap_or_default();
    Accounts::system_folder(&Antigravity, &home)
}

/// Have `run` use this folder, unless it was given one that stands for it. The
/// flag has another spelling and place for the agent than for every other
/// command.
pub fn use_folder(folder: &Path, run: &mut Run) {
    if run.args.iter().any(|arg| arg.to_string_lossy().starts_with("--gemini_dir=")) {
        return;
    }
    let agent = run.args.first().is_some_and(|first| first == "acp");
    let mut flag = OsString::from(if agent { "--gemini-dir=" } else { "--gemini_dir=" });
    flag.push(folder);
    run.args.insert(usize::from(agent), flag);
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
    fn the_plans_are_asked_for_until_one_is_entered() {
        let asked = "Paste the authorization code (or full callback URL) and press Enter:\n\ncode\n\n\n\n\
            Select a plan for someone@example.com:\n\n  1. g1-pro-tier\n\n  2. standard-tier\n\nEnter plan number (1-2, or q to cancel): ";
        let option = |answer: &str, label: &str| ChoiceOption { answer: answer.into(), label: label.into() };
        let choice = Choice {
            question: "Select a plan for someone@example.com".into(),
            options: vec![option("1", "g1-pro-tier"), option("2", "standard-tier")],
        };
        assert_eq!(plan_to_choose(asked), Some(choice.clone()));
        let wrong = format!("{asked}9\n\nInvalid selection \"9\". Enter a number between 1 and 2, or q to cancel.\n\nEnter plan number (1-2, or q to cancel): ");
        assert_eq!(plan_to_choose(&wrong), Some(choice));
        for said in [&format!("{asked}1"), &format!("{asked}1\n\nSigned in as someone@example.com (g1-pro-tier).\n"), "Paste the authorization code"] {
            assert_eq!(plan_to_choose(said), None, "{said}");
        }
    }

    #[test]
    fn a_sign_in_that_did_not_work_leaves_the_folder_as_it_was() {
        let home = tempfile::tempdir().unwrap();
        let account = Account::Added(Added { id: "work".into(), name: "Work".into(), folder: home.path().into(), person: None });
        let mark = home.path().join(MARK);
        let dated = || fs::metadata(&mark).unwrap().modified().unwrap();
        prepare(&account).unwrap()(false).unwrap();
        assert!(!mark.exists());
        let earlier = SystemTime::now() - Duration::from_secs(1800);
        date_the_mark(home.path(), earlier).unwrap();
        let after = prepare(&account).unwrap();
        assert!(dated() > earlier, "it would be deleted during the sign-in");
        after(false).unwrap();
        assert_eq!(dated(), earlier);
        prepare(&account).unwrap()(true).unwrap();
        assert!(dated() > SystemTime::now() + Duration::from_secs(365 * 24 * 60 * 60));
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
        assert_eq!(told(&["--gemini_dir=/tmp/x", "server", "run"]), ["--gemini_dir=/tmp/x", "server", "run"]);
    }
}

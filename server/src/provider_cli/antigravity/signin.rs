//! `agy login`, and who it says is signed in.

use std::ffi::OsString;
use std::path::Path;

use crate::provider_cli::account::{Account, Run, Standing};
use crate::provider_cli::capabilities::{Accounts, Choice, ChoiceOption, SignIn, Who};

use super::keyring::{login_is_in_the_keyring, UNREACHABLE};
use super::Antigravity;

/// The variable that names another folder for the user's own account. The
/// program has no variable of its own for it.
pub const HOME: &str = "ATELIER_ANTIGRAVITY_HOME";

pub static SIGN_IN: SignIn = SignIn {
    args: &["login", "--no-browser"],
    page: "https://accounts.google.com/",
    one_time_code: |_| None,
    asks_for_code: Some("Paste the authorization code"),
    choice: plan_to_choose,
};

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

/// Have `run` use this folder. The flag has another spelling and place for the
/// agent than for every other command.
pub fn use_folder(folder: &Path, run: &mut Run) {
    let agent = run.args.first().is_some_and(|first| first == "acp");
    let mut flag = OsString::from(if agent { "--gemini-dir=" } else { "--gemini_dir=" });
    flag.push(folder);
    run.args.insert(usize::from(agent), flag);
}

#[cfg(test)]
mod tests {
    use super::super::keyring::IN_KEYRING;
    use super::*;
    use crate::provider_cli::account::Added;
    use std::fs;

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
    fn a_login_in_a_keyring_that_is_gone_is_not_a_missing_login() {
        let folder = tempfile::tempdir().unwrap();
        let read = |account: &Account| read_in(folder.path(), "Error: not signed in; run agy login", account);
        assert_eq!(read(&Account::System), Standing::SignedOut, "nobody signed in");
        fs::write(folder.path().join(IN_KEYRING), "").unwrap();
        assert_eq!(read(&Account::System), Standing::Unknown(UNREACHABLE.into()));
        assert_eq!(read(&added()), Standing::SignedOut, "an added account keeps its login in its folder");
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

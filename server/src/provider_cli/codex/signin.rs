//! `codex login`: the sign-in, and whether one was made.

use crate::provider_cli::account::{Account, Standing};
use crate::provider_cli::capabilities::{SignIn, Who};

/// `codex login` on its own waits on `127.0.0.1:1455`, a fixed port, so two
/// accounts could not sign in at once, nor one here and one in a terminal. A
/// device code binds nothing. It expires in fifteen minutes.
pub static SIGN_IN: SignIn =
    SignIn { args: &["login", "--device-auth"], prepare: None, page: "https://", one_time_code, prompts: &[], choice: |_| None };

/// It answers on stderr on some computers and on stdout on others.
pub static WHO: Who = Who::Program { args: &["login", "status"], in_a_terminal: false, read };

/// The only line shaped like a code.
fn one_time_code(said: &str) -> Option<String> {
    said.lines()
        .map(str::trim)
        .find(|line| {
            let Some((left, right)) = line.split_once('-') else {
                return false;
            };
            !left.is_empty()
                && !right.is_empty()
                && line.len() <= 16
                && line
                    .chars()
                    .all(|c| c == '-' || (c.is_ascii_alphanumeric() && !c.is_ascii_lowercase()))
        })
        .map(str::to_string)
}

/// Read by the words that decide it, on the last line that has them: the rest
/// of the sentence changes between versions, and Codex may print warnings
/// above it.
fn read(said: &str, _: &Account) -> Standing {
    let line = said
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("Logged in") || line.starts_with("Not logged in"))
        .next_back();
    match line {
        None => Standing::Unknown("Codex CLI did not say whether it is signed in.".into()),
        Some(line) if line.starts_with("Not logged in") => Standing::SignedOut,
        // "Logged in using ChatGPT" names a method and not a person, and
        // Codex answers no question about who.
        Some(line) => Standing::SignedIn {
            who: None,
            plan: None,
            how: line.split_once(" using ").map(|(_, how)| how.trim().to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(said: &str) -> Standing {
        super::read(said, &Account::System)
    }
    use crate::workbench::signin::{address_in, plain};

    #[test]
    fn the_one_time_code_is_picked_out_of_what_codex_printed() {
        let said = plain(
            "2. Enter this one-time code \u{1b}[90m(expires in 15 minutes)\u{1b}[0m\n   \
             \u{1b}[94m7LBI-A3KBA\u{1b}[0m\n",
        );
        assert_eq!(one_time_code(&said).as_deref(), Some("7LBI-A3KBA"));
        assert_eq!(
            address_in(&said, SIGN_IN.page),
            None,
            "there is no address in this, and reading one out of it would send somebody nowhere"
        );
    }

    #[test]
    fn ordinary_prose_is_not_mistaken_for_a_code() {
        for said in [
            "Follow these steps to sign in with ChatGPT using device code authorization:",
            "sign-in",
            "-",
            "Not logged in",
        ] {
            assert_eq!(one_time_code(said), None, "{said:?} was read as a one-time code");
        }
    }

    #[test]
    fn codex_answers_in_a_sentence_and_warns_above_it() {
        assert_eq!(
            read(
                "WARNING: proceeding, even though we could not create PATH aliases\n\
                 Logged in using ChatGPT\n",
            ),
            Standing::SignedIn { who: None, plan: None, how: Some("ChatGPT".into()) },
            "'using ChatGPT' is how it signed in, and drawing it as who would \
             put a name on an account nothing here knows the name of"
        );
        assert_eq!(read("Not logged in\n"), Standing::SignedOut);
        assert!(matches!(read(""), Standing::Unknown(_)));
    }
}

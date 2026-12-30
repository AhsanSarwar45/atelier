//! `claude auth`: the sign-in, and who is signed in.

use serde_json::Value;

use crate::provider_cli::account::{Account, Standing};
use crate::provider_cli::capabilities::{Prompt, SignIn, Who};

/// It prints an address, then waits on a line for the code the browser hands
/// back. Without a terminal it prints nothing at all.
pub static SIGN_IN: SignIn = SignIn {
    args: &["auth", "login"],
    prepare: None,
    page: "https://",
    one_time_code: |_| None,
    prompts: &[Prompt::code("Paste code here")],
    choice: |_| None,
};

/// Through a pipe it answers `email`, `orgId` and `orgName` as `null`.
pub static WHO: Who = Who::Program { args: &["auth", "status", "--json"], in_a_terminal: true, read };

/// The answer is the object in what was printed: in a terminal it saves and
/// restores the cursor around it, and one of those marks stays behind as a
/// letter at the end.
fn read(said: &str, _: &Account) -> Standing {
    let answer = said
        .find('{')
        .zip(said.rfind('}'))
        .and_then(|(open, close)| said.get(open..=close))
        .and_then(|object| serde_json::from_str::<Value>(object).ok());
    let Some(answer) = answer else {
        return Standing::Unknown("Claude Code did not respond in the form it says it does.".into());
    };
    if answer["loggedIn"] != true {
        return Standing::SignedOut;
    }
    let text = |name: &str| answer[name].as_str().map(str::to_string);
    Standing::SignedIn { who: text("email").or_else(|| text("orgName")), plan: text("subscriptionType"), how: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(said: &str) -> Standing {
        super::read(said, &Account::System)
    }
    use crate::workbench::signin::plain;

    fn signed_in(who: &str, plan: &str) -> Standing {
        Standing::SignedIn { who: Some(who.into()), plan: Some(plan.into()), how: None }
    }

    #[test]
    fn claude_answers_who_it_is_signed_in_as() {
        let said = r#"{
            "loggedIn": true, "authMethod": "claude.ai", "email": "someone@example.com",
            "orgName": "someone@example.com's Organization", "subscriptionType": "max"
        }"#;
        assert_eq!(read(said), signed_in("someone@example.com", "max"));
    }

    #[test]
    fn claude_answered_on_a_terminal_is_read_through_its_own_cursor_marks() {
        // What `claude auth status --json` really prints to a terminal: the
        // cursor is saved and restored around the answer, and every value is
        // moved into a column of its own.
        let said = plain(concat!(
            "\u{1b}7\u{1b}[r\u{1b}8\u{1b}[?25h{\r\n",
            "\u{1b}[3G\"loggedIn\":\u{1b}[15Gtrue,\r\n",
            "\u{1b}[3G\"email\":\u{1b}[12G\"someone@example.com\",\r\n",
            "\u{1b}[3G\"subscriptionType\":\u{1b}[23G\"max\"\r\n",
            "}\r\n\u{1b}[?25h\u{1b}(B\u{1b}[?2004l",
        ));
        assert_eq!(
            read(&said),
            signed_in("someone@example.com", "max"),
            "asked through a pipe the address is null, which is why it is asked on a terminal at all"
        );
    }

    #[test]
    fn an_empty_account_is_signed_out_and_not_unknown() {
        assert_eq!(
            read(r#"{"loggedIn": false, "authMethod": "none"}"#),
            Standing::SignedOut,
            "signed out is an answer, and drawing it as 'we could not tell' \
             would send somebody looking for a problem that is not there"
        );
    }

    #[test]
    fn an_answer_in_no_shape_at_all_is_not_read_as_signed_out() {
        assert!(
            matches!(read("command not found"), Standing::Unknown(_)),
            "a broken install was drawn as an account that is merely signed out"
        );
    }
}

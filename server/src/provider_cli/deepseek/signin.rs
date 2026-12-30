//! Signing in to an account, and what it is signed in with: an API key, or
//! the DeepSeek account of a browser. DeepSeek Harness keeps both in one file
//! of the account's folder. `account.mjs` prints the words that are read here.

use std::path::Path;

use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;

use super::program::{server, ADDRESS, API};
use super::{kept, DeepSeek};
use crate::provider_cli::account::{Account, Standing};
use crate::provider_cli::capabilities::{Choice, ChoiceOption, Field, Link, Prompt, SignIn, Who};

/// The key, both in the environment and in the harness's own file.
pub const KEY: &str = "DEEPSEEK_API_KEY";

pub static SIGN_IN: SignIn = SignIn {
    args: &["sign-in"],
    prepare: None,
    page: "http",
    one_time_code: |_| None,
    prompts: &[
        Prompt {
            says: "Paste your API key:",
            field: Some(Field {
                label: "API key",
                placeholder: "sk-…",
                secret: true,
                link: Some(Link { label: "Create an API key", url: "https://platform.deepseek.com/api_keys" }),
            }),
        },
        Prompt {
            says: "If that page is on another device, paste the address it ended on:",
            field: Some(Field { label: "Address of the page you ended on", placeholder: "http://127.0.0.1…", secret: false, link: None }),
        },
    ],
    choice: way,
};

pub static WHO: Who = Who::Folder(standing);

fn way(printed: &str) -> Option<Choice> {
    let printed = printed.trim_end();
    if !["2. API key", "Answer 1 or 2."].iter().any(|end| printed.ends_with(end)) {
        return None;
    }
    let option = |answer: &str, label: &str| ChoiceOption { answer: answer.into(), label: label.into() };
    Some(Choice {
        question: "How do you want to sign in?".into(),
        options: vec![option("1", "DeepSeek account"), option("2", "API key")],
    })
}

/// What an account is signed in with.
#[derive(Clone, PartialEq)]
pub enum Login {
    Key(String),
    /// The token of a sign-in in the browser.
    Browser(String),
}

#[derive(Default, Deserialize)]
struct Credentials {
    #[serde(default)]
    refs: HashMap<String, String>,
    #[serde(default)]
    records: HashMap<String, Record>,
}

#[derive(Deserialize)]
struct Record {
    #[serde(default)]
    payload: Value,
}

/// What the harness uses for the account in this folder, in its own order: a
/// key goes before a sign-in in the browser (`route` in `models.mjs`).
pub fn login(folder: &Path) -> Result<Option<Login>, String> {
    let file = folder.join(".credentials.yaml");
    let mut kept: Credentials = match std::fs::read_to_string(&file) {
        Ok(text) if text.trim().is_empty() => Credentials::default(),
        // The words of the error may have the key.
        Ok(text) => serde_yaml::from_str(&text).map_err(|_| format!("Couldn't read {}.", file.display()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Credentials::default(),
        Err(error) => return Err(format!("Couldn't read {}: {error}", file.display())),
    };
    let own = || (folder == Account::System.kept_in(&DeepSeek)).then(|| std::env::var(KEY).ok()).flatten();
    let key = [kept.refs.remove(KEY), own(), in_env_file(folder, KEY)].into_iter().flatten().find(|key| !key.trim().is_empty());
    let token = || kept.records.get("deepseek-account-platform/default")?.payload["token"].as_str().map(str::to_string);
    Ok(key.map(|key| Login::Key(key.trim().to_string())).or_else(|| token().map(Login::Browser)))
}

/// What the `.env` of the folder gives a variable. The harness reads it with
/// Node, where the last value counts and `#` begins a comment outside quotes.
fn in_env_file(folder: &Path, variable: &str) -> Option<String> {
    let text = std::fs::read_to_string(folder.join(".env")).ok()?;
    let mut values = text.lines().filter_map(|line| {
        let line = line.trim();
        let (name, value) = line.strip_prefix("export ").unwrap_or(line).split_once('=')?;
        (name.trim() == variable).then(|| value.trim())
    });
    let value = values.next_back()?;
    let quoted = ['"', '\'', '`'].into_iter().find_map(|quote| value.strip_prefix(quote)?.split_once(quote));
    Some(quoted.map_or_else(|| value.split('#').next().unwrap_or_default().trim(), |(inside, _)| inside).to_string())
}

/// Whether the account's models come from a server that is not DeepSeek's. Its
/// key is then not for DeepSeek.
pub fn elsewhere(folder: &Path) -> bool {
    let own = || (folder == Account::System.kept_in(&DeepSeek)).then(|| std::env::var(ADDRESS).ok()).flatten();
    let named = own().or_else(|| in_env_file(folder, ADDRESS)).filter(|address| !address.is_empty());
    let host = |address: &str| reqwest::Url::parse(address).ok().map(|url| (url.host_str().map(str::to_string), url.port_or_known_default()));
    named.is_some_and(|address| host(&address) != host(&server().unwrap_or_else(|| API.into())))
}

fn standing(folder: &Path) -> Standing {
    match login(folder) {
        Ok(Some(Login::Key(key))) => Standing::SignedIn { who: None, plan: None, how: Some(described(&key)) },
        Ok(Some(Login::Browser(_))) => {
            let who = person(folder);
            let how = who.is_none().then(|| "DeepSeek account".to_string());
            Standing::SignedIn { who, plan: None, how }
        }
        Ok(None) => Standing::SignedOut,
        Err(why) => Standing::Unknown(why),
    }
}

/// Enough of a key to tell it from another. A short one is no real key, and
/// four letters would be too much of it.
fn described(key: &str) -> String {
    let letters: Vec<char> = key.chars().collect();
    if letters.len() < 16 {
        return "API key".into();
    }
    format!("API key ending in {}", letters[letters.len() - 4..].iter().collect::<String>())
}

/// Whose DeepSeek account it is, which `account.mjs` wrote when it signed in.
fn person(folder: &Path) -> Option<String> {
    let kept: Value = serde_json::from_slice(&std::fs::read(kept(folder, "account.json")).ok()?).ok()?;
    kept["who"].as_str().filter(|who| !who.is_empty()).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BROWSER: &str = "version: 1\nrefs: {}\nrecords:\n  deepseek-account-platform/default:\n    kind: grant\n    payload:\n      version: 1\n      token: token-of-the-browser\n";

    fn account(credentials: &str) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(".credentials.yaml"), credentials).unwrap();
        folder
    }

    fn signed_in(who: Option<&str>, how: Option<&str>) -> Standing {
        Standing::SignedIn { who: who.map(str::to_string), plan: None, how: how.map(str::to_string) }
    }

    #[test]
    fn an_account_shows_the_end_of_its_key_and_no_more() {
        let folder = account("version: 1\nrefs:\n  DEEPSEEK_API_KEY: sk-first-0123456789abcdef\n");
        assert_eq!(standing(folder.path()), signed_in(None, Some("API key ending in cdef")));
        assert_eq!(standing(account("refs:\n  DEEPSEEK_API_KEY: sk-short\n").path()), signed_in(None, Some("API key")));
    }

    #[test]
    fn a_sign_in_in_the_browser_shows_whose_it_is() {
        let folder = account(BROWSER);
        assert_eq!(standing(folder.path()), signed_in(None, Some("DeepSeek account")));
        std::fs::create_dir(folder.path().join("atelier")).unwrap();
        std::fs::write(folder.path().join("atelier/account.json"), r#"{"who": "b***@example.com"}"#).unwrap();
        assert_eq!(standing(folder.path()), signed_in(Some("b***@example.com"), None));
    }

    #[test]
    fn a_folder_with_nothing_in_it_is_signed_out() {
        assert_eq!(standing(tempfile::tempdir().unwrap().path()), Standing::SignedOut);
        assert_eq!(standing(account("version: 1\nrefs: {}\n").path()), Standing::SignedOut);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_a_sign_out_and_keeps_the_key_to_itself() {
        let Standing::Unknown(why) = standing(account("refs: [sk-first-0123456789abcdef").path()) else { panic!("it was read") };
        assert!(!why.contains("sk-first"), "{why}");
    }

    #[test]
    fn a_key_in_the_harness_own_env_file_counts() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(".env"), "# mine\nexport DEEPSEEK_API_KEY=\"sk-second-0123456789fedcba\"\n").unwrap();
        assert!(matches!(login(folder.path()), Ok(Some(Login::Key(key))) if key == "sk-second-0123456789fedcba"));
    }

    #[test]
    fn the_env_file_is_read_as_the_harness_reads_it() {
        let folder = tempfile::tempdir().unwrap();
        for (text, value) in [
            ("DEEPSEEK_API_KEY=sk-one # work", Some("sk-one")),
            ("DEEPSEEK_API_KEY=\"sk#one\" # work", Some("sk#one")),
            ("DEEPSEEK_API_KEY=sk-one\n DEEPSEEK_API_KEY = sk-two", Some("sk-two")),
            ("DEEPSEEK_API_KEY='sk-one", Some("'sk-one")),
            ("# DEEPSEEK_API_KEY=sk-one", None),
        ] {
            std::fs::write(folder.path().join(".env"), text).unwrap();
            assert_eq!(in_env_file(folder.path(), KEY).as_deref(), value, "{text}");
        }
    }

    #[test]
    fn an_account_can_name_another_server_in_its_env_file() {
        let folder = tempfile::tempdir().unwrap();
        for (text, other) in [
            ("", false),
            ("DEEPSEEK_BASE_URL=", false),
            ("DEEPSEEK_BASE_URL=https://api.deepseek.com/anthropic", false),
            ("DEEPSEEK_BASE_URL=https://models.example.com/deepseek", true),
        ] {
            std::fs::write(folder.path().join(".env"), text).unwrap();
            assert_eq!(elsewhere(folder.path()), other, "{text}");
        }
    }

    #[test]
    fn the_way_to_sign_in_is_asked_until_it_is_answered() {
        let asked = "How do you want to sign in?\r\n  1. DeepSeek account\r\n  2. API key\r\n";
        assert_eq!(way(asked).unwrap().options.len(), 2);
        assert!(way(&format!("{asked}Answer 1 or 2.\r\n")).is_some());
        assert!(way(&format!("{asked}Paste your API key: ")).is_none());
    }
}

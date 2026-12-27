//! Signing in to a remote MCP server from Settings runs `claude mcp login`,
//! which only signs in when its input is a terminal. The answer carries the
//! page to open, or says the command failed; it never claims a sign-in began
//! that did not.

use std::path::Path;

use atelier::provider_cli::account::Added;
use atelier::workbench::mcp_servers::{login, Account};
use atelier::workbench::provider_settings::Scope;

fn stand_in(home: &Path) -> Account {
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mcp-login/claude");
    atelier::routes::set_tool_override("claude", Some(fake));
    let dir = home.join("claude");
    std::fs::create_dir_all(&dir).unwrap();
    let runs_as = atelier::provider_cli::Account::Added(Added {
        id: "work".into(),
        name: "Work".into(),
        folder: dir.clone(),
        person: None,
    });
    Account { claude_json: dir.join(".claude.json"), dir, runs_as }
}

#[tokio::test]
async fn sign_in_answers_with_the_page_the_cli_prints_on_a_terminal() {
    let home = tempfile::tempdir().unwrap();
    let account = stand_in(home.path());
    let answer = login("claude", &Scope::Account { profile_id: None }, &account, "skilltap", false).await;
    let url = answer.map(|started| started.url);
    assert_eq!(
        url,
        Ok(Some("https://auth.example.test/authorize?state=abc&resource=skilltap".to_string())),
        "the sign-in page was not handed back"
    );
}

#[tokio::test]
async fn sign_in_that_fails_is_reported_even_when_output_closes_first() {
    let home = tempfile::tempdir().unwrap();
    let account = stand_in(home.path());
    let answer = login("claude", &Scope::Account { profile_id: None }, &account, "fails-at-once", false).await;
    match answer {
        Err(error) => assert!(error.contains("No MCP server named"), "{error}"),
        Ok(started) => panic!("a failed sign-in was reported as started: url {:?}", started.url),
    }
}

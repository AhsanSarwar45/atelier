//! Signing in to a remote MCP server from Settings runs `claude mcp login`,
//! which only signs in when its input is a terminal. The answer carries the
//! page to open, or says the command failed; it never claims a sign-in began
//! that did not.

use std::path::Path;

use atelier::provider_cli::account::{Account, Added};
use atelier::provider_cli::{find, CliAdapter, ProviderId, Site};
use atelier::workbench::mcp_servers::login;
use atelier::workbench::provider_settings::Scope;

fn stand_in(home: &Path) -> (&'static dyn CliAdapter, Site) {
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mcp-login/claude");
    atelier::routes::set_tool_override("claude", Some(fake));
    let folder = home.join("claude");
    std::fs::create_dir_all(&folder).unwrap();
    let account = Account::Added(Added { id: "work".into(), name: "Work".into(), folder: folder.clone(), person: None });
    let site = Site { scope: Scope::Account { profile_id: None }, home: home.to_path_buf(), folder, account };
    (find(&ProviderId::stored("claude")).unwrap(), site)
}

#[tokio::test]
async fn sign_in_answers_with_the_page_the_cli_prints_on_a_terminal() {
    let home = tempfile::tempdir().unwrap();
    let (cli, site) = stand_in(home.path());
    let answer = login(cli, &site, "skilltap", false).await;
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
    let (cli, site) = stand_in(home.path());
    let answer = login(cli, &site, "fails-at-once", false).await;
    match answer {
        Err(error) => assert!(error.contains("No MCP server named"), "{error}"),
        Ok(started) => panic!("a failed sign-in was reported as started: url {:?}", started.url),
    }
}

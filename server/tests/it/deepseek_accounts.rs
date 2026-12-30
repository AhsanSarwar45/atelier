//! Several DeepSeek accounts, one folder each, as for the other providers: with
//! an API key, or with a DeepSeek account in the browser.
//!
//! The danger is a key that is shown or kept where it does not belong, and an
//! added account that quietly runs as the computer's own. The stand-in for
//! DeepSeek's servers writes down which key each request really came with.
use crate::agy_app::{eventually, of_type, text, write, Chat};
use crate::deepseek_app::{app, app_and, app_with, new_app, DeepSeek, PROVIDER};
use crate::deepseek_service::{Service, EMAIL, FIRST, SECOND, TOKEN};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;

const HELLO: &str = "Hello from DeepSeek.";

/// The keys the messages to the model came with.
fn ran_as(app: &DeepSeek) -> Vec<Value> {
    app.service.asked_of("/messages").iter().map(|asked| asked["key"].clone()).collect()
}

async fn says_hello(app: &DeepSeek, account: &str) {
    let mut chat = app.chat_with(json!({"profileId": account})).await;
    chat.send("SCENE-HELLO").await;
    assert_eq!(text(&chat.rest().await), HELLO);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_computers_key_is_shown_by_its_last_characters_only() {
    let app = app().await;
    let standing = app.standing("system").await;
    assert_eq!(standing["signedIn"], true, "{standing}");
    // A narrow screen cuts the end of a name off, and here the end is all there is to know.
    assert_eq!((standing["account"].as_str(), standing["how"].as_str()), (None, Some("API key ending in cdef")), "{standing}");
    assert!(!standing.to_string().contains("0123456789"), "{standing}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_signs_in_and_is_shown_and_kept_nowhere_else() {
    let app = app().await;
    let second = app.new_account().await;
    app.begin(&second, "API key").await;
    let asked = app.step_at(&second, "paste-the-code").await;
    assert_eq!((asked["asks"]["label"].as_str(), asked["asks"]["secret"].as_bool()), (Some("API key"), Some(true)), "{asked}");
    assert!(asked["asks"]["link"]["url"].as_str().unwrap().contains("platform.deepseek.com"), "where to make one: {asked}");
    app.step("paste", &second, json!({"code": SECOND})).await;
    eventually("the account signed in", async || {
        let now = app.step("read", &second, json!({})).await;
        assert!(!now.to_string().contains(SECOND), "{now}");
        now["state"] == "signed-in"
    }).await;
    says_hello(&app, &second).await;
    assert_eq!(ran_as(&app), [SECOND]);
    let kept = app.files_holding(SECOND);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].to_string_lossy().contains(&second), "in the account's own folder: {kept:?}");
    assert_eq!(std::fs::metadata(&kept[0]).unwrap().permissions().mode() & 0o077, 0, "nobody else reads it");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_key_is_refused_and_another_can_be_entered() {
    let app = app().await;
    let second = app.new_account().await;
    app.begin(&second, "API key").await;
    app.step_at(&second, "paste-the-code").await;
    app.step("paste", &second, json!({"code": "sk-mistyped-0123456789"})).await;
    eventually("why it is asked again", async || {
        let now = app.step("read", &second, json!({})).await;
        assert!(!now.to_string().contains("sk-mistyped"), "{now}");
        now["state"] == "paste-the-code" && now["said"].as_str().unwrap_or_default().contains("not valid")
    }).await;
    assert!(app.files_holding("sk-mistyped").is_empty(), "it is not kept");
    assert_eq!(app.standing(&second).await["signedIn"], false);
    app.step("paste", &second, json!({"code": SECOND})).await;
    app.step_at(&second, "signed-in").await;
}

/// A new key without credit is still the right key.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_with_an_empty_balance_signs_in() {
    let app = app().await;
    app.service.set_balance(SECOND, "0.00");
    let second = app.second_account(SECOND).await;
    assert_eq!(app.standing(&second).await["signedIn"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deepseek_account_signs_in_through_the_browser() {
    let app = app().await;
    let second = app.new_account().await;
    let page = app.begin_in_browser(&second).await;
    // The browser on this computer comes back to the program by itself.
    assert!(reqwest::get(page).await.unwrap().status().is_success());
    app.step_at(&second, "signed-in").await;
    let standing = app.standing(&second).await;
    assert_eq!((standing["signedIn"].as_bool(), standing["account"].as_str()), (Some(true), Some(EMAIL)), "{standing}");
    says_hello(&app, &second).await;
    assert_eq!(ran_as(&app), [TOKEN]);
}

/// The page sends the browser to an address of the computer Atelier runs on,
/// which a phone cannot open.
#[tokio::test(flavor = "multi_thread")]
async fn the_browser_of_another_device_signs_in_by_its_last_address() {
    let app = app().await;
    let second = app.new_account().await;
    let page = app.begin_in_browser(&second).await;
    let now = app.step("read", &second, json!({})).await;
    assert!(now["asks"]["label"].as_str().unwrap_or_default().contains("ddress"), "it says what to paste: {now}");
    let phone = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let landed = phone.get(page).send().await.unwrap().headers()["location"].to_str().unwrap().to_string();
    assert!(landed.starts_with("http://127.0.0.1:"), "{landed}");
    app.step("paste", &second, json!({"code": landed})).await;
    app.step_at(&second, "signed-in").await;
    assert_eq!(app.standing(&second).await["account"], EMAIL);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_address_is_refused_in_a_whole_sentence() {
    let app = app().await;
    let second = app.new_account().await;
    app.begin_in_browser(&second).await;
    app.step("paste", &second, json!({"code": "http://127.0.0.1/nothing"})).await;
    let mut why = Value::Null;
    eventually("why it is asked again", async || {
        why = app.step("read", &second, json!({})).await["refused"].clone();
        !why.is_null()
    }).await;
    assert_eq!(why, "This is not the address that the sign-in page ended on.");
}

/// The program knows this error by a code, and prints what it asked for.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_in_the_browser_without_a_connection_says_so() {
    let nobody = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let app = app_and(|_, program| {
        program.env("ATELIER_DEEPSEEK_SERVER", format!("http://{nobody}"));
    }).await;
    let second = app.new_account().await;
    app.begin(&second, "DeepSeek account").await;
    let failed = app.step_at(&second, "failed").await;
    let said = failed["said"].as_str().unwrap();
    assert!(said.ends_with("API key\n\nDeepSeek could not be reached. Check the network connection."), "and nothing between them: {said}");
}

/// The chat tells the user to send it again after the sign-in.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_while_signed_out_is_read_once_when_it_is_sent_again() {
    let app = app().await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    std::fs::remove_file(app.dsh().join(".credentials.yaml")).unwrap();
    let refused = async |chat: &mut Chat<'_>, text: &str| {
        chat.send(text).await;
        of_type(&chat.rest().await, "provider.message").iter().any(|event| event["signal"]["kind"] == "authentication")
    };
    eventually("the program sees the sign-out", async || refused(&mut chat, "SCENE-HELLO").await).await;
    assert!(refused(&mut chat, "SCENE-HELLO marzipan").await);
    app.sign_in_with_key("system", FIRST).await;
    chat.send("SCENE-HELLO marzipan").await;
    chat.rest().await;
    let read = app.service.heard("HELLO").pop().unwrap()["messages"].to_string();
    assert_eq!(read.matches("marzipan").count(), 1, "{read}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_that_ended_is_asked_for_again() {
    let app = app().await;
    let second = app.new_account().await;
    reqwest::get(app.begin_in_browser(&second).await).await.unwrap();
    app.step_at(&second, "signed-in").await;
    app.service.revoke(TOKEN);
    let mut chat = app.chat_with(json!({"profileId": second})).await;
    chat.send("SCENE-HELLO").await;
    let turn = chat.rest().await;
    assert_eq!(of_type(&turn, "provider.message").last().expect("a failure")["signal"]["kind"], "authentication");
}

#[tokio::test(flavor = "multi_thread")]
async fn two_accounts_run_beside_each_other() {
    let app = app().await;
    let second = app.second_account(SECOND).await;
    let mut ours = app.chat().await;
    let mut theirs = app.chat_with(json!({"profileId": second})).await;
    ours.send("SCENE-HELLO").await;
    theirs.send("SCENE-HELLO").await;
    assert_eq!((text(&ours.rest().await), text(&theirs.rest().await)), (HELLO.into(), HELLO.into()));
    let mut keys = ran_as(&app).iter().map(|key| key.as_str().unwrap().to_string()).collect::<Vec<_>>();
    keys.sort();
    assert_eq!(keys, [FIRST, SECOND]);
}

/// The program prefers a key it finds in the environment to the account's own.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_in_the_environment_is_not_used_for_an_added_account() {
    let app = app_and(|_, program| {
        program.env("DEEPSEEK_API_KEY", FIRST);
    }).await;
    let second = app.second_account(SECOND).await;
    says_hello(&app, &second).await;
    assert_eq!(ran_as(&app), [SECOND]);
}

/// Such as the server of a company that gives out its own keys.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_of_another_server_is_not_sent_to_deepseek() {
    const THEIRS: &str = "key-of-another-server";
    let other = Service::start();
    other.set_balance(THEIRS, "1.00");
    let app = app_and(|_, program| {
        program.env("DEEPSEEK_BASE_URL", &other.address);
    }).await;
    app.sign_in_with_key("system", THEIRS).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO").await;
    assert_eq!(text(&chat.rest().await), HELLO);
    assert_eq!(other.heard("HELLO")[0]["key"], THEIRS);
    app.usage("system").await;
    let shown: Vec<_> = app.service.asked().into_iter().filter(|asked| asked["key"] == THEIRS).collect();
    assert!(shown.is_empty(), "{shown:?}");
}

/// The program has a server of its own for searches, which would get the key.
#[tokio::test(flavor = "multi_thread")]
async fn a_web_search_goes_to_the_server_whose_key_it_is() {
    const THEIRS: &str = "key-of-another-server";
    let other = Service::start();
    other.set_balance(THEIRS, "1.00");
    for path in ["", "/v1/"] {
        let app = app_and(|_, program| {
            program.env("DEEPSEEK_BASE_URL", format!("{}{path}", other.address));
        }).await;
        app.sign_in_with_key("system", THEIRS).await;
        let before = other.asked_of("/v1/messages").len();
        let mut chat = app.chat().await;
        chat.send("SCENE-SEARCH green tea").await;
        let turn = chat.rest().await;
        let found = turn.iter().filter(|event| event["type"] == "tool.completed").any(|call| call["ok"] == true && call.to_string().contains("https://tea.example/green"));
        assert!(found, "{turn:?}");
        let searches: Vec<_> = other.asked_of("/v1/messages").split_off(before).into_iter().filter(|asked| asked["search"].is_string()).collect();
        assert_eq!((searches.len(), &searches[0]["key"], &searches[0]["path"]), (1, &json!(THEIRS), &json!("/v1/messages")), "{searches:?}");
        assert!(app.service.asked().iter().all(|asked| asked["key"] != THEIRS), "DeepSeek gets nothing with their key");
    }
}

/// The new chat on this account is kept, asks to sign in, and goes on after.
async fn asks_to_sign_in(app: &DeepSeek, account: &str) {
    let start = app.start_command(json!({"profileId": account}));
    let (_, made) = app.ask(reqwest::Method::POST, "/api/workbench/command", Some(start)).await;
    let id = made["id"].as_str().unwrap_or_else(|| panic!("no chat was made: {made}")).to_string();
    let drawn = app.drawn(&id).await;
    let asks = drawn["items"].as_array().unwrap().iter().filter(|item| item["signal"]["kind"] == "authentication").count();
    assert_eq!(asks, 1, "one request to sign in: {drawn}");
    assert!(ran_as(app).is_empty(), "nothing ran as someone else");
    app.sign_in_with_key(account, SECOND).await;
    let mut chat = app.open(&id).await;
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    assert_eq!((chat.answers().await, ran_as(app)), (vec![HELLO.to_string()], vec![json!(SECOND)]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_on_a_signed_out_computer_asks_to_sign_in_and_goes_on() {
    let app = new_app().await;
    assert_eq!(app.standing("system").await["signedIn"], false);
    asks_to_sign_in(&app, "system").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signed_out_second_account_does_not_run_as_the_first() {
    let app = app().await;
    let second = app.new_account().await;
    asks_to_sign_in(&app, &second).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_removes_the_key_and_nothing_else() {
    let app = app_with(|root| {
        // The program keeps the sign-ins to MCP servers in the same file.
        let file = root.join("home/.dsh/.credentials.yaml");
        write(&file, &format!("version: 1\nrefs:\n  DEEPSEEK_API_KEY: {FIRST}\n  NOTES_TOKEN: kept-as-it-is\n"));
    }).await;
    let second = app.second_account(SECOND).await;
    app.command(json!({"type": "provider.logout", "provider": PROVIDER})).await;
    assert_eq!(app.standing("system").await["signedIn"], false);
    assert!(app.files_holding(FIRST).is_empty());
    assert!(std::fs::read_to_string(app.dsh().join(".credentials.yaml")).unwrap().contains("kept-as-it-is"));
    assert_eq!(app.standing(&second).await["signedIn"], true, "the other account stays signed in");
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_of_a_deepseek_account_ends_it_at_deepseek() {
    let app = app().await;
    let second = app.new_account().await;
    reqwest::get(app.begin_in_browser(&second).await).await.unwrap();
    app.step_at(&second, "signed-in").await;
    app.command(json!({"type": "provider.logout", "provider": PROVIDER, "profileId": second})).await;
    assert_eq!(app.standing(&second).await["signedIn"], false);
    assert!(app.files_holding(TOKEN).is_empty());
    eventually("the sign-in ended at DeepSeek", async || app.service.asked_of("/logout").iter().any(|asked| asked["key"] == TOKEN)).await;
    assert_eq!(app.standing("system").await["signedIn"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_an_account_removes_its_key() {
    let app = app().await;
    let second = app.second_account(SECOND).await;
    says_hello(&app, &second).await;
    app.command(json!({"type": "profile.delete", "provider": PROVIDER, "profileId": second})).await;
    assert!(app.files_holding(SECOND).is_empty());
    assert_eq!(app.standing("system").await["signedIn"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_chat_moves_to_the_second_account_and_remembers() {
    let app = app().await;
    let second = app.second_account(SECOND).await;
    let mut chat = app.chat().await;
    chat.send("SCENE-HELLO The word is marzipan").await;
    chat.rest().await;
    chat.command("session.profile", json!({"profileId": second})).await;
    chat.send("SCENE-RECALL").await;
    chat.rest().await;
    assert_eq!(chat.answers().await.last().unwrap(), "You said marzipan.");
    assert_eq!(ran_as(&app), [FIRST, SECOND]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_moves_here_from_another_provider_and_remembers() {
    let app = app().await;
    let mut chat = app.chat_with(json!({"provider": "codex", "permissionMode": "default"})).await;
    chat.send("The word is marzipan").await;
    chat.rest().await;
    chat.command("session.profile", json!({"provider": PROVIDER, "profileId": "system"})).await;
    chat.send("SCENE-RECALL").await;
    chat.rest().await;
    assert_eq!(chat.answers().await.last().unwrap(), "You said marzipan.");
    assert_eq!(app.saved(&chat.id).await["provider"], PROVIDER);
}


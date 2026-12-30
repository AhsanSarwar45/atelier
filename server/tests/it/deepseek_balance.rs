//! What is left on a DeepSeek account. DeepSeek is paid in advance, so there
//! is an amount of money and no limit that starts again.
use crate::agy_app::eventually;
use crate::deepseek_app::{app, new_app, DeepSeek};
use crate::deepseek_service::{FIRST, SECOND};
use serde_json::{json, Value};
use std::time::Duration;

/// How often DeepSeek was asked for the balance.
fn asked(app: &DeepSeek) -> usize {
    app.service.asked_of("/balance").len() + app.service.asked_of("/get_user_summary").len()
}

fn shows(usage: &Value, left: f64, currency: &str) {
    assert_eq!(usage["available"], true, "{usage}");
    assert_eq!(usage["balances"], json!([{"left": left, "currency": currency}]), "{usage}");
    assert_eq!(usage["windows"], json!([]), "it has no limit that starts again: {usage}");
}

#[tokio::test(flavor = "multi_thread")]
async fn each_account_shows_its_own_balance() {
    let app = app().await;
    let second = app.second_account(SECOND).await;
    shows(&app.usage("system").await, 12.5, "USD");
    shows(&app.usage(&second).await, 3.0, "USD");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_of_the_browser_shows_its_balance() {
    let app = app().await;
    let second = app.new_account().await;
    reqwest::get(app.begin_in_browser(&second).await).await.unwrap();
    app.step_at(&second, "signed-in").await;
    shows(&app.usage(&second).await, 7.25, "USD");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_balance_in_yuan_is_in_yuan() {
    let app = app().await;
    app.service.set_balance(FIRST, "80.00 CNY");
    shows(&app.usage("system").await, 80.0, "CNY");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_balance_is_zero() {
    let app = app().await;
    app.service.set_balance(FIRST, "0.00");
    shows(&app.usage("system").await, 0.0, "USD");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_balance_that_cannot_be_read_is_not_zero() {
    let app = app().await;
    app.service.revoke(FIRST);
    let usage = app.usage("system").await;
    assert_eq!(usage["available"], false, "{usage}");
    assert!(usage["balances"].as_array().is_none_or(Vec::is_empty), "{usage}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signed_out_account_asks_deepseek_nothing() {
    let app = new_app().await;
    assert_eq!(app.usage("system").await["available"], false);
    assert!(app.service.asked().is_empty(), "{:?}", app.service.asked());
}

/// The page asks for the usage again and again for as long as it is open.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_page_does_not_ask_deepseek_each_time() {
    let app = app().await;
    app.usage("system").await;
    let before = asked(&app);
    for _ in 0..5 {
        app.get("/api/workbench/usage?provider=deepseek&profile=system").await;
    }
    assert!(asked(&app) <= before + 1, "{} more", asked(&app) - before);
    app.service.set_balance(FIRST, "9.00");
    eventually("the new balance", async || app.usage("system").await["balances"][0]["left"] == 9.0).await;
}

/// The balance the page shows would otherwise stand above a message that says
/// it is empty.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_refused_for_an_empty_balance_updates_the_balance() {
    let app = app().await;
    shows(&app.usage("system").await, 12.5, "USD");
    let mut chat = app.chat().await;
    app.service.set_balance(FIRST, "0.00");
    let before = asked(&app);
    chat.send("SCENE-HELLO").await;
    chat.rest().await;
    // The reading before is still young enough to stand, so only the failure asks.
    tokio::time::timeout(Duration::from_secs(5), async {
        while app.get("/api/workbench/usage?provider=deepseek&profile=system").await["balances"][0]["left"] != 0.0 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }).await.expect("the new balance");
    assert_eq!(asked(&app), before + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_balance_comes_with_the_page_that_adds_to_it() {
    let app = app().await;
    let usage = app.usage("system").await;
    assert_eq!(usage["topUp"], "https://platform.deepseek.com/top_up", "{usage}");
}

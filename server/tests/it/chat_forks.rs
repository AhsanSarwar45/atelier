//! A chat forked into a new chat: from any message, while the source works or
//! not, and to any provider.
//!
//! The providers are the made-up ones of `made_up_provider.rs`. Neither offers
//! `session/fork` unless `mkup.forks` is there, so what a fork knows comes from
//! Atelier's own copy of the chat.
use crate::agy_app::{eventually, App, Chat};
use crate::made_up_provider::{app, log};
use serde_json::{json, Value};

const HELLO: &str = "Hello from Made Up.";

async fn chat(app: &App) -> Chat<'_> {
    app.chat_with(json!({"provider": "made-up", "permissionMode": "ask"})).await
}

/// A chat in which each of these was said and answered.
async fn chat_about<'a>(app: &'a App, messages: &[&str]) -> Chat<'a> {
    let mut chat = chat(app).await;
    for message in messages {
        chat.send(message).await;
        chat.rest().await;
    }
    chat
}

fn items(drawn: &Value) -> &Vec<Value> {
    drawn["items"].as_array().unwrap_or_else(|| panic!("no items in {drawn}"))
}

/// What was said in a chat, by either side, in order.
fn said(drawn: &Value) -> Vec<String> {
    items(drawn).iter().filter(|item| item["kind"] == "message").map(|item| item["text"].as_str().unwrap().trim().to_string()).collect()
}

/// The id of the message at this place in the chat, as its menu names it.
async fn message(app: &App, chat: &str, place: usize) -> String {
    let drawn = app.drawn(chat).await;
    let found = items(&drawn).iter().filter(|item| item["kind"] == "message").nth(place).unwrap_or_else(|| panic!("no message {place} in {drawn}"));
    found["id"].as_str().unwrap().to_string()
}

/// Forks the chat and returns the id of the new one.
async fn fork(app: &App, chat: &str, more: Value) -> String {
    let mut body = json!({"type": "session.fork", "sessionId": chat});
    body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let made = app.command(body).await;
    let id = made["id"].as_str().unwrap_or_else(|| panic!("no chat id in {made}")).to_string();
    assert_ne!(id, chat);
    id
}

/// Sends a message to a chat and returns the whole prompt its agent was given.
async fn told(app: &App, chat: &str, text: &str) -> Value {
    let mut chat = app.open(chat).await;
    chat.send(text).await;
    chat.rest().await;
    let prompt = log(app, "prompt").pop().unwrap();
    assert!(prompt["text"].as_str().unwrap().ends_with(text), "{prompt}");
    prompt
}

#[tokio::test(flavor = "multi_thread")]
async fn from_a_reply_it_holds_the_chat_up_to_that_reply() {
    let app = app().await;
    let source = chat_about(&app, &["Remember the blue door", "Paint the gate", "Lock the shed"]).await;
    let reply = message(&app, &source.id, 1).await;
    let made = fork(&app, &source.id, json!({"at": reply})).await;
    assert_eq!(said(&app.drawn(&made).await), ["Remember the blue door", HELLO]);

    let prompt = told(&app, &made, "Go on").await["text"].as_str().unwrap().to_string();
    assert!(prompt.contains("Remember the blue door"), "{prompt}");
    assert!(!prompt.contains("Paint the gate") && !prompt.contains("Lock the shed"), "it was told what came later: {prompt}");
    let again = told(&app, &made, "And on").await["text"].as_str().unwrap().to_string();
    assert!(!again.contains("blue door"), "it was told twice: {again}");
    assert_eq!(said(&app.drawn(&source.id).await).len(), 6, "the source changed");
}

/// The message itself is left out: it is what the user writes anew.
#[tokio::test(flavor = "multi_thread")]
async fn from_a_message_of_the_user_it_holds_what_came_before() {
    let app = app().await;
    let source = chat_about(&app, &["Remember the blue door", "Paint the gate"]).await;
    let second = message(&app, &source.id, 2).await;
    let made = fork(&app, &source.id, json!({"at": second})).await;
    assert_eq!(said(&app.drawn(&made).await), ["Remember the blue door", HELLO]);
    let prompt = told(&app, &made, "Paint the fence").await;
    assert!(!prompt["text"].as_str().unwrap().contains("Paint the gate"), "{prompt}");
}

#[tokio::test(flavor = "multi_thread")]
async fn from_the_first_message_it_starts_empty() {
    let app = app().await;
    let source = chat_about(&app, &["Remember the blue door"]).await;
    let first = message(&app, &source.id, 0).await;
    let made = fork(&app, &source.id, json!({"at": first})).await;
    assert!(said(&app.drawn(&made).await).is_empty());
    let prompt = told(&app, &made, "Start over").await;
    assert!(!prompt["text"].as_str().unwrap().contains("blue door"), "{prompt}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_working_chat_is_forked_and_goes_on_working() {
    let app = app().await;
    let mut source = chat_about(&app, &["Remember the blue door"]).await;
    source.send("WAIT").await;
    source.answering().await;
    source.command("prompt.queue", json!({"text": "Next thing"})).await;
    assert_eq!(app.drawn(&source.id).await["queued"].as_array().unwrap().len(), 1);

    let earlier = message(&app, &source.id, 1).await;
    let from_earlier = fork(&app, &source.id, json!({"at": earlier})).await;
    let from_now = fork(&app, &source.id, json!({})).await;
    assert!(log(&app, "cancel").is_empty(), "the source was interrupted");
    assert_eq!(said(&app.drawn(&from_earlier).await), ["Remember the blue door", HELLO]);
    let drawn = app.drawn(&from_now).await;
    assert_eq!(said(&drawn), ["Remember the blue door", HELLO, "WAIT", "Waiting."]);
    assert_eq!(drawn["queued"], json!([]), "the source's queued message came along");
    assert!(items(&drawn).iter().all(|item| item["done"] != false), "a reply nobody is writing: {drawn}");

    let prompt = told(&app, &from_now, "Go on").await;
    assert!(prompt["text"].as_str().unwrap().contains("blue door"), "{prompt}");
    assert!(log(&app, "cancel").is_empty(), "the source was interrupted");
    // The source is still in its turn: its agent reads this as a second prompt.
    source.send("Hello").await;
    eventually("the source's own message", async || log(&app, "prompt").iter().any(|prompt| prompt["text"] == "Hello" && prompt["steers"] == true)).await;
}

/// A tool call that waits for the user belongs to the source.
#[tokio::test(flavor = "multi_thread")]
async fn a_tool_call_that_is_running_is_stopped_in_the_fork_only() {
    let app = app().await;
    let mut source = chat(&app).await;
    source.send("GRIND").await;
    let asked = source.event("ask.permission").await;
    let made = fork(&app, &source.id, json!({})).await;
    let drawn = app.drawn(&made).await;
    let call = items(&drawn).iter().find(|item| item["kind"] == "tool").unwrap_or_else(|| panic!("no tool call in {drawn}"));
    assert!(!["pending", "running"].contains(&call["status"].as_str().unwrap()), "{call}");
    assert!(!items(&drawn).iter().any(|item| item["kind"] == "ask"), "the fork asks for the source's permission: {drawn}");
    source.answer(&asked, "allow_once").await;
    source.rest().await;
    assert_eq!(source.answers().await, ["Ground."]);
}

#[tokio::test(flavor = "multi_thread")]
async fn it_goes_on_with_another_provider() {
    let app = app().await;
    let source = chat_about(&app, &["Remember the blue door", "Paint the gate"]).await;
    let reply = message(&app, &source.id, 1).await;
    let made = fork(&app, &source.id, json!({"at": reply, "provider": "bare"})).await;
    let row = app.saved(&made).await;
    assert_eq!((row["provider"].as_str(), row["permissionMode"].as_str()), (Some("bare"), Some("ask")), "{row}");
    assert_eq!(said(&app.drawn(&made).await), ["Remember the blue door", HELLO]);
    let prompt = told(&app, &made, "Go on").await;
    let text = prompt["text"].as_str().unwrap();
    assert!(text.contains("blue door") && !text.contains("Paint the gate"), "{prompt}");
    assert_eq!(app.saved(&source.id).await["provider"], "made-up");
}

/// The next agent reads what was done, not only what was said.
#[tokio::test(flavor = "multi_thread")]
async fn its_agent_is_told_of_the_tool_calls() {
    let app = app().await;
    let mut source = chat(&app).await;
    source.send("GRIND").await;
    source.permit("allow_once").await;
    source.rest().await;
    let made = fork(&app, &source.id, json!({"provider": "bare"})).await;
    let prompt = told(&app, &made, "Go on").await;
    let text = prompt["text"].as_str().unwrap();
    assert!(text.contains("Grind the coffee") && text.contains("beans"), "{prompt}");
}

/// The provider's own fork keeps everything its agent knew, so the whole of a
/// chat at rest goes that way. An earlier point does not: `session/fork` has no
/// field for one.
#[tokio::test(flavor = "multi_thread")]
async fn the_whole_of_a_chat_at_rest_is_forked_by_its_provider() {
    let app = app().await;
    std::fs::write(app.root.join("mkup.forks"), "works").unwrap();
    let source = chat_about(&app, &["Remember the blue door", "Paint the gate"]).await;
    let last = message(&app, &source.id, 3).await;
    let made = fork(&app, &source.id, json!({"at": last})).await;
    let prompt = told(&app, &made, "Go on").await;
    assert!(prompt["session"].as_str().unwrap().starts_with("fork-of-"), "{prompt}");
    assert!(!prompt["text"].as_str().unwrap().contains("blue door"), "it was told what it knows: {prompt}");

    let earlier = message(&app, &source.id, 1).await;
    let made = fork(&app, &source.id, json!({"at": earlier})).await;
    let prompt = told(&app, &made, "Go on").await;
    assert!(!prompt["session"].as_str().unwrap().starts_with("fork-of-"), "it knows what came later: {prompt}");
    assert!(prompt["text"].as_str().unwrap().contains("blue door"), "{prompt}");
    assert_eq!(log(&app, "session/fork").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_provider_that_fails_to_fork_is_told_instead() {
    let app = app().await;
    std::fs::write(app.root.join("mkup.forks"), "fails").unwrap();
    let source = chat_about(&app, &["Remember the blue door"]).await;
    let made = fork(&app, &source.id, json!({})).await;
    assert_eq!(log(&app, "session/fork").len(), 1);
    let prompt = told(&app, &made, "Go on").await;
    assert!(prompt["text"].as_str().unwrap().contains("blue door"), "{prompt}");
}

#[tokio::test(flavor = "multi_thread")]
async fn it_outlives_its_source_and_can_be_forked_itself() {
    let app = app().await;
    let source = chat_about(&app, &["Remember the blue door"]).await;
    let first = fork(&app, &source.id, json!({})).await;
    source.command("session.close", json!({})).await;
    source.command("session.delete", json!({})).await;
    // Nothing was sent to the first fork, so no provider knows it.
    let second = fork(&app, &first, json!({})).await;
    for made in [first, second] {
        assert_eq!(said(&app.drawn(&made).await), ["Remember the blue door", HELLO]);
        let prompt = told(&app, &made, "Go on").await;
        assert!(prompt["text"].as_str().unwrap().contains("blue door"), "{prompt}");
    }
}

/// A long chat is cut in the middle. The first request and the latest messages
/// stay, and the rest can be read from the fork's own copy.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_chat_is_shortened_for_its_agent() {
    let app = app().await;
    let long = format!("Read this. {}", "coffee ".repeat(40_000));
    let source = chat_about(&app, &["Remember the blue door", &long, "Paint the gate"]).await;
    let made = fork(&app, &source.id, json!({"provider": "bare"})).await;
    let prompt = told(&app, &made, "Go on").await;
    let text = prompt["text"].as_str().unwrap();
    assert!(text.len() < 150_000, "{} bytes", text.len());
    assert!(text.contains("blue door") && text.contains("Paint the gate"), "the ends are not there");
    assert!(text.contains(&format!("atelier tool chat read {made}")), "it is not told where the rest is");
}

/// Nothing is left behind by a fork that is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_or_provider_that_is_not_there_is_refused() {
    let app = app().await;
    let source = chat_about(&app, &["Remember the blue door"]).await;
    let chats = async || app.get("/api/workbench/sessions").await.as_array().unwrap().len();
    let before = chats().await;
    let ask = |more: Value| {
        let mut body = json!({"type": "session.fork", "sessionId": source.id});
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        body
    };
    let refused = app.refusal(ask(json!({"at": "no-such-message"}))).await;
    assert!(refused.contains("message"), "{refused}");
    let refused = app.refusal(ask(json!({"provider": "nobody"}))).await;
    assert!(refused.contains("nobody"), "{refused}");
    assert_eq!(chats().await, before);
}

//! One small task on the real DeepSeek, with the user's own key. Everything
//! else about DeepSeek is tested with a stand-in for its servers.
//!
//! `cargo test --test it deepseek_live -- --ignored`, with an API key in
//! `~/.config/deepseek-key`. It costs less than a cent.
use crate::agy_app::text;
use crate::deepseek_app::{app_in, atelier};
use serde_json::json;
use std::path::PathBuf;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a DeepSeek API key and costs money"]
async fn every_model_of_the_real_deepseek_does_a_small_task() {
    let app = app_in(atelier(), |_, program| {
        program.env_remove("ATELIER_DEEPSEEK_SERVER");
    }).await;
    let file = PathBuf::from(std::env::var_os("HOME").unwrap()).join(".config/deepseek-key");
    let key = std::fs::read_to_string(&file).unwrap_or_else(|why| panic!("{}: {why}", file.display()));
    app.sign_in_with_key("system", key.trim()).await;
    let left = app.usage("system").await["balances"][0]["left"].as_f64().expect("the balance");
    assert!(left > 0.0, "the account has a balance to spend");
    let offered = app.command(json!({"type": "provider.models", "provider": "deepseek", "profileId": null})).await["models"].clone();
    for model in offered.as_array().unwrap() {
        let mut chat = app.chat_with(json!({"model": model["value"], "effort": "low"})).await;
        chat.send("Write the word hi to the file hello.txt, then run `cat hello.txt`, then answer with the one word: done").await;
        let turn = chat.rest().await;
        assert!(text(&turn).to_lowercase().contains("done"), "{model}: {}", text(&turn));
        let made = app.work().join("hello.txt");
        assert_eq!(std::fs::read_to_string(&made).unwrap().trim(), "hi", "{model}");
        std::fs::remove_file(made).unwrap();
    }
}

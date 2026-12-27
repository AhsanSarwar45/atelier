//! Who makes the models. A maker is not a provider: a local model can be made
//! by the same company that runs one, and one provider can offer the models of
//! several makers. The screens draw a maker's icon beside a model and write
//! its ids as names from what is said here.

use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Serialize)]
pub struct Maker {
    pub id: &'static str,
    pub name: &'static str,
    /// The text of an `svg` in one colour.
    pub icon: &'static str,
    /// The words a model id of this maker starts with.
    pub starts: Vec<&'static str>,
    /// How its ids are written as names. Without it a model keeps the name its
    /// provider gives it.
    pub naming: Option<Naming>,
}

#[derive(Debug, Serialize)]
pub struct Naming {
    /// The first word of an id, when it says who made the model and not which
    /// one it is.
    pub drop: Option<&'static str>,
    /// Words that are not written as an ordinary word.
    pub words: BTreeMap<&'static str, &'static str>,
    /// Words that say which kind of model it is, the most telling first.
    pub kinds: Vec<&'static str>,
}

/// The marks of DeepSeek, Google and Qwen are the CC0 artwork of Simple Icons.
pub fn all() -> Vec<Maker> {
    vec![
        Maker {
            id: "anthropic",
            name: "Anthropic",
            icon: include_str!("anthropic.svg"),
            starts: vec!["claude", "opus", "sonnet", "haiku", "fable"],
            naming: Some(Naming { drop: Some("claude"), words: BTreeMap::new(), kinds: vec!["opus", "sonnet", "haiku", "fable"] }),
        },
        Maker {
            id: "openai",
            name: "OpenAI",
            icon: include_str!("openai.svg"),
            starts: vec!["gpt", "chatgpt", "codex", "o1", "o3", "o4"],
            naming: Some(Naming { drop: None, words: BTreeMap::from([("gpt", "GPT")]), kinds: vec!["codex", "gpt"] }),
        },
        Maker {
            id: "google",
            name: "Google",
            icon: include_str!("google.svg"),
            starts: vec!["gemini", "gemma"],
            naming: Some(Naming { drop: None, words: BTreeMap::from([("gemini", "Gemini")]), kinds: vec![] }),
        },
        Maker { id: "qwen", name: "Qwen", icon: include_str!("qwen.svg"), starts: vec!["qwen", "qwq"], naming: None },
        Maker { id: "deepseek", name: "DeepSeek", icon: include_str!("deepseek.svg"), starts: vec!["deepseek"], naming: None },
    ]
}

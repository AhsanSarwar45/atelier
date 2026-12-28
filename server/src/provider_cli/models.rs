//! The models of a provider's chats: which one a chat starts on, how its
//! agent's list is shown, and how the agent is told to use another.

use std::path::Path;

use serde_json::Value;

pub trait Models: Send + Sync {
    /// Whether a chat has to have a model before its agent can start. The
    /// provider then says which ones it serves without a chat
    /// ([`Availability::models`](super::Availability::models)).
    fn one_to_start(&self) -> bool;
    /// The word its agent's menus have for "whatever the provider recommends",
    /// or `None` where every choice names one thing. A new chat on it names no
    /// model. A chat whose agent says it is on that row is kept on the word,
    /// never on the model it stands for that day.
    fn recommended(&self) -> Option<&'static str>;
    /// The options an agent offered, with its models as Atelier shows and
    /// stores them, in a chat on `model` in this account's folder.
    fn shown(&self, account: &Path, options: &Value, model: Option<&str>) -> Value;
    /// What a chat on `from` tells its agent so that `to` answers, or why it
    /// cannot.
    fn switch(&self, account: &Path, from: Option<&str>, to: &str) -> Result<Switch, String>;
}

#[derive(Debug, PartialEq, Eq)]
pub struct Switch {
    /// Another option that has to be set first: its id and its value.
    pub first: Option<(&'static str, &'static str)>,
    /// The model, as the agent calls it.
    pub model: String,
}

/// An agent whose list is shown as it is.
pub struct AsOffered {
    pub recommended: Option<&'static str>,
}

impl Models for AsOffered {
    fn one_to_start(&self) -> bool {
        false
    }

    fn recommended(&self) -> Option<&'static str> {
        self.recommended
    }

    fn shown(&self, _: &Path, options: &Value, _: Option<&str>) -> Value {
        options.clone()
    }

    fn switch(&self, _: &Path, _: Option<&str>, to: &str) -> Result<Switch, String> {
        Ok(Switch { first: None, model: to.into() })
    }
}

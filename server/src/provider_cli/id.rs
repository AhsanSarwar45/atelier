//! The id of a provider, as chats and settings store it.

use std::fmt;

use serde::{Deserialize, Serialize};

/// An id read from a row, a setting or a request. It may name a provider this
/// version does not have. It cannot be compared with text: what differs
/// between providers is asked of [`super::find`]'s answer.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProviderId(String);

impl ProviderId {
    /// The one place that turns text into an id.
    pub fn stored(text: impl Into<String>) -> Self {
        Self(text.into())
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, to: &mut fmt::Formatter) -> fmt::Result {
        to.write_str(&self.0)
    }
}

/// No adapter has this id.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("Unknown provider: {0}.")]
pub struct UnknownProvider(pub ProviderId);

impl From<UnknownProvider> for String {
    fn from(unknown: UnknownProvider) -> Self {
        unknown.to_string()
    }
}

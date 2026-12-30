//! The models of DeepSeek, which its server lists for the account.

use crate::provider_cli::models::AsOffered;

/// A new chat starts on the first of the list. `models.mjs` puts the same one
/// first.
pub static MODELS: AsOffered = AsOffered { recommended: None };

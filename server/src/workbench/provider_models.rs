//! The models and efforts a provider account offers, for the settings that
//! choose a default before any chat runs: the default model, the review
//! model, and the models for commit messages and search.
//!
//! They come from the provider's CLI, as a chat's model picker does. The app
//! keeps no list of its own: a typed-in list went stale with every release
//! and offered models the CLI had retired while missing new ones.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde_json::{json, Value};
use tokio::sync::Mutex;

use super::actor::ChatDb;
use super::store::Session;
use crate::provider_cli::ProviderId;

/// Answers already asked of a CLI build, by provider, account, folder and
/// model. A different build is a different key, so an update asks again.
static ASKED: LazyLock<Mutex<HashMap<String, Value>>> = LazyLock::new(Default::default);

/// The account's models and efforts, as `{"models": [...], "efforts": [...]}`.
///
/// What a chat on this account told the app is used while it came from the
/// installed CLI build. Otherwise the CLI is asked, the way a stopped chat
/// asks, and the answer is kept for that build. When asking fails, an older
/// list is still better than none. Empty lists when nothing is known, with a
/// `reason` when the CLI is still to be downloaded.
///
/// The efforts are those of `model`, or of the model the account starts on.
pub async fn lists(database: &ChatDb, provider: &str, profile: &str, project_path: &str, model: Option<&str>) -> Value {
    let mut lists = told(database, provider, profile, project_path).await;
    if let Some(model) = model.and_then(|model| super::model_rows::chosen(provider, model)) {
        if let Some(efforts) = efforts_of(provider, profile, project_path, model).await {
            lists["efforts"] = efforts;
        }
    }
    // The account's settings may have changed since the list was told.
    let account = super::profiles::ambient().map(|profiles| profiles.chat_dir(provider, Some(profile).filter(|id| !id.is_empty())));
    let cli = crate::provider_cli::find(&ProviderId::stored(provider));
    if let (Ok(cli), Some(account), Some(models)) = (cli, account, lists["models"].as_array_mut()) {
        models.retain(|row| row["value"].as_str().is_none_or(|model| cli.models().switch(&account, None, model).is_ok()));
    }
    lists
}

/// The efforts of one model, which is not the same list for every model. None
/// when the CLI cannot be asked.
pub async fn efforts_of(provider: &str, profile: &str, project_path: &str, model: &str) -> Option<Value> {
    let build = super::provider_build::current(provider)?;
    Some(asked(provider, profile, project_path, &build, Some(model)).await?["efforts"].take())
}

/// The CLI's answer, asked for once.
async fn asked(provider: &str, profile: &str, project_path: &str, build: &str, model: Option<&str>) -> Option<Value> {
    let key = [provider, profile, project_path, build, model.unwrap_or_default()].join("\u{0}");
    let mut asked = ASKED.lock().await;
    if let Some(lists) = asked.get(&key) {
        return Some(lists.clone());
    }
    let lists = ask(provider, profile, project_path, model).await?;
    asked.insert(key, lists.clone());
    Some(lists)
}

async fn told(database: &ChatDb, provider: &str, profile: &str, project_path: &str) -> Value {
    let build = super::provider_build::current(provider);
    let kept = database
        .account_lists(provider.to_string(), profile.to_string(), project_path.to_string())
        .await
        .ok()
        .flatten();
    if let Some((lists, told_by)) = &kept {
        if build.is_some() && told_by == &build && says_models(lists) {
            return lists.clone();
        }
    }
    if let Some(build) = &build {
        if let Some(lists) = asked(provider, profile, project_path, build, None).await {
            return lists;
        }
    }
    kept.map(|(lists, _)| lists).unwrap_or_else(|| {
        let mut none = json!({"models": [], "efforts": []});
        if let Some(why) = crate::provider_cli::find(&ProviderId::stored(provider)).ok().and_then(crate::provider_cli::not_downloaded) {
            none["reason"] = json!(why);
        }
        none
    })
}

fn says_models(lists: &Value) -> bool {
    lists["models"].as_array().is_some_and(|models| !models.is_empty())
}

/// Ask the CLI in the project's folder, or in the app's empty account folder
/// for an account-wide setting, so a project's own settings are honoured.
async fn ask(provider: &str, profile: &str, project_path: &str, model: Option<&str>) -> Option<Value> {
    let folder = if project_path.is_empty() {
        super::profiles::account_folder().display().to_string()
    } else {
        project_path.to_string()
    };
    let now = chrono::Utc::now().to_rfc3339();
    let cli = crate::provider_cli::find(&ProviderId::stored(provider)).ok()?;
    let session = Session {
        id: format!("settings-{provider}"),
        provider: provider.to_string(),
        external_id: None,
        project_id: String::new(),
        project_path: folder.clone(),
        cwd: folder,
        model: model.map(str::to_string),
        permission_mode: cli.modes().start.into(),
        effort: None,
        collaboration_mode: None,
        profile: (!profile.is_empty()).then(|| profile.to_string()),
        title: None,
        state: "dormant".into(),
        origin: "app".into(),
        created_at: now.clone(),
        last_active_at: now,
        last_spoke_at: None,
        begun_by: None,
        named_by_owner: false,
        auto_approve: false,
        parent_session_id: None,
        workers: None,
    };
    match super::acp::client::ask_provider_catalogue(&session, model).await {
        Ok((menu, _)) => {
            let lists = json!({"models": menu["models"].clone(), "efforts": menu["efforts"].clone()});
            says_models(&lists).then_some(lists)
        }
        Err(error) => {
            tracing::warn!(provider, profile, %error, "could not ask the provider for its models");
            None
        }
    }
}

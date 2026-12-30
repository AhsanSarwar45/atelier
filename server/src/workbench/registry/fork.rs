//! Forking a chat into a new chat (`session.fork`).

use std::time::Duration;

use serde_json::Value;

use super::WorkbenchRegistry;
use crate::provider_cli::{self, ProviderId};
use crate::workbench::protocol::Command;
use crate::workbench::store::Session;

/// What the title of a fork starts with: a list cuts off the end of a long one.
const FORKED: &str = "Fork: ";
/// A provider that takes longer to fork is not waited for.
const PROVIDER_FORKS_WITHIN: Duration = Duration::from_secs(60);

impl WorkbenchRegistry {
    /// Fork a chat after a message, or at its end, into a new chat with the
    /// same provider or another. The source is only read: it may be working,
    /// and goes on.
    ///
    /// The new chat gets its own copy of the transcript up to that point, and
    /// its agent reads that past with the first message. Where the provider can
    /// fork the conversation itself and the whole of it is wanted, its agent
    /// keeps everything it knew instead.
    pub(super) async fn fork(&self, command: &Command) -> Result<Value, String> {
        let source_id = Self::field(command, "sessionId")?.to_string();
        let field = |name: &str| command.fields.get(name).and_then(Value::as_str).filter(|value| !value.is_empty());
        let at = field("at").map(str::to_string);
        let (id, message) = (source_id.clone(), at.clone());
        let found = self
            .database
            .write_tasks(move |store| -> rusqlite::Result<_> {
                let Some(source) = store.get_session(&id)? else { return Ok(None) };
                let told = store.saved_account_handoff(&id)?.is_none();
                Ok(Some((source, store.fork_point(&id, message.as_deref())?, told)))
            })
            .await?
            .map_err(|error| error.to_string())?;
        let (source, point, told) = found.ok_or_else(|| format!("no session {source_id}"))?;
        let point = point.ok_or_else(|| {
            format!("Couldn't fork the chat: message \"{}\" is not in it.", at.as_deref().unwrap_or_default())
        })?;

        let mut fork = self.forked(&source, field("provider"), field("profileId"))?;
        if point.empty {
            // Nothing in it is about what the source was named for.
            fork.title = None;
        }
        // `session/fork` has no field for an earlier message, and a provider
        // that has not been told the past yet does not have it to fork.
        let whole = point.at_end
            && !point.empty
            && told
            && source.external_id.is_some()
            && !Self::working(&source.state)
            && (&fork.provider, &fork.profile) == (&source.provider, &source.profile);
        if whole {
            fork.external_id = self.fork_at_provider(&source).await;
        }

        let (from, mut to) = (source.clone(), fork.clone());
        let made = self
            .database
            .write_tasks(move |store| -> rusqlite::Result<_> {
                // The provider forked what the chat was when it was asked. If
                // the chat has gone on since, its conversation may hold more.
                let same = store.get_session(&from.id)?.is_some_and(|now| {
                    !Self::working(&now.state) && now.external_id == from.external_id
                }) && store.fork_point_at(&from.id, point.position)?.at_end;
                if !same {
                    to.external_id = None;
                }
                store.fork_session(&from, &to, point)?;
                // A fork starts with a copy of its source's topics.
                if let Err(error) = super::super::ledger::copy_topics(store.connection(), &from.id, &to.id) {
                    tracing::warn!(chat = to.id, %error, "a fork could not be given its source's topics");
                }
                Ok(to)
            })
            .await?
            .map_err(|error| format!("Couldn't fork the chat: {error}"))?;
        if fork.external_id.is_some() && made.external_id.is_none() {
            // Nothing uses the provider's fork now.
            if let Err(error) = super::super::maintenance::delete(self, &fork).await {
                tracing::warn!(chat = made.id, %error, "an unused fork is still at its provider");
            }
        }
        super::super::provider::append_started(&self.database, &made, false).await?;
        serde_json::to_value(made).map_err(|error| error.to_string())
    }

    /// The new chat a fork of `source` becomes, before it has a transcript.
    fn forked(
        &self,
        source: &Session,
        provider: Option<&str>,
        profile: Option<&str>,
    ) -> Result<Session, String> {
        let provider = provider.unwrap_or(&source.provider);
        let cli = provider_cli::find(&ProviderId::stored(provider))?;
        let moving = provider != source.provider;
        let mut fork = source.clone();
        if let Some(profile) = profile {
            let known = self
                .profiles
                .list(provider)
                .into_iter()
                .find(|known| known.id == profile)
                .ok_or_else(|| format!("There is no {} account \"{profile}\".", cli.about().name))?;
            fork.profile = (!known.system).then_some(known.id);
        } else if moving {
            fork.profile = None;
        }
        if moving {
            let starting = self.starting_with(source, provider, fork.profile.as_deref())?;
            fork.provider = starting.provider;
            fork.model = starting.model;
            fork.permission_mode = starting.permission_mode;
            fork.effort = starting.effort;
            fork.collaboration_mode = None;
        }
        let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        fork.id = uuid::Uuid::new_v4().to_string();
        fork.external_id = None;
        fork.title = source.title.as_ref().map(|title| match title.starts_with(FORKED) {
            true => title.clone(),
            false => format!("{FORKED}{title}"),
        });
        fork.state = "dormant".into();
        fork.origin = "atelier".into();
        fork.begun_by = Some("person".into());
        fork.parent_session_id = None;
        fork.created_at = at.clone();
        fork.last_active_at = at;
        fork.last_spoke_at = None;
        Ok(fork)
    }

    /// The conversation the provider forked from `source`'s, None when it
    /// cannot: the fork's agent is then told the past instead.
    async fn fork_at_provider(&self, source: &Session) -> Option<String> {
        let answer = tokio::time::timeout(PROVIDER_FORKS_WITHIN, super::super::acp::client::fork_session(&self.database, source)).await;
        let error = match answer {
            Ok(Ok(response)) => match response["sessionId"].as_str().filter(|id| !id.is_empty()) {
                Some(id) => return Some(id.to_string()),
                None => "ACP session/fork returned no session id".to_string(),
            },
            Ok(Err(error)) => error,
            Err(_) => "ACP session/fork timed out".to_string(),
        };
        tracing::info!(chat = source.id, provider = source.provider, %error, "forked from the transcript, not by the provider");
        None
    }
}

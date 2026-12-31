//! The open chats follow the connectors, and a chat whose agent waits for one
//! is told when it is there (`crate::connectors::waiting`).

use std::time::Duration;

use futures::StreamExt;
use serde_json::Value;

use super::tell::{self, When};
use super::WorkbenchState;
use crate::connectors::waiting::{self, Here};
use crate::connectors::store;
use crate::workbench::protocol::{Command, CommandKind};

/// Changes that come this close together are followed at once.
const TOGETHER: Duration = Duration::from_millis(300);
/// How many agents start again at a time. A change can be for every open chat.
const AT_A_TIME: usize = 2;

/// Bring the open chats onto what they get now, whenever that changes. What
/// was taken away is refused at once (`crate::connectors::gateway`).
pub(super) fn watch(state: WorkbenchState) {
    let mut changes = store::changes().subscribe();
    tokio::spawn(async move {
        while changes.changed().await.is_ok() {
            tokio::time::sleep(TOGETHER).await;
            let change = *changes.borrow_and_update();
            changed(&state, "connectors", "*").await;
            if let Err(error) = follow(&state).await {
                tracing::warn!(%error, "The open chats could not follow a change of the connectors");
            }
            store::followed(change);
        }
    });
}

/// Every window that shows it reads it again.
async fn changed(state: &WorkbenchState, kind: &'static str, key: &str) {
    if let Err(error) = state.database().record_change(kind, key.into(), None).await {
        tracing::warn!(kind, %error, "Could not record a change for the open windows");
    }
}

async fn follow(state: &WorkbenchState) -> Result<(), String> {
    let waiting = waiting::sessions();
    let mut behind = state.registry.behind_connectors().await?;
    for chat in waiting.iter().filter(|chat| !behind.contains(chat)) {
        tell(state, chat).await;
    }
    // The user looks at the chat that waits.
    behind.sort_by_key(|chat| !waiting.contains(chat));
    let reconnect = |chat: String| async move {
        state.registry.reconnect(&chat).await;
        tell(state, &chat).await;
    };
    futures::stream::iter(behind).for_each_concurrent(AT_A_TIME, reconnect).await;
    Ok(())
}

/// Tell a chat what it waited for and has now. One that is in a turn reads it
/// after the turn, when it has the tools.
async fn tell(state: &WorkbenchState, chat: &str) {
    let arrived = state.registry.arrived(chat).await.unwrap_or_else(|error| {
        tracing::warn!(%chat, %error, "Could not see what a chat waits for");
        Vec::new()
    });
    for here in arrived {
        let text = format!("{} is ready. You have its tools in this chat as `{}`. Carry on with what you needed it for.", here.title, here.name);
        let from = tell::from("connector", format!("{} is ready", here.title));
        tell::tell_chat(state, chat, text, from, When::TurnEnd).await;
    }
}

/// The user wrote something else in a chat, or stopped it: it waits no more.
pub(super) fn before(command: &Command) {
    if !matches!(command.kind, CommandKind::PromptSend | CommandKind::PromptPush | CommandKind::PromptQueue | CommandKind::SessionStop | CommandKind::SessionDelete) {
        return;
    }
    if let Some(chat) = command.fields.get("sessionId").and_then(Value::as_str) {
        waiting::stop(chat);
    }
}

/// The user installed or removed a plugin, or turned one on or off. A chat
/// that waits for one is told once it is on.
pub(super) async fn after(state: &WorkbenchState, command: &Command, reply: &Value) {
    if !matches!(
        command.kind,
        CommandKind::PluginSetEnabled | CommandKind::PluginInstall | CommandKind::PluginInstallFromCatalogue | CommandKind::PluginUninstall
    ) {
        return;
    }
    let field = |name: &str| command.fields.get(name).and_then(Value::as_str);
    let Some(provider) = field("provider") else { return };
    changed(state, "plugins", provider).await;

    let text = |plugin: &Value, field: &str| plugin[field].as_str().unwrap_or_default().to_string();
    let plugins = reply["kinds"].as_array().into_iter().flatten().filter(|kind| kind["kind"] == "plugins");
    let on = plugins.flat_map(|kind| kind["items"].as_array().into_iter().flatten()).filter(|plugin| plugin["enabled"] != false);
    let on: Vec<Here> = on.map(|plugin| Here { title: text(plugin, "name"), name: text(plugin, "id") }).collect();
    let chats = state.registry.waiting_in(field("projectPath")).await;
    for (chat, plugin) in waiting::plugins_on(provider, field("profileId"), &on, &chats) {
        let text = format!("The plugin {} is on, and this chat has it. Carry on with what you needed it for.", plugin.name);
        tell::tell_chat(state, &chat, text, tell::from("connector", format!("{} is on", plugin.title)), When::TurnEnd).await;
    }
}

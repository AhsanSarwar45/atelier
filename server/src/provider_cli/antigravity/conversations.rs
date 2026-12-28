//! Deletes conversations. The agent has no request for it, so the `agy`
//! command does it. That command needs no login.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use uuid::Uuid;

use super::run;
use crate::provider_cli::{plain, Account};

const WITHIN: Duration = Duration::from_secs(30);

/// Where a conversation keeps its record, plans and other files.
pub fn brain(folder: &Path, conversation: &str) -> PathBuf {
    folder.join("antigravity-cli/brain").join(conversation)
}

/// Delete a conversation and those of its subagents. `folder` is the one of
/// `account`.
pub async fn delete(account: &Account, folder: &Path, conversation: &str) -> Result<(), String> {
    if !is_id(conversation) {
        return Err(format!("{conversation} is not the id of an Antigravity conversation."));
    }
    let all = with_subagents(folder, conversation);
    let ready = run(&["conversations", "clean", "--yes", conversation])?.unconfirmed(account)?;
    let ended = plain::output(&ready, &crate::workbench::profiles::account_folder(), WITHIN).await?;
    let said = [&ended.stdout[..], &ended.stderr].map(String::from_utf8_lossy).concat();
    // It leaves out an open one and still succeeds.
    if said.contains("active conversation") {
        return Err("The chat is open in another terminal. Close it there first.".into());
    }
    if !ended.status.success() && !said.contains("not found") {
        return Err(plain::failure(&ready, &ended));
    }
    // It leaves these.
    for conversation in all {
        match std::fs::remove_dir_all(brain(folder, &conversation)) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(format!("The files of the chat could not be deleted: {error}")),
            _ => {}
        }
    }
    Ok(())
}

pub fn is_id(conversation: &str) -> bool {
    Uuid::parse_str(conversation).is_ok()
}

/// The subagents a conversation started, by the id of the conversation each
/// one has, with what is kept about it.
fn subagents(folder: &Path, conversation: &str) -> Vec<(String, Value)> {
    let kept = brain(folder, conversation).join(".system_generated/subagents");
    std::fs::read_dir(kept)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|file| {
            let about: Value = serde_json::from_slice(&std::fs::read(file.path()).ok()?).ok()?;
            let id = about["conversationId"].as_str().filter(|id| is_id(id))?.to_string();
            Some((id, about))
        })
        .collect()
}

/// A conversation and those of its subagents, and of theirs.
pub fn with_subagents(folder: &Path, conversation: &str) -> BTreeSet<String> {
    let (mut all, mut next) = (BTreeSet::new(), vec![conversation.to_string()]);
    while let Some(conversation) = next.pop() {
        if all.insert(conversation.clone()) {
            next.extend(subagents(folder, &conversation).into_iter().map(|(id, _)| id));
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn subagents_of_subagents_are_part_of_a_conversation() {
        let account = tempfile::tempdir().unwrap();
        let [chat, first, second] = [1, 2, 3].map(|at| Uuid::from_u128(at).to_string());
        for (parent, child) in [(&chat, &first), (&first, &second), (&second, &chat)] {
            let kept = brain(account.path(), parent).join(".system_generated/subagents");
            std::fs::create_dir_all(&kept).unwrap();
            std::fs::write(kept.join(format!("{child}.json")), json!({"conversationId": child}).to_string()).unwrap();
        }
        let kept = brain(account.path(), &chat).join(".system_generated/subagents");
        std::fs::write(kept.join("other.json"), json!({"conversationId": "../../.."}).to_string()).unwrap();
        assert_eq!(with_subagents(account.path(), &chat), BTreeSet::from([chat, first, second]));
    }

    #[tokio::test]
    async fn only_an_id_is_deleted() {
        let account = tempfile::tempdir().unwrap();
        assert!(delete(&Account::System, account.path(), "..").await.is_err());
    }
}

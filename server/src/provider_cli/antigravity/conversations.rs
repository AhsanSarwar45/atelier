//! Deletes conversations. The agent has no request for it, so the `agy`
//! command does it. That command needs no login.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use uuid::Uuid;

use super::{run, summaries, workflows};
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
        return Err(format!("{conversation} is not the id of an Antigravity CLI conversation."));
    }
    let all = with_subagents(folder, conversation);
    // It deletes the subagents by itself, but not the agents of workflows.
    let mut ids = vec![conversation];
    ids.extend(all.iter().map(String::as_str).filter(|id| *id != conversation));
    // It deletes none of them when it no longer has one.
    if !clean(account, &ids).await? && ids.len() > 1 {
        for id in &ids {
            clean(account, &[id]).await?;
        }
    }
    // It leaves these.
    for conversation in all {
        match std::fs::remove_dir_all(brain(folder, &conversation)) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(format!("Couldn't delete the chat's files: {error}")),
            _ => {}
        }
    }
    Ok(())
}

/// Have the program delete conversations. False when it does not have all of
/// them, and then it deletes none.
async fn clean(account: &Account, conversations: &[&str]) -> Result<bool, String> {
    let ready = run(&[&["conversations", "clean", "--yes"], conversations].concat())?.unconfirmed(account)?;
    let ended = plain::output(&ready, &crate::workbench::profiles::account_folder(), WITHIN).await?;
    let said = [&ended.stdout[..], &ended.stderr].map(String::from_utf8_lossy).concat();
    if left_out(&said) {
        return Err("The chat is open in another terminal. Close it there first.".into());
    }
    if !ended.status.success() && !said.contains("not found") {
        return Err(plain::failure(&ready, &ended));
    }
    Ok(ended.status.success())
}

/// Whether the program says that it deleted nothing because the conversation is
/// open. It succeeds all the same. A line that names a conversation also has
/// its title, which may be any words.
fn left_out(said: &str) -> bool {
    said.lines().any(|line| line.starts_with("Skipped ") && line.contains("open in another process"))
}

pub fn is_id(conversation: &str) -> bool {
    Uuid::parse_str(conversation).is_ok()
}

/// Where the program describes each subagent of a conversation.
fn kept(folder: &Path, conversation: &str) -> PathBuf {
    brain(folder, conversation).join(".system_generated/subagents")
}

/// The conversations of the subagents that a conversation started.
pub fn subagents(folder: &Path, conversation: &str) -> Vec<String> {
    std::fs::read_dir(kept(folder, conversation))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|file| {
            let about: Value = serde_json::from_slice(&std::fs::read(file.path()).ok()?).ok()?;
            Some(about["conversationId"].as_str().filter(|id| is_id(id))?.to_string())
        })
        .collect()
}

/// The type and the role of a subagent, when this conversation started it.
pub fn subagent(folder: &Path, conversation: &str, subagent: &str) -> Option<(String, String)> {
    let about: Value = serde_json::from_slice(&std::fs::read(kept(folder, conversation).join(format!("{subagent}.json"))).ok()?).ok()?;
    let word = |name: &str| about["subagentDescriptor"][name].as_str().unwrap_or_default().to_string();
    Some((word("typeName"), word("role")))
}

/// A conversation and those of its subagents, and of theirs. The agents of its
/// workflows are among them.
pub fn with_subagents(folder: &Path, conversation: &str) -> BTreeSet<String> {
    let started = summaries::started(folder).unwrap_or_default();
    let (mut all, mut next) = (BTreeSet::new(), vec![conversation.to_string()]);
    while let Some(conversation) = next.pop() {
        if all.insert(conversation.clone()) {
            next.extend(started.iter().filter(|(by, _)| *by == conversation).map(|(_, id)| id.clone()));
            next.extend(workflows::agents(folder, &conversation));
            next.extend(subagents(folder, &conversation));
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::super::recorded::{account, CHILD, WORK};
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

    #[test]
    fn an_agent_of_a_workflow_is_part_of_a_conversation() {
        let account = account();
        summaries::write(account.path(), &[
            [WORK, "Look", "", "", "", "", ""],
            [CHILD, "", "", "", "", "", &WORK.to_uppercase()],
        ]);
        assert_eq!(with_subagents(account.path(), WORK), BTreeSet::from([WORK, CHILD].map(str::to_string)));
        assert_eq!(with_subagents(account.path(), CHILD), BTreeSet::from([CHILD.to_string()]));
    }

    #[test]
    fn an_open_conversation_is_left_out() {
        assert!(left_out("No conversations matched.\nSkipped 1 active conversation(s) currently open in another process.\n"));
        let deleted = "Matched 1 conversation(s):\n  e90c4ce1  Skipped ones currently open in another process  2 MB\nDeleted 1 conversation(s), reclaimed 2 MB.\n";
        assert!(!left_out(deleted), "a title with the same words");
    }

    #[tokio::test]
    async fn only_an_id_is_deleted() {
        let account = tempfile::tempdir().unwrap();
        assert!(delete(&Account::System, account.path(), "..").await.is_err());
    }
}

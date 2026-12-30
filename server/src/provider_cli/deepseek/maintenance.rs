//! The conversations DeepSeek Harness keeps, each in a folder of its own. It
//! cannot delete them, so Atelier deletes their files.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use super::DeepSeek;
use crate::maintenance::Job;
use crate::provider_cli::maintenance::{folders_in, Maintenance, Swept};
use crate::provider_cli::Account;

impl Maintenance for DeepSeek {
    fn start(&self, _: &Path) -> Vec<Job> {
        Vec::new()
    }

    fn agent_deletes(&self) -> bool {
        false
    }

    fn forget(&self, _: &Account, folder: &Path, chat: &str) -> Result<(), String> {
        delete(folder, chat)
    }

    /// The conversation of a subagent is deleted with its chat.
    fn sweep(&self, _: &Path, _: Duration) -> Result<Swept, String> {
        Ok(Swept::default())
    }

    /// It keeps none.
    fn clear_reviews(&self, _: &Path, _: Duration) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    /// They are compressed, and no program but the harness reads them.
    fn records_by_agents(&self, _: &Path) -> Vec<PathBuf> {
        Vec::new()
    }

    fn tidy(&self) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// Delete a conversation of an account and those of its subagents, wherever
/// its project was. One that is not there is deleted already.
pub fn delete(account: &Path, conversation: &str) -> Result<(), String> {
    if uuid::Uuid::parse_str(conversation).is_err() {
        return Err(format!("{conversation} is not the id of a DeepSeek Harness conversation."));
    }
    let all: Vec<PathBuf> = folders_in(&account.join("sessions")).iter().flat_map(|project| folders_in(project)).collect();
    let subagents: Vec<(String, String)> = all.iter().filter_map(|folder| subagent(folder)).collect();
    let mut gone = vec![conversation.to_string()];
    let mut at = 0;
    while let Some(id) = gone.get(at).cloned() {
        let of_it = subagents.iter().filter(|(own, parent)| *parent == id && !gone.contains(own));
        let of_it: Vec<String> = of_it.map(|(own, _)| own.clone()).collect();
        gone.extend(of_it);
        at += 1;
    }
    let is_gone = |folder: &PathBuf| folder.file_name().is_some_and(|name| gone.iter().any(|id| *name == **id));
    let folders = all.iter().filter(|folder| is_gone(folder)).map(std::fs::remove_dir_all);
    let index = account.join("storages/session_projcache/sessions");
    let entries = gone.iter().map(|id| std::fs::remove_file(index.join(format!("{id}.json"))));
    // All that can go does, also when one of them cannot.
    let removed: Vec<std::io::Result<()>> = folders.chain(entries).collect();
    match removed.into_iter().filter_map(Result::err).find(|error| error.kind() != std::io::ErrorKind::NotFound) {
        Some(error) => Err(error.to_string()),
        None => Ok(()),
    }
}

/// The ids of a subagent's conversation and of the one that started it. The
/// first line of its record has both.
fn subagent(folder: &Path) -> Option<(String, String)> {
    let mut files = std::fs::read_dir(folder).ok()?.flatten().map(|entry| entry.path());
    let record = files.find(|file| file.file_name().is_some_and(|name| name.to_string_lossy().contains(".jsonl")))?;
    let file = std::fs::File::open(&record).ok()?;
    let text: Box<dyn Read> = if record.extension().is_some_and(|kind| kind == "zstd") { Box::new(zstd::Decoder::new(file).ok()?) } else { Box::new(file) };
    let mut line = String::new();
    BufReader::new(text.take(HEADER)).read_line(&mut line).ok()?;
    let header: Value = serde_json::from_str(&line).ok()?;
    let given = |name: &str| header[name].as_str().map(str::to_string);
    (header["origin"] == "subagent").then(|| Some((given("id")?, given("parentSession")?)))?
}

/// More than the first line of a record ever has, in bytes.
const HEADER: u64 = 1 << 20;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CHATS: [&str; 5] = [
        "6f2b0a52-0b54-4a35-9d0a-7f0f2b7a1c01",
        "6f2b0a52-0b54-4a35-9d0a-7f0f2b7a1c02",
        "6f2b0a52-0b54-4a35-9d0a-7f0f2b7a1c03",
        "6f2b0a52-0b54-4a35-9d0a-7f0f2b7a1c04",
        "6f2b0a52-0b54-4a35-9d0a-7f0f2b7a1c05",
    ];

    fn keep(account: &Path, project: &str, header: Value, packed: bool) {
        let id = header["id"].as_str().unwrap();
        let folder = account.join("sessions").join(project).join(id);
        std::fs::create_dir_all(&folder).unwrap();
        let text = format!("{header}\n{{\"type\":\"turn/start\"}}\n");
        std::fs::write(folder.join("session.lock"), "").unwrap();
        if packed {
            std::fs::write(folder.join("session.v4.jsonl.zstd"), zstd::encode_all(text.as_bytes(), 3).unwrap()).unwrap();
        } else {
            std::fs::write(folder.join("session.v4.jsonl"), text).unwrap();
        }
        let index = account.join("storages/session_projcache/sessions");
        std::fs::create_dir_all(&index).unwrap();
        std::fs::write(index.join(format!("{id}.json")), "{}").unwrap();
    }

    fn kept(account: &Path) -> Vec<String> {
        let mut names: Vec<String> = folders_in(&account.join("sessions")).iter().flat_map(|project| folders_in(project))
            .map(|folder| folder.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        let index = std::fs::read_dir(account.join("storages/session_projcache/sessions")).unwrap().count();
        assert_eq!(index, names.len(), "the index still has a deleted one");
        names
    }

    #[test]
    fn a_conversation_is_deleted_with_its_subagents_and_nothing_else() {
        let account = tempfile::tempdir().unwrap();
        let [chat, child, grandchild, side, other] = CHATS;
        keep(account.path(), "--home-me--", json!({"id": chat}), true);
        keep(account.path(), "--home-me--", json!({"id": child, "parentSession": chat, "origin": "subagent"}), true);
        keep(account.path(), "--home-me-sub--", json!({"id": grandchild, "parentSession": child, "origin": "subagent"}), false);
        keep(account.path(), "--home-me--", json!({"id": side, "parentSession": chat, "origin": "side"}), true);
        keep(account.path(), "--home-me--", json!({"id": other}), true);
        for _ in 0..2 {
            delete(account.path(), chat).unwrap();
            assert_eq!(kept(account.path()), [side, other]);
        }
        assert!(delete(account.path(), "..").is_err());
    }
}

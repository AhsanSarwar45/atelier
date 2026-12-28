//! The chats Claude Code keeps: one JSONL file per chat, in a folder per
//! project under `projects`, with a file per subagent beside it.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use futures::future::{ready, BoxFuture};
use serde_json::{json, Map, Value};

use super::history::{self, ClaudeSessionSummary, SubagentFollower};
use super::{endings, workflows, Claude};
use crate::provider_cli::records::{near_the_start, BegunByOf, CallTimes, Follower, Listed, Notes, Owner, Past, PastSettings, Records, SavedChat, SpendOf, SubagentSettingsOf, Words};
use crate::provider_cli::support::Support;
use crate::provider_cli::tasks;

pub const VERSION: i64 = 13;

/// How many lines a follower keeps. An answer is read with the call it is for,
/// which was written a few lines before.
const LINES_KEPT: usize = 256;

impl Records for Claude {
    fn version(&self) -> i64 {
        VERSION
    }

    fn folders(&self, account: &Path) -> Vec<PathBuf> {
        vec![account.join("projects")]
    }

    fn find(&self, account: &Path, chat: &str) -> Option<PathBuf> {
        history::find_record(account, chat)
    }

    /// A chat moved to another project gets a new file in that project's
    /// folder. That lists one folder, and not the files in the others.
    fn newest(&self, record: &Path) -> PathBuf {
        let written = |path: &Path| fs::metadata(path).and_then(|meta| meta.modified()).ok();
        let projects = record.parent().and_then(Path::parent).map(fs::read_dir);
        projects
            .into_iter()
            .flatten()
            .flatten()
            .flatten()
            .map(|project| project.path().join(record.file_name().unwrap_or_default()))
            .chain([record.to_path_buf()])
            .max_by_key(|path| written(path))
            .unwrap_or_else(|| record.to_path_buf())
    }

    fn every(&self, account: &Path) -> Vec<(String, PathBuf)> {
        let id = |record: &Path| Some(record.file_stem()?.to_str()?.to_lowercase());
        history::record_files(account).into_iter().filter_map(|record| Some((id(&record)?, record))).collect()
    }

    /// Claude Code looks for a chat in the folder of the project it is resumed
    /// in. The copy left behind is never written again.
    fn moved(&self, account: &Path, chat: &str, from: &Path, to: &Path) -> io::Result<()> {
        let file = format!("{chat}.jsonl");
        let record = history::project_folder(account, from).join(&file);
        if !record.is_file() {
            return Ok(());
        }
        let into = history::project_folder(account, to);
        fs::create_dir_all(&into)?;
        fs::copy(&record, into.join(file)).map(drop)
    }

    fn list(&self, account: &Path) -> Result<Vec<Listed>, String> {
        let listed = |chat: ClaudeSessionSummary| Listed {
            id: chat.session_id,
            name: chat.name,
            cwd: chat.cwd.map(|cwd| cwd.display().to_string()),
            branch: chat.git_branch,
            last_active_at: Some(chat.last_modified),
            last_spoke_at: chat.last_spoke_at,
            begun_by: if chat.programmatic { "agent" } else { "person" },
        };
        Ok(history::list_sessions(account, None, true).into_iter().map(listed).collect())
    }

    fn agent_lists_more(&self) -> bool {
        true
    }

    fn begun_by(&self) -> Option<BegunByOf> {
        None
    }

    fn words(&self) -> Words {
        Words::Whole(history::searchable_events)
    }

    /// A chat writes `<project>/<id>.jsonl`, and its subagents write under
    /// `<project>/<id>/`.
    fn owner(&self, folder: &Path, written: &Path) -> Option<Owner> {
        let mut parts = written.strip_prefix(folder).ok()?.components();
        let place = folder.join(parts.next()?);
        let chat = parts.next().and_then(|entry| Path::new(&entry).file_stem()?.to_str().map(str::to_lowercase));
        Some(Owner { chat, place })
    }

    fn working_folder(&self, place: &Path) -> Option<String> {
        fs::read_dir(place).ok()?.flatten().map(|entry| entry.path()).find_map(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
                .then(|| near_the_start(&path, |row| row["cwd"].as_str().filter(|cwd| !cwd.is_empty()).map(str::to_string)))
                .flatten()
        })
    }

    fn says_more_than_the_agent(&self, record: &Path) -> bool {
        history::delegates_work(record)
    }

    fn call_times(&self, record: &Path) -> CallTimes {
        history::call_times(record)
    }

    fn read<'a>(&'a self, chat: SavedChat<'a>) -> BoxFuture<'a, Result<Option<Past>, String>> {
        let (account, id) = (chat.account.to_path_buf(), chat.id.to_string());
        Box::pin(async move {
            tokio::task::spawn_blocking(move || history::find_record(&account, &id).map(|record| past(&record)))
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn menu<'a>(&'a self, _chat: SavedChat<'a>) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(ready(Ok(menu())))
    }

    fn follow(&self, record: &Path, _: bool) -> Box<dyn Follower> {
        Box::new(Following {
            record: record.to_path_buf(),
            lines: VecDeque::new(),
            subagents: SubagentFollower::after_import(record),
        })
    }

    fn notes(&self) -> Support<dyn Notes> {
        Support::Yes(&Claude)
    }

    fn spend(&self) -> Option<SpendOf> {
        Some(history::token_spend)
    }

    fn finished_run(&self, record: &Path, task: &str) -> Option<Map<String, Value>> {
        workflows::finished_run(record, task)
    }

    fn run_agent(&self, record: &Path, agent: &str) -> Option<Vec<Value>> {
        workflows::agent_items(record, agent)
    }

    fn subagent_settings(&self) -> Option<SubagentSettingsOf> {
        Some(history::settings_of_subagent)
    }

    fn old_run_type(&self) -> Option<&'static str> {
        Some(workflows::TASK_TYPE)
    }

    fn background_output(&self, answer: &str) -> Option<PathBuf> {
        endings::output_file(answer)
    }
}

fn past(record: &Path) -> Past {
    // The size before it is read. A program may write to it meanwhile, and the
    // size afterwards would skip those lines.
    let through = fs::metadata(record).map(|meta| meta.len()).ok();
    let read = history::read_history(record);
    Past {
        menu: menu(),
        settings: PastSettings {
            model: read.settings.model,
            effort: read.settings.effort,
            permission_mode: read.settings.permission_mode,
            collaboration_mode: None,
        },
        events: read.events,
        through,
    }
}

/// The commands and choices of a chat no agent runs for.
///
/// It offers no models and no efforts. It used to offer one of each, built out
/// of what the chat was already pinned to and labelled with the wire's own
/// spelling, so an imported chat's effort picker contained a single lowercase
/// `high` and the chip beside it read `high` too. A chat is not offered a
/// choice by being on it (bw-l4fr.5).
///
/// The permission modes stay: they are the same whatever is installed.
fn menu() -> Value {
    json!({
        "commands":[],
        "skills":[],
        "models":[],
        "permissionModes":["default","acceptEdits","bypassPermissions","plan","dontAsk","auto"],
        "efforts":[],
        "agentDefinitions":[],
        "agentControls":["stop","park","say"]
    })
}

struct Following {
    record: PathBuf,
    lines: VecDeque<String>,
    subagents: SubagentFollower,
}

impl Follower for Following {
    fn read(&mut self, lines: Vec<String>) -> Vec<Value> {
        // A record that did not grow replays to what was read already.
        let grew = !lines.is_empty();
        self.lines.extend(lines);
        let mut fresh = if grew { history::replay_lines(self.lines.make_contiguous()) } else { Vec::new() };
        tasks::fill_endings(&Claude, &self.record, &mut fresh);
        self.lines.drain(..self.lines.len().saturating_sub(LINES_KEPT));
        let (updates, finished) = self.subagents.poll(&fresh);
        [updates, fresh, finished].concat()
    }

    fn forget(&mut self) {
        self.lines.clear();
    }

    fn start_again(&mut self) {
        self.lines.clear();
        self.subagents = SubagentFollower::after_reset(&self.record);
    }
}

/// A shell or a watch the chat left running tells the SDK when it ends, in a
/// queue row of the record. ACP does not carry it, so without this a chat's
/// shells stayed Running for hours after they finished (bw-3cmk.1).
impl Notes for Claude {
    fn in_line(&self, line: &str) -> bool {
        line.contains("queue-operation")
    }

    /// Subagents are left out: ACP ends them with their own result, and the
    /// SDK's one-line notification would overwrite it.
    fn read(&self, rows: &[Value]) -> Vec<Value> {
        history::record_notices(rows).into_iter().filter(|notice| !history::about_a_subagent(notice)).collect()
    }

    fn endings(&self, record: &Path) -> HashMap<String, Value> {
        endings::record_endings(record)
    }

    fn reply_ended_at(&self, record: &Path) -> Option<DateTime<Utc>> {
        endings::record_reply_ended_at(record)
    }

    fn subagent_ended(&self, record: &Path, agent: &str) -> Option<(DateTime<Utc>, Option<String>)> {
        endings::subagent_reply(record, agent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Being on a setting is not being offered it.
    ///
    /// This menu used to carry one model and one effort, both copied off the
    /// chat's own pins and labelled with the wire's spelling, which put a
    /// lowercase `high` in the picker and on the chip (bw-l4fr.5).
    #[test]
    fn archived_claude_menu_offers_no_catalog_of_its_own() {
        let menu = menu();
        assert_eq!(menu["models"], json!([]));
        assert_eq!(menu["efforts"], json!([]));
        assert_eq!(menu["permissionModes"][0], "default");
    }
}

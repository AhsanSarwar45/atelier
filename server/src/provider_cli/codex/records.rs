//! The chats Codex keeps: one rollout file per thread, filed by date under
//! `sessions`. Its app server reads a whole thread back.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use serde_json::{Map, Value};

use super::history;
use super::normalize::{replay_rollout, CodexNormalizer};
use super::transport::{CodexTransport, CodexTransportConfig};
use super::Codex;
use crate::provider_cli::records::{near_the_start, CallTimes, Follower, Notes, Owner, Past, PastSettings, Records, SavedChat, SpendOf, SubagentSettingsOf};
use crate::provider_cli::support::Support;
use crate::workbench::profiles;

pub const VERSION: i64 = 11;

/// How many lines a follower keeps. An answer is read with the call it is for.
const LINES_KEPT: usize = 512;

/// `sessions/<year>/<month>/<day>/rollout-….jsonl`.
const DEPTH: u8 = 5;

/// The end of a rollout's name is the thread's id, a UUID.
const ID_LENGTH: usize = 36;

impl Records for Codex {
    fn version(&self) -> i64 {
        VERSION
    }

    fn folders(&self, account: &Path) -> Vec<PathBuf> {
        vec![account.join("sessions")]
    }

    fn find(&self, account: &Path, chat: &str) -> Option<PathBuf> {
        find_under(&account.join("sessions"), chat, DEPTH)
    }

    fn newest(&self, record: &Path) -> PathBuf {
        record.to_path_buf()
    }

    fn owner(&self, _folder: &Path, written: &Path) -> Option<Owner> {
        let id = |stem: &str| Some(stem.get(stem.len().checked_sub(ID_LENGTH)?..)?.to_lowercase());
        Some(Owner { chat: written.file_stem().and_then(|stem| id(stem.to_str()?)), place: written.to_path_buf() })
    }

    fn working_folder(&self, place: &Path) -> Option<String> {
        near_the_start(place, |row| {
            row["cwd"].as_str().or_else(|| row["payload"]["cwd"].as_str()).filter(|cwd| !cwd.is_empty()).map(str::to_string)
        })
    }

    fn says_more_than_the_agent(&self, _record: &Path) -> bool {
        false
    }

    fn call_times(&self, _record: &Path) -> CallTimes {
        CallTimes::new()
    }

    fn read<'a>(&'a self, chat: SavedChat<'a>) -> BoxFuture<'a, Result<Option<Past>, String>> {
        Box::pin(async move {
            let transport = app_server(chat).await?;
            let (thread, menu) = tokio::join!(history::read_thread(&transport, chat.id), menu(&transport, chat));
            transport.close().await;
            let thread = thread.map_err(|error| error.to_string())?;
            let rollout = thread["path"].as_str().map(Path::new);
            // The thread that is read back does not say what its last turn was
            // set to. The end of its rollout does.
            let settings = history::thread_settings(rollout);
            Ok(Some(Past {
                menu,
                settings: PastSettings {
                    model: Some(settings.model),
                    effort: None,
                    permission_mode: Some(settings.permission_mode),
                    collaboration_mode: Some(settings.collaboration_mode),
                },
                events: CodexNormalizer::default().replay_thread(&thread),
                through: rollout.and_then(|path| Some(fs::metadata(path).ok()?.len())),
            }))
        })
    }

    fn menu<'a>(&'a self, chat: SavedChat<'a>) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move {
            let transport = app_server(chat).await?;
            let menu = menu(&transport, chat).await;
            transport.close().await;
            Ok(menu)
        })
    }

    fn follow(&self, _record: &Path) -> Box<dyn Follower> {
        Box::new(Following::default())
    }

    fn notes(&self) -> Support<dyn Notes> {
        Support::No("Codex's records say nothing that its agent does not.")
    }

    fn spend(&self) -> Option<SpendOf> {
        None
    }

    fn finished_run(&self, _record: &Path, _task: &str) -> Option<Map<String, Value>> {
        None
    }

    fn run_agent(&self, _record: &Path, _agent: &str) -> Option<Vec<Value>> {
        None
    }

    fn subagent_settings(&self) -> Option<SubagentSettingsOf> {
        None
    }

    fn old_run_type(&self) -> Option<&'static str> {
        None
    }

    fn background_output(&self, _answer: &str) -> Option<PathBuf> {
        None
    }
}

fn find_under(root: &Path, id: &str, depth: u8) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    fs::read_dir(root).ok()?.flatten().map(|entry| entry.path()).find_map(|path| {
        if path.is_dir() {
            return find_under(&path, id, depth - 1);
        }
        let named = path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.contains(id) && name.ends_with(".jsonl"));
        named.then_some(path)
    })
}

async fn app_server(chat: SavedChat<'_>) -> Result<CodexTransport, String> {
    let account = profiles::account(&chat.session.provider, chat.session.profile.as_deref())?;
    let config = CodexTransportConfig::app_server(Path::new(&chat.session.cwd), &account).await?;
    CodexTransport::start(config).await.map_err(|error| error.to_string())
}

/// The menu of a chat no agent runs for, without what only a running one uses.
async fn menu(transport: &CodexTransport, chat: SavedChat<'_>) -> Value {
    let mut menu = history::menu(transport, Path::new(&chat.session.cwd), chat.session.model.as_deref(), chat.account).await;
    if let Some(fields) = menu.as_object_mut() {
        for field in ["skillPaths", "collaborationPresets", "defaultEffort"] {
            fields.remove(field);
        }
    }
    menu
}

#[derive(Default)]
struct Following {
    lines: VecDeque<String>,
}

impl Follower for Following {
    fn read(&mut self, lines: Vec<String>) -> Vec<Value> {
        if lines.is_empty() {
            return Vec::new();
        }
        self.lines.extend(lines);
        let fresh = replay_rollout(&self.lines.make_contiguous().join("\n"));
        self.lines.drain(..self.lines.len().saturating_sub(LINES_KEPT));
        fresh
    }

    fn forget(&mut self) {
        self.lines.clear();
    }

    fn start_again(&mut self) {
        self.lines.clear();
    }
}

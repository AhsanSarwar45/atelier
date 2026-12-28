//! The conversations Antigravity keeps: a folder for each under `brain`, with
//! the transcript of all its steps. The agent leaves the subagents, the tokens
//! and the times out when it is asked to send a conversation again.

use std::io;
use std::path::{Path, PathBuf};

use futures::future::{ready, BoxFuture};
use serde_json::{json, Map, Value};

use super::replay::Replay;
use super::transcript::{self, Kind, Step};
use super::{conversations, models, spend, summaries, words, Antigravity, MODES};
use crate::ai_run;
use crate::provider_cli::maintenance::folders_in;
use crate::provider_cli::records::{BegunByOf, CallTimes, Follower, Listed, Notes, Owner, Past, PastSettings, Records, SavedChat, SpendOf, SubagentSettingsOf, Words};
use crate::provider_cli::support::Support;

const BRAIN: &str = "antigravity-cli/brain";

impl Records for Antigravity {
    fn version(&self) -> i64 {
        1
    }

    fn folders(&self, account: &Path) -> Vec<PathBuf> {
        vec![account.join(BRAIN)]
    }

    fn find(&self, account: &Path, chat: &str) -> Option<PathBuf> {
        let chat = Some(chat.to_lowercase()).filter(|chat| conversations::is_id(chat))?;
        transcript::of(&conversations::brain(account, &chat))
    }

    fn newest(&self, record: &Path) -> PathBuf {
        record.to_path_buf()
    }

    /// Those of the subagents are part of the chat that started them.
    fn every(&self, account: &Path) -> Vec<(String, PathBuf)> {
        with_transcripts(account).filter(|(_, record)| transcript::begun_by(record) != "agent").collect()
    }

    /// A conversation is found by its id, whichever folder it works in.
    fn moved(&self, _: &Path, _: &str, _: &Path, _: &Path) -> io::Result<()> {
        Ok(())
    }

    fn list(&self, account: &Path) -> Result<Vec<Listed>, String> {
        let mut known = summaries::all(account).unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read Antigravity's list of its conversations");
            Default::default()
        });
        let mut all: Vec<Listed> = with_transcripts(account).map(|(id, record)| {
            let summary = known.remove(&id).unwrap_or_default();
            let changed = record.metadata().and_then(|about| about.modified()).ok();
            let changed = changed.map(|time| chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
            let begun_by = transcript::begun_by(&record);
            let mut listed = listed(id, summary, begun_by);
            listed.last_active_at = listed.last_active_at.or(changed);
            listed
        }).collect();
        all.extend(known.into_iter().map(|(id, summary)| listed(id, summary, "person")));
        Ok(all)
    }

    fn agent_lists_more(&self) -> bool {
        true
    }

    fn begun_by(&self) -> Option<BegunByOf> {
        Some(transcript::begun_by)
    }

    fn words(&self) -> Words {
        Words::Onward(words::said)
    }

    fn owner(&self, folder: &Path, written: &Path) -> Option<Owner> {
        let conversation = written.strip_prefix(folder).ok()?.iter().next()?;
        let chat = conversation.to_str().filter(|id| conversations::is_id(id))?.to_lowercase();
        Some(Owner { chat: Some(chat), place: folder.join(conversation) })
    }

    fn working_folder(&self, place: &Path) -> Option<String> {
        summaries::folder_of(place.ancestors().nth(3)?, place.file_name()?.to_str()?)
    }

    fn says_more_than_the_agent(&self, _: &Path) -> bool {
        true
    }

    /// The agent is not asked to send a chat that has a transcript.
    fn call_times(&self, _: &Path) -> CallTimes {
        CallTimes::new()
    }

    fn read<'a>(&'a self, chat: SavedChat<'a>) -> BoxFuture<'a, Result<Option<Past>, String>> {
        let (record, cwd) = (self.find(chat.account, chat.id), PathBuf::from(&chat.session.cwd));
        Box::pin(async move {
            let Some(record) = record else { return Ok(None) };
            tokio::task::spawn_blocking(move || Some(past(&record, cwd))).await.map_err(|error| error.to_string())
        })
    }

    fn menu<'a>(&'a self, _: SavedChat<'a>) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(ready(Ok(menu())))
    }

    fn follow(&self, record: &Path) -> Box<dyn Follower> {
        let mut following = Following { record: record.to_path_buf(), so_far: None };
        following.catch_up(None);
        Box::new(following)
    }

    fn notes(&self) -> Support<dyn Notes> {
        Support::No("Antigravity's agent says itself how what it left running ended.")
    }

    fn spend(&self) -> Option<SpendOf> {
        Some(spend::all)
    }

    fn finished_run(&self, _: &Path, _: &str) -> Option<Map<String, Value>> {
        None
    }

    fn run_agent(&self, _: &Path, _: &str) -> Option<Vec<Value>> {
        None
    }

    /// The agent names a subagent that runs by an id its transcripts do not
    /// have.
    fn subagent_settings(&self) -> Option<SubagentSettingsOf> {
        None
    }

    fn old_run_type(&self) -> Option<&'static str> {
        None
    }

    /// The call of a command that goes on in the background is not answered
    /// until the command ends.
    fn background_output(&self, _: &str) -> Option<PathBuf> {
        None
    }
}

/// Every conversation of an account that has a transcript.
fn with_transcripts(account: &Path) -> impl Iterator<Item = (String, PathBuf)> {
    folders_in(&account.join(BRAIN)).into_iter().filter_map(|brain| {
        let id = brain.file_name()?.to_str().filter(|id| conversations::is_id(id))?.to_lowercase();
        Some((id, transcript::of(&brain)?))
    })
}

fn listed(id: String, about: summaries::Summary, begun_by: &'static str) -> Listed {
    let short_run = about.cwd.as_deref().and_then(|cwd| Path::new(cwd).file_name()?.to_str()).is_some_and(|name| name.starts_with(ai_run::FOLDER));
    Listed {
        id,
        name: about.name,
        cwd: about.cwd,
        branch: None,
        last_active_at: about.active,
        last_spoke_at: about.spoke,
        begun_by: if about.of_subagent || short_run { "agent" } else { begun_by },
    }
}

fn past(record: &Path, cwd: PathBuf) -> Past {
    let through = record.metadata().ok().map(|about| about.len());
    let steps = transcript::steps(record);
    let mut replay = Replay::new(record, cwd);
    let mut events = replay.read(&steps);
    events.extend(replay.close_if_over());
    let model = steps.iter().rev().filter(|step| step.kind() == Kind::Answer).map(Step::model).find(|(model, _)| !model.is_empty());
    // One of another maker cannot go on here.
    let model = model.filter(|(model, _)| models::is_gemini(model));
    let settings = PastSettings {
        model: model.map(|(model, _)| model.to_string()),
        effort: model.and_then(|(_, effort)| effort).map(str::to_string),
        ..PastSettings::default()
    };
    Past { menu: menu(), settings, events, through }
}

/// The agent tells the commands and the models once it runs.
fn menu() -> Value {
    let modes: Vec<&str> = MODES.known.iter().map(|mode| mode.id).collect();
    json!({
        "commands": [], "skills": [], "models": [], "permissionModes": modes,
        "efforts": [], "agentDefinitions": [], "agentControls": [],
    })
}

struct Following {
    record: PathBuf,
    /// What the steps before said. None when they are to be read again.
    so_far: Option<Replay>,
}

impl Following {
    /// Read what the transcript says before a step, or all of it.
    fn catch_up(&mut self, before: Option<i64>) {
        let steps: Vec<Step> = transcript::steps(&self.record).into_iter().filter(|step| before.is_none_or(|before| step.index() < before)).collect();
        let mut replay = self.from_the_start();
        replay.read(&steps);
        self.so_far = Some(replay);
    }

    fn from_the_start(&self) -> Replay {
        let whose = transcript::whose(&self.record);
        let cwd = whose.and_then(|(account, conversation)| summaries::folder_of(account, &conversation));
        Replay::new(&self.record, cwd.unwrap_or_else(|| ".".into()).into())
    }
}

impl Follower for Following {
    fn read(&mut self, lines: Vec<String>) -> Vec<Value> {
        let steps: Vec<Step> = lines.iter().filter_map(|line| Step::read(line)).collect();
        if let Some(first) = steps.first().map(Step::index) {
            if self.so_far.as_ref().is_none_or(|replay| replay.last_step() >= Some(first)) {
                self.catch_up(Some(first));
            }
        }
        let Some(replay) = &mut self.so_far else { return Vec::new() };
        let mut events = replay.read_new(&steps);
        if events.is_empty() {
            events = replay.close_if_over();
        }
        events
    }

    fn forget(&mut self) {
        self.so_far = None;
    }

    fn start_again(&mut self) {
        self.so_far = Some(self.from_the_start());
    }
}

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
use crate::provider_cli::records::{rows, BegunByOf, CallTimes, Follower, Listed, Notes, Owner, Past, PastSettings, Records, SavedChat, SpendOf, SubagentSettingsOf, Words};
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
            tracing::warn!(%error, "could not read Antigravity CLI's list of its conversations");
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

    /// One in a form that is not known here says nothing. The agent keeps the
    /// conversation in its own database and can still send it.
    fn says_more_than_the_agent(&self, record: &Path) -> bool {
        transcript::is_known(record)
    }

    /// The agent does not say it either, and a transcript that says it is read
    /// instead.
    fn call_times(&self, _: &Path) -> CallTimes {
        CallTimes::new()
    }

    fn read<'a>(&'a self, chat: SavedChat<'a>) -> BoxFuture<'a, Result<Option<Past>, String>> {
        let (record, cwd) = (self.find(chat.account, chat.id), PathBuf::from(&chat.session.cwd));
        Box::pin(async move {
            let Some(record) = record else { return Ok(None) };
            let read = move || {
                // Taken for the whole chat, it would leave the chat empty for good.
                transcript::is_known(&record).then(|| past(&record, cwd)).ok_or("The conversation's transcript is in a form that is not known here.")
            };
            Ok(Some(tokio::task::spawn_blocking(read).await.map_err(|error| error.to_string())??))
        })
    }

    fn menu<'a>(&'a self, _: SavedChat<'a>) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(ready(Ok(menu())))
    }

    fn follow(&self, record: &Path, driven_here: bool) -> Box<dyn Follower> {
        let mut following = Following { record: record.to_path_buf(), so_far: None, missed: Vec::new(), driven_here };
        following.catch_up(None);
        Box::new(following)
    }

    fn notes(&self) -> Support<dyn Notes> {
        Support::No("Antigravity CLI's agent says itself how what it left running ended.")
    }

    fn spend(&self) -> Option<SpendOf> {
        Some(spend::all)
    }

    fn finished_run(&self, _: &Path, _: &str) -> Option<Map<String, Value>> {
        None
    }

    fn run_agent(&self, record: &Path, agent: &str) -> Option<Vec<Value>> {
        let (account, conversation) = transcript::whose(record)?;
        let agent = conversations::with_subagents(account, &conversation).take(&agent.to_lowercase())?;
        let record = self.find(account, &agent)?;
        Some(rows(&agent, past(&record, folder_of(&record)).events))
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
pub fn with_transcripts(account: &Path) -> impl Iterator<Item = (String, PathBuf)> {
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

/// The folder that the conversation with this record works in.
fn folder_of(record: &Path) -> PathBuf {
    let whose = transcript::whose(record);
    let folder = whose.and_then(|(account, conversation)| summaries::folder_of(account, &conversation));
    folder.unwrap_or_else(|| ".".into()).into()
}

fn past(record: &Path, cwd: PathBuf) -> Past {
    let (steps, through) = transcript::steps_through(record);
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
    Past { menu: menu(), settings, events, through: Some(through) }
}

/// The agent tells the commands and the models once it runs.
fn menu() -> Value {
    let modes: Vec<&str> = MODES.known.iter().map(|mode| mode.id).collect();
    json!({
        "commands": [], "skills": [], "models": [], "permissionModes": modes,
        "efforts": [], "agentDefinitions": [], "agentControls": ["stop", "say"],
    })
}

struct Following {
    record: PathBuf,
    /// What the steps before said. None when they are to be read again.
    so_far: Option<Replay>,
    /// What the subagents did that the chat may not have yet.
    missed: Vec<Value>,
    /// The agent told the chat over ACP. What it said there has other ids than
    /// what the transcripts say.
    driven_here: bool,
}

impl Following {
    /// Read what the transcript says before a step, or all of it.
    fn catch_up(&mut self, before: Option<i64>) {
        let steps: Vec<Step> = transcript::steps(&self.record).into_iter().filter(|step| before.is_none_or(|before| step.index() < before)).collect();
        let mut replay = self.replay_of_the_start();
        let told = replay.read_again(&steps);
        self.missed = if self.driven_here { Vec::new() } else { told };
        self.so_far = Some(replay);
    }

    fn replay_of_the_start(&self) -> Replay {
        Replay::new(&self.record, folder_of(&self.record))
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
        let mut events = std::mem::take(&mut self.missed);
        events.extend(replay.read_new(&steps));
        if events.is_empty() {
            events = replay.close_if_over();
        }
        events
    }

    fn forget(&mut self) {
        self.so_far = None;
        self.missed.clear();
        self.driven_here = true;
    }

    fn start_again(&mut self) {
        self.missed.clear();
        self.so_far = Some(self.replay_of_the_start());
    }
}

#[cfg(test)]
mod tests {
    use super::super::recorded::{account, add, answers, asks, keep, keep_agent, keep_log, lines, workflow, CHILD, LOG, PARENT, WORK};
    use super::*;

    fn listed(account: &Path) -> Vec<Listed> {
        let mut rows = Antigravity.list(account).unwrap();
        rows.sort_by(|one, other| one.id.cmp(&other.id));
        rows
    }

    #[test]
    fn a_conversation_is_listed_by_its_transcript_and_by_the_agents_list() {
        let account = account();
        let begun = |account| listed(account).into_iter().map(|row| (row.id, row.begun_by)).collect::<Vec<_>>();
        let of = |rows: &[(&str, &'static str)]| rows.iter().map(|(id, by)| (id.to_string(), *by)).collect::<Vec<_>>();
        assert_eq!(begun(account.path()), of(&[(PARENT, "person"), (CHILD, "agent"), (WORK, "person")]), "without a list");
        assert!(listed(account.path()).iter().all(|row| row.last_active_at.is_some()));

        let (gone, short) = ("f0000000-0000-4000-8000-000000000001", "f0000000-0000-4000-8000-000000000002");
        let time = "2026-12-27 14:52:06+00:00";
        summaries::write(account.path(), &[
            [WORK, "Say hi", "", "[\"file:///work\"]", time, "2026-12-27 14:51:09+00:00", ""],
            [CHILD, "", "kiwi", "null", time, time, PARENT],
            [gone, "An old one", "", "[\"file:///work\"]", time, time, ""],
            [short, "Name it", "", &format!("[\"file:///tmp/{}x\"]", ai_run::FOLDER), time, time, ""],
        ]);
        assert_eq!(begun(account.path()), of(&[(PARENT, "person"), (CHILD, "agent"), (WORK, "person"), (gone, "person"), (short, "agent")]));
        let work = listed(account.path()).into_iter().find(|row| row.id == WORK).unwrap();
        assert_eq!([work.name.as_deref(), work.cwd.as_deref(), work.last_active_at.as_deref(), work.last_spoke_at.as_deref()], [Some("Say hi"), Some("/work"), Some("2026-12-27T14:52:06.000Z"), Some("2026-12-27T14:51:09.000Z")]);
        let record = Antigravity.find(account.path(), WORK).unwrap();
        let owner = Antigravity.owner(&Antigravity.folders(account.path())[0], &record).unwrap();
        assert_eq!((owner.chat.as_deref(), Antigravity.working_folder(&owner.place).as_deref()), (Some(WORK), Some("/work")));
    }

    #[test]
    fn the_search_reads_every_chat_but_not_the_subagents_apart() {
        let account = account();
        let mut every: Vec<String> = Antigravity.every(account.path()).into_iter().map(|(id, _)| id).collect();
        every.sort();
        assert_eq!(every, [PARENT, WORK]);
        assert_eq!(Antigravity.find(account.path(), "../../.."), None);
    }

    #[test]
    fn a_chat_goes_on_with_its_model_unless_that_is_another_makers() {
        let account = account();
        let set = |record: &Path| {
            let settings = past(record, "/work".into()).settings;
            (settings.model, settings.effort)
        };
        assert_eq!(set(&Antigravity.find(account.path(), WORK).unwrap()), (Some("gemini-4-neon".into()), Some("low".into())));
        let mut answer = answers("Hi.", &[]);
        answer["model"] = json!("claude-opus-5-5-high");
        let other = keep(account.path(), "f0000000-0000-4000-8000-000000000003", &lines(&[asks("Hello"), answer]));
        assert_eq!(set(&other), (None, None));
    }

    #[test]
    fn what_a_chat_says_ends_where_its_record_has_whole_lines() {
        let account = tempfile::tempdir().unwrap();
        let whole = lines(&[asks("One"), answers("First.", &[])]);
        let record = keep(account.path(), WORK, &format!("{whole}{{\"step_index\": 2, \"sou"));
        assert_eq!(past(&record, "/work".into()).through, Some(whole.len() as u64), "the rest is read once it is written");
    }

    /// A chat whose workflow is at work: the agent [`CHILD`] has begun.
    fn with_a_workflow() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let account = tempfile::tempdir().unwrap();
        let running = json!({"source": "MODEL", "type": "RUN_WORKFLOW", "status": "RUNNING", "content": format!(
            "Created At: 2026-12-27T19:00:30+05:00\nTool is running as a background task with task id: {PARENT}/task-1"
        )});
        let record = keep(account.path(), PARENT, &lines(&[asks("Look"), workflow("Look for lions"), running]));
        keep_log(account.path(), PARENT, 1, LOG[1]);
        let agent = keep_agent(account.path(), CHILD);
        summaries::write(account.path(), &[[PARENT, "Look", "", "", "", "", ""], [CHILD, "", "", "", "", "", PARENT]]);
        (account, record, agent)
    }

    #[test]
    fn the_agents_of_a_workflow_are_read_as_a_part_of_their_chat() {
        let (account, record, _) = with_a_workflow();
        keep(account.path(), WORK, &lines(&[asks("Another chat")]));
        assert_eq!(listed(account.path()).into_iter().map(|row| (row.id, row.begun_by)).collect::<Vec<_>>(), [
            (PARENT.to_string(), "person"), (CHILD.to_string(), "agent"), (WORK.to_string(), "person"),
        ]);
        let agent = Antigravity.run_agent(&record, &CHILD.to_uppercase()).unwrap();
        assert!(agent.iter().any(|row| row.to_string().contains("Which animal?")), "{agent:?}");
        assert_eq!(Antigravity.run_agent(&record, WORK), None, "another chat of the account");
        assert_eq!(Antigravity.run_agent(&record, "../.."), None);
    }

    #[test]
    fn a_followed_chat_says_what_its_agents_did_since_it_was_read() {
        let (_account, record, agent) = with_a_workflow();
        let known = past(&record, "/work".into()).events;
        add(&agent, &lines(&[answers("", &[("run_command", json!({"CommandLine": "date"}))])]).replace("\"step_index\":0", "\"step_index\":4"));
        let new = |driven_here| {
            let told = Antigravity.follow(&record, driven_here).read(Vec::new());
            told.into_iter().filter(|event| !known.contains(event)).map(|event| event.to_string()).collect::<String>()
        };
        assert!(new(false).contains("date"), "written before it was followed");
        assert!(!new(true).contains("date"), "the agent told it over ACP");
    }

    #[test]
    fn a_followed_chat_says_only_what_is_new() {
        let account = tempfile::tempdir().unwrap();
        let all = lines(&[asks("One"), answers("First.", &[]), asks("Two"), answers("Second.", &[])]);
        let written: Vec<String> = all.lines().map(str::to_string).collect();
        let record = keep(account.path(), "f0000000-0000-4000-8000-000000000004", &format!("{}\n", written[..2].join("\n")));
        let ids = |events: &[Value]| events.iter().filter(|event| event["type"] == "text.delta").map(|event| event["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let mut follower = Antigravity.follow(&record, false);
        assert!(follower.read(Vec::new()).is_empty());
        assert_eq!(ids(&follower.read(written[2..3].to_vec())), ["Two"]);
        // What an agent of this app wrote meanwhile was not followed.
        std::fs::write(&record, &all).unwrap();
        follower.forget();
        let more = lines(&[asks(""), answers("", &[]), asks(""), answers("", &[]), asks("Three")]);
        assert_eq!(ids(&follower.read(more.lines().skip(4).map(str::to_string).collect())), ["Three"]);
        // The file was written anew.
        follower.start_again();
        assert_eq!(ids(&follower.read(written)), ["One", "First.", "Two", "Second."]);
    }
}

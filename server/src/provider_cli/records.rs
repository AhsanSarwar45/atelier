//! The records a provider keeps of its chats: where they are, whose they are,
//! and what they say. Shared code finds, follows and imports every provider's
//! records the same way, and asks here for what is in one.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use serde_json::{json, Map, Value};

use super::support::Support;
use crate::workbench::projection::fold_all;
use crate::workbench::protocol::Event;
use crate::workbench::store::Session;

/// The records a provider keeps of its chats, which Atelier can import.
/// `account` is the folder of the account a chat runs on, and `record` is the
/// chat's own record.
pub trait Records: Send + Sync {
    /// The version of the code that reads them. A chat that an older version
    /// imported is imported again.
    fn version(&self) -> i64;

    /// The folders of an account that hold them. A chat that another program
    /// has open is noticed by what it writes there.
    fn folders(&self, account: &Path) -> Vec<PathBuf>;
    /// The record of one chat, looked for on the disk.
    fn find(&self, account: &Path, chat: &str) -> Option<PathBuf>;
    /// The newest copy of a record that was found before, where moving a chat
    /// leaves an old one behind.
    fn newest(&self, record: &Path) -> PathBuf;
    /// The record of every chat of an account, by the chat's id in lower case.
    fn every(&self, account: &Path) -> Vec<(String, PathBuf)>;
    /// The chat goes on in the folder `to` instead of `from`. Put its record
    /// where the agent looks for it there.
    fn moved(&self, account: &Path, chat: &str, from: &Path, to: &Path) -> io::Result<()>;

    /// Every chat of an account that its records name, wherever it was started
    /// and whoever began it.
    fn list(&self, account: &Path) -> Result<Vec<Listed>, String>;
    /// Whether the agent, asked for its chats, can name one that `list` does
    /// not.
    fn agent_lists_more(&self) -> bool;
    /// How a record says who began its chat, for a saved chat that `list` no
    /// longer names. None when `list` names every chat that has a record.
    fn begun_by(&self) -> Option<BegunByOf>;
    /// How the words said in a chat are read from its record, for the search.
    fn words(&self) -> Words;

    /// Whose a file is that was written in one of `folders`.
    fn owner(&self, folder: &Path, written: &Path) -> Option<Owner>;
    /// The folder the chats of an [`Owner::place`] work in.
    fn working_folder(&self, place: &Path) -> Option<String>;

    /// Whether the agent leaves part of this chat out when it is asked to send
    /// it again. The record is read instead.
    fn says_more_than_the_agent(&self, record: &Path) -> bool;
    /// When each call began and ended, which the agent does not say when it is
    /// asked to send a chat again.
    fn call_times(&self, record: &Path) -> CallTimes;
    /// Everything a chat's record says. None when it has no record.
    fn read<'a>(&'a self, chat: SavedChat<'a>) -> BoxFuture<'a, Result<Option<Past>, String>>;
    /// The commands and choices of a chat that is imported and has no agent.
    fn menu<'a>(&'a self, chat: SavedChat<'a>) -> BoxFuture<'a, Result<Value, String>>;
    /// What turns the lines written to a record from now on into events.
    /// `driven_here`: the chat was not imported, its agent ran in Atelier.
    fn follow(&self, record: &Path, driven_here: bool) -> Box<dyn Follower>;
    /// What a record says that the chat's agent never does.
    fn notes(&self) -> Support<dyn Notes>;
    /// How the tokens a chat used are read from its record. None when only the
    /// agent says it.
    fn spend(&self) -> Option<SpendOf>;

    /// The fields of the row of a finished workflow run: `state`, `seconds`,
    /// `tokens`, `calls` and `workflow`. None while it runs, and when the
    /// record does not know the task.
    fn finished_run(&self, record: &Path, task: &str) -> Option<Map<String, Value>>;
    /// The transcript of one agent of a workflow run, as the rows a chat's
    /// page is made of. None when no run of this chat has the agent.
    fn run_agent(&self, record: &Path, agent: &str) -> Option<Vec<Value>>;
    /// How a subagent's own record says which model and effort it runs on.
    /// None when the agent's messages say it.
    fn subagent_settings(&self) -> Option<SubagentSettingsOf>;
    /// The agent type an older version of Atelier saved for a workflow run.
    fn old_run_type(&self) -> Option<&'static str>;
    /// The file a command goes on writing to, where its answer says that it was
    /// sent to the background.
    fn background_output(&self, answer: &str) -> Option<PathBuf>;
}

/// A chat that the records of an account name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listed {
    /// Its id at the provider.
    pub id: String,
    pub name: Option<String>,
    /// The folder it was begun in.
    pub cwd: Option<String>,
    pub branch: Option<String>,
    /// When something last happened in it.
    pub last_active_at: Option<String>,
    /// When the user last wrote in it.
    pub last_spoke_at: Option<String>,
    /// `person`, `agent` or `unknown`.
    pub begun_by: &'static str,
}

/// How a record says who began its chat: `person`, `agent` or `unknown`.
pub type BegunByOf = fn(record: &Path) -> &'static str;

/// How the words said in a chat are read from its record, as the events that a
/// stored chat holds.
#[derive(Clone, Copy)]
pub enum Words {
    /// The whole record every time, because its lines are not in the order of
    /// the chat.
    Whole(fn(record: &Path) -> Vec<Value>),
    /// From where the last reading stopped, because lines are only ever added
    /// at its end. Answers where this reading stopped.
    Onward(fn(record: &Path, from: Place) -> (Vec<Value>, Place)),
}

/// A place between two lines of a record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub byte: u64,
    /// The number of lines before it.
    pub line: usize,
}

/// Whose a written file is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    /// The chat's id at the provider, in lower case. None for a file or folder
    /// that belongs to no single chat.
    pub chat: Option<String>,
    /// The file or folder that says where the chat works. Every chat kept in
    /// the same place works in the same folder.
    pub place: PathBuf,
}

/// The time each call of a chat began and ended, by the call's id.
pub type CallTimes = HashMap<String, (Option<String>, Option<String>)>;

/// How the tokens a chat used are read from its record.
pub type SpendOf = fn(record: &Path) -> Option<Value>;

/// The model and the effort of one subagent of the chat with this record. None
/// until they are written down.
pub type SubagentSettingsOf = fn(record: &Path, agent: &str) -> Option<(String, Option<String>)>;

/// A chat to read from its provider's record.
#[derive(Clone, Copy)]
pub struct SavedChat<'a> {
    pub session: &'a Session,
    /// Its id at the provider.
    pub id: &'a str,
    /// The folder of the account it runs on.
    pub account: &'a Path,
}

/// What a chat's record says.
#[derive(Default)]
pub struct Past {
    /// The commands and choices, as the fields of a `session.menu` event.
    pub menu: Value,
    /// What the chat was last set to.
    pub settings: PastSettings,
    pub events: Vec<Value>,
    /// The record is read as far as this byte. None when it is no file that
    /// can be followed.
    pub through: Option<u64>,
}

/// What a chat was last set to. None where the record does not say: the chat
/// then keeps what it is set to.
#[derive(Default)]
pub struct PastSettings {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
    /// None inside means that the chat uses no such mode.
    pub collaboration_mode: Option<Option<String>>,
}

/// Turns the lines written to a record into the events of its chat. It keeps
/// what it needs of the lines before, such as a call whose answer is still to
/// come.
pub trait Follower: Send {
    /// The events in these new lines, and in the files beside the record. Asked
    /// several times a second, mostly with no lines.
    fn read(&mut self, lines: Vec<String>) -> Vec<Value>;
    /// Forget the lines so far.
    fn forget(&mut self);
    /// The record was written anew, and the whole of it comes again.
    fn start_again(&mut self);
}

/// What a record says that the chat's agent never does.
pub trait Notes: Send + Sync {
    /// Whether a line may hold a note. Asked before the line is parsed.
    fn in_line(&self, line: &str) -> bool;
    /// The notes in these rows, as events.
    fn read(&self, rows: &[Value]) -> Vec<Value>;
    /// How each piece of background work ended, by its task.
    fn endings(&self, record: &Path) -> HashMap<String, Value>;
    /// When the agent's last reply ended. None while it goes on.
    fn reply_ended_at(&self, record: &Path) -> Option<DateTime<Utc>>;
    /// When a subagent's reply ended, and its last words.
    fn subagent_ended(&self, record: &Path, agent: &str) -> Option<(DateTime<Utc>, Option<String>)>;
}

/// The rows of a chat's page that these events of a record make.
pub fn rows(chat: &str, events: Vec<Value>) -> Vec<Value> {
    let events: Vec<Event> = events.into_iter().enumerate().filter_map(|(seq, mut event)| {
        let fields = event.as_object_mut()?;
        fields.insert("sessionId".into(), json!(chat));
        fields.insert("seq".into(), json!(seq + 1));
        fields.entry("at").or_insert_with(|| json!(""));
        serde_json::from_value(event).ok()
    }).collect();
    fold_all(&events).items().to_vec()
}

/// The first of these near the start of a record of JSON lines, which is read
/// no further. A long record is hundreds of megabytes.
pub fn near_the_start<T>(record: &Path, found: impl Fn(&Value) -> Option<T>) -> Option<T> {
    let mut front = Vec::with_capacity(64_000);
    File::open(record).ok()?.take(64_000).read_to_end(&mut front).ok()?;
    String::from_utf8_lossy(&front).lines().find_map(|line| found(&serde_json::from_str(line).ok()?))
}

/// Read each line of a record after `from`, with its number, and answer where
/// the reading stopped. A line that is still being written is left for the next
/// reading.
pub fn each_line(record: &Path, from: Place, mut line: impl FnMut(usize, &str)) -> Place {
    let mut place = from;
    let Ok(mut file) = File::open(record) else { return place };
    if file.seek(SeekFrom::Start(from.byte)).is_err() {
        return place;
    }
    let (mut reader, mut bytes) = (BufReader::new(file), Vec::new());
    while let Ok(read) = reader.read_until(b'\n', &mut bytes) {
        if !bytes.ends_with(b"\n") {
            break;
        }
        if let Ok(text) = std::str::from_utf8(&bytes) {
            line(place.line, text);
        }
        place = Place { byte: place.byte + read as u64, line: place.line + 1 };
        bytes.clear();
    }
    place
}

//! What fills a conversation's context window. The program writes that down
//! with each request to the model, in the conversation's own database, so it
//! can also be read of a conversation that does not run.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

use super::transcript::{self, Kind};
use super::{calls, conversations, CONTEXT_WINDOW};

/// As of the last request to the model. None before the first one, and when an
/// older release wrote the conversation.
pub fn window(account: &Path, conversation: &str) -> Option<Value> {
    if !conversations::is_id(conversation) {
        return None;
    }
    let written = written(&account.join("antigravity-cli/conversations").join(format!("{conversation}.db"))).unwrap_or_else(|error| {
        tracing::debug!(%error, "could not read what fills an Antigravity CLI conversation's context window");
        None
    })?;
    let said = transcript::of(&conversations::brain(account, conversation)).map(|record| Said::of(&record)).unwrap_or_default();
    Some(drawn(&written, &said))
}

/// What the program wrote about its last request to the model.
fn written(database: &Path) -> rusqlite::Result<Option<Written>> {
    let Some(mut address) = database.is_file().then(|| reqwest::Url::from_file_path(database).ok()).flatten() else { return Ok(None) };
    // A plain read makes the files of a write-ahead log beside a database that
    // has none, and leaves them there.
    let logged = database.with_extension("db-wal").exists();
    address.set_query(Some(if logged { "mode=ro" } else { "immutable=1" }));
    let database = Connection::open_with_flags(address.as_str(), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI)?;
    let mut requests = database.prepare("SELECT data FROM gen_metadata ORDER BY idx DESC")?;
    let mut requests = requests.query([])?;
    while let Some(request) = requests.next()? {
        if let Some(written) = request.get_ref(0)?.as_blob().ok().and_then(Written::read) {
            return Ok(Some(written));
        }
    }
    Ok(None)
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Written {
    used: u64,
    /// Where the program replaces the conversation with a summary.
    limit: u64,
    groups: Vec<Group>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Group {
    name: String,
    /// None is what the program does not sort, such as what a client adds to
    /// the system prompt.
    kind: Option<u64>,
    tokens: u64,
    parts: Vec<(String, u64)>,
}

/// The conversation itself, whose parts are its steps.
const MESSAGES: Option<u64> = Some(7);

impl Written {
    /// A request is a protocol buffer. These field numbers are the ones of
    /// agy 1.6.5, where the window is `chat_model.chat_start_metadata
    /// .context_window_metadata`.
    fn read(request: &[u8]) -> Option<Self> {
        let window = [1, 9, 10].into_iter().try_fold(request, |message, field| Fields(message).bytes(field))?;
        let shown = Fields(window).bytes(3)?;
        let groups: Vec<_> = Fields(shown).every(1).map(Group::read).filter(|group| group.tokens > 0).collect();
        let used = Fields(window).number(1).or_else(|| Fields(shown).number(2)).filter(|used| *used > 0)?;
        (!groups.is_empty()).then(|| Self { used, limit: Fields(window).number(4).unwrap_or_default(), groups })
    }
}

impl Group {
    fn read(group: &[u8]) -> Self {
        let fields = || Fields(group);
        let part = |part| (Fields(part).text(1), Fields(part).number(3).unwrap_or_default());
        Self { name: fields().text(1), kind: fields().number(2), tokens: fields().number(4).unwrap_or_default(), parts: fields().every(5).map(part).collect() }
    }

    /// What the screens call it, with the tokens of each name.
    fn pieces(&self) -> Vec<(&str, u64)> {
        let name = match self.kind {
            Some(1) => "System prompt",
            Some(2) => "System tools",
            Some(4) => "MCP tools",
            Some(5) => "Skills",
            Some(6) => "Subagents",
            MESSAGES => "Messages",
            _ => {
                let appended = self.parts.iter().filter(|(part, _)| part == "acp_system_prompt").map(|(_, tokens)| tokens).sum();
                let name = if self.kind.is_some() && !self.name.is_empty() { &self.name } else { "System prompt" };
                return vec![("Appended system prompt", appended), (name, self.tokens.saturating_sub(appended))];
            }
        };
        vec![(name, self.tokens)]
    }
}

/// The fields of a protocol buffer message, each with its number. The first
/// that is cut off or not understood ends them.
#[derive(Clone, Copy)]
struct Fields<'a>(&'a [u8]);

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    Fixed,
}

impl<'a> Fields<'a> {
    fn varint(&mut self) -> Option<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let (byte, rest) = self.0.split_first()?;
            self.0 = rest;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    fn take(&mut self, length: u64) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(usize::try_from(length).ok()?)?;
        self.0 = rest;
        Some(taken)
    }

    fn number(self, wanted: u64) -> Option<u64> {
        self.into_iter().find_map(|(number, field)| match field {
            Field::Number(value) if number == wanted => Some(value),
            _ => None,
        })
    }

    fn every(self, wanted: u64) -> impl Iterator<Item = &'a [u8]> {
        self.into_iter().filter_map(move |(number, field)| match field {
            Field::Bytes(bytes) if number == wanted => Some(bytes),
            _ => None,
        })
    }

    fn bytes(self, wanted: u64) -> Option<&'a [u8]> {
        self.every(wanted).next()
    }

    fn text(self, wanted: u64) -> String {
        self.bytes(wanted).map(|text| String::from_utf8_lossy(text).into_owned()).unwrap_or_default()
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = (u64, Field<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let key = self.varint()?;
        let field = match key & 7 {
            0 => Field::Number(self.varint()?),
            1 => self.take(8).map(|_| Field::Fixed)?,
            2 => {
                let length = self.varint()?;
                Field::Bytes(self.take(length)?)
            }
            5 => self.take(4).map(|_| Field::Fixed)?,
            _ => return None,
        };
        Some((key >> 3, field))
    }
}

/// What the transcript adds to the numbers.
#[derive(Default)]
struct Said {
    model: Option<String>,
    /// The tool of each step that is a tool's result.
    tools: HashMap<i64, String>,
}

impl Said {
    fn of(record: &Path) -> Self {
        let (mut said, shortened) = (Self::default(), transcript::is_shortened(record));
        let mut called = Vec::new().into_iter();
        for step in transcript::steps(record) {
            match step.kind() {
                Kind::Answer => {
                    called = step.calls(shortened).into_iter();
                    said.model = Some(step.model().0.to_string()).filter(|model| !model.is_empty()).or(said.model);
                }
                Kind::Result => said.tools.extend(called.next().map(|(_, name, input)| (step.index(), calls::call(&name, input).name))),
                _ => {}
            }
        }
        said
    }
}

/// The shape the screens draw.
fn drawn(written: &Written, said: &Said) -> Value {
    let window = (CONTEXT_WINDOW as u64).max(written.used);
    let pieces = written.groups.iter().flat_map(Group::pieces);
    let pieces: Vec<_> = heaviest(pieces).into_iter().map(|(name, tokens)| json!({"name": name, "tokens": tokens, "share": tokens as f64 / window as f64})).collect();
    let forgets_at = Some(written.limit).filter(|limit| (1..window).contains(limit));
    json!({
        "model": said.model, "used": written.used, "window": window, "free": window - written.used,
        "percent": written.used as f64 * 100.0 / window as f64, "forgetsAt": forgets_at, "pieces": pieces,
        "spare": [], "waiting": [], "inside": inside(written, said), "memory": [], "servers": [],
    })
}

/// What the messages are made of. Each is named by the number and the type of
/// its step.
fn inside(written: &Written, said: &Said) -> Option<Value> {
    let (mut typed, mut model, mut results, mut told, mut carried, mut rest) = (0, 0, 0, 0, 0, 0);
    let mut by_tool = Vec::new();
    for (name, tokens) in written.groups.iter().filter(|group| group.kind == MESSAGES).flat_map(|group| &group.parts) {
        let (step, kind) = name.split_once(": ").unwrap_or(("", name));
        *match kind {
            "USER_INPUT" => &mut typed,
            "PLANNER_RESPONSE" => &mut model,
            "GENERIC" => {
                by_tool.extend(step.parse().ok().and_then(|step: i64| said.tools.get(&step)).map(|tool| (tool.as_str(), *tokens)));
                &mut results
            }
            "SYSTEM_MESSAGE" => &mut told,
            "CHECKPOINT" => &mut carried,
            _ => &mut rest,
        } += tokens;
    }
    let total = typed + model + results + told + carried + rest;
    let weights = |of: Vec<(&str, u64)>| heaviest(of).into_iter().map(|(name, tokens)| json!({"name": name, "tokens": tokens})).collect::<Vec<_>>();
    (total > 0).then(|| json!({
        "written": model, "typed": typed, "calls": 0, "answers": results, "attachments": told, "carried": carried, "rest": rest, "total": total,
        "byTool": weights(by_tool), "byAttachment": weights(vec![("System messages", told)]),
    }))
}

/// Each name once with all its tokens, the most tokens first.
fn heaviest<'a>(of: impl IntoIterator<Item = (&'a str, u64)>) -> Vec<(&'a str, u64)> {
    let mut all: Vec<(&str, u64)> = Vec::new();
    for (name, tokens) in of.into_iter().filter(|(_, tokens)| *tokens > 0) {
        match all.iter_mut().find(|(known, _)| *known == name) {
            Some((_, sum)) => *sum += tokens,
            None => all.push((name, tokens)),
        }
    }
    all.sort_by_key(|(_, tokens)| std::cmp::Reverse(*tokens));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONVERSATION: &str = "0b5a7c1e-3a53-4f0e-9d55-6f0c0a3f2a11";

    fn varint(mut value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        while value > 0x7f {
            out.push(value as u8 | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
        out
    }

    fn number(field: u64, value: u64) -> Vec<u8> {
        [varint(field << 3), varint(value)].concat()
    }

    fn nested(field: u64, value: impl AsRef<[u8]>) -> Vec<u8> {
        [&varint(field << 3 | 2), &varint(value.as_ref().len() as u64), value.as_ref()].concat()
    }

    fn group(name: &str, kind: Option<u64>, parts: &[(&str, u64)]) -> Vec<u8> {
        let parts_written = parts.iter().map(|(part, tokens)| nested(5, [nested(1, part), number(3, *tokens)].concat()));
        let total = parts.iter().map(|(_, tokens)| tokens).sum();
        let kind = kind.map(|kind| number(2, kind)).unwrap_or_default();
        nested(1, [nested(1, name), kind, number(4, total), parts_written.collect::<Vec<_>>().concat()].concat())
    }

    /// A request with fields of every wire type around the ones that are read.
    fn request(used: u64, groups: &[Vec<u8>]) -> Vec<u8> {
        let window = [number(1, used), nested(3, groups.concat()), number(4, 512_000)].concat();
        let fixed = [varint(20 << 3 | 1), vec![0; 8], varint(21 << 3 | 5), vec![0; 4]].concat();
        nested(1, [fixed, nested(4, number(2, 1200)), nested(9, nested(10, window))].concat())
    }

    fn account(requests: &[Vec<u8>], steps: &[Value]) -> tempfile::TempDir {
        let account = tempfile::tempdir().unwrap();
        let folder = account.path().join("antigravity-cli/conversations");
        std::fs::create_dir_all(&folder).unwrap();
        let database = Connection::open(folder.join(format!("{CONVERSATION}.db"))).unwrap();
        database.execute_batch("CREATE TABLE gen_metadata (idx integer, data blob, size integer NOT NULL DEFAULT 0, PRIMARY KEY (idx))").unwrap();
        for (idx, data) in requests.iter().enumerate() {
            database.execute("INSERT INTO gen_metadata (idx, data) VALUES (?1, ?2)", rusqlite::params![idx as i64, data]).unwrap();
        }
        let logs = conversations::brain(account.path(), CONVERSATION).join(".system_generated/logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("transcript.jsonl"), steps.iter().map(|step| format!("{step}\n")).collect::<String>()).unwrap();
        account
    }

    #[test]
    fn the_messages_are_split_by_who_wrote_them_and_by_tool() {
        let messages = group("Chat Messages", Some(7), &[
            ("0: USER_INPUT", 50), ("1: PLANNER_RESPONSE", 40), ("2: GENERIC", 300), ("3: GENERIC", 20), ("4: SYSTEM_MESSAGE", 7),
            ("5: PLANNER_RESPONSE", 40), ("6: GENERIC", 30), ("7: CHECKPOINT", 900), ("8: ERROR_MESSAGE", 3),
        ]);
        let read = json!({"name": "read_file", "args": {"Path": "/a"}});
        let steps = [
            json!({"step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT"}),
            json!({"step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "model": "gemini-4-neon-high", "tool_calls": [read, {"name": "run_command", "args": {}}]}),
            json!({"step_index": 2, "source": "MODEL", "type": "GENERIC"}),
            json!({"step_index": 3, "source": "MODEL", "type": "GENERIC"}),
            json!({"step_index": 4, "source": "SYSTEM", "type": "SYSTEM_MESSAGE"}),
            json!({"step_index": 5, "source": "MODEL", "type": "PLANNER_RESPONSE", "tool_calls": [read]}),
            json!({"step_index": 6, "source": "MODEL", "type": "GENERIC"}),
        ];
        let account = account(&[request(1390, &[messages])], &steps);
        let window = window(account.path(), CONVERSATION).unwrap();
        assert_eq!(window["inside"], json!({
            "typed": 50, "written": 80, "calls": 0, "answers": 350, "attachments": 7, "carried": 900, "rest": 3, "total": 1390,
            "byTool": [{"name": "Read", "tokens": 330}, {"name": "Bash", "tokens": 20}],
            "byAttachment": [{"name": "System messages", "tokens": 7}],
        }));
        assert_eq!((&window["model"], &window["free"]), (&json!("gemini-4-neon"), &json!(1_048_576 - 1390)));
    }

    #[test]
    fn a_group_that_is_new_to_atelier_is_shown_by_its_name() {
        let groups = [group("Hooks", Some(12), &[("a", 5)]), group("", None, &[("acp_system_prompt", 9), ("other", 2)]), group("System Prompt", Some(1), &[("identity", 1)])];
        let account = account(&[request(17, &groups)], &[]);
        let window = window(account.path(), CONVERSATION).unwrap();
        let pieces: Vec<_> = window["pieces"].as_array().unwrap().iter().map(|piece| (piece["name"].as_str().unwrap(), piece["tokens"].as_u64().unwrap())).collect();
        assert_eq!(pieces, [("Appended system prompt", 9), ("Hooks", 5), ("System prompt", 3)]);
        assert_eq!(window["inside"], Value::Null, "nothing was said yet");
    }

    #[test]
    fn the_last_request_that_can_be_read_counts() {
        let of = |used| request(used, &[group("Tools", Some(2), &[("read_file", used)])]);
        let mut cut = of(30);
        cut.truncate(cut.len() - 9);
        let account = account(&[of(10), of(20), cut, nested(1, number(2, 4)), vec![0xff; 40], Vec::new()], &[]);
        assert_eq!(window(account.path(), CONVERSATION).unwrap()["used"], 20);
    }

    #[test]
    fn a_conversation_without_the_record_has_none() {
        let account = account(&[], &[]);
        assert_eq!(window(account.path(), CONVERSATION), None);
        assert_eq!(window(account.path(), "9e0c5e6e-91a4-4f0b-8c49-0e8a4f1b6f22"), None);
        assert_eq!(window(account.path(), "../conversations/x"), None);
        std::fs::write(account.path().join(format!("antigravity-cli/conversations/{CONVERSATION}.db")), "not a database").unwrap();
        assert_eq!(window(account.path(), CONVERSATION), None);
    }
}

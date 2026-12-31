//! Lossless ACP session updates translated once into Atelier's canonical events.

use super::super::protocol::{record_event_id, Event, EventKind};
use super::super::store::CATALOGUE_BUILD;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::provider_cli::lines::{self, Audience, Family, Line};
use crate::provider_cli::failure::{Kind, SAME_RESET};
use crate::provider_cli::reader::{AgentUsage, Ended, LeftRunning, Reader, Report, Run, Said, Standing, TokenTally, Turn, Working};
use crate::provider_cli::tasks;
use crate::provider_cli::tools::{self, Call};
use crate::provider_cli::Failure;
use crate::workbench::provider_messages::AUTH_REQUIRED;

/// How long an agent that began a turn itself, and never says when it is over,
/// may say nothing before the turn counts as over.
const QUIET: Duration = Duration::from_secs(10);

/// A content block as words, for the four ACP kinds that are words.
///
/// Text is itself. A link to a resource is the link: the user can follow
/// it, and the machine note this used to become — the block's JSON under
/// "ACP sent resource_link content" — is not something anyone can follow.
/// A resource carried whole is its text under the name of where it came
/// from, fenced, because a file quoted into a message is not the speaker's
/// prose. Images and sound are not words; `content_image` takes the
/// ones it can draw and the rest stay notes (bw-t26l.20).
pub fn content_words(content: &Value) -> Option<String> {
    match content["type"].as_str() {
        Some("text") => content["text"].as_str().map(str::to_string),
        Some("resource_link") => {
            let uri = content["uri"].as_str().filter(|uri| !uri.is_empty())?;
            let name = content["title"]
                .as_str()
                .or_else(|| content["name"].as_str())
                .filter(|name| !name.is_empty())
                .unwrap_or(uri);
            Some(format!("[{name}]({uri})"))
        }
        Some("resource") => {
            let resource = &content["resource"];
            let text = resource["text"].as_str()?;
            match resource["uri"].as_str().filter(|uri| !uri.is_empty()) {
                Some(uri) => Some(format!("{uri}\n\n```\n{text}\n```")),
                None => Some(format!("```\n{text}\n```")),
            }
        }
        _ => None,
    }
}

/// The call a permission request is about, as far as the agent says.
#[derive(Default)]
pub struct Asking {
    /// The call that started the subagent that asks. None when the chat asks.
    pub sent_by: Option<String>,
    pub call: Option<Call>,
    /// The plan to approve, when the call is one.
    pub plan: Option<String>,
}

/// A message while it is written.
#[derive(Default)]
struct Written {
    role: String,
    /// The call that started the subagent that says it.
    under: Option<String>,
    /// As the agent sent it, and as much of it as was sent on.
    raw: String,
    shown: String,
}

pub struct AcpNormalizer {
    /// What reads the agent's own additions, and the provider it is for.
    reader: Option<(String, Box<dyn Reader>)>,
    serial: u64,
    namespace_generated_ids: bool,
    turn_finished: bool,
    waiting_for_agents: bool,
    outcome: Value,
    prompt_generation: u64,
    /// When the current turn began: the user sending this chat something,
    /// or the agent starting a turn of its own. A provider record that says
    /// the reply ended before then is about the reply before (bw-1fw6).
    prompted_at: Option<DateTime<Utc>>,
    /// Whether the agent says it is at work, as it said last: none while it
    /// never has. Only the agent changes this. It says each once, when it
    /// changes, so an agent that goes straight on from our prompt to work of
    /// its own says nothing in between.
    at_work: Option<bool>,
    /// When the agent answered the prompt whose turn still goes on, and the
    /// stop reason it gave.
    answered: Option<(DateTime<Utc>, Value)>,
    /// The turn that is going has no prompt of ours behind it, or none that
    /// still waits for its answer. An agent may wake when a background command
    /// ends or a wakeup fires, or go on with that after its answer, so the
    /// request lease that stands for every other turn is not there to say it
    /// is going: the chat read Ready while it ran thirty-seven commands.
    unprompted: bool,
    /// The turn the agent began itself is over once it has been quiet
    /// ([`Turn::AtWork`]).
    ends_when_quiet: bool,
    /// The user stopped the chat and has sent nothing since.
    halted: bool,
    /// The agent was told to end the turn that is open now.
    told_to_end: bool,
    /// When the agent was last seen at work in such a turn.
    seen_at_work: Option<Instant>,
    event_serial: Cell<u64>,
    stream_id: String,
    active_messages: HashMap<String, (String, String)>,
    message_text: HashMap<String, Written>,
    /// What the agent said at the top level in this turn, message by message,
    /// so a turn that said nothing but its limit can be read as refused.
    turn_said: Vec<(String, String)>,
    root_assistant_messages: HashSet<String>,
    /// How many of a message's finished visuals have already been sent on.
    ///
    /// Per message, because a widget is drawn from an event and the fence in
    /// the words is only how it was written: no event, no image, just the
    /// JSON in a code block. They used to be read at the end of the TURN, and
    /// an agent's turn runs as long as it keeps working — the manager watched
    /// three of them sit as raw JSON on their screen while the turn that wrote
    /// them went on for another hour (2026-09-04). A block closes when its
    /// closing fence arrives, which is the moment it can be drawn.
    visuals_said: HashMap<String, (usize, usize)>,
    active_thinking: HashMap<String, String>,
    started_messages: HashSet<String>,
    open_tools: HashSet<String>,
    /// The chat's own calls, newest last, so the state can name the one in
    /// flight. `open_tools` answers whether a call is open and is a set, which
    /// cannot say which of two is the one the user is watching.
    running_calls: Vec<String>,
    /// The last standing published for the chat itself, so an unchanged one is
    /// not written again on every ping.
    said_standing: Option<(String, Option<String>, Option<Value>)>,
    /// What a provider's own signal last said the turn is doing ("Retrying",
    /// "Compacting"), until the turn's standing next changes. Kept as a fact
    /// for the status decision, which publishes it (bw-1fw6).
    signal_standing: Option<Value>,
    /// The compactions this session has open, oldest first, by ACP id.
    ///
    /// A list rather than a flag because `compaction_update` is an upsert keyed
    /// by `compactionId` and the terminal update names which one ended; a flag
    /// would let the first of two overlapping runs end both. Empty is the
    /// ordinary case and means no compaction is running.
    compactions: Vec<String>,
    /// How many of a call's images have already been sent on.
    ///
    /// A tool's content arrives whole on every ping, not as a delta, so a call
    /// that answers with a screenshot and then keeps running would send the
    /// same screenshot again on each update and once more on the close.
    tool_images: HashMap<String, usize>,
    /// Each running command's terminal, kept whole across the pings that
    /// describe it. See {@link AcpNormalizer::terminal_of}.
    terminals: HashMap<String, Value>,
    tool_starts: HashMap<String, Value>,
    subagent_tools: HashSet<String>,
    /// The subagents that go on after the call that started them.
    deferred_agents: HashSet<String>,
    agent_tools: HashMap<String, String>,
    agent_names: HashMap<String, String>,
    task_agents: HashMap<String, String>,
    unbound_agents: Vec<String>,
    /// What each subagent said, message by message, with the message's id.
    agent_words: HashMap<String, Vec<(String, String)>>,
    agent_doing: HashMap<String, String>,
    left_running: HashSet<String>,
    /// The calls that may go on after the turn, as the work each one is then.
    outlive_turn: HashMap<String, LeftRunning>,
    /// The runs of workflows that go on, as they were last told.
    runs: HashMap<String, Run>,
    /// The subagents that are over with the turn, whatever they said.
    end_with_turn: HashSet<String>,
    /// The rows the user stopped. Their agent may tell of another ending.
    stopped: HashSet<String>,
    /// Somebody asks again and again how far the workflows are.
    follows: bool,
    /// The checklist as it was last sent on.
    checklist: Vec<Value>,
    /// The plan this turn may end with, and the call that made it.
    turn_plan: Option<(String, String)>,
    agent_reports: HashMap<String, (String, String)>,
    active_signals: HashMap<String, String>,
    /// The window of the last limit that named one, and when it resets.
    named_limit: Option<(String, DateTime<Utc>)>,
    suppress_local_user: bool,
    menu: Value,
    shared_commands: Vec<Value>,
    shared_library: Value,
    cwd: PathBuf,
    /// The folder of the account this chat runs on.
    account: PathBuf,
    /// The agent's own id of the chat, once it has said something in it.
    chat: Option<String>,
    /// What the subagents did by the chat's record, where the chat is read
    /// from that ({@link AcpNormalizer::on_record}).
    reports: HashMap<String, Report>,
    cumulative_usage: TokenTally,
    agent_usage: HashMap<String, TokenTally>,
}

impl Default for AcpNormalizer {
    fn default() -> Self {
        Self {
            reader: None,
            serial: 0,
            namespace_generated_ids: false,
            turn_finished: false,
            waiting_for_agents: false,
            outcome: json!({"state":"idle","label":"Ready"}),
            prompt_generation: 0,
            prompted_at: None,
            at_work: None,
            answered: None,
            unprompted: false,
            ends_when_quiet: false,
            halted: false,
            told_to_end: false,
            seen_at_work: None,
            event_serial: Cell::new(0),
            stream_id: uuid::Uuid::new_v4().to_string(),
            active_messages: HashMap::new(),
            message_text: HashMap::new(),
            turn_said: Vec::new(),
            root_assistant_messages: HashSet::new(),
            visuals_said: HashMap::new(),
            active_thinking: HashMap::new(),
            started_messages: HashSet::new(),
            open_tools: HashSet::new(),
            running_calls: Vec::new(),
            said_standing: None,
            signal_standing: None,
            compactions: Vec::new(),
            tool_images: HashMap::new(),
            terminals: HashMap::new(),
            tool_starts: HashMap::new(),
            subagent_tools: HashSet::new(),
            deferred_agents: HashSet::new(),
            agent_tools: HashMap::new(),
            agent_names: HashMap::new(),
            task_agents: HashMap::new(),
            unbound_agents: Vec::new(),
            agent_words: HashMap::new(),
            agent_doing: HashMap::new(),
            left_running: HashSet::new(),
            outlive_turn: HashMap::new(),
            runs: HashMap::new(),
            end_with_turn: HashSet::new(),
            stopped: HashSet::new(),
            follows: false,
            checklist: Vec::new(),
            turn_plan: None,
            agent_reports: HashMap::new(),
            active_signals: HashMap::new(),
            named_limit: None,
            suppress_local_user: false,
            shared_commands: vec![],
            shared_library: Value::Null,
            menu: json!({"commands":[],"skills":[],"models":[],"efforts":[],"permissionModes":[],"collaborationModes":[],"agentDefinitions":[],"agentControls":[],"configOptions":[]}),
            cwd: PathBuf::from("."),
            account: PathBuf::new(),
            chat: None,
            reports: HashMap::new(),
            cumulative_usage: TokenTally::default(),
            agent_usage: HashMap::new(),
        }
    }
}

impl AcpNormalizer {
    pub fn shared_library(&mut self, library: &super::super::library::Snapshot) {
        self.shared_commands = library.commands();
        self.shared_library = json!({"revision":library.revision,"items":library.items.iter().map(|r| json!({"id":r.item.id,"name":r.item.name,"kind":r.item.kind,"source":r.source,"state":r.state,"automatic":r.item.automatic})).collect::<Vec<_>>()});
    }

    fn merge_shared_commands(&mut self) {
        let mut commands = self.menu["commands"].as_array().cloned().unwrap_or_default();
        commands.retain(|c| !c["name"].as_str().is_some_and(|name| name.starts_with("skill:")));
        commands.extend(self.shared_commands.clone());
        self.menu["commands"] = json!(commands);
        if !self.shared_library.is_null() { self.menu["sharedLibrary"] = self.shared_library.clone(); }
    }
    pub fn new(cwd: PathBuf) -> Self {
        Self {
            cwd,
            ..Self::default()
        }
    }

    pub fn on_account(&mut self, folder: PathBuf) {
        self.account = folder;
    }

    /// The agent's own id of the chat, from before its first prompt on. A chat
    /// that is read from its record has none.
    pub fn in_chat(&mut self, provider: &str, chat: &str) {
        if self.chat.as_deref() != Some(chat) {
            self.chat = Some(chat.to_string());
            let account = self.account.clone();
            self.reader(provider).kept_in(&account, chat);
        }
    }

    /// Who works for a row in the list of subagents now.
    pub fn working(&mut self, provider: &str, row: &str) -> Working {
        self.reader(provider).working(row)
    }

    /// Whether this row is a workflow that is not over.
    pub fn runs_workflow(&self, row: &str) -> bool {
        self.runs.contains_key(row)
    }

    /// Whether a workflow began that has to be followed. It is said once, until
    /// none is left to follow.
    pub fn begins_to_follow(&mut self, provider: &str) -> bool {
        let begins = !self.follows && self.reader(provider).follows();
        self.follows |= begins;
        begins
    }

    /// The news of the workflows that are followed, while the agent may say
    /// nothing. None when they are over.
    pub fn follow(&mut self, session_id: &str, provider: &str) -> Option<Vec<Event>> {
        self.follows = self.reader(provider).follows();
        if !self.follows {
            return None;
        }
        let runs = self.reader(provider).followed();
        Some(runs.iter().flat_map(|run| self.run(session_id, provider, &Value::Null, run)).collect())
    }

    /// The user stopped these rows.
    pub fn were_stopped(&mut self, rows: &[String]) {
        self.stopped.extend(rows.iter().cloned());
    }

    /// What the subagents did, by the call that started each one, for the turn
    /// that ends next.
    pub fn on_record(&mut self, reports: HashMap<String, Report>) {
        self.reports = reports;
    }

    /**
     * Which subagent a call belongs to and which server it goes to, for
     * permission requests.
     *
     * A question arrives on a request of its own rather than in the update
     * stream, but it is stamped with the same call the subagent's work is, so
     * it is the same join and it is made the same way — a subagent's first act
     * is often the one it has to ask about, and a question that waited for the
     * work to prove the binding would be drawn before the binding existed,
     * naming nobody (bw-t26l.20).
     */
    pub fn asking(&mut self, provider: &str, request: &Value) -> Asking {
        let mut said = self.reader(provider).read(&request["toolCall"]);
        // The path of a file under the chat's folder is shown from that folder.
        if let Some(tools::Call { title: Some(title), input, .. }) = &mut said.call {
            if let Some(file) = input["file_path"].as_str() {
                let from_folder = Path::new(file).strip_prefix(&self.cwd).ok().and_then(Path::to_str).filter(|path| !path.is_empty());
                if let Some((action, path)) = title.strip_suffix(file).zip(from_folder) {
                    *title = format!("{action}{path}");
                }
            }
        }
        Asking { sent_by: self.parent_tool_call(request, &said), call: said.call, plan: said.plan }
    }

    /// The reader of this chat's agent, made when it first says something. An
    /// agent whose provider is no longer here is read as plain ACP.
    fn reader(&mut self, provider: &str) -> &mut dyn Reader {
        if self.reader.as_ref().is_none_or(|(known, _)| known != provider) {
            let mut reader = crate::provider_cli::reader_of(provider);
            if let Some(chat) = &self.chat {
                reader.kept_in(&self.account, chat);
            }
            self.reader = Some((provider.to_string(), reader));
        }
        self.reader.as_mut().expect("made above").1.as_mut()
    }

    pub fn seed_usage(&mut self, cost: Option<&Value>) {
        if let Some(cost) = cost.filter(|cost| cost["kind"] == "tokens") {
            self.cumulative_usage = TokenTally::cost(cost);
        }
    }

    /// An agent's process that goes on with a stored transcript. Its first
    /// generated ID must not collide with the first one in that transcript.
    pub fn namespace_generated_ids(&mut self) {
        self.namespace_generated_ids = true;
    }

    fn turn_usage(&mut self, provider: &str, raw: &Value) -> Option<(TokenTally, &'static str)> {
        self.reader(provider)
            .spent(raw)
            .or_else(|| raw["usage"].is_object().then(|| (TokenTally::prompt(&raw["usage"]), "acp-prompt")))
    }

    /// Whether the chat's total grew by what a subagent used so far.
    fn add_agent_usage(&mut self, agent_id: &str, usage: &AgentUsage) -> bool {
        let now = TokenTally { total: usage.tokens.max(0), ..usage.kinds.clone() };
        let previous = self.agent_usage.entry(agent_id.to_string()).or_default();
        if now.total <= previous.total {
            return false;
        }
        let new = now.since(previous);
        *previous = now;
        self.cumulative_usage.delegated = self.cumulative_usage.delegated.saturating_add(new.total);
        if !usage.in_prompt_usage {
            self.cumulative_usage.add(&new);
        }
        !usage.in_prompt_usage
    }

    /// The same, as the event that tells the chat.
    fn agent_cost(&mut self, session_id: &str, provider: &str, raw: &Value, agent_id: &str, usage: &AgentUsage) -> Option<Event> {
        self.add_agent_usage(agent_id, usage).then(|| {
            self.envelope(session_id, provider, raw, json!({"type":"cost","cost":self.cumulative_usage.value(),"source":"acp-subagent"}))
        })
    }

    /// Replace the negotiated catalogues, keeping the ones the agent announces
    /// on its own.
    ///
    /// Models, efforts, modes and config options come back from `session/new`
    /// and from every option change, so a menu built out of those answers is
    /// the whole truth about them. Commands and skills arrive by a different
    /// road: the agent publishes them in its own `available_commands_update`,
    /// which the adapters send a beat after the session exists. A menu built
    /// here carries neither -- `menu_fields` writes `[]` for both -- so
    /// replacing wholesale erased a catalogue that had just landed. The `/`
    /// menu was then empty for the rest of the chat and every command typed
    /// into it was refused as "not available in this provider" (bw-rwce.1).
    /// Whoever announced last wins, in both directions. Answers with the
    /// merged menu, which is what a caller must record.
    pub fn set_menu(&mut self, menu: Value) -> Value {
        let told_by = self.menu[CATALOGUE_BUILD].clone();
        let announced = ["commands", "skills"].map(|field| (field, self.menu[field].clone()));
        self.menu = menu;
        if !told_by.is_null() {
            self.menu[CATALOGUE_BUILD] = told_by;
        }
        for (field, catalogue) in announced {
            let replaced_by_nothing = self.menu[field]
                .as_array()
                .is_none_or(|list| list.is_empty());
            if replaced_by_nothing && !catalogue.is_null() {
                self.menu[field] = catalogue;
            }
        }
        self.merge_shared_commands();
        self.menu.clone()
    }

    /// The CLI build this agent runs, said with each menu it announces: the
    /// lists are that build's, whatever has been installed since.
    pub fn told_by(&mut self, build: Option<String>) {
        if let Some(build) = build {
            self.menu[CATALOGUE_BUILD] = json!(build);
        }
    }

    fn menu_event(&mut self, session_id: &str, provider: &str, raw: &Value) -> Event {
        self.merge_shared_commands();
        let mut menu = self.menu.clone();
        menu["type"] = json!("session.menu");
        self.envelope(session_id, provider, raw, menu)
    }

    fn next_id(&mut self, stem: &str) -> String {
        self.serial += 1;
        if self.namespace_generated_ids {
            format!("acp-{stem}-{}-{}", self.stream_id, self.serial)
        } else {
            format!("acp-{stem}-{}", self.serial)
        }
    }

    fn opaque_note(
        &mut self,
        session_id: &str,
        provider: &str,
        raw: &Value,
        kind: &str,
        text: String,
        body: &Value,
    ) -> Event {
        let note_id = self.next_id("note");
        self.envelope(session_id, provider, raw, json!({
            "type":"note","noteId":note_id,"rank":"detail","kind":kind,
            "text":text,"body":serde_json::to_string(body).unwrap_or_default(),"family":Family::Breathing,"audience":Audience::Machine
        }))
    }

    /// Kept in the chat for its count of compactions, and not drawn: its state
    /// said that one was going.
    fn compacted_note(&mut self, session_id: &str, provider: &str, raw: &Value) -> Event {
        let note_id = self.next_id("note");
        self.envelope(session_id, provider, raw, json!({
            "type":"note","noteId":note_id,"rank":"detail","kind":lines::COMPACTED,
            "text":"The chat was compacted.","body":Value::Null,"family":Family::Memory,"audience":Audience::Machine
        }))
    }

    fn envelope(&self, session_id: &str, provider: &str, raw: &Value, mut event: Value) -> Event {
        let ordinal = self.event_serial.get() + 1;
        self.event_serial.set(ordinal);
        let object = event.as_object_mut().expect("canonical event is an object");
        object.insert("sessionId".into(), json!(session_id));
        object.insert("seq".into(), json!(0));
        object.insert(
            "at".into(),
            json!(Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
        );
        object.insert(
            "providerEvent".into(),
            json!({
                "provider": provider,
                "threadId": raw.get("sessionId"),
                "eventId": format!("{}:{ordinal}:{}", self.stream_id, record_event_id(raw)),
                "delivery": "live",
                "transport": "acp"
            }),
        );
        serde_json::from_value(event).expect("normalizer only emits typed WBP events")
    }

    /// The places a call says it touched, or null when it names none.
    ///
    /// A path and an optional line, which is exactly what the row already knows
    /// how to draw: `PathChip` makes an address clickable and `EditPath` takes
    /// a line with it. Anything without a readable path is dropped rather than
    /// drawn as an empty chip.
    fn locations(update: &Value) -> Value {
        let places = update["locations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|place| {
                let path = place["path"].as_str().filter(|path| !path.is_empty())?;
                Some(json!({"path":path, "line":place["line"]}))
            })
            .collect::<Vec<_>>();
        if places.is_empty() { Value::Null } else { json!(places) }
    }

    /// A content block as an image, drawn from the block itself or from a
    /// resource carried whole whose bytes are an image. Anything else — sound,
    /// a PDF, a blob of an unnamed kind — has no drawing here and stays a note.
    fn content_image(content: &Value) -> Option<(String, String)> {
        let (mime, data, uri) = match content["type"].as_str() {
            Some("image") => (
                content["mimeType"].as_str().unwrap_or("image/png"),
                content["data"].as_str().unwrap_or_default(),
                content["uri"].as_str().unwrap_or_default(),
            ),
            Some("resource") => {
                let resource = &content["resource"];
                let mime = resource["mimeType"].as_str().unwrap_or_default();
                if !mime.starts_with("image/") {
                    return None;
                }
                (
                    mime,
                    resource["blob"].as_str().unwrap_or_default(),
                    resource["uri"].as_str().unwrap_or_default(),
                )
            }
            _ => return None,
        };
        if data.is_empty() && !uri.starts_with("data:") {
            return None;
        }
        let data_url = if uri.starts_with("data:") {
            uri.to_string()
        } else {
            format!("data:{mime};base64,{data}")
        };
        Some((mime.to_string(), data_url))
    }

    fn display_text(value: &Value) -> String {
        match value {
            Value::Null => String::new(),
            Value::String(text) => text.clone(),
            Value::Array(rows) => rows
                .iter()
                .map(Self::display_text)
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            Value::Object(row) => row
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    row.get("content")
                        .map(Self::display_text)
                        .filter(|text| !text.is_empty())
                })
                .unwrap_or_else(|| serde_json::to_string(value).unwrap_or_default()),
            _ => value.to_string(),
        }
    }

    fn complete_message(
        &mut self,
        session_id: &str,
        provider: &str,
        raw: &Value,
        id: String,
        stop_reason: Value,
    ) -> Vec<Event> {
        let (words, machine, plans) = self.show(provider, &id, true);
        let mut events = Vec::new();
        if !words.is_empty() {
            events.push(self.envelope(session_id, provider, raw, json!({"type":"text.delta","messageId":id,"text":words})));
        }
        let mut ended = json!({"type":"message.completed","messageId":id,"stopReason":stop_reason});
        if let Some(machine) = machine {
            ended["machine"] = json!(machine);
        }
        events.push(self.envelope(session_id, provider, raw, ended));
        for (index, markdown) in plans.iter().enumerate() {
            events.push(self.envelope(session_id, provider, raw, json!({
                "type":"plan.proposed","proposalId":format!("{id}:plan:{index}"),"markdown":markdown,"actions":[]
            })));
        }
        let text = self.message_text.remove(&id).unwrap_or_default().shown;
        if !self.root_assistant_messages.remove(&id) || text.is_empty() {
            return events;
        }
        self.turn_said.push((id.clone(), text.clone()));
        // No reading of the words for a condition here. An answer is an
        // answer: this ran over the text of every completed message the agent
        // spoke, so an answer that merely MENTIONED signing in, or a model
        // being unavailable, or a context window, was filed as that condition
        // — blocking, at that, for the first of the three — and the projection
        // then took the answer off the page and drew the notice in its place.
        // The manager, with three such answers on screen and each one replaced
        // by a banner naming something that had not happened: "normal agent
        // messages (non-tool calls) should never be categorized". They are not,
        // now. Whether the turn failed is read when it ends, by the adapter
        // ({@link turn_failure}) or off the error (bw-7pfr).
        events.extend(self.visuals(session_id, provider, raw, &id, &text));
        self.visuals_said.remove(&id);
        events
    }

    /// What a message shows now that it did not before, and when it is `over`
    /// what its words turned out to be.
    fn show(&mut self, provider: &str, id: &str, over: bool) -> (String, Option<Line>, Vec<String>) {
        // Out of the map while the reader has the text: the reader is made on
        // its first use and borrows the whole normalizer.
        let Some(mut message) = self.message_text.remove(id) else {
            return (String::new(), None, Vec::new());
        };
        let read = self.reader(provider).message(&message.role, &message.raw, over);
        // Words already sent are not taken back.
        let words = read.text.strip_prefix(message.shown.as_str()).unwrap_or_default().to_string();
        let (machine, plans) = (read.machine, read.plans);
        message.shown.push_str(&words);
        if let Some(under) = message.under.as_deref().filter(|_| !words.is_empty()) {
            // What an asynchronous subagent says is kept, not announced: it is still
            // running, and the chat carrying on around it says nothing about
            // whether it is done. The manager speaking again used to be read as the
            // subagent being over, which is a guess, and on a real chat it was wrong
            // about one run in five — the subagent answered afterwards and the card
            // was left saying "I'll read both files." The subagent's own terminal
            // state ends it when there is one; otherwise the end of the turn does
            // (bw-t26l.20).
            if self.subagent_tools.contains(under) {
                self.deferred_agents.insert(under.to_string());
            }
            // Everything said under a subagent, kept whether or not the
            // subagent is still on the books. A native subagent's ending and
            // its own last words race, and the ending wins about half the
            // time: told only what had been said by then, the card
            // announced "I'll read both files" as the answer to a question
            // about two files (bw-t26l.20).
            let said = self.agent_words.entry(under.to_string()).or_default();
            match said.last_mut().filter(|(message, _)| message == id) {
                Some((_, so_far)) => so_far.push_str(&words),
                None => said.push((id.to_string(), words.clone())),
            }
        }
        self.message_text.insert(id.to_string(), message);
        (words, machine, plans)
    }

    /// Everything a subagent said, with one blank line between its messages:
    /// run together they read as one sentence that never was. None while it
    /// said nothing.
    fn words_of(&self, agent: &str) -> Option<String> {
        let said: Vec<&str> = self.agent_words.get(agent)?.iter().map(|(_, words)| words.as_str()).collect();
        (!said.is_empty()).then(|| said.join("\n\n"))
    }

    /// Messages the agent gave up, as if it had never begun them.
    fn take_back(&mut self, session_id: &str, provider: &str, raw: &Value, ids: &[String]) -> Vec<Event> {
        let mut events = Vec::new();
        for id in ids.iter().map(|id| format!("acp-{id}")) {
            self.active_messages.retain(|_, (_, open)| *open != id);
            self.active_thinking.retain(|_, open| *open != id);
            self.message_text.remove(&id);
            self.root_assistant_messages.remove(&id);
            self.started_messages.remove(&id);
            self.visuals_said.remove(&id);
            self.turn_said.retain(|(message, _)| *message != id);
            for said in self.agent_words.values_mut() {
                said.retain(|(message, _)| *message != id);
            }
            events.push(self.envelope(session_id, provider, raw, json!({"type":"message.retracted","messageId":id})));
        }
        events
    }

    /// The finished visuals in what a message has said, each sent on once.
    ///
    /// Called on every chunk and again when the message ends, so a widget is
    /// drawn the moment its closing fence lands rather than whenever the turn
    /// that wrote it happens to stop. The count of what has already been sent
    /// is what keeps the second call from drawing them all again; a block
    /// cannot un-close, so counting is enough and nothing has to be compared.
    fn visuals(
        &mut self,
        session_id: &str,
        provider: &str,
        raw: &Value,
        id: &str,
        text: &str,
    ) -> Vec<Event> {
        let mut events = Vec::new();
        let (widgets_said, comparisons_said) = self.visuals_said.get(id).copied().unwrap_or((0, 0));
        let widgets = crate::workbench::media::widget_specs(text);
        let comparisons = crate::workbench::media::comparison_specs(text, &self.cwd);
        for widget in widgets.iter().skip(widgets_said) {
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"widget","messageId":id,"widget":widget}),
            ));
        }
        for comparison in comparisons.iter().skip(comparisons_said) {
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"image.compare","messageId":id,"comparison":comparison}),
            ));
        }
        self.visuals_said
            .insert(id.to_string(), (widgets.len(), comparisons.len()));
        events
    }

    fn plan_items(entries: &Value) -> Vec<Value> {
        entries
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(index, entry)| {
                let text = entry["content"].as_str()?.to_string();
                let id = entry["id"]
                    .as_str()
                    .or_else(|| entry.pointer("/_meta/id").and_then(Value::as_str))
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("acp-plan-{index}-{}", record_event_id(entry)));
                let status = match entry["status"].as_str() {
                    Some("in_progress") => "in_progress",
                    Some("completed") => "completed",
                    _ => "pending",
                };
                Some(json!({"id":id,"text":text,"status":status}))
            })
            .collect()
    }

    /// The chat shows one checklist, and it is not a subagent's.
    fn todo(&mut self, session_id: &str, provider: &str, raw: &Value, said: &Said, items: &[Value]) -> Vec<Event> {
        if self.parent_tool_call(raw, said).is_some() {
            return Vec::new();
        }
        vec![self.envelope(session_id, provider, raw, json!({"type":"todo","items":items,"acp":raw["update"]}))]
    }

    fn plan_update(&mut self, session_id: &str, provider: &str, raw: &Value, said: &Said) -> Vec<Event> {
        let plan = &raw["update"]["plan"];
        match plan["type"].as_str() {
            Some("items") => self.todo(session_id, provider, raw, said, &Self::plan_items(&plan["entries"])),
            Some("markdown") => {
                vec![self.envelope(session_id, provider, raw, json!({
                "type":"plan.proposed","proposalId":plan["planId"],"markdown":plan["content"],
                "actions":[],"acp":raw["update"]
            }))]
            }
            Some("file") => {
                let uri = plan["uri"].as_str().unwrap_or_default();
                vec![self.envelope(
                    session_id,
                    provider,
                    raw,
                    json!({
                        "type":"plan.proposed","proposalId":plan["planId"],
                        "markdown":format!("[Open plan]({uri})"),"actions":[],"acp":raw["update"]
                    }),
                )]
            }
            _ => vec![self.opaque_note(
                session_id,
                provider,
                raw,
                "acp/plan-update",
                "ACP sent an unsupported plan representation".to_string(),
                plan,
            )],
        }
    }

    /// What a turn that did not simply end has to say for itself.
    ///
    /// ACP names five stop reasons and only `end_turn` means the work is
    /// done. Of the rest, `refusal` the spec asks in so many words to be
    /// reflected in the UI — the prompt and everything after it is left out
    /// of the next one, so a reader who is not told will retype it and get
    /// nothing — and the two ceilings stop a turn in the middle of its work.
    /// Read as a condition of the turn rather than as a failure, because
    /// nothing broke: the agent answered, and the answer was that it stopped.
    /// `cancelled` says only that the user's own stop button worked, so it
    /// passes without a notice (bw-t26l.20).
    fn stop_reason_signal(raw: &Value) -> Option<Value> {
        let (kind, detail) = match raw["stopReason"].as_str()? {
            "refusal" => (
                "refusal",
                "The agent declined to continue. This prompt and everything after it \
                 will not be part of the next one.",
            ),
            "max_tokens" => (
                "turn_limit",
                "The turn stopped at the model's token limit before it was finished.",
            ),
            "max_turn_requests" => (
                "turn_limit",
                "The turn stopped at the provider's limit on requests in one turn.",
            ),
            _ => return None,
        };
        Some(json!({
            "id":format!("condition:{kind}"), "kind":kind, "phase":"active",
            "severity":"error", "scope":"turn", "detail":detail,
            "retryAt":Value::Null, "action":Value::Null
        }))
    }

    /// What an error the provider refused with says went wrong.
    ///
    /// The code is read first: a JSON-RPC error has a `code`, a `message` and
    /// `data`, and only the code is ACP's own. -32000 has one meaning, and the
    /// message beside it can be terse, empty or in any language. ACP has no
    /// code for a usage limit, a rate limit or a retry, so the rest is in the
    /// provider's words and its adapter reads them.
    ///
    /// Only an error is read this way. An answer that talks about a limit is an
    /// answer (bw-7pfr).
    ///
    /// One reading for every refusal, whether it ended a turn or stopped the
    /// chat from starting: a sign-in that ended while a chat was closed is
    /// refused when the chat is set up again, not in a turn.
    pub fn refusal(provider: &str, error: &Value) -> Option<Failure> {
        let said = Self::acp_error_reads(error);
        if error["code"].as_i64() == Some(i64::from(AUTH_REQUIRED)) {
            let text = if said.trim().is_empty() { "This provider needs you to sign in." } else { &said };
            return Some(Failure::new(Kind::SignIn, text).blocking());
        }
        crate::provider_cli::reader_of(provider).failure(&said)
    }

    /// The error as a sentence, for the user who gets no better account.
    ///
    /// The crate's own `Display` is no use here and never was: it prints the
    /// message and then the whole of `data`, pretty-printed, and this sentence
    /// is drawn in the chat. The neutral core owns the wording; what arrives
    /// here is the object, deliberately, so the code reaches it too
    /// (bw-m15v.3).
    fn acp_error_reads(error: &Value) -> String {
        crate::workbench::provider_messages::in_plain_words(
            error["code"].as_i64().unwrap_or_default() as i32,
            error["message"].as_str().unwrap_or_default(),
            error.get("data"),
        )
    }

    /// A limit met again is often told with less: only the answer to a prompt is
    /// looked into (`CliAdapter::after_turn`), and a chat's background work
    /// wakes it into the same limit. It keeps the window it was first told with.
    fn same_limit(&mut self, signal: &mut Value) {
        let Some(at) = signal["retryAt"].as_str().and_then(|at| at.parse::<DateTime<Utc>>().ok()) else { return };
        if signal["kind"] != "usage_limit" {
            return;
        }
        if let Some(window) = signal["window"].as_str() {
            self.named_limit = Some((window.to_string(), at));
        } else if let Some((window, first)) = self.named_limit.as_ref().filter(|(_, first)| (at - *first).abs() <= SAME_RESET) {
            signal["window"] = json!(window);
            signal["retryAt"] = json!(first.to_rfc3339());
        }
    }

    fn record_signal(&mut self, signal: &Value) {
        if let (Some(id), Some(kind)) = (signal["id"].as_str(), signal["kind"].as_str()) {
            self.active_signals.insert(id.to_string(), kind.to_string());
        }
    }

    fn resolve_signals(&mut self, session_id: &str, provider: &str, raw: &Value) -> Vec<Event> {
        std::mem::take(&mut self.active_signals)
            .into_iter()
            .map(|(id, kind)| {
                self.envelope(
                    session_id,
                    provider,
                    raw,
                    json!({
                        "type":"provider.message","signal":{
                            "id":id,"kind":kind,"phase":"resolved","severity":"info","scope":"turn"
                        }
                    }),
                )
            })
            .collect()
    }

    fn session_info(&mut self, session_id: &str, provider: &str, raw: &Value, said: &Said) -> Vec<Event> {
        // Metadata has the same ownership as messages and tools. A subagent's
        // status, cycle or settings cannot alter the parent's turn, even if
        // the subagent has finished and this notification arrived late. Subagent
        // lifecycle is carried by the shared subagent updates instead.
        if self.parent_tool_call(raw, said).is_some() {
            return Vec::new();
        }
        let update = &raw["update"];
        let mut events = Vec::new();
        if !self.turn_finished && said.turn == Some(Turn::WaitsForAgents) {
            self.waiting_for_agents = true;
            // The parent's result ended its answer, not its subagents' lanes.
            events.extend(self.complete_answer(session_id, provider, raw, &Value::Null));
            events.extend(self.says_standing(session_id, provider, raw));
        }
        let at_work = said.at_work();
        self.at_work = at_work.or(self.at_work);
        match at_work {
            // It says when it is over, so being quiet does not end it.
            Some(true) if self.unprompted => self.ends_when_quiet = false,
            // With no prompt of ours open, this is a turn the agent began
            // itself.
            Some(true) if !self.suppress_local_user => self.begin_own_turn(false),
            // A prompt of ours ends with its answer, and one that waits for
            // its subagents sees one of these per followup. A standing that
            // ends the turn also says how it ended (`agent_standing`).
            Some(false) if self.unprompted && said.standing.is_none() => {
                let end = self.over(raw);
                events.extend(self.finish_turn(session_id, provider, &end));
            }
            _ => {}
        }
        if let Some(signal) = said.failure.as_ref().map(Failure::signal) {
            self.record_signal(&signal);
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"provider.message","signal":signal}),
            ));
        }
        if let Some(note) = &said.note {
            events.push(self.opaque_note(session_id, provider, raw, &note.kind, note.text.clone(), &note.body));
        }
        events.extend(self.told(session_id, provider, raw, said));
        if said.retrying && !self.turn_finished {
            // Whatever the chat does next is said again after this.
            self.said_standing = Some(("thinking".into(), Some("Retrying".into()), None));
            self.signal_standing = Some(json!({"state":"thinking", "label":"Retrying"}));
            events.push(self.envelope(session_id, provider, raw, json!({"type":"session.state","state":"thinking","label":"Retrying"})));
        }
        if let Some(standing) = said.standing {
            events.extend(self.agent_standing(session_id, provider, raw, standing));
        }
        // A title or a clock, either alone. ACP's one activity timestamp rides
        // on this notification (`SessionInfoUpdate.updatedAt`), and an agent
        // that reports the clock without renaming the chat used to have it
        // dropped on the floor here — the app then had nowhere left to learn
        // when a chat was worked in except the provider's own files, which is
        // exactly the provider-specific reading ACP is meant to replace
        // (bw-t26l.22).
        if update["title"].is_string() || update["updatedAt"].is_string() {
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({
                    "type":"session.pinned","permissionMode":Value::Null,"model":Value::Null,
                    "effort":Value::Null,"collaborationMode":Value::Null,"title":update["title"],
                    "updatedAt":update["updatedAt"],"acp":update
                }),
            ));
        }
        // Where the turn is is a fact for the status and nothing for the record:
        // two of them a turn would each leave a note saying metadata changed.
        if events.is_empty() && matches!(said.turn, None | Some(Turn::WaitsForAgents)) {
            events.push(self.opaque_note(
                session_id,
                provider,
                raw,
                "acp/session-info",
                "ACP updated provider session metadata".to_string(),
                update,
            ));
        }
        events
    }

    /// The end of a turn by the agent's word that it rests. The accounting is
    /// the prompt's answer's, before this or after it.
    fn over(&self, raw: &Value) -> Value {
        let mut end = raw.clone();
        end["stopReason"] = self.answered.as_ref().map_or_else(|| json!("end_turn"), |(_, reason)| reason.clone());
        end["_meta"] = Value::Null;
        end
    }

    /// The agent's program saying what the whole chat is doing.
    fn agent_standing(&mut self, session_id: &str, provider: &str, raw: &Value, said: Standing) -> Vec<Event> {
        let Standing { state, label, ends_turn } = said;
        let mut events = Vec::new();
        if ends_turn && self.turn_is_open() {
            let end = self.over(raw);
            events.extend(self.finish_turn(session_id, provider, &end));
            if state != "idle" {
                self.outcome = json!({"state":state,"label":label});
                if let Some(last) = events.last_mut() {
                    last.fields.insert("state".into(), json!(state));
                    last.fields.insert("label".into(), json!(label));
                }
            }
            return events;
        }
        // Ready is only believed when there is no turn to contradict it. A
        // state this build has no word for lands there, and so does a chat
        // that was only filed: over a turn still going it stopped the clock,
        // dropped the row out of the working list, and left nothing after it to
        // put either right (bw-xfb4).
        if (!self.turn_finished || !said.works()) && (state != "idle" || !self.turn_is_open()) {
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"session.state","state":state,"label":label,"acp":raw["update"]}),
            ));
        }
        events
    }

    /// The name of a call: the agent's own where it says one, else the title.
    fn tool_name(update: &Value, said: &Said) -> String {
        said.call.as_ref().map_or_else(|| update["title"].as_str().unwrap_or("Tool"), |call| &call.name).to_string()
    }

    fn tool_title(update: &Value, said: &Said) -> Value {
        said.call.as_ref().and_then(|call| call.title.as_ref()).map_or_else(|| update["title"].clone(), |title| json!(title))
    }

    /// What a call is, for an agent that names its tools in prose.
    ///
    /// Some agents put their tool's own name on every call, and every sentence
    /// rule downstream dispatches on that name. Others send a human title
    /// instead — "Editing files", or the command itself — so the name
    /// the rules were handed matched nothing, and the row fell all the way to
    /// the raw form: the arguments as a `key: value` dump under the word
    /// "asked", with no verb, no mark and no colour, beside another chat that
    /// said "Read part of provider.rs" for the very same work (bw-rg6p).
    ///
    /// ACP already says what a call IS, and the arguments say what it was
    /// given. Between them a call can be named the way the rules expect,
    /// without asking the agent to change anything.
    ///
    /// Only when the pieces are really there. A name guessed for a call whose
    /// arguments have not arrived yet would trade the agent's own title — and
    /// that title carries the search terms, the path, the whole command — for
    /// a sentence that says less than it did. Where nothing can be read
    /// honestly the call keeps its title, and `acpKind` still gives the row
    /// its mark.
    fn call_named_by_acp(kind: Option<&str>, input: &Value, locations: &Value) -> Option<&'static str> {
        let said = |key: &str| input[key].as_str().is_some_and(|value| !value.is_empty());
        let a_place = said("file_path")
            || said("path")
            || said("notebook_path")
            || locations
                .pointer("/0/path")
                .and_then(Value::as_str)
                .is_some_and(|path| !path.is_empty());
        match kind? {
            "execute" if said("command") => Some(tools::BASH),
            "read" if a_place => Some(tools::READ),
            "edit" if a_place => Some(tools::EDIT),
            "search" if said("query") => Some(tools::WEB_SEARCH),
            "search" if said("pattern") => Some(tools::GREP),
            "fetch" if said("url") => Some(tools::WEB_FETCH),
            _ => None,
        }
    }

    /// Read a call the agent left in prose as the call it is.
    ///
    /// The path is copied to the key the rules read it by. An agent may send a
    /// read as `path`, and the file a call touched arrives more often in
    /// `locations` than in the arguments at all, so a row named `Read` with
    /// neither would say "Read a file" about a file it could name.
    fn read_as_a_known_call(started: &mut Value) {
        let Some(name) =
            Self::call_named_by_acp(started["acpKind"].as_str(), &started["input"], &started["locations"])
        else {
            return;
        };
        started["name"] = json!(name);
        if !matches!(name, tools::READ | tools::EDIT) || started["input"]["file_path"].is_string() {
            return;
        }
        let path = started["input"]["path"]
            .as_str()
            .map(str::to_string)
            .or_else(|| {
                started["locations"]
                    .pointer("/0/path")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        if let (Some(path), Some(input)) = (path, started["input"].as_object_mut()) {
            input.insert("file_path".into(), json!(path));
        }
    }

    /// The arguments a call was made with, always as an object.
    ///
    /// ACP announces a `tool_call` before it knows what the call was given:
    /// `rawInput` is absent on the opening notification for most agents and
    /// arrives later on a `tool_call_update`. The wire contract says a started
    /// call carries `input` as an object, and every reader downstream — the
    /// title rules, the language of a row, the cards a call puts forward —
    /// reads a key off it without asking whether it is there. Handing the
    /// absence straight through wrote `"input": null` into the record and took
    /// the whole transcript down on the first row that had no arguments yet
    /// (bw-t26l.20).
    fn tool_input(&self, update: &Value, said: &Said) -> Value {
        let given = said.call.as_ref().map_or(&update["rawInput"], |call| &call.input);
        let mut input = if given.is_object() { given.clone() } else { json!({}) };
        // A wait that names no subagent is for the only one there is.
        let waits = said.call.as_ref().is_some_and(|call| call.name == tools::WAIT_FOR_AGENT);
        if waits && input["to"].is_null() && self.subagent_tools.len() == 1 {
            if let Some(agent) = self.subagent_tools.iter().next() {
                input["to"] = json!(self.agent_names.get(agent).unwrap_or(agent));
            }
        }
        input
    }

    fn parent_tool_call(&mut self, raw: &Value, said: &Said) -> Option<String> {
        let thread = raw["sessionId"].as_str().unwrap_or("root");
        match (&said.workflow_agent, &said.parent_call) {
            (Some(agent), _) => Some(agent.clone()),
            (None, Some(call)) => Some(self.agent_for_call(call.clone())),
            (None, None) => self.agent_tools.get(thread).cloned(),
        }
    }

    /**
     * Which subagent a call belongs to, for a native subagent whose call
     * the SDK never announced.
     *
     * A subagent may arrive twice over: once as `subagent_spawned`, which
     * names a session of its own, and then as work stamped with the call that
     * started it — a call for which no `tool_call` is ever sent. The two
     * strings are different and nothing in either update joins them, so read
     * by the agent's id the subagent's pane opened on nothing
     * (measured against a real chat, 2026-09-03: agent `a631a0e9…`, rows
     * stamped `toolu_01KzuX…`). The join is only stated at the end, with the
     * finished call ([`Said::started_agent`]), which is far too late for the
     * rows already drawn.
     *
     * So an unannounced call, arriving while exactly one spawned agent is
     * unclaimed, IS that agent's call. Where more than one is out at once the
     * guess would be a coin toss, and it is not made: those rows keep the call
     * they came with, as they did before, until the finished call says which
     * was which.
     */
    fn agent_for_call(&mut self, call: String) -> String {
        if let Some(agent) = self.task_agents.get(&call) {
            return agent.clone();
        }
        let announced = self.open_tools.contains(&call)
            || self.tool_starts.contains_key(&call)
            || self.subagent_tools.contains(&call);
        if announced || self.unbound_agents.len() != 1 {
            return call;
        }
        let agent = self.unbound_agents.remove(0);
        self.task_agents.insert(call, agent.clone());
        agent
    }

    /**
     * The line on a subagent row saying what the subagent is doing now.
     *
     * Nothing in the stream states it. A `tool_call_update` for a `Task` that
     * is still running carries an empty content list, so the summary built
     * from that content is the empty string and the line is never drawn —
     * measured on 2026-09-03, where every one of a turn's seven in-flight
     * updates summarised to nothing and a subagent that ran for four minutes
     * said not a word about itself (bw-t26l.20).
     *
     * What the SDK does send is the subagent's own work, each piece stamped with
     * the call that sent it: the command it just started, the sentence it just
     * wrote. Those are what this line is built from, so it says only things
     * the subagent actually did.
     *
     * One fact, two rows. The same words go to the call in the transcript and
     * to the row in the panel beside it, because two accounts of one subagent
     * that disagree are worse than one.
     */
    /// What the chat itself is doing this second, in the words of its own call.
    ///
    /// A command in flight is named by the command; anything else by the title
    /// the row already draws. Capped, because this is a line on a screen and a
    /// heredoc pasted into a shell call is a page of one.
    fn call_says(started: &Value) -> Option<String> {
        let said = started["input"]["command"]
            .as_str()
            .or_else(|| started["title"].as_str())
            .or_else(|| started["name"].as_str())?
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if said.is_empty() {
            return None;
        }
        Some(match said.char_indices().nth(200) {
            Some((cut, _)) => format!("{}…", &said[..cut]),
            None => said,
        })
    }

    /// The call itself — its tool and its arguments — for the screen to say in
    /// its own words.
    ///
    /// The screen has one sentence for every call it knows, written for the
    /// card the call already draws in the transcript ("Running Python: import
    /// time; time.sleep(45)"). Sent the command instead, the line under that
    /// card said the wire's words for the same call while the card said the
    /// app's, an inch apart. The manager: "the status message doesn't use the
    /// same classifer that the cards use" (bw-gci9).
    ///
    /// So what travels is what the call IS, and the words stay where the words
    /// are written. `detail` beside it is the floor for a screen that cannot
    /// place this tool — it says something true either way.
    ///
    /// Strings are truncated on the way out: this ends up on one line of a
    /// status, and a `Write` call's argument is a whole file.
    fn call_named(started: &Value) -> Option<Value> {
        let name = started["name"].as_str()?;
        if name.is_empty() {
            return None;
        }
        Some(json!({"name":name,"input":Self::cut_short(&started["input"])}))
    }

    /// The same arguments with no string in them longer than a line.
    fn cut_short(value: &Value) -> Value {
        match value {
            Value::String(said) => match said.char_indices().nth(200) {
                Some((cut, _)) => Value::String(format!("{}…", &said[..cut])),
                None => value.clone(),
            },
            Value::Array(rows) => Value::Array(rows.iter().map(Self::cut_short).collect()),
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(key, field)| (key.clone(), Self::cut_short(field)))
                    .collect(),
            ),
            _ => value.clone(),
        }
    }

    /// Which of our own standings the chat is in, read off what is open.
    ///
    /// A call in flight outranks the words around it: an agent that says "let
    /// me check" and then runs a two-minute build is running the build, and
    /// that is the fact the user is waiting on. Thinking outranks answering
    /// for the same reason — the words have stopped arriving.
    ///
    /// `None` is this declining to claim anything, which is what every moment
    /// outside a turn is. The turn's own beginning and end are published by the
    /// driver and are not this reading's to overrule.
    fn standing_now(&self) -> Option<(&'static str, Option<String>, Option<Value>)> {
        // Compaction takes precedence over every other state.
        // Nothing runs during a compaction, so the newest call and the last
        // open thought are both from before it began; read in the ordinary
        // order they would name a step that is over and hold a stale command
        // card up for the two minutes the fold actually takes (bw-ryh3.1).
        if !self.compactions.is_empty() {
            return Some(("compacting", None, None));
        }
        if self.waiting_for_agents {
            return Some(("waiting_for_agents", None, None));
        }

        if let Some(started) = self
            .running_calls
            .iter()
            .rev()
            .find_map(|id| self.tool_starts.get(id))
        {
            return Some((
                "running_tool",
                Self::call_says(started),
                Self::call_named(started),
            ));
        }
        if !self.active_thinking.is_empty() {
            return Some(("thinking", None, None));
        }
        if !self.root_assistant_messages.is_empty() {
            return Some(("streaming", None, None));
        }
        None
    }

    /// Whether a turn of this chat's is still going.
    ///
    /// Read off the standing this stream last published, which is set the first
    /// time a turn does anything and cleared when the turn ends. Asked by
    /// everything that would otherwise write "Ready" over work in progress — a
    /// chat drawn as finished in the middle of a turn stops its clock, drops it
    /// out of the working list, and has nothing after it to put it right.
    pub fn turn_is_open(&self) -> bool {
        !self.turn_finished && (self.suppress_local_user || self.unprompted || self.said_standing.is_some())
    }

    pub fn request_is_active(&self, requests: &super::super::status::Requests) -> bool {
        requests.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|generation| self.owns_prompt(*generation))
    }

    /// Whether something stands behind the open turn: our prompt's request, or
    /// the agent's word that it is at work. A turn the agent began has no
    /// request; it ends when the agent says that it rests, failing that on the
    /// record ending its reply (status::resolve), with the process, or by the
    /// agent being quiet where it says neither ([`Turn::AtWork`]).
    pub fn turn_is_owned(&self, requests: &super::super::status::Requests) -> bool {
        !self.turn_finished
            && (self.request_is_active(requests)
                || self.at_work == Some(true)
                || (self.unprompted && !self.has_gone_quiet()))
    }

    /// The user stopped the chat. It is stopped until the next message.
    pub fn halt(&mut self) {
        self.halted = true;
        self.told_to_end = self.turn_is_open();
    }

    /// The turn before this agent failed. The chat says so until the next
    /// message.
    pub fn failed_before(&mut self, label: &Value) {
        self.outcome = json!({"state":"errored","label":label});
    }

    /// Whether the agent began a turn by itself in a stopped chat. It is said
    /// once for each.
    pub fn woke_after_stop(&mut self) -> bool {
        let woke = self.halted && !self.told_to_end && self.turn_is_open();
        self.told_to_end |= woke;
        woke
    }

    /// The agent waits for the user, which is not being quiet.
    pub fn waits_for_the_user(&mut self) {
        self.seen_at_work = Some(Instant::now());
    }

    fn has_gone_quiet(&self) -> bool {
        self.ends_when_quiet
            && self.compactions.is_empty()
            && self.running_calls.iter().all(|call| self.outlive_turn.contains_key(call))
            && self.seen_at_work.is_none_or(|at| at.elapsed() >= QUIET)
    }

    /// A turn that begins with no prompt of ours behind it.
    fn begin_own_turn(&mut self, ends_when_quiet: bool) {
        self.unprompted = true;
        self.ends_when_quiet = ends_when_quiet;
        self.seen_at_work = Some(Instant::now());
        self.signal_standing = None;
        self.turn_finished = false;
        self.waiting_for_agents = false;
        self.prompted_at = Some(Utc::now());
    }

    /// Open a turn for work that comes while none is open.
    ///
    /// The turn after one that failed or was cancelled can begin with nothing
    /// but its first words or its first call, because an agent that goes
    /// straight on does not say again that it is at work. An agent that says
    /// nothing of its turns, or that says it rests and works all the same,
    /// begins one with a call. Words alone are not enough there: they may be
    /// the last of the turn before.
    fn notice_work(&mut self, raw: &Value, said: &Said) {
        let update = &raw["update"];
        let kind = update["sessionUpdate"].as_str().unwrap_or_default();
        let compaction = said.compaction.as_ref().or((kind == "compaction_update").then_some(update));
        let open = self.suppress_local_user || self.unprompted;
        if (open && !self.ends_when_quiet)
            || (compaction.is_none() && !matches!(kind, "agent_message_chunk" | "agent_thought_chunk" | "tool_call" | "tool_call_update"))
            || self.parent_tool_call(raw, said).is_some()
        {
            return;
        }
        if open {
            self.seen_at_work = Some(Instant::now());
            return;
        }
        let over = matches!(compaction.unwrap_or(update)["status"].as_str(), Some("completed" | "failed" | "cancelled"));
        let new_call = kind == "tool_call" && !self.tool_starts.contains_key(update["toolCallId"].as_str().unwrap_or_default());
        if self.at_work == Some(true) && kind != "tool_call_update" && !(compaction.is_some() && over) {
            self.begin_own_turn(false);
        } else if said.turn == Some(Turn::AtWork) {
            self.begin_own_turn(true);
        } else if self.turn_finished && !over && (compaction.is_some() || new_call) {
            tracing::warn!(update = kind, "the agent works in no turn it told of");
            self.begin_own_turn(true);
        }
    }

    pub fn runtime_facts(&self, connected: bool, pending_answer: bool, requests: &super::super::status::Requests) -> super::super::status::RuntimeFacts {
        let turn_open = self.turn_is_owned(requests);
        super::super::status::RuntimeFacts {
            connected,
            turn_open,
            pending_answer,
            prompted_at: self.prompted_at,
            at_work: self.at_work == Some(true) && !self.waiting_for_agents,
            answered_at: self.answered.as_ref().map(|(at, _)| *at),
            activity: self.signal_standing.clone().or_else(|| self.standing_now().map(|(state, detail, call)| json!({
                "state":state, "label":Value::Null, "detail":detail, "call":call
            }))),
            // An open turn has no outcome yet, and the one before says nothing
            // about it.
            outcome: if self.halted {
                json!({"state":"stopped","label":"Stopped","cancelled":true})
            } else if self.turn_is_open() {
                json!({"state":"idle","label":"Ready"})
            } else { self.outcome.clone() },
        }
    }

    /// The chat saying what it is doing, whenever that changes.
    ///
    /// Before this, one `session.state` was written when the prompt was sent —
    /// `streaming`, labelled "Working" — and the next one came when the turn
    /// ENDED. Everything in between arrived as its own event and touched the
    /// standing not at all, so a chat reading a file, running a build and
    /// thinking about the result drew one word for all three, for as long as
    /// the turn lasted. The manager, of the ported build: "now it only says
    /// 'working'. we ned to fix it so it actually says what the agent is
    /// doing" (bw-xfb4).
    ///
    /// No word is published with it. The screen's own vocabulary has one for
    /// each of these standings already (`chat-state.ts`, OWN_WORD) and four
    /// screens draw it; a word invented here would be a fifth opinion. What
    /// this adds is the part the screen cannot know: which call is in flight.
    fn says_standing(&mut self, session_id: &str, provider: &str, raw: &Value) -> Vec<Event> {
        if self.turn_finished {
            return Vec::new();
        }
        let Some((state, detail, call)) = self.standing_now() else {
            return Vec::new();
        };
        let standing = (state.to_string(), detail.clone(), call.clone());
        if self.said_standing.as_ref() == Some(&standing) {
            return Vec::new();
        }
        self.said_standing = Some(standing);
        self.signal_standing = None;
        vec![self.envelope(
            session_id,
            provider,
            raw,
            json!({
                "type":"session.state","state":state,"label":Value::Null,
                "detail":detail.map(Value::from).unwrap_or(Value::Null),
                "call":call.unwrap_or(Value::Null)
            }),
        )]
    }

    fn doing_now(
        &mut self,
        session_id: &str,
        provider: &str,
        raw: &Value,
        under: &str,
        said: &str,
    ) -> Vec<Event> {
        // Only while the call is still going: once it is over, what the subagent
        // did is in its answer, and a present tense beside a finished row is a
        // stale guess (bw-7ks.22.2).
        if !self.subagent_tools.contains(under) || !self.open_tools.contains(under) {
            return Vec::new();
        }
        // Its last line, not its first: a message arrives a piece at a time and
        // the piece before this one is already behind the user.
        let Some(line) = said
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .next_back()
        else {
            return Vec::new();
        };
        // Said again is not news. A subagent's message is re-read on every delta,
        // and a row that re-announces the same sentence eight times costs the
        // reader a redraw each time to say nothing.
        if self.agent_doing.get(under).is_some_and(|last| last == line) {
            return Vec::new();
        }
        self.agent_doing.insert(under.to_string(), line.to_string());
        // No clock and no totals: this ping knows none, and a reader that took
        // its zeros for a count would wind the row's own clock back to nothing.
        vec![
            self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"tool.progress","toolCallId":under,"seconds":0,"summary":line,"status":"in_progress"}),
            ),
            self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"agent.progress","agentId":under,"seconds":0,"tokens":0,"calls":0,"doing":line}),
            ),
        ]
    }

    /**
     * One command's terminal, kept whole across the pings that describe it.
     *
     * ACP says a tool call can BE a command by carrying
     * `{"type":"terminal","terminalId":…}` instead of words. Who holds that
     * terminal decides how it is read:
     *
     * - **This client holds it** (`terminal/create`). Then every ping arrives
     *   already complete, read first-hand off the process before it reached
     *   here (`with_terminal_output`), and there is nothing to assemble.
     * - **The agent holds it**, because that provider runs its own shell.
     *   Then the facts arrive scattered ([`Said::terminal`]), and measured on
     *   2026-09-04 they arrive in three separate messages: the terminal is
     *   NAMED on the pending call, what it printed comes on an update with no
     *   content at all, and the exit code comes on the close, by which time the
     *   output is no longer available again.
     *
     * So the pieces are remembered per call and merged, newest reading first,
     * and a ping that carries less than the one before it does not take
     * anything away. Read on its own, the close said a command with no command
     * line, no output and an exit code — which is exactly what the screen drew
     * the first time this was tried against a live chat (bw-t26l.20).
     *
     * The command line and the directory come from the call's own start, which
     * is the only message that ever states them.
     */
    fn terminal_of(&mut self, id: &str, said: &Said, content: Option<&Value>) -> Value {
        let Some(mut run) = content.cloned().or_else(|| {
            said.terminal.is_some().then(|| json!({"type":"terminal","terminalId":id,"command":"","cwd":"",
                    "output":"","truncated":false,"exitCode":Value::Null,"signal":Value::Null,
                    "seconds":0.0,"running":true}))
        }) else {
            // Nothing about a terminal in this message. What is already known
            // still stands: an update that says only "still going" is not an
            // update that says the output has gone away.
            return self.terminals.get(id).cloned().unwrap_or(Value::Null);
        };
        if let Some(printed) = said.terminal.as_ref().and_then(|terminal| terminal.printed.as_ref()) {
            run["output"] = json!(printed);
        }
        if let Some(exit) = said.terminal.as_ref().and_then(|terminal| terminal.exit.as_ref()) {
            run["exitCode"] = exit.code.clone();
            run["signal"] = exit.signal.clone();
            run["running"] = json!(false);
        }
        let started = self.tool_starts.get(id);
        let empty = |value: &Value| value.as_str().unwrap_or_default().is_empty();
        // The command the call was made with wins whenever it is known, even
        // over one already written down: a pending Bash call arrives titled
        // `Terminal` with no arguments at all, and the real command line comes
        // a message later. Taken as a fallback in the order they arrive, the
        // placeholder got there first and stayed — `$ Terminal` sat over a
        // running grid where `$ sleep 40` belonged (measured, 2026-09-04).
        let told = started.and_then(|start| start["input"]["command"].as_str());
        if let Some(command) = told.filter(|command| !command.is_empty()) {
            run["command"] = json!(command);
        } else if empty(&run["command"]) {
            let command = started
                .and_then(|start| start["title"].as_str())
                .unwrap_or_default();
            run["command"] = json!(command);
        }
        if empty(&run["cwd"]) {
            if let Some(cwd) = started.and_then(|start| start["input"]["cwd"].as_str()) {
                run["cwd"] = json!(cwd);
            }
        }
        if let Some(before) = self.terminals.get(id) {
            if empty(&run["output"]) {
                run["output"] = before["output"].clone();
                run["truncated"] = before["truncated"].clone();
            }
            for told in ["command", "cwd"] {
                if empty(&run[told]) {
                    run[told] = before[told].clone();
                }
            }
            if run["seconds"].as_f64().unwrap_or_default() <= 0.0 {
                run["seconds"] = before["seconds"].clone();
            }
        }
        self.terminals.insert(id.to_string(), run.clone());
        run
    }

    /**
     * Work the chat handed to the background, which nothing else on the wire
     * ever mentions again.
     *
     * A backgrounded shell command and a launched workflow reach the user as
     * ordinary tool calls that simply COMPLETE: the call is over the moment the
     * work is handed off, and every later update about it — the SDK's
     * `<task-notification>` — is injected into its prompt queue, where ACP
     * never carries it. Read as a plain call, a chat that left a build running
     * and a chat that ran one to the end look identical the second the call
     * closes, and the panel that exists to say what a chat has out there had
     * nothing on it (bw-t26l.20).
     *
     * An agent may state the launch itself, though, with the tool's own answer
     * ([`Said::left_running`]).
     *
     * A row this opens stays open. Nothing on this wire ever says the work
     * ended — saying it did, on a timer or on a guess, would be the one claim a
     * reader cannot check. What closes it is the record, read back, where the
     * notification is written down.
     *
     * Not for a subagent: a `Task` launched asynchronously is async_launched too,
     * and it already has a row of its own from the call that sent it. A second
     * row for the same work would be the panel double-counting.
     */
    fn work_left_running(&mut self, id: &str, said: &Said, title: &str) -> Option<Value> {
        if self.subagent_tools.contains(id) || self.task_agents.contains_key(id) {
            return None;
        }
        let left = said.left_running.as_ref()?;
        // The same answer is repeated on every ping about the call, and on the
        // close as well. One handover, one row.
        self.left_running.insert(left.id.clone()).then(|| left.row(id, title))
    }

    /// One compaction upsert, read as ACP defines it.
    ///
    /// `compaction_update` is keyed by `compactionId` and patches the entity in
    /// place, so the terminal update names WHICH fold ended. Hence a list and
    /// not a flag: a session may have two open, and a flag would let the first
    /// one to finish end both.
    ///
    /// An unrecognised status is read as still running rather than as an error.
    /// `CompactionStatus` is deliberately an open string -- "Custom or future
    /// compaction status" -- and the kinds themselves are unstable, so a value
    /// added upstream should leave the chat showing Compacting, which is
    /// true, instead of dropping the compaction.
    ///
    /// Opening one reopens the turn. An auto-compaction begins when the window
    /// fills, which is not always inside a turn the app is watching, and a
    /// standing is not published at all once the turn is finished -- so
    /// without this the two minutes a fold takes are drawn as Idle, which is
    /// the same lie in a quieter voice (bw-ryh3.1).
    fn compaction_update(
        &mut self,
        session_id: &str,
        provider: &str,
        raw: &Value,
        update: &Value,
    ) -> Vec<Event> {
        let id = update["compactionId"].as_str().unwrap_or("_unnamed").to_string();
        let was_open = self.compactions.contains(&id);
        if matches!(
            update["status"].as_str(),
            Some("completed" | "failed" | "cancelled")
        ) {
            self.compactions.retain(|open| open != &id);
        } else if !self.compactions.iter().any(|open| open == &id) {
            self.compactions.push(id);
            self.turn_finished = false;
        }
        let mut events = self.says_standing(session_id, provider, raw);
        if was_open && update["status"] == "completed" {
            events.push(self.compacted_note(session_id, provider, raw));
        }
        events
    }

    fn message_chunk(
        &mut self,
        session_id: &str,
        provider: &str,
        raw: &Value,
        role: &str,
        content: &Value,
        said: &Said,
    ) -> Vec<Event> {
        if content_words(content).is_none() && Self::content_image(content).is_none() {
            let content_kind = content["type"].as_str().unwrap_or("unknown");
            return vec![self.opaque_note(
                session_id,
                provider,
                raw,
                &format!("acp/content/{content_kind}"),
                format!("ACP sent {content_kind} content"),
                content,
            )];
        }
        let mut events = Vec::new();
        let thread = raw["sessionId"].as_str().unwrap_or("root");
        let parent = self.parent_tool_call(raw, said);
        if role == "assistant" && parent.is_none() {
            self.waiting_for_agents = false;
        }

        let lane = format!("{thread}:{}", parent.as_deref().unwrap_or("root"));
        if role == "assistant" {
            if let Some(id) = self.active_thinking.remove(&lane) {
                events.extend(self.complete_message(session_id, provider, raw, id, Value::Null));
            }
        }
        let sent_id = raw["update"]["messageId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(|id| format!("acp-{id}"));
        let active = self.active_messages.get(&lane).cloned();
        let id = match (sent_id, &active) {
            (Some(id), _) => id,
            (None, Some((active_role, id))) if active_role == role => id.clone(),
            _ => self.next_id("message"),
        };
        // Whatever was being said in this place before is over: the provider
        // has moved on to another message. Left unsaid, the user's
        // transcript keeps it open forever and never settles it — measured on
        // a real chat, where two of the turn's four messages were started and
        // never finished (bw-t26l.20).
        if let Some((_, was)) = active {
            if was != id {
                self.active_messages.remove(&lane);
                events.extend(self.complete_message(
                    session_id,
                    provider,
                    raw,
                    was,
                    Value::Null,
                ));
            }
        }
        self.active_messages
            .insert(lane.clone(), (role.to_string(), id.clone()));
        if self.started_messages.insert(id.clone()) {
            if role == "assistant" && parent.is_none() {
                self.root_assistant_messages.insert(id.clone());
            }
            events.push(self.envelope(
                    session_id,
                    provider,
                    raw,
                    json!({"type":"message.started","messageId":id,"role":role,"parentToolCallId":parent}),
                ));
            let standing = self.says_standing(session_id, provider, raw);
            events.extend(standing);
        }
        if let Some(text) = content_words(content) {
            let under = parent.clone().filter(|_| role == "assistant");
            self.message_text
                .entry(id.clone())
                .or_insert_with(|| Written { role: role.to_string(), under, ..Written::default() })
                .raw
                .push_str(&text);
            let (text, ..) = self.show(provider, &id, false);
            if text.is_empty() {
                return events;
            }
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"text.delta","messageId":id,"text":text}),
            ));
            if role == "assistant" {
                let shown = self.message_text.get(&id).map(|message| message.shown.as_str()).unwrap_or_default();
                if let Some(under) = parent.clone() {
                    let said = shown.to_string();
                    events.extend(self.doing_now(session_id, provider, raw, &under, &said));
                } else if text.contains('`') && self.root_assistant_messages.contains(&id) {
                    // Only when the chunk carries a backtick: a block that has
                    // just closed closed on one, and reading a comparison
                    // means reading its two images off the disk — not work
                    // to redo for every word an agent says afterwards.
                    let said = shown.to_string();
                    events.extend(self.visuals(session_id, provider, raw, &id, &said));
                }
            }
        } else if let Some((mime, data_url)) = Self::content_image(content) {
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"image","messageId":id,"image":{"mime":mime,"dataUrl":data_url,"alt":content["alt"].as_str().unwrap_or("Agent image")}}),
            ));
        }
        events
    }

    fn thinking_chunk(
        &mut self,
        session_id: &str,
        provider: &str,
        raw: &Value,
        text: &str,
        said: &Said,
    ) -> Vec<Event> {
        let thread = raw["sessionId"].as_str().unwrap_or("root");
        let parent = self.parent_tool_call(raw, said);
        if parent.is_none() {
            self.waiting_for_agents = false;
        }

        let lane = format!("{thread}:{}", parent.as_deref().unwrap_or("root"));
        let sent_id = raw["update"]["messageId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(|id| format!("acp-{id}"));
        let mut events = Vec::new();
        let id = match (sent_id, self.active_thinking.get(&lane)) {
            (Some(id), Some(active)) if id != *active => {
                events.extend(self.complete_message(
                    session_id,
                    provider,
                    raw,
                    active.clone(),
                    Value::Null,
                ));
                id
            }
            (Some(id), _) => id,
            (None, Some(active)) => active.clone(),
            (None, None) => self.next_id("thinking"),
        };
        self.active_thinking.insert(lane, id.clone());
        events.push(self.envelope(
            session_id,
            provider,
            raw,
            json!({
                "type":"thinking.delta", "messageId":id, "text":text,
                "parentToolCallId":parent
            }),
        ));
        let standing = self.says_standing(session_id, provider, raw);
        events.extend(standing);
        events
    }

    /// What an update tells the user, and nothing else of it.
    pub fn notice(&mut self, session_id: &str, provider: &str, raw: &Value) -> Option<Event> {
        let said = self.reader(provider).read(&raw["update"]);
        self.told(session_id, provider, raw, &said)
    }

    fn told(&self, session_id: &str, provider: &str, raw: &Value, said: &Said) -> Option<Event> {
        let text = said.notice.as_ref()?;
        Some(self.envelope(session_id, provider, raw, json!({"type":"notice","text":text,"family":"background","audience":"you"})))
    }

    pub fn update(&mut self, session_id: &str, provider: &str, raw: &Value) -> Vec<Event> {
        let mut events = Vec::new();
        if let Some(chat) = raw["sessionId"].as_str() {
            self.in_chat(provider, chat);
        }
        let said = self.reader(provider).read(&raw["update"]);
        self.notice_work(raw, &said);
        for event in self.update_inner(session_id, provider, raw, &said) {
            let status = (event.kind == EventKind::ProviderMessage)
                .then(|| event.fields.get("signal"))
                .flatten()
                .filter(|signal| signal["phase"] == "active")
                .map(crate::workbench::provider_messages::standing)
                .filter(|(state, _)| !self.turn_finished || *state != "running_tool");
            events.push(event);
            if let Some((state, label)) = status {
                self.signal_standing = Some(json!({"state":state, "label":label}));
                events.push(self.envelope(session_id, provider, raw, json!({
                    "type":"session.state", "state":state, "label":label
                })));
            }
        }
        if let Some(run) = &said.run {
            events.extend(self.run(session_id, provider, raw, run));
        }
        events
    }

    /// The row of a workflow's run, which begins with the first news of it.
    pub fn run(&mut self, session_id: &str, provider: &str, raw: &Value, run: &Run) -> Vec<Event> {
        let Run { call, what, state, result, workflow, usage } = run;
        let mut events = Vec::new();
        match self.runs.insert(call.clone(), run.clone()) {
            Some(before) if before == *run => return events,
            Some(_) => {}
            None => {
                let row = LeftRunning { id: call.clone(), kind: "run", what: what.clone(), task_type: tasks::WORKFLOW.into() };
                events.push(self.envelope(session_id, provider, raw, row.row(call, "Workflow")));
            }
        }
        let over = *state != "running";
        // The script fails by the end of its agents.
        let (state, result) = if over && self.stopped.contains(call) { (&"stopped", &None) } else { (state, result) };
        let mut event = json!({
            "type":if over { "agent.finished" } else { "agent.progress" }, "agentId":call, "state":state,
            "seconds":usage.seconds, "tokens":usage.tokens, "calls":usage.calls, "workflow":workflow
        });
        let (field, said) = if over { ("result", json!(result.as_deref().unwrap_or_default())) } else { ("doing", Value::Null) };
        event[field] = said;
        if over {
            event["model"] = usage.model.clone();
            self.runs.remove(call);
        }
        events.push(self.envelope(session_id, provider, raw, event));
        if over {
            events.extend(self.agent_cost(session_id, provider, raw, call, usage));
        }
        events
    }

    fn update_inner(&mut self, session_id: &str, provider: &str, raw: &Value, said: &Said) -> Vec<Event> {
        let update = &raw["update"];
        // A compaction the agent could only say in words is read as the update
        // it would have sent.
        if let Some(compaction) = &said.compaction {
            return self.compaction_update(session_id, provider, raw, compaction);
        }
        if !said.taken_back.is_empty() {
            return self.take_back(session_id, provider, raw, &said.taken_back);
        }
        if let Some(steps) = &said.checklist {
            let items = Self::plan_items(steps);
            if items == self.checklist {
                return Vec::new();
            }
            let told = self.todo(session_id, provider, raw, said, &items);
            if !told.is_empty() {
                self.checklist = items;
            }
            return told;
        }
        match update["sessionUpdate"].as_str() {
            Some("user_message_chunk") if self.suppress_local_user => Vec::new(),
            Some("user_message_chunk") => self.message_chunk(session_id, provider, raw, "user", &update["content"], said),
            Some("agent_message_chunk") => self.message_chunk(session_id, provider, raw, "assistant", &update["content"], said),
            Some("compaction_update") => self.compaction_update(session_id, provider, raw, update),
            // The summary a compaction retains, streamed a block at a time. It
            // is the fold's own product, not the agent answering, so it never
            // joins the conversation's words; the fold is drawn by its
            // standing and the summary belongs to the record.
            Some("compaction_summary_chunk") => Vec::new(),
            // A thought is words, and words are the four kinds `content_words`
            // reads -- not only a bare text block. An agent that thought about
            // a file by quoting it, or by linking to it, had the whole thought
            // dropped on the floor: no thinking row, no note, nothing to say
            // one had been sent (bw-t26l.20).
            Some("agent_thought_chunk") => content_words(&update["content"])
                .map(|text| self.thinking_chunk(session_id, provider, raw, &text, said))
                .unwrap_or_default(),
            Some("tool_call") => {
                let id = update["toolCallId"].as_str().unwrap_or_default().to_string();
                self.open_tools.insert(id.clone());
                let name = Self::tool_name(update, said);
                let input = self.tool_input(update, said);
                let title = Self::tool_title(update, said);
                let parent = self.parent_tool_call(raw, said);
                // What ACP itself says this call is, and where it touched.
                // Both were dropped: the row's whole classification came from
                // guessing at the tool's NAME, so an agent whose shell tool is
                // not called `Bash` had its command drawn as a `key: value`
                // form, and a call that named the files it read named them to
                // nobody (bw-t26l.20).
                let mut started = json!({"type":"tool.started","toolCallId":id,"name":name,"title":title.clone(),"parentToolCallId":parent.clone(),"input":input,
                    "acpKind":update["kind"], "locations":Self::locations(update), "acp":update});
                match &said.call {
                    Some(call) => call.mark(&mut started),
                    None => Self::read_as_a_known_call(&mut started),
                }
                self.tool_starts.insert(id.clone(), started.clone());
                if let Some(work) = &said.outlives_turn {
                    self.outlive_turn.insert(id.clone(), work.clone());
                }
                // An agent that goes on to change files does not wait for an
                // answer to its plan.
                if parent.is_none() && matches!(update["kind"].as_str(), Some("edit" | "delete" | "move")) {
                    self.turn_plan = None;
                }
                let mut events = vec![self.envelope(session_id, provider, raw, started)];
                // A subagent's own call is the subagent's business: it is drawn on
                // the card that stands for it, and naming it here would have
                // the chat say it is running one of its own subagents.
                if parent.is_none() && !self.turn_finished {
                    self.waiting_for_agents = false;
                    self.running_calls.push(id.clone());
                    let standing = self.says_standing(session_id, provider, raw);
                    events.extend(standing);
                }
                if let Some(under) = parent {
                    let says = title.as_str().unwrap_or_default().to_string();
                    events.extend(self.doing_now(session_id, provider, raw, &under, &says));
                }
                if let Some(subagent) = &said.subagent {
                    self.subagent_tools.insert(id.clone());
                    events.push(self.envelope(
                        session_id,
                        provider,
                        raw,
                        json!({
                            "type":"agent.started","agentId":id,"toolCallId":id,"kind":"subagent",
                            "what":subagent.task.as_deref().or_else(||update["title"].as_str()).unwrap_or("Delegated task"),
                            "agentType":subagent.agent_type, "model":subagent.model, "effort":subagent.effort
                        }),
                    ));
                }
                // A tool call may arrive already finished. ACP puts `status`,
                // `content` and `locations` on the creating notification as
                // well as on its updates (schema `v1/tool_call.rs`, ToolCall),
                // and an agent that does the work before it tells anybody
                // sends exactly one notification for the whole call. This read
                // only the id, the title and the input off it, so such a row
                // span "running" forever, with no output and no diff, and
                // nothing ever closed it (bw-t26l.20). Run the same
                // notification through the update path, which is where all
                // three of those fields are already understood.
                //
                // `rawInput` is taken off the copy on purpose: it is the one
                // field the first pass has already read, and leaving it would
                // have the update path re-announce a row it has just drawn.
                let finished = update["status"]
                    .as_str()
                    .is_some_and(|status| matches!(status, "completed" | "failed"));
                let carries_content = update["content"]
                    .as_array()
                    .is_some_and(|rows| !rows.is_empty());
                if finished || carries_content {
                    let mut again = raw.clone();
                    again["update"]["sessionUpdate"] = json!("tool_call_update");
                    again["update"]["rawInput"] = Value::Null;
                    events.extend(self.update(session_id, provider, &again));
                }
                events
            }
            Some("tool_call_update") => {
                let id = update["toolCallId"].as_str().unwrap_or_default().to_string();
                let status = update["status"].as_str().unwrap_or("in_progress");
                // Which call started which subagent, said at last. Late for the
                // rows already drawn — `agent_for_call` guesses so they are not
                // lost — but it settles the question for the rest, and it is the
                // only place the two ids are ever stated together.
                if let Some(agent) = &said.started_agent {
                    self.task_agents.insert(id.clone(), agent.clone());
                    self.unbound_agents.retain(|out| out != agent);
                }
                // Where a call touched usually arrives on a later ping than
                // the call itself -- the agent does not know which files it
                // read until it has read them -- so a refinement is worth
                // sending for that alone, not only for arguments.
                let places = Self::locations(update);
                let states_more = self.tool_starts.get(&id).is_some_and(|started| {
                    (!update["kind"].is_null() && started["acpKind"] != update["kind"])
                        || (!places.is_null() && started["locations"] != places)
                });
                let mut refinements = Vec::new();
                if !update["rawInput"].is_null() || states_more {
                    if let Some(mut started) = self.tool_starts.get(&id).cloned() {
                        if !update["rawInput"].is_null() {
                            let refined = self.tool_input(update, said);
                            if let (Some(current), Some(addition)) = (started["input"].as_object_mut(), refined.as_object()) {
                                current.extend(addition.clone());
                            } else {
                                started["input"] = refined;
                            }
                        }
                        if !update["kind"].is_null() { started["acpKind"] = update["kind"].clone(); }
                        if !places.is_null() { started["locations"] = places; }
                        // A refinement says only what has changed, and a name
                        // is not usually among it. Reading one off the update
                        // alone gave a call whose second ping carried no title
                        // the literal word "Tool", overwriting the name the
                        // opening ping had already settled (bw-rg6p).
                        if let Some(call) = &said.call {
                            started["name"] = json!(call.name);
                            call.mark(&mut started);
                        } else if let Some(title) = update["title"].as_str() {
                            started["name"] = json!(title);
                        }
                        if !update["title"].is_null() { started["title"] = Self::tool_title(update, said); }
                        // Read again, not once: the arguments and the places a
                        // call touched are exactly what arrives late, and they
                        // are what a call is named from.
                        if said.call.is_none() {
                            Self::read_as_a_known_call(&mut started);
                        }
                        started["acp"] = update.clone();
                        self.tool_starts.insert(id.clone(), started.clone());
                        // A subagent's command arrives twice: once as a bare
                        // `Terminal` and again with the command in it. The row
                        // that sent the subagent wants the second one.
                        let under = started["parentToolCallId"].as_str().map(str::to_string);
                        let says = started["title"].as_str().unwrap_or_default().to_string();
                        refinements.push(self.envelope(session_id, provider, raw, started));
                        if let Some(under) = under {
                            let doing = self.doing_now(session_id, provider, raw, &under, &says);
                            refinements.extend(doing);
                        }
                    }
                }
                if self.subagent_tools.contains(&id) {
                    if let Some(subagent) = &said.subagent {
                        refinements.push(self.envelope(session_id, provider, raw, json!({"type":"agent.identified","agentId":id,"agentType":subagent.agent_type})));
                    }
                }
                let summary = said.answer.clone().unwrap_or_else(|| update["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|row| row.get("content").and_then(content_words))
                    .collect::<Vec<_>>()
                    .join("\n"));
                let started_title = self.tool_starts.get(&id)
                    .and_then(|started| started["title"].as_str())
                    .unwrap_or_default()
                    .to_string();
                // A tool that answers with an image -- a screenshot, a
                // rendered chart, a page it fetched -- had that answer thrown
                // away: the summary above reads the four content kinds that are
                // words, and an image is none of them. The row said the call
                // succeeded and showed nothing (bw-t26l.20).
                let images = update["content"].as_array().into_iter().flatten()
                    .filter_map(|row| row.get("content"))
                    .filter_map(|content| Self::content_image(content).map(|shot| (content, shot)))
                    .map(|(content, (mime, data_url))| json!({
                        "type":"image", "messageId":Value::Null, "toolCallId":id,
                        "image":{"mime":mime, "dataUrl":data_url,
                            "alt":content["alt"].as_str().unwrap_or("Tool image")}
                    }))
                    .collect::<Vec<_>>();
                let already = self.tool_images.insert(id.clone(), images.len()).unwrap_or(0);
                let images = images.into_iter().skip(already)
                    .map(|shot| self.envelope(session_id, provider, raw, shot))
                    .collect::<Vec<_>>();
                // The terminal this call is running, if it is running one.
                // ACP's own way of saying a tool call IS a command
                // (`ToolCallContent::Terminal`), and the one shape every
                // provider that runs commands through the client speaks. It
                // used to be flattened into a paragraph of output before it
                // reached here, which is why a shell was drawn as a
                // conversation instead of as a terminal (bw-t26l.20).
                let block = update["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|row| row["type"] == "terminal" && row["command"].is_string())
                    .cloned();
                let mut terminal = self.terminal_of(&id, said, block.as_ref());
                let diffs = update["content"].as_array().into_iter().flatten()
                    .filter(|row| row["type"] == "diff")
                    .map(|row| self.envelope(
                        session_id, provider, raw,
                        json!({"type":"diff","toolCallId":id,"path":row["path"].as_str().unwrap_or_default(),"before":row["oldText"].as_str().unwrap_or_default(),"after":row["newText"].as_str().unwrap_or_default()})
                    )).collect::<Vec<_>>();
                // Work that outlived its own call gets a row on the panel. Read
                // on every update rather than on the close: the agent states
                // the handover on the ping that carries the tool's answer, and
                // by the time the call is marked completed the answer is no longer available
                // from `_meta` again (measured 2026-09-03).
                let left_running = self.work_left_running(&id, said, &started_title);
                if matches!(status, "completed" | "failed") {
                    self.open_tools.remove(&id);
                    self.running_calls.retain(|call| call != &id);
                    self.tool_starts.remove(&id);
                    self.tool_images.remove(&id);
                    // The agent may go on telling what a command prints that
                    // it left running.
                    if left_running.is_none() {
                        self.terminals.remove(&id);
                    }
                    // A call that is over was running a command that is over,
                    // unless the whole point of it was to outlive the call.
                    // Said either way round it is the row's own account of
                    // itself, and a finished command left saying "running"
                    // spins beside a chat that has moved on (bw-t26l.20).
                    if left_running.is_none() {
                        if let Some(run) = terminal.as_object_mut() {
                            run.insert("running".into(), json!(false));
                        }
                    }
                    let ok = status == "completed" && !said.failed;
                    let output = match &said.answer {
                        Some(answer) => answer.clone(),
                        None => Self::display_text(&update["rawOutput"]),
                    };
                    let output = if output.is_empty() { summary.clone() } else { output };
                    // A command whose answer is its terminal has no words of
                    // its own left over: the screen reads the terminal, but
                    // everything else that ever asks what this call printed --
                    // search, a summary, a reader who folds the row open --
                    // asks for `output`, and would have been told nothing
                    // (bw-t26l.20).
                    let output = if output.is_empty() {
                        terminal["output"].as_str().unwrap_or_default().to_string()
                    } else {
                        output
                    };
                    let mut events = refinements;
                    events.extend(diffs);
                    events.extend(images);
                    let written_to = crate::provider_cli::background_output(provider, &output);
                    let mut completed = json!({"type":"tool.completed","toolCallId":id,"ok":ok,"output":output,"summary":summary,"terminal":terminal,"acp":update});
                    if let Some(file) = written_to {
                        completed["backgroundOutput"] = json!(file);
                    }
                    events.push(self.envelope(session_id, provider, raw, completed));
                    if let Some(left) = left_running {
                        events.push(self.envelope(session_id, provider, raw, left));
                    }
                    if let Some(work) = self.outlive_turn.remove(&id).filter(|work| self.left_running.contains(&work.id)) {
                        let state = if ok { "done" } else { "failed" };
                        events.push(self.envelope(session_id, provider, raw, json!({
                            "type":"agent.finished", "agentId":work.id, "state":state, "result":output,
                            "seconds":0, "tokens":0, "calls":0, "model":Value::Null
                        })));
                    }
                    if let Some(plan) = said.turn_plan.clone().filter(|_| self.parent_tool_call(raw, said).is_none()) {
                        self.turn_plan = Some((id.clone(), plan));
                    }
                    // What the chat is doing now the call has moved on —
                    // thinking, answering, or the call underneath this one.
                    let standing = self.says_standing(session_id, provider, raw);
                    events.extend(standing);
                    if said.ends_with_turn {
                        self.end_with_turn.insert(id.clone());
                    }
                    if self.subagent_tools.contains(&id) && (said.in_background || said.ends_with_turn) {
                        self.deferred_agents.insert(id.clone());
                    } else if self.subagent_tools.remove(&id) {
                        let usage = said.usage.clone().unwrap_or_default();
                        events.extend(self.agent_cost(session_id, provider, raw, &id, &usage));
                        let AgentUsage { seconds, tokens, calls, model, .. } = usage;
                        let state = if status == "completed" { "done" } else { "failed" };
                        self.agent_reports
                            .insert(id.clone(), (state.to_string(), summary.clone()));
                        events.push(self.envelope(
                            session_id,
                            provider,
                            raw,
                            json!({"type":"agent.finished","agentId":id,"state":state,"result":summary,"seconds":seconds,"tokens":tokens,"calls":calls,"model":model}),
                        ));
                    }
                    if let Some(Ended { call: agent, state }) = &said.ended {
                        self.deferred_agents.remove(agent);
                        self.subagent_tools.remove(agent);
                        self.agent_reports
                            .insert(agent.clone(), (state.to_string(), summary.clone()));
                        events.push(self.envelope(
                            session_id,
                            provider,
                            raw,
                            json!({"type":"agent.finished","agentId":agent,"state":state,"result":summary,"seconds":0,"tokens":0,"calls":0,"model":Value::Null}),
                        ));
                    }
                    if said.compacted {
                        events.push(self.compacted_note(session_id, provider, raw));
                    }
                    events
                } else {
                    // The command that a finished call left running has ended.
                    if terminal["running"] == false && !self.tool_starts.contains_key(&id) {
                        self.terminals.remove(&id);
                    }
                    let mut events = refinements;
                    events.extend(diffs);
                    events.extend(images);
                    events.push(self.envelope(
                        session_id,
                        provider,
                        raw,
                        json!({"type":"tool.progress","toolCallId":id,"seconds":0,"summary":summary,"status":status,"terminal":terminal,"acp":update}),
                    ));
                    if let Some(left) = left_running {
                        events.push(self.envelope(session_id, provider, raw, left));
                    }
                    // What the chat is doing now the call has moved on —
                    // thinking, answering, or the call underneath this one.
                    let standing = self.says_standing(session_id, provider, raw);
                    events.extend(standing);
                    events
                }
            }
            Some("plan") => self.todo(session_id, provider, raw, said, &Self::plan_items(&update["entries"])),
            Some("plan_update") => self.plan_update(session_id, provider, raw, said),
            Some("plan_removed") => vec![self.envelope(
                session_id, provider, raw,
                json!({"type":"plan.resolved","proposalId":update["planId"],"status":"superseded","actionId":"removed","acp":update}),
            )],
            Some("usage_update") => {
                let mut events = vec![self.envelope(
                    session_id,
                    provider,
                    raw,
                    json!({"type":"context","used":update["used"],"window":update["size"],"source":"acp"}),
                )];
                if !update["cost"].is_null() {
                    let currency = update["cost"]["currency"].as_str().unwrap_or("USD");
                    let cost = if currency.eq_ignore_ascii_case("USD") {
                        json!({"type":"cost","cost":{"kind":"usd","usd":update["cost"]["amount"]},"source":"acp"})
                    } else {
                        return {
                            events.push(self.opaque_note(
                                session_id, provider, raw, "acp/cost",
                                format!("ACP reported a cost in {currency}"), &update["cost"],
                            ));
                            events
                        };
                    };
                    events.push(self.envelope(session_id, provider, raw, cost));
                }
                if said.compacted {
                    events.push(self.compacted_note(session_id, provider, raw));
                }
                events
            }
            Some("current_mode_update") => {
                let modes = super::client::modes_of(provider);
                // A mode the agent was started in stays the chat's, whatever
                // the agent calls itself in it.
                if self.menu["currentMode"].as_str().is_some_and(|mode| modes.needs_restart(mode)) {
                    return Vec::new();
                }
                let mode = modes.from_agent(update["currentModeId"].as_str().unwrap_or_default());
                vec![self.envelope(
                    session_id,
                    provider,
                    raw,
                    json!({"type":"session.pinned","permissionMode":mode,"model":Value::Null,"effort":Value::Null,"collaborationMode":Value::Null}),
                )]
            }
            Some("config_option_update") => {
                let translated = super::client::menu_fields(
                    provider,
                    &self.account,
                    self.menu["currentModel"].as_str(),
                    &json!({}),
                    &update["configOptions"],
                    &self.menu["agentControls"],
                    &self.menu["agentDefinitions"],
                );
                let model = super::client::exact_current_model(provider, &translated);
                let effort = translated["currentEffort"].clone();
                let collaboration = translated["currentCollaborationMode"].clone();
                for field in ["efforts","collaborationModes","configOptions"] {
                    self.menu[field] = translated[field].clone();
                }
                if !said.other_models {
                    self.menu["models"] = translated["models"].clone();
                }
                vec![
                    self.menu_event(session_id, provider, raw),
                    self.envelope(session_id, provider, raw, json!({
                        "type":"session.pinned","permissionMode":Value::Null,"model":model,
                        "effort":effort,"collaborationMode":collaboration
                    })),
                ]
            }
            Some("available_commands_update") => {
                self.menu["commands"] = update["availableCommands"].clone();
                vec![self.menu_event(session_id, provider, raw)]
            }
            Some("session_info_update") => self.session_info(session_id, provider, raw, said),
            Some("async_task_spawned") => {
                let id = update["asyncTaskId"].as_str().unwrap_or_default();
                let task_type = said.task_type.unwrap_or_else(|| update["taskType"].as_str().unwrap_or("task"));
                let kind = match task_type {
                    "shell" => "command",
                    "monitor" => "watch",
                    "workflow" => "run",
                    _ => "run",
                };
                let what = update["description"]
                    .as_str()
                    .filter(|value| !value.is_empty())
                    .or_else(|| update["name"].as_str())
                    .unwrap_or("Background task");
                vec![self.envelope(
                    session_id,
                    provider,
                    raw,
                    json!({
                        "type":"agent.started", "agentId":id,
                        "toolCallId":update.get("toolCallId").cloned().unwrap_or(Value::Null),
                        "kind":kind, "what":what, "agentType":task_type,
                        "model":Value::Null, "acp":update
                    }),
                )]
            }
            Some("async_task_progress") => {
                let usage = &update["usage"];
                let milliseconds = usage["durationMs"].as_i64().unwrap_or_default().max(0);
                // A workflow's summary is what the whole run is for, on every
                // message; its description names the agent at work.
                let summary = if said.workflow.is_some() { &Value::Null } else { &update["summary"] };
                let doing = summary
                    .as_str()
                    .filter(|value| !value.is_empty())
                    .or_else(|| update["description"].as_str().filter(|value| !value.is_empty()))
                    .or_else(|| update["lastToolName"].as_str().filter(|value| !value.is_empty()));
                let mut event = json!({
                    "type":"agent.progress", "agentId":update["asyncTaskId"],
                    "seconds":milliseconds.saturating_add(500) / 1000,
                    "tokens":usage["totalTokens"].as_i64().unwrap_or_default().max(0),
                    "calls":usage["toolUses"].as_i64().unwrap_or_default().max(0),
                    "doing":doing, "state":"running", "acp":said.kept.as_ref().unwrap_or(update)
                });
                if let Some(workflow) = &said.workflow {
                    event["workflow"] = workflow.clone();
                }
                vec![self.envelope(session_id, provider, raw, event)]
            }
            Some("async_task_state_update") => {
                let native_state = update["state"].as_str().unwrap_or("running");
                if matches!(native_state, "running" | "paused") {
                    return vec![self.envelope(
                        session_id,
                        provider,
                        raw,
                        json!({
                            "type":"agent.progress", "agentId":update["asyncTaskId"],
                            "seconds":0, "tokens":0, "calls":0,
                            "doing":update.get("summary").cloned().unwrap_or(Value::Null),
                            "state":if native_state == "paused" { "parked" } else { "running" },
                            "acp":update
                        }),
                    )];
                }
                let state = if native_state == "completed" {
                    "done"
                } else if native_state == "stopped" {
                    "stopped"
                } else {
                    "failed"
                };
                let summary = update.get("summary").cloned().unwrap_or(Value::Null);
                if let Some(task) = update["asyncTaskId"].as_str() {
                    self.agent_reports.insert(
                        task.to_string(),
                        (
                            state.to_string(),
                            summary.as_str().unwrap_or_default().to_string(),
                        ),
                    );
                }
                let usage = said.usage.clone().unwrap_or_default();
                let mut event = json!({
                    "type":"agent.finished", "agentId":update["asyncTaskId"],
                    "state":state, "result":summary,
                    "seconds":usage.seconds, "tokens":usage.tokens, "calls":usage.calls, "model":usage.model,
                    "acp":said.kept.as_ref().unwrap_or(update)
                });
                if let Some(workflow) = &said.workflow {
                    event["workflow"] = workflow.clone();
                }
                let task = update["asyncTaskId"].as_str().unwrap_or_default();
                let cost = self.agent_cost(session_id, provider, raw, task, &usage);
                cost.into_iter().chain([self.envelope(session_id, provider, raw, event)]).collect()
            }
            Some("subagent_spawned") => {
                let child = update["subagentSessionId"].as_str().unwrap_or_default().to_string();
                self.agent_tools.insert(child.clone(), child.clone());
                self.subagent_tools.insert(child.clone());
                // A finished subagent the main agent restarted: the row it
                // already has runs again. No second row and no second spawning
                // call; its answer is only what it says this time. Its messages
                // still carry the id of the call that first started it, which a
                // restarted server no longer knows, so it waits to claim that
                // id like a newly spawned one.
                if said.resumed {
                    self.agent_words.remove(&child);
                    self.agent_reports.remove(&child);
                    let claimed = self.task_agents.values().any(|agent| agent == &child);
                    if !claimed && !self.unbound_agents.contains(&child) {
                        self.unbound_agents.push(child.clone());
                    }
                    return vec![self.envelope(
                        session_id,
                        provider,
                        raw,
                        json!({"type":"agent.resumed","agentId":child,"acp":update}),
                    )];
                }
                // The row drawn just below is a call like any other, and it is
                // open until the subagent ends. Left off this list it was never
                // closed: on a real turn the sending row was still spinning
                // long after the subagent had answered and the panel beside it
                // had filed the subagent under "completed" (measured 2026-09-03,
                // agent `a80d66a3…` — `agent.finished` arrived, no
                // `tool.completed` ever did).
                self.open_tools.insert(child.clone());
                if !self.unbound_agents.contains(&child) {
                    self.unbound_agents.push(child.clone());
                }
                let name = update["name"].as_str().unwrap_or("child").to_string();
                self.agent_names.insert(child.clone(), name.clone());
                vec![self.envelope(
                    session_id,
                    provider,
                    raw,
                    json!({"type":"tool.started","toolCallId":child,"name":tools::AGENT,"title":"Spawn child agent","parentToolCallId":Value::Null,"input":{"subagent_type":name,"description":update["task"]},"acp":update}),
                ), self.envelope(
                    session_id,
                    provider,
                    raw,
                    json!({"type":"agent.started","agentId":child,"toolCallId":child,"kind":"subagent","what":update["task"],"agentType":name,"model":Value::Null,"acp":update}),
                )]
            }
            Some("subagent_state_update") => {
                let child = update["subagentSessionId"].as_str().unwrap_or_default();
                let usage = said.usage.clone().unwrap_or_default();
                let cost = self.agent_cost(session_id, provider, raw, child, &usage);
                let AgentUsage { seconds, tokens, calls, model, .. } = usage;
                let state = match update["state"].as_str() {
                    Some("completed") => "done",
                    Some("cancelled") => "stopped",
                    Some("failed" | "disconnected") => "failed",
                    _ => "running",
                };
                if state == "running" {
                    let mut events = Vec::from_iter(cost);
                    events.push(self.envelope(session_id, provider, raw, json!({
                        "type":"agent.progress","agentId":child,"seconds":seconds,"tokens":tokens,"calls":calls,
                        "doing":update["detail"].as_str().unwrap_or("Working"),"state":"running","acp":update
                    })));
                    events
                } else {
                    self.subagent_tools.remove(child);
                    self.unbound_agents.retain(|out| out != child);
                    self.deferred_agents.remove(child);
                    // What it has said so far, as its result: this update
                    // carries no report of its own. What it says AFTER this is
                    // reported at the end of the turn, once there is nothing
                    // left for it to add.
                    let said = self.words_of(child);
                    self.agent_reports.insert(
                        child.to_string(),
                        (state.to_string(), said.clone().unwrap_or_default()),
                    );
                    let mut events = Vec::from_iter(cost);
                    events.push(self.envelope(
                        session_id,
                        provider,
                        raw,
                        json!({"type":"agent.finished","agentId":child,"state":state,"result":said,"seconds":seconds,"tokens":tokens,"calls":calls,"model":model,"acp":update}),
                    ));
                    // The call that stood for it in the conversation ends here
                    // too, carrying what it answered. Only when this stream
                    // opened one: a subagent launched as an asynchronous call had
                    // its row closed the moment the SDK acknowledged the launch.
                    self.running_calls.retain(|call| call != child);
                    if self.open_tools.remove(child) {
                        events.push(self.envelope(
                            session_id,
                            provider,
                            raw,
                            json!({"type":"tool.completed","toolCallId":child,"ok":state == "done",
                                   "output":said.clone().unwrap_or_default(),"summary":said,"acp":update}),
                        ));
                    }
                    events
                }
            }
            Some("subagent_usage_update") => {
                let child = update["subagentSessionId"].as_str().unwrap_or_default();
                let usage = AgentUsage::read(&update["usage"]);
                let mut events = Vec::from_iter(self.agent_cost(session_id, provider, raw, child, &usage));
                events.push(self.envelope(
                    session_id,
                    provider,
                    raw,
                    json!({
                        "type":"agent.progress", "agentId":child,
                        "seconds":usage.seconds,
                        "tokens":usage.tokens,
                        "calls":usage.calls,
                        "finalUsage":true, "acp":update
                    }),
                ));
                events
            }
            _ => {
                let kind = update["sessionUpdate"].as_str().unwrap_or("unknown");
                vec![self.opaque_note(
                    session_id, provider, raw, &format!("acp/update/{kind}"),
                    format!("ACP sent an unrecognized {kind} update"), raw,
                )]
            }
        }
    }

    pub fn finish_turn(&mut self, session_id: &str, provider: &str, raw: &Value) -> Vec<Event> {
        let failure = self.turn_failure(provider, raw);
        self.finish_turn_with(session_id, provider, raw, failure)
    }

    /// Why the turn this answer ends did not do its work. The chat's last
    /// message is read with it, because an agent can end a failed turn like any
    /// other and tell of the failure in words.
    ///
    /// The last message and not the whole turn: a turn that spoke, worked and
    /// then ran into a limit ends the same way (bw-b8t8n).
    pub fn turn_failure(&mut self, provider: &str, raw: &Value) -> Option<Failure> {
        let open = self.active_messages.values().find(|(_, id)| self.root_assistant_messages.contains(id));
        let written = open.and_then(|(_, id)| self.message_text.get(id)).map(|message| (message.role.clone(), message.raw.clone()));
        let said = match written {
            Some((role, text)) => self.reader(provider).message(&role, &text, true).text.to_string(),
            None => self.turn_said.last().map(|(_, text)| text.clone()).unwrap_or_default(),
        };
        self.reader(provider).turn_ended(raw, &said)
    }

    /// The answer to our prompt.
    ///
    /// It ends the turn, except for an agent that says it is still at work: it
    /// rests a moment later, or it goes straight on with what already waited
    /// for it, such as a background command that ended during the answer. That
    /// is no new turn to the agent, which says nothing when it begins, so the
    /// turn goes on until the agent says that it rests.
    pub fn prompt_answered(&mut self, session_id: &str, provider: &str, raw: &Value, failure: Option<Failure>) -> Vec<Event> {
        if self.at_work != Some(true) || failure.is_some() || raw["stopReason"] == "cancelled" {
            return self.finish_turn_with(session_id, provider, raw, failure);
        }
        self.suppress_local_user = false;
        self.unprompted = true;
        self.ends_when_quiet = false;
        self.waiting_for_agents = false;
        self.said_standing = None;
        self.signal_standing = None;
        self.answered = Some((Utc::now(), raw["stopReason"].clone()));
        let mut events = self.complete_answer(session_id, provider, raw, &raw["stopReason"]);
        events.extend(self.prompt_usage(session_id, provider, raw));
        events
    }

    /// The agent's answer is whole, while the turn or its subagents go on.
    fn complete_answer(&mut self, session_id: &str, provider: &str, raw: &Value, stop_reason: &Value) -> Vec<Event> {
        let mut events = Vec::new();
        let roots: Vec<_> = self
            .active_messages
            .iter()
            .filter(|(_, (_, id))| self.root_assistant_messages.contains(id))
            .map(|(lane, (_, id))| (lane.clone(), id.clone()))
            .collect();
        for (lane, id) in roots {
            self.active_messages.remove(&lane);
            events.extend(self.complete_message(session_id, provider, raw, id, stop_reason.clone()));
        }
        let roots: Vec<_> = self.active_thinking.keys().filter(|lane| lane.ends_with(":root")).cloned().collect();
        for lane in roots {
            if let Some(id) = self.active_thinking.remove(&lane) {
                events.extend(self.complete_message(session_id, provider, raw, id, stop_reason.clone()));
            }
        }
        events
    }

    /// End a turn with the failure that was found, or with none.
    pub fn finish_turn_with(&mut self, session_id: &str, provider: &str, raw: &Value, failure: Option<Failure>) -> Vec<Event> {
        self.end_turn(session_id, provider, raw, failure, false)
    }

    /// Close a turn. Only one that did not fail clears the conditions it saw:
    /// a turn that failed again is not the condition going away, so it says
    /// the condition once more and never clears it first.
    fn end_turn(
        &mut self,
        session_id: &str,
        provider: &str,
        raw: &Value,
        failure: Option<Failure>,
        errored: bool,
    ) -> Vec<Event> {
        self.suppress_local_user = false;
        self.unprompted = false;
        self.answered = None;
        self.ends_when_quiet = false;
        self.told_to_end = false;
        self.turn_finished = true;
        self.waiting_for_agents = false;
        self.said_standing = None;
        self.signal_standing = None;
        // A compaction the agent never closed does not outlive the turn it began in.
        // An adapter that dies mid-compaction sends no terminal update, and a
        // chat stuck on Compacting forever is worse than one that shows no
        // status.
        self.compactions.clear();
        let mut events = Vec::new();
        // Activity belongs to this turn. A tool whose final update was lost
        // cannot become the next turn's activity or keep its old card spinning.
        for id in std::mem::take(&mut self.running_calls) {
            self.open_tools.remove(&id);
            let started = self.tool_starts.remove(&id);
            self.tool_images.remove(&id);
            self.terminals.remove(&id);
            if let Some(work) = self.outlive_turn.get(&id).cloned() {
                let title = started.as_ref().and_then(|started| started["title"].as_str()).unwrap_or_default();
                events.push(self.envelope(session_id, provider, raw, json!({
                    "type":"tool.completed", "toolCallId":id, "ok":true, "output":"Running in the background."
                })));
                self.left_running.insert(work.id.clone());
                events.push(self.envelope(session_id, provider, raw, work.row(&id, title)));
                continue;
            }
            events.push(self.envelope(session_id, provider, raw, json!({
                "type":"tool.completed", "toolCallId":id, "ok":false,
                "output":"The turn ended before this tool returned."
            })));
        }
        for run in std::mem::take(&mut self.runs).into_values() {
            self.runs.insert(run.call.clone(), run.clone());
            events.extend(self.run(session_id, provider, raw, &Run { state: "stopped", ..run }));
        }

        let mut reports = std::mem::take(&mut self.reports);
        let silent: Vec<String> = self.deferred_agents.iter().filter(|agent| self.end_with_turn.contains(*agent)).cloned().collect();
        if self.chat.is_some() && !silent.is_empty() {
            reports.extend(self.reader(provider).subagents(&silent));
        }
        let finished = |agent: &str, state: &str, result: &str| {
            let AgentUsage { seconds, tokens, calls, model, .. } = reports.get(agent).map(|report| report.usage.clone()).unwrap_or_default();
            json!({
                "type":"agent.finished", "agentId":agent, "state":state, "result":result,
                "seconds":seconds, "tokens":tokens, "calls":calls, "model":model
            })
        };
        for agent in std::mem::take(&mut self.deferred_agents) {
            let result = self
                .words_of(&agent)
                .or_else(|| reports.get(&agent).map(|report| report.answer.clone()))
                .unwrap_or_default();
            if !self.end_with_turn.remove(&agent) && result.is_empty() {
                continue;
            }
            self.subagent_tools.remove(&agent);
            let state = if self.stopped.contains(&agent) { "stopped" } else { "done" };
            self.agent_reports
                .insert(agent.clone(), (state.to_string(), result.clone()));
            events.push(self.envelope(session_id, provider, raw, finished(&agent, state, &result)));
        }
        let mut counted = false;
        for (agent, Report { usage, .. }) in &reports {
            counted |= self.add_agent_usage(agent, usage);
        }
        if counted {
            events.push(self.envelope(session_id, provider, raw, json!({
                "type":"cost", "cost":self.cumulative_usage.value(), "source":"acp-subagent"
            })));
        }
        // A subagent that finished before it had finished speaking. Its ending
        // said what it had said by then; this says the whole of it, now that
        // the turn is over and there is no more to come. Every place that ends
        // a subagent records the result it announced, and this compares against
        // that rather than against any one of them, because which one fires is
        // a race: an ending of the subagent's own, the chat speaking again, or
        // the dispatching call completing (bw-t26l.20). Kept across turns, not
        // drained: an async subagent outlives the turn it was launched in, and a
        // second turn that started from an empty record would report its tail
        // as though it were the whole report.
        let corrections = self
            .agent_reports
            .iter()
            .filter_map(|(agent, (state, reported))| {
                let said = self.words_of(agent)?;
                (said != *reported).then(|| (agent.clone(), state.clone(), said))
            })
            .collect::<Vec<_>>();
        for (agent, state, said) in corrections {
            // Recorded as the thing now standing, so the next turn corrects
            // only what is new rather than saying this again.
            self.agent_reports
                .insert(agent.clone(), (state.clone(), said.clone()));
            events.push(self.envelope(session_id, provider, raw, finished(&agent, &state, &said)));
        }
        for (_, (_, id)) in std::mem::take(&mut self.active_messages) {
            events.extend(self.complete_message(
                session_id,
                provider,
                raw,
                id,
                raw["stopReason"].clone(),
            ));
        }
        for (_, id) in std::mem::take(&mut self.active_thinking) {
            events.extend(self.complete_message(
                session_id,
                provider,
                raw,
                id,
                raw["stopReason"].clone(),
            ));
        }
        self.started_messages.clear();
        events.extend(self.prompt_usage(session_id, provider, raw));
        let said = std::mem::take(&mut self.turn_said).pop();
        let failed = errored || failure.as_ref().is_some_and(Failure::ends_turn);
        if let Some(failure) = failure {
            // An answer that was the failure in words and nothing else is
            // shown once, as the failure. The words stay in its detail.
            if let Some((id, _)) = said.filter(|(_, text)| failure.is_said_by(text)) {
                events.push(self.envelope(session_id, provider, raw, json!({"type":"message.retracted","messageId":id})));
            }
            let mut signal = failure.signal();
            self.same_limit(&mut signal);
            self.record_signal(&signal);
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"provider.message","signal":signal}),
            ));
        } else if !errored {
            events.extend(self.resolve_signals(session_id, provider, raw));
        }
        // Recorded after the resolving above, so it stands until the turn
        // after this one finishes rather than being cleared by its own turn.
        if let Some(signal) = Self::stop_reason_signal(raw) {
            self.record_signal(&signal);
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"provider.message","signal":signal}),
            ));
        }
        if let Some((call, markdown)) = self.turn_plan.take().filter(|_| !failed && raw["stopReason"] == "end_turn") {
            events.push(self.envelope(session_id, provider, raw, json!({
                "type":"plan.proposed", "proposalId":call, "markdown":markdown.trim(),
                "actions":super::plans::actions(), "asMessage":true
            })));
        }
        let (state, label) = events.iter()
            .filter(|event| event.kind == EventKind::ProviderMessage)
            .filter_map(|event| event.fields.get("signal"))
            .filter(|signal| signal["phase"] == "active")
            .max_by_key(|signal| crate::workbench::provider_messages::loudness(signal))
            .map(crate::workbench::provider_messages::standing)
            .unwrap_or(if failed { ("errored", "Provider failed") } else { ("idle", "Ready") });
        self.outcome = json!({"state":state,"label":label});
        if raw["stopReason"] == "cancelled" {
            // There is no reply to announce (`SessionPatch::cancelled`).
            self.outcome["cancelled"] = json!(true);
        }
        events.push(self.envelope(
            session_id, provider, raw,
            json!({"type":"session.state","state":state,"label":label}),
        ));
        events
    }

    /// A turn the provider answered with an error rather than with work.
    ///
    /// The error is drawn as the provider wrote it only when nothing can name
    /// what happened. A notice that names it says the same thing in the app's
    /// own words, with the time it lifts (bw-gao7).
    ///
    /// `error` is ACP's own object and not the sentence `Display` makes of it,
    /// which has lost the code: see {@link refusal}.
    pub fn fail_turn(&mut self, session_id: &str, provider: &str, error: &Value) -> Vec<Event> {
        let said = Self::acp_error_reads(error);
        let raw = json!({"error":error});
        let failure = Self::refusal(provider, error);
        // The error already says why. The reader learns that the turn is over.
        self.reader(provider).turn_ended(&raw, "");
        let mut events = self.end_turn(session_id, provider, &raw, failure, true);
        events.pop();
        let spoken_for = events.iter().any(|event| {
            matches!(event.kind, EventKind::ProviderMessage)
                && event
                    .fields
                    .get("signal")
                    .is_some_and(|signal| signal["phase"] == "active")
        });
        if !spoken_for {
            events.push(self.envelope(
                session_id,
                provider,
                &raw,
                json!({"type":"error","message":said,"fatal":false,"source":"acp"}),
            ));
        }
        // The word the chat wears is the condition's, not a blanket `Failed`:
        // a turn stopped by a session limit reads as one waiting, with the
        // notice on the page saying when it lifts. Written here as well as
        // read live, because a chat opened fresh is read off what was written
        // (bw-d516).
        let (state, label) = events
            .iter()
            .filter(|event| matches!(event.kind, EventKind::ProviderMessage))
            .filter_map(|event| event.fields.get("signal"))
            .filter(|signal| signal["phase"] == "active")
            .max_by_key(|signal| crate::workbench::provider_messages::loudness(signal))
            .map(crate::workbench::provider_messages::standing)
            .unwrap_or(("errored", "Failed"));
        self.outcome = json!({"state":state,"label":label});
        events.push(self.envelope(
            session_id,
            provider,
            &raw,
            json!({"type":"session.state","state":state,"label":label}),
        ));
        events
    }

    pub fn begin_prompt(&mut self) -> u64 {
        self.prompt_generation += 1;
        self.begin_local_prompt();
        self.prompt_generation
    }

    /// Whether the open turn is the one this prompt began. It is not when the
    /// agent ended that turn and began one of its own before it answered.
    pub fn owns_prompt(&self, generation: u64) -> bool {
        generation == self.prompt_generation && !self.turn_finished && !self.unprompted
    }

    // A response to an already ended turn may still supply its final usage.
    // Keep that accounting without letting it mutate the current turn's state.
    pub fn prompt_usage(&mut self, session_id: &str, provider: &str, raw: &Value) -> Vec<Event> {
        let Some((turn, source)) = self.turn_usage(provider, raw) else { return Vec::new() };
        self.cumulative_usage.add(&turn);
        vec![self.envelope(session_id, provider, raw,
            json!({"type":"cost","cost":self.cumulative_usage.value(),"source":source}))]
    }

    /// A message of ours goes into the turn under way.
    ///
    /// It has no answer that ends a turn, so the turn stays whose it was, and
    /// this opens none: an agent that begins one for the message says so.
    pub fn begin_steer(&mut self) {
        self.prompted_at = Some(Utc::now());
        self.signal_standing = None;
        self.answered = None;
        self.halted = false;
        self.told_to_end = false;
        self.waiting_for_agents = false;
    }

    pub fn begin_local_prompt(&mut self) {
        self.prompted_at = Some(Utc::now());
        self.signal_standing = None;
        self.suppress_local_user = true;
        self.unprompted = false;
        self.answered = None;
        self.ends_when_quiet = false;
        self.halted = false;
        self.told_to_end = false;
        self.turn_finished = false;
        self.waiting_for_agents = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(events: &[Event]) -> Vec<Value> {
        events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap()["type"].clone())
            .collect()
    }

    fn cycle(state: &str) -> Value {
        json!({"sessionId":"remote","update":{
            "sessionUpdate":"session_info_update","_meta":{"atelier":{"cycle":state}}
        }})
    }

    fn thread_status(kind: &str) -> Value {
        json!({"sessionId":"remote","update":{
            "sessionUpdate":"session_info_update","_meta":{"codex":{"threadStatus":{"type":kind,"activeFlags":[]}}}
        }})
    }

    /// The agents that say whether they are at work: who, "I am" and "I rest".
    fn agents_that_say() -> [(&'static str, Value, Value); 2] {
        [("claude", cycle("running"), cycle("idle")), ("codex", thread_status("active"), thread_status("idle"))]
    }

    fn words(text: &str) -> Value {
        json!({"sessionId":"remote","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}})
    }

    fn command(kind: &str, status: &str) -> Value {
        json!({"sessionId":"remote","update":{
            "sessionUpdate":kind,"toolCallId":"command","title":"Run tests","kind":"execute","status":status,
            "rawInput":{"command":"cargo test"}
        }})
    }

    fn states(events: &[Event]) -> Vec<Value> {
        told(events, "session.state").into_iter().map(|event| event["state"].clone()).collect()
    }

    fn facts(normalizer: &AcpNormalizer) -> crate::workbench::status::RuntimeFacts {
        normalizer.runtime_facts(true, false, &Default::default())
    }

    /// A background command ended, Claude woke and started a turn of its own,
    /// and the chat read Ready for the two minutes it worked: no prompt of
    /// ours stood behind the turn, so nothing counted it (bw-hlu1o).
    #[test]
    fn a_turn_the_agent_starts_itself_is_open_until_its_idle() {
        let mut n = AcpNormalizer::default();
        let requests = super::super::super::status::Requests::default();
        let call = json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call","toolCallId":"woken-call","title":"Run tests",
            "kind":"execute","status":"pending","rawInput":{"command":"cargo test"}
        }});
        let states = |events: &[Event]| {
            events
                .iter()
                .filter(|e| e.kind == EventKind::SessionState)
                .map(|e| e.fields["state"].clone())
                .collect::<Vec<_>>()
        };
        n.begin_local_prompt();
        n.finish_turn("local", "claude", &json!({"stopReason":"end_turn"}));
        assert!(!n.runtime_facts(true, false, &requests).turn_open);

        n.update("local", "claude", &cycle("running"));
        assert!(n.runtime_facts(true, false, &requests).turn_open);
        assert_eq!(states(&n.update("local", "claude", &call)), vec![json!("running_tool")]);
        assert_eq!(n.runtime_facts(true, false, &requests).activity.unwrap()["state"], "running_tool");

        let over = n.update("local", "claude", &cycle("idle"));
        assert_eq!(states(&over), vec![json!("idle")]);
        assert!(!n.runtime_facts(true, false, &requests).turn_open);
        assert!(n.running_calls.is_empty());
    }

    /// Our prompt's own cycles, including the followups of a turn waiting for
    /// its subagents, belong to that prompt: their idles do not end it and
    /// their running does not make it the agent's.
    #[test]
    fn a_cycle_inside_our_prompt_is_the_prompts() {
        let mut n = AcpNormalizer::default();
        let requests = super::super::super::status::Requests::default();
        let generation = n.begin_prompt();
        requests.lock().unwrap().insert(generation);
        assert!(n.update("local", "claude", &cycle("running")).is_empty());
        assert!(!n.unprompted);
        assert!(n.update("local", "claude", &cycle("idle")).is_empty());
        assert!(n.runtime_facts(true, false, &requests).turn_open);

        // The user writes while the agent's own turn runs: the turn is the
        // prompt's from then on, and the agent's idle no longer ends it.
        let mut n = AcpNormalizer::default();
        n.update("local", "claude", &cycle("running"));
        assert!(n.unprompted);
        let generation = n.begin_prompt();
        let requests = super::super::super::status::Requests::default();
        requests.lock().unwrap().insert(generation);
        assert!(!n.unprompted);
        assert!(n.update("local", "claude", &cycle("idle")).is_empty());
        assert!(n.runtime_facts(true, false, &requests).turn_open);
    }

    /// A background command that ends during the answer is the agent's next
    /// turn, which it begins with nothing said. The answer used to close the
    /// turn, so the chat read Idle while the agent worked.
    #[test]
    fn a_turn_goes_on_after_its_answer_until_the_agent_rests() {
        for (provider, works, rests) in agents_that_say() {
            let mut n = AcpNormalizer::default();
            let generation = n.begin_prompt();
            n.update("local", provider, &works);
            n.update("local", provider, &words("Started it."));
            let answered = n.prompt_answered("local", provider, &json!({
                "stopReason":"end_turn","usage":{"totalTokens":60,"inputTokens":40,"outputTokens":20}
            }), None);
            assert_eq!(told(&answered, "message.completed").len(), 1, "{provider}");
            assert_eq!(told(&answered, "cost").len(), 1, "{provider}");
            assert!(states(&answered).is_empty(), "{provider}");
            assert!(!n.owns_prompt(generation), "{provider}");
            let now = facts(&n);
            assert!(now.turn_open && now.at_work && now.answered_at.is_some(), "{provider}: {now:?}");

            assert_eq!(states(&n.update("local", provider, &command("tool_call", "in_progress"))), ["running_tool"], "{provider}");
            let over = n.update("local", provider, &rests);
            assert_eq!(states(&over), ["idle"], "{provider}");
            assert!(told(&over, "cost").is_empty(), "{provider}: its tokens were counted twice");
            assert!(!facts(&n).turn_open, "{provider}");
        }
    }

    #[test]
    fn a_turn_that_goes_on_ends_the_way_its_answer_said() {
        for (provider, works, rests) in agents_that_say() {
            let mut n = AcpNormalizer::default();
            n.begin_prompt();
            n.update("local", provider, &works);
            n.update("local", provider, &words("Half of"));
            n.prompt_answered("local", provider, &json!({"stopReason":"max_tokens"}), None);
            let over = n.update("local", provider, &rests);
            assert_eq!(told(&over, "provider.message")[0]["signal"]["kind"], "turn_limit", "{provider}");
            assert_eq!(states(&over).last(), Some(&json!("errored")), "{provider}");

            n.update("local", provider, &works);
            let next = facts(&n);
            assert!(next.turn_open && next.activity.is_none(), "{provider}: it reads the limit of the turn before: {next:?}");
        }
    }

    /// Nothing goes on after a turn that failed or that the user stopped. What
    /// the agent does later is a turn of its own, begun with nothing said.
    #[test]
    fn a_failed_or_cancelled_answer_ends_the_turn_at_once() {
        for (provider, works, rests) in agents_that_say() {
            for (reason, failure, state) in [
                ("cancelled", None, "idle"),
                ("end_turn", Some(Failure::new(Kind::Overloaded, "Overloaded")), "errored"),
            ] {
                let mut n = AcpNormalizer::default();
                n.begin_prompt();
                n.update("local", provider, &works);
                let over = n.prompt_answered("local", provider, &json!({"stopReason":reason}), failure);
                assert_eq!(states(&over), [state], "{provider}: {reason}");
                assert!(!facts(&n).turn_open, "{provider}: {reason}");
                n.update("local", provider, &words("The build is through."));
                assert!(facts(&n).turn_open, "{provider}: {reason}");
                n.update("local", provider, &rests);
                assert!(!facts(&n).turn_open, "{provider}: {reason}");
            }
        }
    }

    /// Whatever an agent says or fails to say of its turns, a call or a
    /// compaction is work. Words alone can be the last of the turn before.
    #[test]
    fn work_that_comes_in_no_turn_opens_one() {
        let compaction = |status: &str| json!({"sessionId":"remote","update":{
            "sessionUpdate":"compaction_update","compactionId":"c1","status":status
        }});
        for provider in ["claude", "codex", "goose"] {
            for (begins, ends) in [
                (command("tool_call", "in_progress"), command("tool_call_update", "completed")),
                (compaction("in_progress"), compaction("completed")),
            ] {
                let quiet = || Instant::now().checked_sub(QUIET);
                let mut n = AcpNormalizer::default();
                n.begin_local_prompt();
                n.finish_turn("local", provider, &json!({"stopReason":"end_turn"}));
                n.update("local", provider, &words("the last of it"));
                assert!(!facts(&n).turn_open, "{provider}: {begins}");
                n.update("local", provider, &begins);
                n.seen_at_work = quiet();
                assert!(facts(&n).turn_open, "{provider}: {begins}");
                n.update("local", provider, &ends);
                assert!(facts(&n).turn_open, "{provider}: {begins}");
                n.seen_at_work = quiet();
                assert!(!facts(&n).turn_open, "{provider}: {begins}");
            }
        }
    }

    /// A message into a turn under way has no answer that ends it.
    #[test]
    fn a_message_into_a_turn_leaves_the_turn_whose_it_is() {
        for (provider, works, rests) in agents_that_say() {
            let mut n = AcpNormalizer::default();
            let generation = n.begin_prompt();
            n.begin_steer();
            assert!(n.owns_prompt(generation), "{provider}");

            // Into a turn the agent began, which ends when the agent rests.
            let mut n = AcpNormalizer::default();
            n.update("local", provider, &works);
            n.begin_steer();
            assert!(facts(&n).turn_open, "{provider}");
            assert_eq!(states(&n.update("local", provider, &rests)), ["idle"], "{provider}");
            assert!(!facts(&n).turn_open, "{provider}");

            // Into a stopped chat. The agent says so when it begins a turn for it.
            n.halt();
            n.begin_steer();
            let now = facts(&n);
            assert!(!now.turn_open && now.outcome["state"] == "idle", "{provider}: {now:?}");
            n.update("local", provider, &works);
            assert!(facts(&n).turn_open, "{provider}");
            assert!(!n.woke_after_stop(), "{provider}");
            n.update("local", provider, &rests);
            assert!(!facts(&n).turn_open, "{provider}");
        }
    }

    #[test]
    fn a_limit_met_again_keeps_the_window_it_was_first_told_with() {
        let mut n = AcpNormalizer::default();
        let mut told = |window: Option<&str>, at: &str| {
            let mut signal = json!({"kind":"usage_limit","retryAt":at});
            if let Some(window) = window {
                signal["window"] = json!(window);
            }
            n.same_limit(&mut signal);
            (signal["window"].clone(), signal["retryAt"].clone())
        };
        let first = (json!("session"), json!("2026-12-31T10:29:24+00:00"));
        assert_eq!(told(None, "2026-12-31T10:29:24+00:00").0, Value::Null, "nothing named it yet");
        assert_eq!(told(Some("session"), "2026-12-31T10:29:24+00:00"), first);
        assert_eq!(told(None, "2026-12-31T10:29:27+00:00"), first, "the same reset");
        assert_eq!(told(None, "2027-01-03T10:00:00+00:00").0, Value::Null, "another limit");
    }

    /// A chat blocked by its usage limit is still woken by its own background work, and
    /// the SDK answers each wake with only the usage limit message. That is the
    /// limit standing, not the turn going through (bw-uic5z).
    #[test]
    fn a_turn_that_says_only_its_limit_keeps_the_limit_standing() {
        let said = |text: &str| json!({"sessionId":"remote","update":{
            "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}
        }});
        let signals = |events: &[Event]| {
            events
                .iter()
                .filter(|e| e.kind == EventKind::ProviderMessage)
                .map(|e| (e.fields["signal"]["kind"].clone(), e.fields["signal"]["phase"].clone()))
                .collect::<Vec<_>>()
        };
        let mut n = AcpNormalizer::default();
        n.update("local", "claude", &cycle("running"));
        n.update("local", "claude", &said("You've hit your session limit · resets 2:10am (Asia/Karachi)"));
        let ended = n.update("local", "claude", &cycle("idle"));
        assert_eq!(signals(&ended), vec![(json!("usage_limit"), json!("active"))]);
        let state = ended.iter().rfind(|e| e.kind == EventKind::SessionState).unwrap();
        assert_eq!(state.fields["label"], "Limit reached");

        // A real answer after the reset is the limit going away.
        n.update("local", "claude", &cycle("running"));
        n.update("local", "claude", &said("Picked up where I left off."));
        let ended = n.update("local", "claude", &cycle("idle"));
        assert_eq!(signals(&ended), vec![(json!("usage_limit"), json!("resolved"))]);

        // A turn that answered, worked, and then ran into its limit ends on
        // the limit sentence too, and the limit stands (bw-b8t8n).
        let answer = |id: &str, text: &str| json!({"sessionId":"remote","update":{
            "sessionUpdate":"agent_message_chunk","messageId":id,"content":{"type":"text","text":text}
        }});
        n.update("local", "claude", &cycle("running"));
        n.update("local", "claude", &answer("m1", "Finding it."));
        n.update("local", "claude", &answer("m2", "You've hit your session limit · resets 3:20pm (Asia/Karachi)"));
        let ended = n.update("local", "claude", &cycle("idle"));
        assert_eq!(signals(&ended), vec![(json!("usage_limit"), json!("active"))]);

        // The limit sentence followed by a real answer is an answer.
        n.update("local", "claude", &cycle("running"));
        n.update("local", "claude", &answer("m3", "You've hit your session limit · resets 3:20pm (Asia/Karachi)"));
        n.update("local", "claude", &answer("m4", "Picked up where I left off."));
        let ended = n.update("local", "claude", &cycle("idle"));
        assert_eq!(signals(&ended), vec![(json!("usage_limit"), json!("resolved"))]);
    }

    #[test]
    fn a_parent_answer_waiting_for_agents_keeps_subagent_activity_until_followup_or_completion() {
        let mut n = AcpNormalizer::default();
        n.begin_local_prompt();
        let parent = json!({"sessionId":"remote","update":{
            "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Finished."}
        }});
        let waits = json!({"sessionId":"remote","update":{
            "sessionUpdate":"session_info_update","_meta":{"atelier":{"turnPhase":"waiting_for_agents"}}
        }});
        let states = |events: &[Event]| {
            events
                .iter()
                .filter(|e| e.kind == EventKind::SessionState)
                .map(|e| e.fields["state"].clone())
                .collect::<Vec<_>>()
        };
        n.update("local", "claude", &parent);
        let waiting = n.update("local", "claude", &waits);
        assert!(kinds(&waiting).contains(&json!("message.completed")));
        assert_eq!(states(&waiting), vec![json!("waiting_for_agents")]);
        assert!(n.root_assistant_messages.is_empty());
        let mut child = parent.clone();
        child["update"]["_meta"] = json!({"claudeCode":{"parentToolUseId":"subagent"}});
        assert!(states(&n.update("local", "claude", &child)).is_empty());
        assert_eq!(n.standing_now().unwrap().0, "waiting_for_agents");
        assert_eq!(
            states(&n.update("local", "claude", &parent)),
            vec![json!("streaming")]
        );
        n.update("local", "claude", &waits);
        assert_eq!(
            states(&n.finish_turn("local", "claude", &json!({"stopReason":"end_turn"}))),
            vec![json!("idle")]
        );
        assert!(states(&n.update("local", "claude", &waits)).is_empty());
        n.begin_local_prompt();
        assert_eq!(
            states(&n.update("local", "claude", &parent)),
            vec![json!("streaming")]
        );
    }

    #[test]
    fn every_provider_uses_the_same_message_mapping() {
        let raw = json!({"sessionId":"remote","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hello"}}});
        let mut claude = AcpNormalizer::default();
        let mut codex = AcpNormalizer::default();
        let a = claude.update("local", "claude", &raw);
        let b = codex.update("local", "codex", &raw);
        assert_eq!(kinds(&a), kinds(&b));
        assert_eq!(kinds(&a), vec!["message.started", "session.state", "text.delta"]);
        assert_eq!(serde_json::to_value(&a[2]).unwrap()["text"], "hello");
    }

    /// A turn the provider ends by refusing to run says so once, and says when
    /// it will run again.
    ///
    /// Taken from the user's own event log (chat `e6d3753d`, seq 5875-5884),
    /// where one session limit reached the screen three times over: as the
    /// notice, as the sentence the provider streamed just before it, and as the
    /// wire string `Internal error: … : { "errorKind": "rate_limit" }` in red
    /// underneath both. The notice was the only one of the three that did not
    /// name the time it lifts, and it is the one the user is meant to read
    /// (bw-gao7).
    #[test]
    fn a_turn_the_provider_refused_names_the_time_it_lifts_and_says_it_once() {
        let said = "You've hit your session limit · resets 9pm (Asia/Karachi)";
        let mut normalizer = AcpNormalizer::default();
        normalizer.update(
            "local",
            "claude",
            &json!({"sessionId":"remote","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":said}}}),
        );
        // The error as ACP hands it over, which is how their own arrived:
        // InternalError, the SDK's message, and the kind it named in `data`.
        let events = normalizer.fail_turn(
            "local",
            "claude",
            &json!({
                "code": -32603,
                "message": format!("Internal error: {said}"),
                "data": {"errorKind": "rate_limit"},
            }),
        );

        assert_eq!(
            kinds(&events),
            vec!["message.completed", "message.retracted", "provider.message", "session.state"],
            "the wire string is drawn beside the notice that already says it"
        );
        // The answer was the limit's sentence and nothing else.
        assert_eq!(events[1].fields["messageId"], events[0].fields["messageId"]);
        let signal = serde_json::to_value(&events[2]).unwrap();
        assert_eq!(signal["signal"]["detail"], format!("Internal error: {said}"));
        assert_eq!(signal["signal"]["window"], "session");
        assert_eq!(signal["signal"]["kind"], "usage_limit");
        assert_eq!(signal["signal"]["resets"], "resets 9pm (Asia/Karachi)");
        // And it names no message to delete. Standing IN FOR an answer is what
        // made a misfiled signal destructive (bw-by3w).
        assert!(signal["signal"]["sourceMessageId"].is_null());

        // And the chat wears the limit's own word, so the list agrees with the
        // notice on the page instead of calling it a chat that broke.
        let state = serde_json::to_value(&events[3]).unwrap();
        assert_eq!(state["state"], "stopped");
        assert_eq!(state["label"], "Limit reached");
    }

    /// An answer is an answer, whatever it happens to be about.
    ///
    /// The manager, with three of their own answers on screen and each one gone,
    /// replaced by a banner naming something that had not happened — `Sign in
    /// to continue` over an answer about a sign-in chip, `This model is
    /// unavailable` over one about a local model server, `This conversation is
    /// out of context space` over one about a search tool that saves context:
    /// "normal agent messages (non-tool calls) should never be categorized".
    ///
    /// Each sentence below is one the user would have to be able to write
    /// without the chat stopping, and each is checked to still match the prose
    /// reading first — otherwise this passes for the wrong reason the day a
    /// needle changes (bw-7pfr).
    #[test]
    fn an_ordinary_answer_that_mentions_a_condition_is_not_filed_as_one() {
        for said in [
            "The sidebar reads the condition's own word — \"Limit reached\", \
             \"Sign-in required\" — instead of a blanket \"Failed\".",
            "Nothing is listening on 8080, so the model list comes back \
             unavailable and the model is never resident.",
            "TinySearch lets a small model search the web without burning the \
             whole context window.",
        ] {
            assert!(
                crate::provider_cli::reader_of("claude").failure(said).is_some(),
                "the prose reading no longer matches, so this proves nothing: {said}"
            );
            let mut normalizer = AcpNormalizer::default();
            normalizer.update(
                "local",
                "claude",
                &json!({"sessionId":"remote","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":said}}}),
            );
            let events = normalizer.finish_turn("local", "claude", &json!({"stopReason":"end_turn"}));
            assert_eq!(
                kinds(&events),
                vec!["message.completed", "session.state"],
                "an answer was filed as the condition it described: {said}"
            );
            // And the chat is neither stopped nor broken by having said it.
            let state = serde_json::to_value(events.last().unwrap()).unwrap();
            assert_eq!(state["state"], "idle");
            assert_eq!(state["label"], "Ready");
        }
    }

    /// A notice never carries an instruction to delete a message.
    ///
    /// A turn can fail after the agent has done real work, and that answer is
    /// still the user's. The condition is drawn beside it (bw-by3w).
    #[test]
    fn a_failure_never_names_a_message_for_removal() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update(
            "local",
            "claude",
            &json!({"sessionId":"remote","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Here is the audit so far."}}}),
        );
        let events = normalizer.fail_turn(
            "local",
            "claude",
            &json!({"code": -32603, "message": "You've hit your session limit"}),
        );
        let signal = events
            .iter()
            .filter(|event| matches!(event.kind, EventKind::ProviderMessage))
            .filter_map(|event| event.fields.get("signal"))
            .next()
            .expect("the limit went unreported");
        assert_eq!(signal["kind"], "usage_limit");
        // The answer stays on the page whatever the error said.
        assert!(signal["sourceMessageId"].is_null());
        assert!(!kinds(&events).contains(&json!("message.retracted")));
    }

    /// A failure the app cannot name is still the user's only account of it.
    #[test]
    fn a_turn_that_failed_unrecognisably_still_prints_what_the_provider_said() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.fail_turn(
            "local",
            "claude",
            &json!({"code": -32603, "message": "the pipe closed"}),
        );
        assert_eq!(kinds(&events), vec!["error", "session.state"]);
        assert_eq!(
            serde_json::to_value(&events[0]).unwrap()["message"],
            "the pipe closed"
        );
        // Nothing named it, so `Failed` is the honest word and it stands.
        let state = serde_json::to_value(&events[1]).unwrap();
        assert_eq!(state["state"], "errored");
        assert_eq!(state["label"], "Failed");
    }

    /// A provider that wants signing in says so in its code, and is read there.
    ///
    /// ACP gives -32000 exactly one meaning, and the message beside it is the
    /// agent's to write — terse, empty, or in a language nobody here matches
    /// on. Everything downstream used to see the sentence alone, so this came
    /// out as an unnameable failure: a red line and `Failed`, with no sign-in
    /// offered and no way back into the chat (bw-d516).
    #[test]
    fn a_turn_refused_for_want_of_signing_in_is_read_from_its_code() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.fail_turn(
            "local",
            "claude",
            &json!({"code": -32000, "message": "Authentication required"}),
        );
        assert_eq!(
            kinds(&events),
            vec!["provider.message", "session.state"],
            "the notice stands in for the wire string, which is not written"
        );
        let signal = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(signal["signal"]["kind"], "authentication");
        assert_eq!(signal["signal"]["severity"], "blocking");
        let state = serde_json::to_value(&events[1]).unwrap();
        assert_eq!(state["state"], "stopped");
        assert_eq!(state["label"], "Sign-in required");

        // And with nothing said beside the code, the user is still told what
        // to do rather than shown an empty box.
        let mut bare = AcpNormalizer::default();
        let events = bare.fail_turn("local", "claude", &json!({"code": -32000, "message": ""}));
        let signal = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(signal["signal"]["kind"], "authentication");
        assert_eq!(
            signal["signal"]["detail"],
            "This provider needs you to sign in."
        );
    }

    /// A second refusal is the condition said again, never cleared and said
    /// again: a failed turn is not the condition going away. And an error it
    /// cannot name leaves standing what it already knew.
    #[test]
    fn a_failed_turn_never_clears_the_condition_first() {
        let mut normalizer = AcpNormalizer::default();
        let refused = json!({"code": -32000, "message": "Authentication required"});
        normalizer.fail_turn("local", "claude", &refused);
        let again = normalizer.fail_turn("local", "claude", &refused);
        assert_eq!(kinds(&again), vec!["provider.message", "session.state"]);
        assert_eq!(serde_json::to_value(&again[0]).unwrap()["signal"]["phase"], "active");

        let unknown = normalizer.fail_turn("local", "claude", &json!({"code": -32603, "message": "boom"}));
        assert!(
            !kinds(&unknown).contains(&json!("provider.message")),
            "nothing was cleared by a turn that failed"
        );
    }

    /// Test subagent: one `session/update` through the normalizer.
    fn sent(normalizer: &mut AcpNormalizer, provider: &str, update: Value) -> Vec<Event> {
        normalizer.update("local", provider, &json!({"sessionId":"remote","update":update}))
    }

    /// Codex says this outright, and every adapter that speaks the draft will.
    #[test]
    fn a_compaction_is_a_standing_and_not_a_word_in_the_conversation() {
        let mut normalizer = AcpNormalizer::default();
        sent(&mut normalizer, "codex", json!({
            "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Reading the spec."}
        }));
        let began = sent(&mut normalizer, "codex", json!({
            "sessionUpdate":"compaction_update","compactionId":"c1","status":"in_progress"
        }));
        assert_eq!(kinds(&began), vec!["session.state"]);
        assert_eq!(serde_json::to_value(&began[0]).unwrap()["state"], "compacting");

        // The summary the fold retains is the fold's product, not the agent
        // answering: it draws nothing and it joins no message.
        let chunk = sent(&mut normalizer, "codex", json!({
            "sessionUpdate":"compaction_summary_chunk","compactionId":"c1",
            "content":{"type":"text","text":"They were working on the board."}
        }));
        assert!(chunk.is_empty());

        // Not one word of any of it reached the conversation.
        assert_eq!(
            normalizer.message_text.values().map(|message| message.shown.clone()).collect::<Vec<_>>(),
            vec!["Reading the spec.".to_string()]
        );

        let done = sent(&mut normalizer, "codex", json!({
            "sessionUpdate":"compaction_update","compactionId":"c1","status":"completed"
        }));
        assert_eq!(serde_json::to_value(&done[0]).unwrap()["state"], "streaming");
    }

    /// The kinds are unstable and the status is an open string, so a value
    /// added upstream leaves the chat saying the true thing rather than
    /// dropping the fold.
    #[test]
    fn a_compaction_status_nobody_has_seen_yet_is_still_a_compaction() {
        let mut normalizer = AcpNormalizer::default();
        let began = sent(&mut normalizer, "codex", json!({
            "sessionUpdate":"compaction_update","compactionId":"c1","status":"_vendor_pausing"
        }));
        assert_eq!(serde_json::to_value(&began[0]).unwrap()["state"], "compacting");
    }

    /// Two folds open at once: the first to finish must not end the second.
    #[test]
    fn one_compaction_ending_does_not_end_another() {
        let mut normalizer = AcpNormalizer::default();
        sent(&mut normalizer, "codex", json!({
            "sessionUpdate":"compaction_update","compactionId":"a","status":"in_progress"
        }));
        sent(&mut normalizer, "codex", json!({
            "sessionUpdate":"compaction_update","compactionId":"b","status":"in_progress"
        }));
        let ended = sent(&mut normalizer, "codex", json!({
            "sessionUpdate":"compaction_update","compactionId":"a","status":"completed"
        }));
        // Still folding, so its state is the same and is not published again.
        assert_eq!(kinds(&ended), vec!["note"]);
        assert_eq!(normalizer.standing_now().map(|s| s.0), Some("compacting"));
        sent(&mut normalizer, "codex", json!({
            "sessionUpdate":"compaction_update","compactionId":"b","status":"cancelled"
        }));
        assert_eq!(normalizer.standing_now().map(|s| s.0), None);
    }

    /// The adapter shipped for Claude has no compaction kind, so it says the
    /// fold in the agent's voice. Read as words, nine of these were measured
    /// glued to the end of one real sentence (bw-ryh3.1).
    #[test]
    fn the_claude_adapters_stand_in_words_are_read_as_the_update_it_meant() {
        let mut normalizer = AcpNormalizer::default();
        sent(&mut normalizer, "claude", json!({
            "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Let me follow the existing spec's shape."}
        }));
        for _ in 0..9 {
            let beat = sent(&mut normalizer, "claude", json!({
                "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Compacting..."}
            }));
            // Only the first one says anything; the rest are the same fold.
            assert!(beat.len() <= 1);
        }
        assert_eq!(normalizer.standing_now().map(|s| s.0), Some("compacting"));
        sent(&mut normalizer, "claude", json!({
            "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"\n\nCompacting completed."}
        }));
        assert_eq!(normalizer.standing_now().map(|s| s.0), Some("streaming"));

        // The sentence is exactly the sentence the agent wrote.
        assert_eq!(
            normalizer.message_text.values().map(|message| message.shown.clone()).collect::<Vec<_>>(),
            vec!["Let me follow the existing spec's shape.".to_string()]
        );
    }

    #[test]
    fn a_fold_that_failed_carries_the_reason_and_still_ends() {
        let mut normalizer = AcpNormalizer::default();
        sent(&mut normalizer, "claude", json!({
            "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Compacting..."}
        }));
        sent(&mut normalizer, "claude", json!({
            "sessionUpdate":"agent_message_chunk",
            "content":{"type":"text","text":"\n\nCompacting failed: the summary would not fit"}
        }));
        assert_eq!(normalizer.standing_now().map(|s| s.0), None);
        assert!(normalizer.message_text.is_empty());
    }

    /// A chat that is loaded again sends each of its calls once, already done.
    #[test]
    fn a_compaction_that_arrives_done_is_counted_once() {
        let call = json!({
            "sessionUpdate":"tool_call","toolCallId":"fold","kind":"think","title":"Compact conversation",
            "status":"completed","_meta":{"contextCompaction":{"version":1}}
        });
        let mut normalizer = AcpNormalizer::default();
        let loaded = sent(&mut normalizer, "codex", call);
        assert_eq!(kinds(&loaded), vec!["tool.started", "session.state", "tool.completed", "note"]);
        assert_eq!(serde_json::to_value(&loaded[3]).unwrap()["kind"], lines::COMPACTED);
    }

    /// An adapter that dies mid-compaction sends no terminal update. The chat must
    /// not be left showing Compacting forever.
    #[test]
    fn a_compaction_does_not_outlive_the_turn_it_began_in() {
        let mut normalizer = AcpNormalizer::default();
        sent(&mut normalizer, "codex", json!({
            "sessionUpdate":"compaction_update","compactionId":"c1","status":"in_progress"
        }));
        normalizer.finish_turn("local", "codex", &json!({"stopReason":"end_turn"}));
        assert_eq!(normalizer.standing_now().map(|s| s.0), None);
    }

    #[test]
    fn finishing_a_turn_closes_the_open_message() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hello"}}}));
        let events = normalizer.finish_turn("local", "claude", &json!({"stopReason":"end_turn"}));
        assert_eq!(kinds(&events), vec!["message.completed", "session.state"]);
    }

    /// A turn can end four ways that are not "done", and the user was told
    /// none of them: the transcript went quiet and the chip said Ready. The
    /// spec asks for a refusal in particular to be shown, because the prompt
    /// it refused is dropped from the next one — retyping it is the user's
    /// obvious next move and would silently do nothing (bw-t26l.20).
    #[test]
    fn a_turn_that_stopped_short_says_so() {
        for (reason, kind) in [
            ("refusal", "refusal"),
            ("max_tokens", "turn_limit"),
            ("max_turn_requests", "turn_limit"),
        ] {
            let mut normalizer = AcpNormalizer::default();
            let events = normalizer.finish_turn("local", "claude", &json!({"stopReason":reason}));
            assert_eq!(
                kinds(&events),
                vec!["provider.message", "session.state"],
                "{reason} passed without a word"
            );
            let signal = serde_json::to_value(&events[0]).unwrap();
            assert_eq!(signal["signal"]["kind"], kind);
            assert_eq!(signal["signal"]["phase"], "active");
            assert_eq!(signal["signal"]["scope"], "turn");
            assert!(
                signal["signal"]["detail"]
                    .as_str()
                    .is_some_and(|detail| !detail.is_empty()),
                "a notice with nothing to read is not a notice"
            );
            // The persisted state now carries the condition that the sidebar
            // used to reconstruct separately. Live and reload must agree.
            let state = serde_json::to_value(&events[1]).unwrap();
            assert_eq!(state["state"], "errored");
            assert_eq!(state["label"], if kind == "refusal" { "Declined" } else { "Max turns reached" });
        }
    }

    /// An answer cut off by the runtime dying is not an answer that finished.
    ///
    /// The agent reports `end_turn` either way — the socket closes the same on
    /// a finished stream and a killed one — so without this the user is
    /// handed half an answer as the whole of it, and the chat titles itself
    /// from the fragment (bw-u6cl.9).
    #[test]
    fn an_answer_cut_off_by_a_dead_runtime_says_so_and_keeps_every_word() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update(
            "local",
            "local",
            &json!({"sessionId":"remote","update":{
                "sessionUpdate":"agent_message_chunk",
                "content":{"type":"text","text":"Working on it and still going"}
            }}),
        );
        let gone = Failure::new(Kind::EndpointLost, "The local model runtime at http://127.0.0.1:8080 stopped answering.");
        let events = normalizer.finish_turn_with("local", "local", &json!({"stopReason":"end_turn"}), Some(gone));
        // The words already said are closed off, not thrown away, and the
        // reason arrives before the chat settles.
        assert_eq!(
            kinds(&events),
            vec!["message.completed", "provider.message", "session.state"]
        );
        let notice = serde_json::to_value(&events[1]).unwrap();
        assert_eq!(notice["signal"]["kind"], "runtime_stopped");
        assert_eq!(notice["signal"]["severity"], "error");
        assert_eq!(notice["signal"]["scope"], "turn");
        let detail = notice["signal"]["detail"].as_str().unwrap_or_default();
        assert!(
            detail.contains("http://127.0.0.1:8080"),
            "the user is not told which runtime went: {detail}"
        );
        // Persist the same runtime failure that both live and restored UIs draw.
        let state = serde_json::to_value(events.last().unwrap()).unwrap();
        assert_eq!(state["state"], "errored");
        assert_eq!(state["label"], "Runtime stopped");
    }

    /// The same turn, with the runtime still answering, says nothing extra.
    #[test]
    fn an_answer_whose_runtime_is_still_there_is_taken_at_its_word() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.finish_turn("local", "local", &json!({"stopReason":"end_turn"}));
        assert_eq!(kinds(&events), vec!["session.state"]);
    }

    /// The ordinary ending, and cancelling, stay silent: one is the work being
    /// done, the other is the user's own stop button reporting success.
    #[test]
    fn an_ordinary_ending_and_a_cancelled_one_raise_no_notice() {
        for reason in ["end_turn", "cancelled"] {
            let mut normalizer = AcpNormalizer::default();
            let events = normalizer.finish_turn("local", "claude", &json!({"stopReason":reason}));
            assert_eq!(kinds(&events), vec!["session.state"], "{reason} said something");
        }
    }

    /// A tool call that is finished the moment it is announced still closes.
    ///
    /// ACP puts `status` and `content` on the creating `tool_call` as well as
    /// on its updates, so an agent that does the work before it says anything
    /// sends one notification for the whole call. This read only the id, the
    /// title and the input off it: the row span "running" forever with no
    /// output, no diff, and nothing that would ever close it (bw-t26l.20).
    #[test]
    fn a_tool_call_that_arrives_already_finished_closes_and_shows_what_it_did() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call",
            "toolCallId":"call-1",
            "title":"Edit notes.txt",
            "kind":"edit",
            "status":"completed",
            "rawInput":{"file_path":"/work/notes.txt"},
            "content":[
                {"type":"diff","path":"/work/notes.txt","oldText":"a line\n","newText":"a line\nHELLO\n"},
                {"type":"content","content":{"type":"text","text":"Applied one edit."}}
            ]
        }}));
        let seen = kinds(&events);
        assert!(seen.contains(&json!("tool.started")), "{seen:?}");
        assert!(seen.contains(&json!("diff")), "{seen:?}");
        assert!(seen.contains(&json!("tool.completed")), "{seen:?}");
        // Announced once, not twice: the second pass is told to leave the row
        // it has already drawn alone.
        assert_eq!(seen.iter().filter(|kind| **kind == json!("tool.started")).count(), 1);

        let completed = events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "tool.completed")
            .expect("the call was closed");
        assert_eq!(completed["toolCallId"], "call-1");
        assert_eq!(completed["ok"], true);
        assert_eq!(completed["summary"], "Applied one edit.");
    }

    /// A tool that answers with an image had its whole answer thrown away, and
    /// a thought that quoted a file had the whole thought thrown away: both
    /// paths read one content kind out of the five ACP carries. A screenshot
    /// tool's row said "ok" and showed nothing (bw-t26l.20).
    #[test]
    fn an_image_a_tool_answered_with_reaches_the_row_that_asked_for_it() {
        let mut normalizer = AcpNormalizer::default();
        let shot = json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call_update",
            "toolCallId":"call-1",
            "status":"in_progress",
            "content":[{"type":"content","content":{
                "type":"image", "mimeType":"image/png", "data":"iVBORw0KGgo=", "alt":"the board"
            }}]
        }});
        normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call", "toolCallId":"call-1", "title":"Screenshot", "status":"pending"
        }}));
        let events = normalizer.update("local", "claude", &shot);
        let image = events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "image")
            .expect("the tool's image is the tool's answer");
        // Hung off the call, not off a message: there is no message here, and a
        // image keyed to one that does not exist is an image nobody draws.
        assert_eq!(image["toolCallId"], "call-1");
        assert_eq!(image["messageId"], Value::Null);
        assert_eq!(image["image"]["alt"], "the board");
        assert!(image["image"]["dataUrl"].as_str().unwrap().starts_with("data:image/png;base64,"));

        // Content arrives whole on every ping, not as a delta. The same
        // screenshot on the close is the same screenshot, and it is not drawn
        // a second time.
        let mut closing = shot.clone();
        closing["update"]["status"] = json!("completed");
        let again = normalizer.update("local", "claude", &closing);
        assert_eq!(kinds(&again).iter().filter(|kind| **kind == json!("image")).count(), 0);
    }

    /// ACP states what a call IS and where it touched. Both were dropped, so
    /// the row's whole classification came from guessing at the tool's name --
    /// which works only for names the table has heard of (bw-t26l.20).
    #[test]
    fn what_acp_said_the_call_was_and_where_it_touched_reaches_the_row() {
        let mut normalizer = AcpNormalizer::default();
        let opened = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call", "toolCallId":"call-1", "title":"cargo test",
            "kind":"execute", "rawInput":{"command":"cargo test"}
        }}));
        let started = opened
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "tool.started")
            .expect("the call opened");
        assert_eq!(started["acpKind"], "execute");
        assert_eq!(started["locations"], Value::Null);

        // Where a call touched arrives on a later ping -- an agent does not know
        // which files it read until it has read them -- so that alone is worth
        // re-announcing the row for.
        let later = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call_update", "toolCallId":"call-1", "status":"in_progress",
            "locations":[
                {"path":"/work/src/lib.rs","line":42},
                {"path":"","line":1}
            ]
        }}));
        let refined = later
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "tool.started")
            .expect("the row is told where it touched");
        // The kind it already had survives, and a place with no readable path
        // is dropped rather than drawn as an empty chip.
        assert_eq!(refined["acpKind"], "execute");
        assert_eq!(refined["locations"], json!([{"path":"/work/src/lib.rs","line":42}]));

        // The same places again are not the row being told anything new.
        let again = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call_update", "toolCallId":"call-1", "status":"in_progress",
            "locations":[{"path":"/work/src/lib.rs","line":42}]
        }}));
        assert_eq!(kinds(&again).iter().filter(|kind| **kind == json!("tool.started")).count(), 0);
    }

    fn call_started(events: &[Event]) -> Value {
        events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "tool.started")
            .expect("the call opened")
    }

    /// An agent that names its tools in prose had every row fall to the raw
    /// form -- the arguments as a `key: value` dump, with no verb and no mark
    /// -- beside a Claude chat that said what the very same work was (bw-rg6p).
    #[test]
    fn a_call_an_agent_did_not_name_is_read_as_the_call_it_is() {
        let mut shell = AcpNormalizer::default();
        let ran = call_started(&shell.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call", "toolCallId":"exec-1", "kind":"execute",
            "title":"rg -n needle src", "status":"in_progress",
            "rawInput":{"command":"rg -n needle src","cwd":"/work"}
        }})));
        assert_eq!(ran["name"], "Bash", "a shell call the agent called by its command");
        // The agent's own title is untouched: it is what the row falls back to,
        // and it is the whole command rather than the sentence made of it.
        assert_eq!(ran["title"], "rg -n needle src");
        assert_eq!(ran["input"]["command"], "rg -n needle src");

        // Codex sends a read as `path`; the rules read a file by `file_path`.
        let mut reading = AcpNormalizer::default();
        let read = call_started(&reading.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call", "toolCallId":"read-1", "kind":"read",
            "title":"Read file '/work/src/lib.rs'", "status":"completed",
            "rawInput":{"path":"/work/src/lib.rs"}
        }})));
        assert_eq!(read["name"], "Read");
        assert_eq!(read["input"]["file_path"], "/work/src/lib.rs");
        assert_eq!(read["input"]["path"], "/work/src/lib.rs", "what the agent sent is kept");

        // A web search with terms in it, and a fetch.
        let mut searching = AcpNormalizer::default();
        let searched = call_started(&searching.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call", "toolCallId":"web-1", "kind":"search",
            "title":"Web search: rust pin api", "rawInput":{"type":"webSearch","query":"rust pin api"}
        }})));
        assert_eq!(searched["name"], "WebSearch");
        let mut fetching = AcpNormalizer::default();
        let fetched = call_started(&fetching.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call", "toolCallId":"web-2", "kind":"fetch",
            "title":"Open page", "rawInput":{"url":"https://example.test/a"}
        }})));
        assert_eq!(fetched["name"], "WebFetch");
    }

    /// The agent's own name for its tool is never overruled, and neither is a
    /// title this build cannot honestly improve on.
    #[test]
    fn a_call_is_only_renamed_when_acp_and_the_arguments_both_say_what_it_is() {
        let mut named = AcpNormalizer::default();
        let claude = call_started(&named.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call", "toolCallId":"call-1", "kind":"execute",
            "title":"Bash", "rawInput":{"command":"cargo test"},
            "_meta":{"claudeCode":{"toolName":"KillShell"}}
        }})));
        assert_eq!(claude["name"], "KillShell", "the SDK's own tool name is kept");

        // Codex announces an edit before it says which file, and its own title
        // -- "Editing files" -- says more than a sentence about no file at all.
        let mut bare = AcpNormalizer::default();
        let opening = call_started(&bare.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call", "toolCallId":"edit-1", "kind":"edit",
            "title":"Editing files", "status":"in_progress"
        }})));
        assert_eq!(opening["name"], "Editing files");
        assert_eq!(opening["input"], json!({}));

        // The file arrives on the next ping, and the row is read again then.
        let refined = call_started(&bare.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call_update", "toolCallId":"edit-1", "status":"completed",
            "locations":[{"path":"/work/src/lib.rs","line":12}]
        }})));
        assert_eq!(refined["name"], "Edit");
        assert_eq!(refined["input"]["file_path"], "/work/src/lib.rs");
        // A refinement that says nothing about the name does not wipe the one
        // the opening ping settled.
        assert_eq!(refined["title"], "Editing files");
    }

    /// A thought is words, and `content_words` reads the four kinds that are
    /// words. This read a bare text block only, so an agent that thought about
    /// a file by linking to it sent a thought nobody ever saw (bw-t26l.20).
    #[test]
    fn a_thought_that_links_to_a_file_is_still_a_thought() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"agent_thought_chunk",
            "content":{"type":"resource_link","uri":"file:///work/notes.txt","name":"notes.txt"}
        }}));
        let thought = events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "thinking.delta")
            .expect("a thought in any of the four word kinds is a thought");
        assert_eq!(thought["text"], "[notes.txt](file:///work/notes.txt)");
    }

    /// ACP carries five kinds of content block and this read two of them.
    /// A file linked into a message and a file carried whole in one both
    /// arrived as a machine note reading "ACP sent resource content" over a
    /// line of JSON — the user could not follow the link or read the file,
    /// and on a chat opened for reading, where an attached file is how most
    /// prompts start, that note was the prompt (bw-t26l.20).
    #[test]
    fn a_linked_file_and_a_file_carried_whole_are_both_readable() {
        let mut normalizer = AcpNormalizer::default();
        let linked = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"user_message_chunk",
            "content":{"type":"resource_link","name":"notes.md","uri":"file:///work/notes.md"}
        }}));
        assert_eq!(kinds(&linked), vec!["message.started", "text.delta"]);
        assert_eq!(
            serde_json::to_value(&linked[1]).unwrap()["text"],
            "[notes.md](file:///work/notes.md)"
        );

        let carried = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"user_message_chunk",
            "content":{"type":"resource","resource":{
                "uri":"file:///work/one.rs","mimeType":"text/x-rust","text":"fn one() {}"
            }}
        }}));
        let text = serde_json::to_value(&carried[0]).unwrap()["text"]
            .as_str()
            .unwrap()
            .to_string();
        // Where it came from, then the file itself, fenced: quoted into a
        // message, a file is not the speaker's own prose.
        assert!(text.starts_with("file:///work/one.rs"), "{text}");
        assert!(text.contains("```\nfn one() {}\n```"), "{text}");
    }

    /// An image carried as a resource is an image. Sound is not, and has
    /// nowhere to be drawn, so it stays the lossless note it always was.
    #[test]
    fn an_embedded_image_is_drawn_and_sound_stays_a_note() {
        let mut normalizer = AcpNormalizer::default();
        let drawn = normalizer.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"agent_message_chunk",
            "content":{"type":"resource","resource":{
                "uri":"file:///work/shot.png","mimeType":"image/png","blob":"aGVsbG8="
            }}
        }}));
        assert_eq!(kinds(&drawn), vec!["message.started", "session.state", "image"]);
        let image = serde_json::to_value(&drawn[2]).unwrap();
        assert_eq!(image["image"]["mime"], "image/png");
        assert_eq!(image["image"]["dataUrl"], "data:image/png;base64,aGVsbG8=");

        let heard = normalizer.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"agent_message_chunk",
            "content":{"type":"audio","mimeType":"audio/wav","data":"aGVsbG8="}
        }}));
        assert_eq!(kinds(&heard), vec!["note"]);
    }

    #[test]
    fn final_root_text_keeps_atelier_widget_post_processing() {
        let mut normalizer = AcpNormalizer::default();
        let said = normalizer.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"done\n```atelier-widget\n{\"type\":\"metrics\",\"items\":[{\"label\":\"Checks\",\"value\":\"1\"}]}\n```"}
        }}));
        // Drawn when the block closed, which is here.
        assert_eq!(kinds(&said), vec!["message.started", "session.state", "text.delta", "widget"]);
        let widget = serde_json::to_value(&said[3]).unwrap();
        assert_eq!(widget["messageId"], "acp-message-1");
        assert_eq!(widget["widget"]["type"], "metrics");

        // And not again when the turn ends, however much later that is.
        let events = normalizer.finish_turn("local", "codex", &json!({"stopReason":"end_turn"}));
        assert_eq!(kinds(&events), vec!["message.completed", "session.state"]);
    }

    #[test]
    fn a_widget_is_drawn_when_its_block_closes_not_when_the_turn_does() {
        // The manager's screen, 2026-09-04: three widgets written in one answer
        // and all three still raw JSON in a code block, because the turn that
        // wrote them went on working for another hour. A turn is not a message
        // and a message is not a block; a block is done when its fence closes.
        let mut normalizer = AcpNormalizer::default();
        let chunk = |text: &str| {
            json!({"sessionId":"remote","update":{
                "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}
            }})
        };

        let opened = normalizer.update("local", "codex", &chunk("Here it is.\n\n```atelier-widget\n{\"type\":\"table\",\"columns\":[\"a\"],"));
        // Half a block is not a block: nothing to draw yet.
        assert_eq!(kinds(&opened), vec!["message.started", "session.state", "text.delta"]);

        let closed = normalizer.update("local", "codex", &chunk("\"rows\":[[\"1\"]]}\n```\n"));
        assert_eq!(kinds(&closed), vec!["text.delta", "widget"]);
        assert_eq!(
            serde_json::to_value(&closed[1]).unwrap()["widget"]["type"],
            "table"
        );

        // Still working, and the widget is on screen already.
        let more = normalizer.update("local", "codex", &chunk(" And now the second one.\n"));
        assert_eq!(kinds(&more), vec!["text.delta"]);

        let second = normalizer.update("local", "codex", &chunk("```atelier-widget\n{\"type\":\"metrics\",\"items\":[{\"label\":\"Checks\",\"value\":\"1\"}]}\n```\n"));
        // The second one only, not the first one over again.
        assert_eq!(kinds(&second), vec!["text.delta", "widget"]);
        assert_eq!(
            serde_json::to_value(&second[1]).unwrap()["widget"]["type"],
            "metrics"
        );

        let events = normalizer.finish_turn("local", "codex", &json!({"stopReason":"end_turn"}));
        assert_eq!(kinds(&events), vec!["message.completed", "session.state"]);
    }

    #[test]
    fn thought_blocks_have_stable_identity_and_finish_before_the_answer() {
        let mut normalizer = AcpNormalizer::default();
        let first = normalizer.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"agent_thought_chunk","messageId":"thought-1","content":{"type":"text","text":"considering"}
        }}));
        let thought = serde_json::to_value(&first[0]).unwrap();
        assert_eq!(thought["messageId"], "acp-thought-1");
        let answer = normalizer.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"agent_message_chunk","messageId":"answer-1","content":{"type":"text","text":"done"}
        }}));
        assert_eq!(
            kinds(&answer),
            vec!["message.completed", "message.started", "session.state", "text.delta"]
        );
        assert_eq!(
            serde_json::to_value(&answer[0]).unwrap()["messageId"],
            "acp-thought-1"
        );
    }

    #[test]
    fn context_occupancy_is_not_mislabeled_as_additive_token_cost() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{"sessionUpdate":"usage_update","used":1200,"size":200000,"cost":{"amount":1.5,"currency":"USD"}}}));
        assert_eq!(kinds(&events), vec!["context", "cost"]);
        let context = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(context["used"], 1200);
        assert_eq!(context["window"], 200000);
        let cost = serde_json::to_value(&events[1]).unwrap();
        assert_eq!(cost["cost"]["kind"], "usd");
        assert_eq!(cost["cost"]["usd"], 1.5);
    }

    #[test]
    fn plan_entries_are_translated_to_the_canonical_todo_contract() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"plan","entries":[
                {"content":"Inspect the adapter","priority":"high","status":"in_progress"},
                {"content":"Verify the UI","priority":"medium","status":"completed","_meta":{"id":"screen-check"}}
            ]
        }}));
        let event = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(event["items"][0]["text"], "Inspect the adapter");
        assert_eq!(event["items"][0]["status"], "in_progress");
        assert!(event["items"][0]["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("acp-plan-0-")));
        assert_eq!(
            event["items"][1],
            json!({"id":"screen-check","text":"Verify the UI","status":"completed"})
        );
    }

    /// One update of a call, by an agent that sends the tool's own arguments.
    fn call_of(kind: &str, id: &str, name: &str, status: &str, input: Value, output: Value) -> Value {
        json!({"sessionId":"remote","update":{
            "sessionUpdate":kind, "toolCallId":id, "name":name, "status":status, "rawInput":input, "rawOutput":output
        }})
    }

    fn told(events: &[Event], kind: &str) -> Vec<Value> {
        events.iter().map(|event| serde_json::to_value(event).unwrap()).filter(|event| event["type"] == kind).collect()
    }

    #[test]
    fn a_checklist_is_told_again_only_when_it_changed() {
        let mut normalizer = AcpNormalizer::default();
        let mut steps = |status: &str| {
            let input = json!({"steps":[{"title":"Look","status":status}]});
            normalizer.update("local", "antigravity", &call_of("tool_call_update", "steps", "update_steps", "completed", input, Value::Null))
        };
        assert_eq!(told(&steps("in_progress"), "todo")[0]["items"][0]["status"], "in_progress");
        assert!(steps("in_progress").is_empty(), "nothing changed");
        assert_eq!(told(&steps("done"), "todo")[0]["items"][0]["status"], "completed");
    }

    #[test]
    fn a_subagents_checklist_does_not_replace_the_chats() {
        let mut normalizer = AcpNormalizer::default();
        let mut tell = |session: &str, update: Value| normalizer.update("local", "acp", &json!({"sessionId":session,"update":update}));
        tell("remote", json!({"sessionUpdate":"subagent_spawned","subagentSessionId":"child","name":"helper","task":"Look"}));
        for update in [
            json!({"sessionUpdate":"plan","entries":[{"content":"Look","status":"pending"}]}),
            json!({"sessionUpdate":"plan_update","plan":{"type":"items","planId":"1","entries":[{"content":"Look","status":"pending"}]}}),
        ] {
            assert!(told(&tell("child", update.clone()), "todo").is_empty(), "the subagent's: {update}");
            assert_eq!(told(&tell("remote", update), "todo")[0]["items"][0]["text"], "Look");
        }
    }

    #[test]
    fn a_call_that_arrives_failed_is_shown_as_failed_with_its_reason() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.begin_local_prompt();
        let events = normalizer.update("local", "antigravity", &call_of("tool_call", "1", "read_file", "failed", json!({"Path":"/gone"}), json!("There is no such file.")));
        assert_eq!(told(&events, "tool.started").len(), 1);
        let ended = &told(&events, "tool.completed")[0];
        assert_eq!((&ended["ok"], &ended["output"]), (&json!(false), &json!("There is no such file.")));
    }

    #[test]
    fn a_command_left_running_is_a_task_that_ends_after_the_turn() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.begin_local_prompt();
        let input = json!({"CommandLine":"npm run dev","IsDaemon":true,"toolSummary":"Development server"});
        normalizer.update("local", "antigravity", &call_of("tool_call", "1", "run_command", "in_progress", input.clone(), Value::Null));
        let ended = normalizer.finish_turn("local", "antigravity", &json!({"stopReason":"end_turn"}));
        assert_eq!(told(&ended, "tool.completed")[0]["ok"], true, "the turn ended, and the command did not fail");
        let task = &told(&ended, "agent.started")[0];
        assert_eq!((&task["agentId"], &task["what"]), (&json!("1"), &json!("Development server")));

        let stopped = normalizer.update("local", "antigravity", &call_of("tool_call_update", "1", "run_command", "completed", input, json!({"output":"Command output:\nbye\n","exit_code":0})));
        let task = &told(&stopped, "agent.finished")[0];
        assert_eq!((&task["agentId"], &task["state"], &task["result"]), (&json!("1"), &json!("done"), &json!("bye")));
    }

    #[test]
    fn a_turn_the_agent_began_by_itself_is_over_when_it_has_been_quiet() {
        let requests = Default::default();
        let mut normalizer = AcpNormalizer::default();
        let words = json!({"sessionId":"remote","update":{"sessionUpdate":"agent_message_chunk","messageId":"m","content":{"type":"text","text":"The server stopped."}}});
        normalizer.update("local", "antigravity", &words);
        assert!(normalizer.turn_is_owned(&requests), "the agent is at work");
        let quiet = Instant::now().checked_sub(QUIET);
        normalizer.seen_at_work = quiet;
        assert!(!normalizer.turn_is_owned(&requests));
        normalizer.update("local", "antigravity", &call_of("tool_call", "1", "run_command", "in_progress", json!({"CommandLine":"make"}), Value::Null));
        normalizer.seen_at_work = quiet;
        assert!(normalizer.turn_is_owned(&requests), "a command that runs is work");
    }

    #[test]
    fn a_plan_the_agent_went_on_from_is_not_asked_about() {
        let plan = json!({"Path":"/plan.md","Content":"## Goal","ArtifactMetadata":{"RequestFeedback":true}});
        let asked = |edits: bool| {
            let mut normalizer = AcpNormalizer::default();
            normalizer.begin_local_prompt();
            for (kind, status) in [("tool_call", "in_progress"), ("tool_call_update", "completed")] {
                normalizer.update("local", "antigravity", &call_of(kind, "1", "write_file", status, plan.clone(), json!({})));
            }
            if edits {
                let mut edit = call_of("tool_call", "2", "write_file", "in_progress", json!({"Path":"/a.txt","Content":"a"}), Value::Null);
                edit["update"]["kind"] = json!("edit");
                normalizer.update("local", "antigravity", &edit);
            }
            told(&normalizer.finish_turn("local", "antigravity", &json!({"stopReason":"end_turn"})), "plan.proposed")
        };
        let asked_about = asked(false);
        assert_eq!((&asked_about[0]["markdown"], &asked_about[0]["asMessage"]), (&json!("## Goal"), &json!(true)));
        assert!(asked(true).is_empty(), "the agent did not wait for an answer");
    }

    #[test]
    fn newer_codex_markdown_plans_keep_stable_identity_and_visible_content() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"plan_update","plan":{"type":"markdown","planId":"plan-1","content":"# Verify\n\nRun the screen check."}
        }}));
        assert_eq!(kinds(&events), vec!["plan.proposed"]);
        let event = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(event["proposalId"], "plan-1");
        assert_eq!(event["markdown"], "# Verify\n\nRun the screen check.");
        assert_eq!(event["actions"], json!([]));
    }

    #[test]
    fn partial_pinned_updates_explicitly_leave_other_settings_untouched() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.update(
            "local",
            "codex",
            &json!({"sessionId":"remote","update":{
                "sessionUpdate":"current_mode_update","currentModeId":"read-only"
            }}),
        );
        let event = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(event["permissionMode"], "untrusted");
        assert!(event["model"].is_null());
        assert!(event["effort"].is_null());
        assert!(event["collaborationMode"].is_null());
    }

    #[test]
    fn config_updates_refresh_the_catalog_and_the_selected_settings() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.set_menu(json!({
            "commands":[],"skills":[],"models":[],"efforts":[],"permissionModes":["on-request"],
            "collaborationModes":[],"agentDefinitions":[],"agentControls":["stop","park","say"]
        }));
        let events = normalizer.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"config_option_update","configOptions":[
                {"id":"model","category":"model","currentValue":"gpt-5.6-sol","options":[{"value":"gpt-5.6-sol","name":"GPT-5.6-Sol"}]},
                {"id":"reasoning_effort","category":"thought_level","currentValue":"high","options":[{"value":"high","name":"High"}]}
            ]
        }}));
        assert_eq!(kinds(&events), vec!["session.menu", "session.pinned"]);
        let menu = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(menu["models"][0]["value"], "gpt-5.6-sol");
        assert_eq!(menu["permissionModes"], json!(["on-request"]));
        let pinned = serde_json::to_value(&events[1]).unwrap();
        assert_eq!(pinned["model"], "gpt-5.6-sol");
        assert_eq!(pinned["effort"], "high");
        assert!(pinned["permissionMode"].is_null());
    }

    #[test]
    fn unknown_extensions_remain_lossless_notes_without_forging_a_signal() {
        let raw = json!({"sessionId":"remote","update":{"sessionUpdate":"future_extension","answer":42},"_meta":{"vendor":"kept"}});
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.update("local", "future", &raw);
        let event = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(event["type"], "note");
        assert_eq!(event["kind"], "acp/update/future_extension");
        assert_eq!(event["rank"], "detail");
        assert_eq!(event["audience"], "machine");
        let body: Value = serde_json::from_str(event["body"].as_str().unwrap()).unwrap();
        assert_eq!(body, raw);
    }

    #[test]
    fn non_usd_costs_stay_lossless_without_violating_the_cost_contract() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.update("local", "future", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"usage_update","used":10,"size":100,"cost":{"amount":2.5,"currency":"EUR"}
        }}));
        assert_eq!(kinds(&events), vec!["context", "note"]);
        let note = serde_json::to_value(&events[1]).unwrap();
        assert_eq!(note["kind"], "acp/cost");
        assert!(note["body"].as_str().unwrap().contains("EUR"));
    }

    /**
     * A chat with a turn in flight is never written Ready over the top of it.
     *
     * Two writes did. One is the floor under a thread status this build has no
     * word for; the other is an adapter mentioning that the chat is not
     * archived, which is a fact about filing and not about work. Either one
     * arriving mid-turn drew the chat as finished: the clock stopped, the row
     * left the working list, and nothing after it put either right — the turn
     * goes on and publishes no state of its own until it ends.
     *
     * The manager saw the other half of it too: "some chats are straight up
     * showing as idle even they are are working" (bw-xfb4).
     */
    /// The one clock ACP reports about a session, taken from the wire.
    ///
    /// `SessionInfoUpdate` carries `title` and `updatedAt`, and either may
    /// arrive alone. A chat whose agent says only "this was worked in at
    /// 10:01" used to have that dropped, leaving the app to date the row from
    /// the provider's own file — which is the provider-specific reading the
    /// protocol exists to replace (bw-t26l.22).
    #[test]
    fn an_agents_own_activity_clock_is_taken_from_the_wire_without_a_title() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.update(
            "local",
            "any-provider",
            &json!({"sessionId":"remote","update":{
                "sessionUpdate":"session_info_update","updatedAt":"2026-09-02T05:01:00.100Z"
            }}),
        );
        let pinned = events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "session.pinned")
            .expect("the agent's clock was dropped for want of a title beside it");
        assert_eq!(pinned["updatedAt"], "2026-09-02T05:01:00.100Z");
        assert!(pinned["title"].is_null(), "a chat with no new name was renamed");
    }

    #[test]
    fn a_turn_in_flight_is_never_written_ready_over_the_top_of() {
        let states = |events: &[Event]| -> Vec<String> {
            events
                .iter()
                .map(|event| serde_json::to_value(event).unwrap())
                .filter(|event| event["type"] == "session.state")
                .map(|event| event["state"].as_str().unwrap_or_default().to_string())
                .collect()
        };
        let filing = json!({"sessionId":"remote","update":{
            "sessionUpdate":"session_info_update","_meta":{"codex":{"archived":false}}
        }});
        let unknown = json!({"sessionId":"remote","update":{
            "sessionUpdate":"session_info_update","_meta":{"codex":{"threadStatus":{"type":"quiescing"}}}
        }});

        // At rest both still say Ready: a chat with nothing in flight is Ready,
        // and this takes nothing away from that.
        let mut resting = AcpNormalizer::default();
        assert_eq!(states(&resting.update("local", "codex", &filing)), vec!["idle"]);
        assert_eq!(states(&resting.update("local", "codex", &unknown)), vec!["idle"]);

        // Mid-turn neither of them speaks.
        let mut working = AcpNormalizer::default();
        working.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call","toolCallId":"call-1","title":"Run the tests",
            "kind":"execute","rawInput":{"command":"cargo test --lib"}
        }}));
        assert!(working.turn_is_open());
        assert_eq!(
            states(&working.update("local", "codex", &filing)),
            Vec::<String>::new(),
            "a chat mid-turn was drawn as finished because it was not archived"
        );
        assert_eq!(
            states(&working.update("local", "codex", &unknown)),
            Vec::<String>::new(),
            "a status this build has no word for stopped a turn that was running"
        );

        // And the turn's own ending still says it, which is the one write that
        // is entitled to.
        assert_eq!(
            states(&working.finish_turn("local", "codex", &json!({"stopReason":"end_turn"}))),
            vec!["idle"]
        );
    }

    #[test]
    fn codex_lifecycle_metadata_becomes_the_shared_rich_session_state() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.update(
            "local",
            "codex",
            &json!({"sessionId":"remote","update":{
                "sessionUpdate":"session_info_update","_meta":{"codex":{"threadStatus":{
                    "type":"active","activeFlags":["waitingOnApproval"]
                }}}
            }}),
        );
        assert_eq!(kinds(&events), vec!["session.state"]);
        let state = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(state["state"], "waiting_permission");
        assert_eq!(state["label"], "Needs input");
    }

    #[test]
    fn typed_provider_failures_are_semantic_and_resolve_after_a_successful_turn() {
        let mut normalizer = AcpNormalizer::default();
        let failed = normalizer.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"session_info_update","_meta":{"jetbrains":{"air":{"sessionFailure":{
                "id":"turn-1:error","revision":1,"category":"service","severity":"error",
                "title":"Codex is temporarily overloaded.","actions":["retry"]
            }}}}
        }}));
        assert_eq!(kinds(&failed), vec!["provider.message", "session.state"]);
        let active = serde_json::to_value(&failed[0]).unwrap();
        assert_eq!(active["signal"]["kind"], "service_unavailable");
        assert_eq!(active["signal"]["phase"], "active");
        let recovered = normalizer.finish_turn("local", "codex", &json!({"stopReason":"end_turn"}));
        assert_eq!(kinds(&recovered), vec!["provider.message", "session.state"]);
        let resolved = serde_json::to_value(&recovered[0]).unwrap();
        assert_eq!(resolved["signal"]["id"], "turn-1:error");
        assert_eq!(resolved["signal"]["phase"], "resolved");
    }

    #[test]
    fn prompt_level_typed_failures_do_not_end_with_a_false_ready_state() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.finish_turn(
            "local",
            "codex",
            &json!({
                "stopReason":"end_turn","_meta":{"jetbrains":{"air":{"sessionFailure":{
                    "id":"turn-2:error","category":"connection","severity":"error",
                    "title":"Connection to Codex was lost."
                }}}}
            }),
        );
        assert_eq!(kinds(&events), vec!["provider.message", "session.state"]);
        let signal = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(signal["signal"]["kind"], "network");
        let state = serde_json::to_value(&events[1]).unwrap();
        assert_eq!(state["state"], "errored");
        assert_eq!(state["label"], "Connection lost");
    }

    #[test]
    fn repeated_identical_chunks_keep_distinct_provider_event_ids() {
        let raw = json!({"sessionId":"remote","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":" "}}});
        let mut normalizer = AcpNormalizer::default();
        let first = normalizer.update("local", "claude", &raw);
        let second = normalizer.update("local", "claude", &raw);
        assert_ne!(
            serde_json::to_value(&first[1]).unwrap()["providerEvent"]["eventId"],
            serde_json::to_value(&second[0]).unwrap()["providerEvent"]["eventId"]
        );
    }

    #[test]
    fn locally_recorded_user_prompt_is_not_echoed_twice() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.begin_local_prompt();
        let user = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"hello"}}}));
        assert!(user.is_empty());
        let agent = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hi"}}}));
        assert_eq!(kinds(&agent), vec!["message.started", "session.state", "text.delta"]);
        let delayed = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"hello"}}}));
        assert!(delayed.is_empty());
        normalizer.finish_turn("local", "claude", &json!({"stopReason":"end_turn"}));
        let external = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"from elsewhere"}}}));
        assert_eq!(kinds(&external), vec!["message.started", "text.delta"]);
    }

    #[test]
    fn native_subagent_sessions_map_to_the_shared_agent_lifecycle() {
        let mut normalizer = AcpNormalizer::default();
        let spawned = normalizer.update("local", "codex", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"subagent_spawned",
            "subagentSessionId":"child-1","name":"Researcher","task":"Check the protocol","capabilities":{}}
        }));
        assert_eq!(kinds(&spawned), vec!["tool.started", "agent.started"]);
        assert_eq!(
            serde_json::to_value(&spawned[0]).unwrap()["name"],
            "Agent"
        );
        assert_eq!(serde_json::to_value(&spawned[1]).unwrap()["kind"], "subagent");
        let child = normalizer.update(
            "local",
            "codex",
            &json!({
                "sessionId":"child-1", "update":{"sessionUpdate":"agent_message_chunk",
                "messageId":"child-message","content":{"type":"text","text":"Done"}}
            }),
        );
        let message = serde_json::to_value(&child[0]).unwrap();
        assert_eq!(message["parentToolCallId"], "child-1");
        let usage = normalizer.update(
            "local",
            "codex",
            &json!({
                "sessionId":"root", "update":{"sessionUpdate":"subagent_usage_update",
                "subagentSessionId":"child-1","usage":{"seconds":0,"tokens":850,"calls":0}}
            }),
        );
        assert_eq!(kinds(&usage), vec!["cost", "agent.progress"]);
        let cost = serde_json::to_value(&usage[0]).unwrap();
        assert_eq!(cost["cost"]["total"], 850);
        assert_eq!(cost["cost"]["delegated"], 850);
        let usage = serde_json::to_value(&usage[1]).unwrap();
        assert_eq!(usage["tokens"], 850);
        assert_eq!(usage["finalUsage"], true);
        let finished = normalizer.update(
            "local",
            "codex",
            &json!({
                "sessionId":"root", "update":{"sessionUpdate":"subagent_state_update",
                "subagentSessionId":"child-1","state":"completed",
                "_meta":{"atelier.dev/usage":{"seconds":12,"tokens":900,"calls":4,"model":"gpt-5.6-sol"}}}
            }),
        );
        // And the call that stood for it in the conversation ends with it.
        assert_eq!(kinds(&finished), vec!["cost", "agent.finished", "tool.completed"]);
        let cost = serde_json::to_value(&finished[0]).unwrap();
        assert_eq!(cost["cost"]["total"], 900);
        let ended = serde_json::to_value(&finished[2]).unwrap();
        assert_eq!(ended["toolCallId"], "child-1");
        assert_eq!(ended["ok"], true);
        let finished = serde_json::to_value(&finished[1]).unwrap();
        assert_eq!(finished["seconds"], 12);
        assert_eq!(finished["tokens"], 900);
        assert_eq!(finished["calls"], 4);
        assert_eq!(finished["model"], "gpt-5.6-sol");
    }

    /// Claude restarts a finished background subagent when the main agent
    /// sends it a message. The adapter announces it again under its own id,
    /// marked `atelier.dev/resumed`, and its messages still carry the first
    /// Agent call's id. The row it already has runs again; no second row and
    /// no second "Spawn child agent" call is drawn, and its new answer is
    /// only what it said this time.
    #[test]
    fn a_subagent_restarted_by_send_message_runs_again_in_its_own_row() {
        let spawn = |resumed: bool| {
            let mut update = json!({"sessionUpdate":"subagent_spawned","subagentSessionId":"a1",
                "name":"Explore","task":"Audit login","capabilities":{}});
            if resumed {
                update["_meta"] = json!({"atelier.dev/resumed": true});
            }
            json!({"sessionId":"root","update":update})
        };
        let said = |text: &str, id: &str| json!({"sessionId":"a1","update":{"sessionUpdate":"agent_message_chunk",
            "messageId":id,"content":{"type":"text","text":text},
            "_meta":{"claudeCode":{"parentToolUseId":"toolu_agent"}}}});
        let finish = json!({"sessionId":"root","update":{"sessionUpdate":"subagent_state_update",
            "subagentSessionId":"a1","state":"completed"}});

        let mut normalizer = AcpNormalizer::default();
        normalizer.update("local", "claude", &spawn(false));
        normalizer.update("local", "claude", &said("Login is fine.", "m1"));
        normalizer.update("local", "claude", &finish);

        let resumed = normalizer.update("local", "claude", &spawn(true));
        assert_eq!(kinds(&resumed), vec!["agent.resumed"]);
        assert_eq!(serde_json::to_value(&resumed[0]).unwrap()["agentId"], "a1");
        let started = |events: Vec<_>| {
            events
                .iter()
                .map(|event| serde_json::to_value(event).unwrap())
                .find(|event| event["type"] == "message.started")
                .expect("the restarted subagent's message is drawn")
        };
        let message = started(normalizer.update("local", "claude", &said("Logout is fine too.", "m2")));
        assert_eq!(message["parentToolCallId"], "a1");
        let ended = normalizer.update("local", "claude", &finish);
        let finished = ended
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "agent.finished")
            .expect("the second run finishes");
        assert_eq!(finished["result"], "Logout is fine too.");

        // A server that restarted in between knows nothing of the first run.
        let mut fresh = AcpNormalizer::default();
        let resumed = fresh.update("local", "claude", &spawn(true));
        assert_eq!(kinds(&resumed), vec!["agent.resumed"]);
        let message = started(fresh.update("local", "claude", &said("Logout is fine too.", "m3")));
        assert_eq!(message["parentToolCallId"], "a1");
    }

    /// A `tool_call` notification routinely carries no `rawInput`: ACP
    /// announces the call and sends what it was given on a later
    /// `tool_call_update`. The wire contract says a started call's `input` is
    /// an object, and handing the absence straight through wrote a null into
    /// the durable record that every later reader of the row broke on
    /// (bw-t26l.20).
    #[test]
    fn a_call_announced_before_its_arguments_starts_with_none_rather_than_null() {
        let mut normalizer = AcpNormalizer::default();
        let announced = normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"root", "update":{"sessionUpdate":"tool_call",
                "toolCallId":"call-1","title":"Read file '/w/a.rs'","kind":"read"}
            }),
        );
        let started = serde_json::to_value(&announced[0]).unwrap();
        assert_eq!(started["input"], json!({}));

        let refined = normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"root", "update":{"sessionUpdate":"tool_call_update",
                "toolCallId":"call-1","rawInput":{"file_path":"/w/a.rs"}}
            }),
        );
        let started = serde_json::to_value(&refined[0]).unwrap();
        assert_eq!(started["input"]["file_path"], "/w/a.rs");
    }

    #[test]
    fn provider_collaboration_wait_uses_the_shared_tool_name_and_child_name() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update(
            "local",
            "codex",
            &json!({
                "sessionId":"root", "update":{"sessionUpdate":"subagent_spawned",
                "subagentSessionId":"child-1","name":"Researcher","task":"Check the protocol"}
            }),
        );
        let waited = normalizer.update(
            "local",
            "codex",
            &json!({
                "sessionId":"root", "update":{"sessionUpdate":"tool_call",
                "toolCallId":"wait-1","title":"wait","rawInput":{"receiverThreadIds":[]},
                "_meta":{"codex":{"collaboration":{"tool":"wait"}}}}
            }),
        );
        let tool = serde_json::to_value(&waited[0]).unwrap();
        assert_eq!(tool["name"], "WaitForAgent");
        assert_eq!(tool["title"], "WaitForAgent");
        assert_eq!(tool["input"]["to"], "Researcher");
    }

    #[test]
    fn claude_subagent_metadata_preserves_parent_attribution() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
                "messageId":"sub-message","content":{"type":"text","text":"Child answer"},
                "_meta":{"claudeCode":{"parentToolUseId":"agent-tool-1"}}}
            }),
        );
        let started = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(started["parentToolCallId"], "agent-tool-1");
    }

    #[test]
    fn prompt_usage_becomes_one_cumulative_token_snapshot() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.finish_turn(
            "local",
            "claude",
            &json!({
                "stopReason":"end_turn", "usage":{"totalTokens":60,"inputTokens":40,
                "outputTokens":20,"thoughtTokens":5,"cachedReadTokens":10,"cachedWriteTokens":2}
            }),
        );
        let cost = events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "cost")
            .unwrap();
        assert_eq!(cost["cost"]["total"], 60);
        assert_eq!(cost["cost"]["cacheRead"], 10);
    }

    #[test]
    fn accounting_quota_extends_saved_usage_without_counting_the_root_twice() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.seed_usage(Some(&json!({
            "kind":"tokens", "input":70, "output":30, "total":100,
            "thinking":5, "cacheRead":20, "cacheWrite":0
        })));
        let events = normalizer.finish_turn(
            "local",
            "claude",
            &json!({
                "stopReason":"end_turn",
                "usage":{"inputTokens":40,"outputTokens":20,"totalTokens":60},
                "_meta":{"quota":{
                    "token_count":{"inputTokens":40,"outputTokens":20,"totalTokens":60},
                    "model_usage":[
                        {"model":"claude-opus","token_count":{"inputTokens":50,"outputTokens":20,"cachedInputTokens":10,"totalTokens":80}},
                        {"model":"claude-haiku","token_count":{"inputTokens":15,"outputTokens":5,"totalTokens":20}}
                    ]
                }}
            }),
        );
        let cost = events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "cost")
            .unwrap();
        assert_eq!(cost["source"], "acp-accounting-quota");
        assert_eq!(cost["cost"]["total"], 200);
        assert_eq!(cost["cost"]["input"], 135);
        assert_eq!(cost["cost"]["output"], 55);
        assert_eq!(cost["cost"]["cacheRead"], 30);
    }

    #[test]
    fn structured_images_and_diffs_keep_the_frontend_contract() {
        let mut normalizer = AcpNormalizer::default();
        let image = normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"agent_message_chunk",
                "content":{"type":"image","mimeType":"image/png","data":"aGVsbG8="}}
            }),
        );
        let image = serde_json::to_value(&image[2]).unwrap();
        assert_eq!(image["type"], "image");
        assert!(image["image"]["dataUrl"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));

        let diff = normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"tool_call_update",
                "toolCallId":"edit-1","status":"completed","content":[
                    {"type":"diff","path":"/tmp/a","oldText":"before","newText":"after"}
                ],"rawOutput":[{"type":"text","text":"changed"}]}
            }),
        );
        assert_eq!(kinds(&diff), vec!["diff", "tool.completed"]);
        let completed = serde_json::to_value(&diff[1]).unwrap();
        assert_eq!(completed["ok"], true);
        assert_eq!(completed["output"], "changed");
    }

    #[test]
    fn late_tool_input_and_subagent_type_refine_the_existing_rows() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"tool_call",
                "toolCallId":"agent-1","title":"Task","rawInput":{},
                "_meta":{"claudeCode":{"toolName":"Agent","subagent":true}}}
            }),
        );
        let refined = normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"tool_call_update",
                "toolCallId":"agent-1","status":"in_progress",
                "rawInput":{"subagent_type":"general-purpose","description":"Check the port"},
                "_meta":{"claudeCode":{"toolName":"Agent","subagent":true}}}
            }),
        );
        // The standing again with it: what this ping refines is the call in
        // flight, and the chat's own line says that call in the screen's words
        // (bw-gci9), so arguments arriving late change what it reads.
        assert_eq!(
            kinds(&refined),
            vec![
                "tool.started",
                "agent.identified",
                "tool.progress",
                "session.state"
            ]
        );
        let tool = serde_json::to_value(&refined[0]).unwrap();
        assert_eq!(tool["input"]["subagent_type"], "general-purpose");
        let agent = serde_json::to_value(&refined[1]).unwrap();
        assert_eq!(agent["agentType"], "general-purpose");
    }

    #[test]
    fn goose_delegate_uses_the_shared_subagent_lifecycle() {
        let mut normalizer = AcpNormalizer::default();
        let started = normalizer.update(
            "local",
            "local",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"tool_call",
                "toolCallId":"delegate-1","title":"Delegate","rawInput":{
                    "source":"reviewer","instructions":"Review the patch","model":"qwen3"
                },"_meta":{"goose":{"toolCall":{"toolName":"delegate"}}}}
            }),
        );
        assert_eq!(kinds(&started), vec!["tool.started", "session.state", "agent.started"]);
        let agent = serde_json::to_value(&started[2]).unwrap();
        assert_eq!(agent["what"], "Review the patch");
        assert_eq!(agent["agentType"], "reviewer");
        assert_eq!(agent["model"], "qwen3");

        let finished = normalizer.update(
            "local",
            "local",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"tool_call_update",
                "toolCallId":"delegate-1","status":"completed",
                "rawInput":{"source":"reviewer","instructions":"Review the patch"},
                "content":[{"type":"content","content":{"type":"text","text":"Looks good"}}]}
            }),
        );
        assert_eq!(
            kinds(&finished),
            vec!["tool.started", "tool.completed", "agent.finished"]
        );
        let agent = serde_json::to_value(finished.last().unwrap()).unwrap();
        assert_eq!(agent["state"], "done");
        assert_eq!(agent["result"], "Looks good");
    }

    #[test]
    fn claude_structured_child_accounting_reaches_the_shared_terminal_row() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"tool_call",
                "toolCallId":"agent-1","title":"Audit","rawInput":{"prompt":"Review it"},
                "_meta":{"claudeCode":{"toolName":"Agent","subagent":true}}}
            }),
        );
        let events = normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"tool_call_update",
                "toolCallId":"agent-1","status":"completed","rawOutput":"Complete",
                "_meta":{"claudeCode":{"toolName":"Agent"},
                "atelier.dev/usage":{"seconds":21,"tokens":11735,"calls":2,
                "includedInPromptUsage":true}}}
            }),
        );
        assert_eq!(kinds(&events), vec!["tool.completed", "agent.finished"]);
        let finished = events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "agent.finished")
            .unwrap();
        assert_eq!(finished["seconds"], 21);
        assert_eq!(finished["tokens"], 11735);
        assert_eq!(finished["calls"], 2);

        let settled = normalizer.finish_turn(
            "local",
            "claude",
            &json!({
                "stopReason":"end_turn",
                "usage":{"inputTokens":10,"outputTokens":5,"totalTokens":15},
                "_meta":{"quota":{"model_usage":[{
                    "model":"claude-opus","token_count":{
                        "inputTokens":10000,"outputTokens":1735,"totalTokens":11735
                    }
                }]}}
            }),
        );
        let cost = settled
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "cost")
            .unwrap();
        assert_eq!(cost["cost"]["total"], 11735);
        assert_eq!(cost["cost"]["delegated"], 11735);
    }

    #[test]
    fn native_async_tasks_use_the_same_provider_neutral_agent_rows() {
        let mut normalizer = AcpNormalizer::default();
        let started = normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"async_task_spawned",
                "asyncTaskId":"task-1","name":"Build release","taskType":"shell",
                "description":"cargo build --release","showInTranscript":true,"canStop":true}
            }),
        );
        assert_eq!(kinds(&started), vec!["agent.started"]);
        let started = serde_json::to_value(&started[0]).unwrap();
        assert_eq!(started["kind"], "command");
        assert_eq!(started["toolCallId"], Value::Null);

        let progress = normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"async_task_progress",
                "asyncTaskId":"task-1","summary":"Linking","lastToolName":"Bash",
                "usage":{"totalTokens":500,"toolUses":3,"durationMs":2499}}
            }),
        );
        let progress = serde_json::to_value(&progress[0]).unwrap();
        assert_eq!(progress["type"], "agent.progress");
        assert_eq!(progress["seconds"], 2);
        assert_eq!(progress["tokens"], 500);
        assert_eq!(progress["calls"], 3);
        assert_eq!(progress["doing"], "Linking");

        let finished = normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"async_task_state_update",
                "asyncTaskId":"task-1","state":"completed","summary":"Built"}
            }),
        );
        let finished = serde_json::to_value(&finished[0]).unwrap();
        assert_eq!(finished["type"], "agent.finished");
        assert_eq!(finished["state"], "done");
        assert_eq!(finished["result"], "Built");
    }

    /// The kinds of tokens are added up too, a subagent that runs again is
    /// counted once, and so is a workflow that ends after its call.
    #[test]
    fn what_subagents_and_workflows_used_is_part_of_the_chats_tokens() {
        let mut normalizer = AcpNormalizer::default();
        let mut cost = |update: Value| {
            let events = normalizer.update("local", "deepseek", &json!({"sessionId":"remote","update":update}));
            let events: Vec<_> = events.iter().map(|event| serde_json::to_value(event).unwrap()).collect();
            let of = |kind: &str| events.iter().find(|event| event["type"] == kind).cloned().unwrap_or_default();
            (of("cost")["cost"].clone(), of("agent.finished"))
        };
        let used = |fresh: i64, cached: i64| json!({"atelier.dev/usage":{
            "seconds":4, "tokens":fresh + cached + 20, "calls":2, "model":"some-model", "includedInPromptUsage":false,
            "inputTokens":fresh, "cachedReadTokens":cached, "outputTokens":20, "totalTokens":fresh + cached + 20}});
        cost(json!({"sessionUpdate":"subagent_spawned","subagentSessionId":"child","name":"reader","task":"Read"}));
        let ended = |usage: Value| json!({"sessionUpdate":"subagent_state_update","subagentSessionId":"child","state":"completed","_meta":usage});
        let (first, _) = cost(ended(used(100, 50)));
        assert_eq!((&first["input"], &first["cacheRead"], &first["total"], &first["delegated"]), (&json!(100), &json!(50), &json!(170), &json!(170)));
        let (again, _) = cost(ended(used(130, 60)));
        assert_eq!((&again["input"], &again["cacheRead"], &again["output"], &again["total"]), (&json!(130), &json!(60), &json!(20), &json!(210)));

        cost(json!({"sessionUpdate":"async_task_spawned","asyncTaskId":"run","taskType":"workflow","name":"look"}));
        let (all, run) = cost(json!({"sessionUpdate":"async_task_state_update","asyncTaskId":"run","state":"completed","_meta":used(10, 0)}));
        assert_eq!((&all["total"], &all["delegated"]), (&json!(240), &json!(240)));
        assert_eq!((&run["tokens"], &run["calls"], &run["model"]), (&json!(30), &json!(2), &json!("some-model")));
    }

    /// One command, told in four messages, put back together as one terminal.
    ///
    /// Exactly the shape a live Claude chat sent on 2026-09-04, in order: the
    /// call names a terminal and says nothing else about it; the command line
    /// arrives on its own; what it printed arrives on a message with no
    /// content at all; and the exit code arrives on the close, by which time
    /// the output is no longer available again.
    ///
    /// Read one message at a time -- which is how this was written first --
    /// the close said a command with no command line, no output, and an exit
    /// code, and the screen drew exactly that (bw-t26l.20).
    #[test]
    fn a_command_told_in_pieces_is_one_terminal_by_the_end() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update("local", "claude", &json!({
            "sessionId":"remote","update":{"sessionUpdate":"tool_call","toolCallId":"call-1",
            "title":"Terminal","status":"pending","kind":"execute","rawInput":{},
            "content":[{"type":"terminal","terminalId":"call-1"}],
            "_meta":{"claudeCode":{"toolName":"Bash"},"terminal_info":{"terminal_id":"call-1"}}}
        }));
        normalizer.update("local", "claude", &json!({
            "sessionId":"remote","update":{"sessionUpdate":"tool_call_update","toolCallId":"call-1",
            "title":"printf 'FAIL\\n'; exit 3","kind":"execute",
            "rawInput":{"command":"printf 'FAIL\\n'; exit 3","description":"Fail on purpose"},
            "_meta":{"claudeCode":{"toolName":"Bash"}}}
        }));
        let printed = normalizer.update("local", "claude", &json!({
            "sessionId":"remote","update":{"sessionUpdate":"tool_call_update","toolCallId":"call-1",
            "_meta":{"terminal_output":{"terminal_id":"call-1","data":"\u{1b}[31mFAIL\u{1b}[0m"}}}
        }));
        // The output is on the row while the command is still going, which is
        // the whole reason a terminal is drawn rather than an answer printed.
        let ping = serde_json::to_value(printed.last().unwrap()).unwrap();
        assert_eq!(ping["type"], "tool.progress");
        assert_eq!(ping["terminal"]["output"], "\u{1b}[31mFAIL\u{1b}[0m");
        assert_eq!(ping["terminal"]["command"], "printf 'FAIL\\n'; exit 3");
        assert_eq!(ping["terminal"]["running"], true);

        let closed = normalizer.update("local", "claude", &json!({
            "sessionId":"remote","update":{"sessionUpdate":"tool_call_update","toolCallId":"call-1",
            "status":"failed","content":[{"type":"terminal","terminalId":"call-1"}],
            "_meta":{"claudeCode":{"toolName":"Bash"},
                "terminal_exit":{"terminal_id":"call-1","exit_code":3,"signal":null}}}
        }));
        let over = serde_json::to_value(closed.last().unwrap()).unwrap();
        assert_eq!(over["type"], "tool.completed");
        assert_eq!(over["terminal"]["command"], "printf 'FAIL\\n'; exit 3");
        // Carried from two messages back: the close said nothing about what
        // was printed, and a row that believed it would have emptied itself
        // in front of the user.
        assert_eq!(over["terminal"]["output"], "\u{1b}[31mFAIL\u{1b}[0m");
        assert_eq!(over["terminal"]["exitCode"], 3);
        assert_eq!(over["terminal"]["running"], false);
        // And everything that asks what a call printed is answered too, not
        // just the screen that reads the terminal.
        assert!(over["output"].as_str().unwrap().contains("FAIL"));
    }

    /// The claude adapter never sends `async_task_spawned`. A command left
    /// running and a workflow launched come back as ordinary calls that
    /// complete, and the only word about where the work went is in the tool's
    /// own answer — `backgroundTaskId` for a shell, `async_launched` with a
    /// `taskId` for the rest. Both measured on 2026-09-03 against the pinned
    /// adapter, on a turn that left one command running and launched one
    /// workflow: the panel beside that chat had neither on it (bw-t26l.20).
    #[test]
    fn work_the_chat_left_running_gets_a_row_the_call_alone_would_not() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update("local", "claude", &json!({
            "sessionId":"remote","update":{"sessionUpdate":"tool_call","toolCallId":"call-bash",
            "title":"python3 -c 'import time; time.sleep(240)'","status":"in_progress",
            "_meta":{"claudeCode":{"toolName":"Bash"}}}
        }));
        let handed = normalizer.update("local", "claude", &json!({
            "sessionId":"remote","update":{"sessionUpdate":"tool_call_update","toolCallId":"call-bash",
            "status":"in_progress","_meta":{"claudeCode":{"toolName":"Bash","toolResponse":{
                "stdout":"","stderr":"","interrupted":false,"backgroundTaskId":"bvah8rxvt"
            }}}}
        }));
        let row = serde_json::to_value(handed.last().unwrap()).unwrap();
        assert_eq!(row["type"], "agent.started");
        assert_eq!(row["agentId"], "bvah8rxvt");
        assert_eq!(row["kind"], "command");
        assert_eq!(row["toolCallId"], "call-bash");
        // The command itself, which is what the user is looking for the row by.
        assert_eq!(row["what"], "python3 -c 'import time; time.sleep(240)'");

        // Said again on the call closing is the same news: one row, not two.
        let closed = normalizer.update("local", "claude", &json!({
            "sessionId":"remote","update":{"sessionUpdate":"tool_call_update","toolCallId":"call-bash",
            "status":"completed","rawOutput":"Command running in background with ID: bvah8rxvt.",
            "_meta":{"claudeCode":{"toolName":"Bash","toolResponse":{"backgroundTaskId":"bvah8rxvt"}}}}
        }));
        assert_eq!(kinds(&closed), vec!["tool.completed"]);

        let launched = normalizer.update("local", "claude", &json!({
            "sessionId":"remote","update":{"sessionUpdate":"tool_call_update","toolCallId":"call-wf",
            "status":"in_progress","_meta":{"claudeCode":{"toolName":"Workflow","toolResponse":{
                "status":"async_launched","taskId":"wepek3i68","taskType":"local_workflow",
                "workflowName":"two-ones","summary":"Two agents each reply with the single word ONE",
                "runId":"wf_20f2d55b-250"
            }}}}
        }));
        let run = serde_json::to_value(launched.last().unwrap()).unwrap();
        assert_eq!(run["type"], "agent.started");
        assert_eq!(run["agentId"], "wepek3i68");
        assert_eq!(run["kind"], "run");
        // Its own summary, not the script: what the run is for is the only part
        // of it a reader can act on.
        assert_eq!(run["what"], "Two agents each reply with the single word ONE");
    }

    /// A subagent started asynchronously is launched the same way, and it
    /// already has a row from the call that sent it. A second row would be the
    /// panel counting one task twice (bw-t26l.20).
    #[test]
    fn a_subagent_launched_asynchronously_keeps_the_one_row_it_has() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update("local", "claude", &json!({
            "sessionId":"remote","update":{"sessionUpdate":"tool_call","toolCallId":"call-task",
            "title":"Task","status":"in_progress","rawInput":{"description":"Audit the tests"},
            "_meta":{"claudeCode":{"toolName":"Task"}}}
        }));
        let launched = normalizer.update("local", "claude", &json!({
            "sessionId":"remote","update":{"sessionUpdate":"tool_call_update","toolCallId":"call-task",
            "status":"in_progress","_meta":{"claudeCode":{"toolName":"Task","toolResponse":{
                "status":"async_launched","taskId":"task-9","taskType":"agent","isAsync":true
            }}}}
        }));
        assert!(
            !kinds(&launched).iter().any(|kind| kind == "agent.started"),
            "a subagent's own call opened a second row: {:?}",
            kinds(&launched)
        );
    }

    #[test]
    fn goose_async_delegate_finishes_when_its_load_returns() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update(
            "local",
            "local",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"tool_call",
                "toolCallId":"delegate-1","title":"Delegate","rawInput":{
                    "instructions":"Review the patch","async":true
                },"_meta":{"goose":{"toolCall":{"toolName":"delegate"}}}}
            }),
        );
        let deferred = normalizer.update("local", "local", &json!({
            "sessionId":"remote","update":{"sessionUpdate":"tool_call_update",
            "toolCallId":"delegate-1","status":"completed",
            "content":[{"type":"content","content":{"type":"text","text":
                "Task 20260901_1 started in background: \"Review the patch\"\nContinue with other work."
            }}]}
        }));
        assert_eq!(kinds(&deferred), vec!["tool.completed"]);

        normalizer.update(
            "local",
            "local",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"tool_call",
                "toolCallId":"load-1","title":"Load","rawInput":{"source":"20260901_1"},
                "_meta":{"goose":{"toolCall":{"toolName":"load"}}}}
            }),
        );
        let finished = normalizer.update("local", "local", &json!({
            "sessionId":"remote","update":{"sessionUpdate":"tool_call_update",
            "toolCallId":"load-1","status":"completed",
            "content":[{"type":"content","content":{"type":"text","text":
                "# Background Task Result: 20260901_1\n\n**Status:** ✓ Completed\n\n## Output\n\nLooks good"
            }}]}
        }));
        assert_eq!(kinds(&finished), vec!["tool.completed", "agent.finished"]);
        let agent = serde_json::to_value(finished.last().unwrap()).unwrap();
        assert_eq!(agent["agentId"], "delegate-1");
        assert_eq!(agent["state"], "done");
        assert!(agent["result"].as_str().unwrap().contains("Looks good"));
    }

    #[test]
    fn asynchronous_child_finishes_after_its_attributed_answer_not_after_launch() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"tool_call",
                "toolCallId":"agent-1","title":"Task","rawInput":{},
                "_meta":{"claudeCode":{"toolName":"Agent","subagent":true}}}
            }),
        );
        let launched = normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"tool_call_update",
                "toolCallId":"agent-1","status":"completed","rawOutput":"launched",
                "_meta":{"claudeCode":{"toolName":"Agent","toolResponse":{"isAsync":true}}}}
            }),
        );
        assert_eq!(kinds(&launched), vec!["tool.completed"]);

        let child = normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"agent_message_chunk",
                "messageId":"child-message","content":{"type":"text","text":"CHILD DONE"},
                "_meta":{"claudeCode":{"parentToolUseId":"agent-1"}}}
            }),
        );
        assert_eq!(kinds(&child), vec!["message.started", "text.delta"]);
        let parent = normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote","update":{"sessionUpdate":"agent_message_chunk",
                "messageId":"parent-message","content":{"type":"text","text":"PARENT DONE"}}
            }),
        );
        assert_eq!(kinds(&parent), vec!["message.started", "session.state", "text.delta"]);
        let settled = normalizer.finish_turn("local", "claude", &json!({"stopReason":"end_turn"}));
        let finished = settled
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "agent.finished")
            .expect("the end of the turn is what ends a subagent with no ending of its own");
        assert_eq!(finished["result"], "CHILD DONE");
    }

    #[test]
    fn running_subagent_state_is_progress_not_a_false_finish() {
        let mut normalizer = AcpNormalizer::default();
        let events = normalizer.update(
            "local",
            "codex",
            &json!({
                "sessionId":"root","update":{"sessionUpdate":"subagent_state_update",
                "subagentSessionId":"child","state":"running","detail":"Searching"}
            }),
        );
        assert_eq!(kinds(&events), vec!["agent.progress"]);
        let progress = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(progress["doing"], "Searching");
        assert_eq!(progress["seconds"], 0);
        assert_eq!(progress["tokens"], 0);
        assert_eq!(progress["calls"], 0);
        assert_eq!(progress["state"], "running");
    }

    /**
     * A subagent's first act is often the one it has to ask about, so the join a
     * question needs is made on the question itself — and it is the same join
     * the work would have made, so the work that follows agrees with it
     * (bw-t26l.20).
     */
    #[test]
    fn a_question_names_the_subagent_that_raised_it() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"subagent_spawned",
            "subagentSessionId":"agent-1","name":"Count","task":"Count the rows","capabilities":{}}
        }));

        let asked = normalizer.asking("claude", &json!({"sessionId":"root", "toolCall":{
            "toolCallId":"call-ask","title":"mcp__claude_ai_Linear__get_issue","rawInput":{"id":"KEY-1"},
            "_meta":{"claudeCode":{"parentToolUseId":"task-call"}}
        }}));
        assert_eq!(asked.sent_by.as_deref(), Some("agent-1"));
        assert_eq!(asked.call.and_then(|call| call.mcp), Some(tools::Mcp::new("Linear", "get_issue")));

        let read = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"tool_call",
            "toolCallId":"call-read","title":"Read wheels.md","kind":"read",
            "_meta":{"claudeCode":{"toolName":"Read","parentToolUseId":"task-call"}}}
        }));
        assert_eq!(serde_json::to_value(&read[0]).unwrap()["parentToolCallId"], "agent-1");
    }

    /// Only a file has a path from the chat's folder. Another folder, an
    /// address or a command may have the same words in it.
    #[test]
    fn a_question_shows_the_path_of_a_file_from_the_chats_folder() {
        let mut normalizer = AcpNormalizer::new("/work".into());
        let mut title = |input: Value| {
            let call = json!({"toolCallId":"call", "title":"Permission", "kind":"other", "rawInput":input});
            normalizer.asking("antigravity", &json!({"sessionId":"root", "toolCall":call})).call.unwrap().title.unwrap()
        };
        assert_eq!(title(json!({"Path":"/work/src/main.rs"})), "Read src/main.rs");
        assert_eq!(title(json!({"Path":"/home/me/work/secret"})), "Read /home/me/work/secret");
        assert_eq!(title(json!({"Path":"/work"})), "Read /work");
        assert_eq!(title(json!({"Url":"https://example.com/work/page"})), "Fetch https://example.com/work/page");
    }

    /**
     * Claude's own subagent, and the join nothing on the wire states in time.
     *
     * `subagent_spawned` names a session (`a631a0e9…` in the chat this is drawn
     * from), and everything the subagent then does arrives on the PARENT session
     * stamped with the `Task` call that sent it (`toolu_01KzuX…`) — a call for
     * which no `tool_call` is ever announced. The pane reads a subagent's words
     * by the agent it opened, so with the two ids left apart it opened on an
     * empty conversation every time (bw-t26l.20).
     */
    #[test]
    fn a_native_subagents_work_is_filed_under_the_agent_the_reader_opens() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"subagent_spawned",
            "subagentSessionId":"agent-1","name":"Read the docs","task":"Read wheels.md","capabilities":{}}
        }));

        let read = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"tool_call",
            "toolCallId":"call-read","title":"Read wheels.md","kind":"read",
            "_meta":{"claudeCode":{"toolName":"Read","parentToolUseId":"task-call"}}}
        }));
        let started = serde_json::to_value(&read[0]).unwrap();
        assert_eq!(started["parentToolCallId"], "agent-1", "the subagent's call belongs to the subagent");

        let said = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-1","content":{"type":"text","text":"They are round."},
            "_meta":{"claudeCode":{"parentToolUseId":"task-call"}}}
        }));
        let message = serde_json::to_value(&said[0]).unwrap();
        assert_eq!(message["parentToolCallId"], "agent-1");

        // Finished, the card carries what it reported: this update says nothing
        // about a result, and those are the only words it ever sent.
        let finished = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"subagent_state_update",
            "subagentSessionId":"agent-1","state":"completed"}
        }));
        let ended = finished.iter().map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "tool.completed");
        let finished = finished.iter().map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "agent.finished").expect("nothing ended the subagent");
        assert_eq!(finished["agentId"], "agent-1");
        assert_eq!(finished["result"], "They are round.");
        // And the row that stood for it in the conversation stops spinning.
        // Measured on a real turn: the subagent answered, the panel beside it
        // filed the subagent under "completed", and the row that sent it was
        // still running — nothing had ever closed it (2026-09-03, `a80d66a3…`).
        let ended = ended.expect("the row that sent the subagent was left running");
        assert_eq!(ended["toolCallId"], "agent-1");
        assert_eq!(ended["ok"], true);
        assert_eq!(ended["output"], "They are round.");

        // And the root's own words are the root's, still.
        let root = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-2","content":{"type":"text","text":"Done."}}
        }));
        assert_eq!(kinds(&root), vec!["message.started", "session.state", "text.delta"]);
        assert_eq!(serde_json::to_value(&root[0]).unwrap()["parentToolCallId"], Value::Null);
    }

    /**
     * The line saying what a background subagent is doing now, built from the only
     * thing the SDK actually sends about it.
     *
     * The `Task` call's own updates carry an empty content list for as long as
     * the subagent runs, so the row's line was never drawn once — a four-minute
     * subagent and not a word about it (measured against the pinned claude
     * adapter, 2026-09-03). The subagent's work does arrive, stamped with the
     * call that sent it, and that is what the line is made of.
     */
    /**
     * A chat of ours says which of the things it is doing, and names the call.
     *
     * One `session.state` was written when the prompt was sent — `streaming`,
     * labelled "Working" — and the next one came when the turn ENDED. A turn
     * that thought, read three files and ran a build drew one word for all of
     * it, for however long it lasted. The manager, of the ported build: "now it
     * only says 'working'. we ned to fix it so it actually says what the agent
     * is doing" (bw-xfb4).
     *
     * No word is asserted here because none is published: the screen has one
     * per standing already and four screens draw it. What the driver owes is
     * the standing and the call, which is the half the screen cannot know.
     */
    #[test]
    fn a_working_chat_says_which_of_its_calls_is_running() {
        let mut normalizer = AcpNormalizer::default();
        let standing = |events: &[Event]| -> Vec<(String, String)> {
            events
                .iter()
                .map(|event| serde_json::to_value(event).unwrap())
                .filter(|event| event["type"] == "session.state")
                .map(|event| {
                    (
                        event["state"].as_str().unwrap_or_default().to_string(),
                        event["detail"].as_str().unwrap_or_default().to_string(),
                    )
                })
                .collect()
        };

        let thought = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"Which build is it"}
        }}));
        assert_eq!(standing(&thought), vec![("thinking".into(), String::new())]);

        // A command in flight is named by the command, not by the tool. The
        // reader is waiting on the build, and "Bash" tells them nothing.
        let ran = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call","toolCallId":"call-1","title":"Run the tests",
            "kind":"execute","rawInput":{"command":"cargo test --lib"},
            "_meta":{"claudeCode":{"toolName":"Bash"}}
        }}));
        assert_eq!(
            standing(&ran),
            vec![("running_tool".into(), "cargo test --lib".into())],
            "a chat running a command does not say which one"
        );

        // Said again is not news: the same call pinging keeps its own row
        // current and owes the chat's standing nothing.
        let again = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call_update","toolCallId":"call-1","status":"in_progress"
        }}));
        assert_eq!(standing(&again), Vec::new());

        // The call is over, and the words that follow it are what the chat is
        // doing now — never the command it has finished running.
        let done = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call_update","toolCallId":"call-1","status":"completed",
            "content":[{"type":"content","content":{"type":"text","text":"ok"}}]
        }}));
        let answered = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"agent_message_chunk","messageId":"m-1","content":{"type":"text","text":"They pass."}
        }}));
        // Thinking again the moment the command is off, answering when the
        // words arrive: what it is never again is running the command it has
        // just finished running.
        assert_eq!(
            [standing(&done), standing(&answered)].concat(),
            vec![
                ("thinking".into(), String::new()),
                ("streaming".into(), String::new())
            ],
            "the chat went on saying it was running a command that had finished"
        );

        // And a turn that is over hands nothing to the next one: the driver
        // publishes the ending itself, and a remembered standing would keep the
        // next turn's first identical reading silent.
        normalizer.finish_turn("local", "claude", &json!({"stopReason":"end_turn"}));
        assert!(normalizer.said_standing.is_none());
    }

    #[test]
    fn child_session_metadata_cannot_change_the_parent_turn() {
        for provider in ["codex", "claude", "goose"] {
            let mut normalizer = AcpNormalizer::default();
            let prompt = normalizer.begin_prompt();
            normalizer.update("local", provider, &json!({"sessionId":"root","update":{
                "sessionUpdate":"tool_call","toolCallId":"parent-call","title":"Parent working",
                "kind":"execute","rawInput":{"command":"cargo test"}
            }}));
            normalizer.update("local", provider, &json!({"sessionId":"root","update":{
                "sessionUpdate":"subagent_spawned","subagentSessionId":"child",
                "name":"Researcher","task":"Check the protocol"
            }}));
            let child = normalizer.update("local", provider, &json!({"sessionId":"child","update":{
                "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Checked it."}
            }}));
            assert!(child.iter().any(|event| event.kind == EventKind::TextDelta));
            normalizer.update("local", provider, &json!({"sessionId":"root","update":{
                "sessionUpdate":"subagent_state_update","subagentSessionId":"child","state":"completed"
            }}));

            // A finished subagent can still send queued metadata. Its identity
            // remains scoped even after it leaves the running subagent list.
            for meta in [
                json!({"codex":{"threadStatus":{"type":"idle"}}}),
                json!({"codex":{"threadStatus":{"type":"systemError"}}}),
                json!({"codex":{"threadStatus":{"type":"notLoaded"}}}),
                json!({"codex":{"threadStatus":{"type":"active","activeFlags":["waitingOnApproval"]}}}),
                json!({"codex":{"closed":true}}),
                json!({"codex":{"archived":true}}),
                json!({"atelier":{"turnPhase":"waiting_for_agents"}}),
                json!({"atelier":{"cycle":"running"}}),
                json!({"atelier":{"cycle":"idle"}}),
                json!({"jetbrains":{"air":{"sessionFailure":{
                    "id":"child-error","category":"connection","severity":"error","title":"Connection lost"
                }}}}),
            ] {
                let events = normalizer.update("local", provider, &json!({"sessionId":"child","update":{
                    "sessionUpdate":"session_info_update","title":"Child title",
                    "updatedAt":"2026-10-29T18:41:55Z","_meta":meta
                }}));
                assert!(events.iter().all(|event| !matches!(event.kind,
                    EventKind::SessionState | EventKind::SessionPinned | EventKind::ProviderMessage
                    | EventKind::MessageCompleted | EventKind::ToolCompleted
                )), "child metadata escaped its scope: {provider} {meta}");
                assert!(normalizer.owns_prompt(prompt), "{provider} {meta}");
                assert!(!normalizer.waiting_for_agents, "{provider} {meta}");
                assert_eq!(normalizer.running_calls, ["parent-call"], "{provider} {meta}");
            }
            let finished = normalizer.finish_turn("local", provider, &json!({"stopReason":"end_turn"}));
            assert!(!normalizer.owns_prompt(prompt));
            assert!(finished.iter().any(|event| event.kind == EventKind::SessionState && event.fields["state"] == "idle"));
        }
    }

    #[test]
    fn child_cycle_metadata_cannot_end_an_unprompted_parent_turn() {
        for child_session in [true, false] {
            let mut normalizer = AcpNormalizer::default();
            normalizer.update("local", "claude", &json!({"sessionId":"root","update":{
                "sessionUpdate":"subagent_spawned","subagentSessionId":"child","name":"Researcher"
            }}));
            normalizer.update("local", "claude", &json!({"sessionId":"root","update":{
                "sessionUpdate":"session_info_update","_meta":{"atelier":{"cycle":"running"}}
            }}));
            normalizer.update("local", "claude", &json!({"sessionId":"root","update":{
                "sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"The parent is still working."}
            }}));
            let mut child = json!({"sessionId":"child","update":{
                "sessionUpdate":"session_info_update","_meta":{"atelier":{"cycle":"idle"}}
            }});
            if !child_session {
                // Some adapters identify subagent work through a parent call
                // on the root session instead of a separate session ID.
                child["sessionId"] = json!("root");
                child["update"]["_meta"]["claudeCode"] = json!({"parentToolUseId":"child"});
            }
            normalizer.update("local", "claude", &child);
            assert!(normalizer.unprompted);
            assert!(normalizer.turn_is_open());
            normalizer.update("local", "claude", &json!({"sessionId":"root","update":{
                "sessionUpdate":"session_info_update","_meta":{"atelier":{"cycle":"idle"}}
            }}));
            assert!(!normalizer.turn_is_open());
        }
    }

    /// The card the call draws in the transcript says "Running Python: import
    /// time; time.sleep(45)"; the line under it said the command. One call,
    /// two vocabularies, an inch apart — the manager: "the status message
    /// doesn't use the same classifer that the cards use" (bw-gci9). So what
    /// travels is the call itself, and the words stay where the words are
    /// written.
    #[test]
    fn explicit_idle_ends_a_pending_prompt_and_old_responses_do_not_own_the_next() {
        let mut normalizer = AcpNormalizer::default();
        let first = normalizer.begin_prompt();
        normalizer.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call","toolCallId":"first","title":"Run first","kind":"execute"
        }}));
        let ended = normalizer.update("local", "codex", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"session_info_update","title":"Saved title",
            "_meta":{"codex":{"threadStatus":{"type":"idle","activeFlags":[]}}}
        }}));
        assert!(!normalizer.owns_prompt(first));
        assert!(ended.iter().any(|event| event.kind == EventKind::SessionState && event.fields["state"] == "idle"));
        assert!(ended.iter().any(|event| event.kind == EventKind::SessionPinned && event.fields["title"] == "Saved title"));
        let second = normalizer.begin_prompt();
        assert!(!normalizer.owns_prompt(first));
        assert!(normalizer.owns_prompt(second));
        let usage = normalizer.prompt_usage("local", "codex", &json!({"stopReason":"end_turn"}));
        assert!(usage.iter().all(|event| event.kind != EventKind::SessionState));
        assert!(normalizer.owns_prompt(second));
    }

    #[test]
    fn an_ended_turn_cannot_lend_its_running_call_to_the_next_turn() {
        for provider in ["claude", "codex"] {
            for reason in ["end_turn", "cancelled"] {
                let mut normalizer = AcpNormalizer::default();
                normalizer.begin_local_prompt();
                normalizer.update("local", provider, &json!({"sessionId":"remote","update":{
                    "sessionUpdate":"tool_call","toolCallId":"old-call","title":"Check the tree",
                    "kind":"execute","rawInput":{"command":"git status"}
                }}));
                normalizer.finish_turn("local", provider, &json!({"stopReason":reason}));
                let late_call = normalizer.update("local", provider, &json!({"sessionId":"remote","update":{
                    "sessionUpdate":"tool_call_update","toolCallId":"old-call", "status":"in_progress",
                    "title":"Check the tree", "rawInput":{"command":"git status"}
                }}));
                assert!(late_call.iter().all(|event| event.kind != EventKind::SessionState));
                normalizer.begin_local_prompt();
                let next = normalizer.update("local", provider, &json!({"sessionId":"remote","update":{
                    "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"The next answer"}
                }}));
                let state = next.iter().find(|event| event.kind == EventKind::SessionState)
                    .expect("the next answer publishes its own activity");
                assert_eq!(state.fields["state"], "streaming", "{provider} after {reason}");
                assert!(state.fields["call"].is_null(), "an old command survived the turn ending");
            }
        }
    }

    #[test]
    fn a_running_call_is_published_as_what_it_is_and_not_only_as_what_it_says() {
        let mut normalizer = AcpNormalizer::default();
        let ran = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call","toolCallId":"call-1","title":"Run some Python",
            "kind":"execute","rawInput":{"command":"python3 -c 'import time; time.sleep(45)'"},
            "_meta":{"claudeCode":{"toolName":"Bash"}}
        }}));
        let standing = ran
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "session.state")
            .expect("a call in flight is a standing");
        assert_eq!(
            standing["call"],
            json!({"name":"Bash","input":{"command":"python3 -c 'import time; time.sleep(45)'"}}),
            "the screen cannot say the call in its own words without being told what it is"
        );
        // And the command beside it either way: a screen that cannot place this
        // tool still has something true to draw (`chat-state.ts`, saidOfCall).
        assert_eq!(standing["detail"], json!("python3 -c 'import time; time.sleep(45)'"));

        // An argument is not a page. This ends up on one line of a status, and
        // a file being written arrives whole.
        let wrote = normalizer.update("local", "claude", &json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call","toolCallId":"call-2","title":"Write a file",
            "kind":"edit","rawInput":{"file_path":"/w/a.rs","content":"x".repeat(9000)},
            "_meta":{"claudeCode":{"toolName":"Write"}}
        }}));
        let standing = wrote
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "session.state")
            .expect("a second call in flight is a new standing");
        let content = standing["call"]["input"]["content"].as_str().unwrap();
        assert!(content.chars().count() <= 201, "a whole file went to a status line");
        assert_eq!(standing["call"]["input"]["file_path"], json!("/w/a.rs"));
    }

    #[test]
    fn the_row_that_started_a_subagent_says_what_the_subagent_is_doing() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"subagent_spawned",
            "subagentSessionId":"agent-1","name":"Wait twice","task":"Sleep, speak, sleep","capabilities":{}}
        }));

        // The command it just started.
        let ran = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"tool_call",
            "toolCallId":"call-sleep","title":"python3 -c 'time.sleep(5)'","kind":"execute",
            "_meta":{"claudeCode":{"toolName":"Bash","parentToolUseId":"task-call"}}}
        }));
        let doing = serde_json::to_value(
            ran.iter().map(|event| serde_json::to_value(event).unwrap())
                .find(|event| event["type"] == "tool.progress")
                .expect("the sending row was never told what its subagent started"),
        ).unwrap();
        assert_eq!(doing["toolCallId"], "agent-1");
        assert_eq!(doing["summary"], "python3 -c 'time.sleep(5)'");
        // No clock of its own, and the user must not read the zero as one.
        assert_eq!(doing["seconds"], 0);
        let pane = ran.iter().map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "agent.progress")
            .expect("the panel beside it was told nothing");
        assert_eq!(pane["doing"], "python3 -c 'time.sleep(5)'");
        assert_eq!(pane["agentId"], "agent-1");
        // A ping with nothing to report about state must not reopen a row.
        assert_eq!(pane["state"], Value::Null);

        // Then the sentence it just wrote, which replaces it.
        let said = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-1","content":{"type":"text","text":"That wait is done.\nStarting the longer one."},
            "_meta":{"claudeCode":{"parentToolUseId":"task-call"}}}
        }));
        let doing = said.iter().map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "tool.progress")
            .expect("the sending row never heard the subagent speak");
        assert_eq!(doing["summary"], "Starting the longer one.", "its last line, not its first");

        // Said again is not news: a message is re-read on every delta, and the
        // row must not be redrawn to say what it already says.
        let again = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-1","content":{"type":"text","text":""},
            "_meta":{"claudeCode":{"parentToolUseId":"task-call"}}}
        }));
        assert!(
            !kinds(&again).iter().any(|kind| kind == "tool.progress"),
            "the row was told the same thing twice: {:?}", kinds(&again),
        );

        // And a call of the chat's own says nothing about any subagent.
        let mine = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"tool_call",
            "toolCallId":"call-mine","title":"Read notes.md","kind":"read",
            "_meta":{"claudeCode":{"toolName":"Read"}}}
        }));
        assert_eq!(kinds(&mine), vec!["tool.started", "session.state"]);
    }

    /**
     * A subagent's ending and its last words arrive in either order, and when the
     * ending comes first the card announced whatever it had said by then — "I'll
     * read both files" as its answer about two files (measured 2026-09-03). The
     * rest is reported at the end of the turn, once there is no more to come.
     */
    #[test]
    fn a_subagent_that_finished_before_it_stopped_speaking_still_reports_what_it_said() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"subagent_spawned",
            "subagentSessionId":"agent-1","name":"Read the docs","task":"Read wheels.md","capabilities":{}}
        }));
        normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-1","content":{"type":"text","text":"I'll read both files."},
            "_meta":{"claudeCode":{"parentToolUseId":"task-call"}}}
        }));
        let early = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"subagent_state_update",
            "subagentSessionId":"agent-1","state":"completed"}
        }));
        let early = early.iter().map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "agent.finished").expect("nothing ended the subagent");
        assert_eq!(early["result"], "I'll read both files.");

        // The chat's own answer, in between: measured on a real chat, the
        // manager answers first and the subagent's report lands after it.
        normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-root","content":{"type":"text","text":"All four steps are done."}}
        }));
        // Its actual report, after its own ending.
        normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-2","content":{"type":"text","text":"They are round and hot."},
            "_meta":{"claudeCode":{"parentToolUseId":"task-call"}}}
        }));
        let settled = normalizer.finish_turn("local", "claude", &json!({"stopReason":"end_turn"}));
        let corrected = settled
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "agent.finished")
            .expect("the turn ends by saying what the subagent reported");
        assert_eq!(corrected["agentId"], "agent-1");
        assert_eq!(corrected["state"], "done");
        assert_eq!(corrected["result"], "I'll read both files.\n\nThey are round and hot.");

        // And once said, it is not said again on the next turn.
        let quiet = normalizer.finish_turn("local", "claude", &json!({"stopReason":"end_turn"}));
        assert!(!kinds(&quiet).iter().any(|kind| *kind == "agent.finished"));
    }

    /**
     * The provider starting a second message where the first one was is the
     * only ending the first one gets — claude sends no completion of its own
     * for it. Measured on a real chat: two of the turn's four messages were
     * started and never finished, so the user's transcript kept them open
     * (bw-t26l.20).
     */
    #[test]
    fn a_message_replaced_in_its_own_place_is_finished_rather_than_left_open() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-1","content":{"type":"text","text":"First."}}
        }));
        let replaced = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-2","content":{"type":"text","text":"Second."}}
        }));
        let replaced = replaced
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .collect::<Vec<_>>();
        let done = replaced
            .iter()
            .find(|event| event["type"] == "message.completed")
            .expect("the message that was replaced is finished");
        assert_eq!(done["messageId"], "acp-m-1");
        // And it is finished before the one replacing it is announced.
        let started = replaced
            .iter()
            .position(|event| event["type"] == "message.started")
            .expect("the new message is announced");
        let finished = replaced
            .iter()
            .position(|event| event["type"] == "message.completed")
            .unwrap();
        assert!(finished < started);

        // The end of the turn finishes the survivor and nothing twice over.
        let settled = normalizer.finish_turn("local", "claude", &json!({"stopReason":"end_turn"}));
        let endings = settled
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .filter(|event| event["type"] == "message.completed")
            .map(|event| event["messageId"].as_str().unwrap_or_default().to_string())
            .collect::<Vec<_>>();
        assert_eq!(endings, vec!["acp-m-2".to_string()]);
    }

    /**
     * The shape a real chat actually had (measured 2026-09-03, and reproduced
     * on 2 of 10 live runs): the subagent said "I'll read both files.", the chat
     * spoke while it was still reading, and only afterwards did the subagent file
     * its report. Read as an ending, the chat speaking put that first sentence
     * on the card as the answer to a question about two files. It is not read
     * as an ending: a subagent still out is still running, and what ends it is an
     * ending of its own or the end of the turn.
     */
    #[test]
    fn a_subagent_still_running_is_not_declared_over_because_the_chat_spoke() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"subagent_spawned",
            "subagentSessionId":"agent-1","name":"Read the docs","task":"Read wheels.md","capabilities":{}}
        }));
        normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-1","content":{"type":"text","text":"I'll read both files."},
            "_meta":{"claudeCode":{"parentToolUseId":"task-call"}}}
        }));
        // The chat answering says nothing about the subagent, which is still out.
        let spoke = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-root","content":{"type":"text","text":"The subagent is still going."}}
        }));
        assert!(
            !kinds(&spoke).iter().any(|kind| *kind == "agent.finished"),
            "the chat speaking is not an ending: {:?}",
            kinds(&spoke)
        );

        normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-2","content":{"type":"text","text":"They are round and hot."},
            "_meta":{"claudeCode":{"parentToolUseId":"task-call"}}}
        }));
        let settled = normalizer.finish_turn("local", "claude", &json!({"stopReason":"end_turn"}));
        let endings = settled
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .filter(|event| event["type"] == "agent.finished")
            .collect::<Vec<_>>();
        assert_eq!(endings.len(), 1, "ended once, not once per guess");
        let corrected = &endings[0];
        assert_eq!(corrected["agentId"], "agent-1");
        assert_eq!(corrected["result"], "I'll read both files.\n\nThey are round and hot.");

        let quiet = normalizer.finish_turn("local", "claude", &json!({"stopReason":"end_turn"}));
        assert!(!kinds(&quiet).iter().any(|kind| *kind == "agent.finished"));

        // An async subagent outlives the turn that launched it. What it says in
        // the next one is added to what it already said, not put in place of
        // it: reported as the tail alone, the card would lose the report it
        // was already showing.
        normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-3","content":{"type":"text","text":"And both are two lines long."},
            "_meta":{"claudeCode":{"parentToolUseId":"task-call"}}}
        }));
        let later = normalizer.finish_turn("local", "claude", &json!({"stopReason":"end_turn"}));
        let later = later
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .find(|event| event["type"] == "agent.finished")
            .expect("what it said in the second turn is reported too");
        assert_eq!(
            later["result"],
            "I'll read both files.\n\nThey are round and hot.\n\nAnd both are two lines long."
        );
    }

    /**
     * Two subagents out at once, and no honest way to tell whose call is whose
     * until the SDK says so. The guess is not made: the rows keep the call they
     * came with rather than being filed under whichever agent was spawned first
     * (bw-t26l.20).
     */
    #[test]
    fn two_subagents_at_once_are_not_guessed_between() {
        let mut normalizer = AcpNormalizer::default();
        for agent in ["agent-1", "agent-2"] {
            normalizer.update("local", "claude", &json!({
                "sessionId":"root", "update":{"sessionUpdate":"subagent_spawned",
                "subagentSessionId":agent,"name":"Subagent","task":"Work","capabilities":{}}
            }));
        }
        let said = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-1","content":{"type":"text","text":"Working"},
            "_meta":{"claudeCode":{"parentToolUseId":"call-b"}}}
        }));
        assert_eq!(serde_json::to_value(&said[0]).unwrap()["parentToolCallId"], "call-b");

        // Said outright, the join is taken and kept.
        normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"tool_call_update",
            "toolCallId":"call-b","status":"in_progress",
            "_meta":{"claudeCode":{"toolName":"Agent","toolResponse":{"agentId":"agent-2"}}}}
        }));
        let after = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-2","content":{"type":"text","text":"Still working"},
            "_meta":{"claudeCode":{"parentToolUseId":"call-b"}}}
        }));
        assert_eq!(serde_json::to_value(&after[0]).unwrap()["parentToolCallId"], "agent-2");

        // And with one of the two now claimed, the other's call is no longer
        // ambiguous.
        let other = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"agent_message_chunk",
            "messageId":"m-3","content":{"type":"text","text":"Me too"},
            "_meta":{"claudeCode":{"parentToolUseId":"call-a"}}}
        }));
        assert_eq!(serde_json::to_value(&other[0]).unwrap()["parentToolCallId"], "agent-1");
    }

    #[test]
    fn command_updates_preserve_the_negotiated_model_and_mode_catalogs() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.set_menu(json!({
            "commands":[], "skills":[],
            "models":[{"value":"model-a","label":"Model A"}],
            "efforts":[{"value":"high","label":"High"}],
            "permissionModes":["on-request"], "collaborationModes":["default"],
            "agentDefinitions":[], "agentControls":["stop","park","say"]
        }));
        let events = normalizer.update(
            "local",
            "codex",
            &json!({
                "sessionId":"remote", "update":{"sessionUpdate":"available_commands_update",
                "availableCommands":[{"name":"review","description":"Review changes"}]}
            }),
        );
        let menu = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(menu["commands"][0]["name"], "review");
        assert_eq!(menu["models"][0]["value"], "model-a");
        assert_eq!(menu["efforts"][0]["value"], "high");
        assert_eq!(menu["permissionModes"], json!(["on-request"]));
    }

    /// The other direction of the same rule, which nothing enforced before.
    ///
    /// The adapters announce their commands a beat after `session/new`
    /// answers, so the catalogue lands while the session is still being set
    /// up -- and a menu rebuilt from that answer, or from any later option
    /// change, carries no commands at all. Replacing wholesale threw the
    /// catalogue away: the `/` menu stayed empty for the life of the chat and
    /// every command typed into it was refused as "not available in this
    /// provider" (bw-rwce.1).
    #[test]
    fn a_rebuilt_menu_keeps_the_commands_the_agent_has_already_announced() {
        let negotiated = || {
            json!({
                "commands":[], "skills":[],
                "models":[{"value":"model-a","label":"Model A"}],
                "efforts":[], "permissionModes":["on-request"], "collaborationModes":[],
                "agentDefinitions":[], "agentControls":["stop"]
            })
        };
        let mut normalizer = AcpNormalizer::default();
        normalizer.update(
            "local",
            "claude",
            &json!({
                "sessionId":"remote", "update":{"sessionUpdate":"available_commands_update",
                "availableCommands":[{"name":"context","description":"Show context usage"}]}
            }),
        );

        // The session's own catalogues arriving afterwards keep the commands.
        let merged = normalizer.set_menu(negotiated());
        assert_eq!(merged["commands"][0]["name"], "context");
        assert_eq!(merged["models"][0]["value"], "model-a");

        // So does the menu rebuilt when a model or an effort is changed later.
        let again = normalizer.set_menu(negotiated());
        assert_eq!(again["commands"][0]["name"], "context");

        // And a replacement that carries its own catalogue still wins: the
        // last announcement is the current one, whichever road it came by.
        let replaced = normalizer.set_menu(json!({
            "commands":[{"name":"review"}], "skills":[], "models":[]
        }));
        assert_eq!(replaced["commands"][0]["name"], "review");
        assert_eq!(replaced["commands"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn shared_skills_survive_provider_catalog_replacements_without_duplicates() {
        let mut normalizer = AcpNormalizer::default();
        normalizer.shared_commands = vec![json!({"name":"skill:review","kind":"skill","execution":"shared"})];
        normalizer.shared_library = json!({"revision":"pinned","items":[]});
        for provider in ["claude", "codex", "local"] {
            for _ in 0..2 {
                let events = normalizer.update("chat", provider, &json!({"sessionId":"remote","update":{
                    "sessionUpdate":"available_commands_update","availableCommands":[{"name":"compact","description":"Compact"}]
                }}));
                let menu = serde_json::to_value(&events[0]).unwrap();
                assert_eq!(menu["commands"].as_array().unwrap().iter().filter(|c| c["name"] == "skill:review").count(), 1);
                assert_eq!(menu["sharedLibrary"]["revision"], "pinned");
            }
            let changed = normalizer.set_menu(json!({"models":[],"commands":[],"skills":[]}));
            assert_eq!(changed["commands"].as_array().unwrap().len(), 2);
        }
    }
}

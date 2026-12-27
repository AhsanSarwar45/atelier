//! Lossless ACP session updates translated once into Atelier's canonical events.

use crate::provider_cli::adapters::claude::workflows;
use super::super::protocol::{record_event_id, Event, EventKind};
use super::super::store::CATALOGUE_BUILD;
use chrono::Utc;
use serde_json::{json, Value};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// Where the adapter puts a workflow's phases and agents
/// (`scripts/claude-workflows.mjs`).
const WORKFLOW_META: &str = "atelier.dev/workflow";

#[derive(Clone, Debug, Default, PartialEq)]
struct TokenTally {
    input: i64,
    output: i64,
    total: i64,
    thinking: i64,
    cache_read: i64,
    cache_write: i64,
    delegated: i64,
}

impl TokenTally {
    fn number(value: &Value, field: &str) -> i64 {
        value[field].as_i64().unwrap_or_default().max(0)
    }

    fn quota(value: &Value) -> Self {
        let input = Self::number(value, "inputTokens");
        let output = Self::number(value, "outputTokens");
        let thinking = Self::number(value, "reasoningOutputTokens");
        let cache_read = Self::number(value, "cachedInputTokens");
        let cache_write = Self::number(value, "cachedWriteTokens");
        let total = value
            .get("totalTokens")
            .and_then(Value::as_i64)
            .unwrap_or(input + output + cache_read + cache_write)
            .max(0);
        Self {
            input,
            output,
            total,
            thinking,
            cache_read,
            cache_write,
            delegated: 0,
        }
    }

    fn prompt(value: &Value) -> Self {
        Self {
            input: Self::number(value, "inputTokens"),
            output: Self::number(value, "outputTokens"),
            total: Self::number(value, "totalTokens"),
            thinking: Self::number(value, "thoughtTokens"),
            cache_read: Self::number(value, "cachedReadTokens"),
            cache_write: Self::number(value, "cachedWriteTokens"),
            delegated: 0,
        }
    }

    fn cost(value: &Value) -> Self {
        Self {
            input: Self::number(value, "input"),
            output: Self::number(value, "output"),
            total: Self::number(value, "total"),
            thinking: Self::number(value, "thinking"),
            cache_read: Self::number(value, "cacheRead"),
            cache_write: Self::number(value, "cacheWrite"),
            delegated: Self::number(value, "delegated"),
        }
    }

    fn add(&mut self, next: &Self) {
        self.input = self.input.saturating_add(next.input);
        self.output = self.output.saturating_add(next.output);
        self.total = self.total.saturating_add(next.total);
        self.thinking = self.thinking.saturating_add(next.thinking);
        self.cache_read = self.cache_read.saturating_add(next.cache_read);
        self.cache_write = self.cache_write.saturating_add(next.cache_write);
        self.delegated = self.delegated.saturating_add(next.delegated);
    }

    fn value(&self) -> Value {
        json!({
            "kind":"tokens", "input":self.input, "output":self.output,
            "total":self.total, "thinking":self.thinking,
            "cacheRead":self.cache_read, "cacheWrite":self.cache_write,
            "delegated":self.delegated
        })
    }
}

pub struct AcpNormalizer {
    serial: u64,
    namespace_generated_ids: bool,
    turn_finished: bool,
    waiting_for_agents: bool,
    outcome: Value,
    prompt_generation: u64,
    /// When the current turn began: the user sending this chat something,
    /// or the agent starting a turn of its own. A provider record that says
    /// the reply ended before then is about the reply before (bw-1fw6).
    prompted_at: Option<chrono::DateTime<Utc>>,
    /// A turn the agent started by itself is going. Claude wakes when a
    /// background command ends or a wakeup fires, and that turn answers no
    /// prompt of ours, so the request lease that stands for every other turn
    /// is not there to say it is going: the chat read Ready while it ran
    /// thirty-seven commands. The adapter passes on the CLI's own `running`
    /// and `idle` for it (`scripts/claude-turn-phase.mjs`).
    unprompted: bool,
    event_serial: Cell<u64>,
    stream_id: String,
    active_messages: HashMap<String, (String, String)>,
    message_text: HashMap<String, String>,
    /// What the agent said at the top level in this turn, message by message,
    /// so a turn that said nothing but its limit can be read as refused.
    turn_said: Vec<String>,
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
    deferred_agents: HashMap<String, String>,
    goose_tasks: HashMap<String, String>,
    agent_tools: HashMap<String, String>,
    agent_names: HashMap<String, String>,
    task_agents: HashMap<String, String>,
    unbound_agents: Vec<String>,
    agent_words: HashMap<String, String>,
    agent_word_message: HashMap<String, String>,
    agent_doing: HashMap<String, String>,
    left_running: HashSet<String>,
    agent_reports: HashMap<String, (String, String)>,
    active_signals: HashMap<String, String>,
    suppress_local_user: bool,
    menu: Value,
    shared_commands: Vec<Value>,
    shared_library: Value,
    cwd: PathBuf,
    cumulative_usage: TokenTally,
    agent_usage_tokens: HashMap<String, i64>,
}

impl Default for AcpNormalizer {
    fn default() -> Self {
        Self {
            serial: 0,
            namespace_generated_ids: false,
            turn_finished: false,
            waiting_for_agents: false,
            outcome: json!({"state":"idle","label":"Ready"}),
            prompt_generation: 0,
            prompted_at: None,
            unprompted: false,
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
            deferred_agents: HashMap::new(),
            goose_tasks: HashMap::new(),
            agent_tools: HashMap::new(),
            agent_names: HashMap::new(),
            task_agents: HashMap::new(),
            unbound_agents: Vec::new(),
            agent_words: HashMap::new(),
            agent_word_message: HashMap::new(),
            agent_doing: HashMap::new(),
            left_running: HashSet::new(),
            agent_reports: HashMap::new(),
            active_signals: HashMap::new(),
            suppress_local_user: false,
            shared_commands: vec![],
            shared_library: Value::Null,
            menu: json!({"commands":[],"skills":[],"models":[],"efforts":[],"permissionModes":[],"collaborationModes":[],"agentDefinitions":[],"agentControls":[],"configOptions":[]}),
            cwd: PathBuf::from("."),
            cumulative_usage: TokenTally::default(),
            agent_usage_tokens: HashMap::new(),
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

    /**
     * Which subagent a call belongs to, for permission requests.
     *
     * A question arrives on a request of its own rather than in the update
     * stream, but it is stamped with the same `parentToolUseId` the subagent's
     * work is, so it is the same join and it is made the same way — a subagent's
     * first act is often the one it has to ask about, and a question that
     * waited for the work to prove the binding would be drawn before the
     * binding existed, naming nobody (bw-t26l.20).
     */
    pub fn agent_asking(&mut self, call: &str) -> String {
        self.agent_for_call(call.to_string())
    }

    pub fn seed_usage(&mut self, cost: Option<&Value>) {
        if let Some(cost) = cost.filter(|cost| cost["kind"] == "tokens") {
            self.cumulative_usage = TokenTally::cost(cost);
        }
    }

    /// A fresh provider thread can continue an already-stored transcript
    /// without replaying it. Its first generated ID must not collide with the
    /// first generated ID in that older transcript.
    pub fn namespace_generated_ids(&mut self) {
        self.namespace_generated_ids = true;
    }

    fn turn_usage(raw: &Value) -> Option<(TokenTally, &'static str)> {
        let model_usage = raw
            .pointer("/_meta/quota/model_usage")
            .and_then(Value::as_array);
        if let Some(rows) = model_usage.filter(|rows| !rows.is_empty()) {
            let mut total = TokenTally::default();
            for row in rows {
                total.add(&TokenTally::quota(&row["token_count"]));
            }
            return Some((total, "acp-accounting-quota"));
        }
        if let Some(tokens) = raw
            .pointer("/_meta/quota/token_count")
            .filter(|value| value.is_object())
        {
            return Some((TokenTally::quota(tokens), "acp-quota"));
        }
        raw["usage"]
            .is_object()
            .then(|| (TokenTally::prompt(&raw["usage"]), "acp-prompt"))
    }

    fn add_agent_usage(
        &mut self,
        agent_id: &str,
        tokens: i64,
        included_in_prompt_usage: bool,
    ) -> bool {
        let tokens = tokens.max(0);
        let previous = self
            .agent_usage_tokens
            .entry(agent_id.to_string())
            .or_default();
        if tokens <= *previous {
            return false;
        }
        let delta = tokens - *previous;
        *previous = tokens;
        if !included_in_prompt_usage {
            self.cumulative_usage.total = self.cumulative_usage.total.saturating_add(delta);
        }
        self.cumulative_usage.delegated = self.cumulative_usage.delegated.saturating_add(delta);
        !included_in_prompt_usage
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
            "text":text,"body":serde_json::to_string(body).unwrap_or_default(),"audience":"machine"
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

    /// A content block as words, for the four ACP kinds that are words.
    ///
    /// Text is itself. A link to a resource is the link: the user can follow
    /// it, and the machine note this used to become — the block's JSON under
    /// "ACP sent resource_link content" — is not something anyone can follow.
    /// A resource carried whole is its text under the name of where it came
    /// from, fenced, because a file quoted into a message is not the speaker's
    /// prose. Images and sound are not words; `content_image` takes the
    /// ones it can draw and the rest stay notes (bw-t26l.20).
    fn content_words(content: &Value) -> Option<String> {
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

    fn agent_usage(update: &Value) -> (i64, i64, i64, Value, bool) {
        let usage = &update["_meta"]["atelier.dev/usage"];
        (
            usage["seconds"].as_i64().unwrap_or_default().max(0),
            usage["tokens"].as_i64().unwrap_or_default().max(0),
            usage["calls"].as_i64().unwrap_or_default().max(0),
            usage.get("model").cloned().unwrap_or(Value::Null),
            usage["includedInPromptUsage"].as_bool().unwrap_or(false),
        )
    }

    fn complete_message(
        &mut self,
        session_id: &str,
        provider: &str,
        raw: &Value,
        id: String,
        stop_reason: Value,
    ) -> Vec<Event> {
        let mut events = vec![self.envelope(
            session_id,
            provider,
            raw,
            json!({"type":"message.completed","messageId":id,"stopReason":stop_reason}),
        )];
        let text = self.message_text.remove(&id).unwrap_or_default();
        if !self.root_assistant_messages.remove(&id) || text.is_empty() {
            return events;
        }
        self.turn_said.push(text.clone());
        // No reading of the words for a condition here. An answer is an
        // answer: this ran over the text of every completed message the agent
        // spoke, so an answer that merely MENTIONED signing in, or a model
        // being unavailable, or a context window, was filed as that condition
        // — blocking, at that, for the first of the three — and the projection
        // then took the answer off the page and drew the notice in its place.
        // The manager, with three such answers on screen and each one replaced
        // by a banner naming something that had not happened: "normal agent
        // messages (non-tool calls) should never be categorized". They are not,
        // now. A kit that has a condition to report fails the turn to report
        // it, and {@link fail_turn} reads it there, off the error (bw-7pfr).
        events.extend(self.visuals(session_id, provider, raw, &id, &text));
        self.visuals_said.remove(&id);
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

    fn plan_update(&mut self, session_id: &str, provider: &str, raw: &Value) -> Vec<Event> {
        let plan = &raw["update"]["plan"];
        match plan["type"].as_str() {
            Some("items") => vec![self.envelope(
                session_id,
                provider,
                raw,
                json!({
                    "type":"todo","items":Self::plan_items(&plan["entries"]),"acp":raw["update"]
                }),
            )],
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

    fn failure_signal(provider: &str, failure: &Value) -> Option<Value> {
        let id = failure["id"].as_str()?.to_string();
        let title = failure["title"]
            .as_str()
            .unwrap_or("The provider reported a problem");
        let inferred = crate::workbench::sdk_error_text::condition(provider, title);
        // The category the extension states, before the title it wrote. It had
        // these the other way round, so a stated `limit` was overruled by a
        // guess at its own prose — and the guess is the part that can be wrong
        // (bw-d516). `limit` is the coarser word of the two, so a title that
        // names the exact limit is still allowed to sharpen it.
        let stated = match failure["category"].as_str() {
            Some("connection") => Some("network"),
            Some("access") => Some("authorization"),
            Some("limit") => Some("rate_limit"),
            Some("request") => Some("provider_error"),
            Some("service") => Some("service_unavailable"),
            _ => None,
        };
        let guessed = inferred.as_ref().and_then(|signal| signal["kind"].as_str());
        let kind = match (stated, guessed) {
            (Some("rate_limit"), Some("usage_limit")) => "usage_limit",
            (Some(stated), _) => stated,
            (None, Some(guessed)) => guessed,
            (None, None) => "unknown",
        };
        let severity = match failure["severity"].as_str() {
            Some("warning") => "warning",
            Some("info") => "info",
            Some("blocking") => "blocking",
            _ => "error",
        };
        let detail = failure["details"]
            .as_str()
            .filter(|details| !details.is_empty())
            .map(|details| format!("{title}\n{details}"))
            .unwrap_or_else(|| title.to_string());
        // The time it lifts travels with the kind: `from_text` read both off the
        // same title, and a notice that keeps the kind but drops the clock is
        // the one the user complained about (bw-gao7).
        let resets = inferred
            .as_ref()
            .map(|signal| signal["resets"].clone())
            .unwrap_or(Value::Null);
        Some(json!({
            "id":id,"kind":kind,"phase":"active","severity":severity,
            "scope":if matches!(kind, "authentication" | "usage_limit") {"session"} else {"turn"},
            "detail":detail,"retryAt":Value::Null,"action":Value::Null,"resets":resets
        }))
    }

    fn typed_failure(provider: &str, value: &Value) -> Option<Value> {
        value
            .pointer("/_meta/jetbrains/air/sessionFailure")
            .and_then(|failure| Self::failure_signal(provider, failure))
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

    /// What a turn means when the runtime it was running on has gone.
    ///
    /// An agent has no way to tell a stream that ended from a stream that was
    /// cut: the socket closes either way, and goose reports `end_turn` for
    /// both. So a local runtime that dies mid-answer produces a turn that
    /// looks finished — a half-written answer presented as the whole of it,
    /// and the chat titled from the fragment. Nothing in the protocol carries
    /// the difference, so the runtime is asked directly at the one moment the
    /// answer is claimed to be over, and its silence is said here.
    ///
    /// Every word already said is kept. They arrived and they are true; it is
    /// only the ending that was not (bw-u6cl.9).
    fn runtime_gone_signal(endpoint: &str) -> Value {
        json!({
            "id":"condition:runtime_stopped", "kind":"runtime_stopped",
            "phase":"active", "severity":"error", "scope":"turn",
            "detail":format!(
                "The local model runtime at {endpoint} stopped answering, so this answer \
                 ends where it was cut rather than where it was finished. Everything above \
                 was really said. Start the runtime again and ask for the rest."
            ),
            "retryAt":Value::Null, "action":Value::Null
        })
    }

    /// {@link finish_turn} for a turn whose runtime is no longer answering.
    ///
    /// The notice goes in ahead of the closing state, so the user meets the
    /// reason and then the chat settling, in that order.
    pub fn finish_turn_cut_off(
        &mut self,
        session_id: &str,
        provider: &str,
        raw: &Value,
        endpoint: &str,
    ) -> Vec<Event> {
        let mut events = self.finish_turn(session_id, provider, raw);
        let signal = Self::runtime_gone_signal(endpoint);
        self.record_signal(&signal);
        let notice = self.envelope(
            session_id,
            provider,
            raw,
            json!({"type":"provider.message","signal":signal}),
        );
        let before_closing = events.len().saturating_sub(1);
        events.insert(before_closing, notice);
        if let Some(last) = events.last_mut() {
            last.fields.insert("state".into(), json!("errored"));
            last.fields.insert("label".into(), json!("Runtime stopped"));
            self.outcome = json!({"state":"errored","label":"Runtime stopped"});
        }
        events
    }

    /// What ACP itself says went wrong, read off the error and not out of it.
    ///
    /// A JSON-RPC error object carries three things — `code`, `message` and
    /// `data` — and only the code is ACP's own. `Display` prints the other two
    /// and drops it (schema v2, `error.rs`), so a caller that stringifies
    /// before reading has nothing left but a sentence: -32000 and a crash come
    /// out the same shape, and the only way back to the difference is matching
    /// English at it. That is what this exists to stop. The code is a number
    /// while it is still here, so read it here.
    ///
    /// ACP names no usage limit, no rate limit and no retry — the whole of its
    /// vocabulary is the codes below and the stop reasons in
    /// {@link stop_reason_signal}. An SDK that reports more puts it in
    /// `data`, which the spec leaves implementation-defined, so reading it is
    /// SDK-specific rather than part of the protocol (bw-d516).
    fn acp_error_signal(error: &Value) -> Option<Value> {
        let said = Self::acp_error_reads(error);
        match error["code"].as_i64()? as i32 {
            // AuthRequired. The one code that names a condition the user can
            // act on, and the sign-in it offers is the way back into the chat.
            -32000 => Some(crate::workbench::provider_messages::needs_signing_in(
                if said.trim().is_empty() {
                    "This provider needs you to sign in."
                } else {
                    &said
                },
            )),
            _ => None,
        }
    }

    /// The condition a kit reports in prose, read off the error it failed with.
    ///
    /// ACP has one code that names a condition and no vocabulary at all for a
    /// usage limit, a rate limit or a retry, so a kit with one of those to
    /// report writes it as a sentence — and the sentence arrives here, in the
    /// error, alongside whatever it put in `data`. Reading it is a guess about
    /// one vendor's habits, which is why it takes a provider and lives behind
    /// `sdk_error_text`.
    ///
    /// The guess is confined to a turn the provider actually refused. It used
    /// to be made over the text of every message the agent completed, which is
    /// how an ordinary answer discussing a limit became one (bw-7pfr).
    ///
    /// A kit reports its limit twice — once as prose it streams, once in the
    /// error — and the notice is drawn beside that sentence rather than in
    /// place of it. It used to name the message as `sourceMessageId`, which
    /// meant "delete this", and nothing means that any more: a notice that can
    /// delete an answer is a notice that can lose one, and it did (bw-by3w).
    ///
    /// One reading for every refusal, whether it ended a turn or stopped the
    /// chat from starting: a login that expired while a chat was closed is
    /// refused when the chat is set up again, not in a turn, and it read as a
    /// bare `Internal error` because only a turn was read this way.
    pub fn refusal_signal(provider: &str, error: &Value) -> Option<Value> {
        Self::acp_error_signal(error).or_else(|| {
            crate::workbench::sdk_error_text::condition(provider, &Self::acp_error_reads(error))
        })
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

    fn session_info(&mut self, session_id: &str, provider: &str, raw: &Value) -> Vec<Event> {
        // Metadata has the same ownership as messages and tools. A subagent's
        // status, cycle or settings cannot alter the parent's turn, even if
        // the subagent has finished and this notification arrived late. Subagent
        // lifecycle is carried by the shared subagent updates instead.
        if self.parent_tool_call(raw).is_some() {
            return Vec::new();
        }
        let update = &raw["update"];
        let mut events = Vec::new();
        if !self.turn_finished
            && update
                .pointer("/_meta/atelier/turnPhase")
                .and_then(Value::as_str)
                == Some("waiting_for_agents")
        {
            self.waiting_for_agents = true;
            // The parent's result ended its answer, not its subagents' lanes.
            let roots: Vec<_> = self
                .active_messages
                .iter()
                .filter(|(_, (_, id))| self.root_assistant_messages.contains(id))
                .map(|(lane, (_, id))| (lane.clone(), id.clone()))
                .collect();
            for (lane, id) in roots {
                self.active_messages.remove(&lane);
                events.extend(self.complete_message(session_id, provider, raw, id, Value::Null));
            }
            let roots: Vec<_> = self
                .active_thinking
                .keys()
                .filter(|lane| lane.ends_with(":root"))
                .cloned()
                .collect();
            for lane in roots {
                if let Some(id) = self.active_thinking.remove(&lane) {
                    events.extend(self.complete_message(
                        session_id,
                        provider,
                        raw,
                        id,
                        Value::Null,
                    ));
                }
            }
            events.extend(self.says_standing(session_id, provider, raw));
        }
        let cycle = update.pointer("/_meta/atelier/cycle").and_then(Value::as_str);
        match cycle {
            // A cycle with no prompt of ours behind it is a turn the agent
            // began itself. One inside our prompt, including the followups of
            // a turn waiting for its subagents, belongs to that prompt and
            // changes nothing.
            Some("running") if !self.suppress_local_user && !self.unprompted => {
                self.unprompted = true;
                self.turn_finished = false;
                self.waiting_for_agents = false;
                self.prompted_at = Some(Utc::now());
            }
            // The CLI's turn-over signal. Only the agent's own turn ends on
            // it: a prompt waiting for its subagents sees one per followup
            // and is still running.
            Some("idle") if self.unprompted => {
                let mut end = raw.clone();
                end["stopReason"] = json!("end_turn");
                end["_meta"] = Value::Null;
                events.extend(self.finish_turn(session_id, provider, &end));
            }
            _ => {}
        }
        if let Some(signal) = Self::typed_failure(provider, update) {
            self.record_signal(&signal);
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"provider.message","signal":signal}),
            ));
        }
        if let Some(report) = update.pointer("/_meta/jetbrains/air/agentFileChangeReport") {
            let status = report["status"].as_str().unwrap_or("unavailable");
            let paths = report["paths"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let text = if status == "reported" {
                format!(
                    "Provider reported {} changed file{}",
                    paths.len(),
                    if paths.len() == 1 { "" } else { "s" }
                )
            } else {
                format!("Provider file-change report was {status}")
            };
            events.push(self.opaque_note(
                session_id,
                provider,
                raw,
                "acp/agent-file-change-report",
                text,
                report,
            ));
        }
        if let Some(status) = update.pointer("/_meta/codex/threadStatus") {
            let waiting = status["activeFlags"].as_array().is_some_and(|flags| {
                flags.iter().any(|flag| {
                    matches!(
                        flag.as_str(),
                        Some("waitingOnApproval" | "waitingOnUserInput")
                    )
                })
            });
            let (state, label) = match status["type"].as_str() {
                Some("active") if waiting => ("waiting_permission", "Needs input"),
                Some("active") => ("thinking", "Working"),
                Some("systemError") => ("errored", "Failed"),
                Some("notLoaded") => ("dormant", "Asleep"),
                _ => ("idle", "Ready"),
            };
            // A typed terminal state is an ending, even if the prompt RPC
            // never returns. Unknown metadata remains non-authoritative.
            let ended = self.turn_is_open()
                && matches!(status["type"].as_str(), Some("idle" | "systemError" | "notLoaded"));
            if ended {
                let mut end = raw.clone();
                end["stopReason"] = json!("end_turn");
                // Final accounting belongs to the eventual prompt response.
                end["_meta"] = Value::Null;
                events.extend(self.finish_turn(session_id, provider, &end));
                if state != "idle" {
                    self.outcome = json!({"state":state,"label":label});
                    if let Some(last) = events.last_mut() {
                        last.fields.insert("state".into(), json!(state));
                        last.fields.insert("label".into(), json!(label));
                    }
                }
            }
            // Anything this build has no word for lands on Ready, which is a
            // reasonable floor for a chat at rest and a lie about one that is
            // working: it stopped the clock, dropped the row out of the working
            // list, and left nothing after it to put either right. So the floor
            // is only taken when there is no turn to contradict it (bw-xfb4).
            if !ended && (!self.turn_finished || !matches!(state, "thinking" | "waiting_permission"))
                && (state != "idle" || !self.turn_is_open())
            {
                events.push(self.envelope(
                    session_id,
                    provider,
                    raw,
                    json!({
                        "type":"session.state","state":state,"label":label,"acp":update
                    }),
                ));
            }
        } else if update.pointer("/_meta/codex/closed") == Some(&Value::Bool(true))
            || update.pointer("/_meta/codex/archived") == Some(&Value::Bool(true))
        {
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({
                    "type":"session.state","state":"dormant","label":"Asleep","acp":update
                }),
            ));
        } else if update.pointer("/_meta/codex/archived") == Some(&Value::Bool(false))
            && !self.turn_is_open()
        {
            // Not archived is a fact about filing, not about work. It published
            // Ready outright, so an adapter that mentioned archival while a turn
            // ran drew the chat as finished — with the turn still going, and
            // nothing after it to correct the word (bw-xfb4).
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({
                    "type":"session.state","state":"idle","label":"Ready","acp":update
                }),
            ));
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
        // A cycle is a fact for the status and nothing for the record: two of
        // them a turn would each leave a note saying metadata changed.
        if events.is_empty() && cycle.is_none() {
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

    /// The agent's own name for its tool, when it sends one.
    ///
    /// Kept apart from the fallback below because the two are not the same
    /// fact. This is the tool's name as its own kit knows it, and nothing may
    /// overrule it; what follows is this build reading a call that arrived
    /// with no name at all.
    fn provider_tool_name(update: &Value) -> Option<String> {
        if let Some(name) = update
            .pointer("/_meta/claudeCode/toolName")
            .and_then(Value::as_str)
        {
            return Some(name.to_string());
        }
        if let Some(name) = update
            .pointer("/_meta/codex/collaboration/tool")
            .and_then(Value::as_str)
        {
            return Some(
                match name {
                    "spawn" => "spawn_agent",
                    "wait" => "wait_agent",
                    "sendMessage" | "send_message" => "send_message",
                    other => other,
                }
                .to_string(),
            );
        }
        if let Some(name) = update
            .pointer("/_meta/goose/toolCall/toolName")
            .and_then(Value::as_str)
        {
            return Some(name.to_string());
        }
        None
    }

    fn tool_name(update: &Value) -> String {
        Self::provider_tool_name(update)
            .unwrap_or_else(|| update["title"].as_str().unwrap_or("Tool").to_string())
    }

    /// What a call is, for an agent that names its tools in prose.
    ///
    /// Claude stamps its tool's own name on every call, and every sentence
    /// rule downstream dispatches on that name. Codex and Goose send a human
    /// title instead — "Editing files", or the command itself — so the name
    /// the rules were handed matched nothing, and the row fell all the way to
    /// the raw form: the arguments as a `key: value` dump under the word
    /// "asked", with no verb, no mark and no colour, beside a Claude chat that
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
            "execute" if said("command") => Some("Bash"),
            "read" if a_place => Some("Read"),
            "edit" if a_place => Some("Edit"),
            "search" if said("query") => Some("WebSearch"),
            "search" if said("pattern") => Some("Grep"),
            "fetch" if said("url") => Some("WebFetch"),
            _ => None,
        }
    }

    /// Read a call the agent left in prose as the call it is.
    ///
    /// The path is copied to the key the rules read it by. Codex sends a read
    /// as `path`, and the file a call touched arrives more often in
    /// `locations` than in the arguments at all, so a row named `Read` with
    /// neither would say "Read a file" about a file it could name.
    fn read_as_a_known_call(started: &mut Value, provider_named: bool) {
        if provider_named {
            return;
        }
        let Some(name) =
            Self::call_named_by_acp(started["acpKind"].as_str(), &started["input"], &started["locations"])
        else {
            return;
        };
        started["name"] = json!(name);
        if !matches!(name, "Read" | "Edit") || started["input"]["file_path"].is_string() {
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
    fn tool_input(&self, update: &Value) -> Value {
        let mut input = match update["rawInput"].clone() {
            Value::Object(fields) => Value::Object(fields),
            _ => json!({}),
        };
        if Self::tool_name(update) == "wait_agent" {
            let missing_target = input
                .get("target")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .is_empty()
                && input
                    .get("receiverThreadIds")
                    .and_then(Value::as_array)
                    .is_none_or(Vec::is_empty);
            if missing_target && self.subagent_tools.len() == 1 {
                if let Some(agent) = self.subagent_tools.iter().next() {
                    input["target"] = json!(self.agent_names.get(agent).unwrap_or(agent));
                }
            }
        }
        input
    }

    fn tool_title(update: &Value, name: &str) -> Value {
        if update.pointer("/_meta/codex/collaboration/tool").is_some() {
            json!(name)
        } else {
            update["title"].clone()
        }
    }

    fn goose_background_task_id(summary: &str) -> Option<&str> {
        let id = summary
            .strip_prefix("Task ")?
            .split_once(" started in background:")?
            .0;
        let (day, ordinal) = id.split_once('_')?;
        (day.len() == 8
            && day.chars().all(|ch| ch.is_ascii_digit())
            && !ordinal.is_empty()
            && ordinal.chars().all(|ch| ch.is_ascii_digit()))
        .then_some(id)
    }

    fn parent_tool_call(&mut self, raw: &Value) -> Option<String> {
        let thread = raw["sessionId"].as_str().unwrap_or("root");
        match raw["update"]
            .pointer("/_meta/claudeCode/parentToolUseId")
            .and_then(Value::as_str)
        {
            Some(call) => Some(self.agent_for_call(call.to_string())),
            None => self.agent_tools.get(thread).cloned(),
        }
    }

    /**
     * Which subagent a call belongs to, for a native subagent whose call
     * the SDK never announced.
     *
     * Claude's own subagents arrive twice over: once as `subagent_spawned`,
     * which names a session of its own, and then as work stamped with the
     * `Task` call that started it — a call for which no `tool_call` is ever
     * sent. The two strings are different and nothing in either update joins
     * them, so read by the agent's id the subagent's pane opened on nothing
     * (measured against a real chat, 2026-09-03: agent `a631a0e9…`, rows
     * stamped `toolu_01KzuX…`). The join is only stated at the end, in the
     * finished call's `toolResponse.agentId`, which is far too late for the
     * rows already drawn.
     *
     * So an unannounced call, arriving while exactly one spawned agent is
     * unclaimed, IS that agent's call. Where more than one is out at once the
     * guess would be a coin toss, and it is not made: those rows keep the call
     * they came with, as they did before, until `toolResponse.agentId` says
     * which was which.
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
     * measured against the pinned claude adapter on 2026-09-03, where every
     * one of a turn's seven in-flight updates summarised to nothing and a
     * subagent that ran for four minutes said not a word about itself
     * (bw-t26l.20).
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
        !self.turn_finished && (self.suppress_local_user || self.said_standing.is_some())
    }

    pub fn request_is_active(&self, requests: &super::super::status::Requests) -> bool {
        requests.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|generation| self.owns_prompt(*generation))
    }

    /// Whether something stands behind the open turn: our prompt's request,
    /// or the agent's own word that it began one. A turn the agent began has
    /// no request; it ends on the CLI's idle, failing that on the record
    /// ending its reply (status::resolve), or with the process.
    pub fn turn_is_owned(&self, requests: &super::super::status::Requests) -> bool {
        self.request_is_active(requests) || self.unprompted
    }

    pub fn runtime_facts(&self, connected: bool, pending_answer: bool, requests: &super::super::status::Requests) -> super::super::status::RuntimeFacts {
        let turn_open = self.turn_is_owned(requests);
        super::super::status::RuntimeFacts {
            connected,
            turn_open,
            pending_answer,
            prompted_at: self.prompted_at,
            activity: self.signal_standing.clone().or_else(|| self.standing_now().map(|(state, detail, call)| json!({
                "state":state, "label":Value::Null, "detail":detail, "call":call
            }))),
            // A future that vanished without publishing completion still
            // cannot leave its old activity behind. The request lifetime wins.
            outcome: if !turn_open && self.turn_is_open() {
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
     *   Then the facts arrive scattered, and measured against the bundled
     *   Claude adapter on 2026-09-04 they arrive in three separate messages:
     *   the terminal is NAMED on the pending call, what it printed comes on an
     *   update carrying `_meta.terminal_output` and no content at all, and the
     *   exit code comes on the close, by which time the output is no longer available again.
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
    fn terminal_of(&mut self, id: &str, update: &Value, content: Option<&Value>) -> Value {
        let meta = &update["_meta"];
        let named = |row: &Value| row["terminal_id"].as_str() == Some(id);
        let printed = &meta["terminal_output"];
        let exit = &meta["terminal_exit"];
        let told = named(&meta["terminal_info"]) || named(printed) || named(exit);
        let Some(mut run) = content.cloned().or_else(|| {
            told.then(|| json!({"type":"terminal","terminalId":id,"command":"","cwd":"",
                    "output":"","truncated":false,"exitCode":Value::Null,"signal":Value::Null,
                    "seconds":0.0,"running":true}))
        }) else {
            // Nothing about a terminal in this message. What is already known
            // still stands: an update that says only "still going" is not an
            // update that says the output has gone away.
            return self.terminals.get(id).cloned().unwrap_or(Value::Null);
        };
        if named(printed) {
            if let Some(data) = printed["data"].as_str() {
                run["output"] = json!(data);
            }
        }
        if named(exit) {
            run["exitCode"] = exit["exit_code"].clone();
            run["signal"] = exit["signal"].clone();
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
            if empty(&run["command"]) {
                run["command"] = before["command"].clone();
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
     * The launch itself is stated, though, in the tool's own answer rather than
     * in its prose: a shell command left running carries
     * `toolResponse.backgroundTaskId`, and everything else the SDK launches
     * asynchronously carries `status: "async_launched"` beside its `taskId` and
     * `taskType`. Both measured against the pinned claude adapter on
     * 2026-09-03, on a turn that left one command running and launched one
     * workflow.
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
    fn work_left_running(&mut self, id: &str, update: &Value, title: &str) -> Option<Value> {
        if self.subagent_tools.contains(id) || self.task_agents.contains_key(id) {
            return None;
        }
        let answer = update.pointer("/_meta/claudeCode/toolResponse")?;
        let row = crate::provider_cli::adapters::claude::history::handed_off(answer, id, title)?;
        // The same answer is repeated on every ping about the call, and on the
        // close as well. One handover, one row.
        if !self.left_running.insert(row["agentId"].as_str()?.to_string()) {
            return None;
        }
        Some(row)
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
        if matches!(
            update["status"].as_str(),
            Some("completed" | "failed" | "cancelled")
        ) {
            self.compactions.retain(|open| open != &id);
        } else if !self.compactions.iter().any(|open| open == &id) {
            self.compactions.push(id);
            self.turn_finished = false;
        }
        self.says_standing(session_id, provider, raw)
    }

    /// The compaction an adapter could only say in words, read back as the
    /// update it would have sent.
    ///
    /// ACP's compaction kinds are unstable -- `schema/v2/schema.unstable.json`,
    /// "**UNSTABLE** This capability is not part of the spec yet, and may be
    /// removed or changed at any point" -- so an adapter built before them has
    /// nowhere to put a compaction and reports it as agent message text instead. The
    /// one shipped for Claude switches on the SDK's structured signal and then
    /// throws that structure away at the ACP boundary:
    ///
    /// ```js
    /// case "status":
    ///   if (E.status === "compacting")           -> agent_message_chunk "Compacting..."
    ///   else if (E.compact_result === "success") -> "\n\nCompacting completed."
    ///   else if (E.compact_result === "failed")  -> "\n\nCompacting failed" + reason
    /// ```
    ///
    /// Left as words, those chunks are appended to whatever message is open, so
    /// a fold lands in the middle of the agent's last sentence: measured on one
    /// real chat as nine "Compacting..." glued to the end of "Let me follow the
    /// existing spec's shape." (bw-ryh3.1).
    ///
    /// This is the only place any provider's English is read, and it exists to
    /// be deleted. The day that adapter sends `compaction_update` itself, the
    /// arm that calls this goes and nothing else here changes.
    ///
    /// The id leads with `_`, which the schema reserves for exactly this:
    /// "Values beginning with `_` are reserved for implementation-specific
    /// extensions."
    fn compaction_stand_in(content: &Value) -> Option<Value> {
        const STOOD_IN: &str = "_claude-acp-stand-in";
        let said = Self::content_words(content)?;
        let said = said.trim();
        if said == "Compacting..." {
            return Some(json!({"compactionId":STOOD_IN, "status":"in_progress"}));
        }
        if said == "Compacting completed." {
            return Some(json!({"compactionId":STOOD_IN, "status":"completed"}));
        }
        // "." when the SDK gave no reason, ": <reason>" when it did.
        // Anything else that merely starts with those words is the agent
        // talking about compaction, not the adapter reporting one.
        let why = said.strip_prefix("Compacting failed")?;
        if why == "." {
            return Some(json!({"compactionId":STOOD_IN, "status":"failed", "error":Value::Null}));
        }
        let why = why.strip_prefix(':')?.trim();
        Some(json!({"compactionId":STOOD_IN, "status":"failed", "error":why}))
    }

    fn message_chunk(
        &mut self,
        session_id: &str,
        provider: &str,
        raw: &Value,
        role: &str,
        content: &Value,
    ) -> Vec<Event> {
        if Self::content_words(content).is_none() && Self::content_image(content).is_none() {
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
        let parent = self.parent_tool_call(raw);
        if role == "assistant" && parent.is_none() {
            self.waiting_for_agents = false;
        }

        // What an asynchronous subagent says is kept, not announced: it is still
        // running, and the chat carrying on around it says nothing about
        // whether it is done. The manager speaking again used to be read as the
        // subagent being over, which is a guess, and on a real chat it was wrong
        // about one run in five — the subagent answered afterwards and the card
        // was left saying "I'll read both files." The subagent's own terminal
        // state ends it when there is one; otherwise the end of the turn does
        // (bw-t26l.20).
        if role == "assistant" {
            if let Some(agent) = parent
                .as_ref()
                .filter(|id| self.subagent_tools.contains(*id))
            {
                if let Some(text) = Self::content_words(content) {
                    self.deferred_agents
                        .entry(agent.clone())
                        .or_default()
                        .push_str(&text);
                }
            }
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
        if let Some(text) = Self::content_words(content) {
            if role == "assistant" {
                self.message_text
                    .entry(id.clone())
                    .or_default()
                    .push_str(&text);
                // Everything said under a subagent, kept whether or not the
                // subagent is still on the books. A native subagent's ending and
                // its own last words race, and the ending wins about half the
                // time: told only what had been said by then, the card
                // announced "I'll read both files" as the answer to a question
                // about two files (bw-t26l.20). One blank line between the
                // things it said, because they are separate messages and run
                // together they read as one sentence that never was.
                if let Some(under) = parent.as_deref() {
                    let previous = self
                        .agent_word_message
                        .insert(under.to_string(), id.clone());
                    let words = self.agent_words.entry(under.to_string()).or_default();
                    if !words.is_empty() && previous.is_some_and(|was| was != id) {
                        words.push_str("\n\n");
                    }
                    words.push_str(&text);
                }
            }
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"text.delta","messageId":id,"text":text}),
            ));
            if role == "assistant" {
                if let Some(under) = parent.clone() {
                    let said = self.message_text.get(&id).cloned().unwrap_or_default();
                    events.extend(self.doing_now(session_id, provider, raw, &under, &said));
                } else if text.contains('`') && self.root_assistant_messages.contains(&id) {
                    // Only when the chunk carries a backtick: a block that has
                    // just closed closed on one, and reading a comparison
                    // means reading its two images off the disk — not work
                    // to redo for every word an agent says afterwards.
                    let said = self.message_text.get(&id).cloned().unwrap_or_default();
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
    ) -> Vec<Event> {
        let thread = raw["sessionId"].as_str().unwrap_or("root");
        let parent = self.parent_tool_call(raw);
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

    pub fn update(&mut self, session_id: &str, provider: &str, raw: &Value) -> Vec<Event> {
        let mut events = Vec::new();
        for event in self.update_inner(session_id, provider, raw) {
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
        events
    }

    fn update_inner(&mut self, session_id: &str, provider: &str, raw: &Value) -> Vec<Event> {
        let update = &raw["update"];
        match update["sessionUpdate"].as_str() {
            Some("user_message_chunk") if self.suppress_local_user => Vec::new(),
            Some("user_message_chunk") => self.message_chunk(session_id, provider, raw, "user", &update["content"]),
            // A compaction the adapter could only say in the agent's own voice
            // is turned into the update it would have sent, and then read by
            // the one arm below. See {@link Self::compaction_stand_in}.
            Some("agent_message_chunk")
                if Self::compaction_stand_in(&update["content"]).is_some() =>
            {
                let stood_in = Self::compaction_stand_in(&update["content"]).unwrap_or_default();
                self.compaction_update(session_id, provider, raw, &stood_in)
            }
            Some("agent_message_chunk") => self.message_chunk(session_id, provider, raw, "assistant", &update["content"]),
            // ACP's own compaction kinds, which are what every adapter is read
            // through -- the one above translates INTO these rather than
            // around them (bw-ryh3.1).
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
            Some("agent_thought_chunk") => Self::content_words(&update["content"])
                .map(|text| self.thinking_chunk(session_id, provider, raw, &text))
                .unwrap_or_default(),
            Some("tool_call") => {
                let id = update["toolCallId"].as_str().unwrap_or_default().to_string();
                self.open_tools.insert(id.clone());
                let provider_named = Self::provider_tool_name(update);
                let name = Self::tool_name(update);
                let input = self.tool_input(update);
                let title = Self::tool_title(update, &name);
                let parent = self.parent_tool_call(raw);
                // What ACP itself says this call is, and where it touched.
                // Both were dropped: the row's whole classification came from
                // guessing at the tool's NAME, so an agent whose shell tool is
                // not called `Bash` had its command drawn as a `key: value`
                // form, and a call that named the files it read named them to
                // nobody (bw-t26l.20).
                let mut started = json!({"type":"tool.started","toolCallId":id,"name":name.clone(),"title":title.clone(),"parentToolCallId":parent.clone(),"input":input.clone(),
                    "acpKind":update["kind"], "locations":Self::locations(update), "acp":update});
                Self::read_as_a_known_call(&mut started, provider_named.is_some());
                let name = started["name"].as_str().unwrap_or(&name).to_string();
                self.tool_starts.insert(id.clone(), started.clone());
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
                let subagent = update
                    .pointer("/_meta/claudeCode/subagent")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || update.pointer("/_meta/codex/subagent").is_some()
                    || name == "delegate";
                if subagent {
                    self.subagent_tools.insert(id.clone());
                    events.push(self.envelope(
                        session_id,
                        provider,
                        raw,
                        json!({
                            "type":"agent.started","agentId":id,"toolCallId":id,"kind":"subagent",
                            "what":input["instructions"].as_str().or_else(||update["title"].as_str()).unwrap_or("Delegated task"),
                            "agentType":update.pointer("/_meta/codex/subagent/name")
                                .or_else(||update.pointer("/_meta/claudeCode/subagentType"))
                                .or_else(||input.get("source")),
                            "model":update.pointer("/_meta/codex/subagent/model").or_else(||input.get("model")),
                            "effort":input.get("effort")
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
                // The SDK finally says which call started which native subagent.
                // Late for the rows already drawn — `agent_for_call` guesses so
                // they are not lost — but it settles the question for the rest,
                // and it is the only place the two ids are ever stated together.
                if let Some(agent) = update
                    .pointer("/_meta/claudeCode/toolResponse/agentId")
                    .and_then(Value::as_str)
                    .filter(|agent| !agent.is_empty())
                {
                    self.task_agents.insert(id.clone(), agent.to_string());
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
                            let refined = self.tool_input(update);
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
                        let provider_named = Self::provider_tool_name(update);
                        if let Some(named) = provider_named.as_deref() {
                            started["name"] = json!(named);
                        } else if let Some(title) = update["title"].as_str() {
                            started["name"] = json!(title);
                        }
                        let name = started["name"].as_str().unwrap_or("Tool").to_string();
                        if !update["title"].is_null() { started["title"] = Self::tool_title(update, &name); }
                        // Read again, not once: the arguments and the places a
                        // call touched are exactly what arrives late, and they
                        // are what a call is named from.
                        Self::read_as_a_known_call(&mut started, provider_named.is_some());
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
                    if let Some(agent_type) = update.pointer("/rawInput/subagent_type").and_then(Value::as_str)
                        .or_else(|| update.pointer("/_meta/claudeCode/subagentType").and_then(Value::as_str)) {
                        refinements.push(self.envelope(session_id, provider, raw, json!({"type":"agent.identified","agentId":id,"agentType":agent_type})));
                    }
                }
                let summary = update["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|row| row.get("content").and_then(Self::content_words))
                    .collect::<Vec<_>>()
                    .join("\n");
                let started_name = self.tool_starts.get(&id)
                    .and_then(|started| started["name"].as_str())
                    .unwrap_or_default()
                    .to_string();
                let started_input = self.tool_starts.get(&id)
                    .map(|started| started["input"].clone())
                    .unwrap_or(Value::Null);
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
                let mut terminal = self.terminal_of(&id, update, block.as_ref());
                let diffs = update["content"].as_array().into_iter().flatten()
                    .filter(|row| row["type"] == "diff")
                    .map(|row| self.envelope(
                        session_id, provider, raw,
                        json!({"type":"diff","toolCallId":id,"path":row["path"].as_str().unwrap_or_default(),"before":row["oldText"].as_str().unwrap_or_default(),"after":row["newText"].as_str().unwrap_or_default()})
                    )).collect::<Vec<_>>();
                // Work that outlived its own call gets a row on the panel. Read
                // on every update rather than on the close: the adapter states
                // the handover on the ping that carries the tool's answer, and
                // by the time the call is marked completed the answer is no longer available
                // from `_meta` again (measured 2026-09-03).
                let left_running = self.work_left_running(&id, update, &started_title);
                if matches!(status, "completed" | "failed") {
                    self.open_tools.remove(&id);
                    self.running_calls.retain(|call| call != &id);
                    self.tool_starts.remove(&id);
                    self.tool_images.remove(&id);
                    self.terminals.remove(&id);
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
                    let output = Self::display_text(&update["rawOutput"]);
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
                    events.push(self.envelope(
                        session_id,
                        provider,
                        raw,
                        json!({"type":"tool.completed","toolCallId":id,"ok":status=="completed","output":output,"summary":summary,"terminal":terminal,"acp":update}),
                    ));
                    if let Some(left) = left_running {
                        events.push(self.envelope(session_id, provider, raw, left));
                    }
                    // What the chat is doing now the call has moved on —
                    // thinking, answering, or the call underneath this one.
                    let standing = self.says_standing(session_id, provider, raw);
                    events.extend(standing);
                    let asynchronous = update.pointer("/_meta/claudeCode/toolResponse/isAsync")
                        .and_then(Value::as_bool).unwrap_or(false)
                        || update.pointer("/rawInput/async").and_then(Value::as_bool).unwrap_or(false)
                        || started_input["async"].as_bool().unwrap_or(false);
                    if self.subagent_tools.contains(&id) && asynchronous {
                        self.deferred_agents.entry(id.clone()).or_default();
                        if let Some(task_id) = Self::goose_background_task_id(&summary) {
                            self.goose_tasks.insert(task_id.to_string(), id.clone());
                        }
                    } else if self.subagent_tools.remove(&id) {
                        let (seconds, tokens, calls, model, included) = Self::agent_usage(update);
                        if self.add_agent_usage(&id, tokens, included) {
                            events.push(self.envelope(
                                session_id,
                                provider,
                                raw,
                                json!({"type":"cost","cost":self.cumulative_usage.value(),"source":"acp-subagent"}),
                            ));
                        }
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
                    if started_name == "load" {
                        let task_id = started_input["source"].as_str().unwrap_or_default();
                        let peek = started_input["peek"].as_bool().unwrap_or(false);
                        if !peek {
                            if let Some(agent) = self.goose_tasks.remove(task_id) {
                                self.deferred_agents.remove(&agent);
                                self.subagent_tools.remove(&agent);
                                let state = if started_input["cancel"].as_bool().unwrap_or(false) {
                                    "stopped"
                                } else if status == "completed" && !summary.contains("**Status:** ✗") {
                                    "done"
                                } else {
                                    "failed"
                                };
                                self.agent_reports
                                    .insert(agent.clone(), (state.to_string(), summary.clone()));
                                events.push(self.envelope(
                                    session_id,
                                    provider,
                                    raw,
                                    json!({"type":"agent.finished","agentId":agent,"state":state,"result":summary,"seconds":0,"tokens":0,"calls":0,"model":Value::Null}),
                                ));
                            }
                        }
                    }
                    events
                } else {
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
            Some("plan") => vec![self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"todo","items":Self::plan_items(&update["entries"]),"acp":update}),
            )],
            Some("plan_update") => self.plan_update(session_id, provider, raw),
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
                events
            }
            Some("current_mode_update") => vec![self.envelope(
                session_id,
                provider,
                raw,
                json!({"type":"session.pinned","permissionMode":super::client::mode_from_acp(provider, update["currentModeId"].as_str().unwrap_or_default()),"model":Value::Null,"effort":Value::Null,"collaborationMode":Value::Null}),
            )],
            Some("config_option_update") => {
                let translated = super::client::menu_fields(
                    provider,
                    self.menu["currentModel"].as_str(),
                    &json!({}),
                    &update["configOptions"],
                    &self.menu["agentControls"],
                    &self.menu["agentDefinitions"],
                );
                let model = super::client::exact_current_model(&translated);
                let effort = translated["currentEffort"].clone();
                let collaboration = translated["currentCollaborationMode"].clone();
                for field in ["efforts","collaborationModes","configOptions"] {
                    self.menu[field] = translated[field].clone();
                }
                if provider != crate::provider_cli::adapters::local::PROVIDER {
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
            Some("session_info_update") => self.session_info(session_id, provider, raw),
            Some("async_task_spawned") => {
                let id = update["asyncTaskId"].as_str().unwrap_or_default();
                let task_type = match update["taskType"].as_str().unwrap_or("task") {
                    workflows::TASK_TYPE => crate::provider_cli::tasks::WORKFLOW,
                    other => other,
                };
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
                let workflow = workflows::progress(&update["_meta"][WORKFLOW_META]);
                let summary = if workflow.is_some() { &Value::Null } else { &update["summary"] };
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
                    "doing":doing, "state":"running", "acp":update
                });
                if let Some(workflow) = workflow {
                    event["workflow"] = workflow;
                    // Said once is enough: the list is long and sent often.
                    if let Some(meta) = event["acp"]["_meta"].as_object_mut() {
                        meta.remove(WORKFLOW_META);
                    }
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
                vec![self.envelope(
                    session_id,
                    provider,
                    raw,
                    json!({
                        "type":"agent.finished", "agentId":update["asyncTaskId"],
                        "state":state, "result":summary,
                        "seconds":0, "tokens":0, "calls":0, "model":Value::Null,
                        "acp":update
                    }),
                )]
            }
            Some("subagent_spawned") => {
                let child = update["subagentSessionId"].as_str().unwrap_or_default().to_string();
                self.agent_tools.insert(child.clone(), child.clone());
                self.subagent_tools.insert(child.clone());
                // A finished subagent the main agent restarted with
                // `SendMessage`: the row it already has runs again. No second
                // row and no second spawning call; its answer is only what it
                // says this time. Its messages still carry the first Agent
                // call's id, which a restarted server no longer knows, so it
                // waits to claim that id like a newly spawned one.
                if update.pointer("/_meta/atelier.dev~1resumed") == Some(&Value::Bool(true)) {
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
                    json!({"type":"tool.started","toolCallId":child,"name":"spawn_agent","title":"Spawn child agent","parentToolCallId":Value::Null,"input":{"task_name":name,"description":update["task"]},"acp":update}),
                ), self.envelope(
                    session_id,
                    provider,
                    raw,
                    json!({"type":"agent.started","agentId":child,"toolCallId":child,"kind":"subagent","what":update["task"],"agentType":name,"model":Value::Null,"acp":update}),
                )]
            }
            Some("subagent_state_update") => {
                let child = update["subagentSessionId"].as_str().unwrap_or_default();
                let (seconds, tokens, calls, model, included) = Self::agent_usage(update);
                let state = match update["state"].as_str() {
                    Some("completed") => "done",
                    Some("cancelled") => "stopped",
                    Some("failed" | "disconnected") => "failed",
                    _ => "running",
                };
                if state == "running" {
                    let mut events = Vec::new();
                    if self.add_agent_usage(child, tokens, included) {
                        events.push(self.envelope(
                            session_id, provider, raw,
                            json!({"type":"cost","cost":self.cumulative_usage.value(),"source":"acp-subagent"}),
                        ));
                    }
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
                    let said = self
                        .agent_words
                        .get(child)
                        .filter(|said| !said.is_empty())
                        .cloned();
                    self.agent_reports.insert(
                        child.to_string(),
                        (state.to_string(), said.clone().unwrap_or_default()),
                    );
                    let mut events = Vec::new();
                    if self.add_agent_usage(child, tokens, included) {
                        events.push(self.envelope(
                            session_id, provider, raw,
                            json!({"type":"cost","cost":self.cumulative_usage.value(),"source":"acp-subagent"}),
                        ));
                    }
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
                let usage = &update["usage"];
                let tokens = usage["tokens"].as_i64().unwrap_or_default().max(0);
                let included = usage["includedInPromptUsage"].as_bool().unwrap_or(false);
                let mut events = Vec::new();
                if self.add_agent_usage(child, tokens, included) {
                    events.push(self.envelope(
                        session_id, provider, raw,
                        json!({"type":"cost","cost":self.cumulative_usage.value(),"source":"acp-subagent"}),
                    ));
                }
                events.push(self.envelope(
                    session_id,
                    provider,
                    raw,
                    json!({
                        "type":"agent.progress", "agentId":child,
                        "seconds":usage["seconds"].as_i64().unwrap_or_default().max(0),
                        "tokens":tokens,
                        "calls":usage["calls"].as_i64().unwrap_or_default().max(0),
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
        let failure = Self::typed_failure(provider, raw);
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
        failure: Option<Value>,
        errored: bool,
    ) -> Vec<Event> {
        self.suppress_local_user = false;
        self.unprompted = false;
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
            self.tool_starts.remove(&id);
            self.tool_images.remove(&id);
            self.terminals.remove(&id);
            events.push(self.envelope(session_id, provider, raw, json!({
                "type":"tool.completed", "toolCallId":id, "ok":false,
                "output":"The turn ended before this tool returned."
            })));
        }

        for (agent, chunks) in std::mem::take(&mut self.deferred_agents) {
            // Its words as the user saw them, message breaks and all, rather
            // than the raw run of chunks; the two say the same thing, and
            // reporting the spaced one keeps the correction below quiet.
            let result = match self.agent_words.get(&agent) {
                Some(said) if !said.is_empty() => said.clone(),
                _ => chunks,
            };
            if result.is_empty() {
                continue;
            }
            self.subagent_tools.remove(&agent);
            self.agent_reports
                .insert(agent.clone(), ("done".to_string(), result.clone()));
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({
                    "type":"agent.finished", "agentId":agent, "state":"done", "result":result,
                    "seconds":0, "tokens":0, "calls":0, "model":Value::Null
                }),
            ));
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
                let said = self.agent_words.get(agent)?;
                (!said.is_empty() && said != reported).then(|| {
                    (agent.clone(), state.clone(), said.clone())
                })
            })
            .collect::<Vec<_>>();
        for (agent, state, said) in corrections {
            // Recorded as the thing now standing, so the next turn corrects
            // only what is new rather than saying this again.
            self.agent_reports
                .insert(agent.clone(), (state.clone(), said.clone()));
            events.push(self.envelope(
                session_id,
                provider,
                raw,
                json!({
                    "type":"agent.finished", "agentId":agent, "state":state, "result":said,
                    "seconds":0, "tokens":0, "calls":0, "model":Value::Null
                }),
            ));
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
        // A turn that ends with the SDK reporting its usage limit was refused, not
        // answered: the limit still stands (`sdk_error_text::limit_refusal`). Its
        // last answer is read, not the whole turn: a turn that spoke, worked,
        // and then ran into the limit ends the same way, and read whole it
        // passed for an answer, so no resume was planned (bw-b8t8n).
        let said = std::mem::take(&mut self.turn_said).pop().unwrap_or_default();
        let failure = match failure {
            None if !errored => crate::workbench::sdk_error_text::limit_refusal(provider, &said),
            failure => failure,
        };
        let failed = errored
            || failure.as_ref().is_some_and(|signal| {
                matches!(signal["severity"].as_str(), Some("error" | "blocking"))
            });
        if let Some(signal) = failure {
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
        let (state, label) = events.iter()
            .filter(|event| event.kind == EventKind::ProviderMessage)
            .filter_map(|event| event.fields.get("signal"))
            .filter(|signal| signal["phase"] == "active")
            .max_by_key(|signal| crate::workbench::provider_messages::loudness(signal))
            .map(crate::workbench::provider_messages::standing)
            .unwrap_or(if failed { ("errored", "Provider failed") } else { ("idle", "Ready") });
        self.outcome = json!({"state":state,"label":label});
        events.push(self.envelope(
            session_id, provider, raw,
            json!({"type":"session.state","state":state,"label":label}),
        ));
        events
    }

    /// A turn the provider answered with an error rather than with work.
    ///
    /// The string is the provider's own — a JSON-RPC message with its `data`
    /// pretty-printed after it, so a limit arrives here as `Internal error:
    /// You've hit your session limit · resets 9pm (Asia/Karachi): { "errorKind":
    /// "rate_limit" }`. It is drawn raw, at the foot of the chat, in red.
    ///
    /// So it is drawn only when nothing else can say what happened. Finishing
    /// the turn reads the same condition off the same words and files it as a
    /// notice that names it in the app's own vocabulary and carries the time it
    /// lifts; printing the wire string under that notice tells the user the
    /// same thing a second time, in a wording written for a log (bw-gao7).
    /// A turn the provider ended by failing, read from the error it failed with.
    ///
    /// The error is ACP's own object and not the sentence `Display` makes of
    /// it, which is the whole point: see {@link acp_error_signal}.
    pub fn fail_turn(&mut self, session_id: &str, provider: &str, error: &Value) -> Vec<Event> {
        let said = Self::acp_error_reads(error);
        let raw = json!({"error":error});
        let signal = Self::refusal_signal(provider, error);
        let mut events = self.end_turn(session_id, provider, &raw, signal, true);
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

    pub fn owns_prompt(&self, generation: u64) -> bool {
        generation == self.prompt_generation && !self.turn_finished
    }

    // A response to an already ended turn may still supply its final usage.
    // Keep that accounting without letting it mutate the current turn's state.
    pub fn prompt_usage(&mut self, session_id: &str, provider: &str, raw: &Value) -> Vec<Event> {
        let Some((turn, source)) = Self::turn_usage(raw) else { return Vec::new() };
        self.cumulative_usage.add(&turn);
        vec![self.envelope(session_id, provider, raw,
            json!({"type":"cost","cost":self.cumulative_usage.value(),"source":source}))]
    }

    pub fn begin_local_prompt(&mut self) {
        self.prompted_at = Some(Utc::now());
        self.signal_standing = None;
        self.suppress_local_user = true;
        self.unprompted = false;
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

    /// A background command ended, Claude woke and started a turn of its own,
    /// and the chat read Ready for the two minutes it worked: no prompt of
    /// ours stood behind the turn, so nothing counted it (bw-hlu1o).
    #[test]
    fn a_turn_the_agent_starts_itself_is_open_until_its_idle() {
        let mut n = AcpNormalizer::default();
        let requests = super::super::super::status::Requests::default();
        let cycle = |state: &str| json!({"sessionId":"remote","update":{
            "sessionUpdate":"session_info_update","_meta":{"atelier":{"cycle":state}}
        }});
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
        let cycle = |state: &str| json!({"sessionId":"remote","update":{
            "sessionUpdate":"session_info_update","_meta":{"atelier":{"cycle":state}}
        }});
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

    /// A chat blocked by its usage limit is still woken by its own background work, and
    /// the SDK answers each wake with only the usage limit message. That is the
    /// limit standing, not the turn going through (bw-uic5z).
    #[test]
    fn a_turn_that_says_only_its_limit_keeps_the_limit_standing() {
        let cycle = |state: &str| json!({"sessionId":"remote","update":{
            "sessionUpdate":"session_info_update","_meta":{"atelier":{"cycle":state}}
        }});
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
            vec!["message.completed", "provider.message", "session.state"],
            "the wire string is drawn beside the notice that already says it"
        );
        let signal = serde_json::to_value(&events[1]).unwrap();
        assert_eq!(signal["signal"]["kind"], "usage_limit");
        assert_eq!(signal["signal"]["resets"], "resets 9pm (Asia/Karachi)");
        // And it names no message to delete. Standing IN FOR an answer is what
        // made a misfiled signal destructive (bw-by3w).
        assert!(signal["signal"]["sourceMessageId"].is_null());

        // And the chat wears the limit's own word, so the list agrees with the
        // notice on the page instead of calling it a chat that broke.
        let state = serde_json::to_value(&events[2]).unwrap();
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
                crate::workbench::sdk_error_text::condition("claude", said).is_some(),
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
            normalizer.message_text.values().cloned().collect::<Vec<_>>(),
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
        // Still folding, so nothing changed and nothing was published.
        assert!(ended.is_empty());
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
            normalizer.message_text.values().cloned().collect::<Vec<_>>(),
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

        let failed = AcpNormalizer::compaction_stand_in(
            &json!({"type":"text","text":"\n\nCompacting failed: the summary would not fit"}),
        )
        .expect("the adapter's failure line to be read");
        assert_eq!(failed["status"], "failed");
        assert_eq!(failed["error"], "the summary would not fit");
        // The SDK gave no reason for this one.
        let bare = AcpNormalizer::compaction_stand_in(
            &json!({"type":"text","text":"\n\nCompacting failed."}),
        )
        .expect("the bare failure line to be read");
        assert_eq!(bare["error"], Value::Null);
    }

    /// The stand-in reads the adapter's OWN words, and the agent is allowed to
    /// use them: a reply that talks about compaction is still a reply.
    #[test]
    fn an_agent_talking_about_compaction_is_not_compacting() {
        for said in [
            "Compacting is off in this project.",
            "I ran Compacting... twice",
            "Compacting failed for a different reason entirely",
        ] {
            assert!(
                AcpNormalizer::compaction_stand_in(&json!({"type":"text","text":said})).is_none(),
                "{said:?} is the agent talking, not the adapter reporting"
            );
        }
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
        let events = normalizer.finish_turn_cut_off(
            "local",
            "local",
            &json!({"stopReason":"end_turn"}),
            "http://127.0.0.1:8080",
        );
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

    /// The ordinary ending, and cancelling, stay silent:    /// The ordinary ending, and cancelling, stay silent: one is the work being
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
            "spawn_agent"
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
        assert_eq!(tool["name"], "wait_agent");
        assert_eq!(tool["title"], "wait_agent");
        assert_eq!(tool["input"]["target"], "Researcher");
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

        assert_eq!(normalizer.agent_asking("task-call"), "agent-1");

        let read = normalizer.update("local", "claude", &json!({
            "sessionId":"root", "update":{"sessionUpdate":"tool_call",
            "toolCallId":"call-read","title":"Read wheels.md","kind":"read",
            "_meta":{"claudeCode":{"toolName":"Read","parentToolUseId":"task-call"}}}
        }));
        assert_eq!(serde_json::to_value(&read[0]).unwrap()["parentToolCallId"], "agent-1");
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
                let late = normalizer.update("local", provider, &json!({"sessionId":"remote","update":{
                    "sessionUpdate":"session_info_update","_meta":{"codex":{"threadStatus":{"type":"active","activeFlags":[]}}}
                }}));
                assert!(late.iter().all(|event| event.kind != EventKind::SessionState));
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

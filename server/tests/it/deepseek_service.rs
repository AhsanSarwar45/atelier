//! A stand-in for DeepSeek's own servers, for the `deepseek_*` tests: the
//! models, the balance, the account pages and the download of the program.
//!
//! What the model answers is chosen by a scene named in the last message, such
//! as `SCENE-WORK`, and by how many answers it has given since.
use crate::test_server::TestServer;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The key the computer's own account starts with, and another one.
pub(crate) const FIRST: &str = "sk-first-0123456789abcdef";
pub(crate) const SECOND: &str = "sk-second-0123456789fedcba";
/// What signing in through the browser gives.
pub(crate) const TOKEN: &str = "token-of-the-browser";
pub(crate) const EMAIL: &str = "b***@example.com";

pub(crate) struct Service {
    _server: TestServer,
    state: Arc<ServiceState>,
}

// Requests can wait for a simulated outage to end. They share the responses
// but must never keep the listener alive after the test drops its service.
pub(crate) struct ServiceState {
    stopped: AtomicBool,
    pub(crate) address: String,
    held: Mutex<Held>,
}

impl std::ops::Deref for Service {
    type Target = ServiceState;

    fn deref(&self) -> &ServiceState {
        &self.state
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

#[derive(Default)]
struct Held {
    /// The balance of every key that is valid, as `12.50` dollars or `80.00 CNY`.
    balances: HashMap<String, String>,
    /// Everything that was asked, in order.
    asked: Vec<Value>,
    /// The requests for a chat's title, which are in no conversation.
    titled: Vec<Value>,
    /// Where the browser goes after the sign-in with this state.
    returns: HashMap<String, String>,
    /// The next messages answered with an error, and which.
    failing: Option<(usize, u16)>,
    /// How many of the next answers in words break off.
    breaking: usize,
    /// The model does not begin to answer for now: this message and later ones.
    silent_from: Option<usize>,
    /// The model that needs a newer version of the program.
    too_new: Option<String>,
    download: Option<Download>,
    /// Only half of the download is sent for now.
    half: bool,
}

pub(crate) struct Download {
    /// The one row of the list of downloads.
    pub(crate) row: Value,
    pub(crate) file: PathBuf,
    /// End the first download after this many bytes.
    pub(crate) cut_after: Option<usize>,
}

/// What the model does next.
enum Next {
    Say(String),
    Call(String, Value),
    /// Words that go on until the program hangs up.
    KeepTalking,
}

impl Service {
    pub(crate) fn start() -> Arc<Self> {
        Self::start_at("127.0.0.1:0")
    }

    pub(crate) fn start_at(address: &str) -> Arc<Self> {
        let listener = TcpListener::bind(address).unwrap();
        let state = Arc::new(ServiceState {
            stopped: AtomicBool::new(false),
            address: format!("http://{}", listener.local_addr().unwrap()),
            held: Mutex::default(),
        });
        state.set_balance(FIRST, "12.50");
        state.set_balance(SECOND, "3.00");
        state.set_balance(TOKEN, "7.25");
        let serving = Arc::clone(&state);
        let server = TestServer::serve(listener, move |stream| {
            let service = Arc::clone(&serving);
            std::thread::spawn(move || service.serve(stream));
        });
        Arc::new(Self { _server: server, state })
    }
}

impl ServiceState {
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap()
    }

    pub(crate) fn set_balance(&self, key: &str, left: &str) {
        self.held().balances.insert(key.into(), left.into());
    }

    /// The key is no longer valid.
    pub(crate) fn revoke(&self, key: &str) {
        self.held().balances.remove(key);
    }

    /// The next `times` messages are answered with this HTTP status. 403 is
    /// the page of a firewall in between.
    pub(crate) fn fail(&self, times: usize, status: u16) {
        self.held().failing = Some((times, status));
    }

    /// The connection of the next `times` answers in words is lost halfway.
    pub(crate) fn break_off(&self, times: usize) {
        self.held().breaking = times;
    }

    /// Take messages and answer none, until this is told that answers may go on.
    pub(crate) fn say_nothing(&self, silent: bool) {
        self.held().silent_from = silent.then_some(0);
    }

    /// Answer the messages it has, and none that come later.
    pub(crate) fn say_nothing_more(&self) {
        let mut held = self.held();
        held.silent_from = Some(held.asked.len());
    }

    /// This model needs a version of the program that is not out yet.
    pub(crate) fn needs_a_newer_program(&self, model: &str) {
        self.held().too_new = Some(model.into());
    }

    pub(crate) fn offer(&self, download: Download) {
        self.held().download = Some(download);
    }

    /// Send only half of the download, until this is told that it may go on.
    pub(crate) fn stop_halfway(&self, stop: bool) {
        self.held().half = stop;
    }

    /// Deletes a file a test made up for the download.
    pub(crate) fn forget_the_download(&self) {
        if let Some(download) = self.held().download.take() {
            std::fs::remove_file(download.file).unwrap();
        }
    }

    pub(crate) fn asked(&self) -> Vec<Value> {
        self.held().asked.clone()
    }

    pub(crate) fn titled(&self) -> Vec<Value> {
        self.held().titled.clone()
    }

    /// Everything asked of this address.
    pub(crate) fn asked_of(&self, path: &str) -> Vec<Value> {
        self.asked().into_iter().filter(|asked| asked["path"].as_str().unwrap().ends_with(path)).collect()
    }

    /// The messages the model got in this scene.
    pub(crate) fn heard(&self, scene: &str) -> Vec<Value> {
        self.asked().into_iter().filter(|asked| asked["scene"] == scene).collect()
    }

    fn serve(&self, stream: TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut words = line.split_whitespace();
        let (method, address) = (words.next().unwrap_or_default().to_string(), words.next().unwrap_or_default().to_string());
        let mut headers = HashMap::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.to_lowercase(), value.trim().to_string());
            }
        }
        let mut body = vec![0; headers.get("content-length").and_then(|length| length.parse().ok()).unwrap_or(0)];
        if reader.read_exact(&mut body).is_err() {
            return;
        }
        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let key = headers.get("x-api-key").or_else(|| headers.get("x-dsh-auth-token")).cloned()
            .or_else(|| headers.get("authorization").map(|value| value.trim_start_matches("Bearer ").to_string()))
            .unwrap_or_default();
        let (path, query) = address.split_once('?').unwrap_or((&address, ""));
        let mut asked = json!({"method": method, "path": path, "key": key, "range": headers.get("range")});
        let _ = self.answer(stream, &mut asked, path, query, &key, &body);
    }

    fn answer(&self, stream: TcpStream, asked: &mut Value, path: &str, query: &str, key: &str, body: &Value) -> std::io::Result<()> {
        if path.ends_with("/messages") {
            return self.converse(stream, asked, key, body);
        }
        self.held().asked.push(asked.clone());
        let balance = self.held().balances.get(key).map(|held| {
            let (left, currency) = held.split_once(' ').unwrap_or((held, "USD"));
            (left.to_string(), currency.to_string())
        });
        let last = path.rsplit('/').next().unwrap_or_default();
        match (last, balance) {
            ("downloads.json", _) => {
                let mut row = self.held().download.as_ref().map(|download| download.row.clone()).unwrap_or(Value::Null);
                row["url"] = json!(format!("{}/program.whl", self.address));
                reply(stream, 200, &json!([row]))
            }
            ("program.whl", _) => self.hand_over(stream, asked["range"].as_str()),
            // The platform's answers come in two envelopes.
            ("auth_init", _) => {
                let state = body["state"].as_str().unwrap_or_default().to_string();
                let page = format!("{}/dsh/authorize?state={state}", self.address);
                self.held().returns.insert(state, body["redirect_uri"].as_str().unwrap_or_default().into());
                platform(stream, json!({"authorize_id": "one", "authorize_url": page, "expires_in": 600}))
            }
            ("authorize", _) => {
                let state = query.trim_start_matches("state=").split('&').next().unwrap_or_default();
                let back = self.held().returns.get(state).cloned().unwrap_or_default();
                redirect(stream, &format!("{back}?code=allowed&state={state}"))
            }
            ("authorized", _) => reply(stream, 200, &json!("You can close this page.")),
            ("auth_exchange", _) => platform(stream, json!({"token": TOKEN, "authorized_url": format!("{}/dsh/authorized", self.address), "user": null})),
            (_, None) => reply(stream, 401, &refusal(401)),
            ("balance", Some((left, currency))) => reply(stream, 200, &json!({"is_available": left != "0.00", "balance_infos": [
                {"currency": currency, "total_balance": left, "granted_balance": "0.00", "topped_up_balance": left}]})),
            ("get_user_summary", Some((left, currency))) => platform(stream, json!({"normal_wallets": [{"currency": currency, "balance": left}], "bonus_wallets": []})),
            ("current", Some(_)) => platform(stream, json!({"id": "u1", "email": EMAIL, "mobile": "", "id_profile": {"name": "Browser Person", "picture": null}})),
            ("logout", Some(_)) => platform(stream, json!({})),
            ("models", Some(_)) => {
                let too_new = self.held().too_new.clone();
                let model = |id: &str, name: &str, reads: &[&str]| {
                    let mut row = json!({"id": id, "name": name, "object": "model", "owned_by": "deepseek",
                        "context_window": 1_048_576, "input_modalities": reads, "output_modalities": ["text"],
                        "api_capabilities": {"anthropic_messages": {}}});
                    if too_new.as_deref() == Some(id) {
                        row["client_requirements"] = json!({"deepseek-harness": {"min_version": "99.0.0"}});
                    }
                    row
                };
                reply(stream, 200, &json!({"object": "list", "data": [
                    model("deepseek-flash", "DeepSeek-V4.1-Flash", &["text", "image"]), model("deepseek-v4-pro", "DeepSeek-V4-Pro", &["text"])]}))
            }
            _ => reply(stream, 404, &json!({})),
        }
    }

    /// The program's file, or what is left of it after `bytes=N-`.
    fn hand_over(&self, mut stream: TcpStream, range: Option<&str>) -> std::io::Result<()> {
        let (file, cut) = {
            let mut held = self.held();
            let Some(download) = held.download.as_mut() else { return reply(stream, 404, &json!({})) };
            (std::fs::read(&download.file).unwrap(), download.cut_after.take())
        };
        let from: usize = range.and_then(|range| range.strip_prefix("bytes=")?.trim_end_matches('-').parse().ok()).unwrap_or(0);
        let (status, left) = (if from > 0 { "206 Partial Content" } else { "200 OK" }, &file[from.min(file.len())..]);
        write!(stream, "HTTP/1.1 {status}\r\ncontent-type: application/octet-stream\r\ncontent-length: {}\r\naccept-ranges: bytes\r\n", left.len())?;
        if from > 0 {
            write!(stream, "content-range: bytes {from}-{}/{}\r\n", file.len() - 1, file.len())?;
        }
        stream.write_all(b"connection: close\r\n\r\n")?;
        let left = &left[..cut.unwrap_or(left.len()).min(left.len())];
        let (now, later) = left.split_at(if self.held().half { left.len() / 2 } else { left.len() });
        stream.write_all(now)?;
        while !later.is_empty() && self.held().half {
            if self.stopped.load(Ordering::Acquire) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        stream.write_all(later)
    }

    fn converse(&self, mut stream: TcpStream, asked: &mut Value, key: &str, body: &Value) -> std::io::Result<()> {
        let messages = body["messages"].as_array().cloned().unwrap_or_default();
        if body["tools"][0]["type"] == "web_search_20250305" {
            asked["search"] = json!(words(&messages[0]["content"]));
            self.held().asked.push(asked.clone());
            return reply(stream, 200, &json!({"content": [{"type": "web_search_tool_result", "content": [
                {"type": "web_search_result", "url": "https://tea.example/green", "title": "Green tea"}]}]}));
        }
        let (scene, argument, since) = scene(&messages);
        let tools: Vec<String> = body["tools"].as_array().into_iter().flatten().filter_map(|tool| tool["name"].as_str().map(str::to_string)).collect();
        let heard = json!({
            "scene": scene, "step": answers(&since), "model": body["model"], "effort": body["output_config"]["effort"],
            "thinking": body["thinking"]["type"], "system": words(&body["system"]), "messages": messages,
            "tools": tools,
            "more": body.as_object().map(|body| body.keys().filter(|key| key.starts_with("dsh")).cloned().collect::<Vec<_>>()),
        });
        asked.as_object_mut().unwrap().extend(heard.as_object().unwrap().clone());
        let title = messages.last().is_some_and(|last| words(&last["content"]).starts_with("Generate the session title"));
        let (number, failing) = {
            let mut held = self.held();
            if title { held.titled.push(asked.clone()) } else { held.asked.push(asked.clone()) }
            let failing = match held.balances.get(key).map(String::as_str) {
                None => Some(401),
                Some("0.00") => Some(402),
                Some(_) if title => None,
                Some(_) => match held.failing.as_mut() {
                    Some((times, status)) if *times > 0 => {
                        *times -= 1;
                        Some(*status)
                    }
                    _ => None,
                },
            };
            (held.asked.len().saturating_sub(1), failing)
        };
        if failing == Some(403) {
            return page(stream, 403, "<html><body>Access to this site is blocked.</body></html>");
        }
        if let Some(status) = failing {
            return reply(stream, status, &refusal(status));
        }
        while !title && self.held().silent_from.is_some_and(|from| number >= from) {
            if self.stopped.load(Ordering::Acquire) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let next = if title { Next::Say("Tea notes".into()) } else { next(&scene, &argument, &since, &tools, &body["messages"].to_string()) };
        let breaks = !title && matches!(next, Next::Say(_)) && {
            let mut held = self.held();
            let breaks = held.breaking > 0;
            held.breaking -= usize::from(breaks);
            breaks
        };
        // With a length, an end before it is a lost connection.
        let length = if breaks { "content-length: 1000000\r\n" } else { "" };
        write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n{length}connection: close\r\n\r\n")?;
        let mut tell = |event: Value| -> std::io::Result<()> {
            write!(stream, "event: {}\ndata: {event}\n\n", event["type"].as_str().unwrap())?;
            stream.flush()
        };
        tell(json!({"type": "message_start", "message": {"id": "m", "type": "message", "role": "assistant", "model": body["model"], "content": [],
            "usage": {"input_tokens": 1200, "cache_read_input_tokens": 800, "cache_creation_input_tokens": 0, "output_tokens": 0}}}))?;
        tell(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}}))?;
        tell(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "Let me think."}}))?;
        tell(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "signed"}}))?;
        tell(json!({"type": "content_block_stop", "index": 0}))?;
        let reason = match next {
            Next::Call(tool, input) => {
                let id = format!("call_{}", uuid::Uuid::new_v4().simple());
                tell(json!({"type": "content_block_start", "index": 1, "content_block": {"type": "tool_use", "id": id, "name": tool, "input": {}}}))?;
                tell(json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": input.to_string()}}))?;
                "tool_use"
            }
            Next::Say(text) => {
                tell(json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}))?;
                let text = if breaks { "Half an answ".into() } else { text };
                tell(json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": text}}))?;
                if breaks {
                    return Ok(());
                }
                "end_turn"
            }
            Next::KeepTalking => {
                tell(json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}))?;
                for _ in 0..600 {
                    if self.stopped.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    tell(json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "tick "}}))?;
                    std::thread::sleep(Duration::from_millis(100));
                }
                "end_turn"
            }
        };
        tell(json!({"type": "content_block_stop", "index": 1}))?;
        tell(json!({"type": "message_delta", "delta": {"stop_reason": reason}, "usage": {"output_tokens": 20}}))?;
        tell(json!({"type": "message_stop"}))
    }
}

/// The scene of the last message that names one, the rest of its line, and
/// every message after it.
fn scene(messages: &[Value]) -> (String, String, Vec<Value>) {
    for (place, message) in messages.iter().enumerate().rev().filter(|(_, message)| message["role"] == "user") {
        let text = words(&message["content"]);
        if let Some((_, rest)) = text.rsplit_once("SCENE-") {
            let line = rest.lines().next().unwrap_or_default();
            let (name, argument) = line.split_once(' ').unwrap_or((line, ""));
            return (name.trim().into(), argument.trim().into(), messages[place + 1..].to_vec());
        }
    }
    Default::default()
}

/// The text of a message, without the results of tools.
fn words(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks.iter().filter_map(|block| block["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// `tools` are the names the model was given; `everything` is the conversation.
fn next(scene: &str, argument: &str, since: &[Value], tools: &[String], everything: &str) -> Next {
    let step = answers(since);
    let say = |text: &str| Next::Say(text.into());
    let call = |tool: &str, input: Value| Next::Call(tool.into(), input);
    let bash = |command: &str| call("bash", json!({"description": "Run it", "command": command}));
    let steps = |first: &str, second: &str| call("todo_write", json!({"todos": [
        {"content": "Write hello.txt", "status": first}, {"content": "Read hello.txt", "status": second}]}));
    match (scene, step) {
        ("WORK", 0) => steps("in_progress", "pending"),
        ("WORK", 1) => call("write", json!({"file_path": "hello.txt", "content": "hi\n"})),
        ("WORK", 2) => steps("completed", "in_progress"),
        ("WORK", 3) => bash("cat hello.txt"),
        ("WORK", 4) => steps("completed", "completed"),
        ("WORK", _) => say("All done."),
        ("EDIT", 0) => call("read", json!({"file_path": "notes.txt"})),
        ("EDIT", 1) => call("edit", json!({"file_path": "notes.txt", "old_string": "one", "new_string": "two"})),
        ("EDIT", _) => say("It is changed."),
        ("CREATE", 0) => call("write", json!({"file_path": "made/new.txt", "content": "one\n"})),
        ("CREATE", 1) => call("edit", json!({"file_path": "made/new.txt", "old_string": "one", "new_string": "two"})),
        ("CREATE", _) => say("It is made."),
        ("RUN", 0) => bash(argument),
        ("RUN", _) => say("It ran."),
        // A command the sandbox refuses is tried again with a reason.
        ("ESCALATE", 0) => call("bash", json!({"description": "Write outside the project", "command": format!("echo out >> {argument}"),
            "sandbox_permissions": "danger-full-access", "justification": "The file is outside the project."})),
        ("ESCALATE", _) => say("I tried."),
        // The access, the folder and the command.
        ("ACCESS", 0) => {
            let [access, folder, command] = argument.splitn(3, ' ').collect::<Vec<_>>()[..] else { panic!("{argument}") };
            call("bash", json!({"description": "Try it", "command": command, "workdir": folder,
                "sandbox_permissions": access, "justification": "The sandbox refused it."}))
        }
        ("ACCESS", _) => say("I tried."),
        ("GREP", 0) => call("grep", json!({"pattern": argument})),
        ("GREP", _) => say("I looked."),
        ("SEARCH", 0) => call("web_search", json!({"queries": [argument]})),
        ("SEARCH", _) => say("I searched."),
        // The model forgets what the command is for.
        ("BARE", 0) => call("bash", json!({"command": argument})),
        ("BARE", 1) => call("bash", json!({"command": argument, "description": " "})),
        ("BARE", _) => say("Both ran."),
        ("GOAL", 0) => call("create_goal", json!({"objective": "SCENE-ROUND of the notes", "max_goal_rounds": 1})),
        ("GOAL", _) => say("I begin."),
        ("ROUND", _) => say("One step is done."),
        ("WAIT", _) => Next::KeepTalking,
        // A command that does not end when it is asked to.
        ("SLOW", _) => bash("trap '' TERM; while :; do sleep 1; done"),
        ("PAUSE", 0) => bash("sleep 2; echo waited"),
        ("PAUSE", _) => say("Nothing changed."),
        ("STEER", _) => say("Changed direction."),
        ("PLAN", _) if step == 1 && results(since).concat().contains("b.txt") => call("exit_plan_mode", json!({"plan": "# Plan\n\n1. Add b.txt"})),
        ("PLAN", 0) => call("exit_plan_mode", json!({"plan": "# Plan\n\n1. Add a.txt"})),
        ("PLAN", 1) => call("write", json!({"file_path": "a.txt", "content": "a\n"})),
        ("PLAN", _) => say("The plan is carried out."),
        ("QUESTION", 0) => call("ask_user_question", json!({"questions": [
            {"id": "color", "question": "Which color?", "header": "Color", "options": [{"label": "Red"}, {"label": "Blue"}]}]})),
        ("QUESTION", _) => {
            let chosen = ["Green", "Blue", "Red"].into_iter().find(|color| results(since).concat().contains(color)).unwrap_or("nothing");
            say(&format!("You chose {chosen}."))
        }
        ("HELPER", 0) => call("subagent", json!({"description": "Read the notes", "prompt": format!("SCENE-{argument}")})),
        ("HELPER", 1) => say("A helper is at work."),
        ("HELPER", _) => say("The helper is done."),
        // The main agent has a command of its own to wait for meanwhile.
        ("BESIDE", 0) => call("subagent", json!({"description": "Read the notes", "prompt": "SCENE-WAIT"})),
        ("BESIDE", 1) => bash("sleep 60"),
        ("BESIDE", _) => say("Both are done."),
        // The same with a command left running, which is no work to keep.
        ("ASIDE", 0) => call("bash", json!({"description": "Leave it running", "run_in_background": true,
            "command": if argument.is_empty() { "sleep 600" } else { argument }})),
        ("ASIDE", 1) => bash("sleep 60"),
        ("ASIDE", _) => say("Both are done."),
        // The helper is told something while its command runs, and has not read it.
        ("UNREAD", 0) => call("subagent", json!({"description": "Read the notes", "prompt": "SCENE-RUN sleep 60"})),
        ("UNREAD", 1) => call("send_message", json!({"agent": "agent-1", "message": "SCENE-CHILD"})),
        ("UNREAD", 2) => say("A helper is at work."),
        ("UNREAD", _) => say("The helper is done."),
        // A checklist, and another agent that writes its own.
        ("LISTS", 0) => call("todo_write", json!({"todos": [{"content": "Ask another agent", "status": "in_progress"}]})),
        ("LISTS", 1) if argument == "subagent" => call("subagent", json!({"description": "Do the work", "prompt": "SCENE-WORK"})),
        ("LISTS", 1) => call("workflow", json!({
            "meta": {"name": "work", "description": "Do the work", "phases": [{"title": "Work", "detail": "Do it"}]},
            "script": "return await agent('SCENE-WORK', {label: 'worker'})"})),
        ("LISTS", _) => say("The other agent is asked."),
        // A command that ends wakes the main agent, while a workflow goes on.
        ("WOKEN", 0) => call("workflow", json!({
            "meta": {"name": "survey", "description": "Survey the notes", "phases": [{"title": "Look", "detail": "Read them"}]},
            "script": "return await agent('SCENE-SLOW', {label: 'reader'})", "run_in_background": true})),
        ("WOKEN", 1) => call("bash", json!({"description": "Leave it running", "command": "sleep 2", "run_in_background": true})),
        ("WOKEN", 2) => say("Both run on."),
        ("WOKEN", 3) => call("bash", json!({"description": "Write outside the project", "command": format!("echo out >> {argument}"),
            "sandbox_permissions": "danger-full-access", "justification": "The file is outside the project."})),
        ("WOKEN", _) => say("I tried."),
        // The helper is given more to do after it has ended.
        ("AGAIN", 0) => call("subagent", json!({"description": "Read the notes", "prompt": "SCENE-CHILD"})),
        ("AGAIN", 1 | 3) => say("A helper is at work."),
        ("AGAIN", 2) => call("send_message", json!({"agent": "agent-1", "message": "SCENE-CHILD"})),
        ("AGAIN", _) => say("The helper is done twice."),
        ("TELL", 0) => call("send_message", json!({"agent": argument, "message": "SCENE-CHILD"})),
        ("TELL", 1) => say("A helper is at work."),
        ("TELL", _) => say("The helper is done."),
        // What the user says to a helper, which the main agent hands over.
        ("RELAY", 0) => {
            let helper = everything.rsplit_once("your subagent (id ").and_then(|(_, rest)| rest.split_once(')')).expect("the id of a subagent").0;
            call("send_message", json!({"agent": helper, "message": "SCENE-CHILD"}))
        }
        ("RELAY", _) => say("The helper is told."),
        ("LEAVE", 0) => call("bash", json!({"description": "Leave it running", "command": argument, "run_in_background": true})),
        // The same with one that takes longer than it was given.
        ("OUTLAST", 0) => call("bash", json!({"description": "Take a while", "command": argument, "timeoutMs": 1000})),
        ("LEAVE" | "OUTLAST", 1) => say("It runs on."),
        ("LEAVE" | "OUTLAST", _) => say("It has ended."),
        ("CHILD", 0) => call("read", json!({"file_path": "notes.txt"})),
        ("CHILD", _) => say("The notes say one."),
        ("WORKFLOW", 0) => call("workflow", json!({
            "meta": {"name": "survey", "description": "Survey the notes", "phases": [{"title": "Look", "detail": "Read them"}]},
            "script": format!("phase('Look')\nconst read = await agent('SCENE-{}', {{label: 'notes reader', phase: 'Look'}})\nreturn read",
                if argument.is_empty() { "CHILD" } else { argument })})),
        ("WORKFLOW", _) => say("The survey is done."),
        ("SURVEY", 0) => call("workflow", json!({
            "meta": {"name": "survey", "description": "Survey the notes", "phases": [{"title": "Look", "detail": "Read them"}]},
            "script": "await agent('SCENE-WAIT', {label: 'first reader'})\nreturn await agent('SCENE-WAIT', {label: 'second reader'})",
            "run_in_background": argument == "background"})),
        ("SURVEY", 1) if argument == "background" => say("The survey runs on."),
        ("SURVEY", _) => say("The survey was stopped."),
        ("MCP", 0) => call("mcp__notes__look_up", json!({"topic": "tea"})),
        ("MCP", _) => say("The word is there."),
        ("FIND", 0) => call(tools.iter().find(|tool| tool.ends_with("search_chats")).expect("the search tool"), json!({"query": argument})),
        ("FIND", _) => {
            let found: Vec<Value> = results(since).iter().filter_map(|text| serde_json::from_str::<Value>(text).ok())
                .flat_map(|said| said["chats"].as_array().cloned().unwrap_or_default()).collect();
            let chats: Vec<Value> = found.iter().map(|chat| json!({"id": chat["id"], "reason": "It says so."})).collect();
            say(&json!({"chats": chats}).to_string())
        }
        ("RECALL", _) if everything.contains("marzipan") => say("You said marzipan."),
        ("RECALL", _) => say("I do not remember."),
        _ => say("Hello from DeepSeek."),
    }
}

fn answers(messages: &[Value]) -> usize {
    messages.iter().filter(|message| message["role"] == "assistant").count()
}

/// The words each tool answered with.
fn results(since: &[Value]) -> Vec<String> {
    since.iter().filter_map(|message| message["content"].as_array()).flatten()
        .filter(|block| block["type"] == "tool_result").map(|block| words(&block["content"])).collect()
}

fn refusal(status: u16) -> Value {
    let (kind, words) = match status {
        401 => ("authentication_error", "Authentication Fails, Your api key is invalid"),
        402 => ("invalid_request_error", "Insufficient Balance"),
        429 => ("rate_limit_error", "Rate limit reached"),
        _ => ("overloaded_error", "Service is too busy"),
    };
    json!({"error": {"type": kind, "message": words}})
}

fn platform(stream: TcpStream, data: Value) -> std::io::Result<()> {
    reply(stream, 200, &json!({"code": 0, "msg": "", "data": {"biz_code": 0, "biz_msg": "", "biz_data": data}}))
}

fn reply(mut stream: TcpStream, status: u16, body: &Value) -> std::io::Result<()> {
    let body = body.to_string();
    write!(stream, "HTTP/1.1 {status} -\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len())
}

fn page(mut stream: TcpStream, status: u16, html: &str) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 {status} -\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{html}", html.len())
}

fn redirect(mut stream: TcpStream, to: &str) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 302 -\r\nlocation: {to}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
}

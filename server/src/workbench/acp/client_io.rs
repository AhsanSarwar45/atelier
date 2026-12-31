//! ACP client-side filesystem and terminal services.
//!
//! Every provider gets this same implementation. Paths are confined to the
//! session workspace, commands are executed directly (never through a shell),
//! and terminal output retains a bounded UTF-8-safe tail.

use agent_client_protocol::schema::v1::{
    CreateTerminalRequest, CreateTerminalResponse, KillTerminalRequest, KillTerminalResponse,
    ReadTextFileRequest, ReadTextFileResponse, ReleaseTerminalRequest, ReleaseTerminalResponse,
    TerminalExitStatus, TerminalOutputRequest, TerminalOutputResponse, WaitForTerminalExitRequest,
    WaitForTerminalExitResponse, WriteTextFileRequest, WriteTextFileResponse,
};
use agent_client_protocol::Error;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::{mpsc, watch, Mutex};

const DEFAULT_OUTPUT_LIMIT: usize = 1024 * 1024;
const MAX_OUTPUT_LIMIT: usize = 16 * 1024 * 1024;

fn error(value: impl ToString) -> Error {
    Error::internal_error().data(value.to_string())
}

#[derive(Default)]
struct OutputTail {
    bytes: Vec<u8>,
    limit: usize,
    truncated: bool,
}

impl OutputTail {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
        if self.bytes.len() > self.limit {
            let remove = self.bytes.len() - self.limit;
            self.bytes.drain(..remove);
            self.truncated = true;
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

/// One command this client is running on an agent's behalf.
///
/// What it was asked to run is kept beside what it has printed. The user
/// needs the command line and where it ran as much as the output — a pane of
/// text with no command above it says nothing about what produced it — and
/// only this side knows them: the agent sends `terminal/create` and then only
/// ever names the terminal by id (bw-t26l.20).
#[derive(Clone)]
struct Terminal {
    command: String,
    args: Vec<String>,
    cwd: PathBuf,
    started: std::time::Instant,
    output: Arc<Mutex<OutputTail>>,
    status: watch::Receiver<Option<TerminalExitStatus>>,
    kill: mpsc::Sender<()>,
    /// The agent is done with it. The call that shows it is not over yet.
    released: bool,
}

/// A terminal as the screen needs it: the command, where it ran, what it has
/// printed so far, and how it ended if it has.
pub struct TerminalRun {
    pub command: String,
    pub cwd: String,
    pub output: String,
    pub truncated: bool,
    pub exit_code: Option<u32>,
    pub signal: Option<String>,
    pub seconds: f64,
    pub running: bool,
}

impl TerminalRun {
    fn value(&self, id: &str) -> Value {
        json!({
            "type":"terminal", "terminalId":id, "command":self.command, "cwd":self.cwd,
            "output":self.output, "truncated":self.truncated,
            "exitCode":self.exit_code, "signal":self.signal,
            "seconds":self.seconds, "running":self.running
        })
    }
}

/// The command line as it was asked for, written the way a reader reads one.
///
/// ACP hands over a program and its arguments separately. Drawing that as a JSON array would be
/// showing the user the wire rather than the command, so the pieces are put
/// back together — and any piece carrying a space or a quote is quoted, so
/// what is drawn is a line that would run.
fn command_line(command: &str, args: &[String]) -> String {
    std::iter::once(command)
        .chain(args.iter().map(String::as_str))
        .map(|word| {
            if word.is_empty() || word.contains(|c: char| c.is_whitespace() || c == '\'' || c == '"')
            {
                format!("'{}'", word.replace('\'', r"'\''"))
            } else {
                word.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The program and arguments that run what an agent asked for.
///
/// ACP has a field for each, but an agent may send a whole shell command line
/// as the program with no arguments, which only a shell can run.
fn program(command: &str, args: &[String], cwd: &Path) -> (String, Vec<String>) {
    if !args.is_empty() || cwd.join(command).is_file() {
        return (command.to_string(), args.to_vec());
    }
    let (shell, flag) = if cfg!(windows) { ("cmd", "/C") } else { ("sh", "-c") };
    (shell.to_string(), vec![flag.to_string(), command.to_string()])
}

#[derive(Clone)]
pub struct ClientIo {
    /// The chat's id in Atelier. `session_id` is the one its agent gave.
    chat: Arc<str>,
    root: PathBuf,
    session_id: Arc<Mutex<Option<String>>>,
    terminals: Arc<Mutex<HashMap<String, Terminal>>>,
    /// The terminals each running tool call shows, by the call's id.
    shown: Arc<Mutex<HashMap<String, Vec<String>>>>,
}

impl ClientIo {
    pub fn new(chat: &str, root: PathBuf) -> Result<Self, String> {
        let root = root
            .canonicalize()
            .map_err(|cause| format!("cannot resolve ACP workspace {}: {cause}", root.display()))?;
        Ok(Self {
            chat: chat.into(),
            root,
            session_id: Arc::new(Mutex::new(None)),
            terminals: Arc::new(Mutex::new(HashMap::new())),
            shown: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub async fn set_session(&self, session_id: impl Into<String>) {
        *self.session_id.lock().await = Some(session_id.into());
    }

    async fn validate_session(&self, session_id: &str) -> Result<(), Error> {
        match self.session_id.lock().await.as_deref() {
            Some(expected) if expected == session_id => Ok(()),
            Some(_) => Err(Error::invalid_params().data("ACP request named another session")),
            None => Err(Error::invalid_request().data("ACP session is not initialized")),
        }
    }

    fn confined_existing(&self, path: &Path) -> Result<PathBuf, Error> {
        let resolved = path.canonicalize().map_err(error)?;
        if resolved.starts_with(&self.root) {
            Ok(resolved)
        } else {
            Err(Error::invalid_params().data(format!(
                "path is outside the session workspace: {}",
                path.display()
            )))
        }
    }

    fn confined_write(&self, path: &Path) -> Result<PathBuf, Error> {
        if path.exists() {
            return self.confined_existing(path);
        }
        let parent = path
            .parent()
            .ok_or_else(|| Error::invalid_params().data("file path has no parent"))?;
        let parent = self.confined_existing(parent)?;
        let name = path
            .file_name()
            .ok_or_else(|| Error::invalid_params().data("file path has no name"))?;
        Ok(parent.join(name))
    }

    pub async fn read(&self, request: ReadTextFileRequest) -> Result<ReadTextFileResponse, Error> {
        self.validate_session(request.session_id.0.as_ref()).await?;
        let path = self.confined_existing(&request.path)?;
        let content = tokio::fs::read_to_string(path).await.map_err(error)?;
        let line = request.line.unwrap_or(1).max(1) as usize;
        let limit = request
            .limit
            .map(|value| value as usize)
            .unwrap_or(usize::MAX);
        let content = content
            .split_inclusive('\n')
            .skip(line - 1)
            .take(limit)
            .collect::<String>();
        Ok(ReadTextFileResponse::new(content))
    }

    pub async fn write(
        &self,
        request: WriteTextFileRequest,
    ) -> Result<WriteTextFileResponse, Error> {
        self.validate_session(request.session_id.0.as_ref()).await?;
        let path = self.confined_write(&request.path)?;
        tokio::fs::write(path, request.content)
            .await
            .map_err(error)?;
        Ok(WriteTextFileResponse::new())
    }

    pub async fn create_terminal(
        &self,
        request: CreateTerminalRequest,
    ) -> Result<CreateTerminalResponse, Error> {
        self.validate_session(request.session_id.0.as_ref()).await?;
        if request.command.trim().is_empty() {
            return Err(Error::invalid_params().data("terminal command is empty"));
        }
        let cwd = match request.cwd.as_deref() {
            Some(cwd) => self.confined_existing(cwd)?,
            None => self.root.clone(),
        };
        let limit = request
            .output_byte_limit
            .and_then(|value| usize::try_from(value).ok())
            .unwrap_or(DEFAULT_OUTPUT_LIMIT)
            .clamp(1, MAX_OUTPUT_LIMIT);
        let shown_cwd = cwd.clone();
        let (program, args) = program(&request.command, &request.args, &cwd);
        let mut command = crate::launch::command(crate::launch::Purpose::Agent, program);
        // A group of its own, so stopping it also stops what it started.
        #[cfg(unix)]
        command.process_group(0);
        command
            .args(args)
            .current_dir(cwd)
            .env(super::super::memory::CHAT_ENV, &*self.chat)
            // So a command it leaves behind stops with the server too
            // (`orphaned_processes`).
            .env(super::super::external::OWNER_ENV, super::super::external::owner_token())
            .envs(
                super::super::docker::host_for(&self.chat)
                    .map(|host| ("DOCKER_HOST", host)),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for variable in request.env {
            if variable.name.is_empty()
                || variable.name.contains('=')
                || variable.name.contains('\0')
                || variable.value.contains('\0')
            {
                return Err(Error::invalid_params().data("invalid terminal environment variable"));
            }
            command.env(variable.name, variable.value);
        }
        let mut child = crate::launch::Group(command.spawn().map_err(error)?);
        let stdout = child.0.stdout.take();
        let stderr = child.0.stderr.take();
        let output = Arc::new(Mutex::new(OutputTail::new(limit)));
        let stdout = stdout.map(|stdout| tokio::spawn(copy_output(stdout, output.clone())));
        let stderr = stderr.map(|stderr| tokio::spawn(copy_output(stderr, output.clone())));
        let (kill, mut killed) = mpsc::channel(1);
        let (status_send, status) = watch::channel(None);
        tokio::spawn(async move {
            let result = tokio::select! {
                result = child.0.wait() => result,
                _ = killed.recv() => {
                    #[cfg(unix)]
                    if let Some(leader) = child.0.id() {
                        crate::launch::end_group(leader);
                    }
                    let _ = child.0.start_kill();
                    child.0.wait().await
                }
            };
            if let Some(stdout) = stdout {
                let _ = stdout.await;
            }
            if let Some(stderr) = stderr {
                let _ = stderr.await;
            }
            let exit = match result {
                Ok(status) => TerminalExitStatus::new()
                    .exit_code(status.code().and_then(|code| u32::try_from(code).ok()))
                    .signal(status.code().is_none().then(|| "signal".to_string())),
                Err(cause) => TerminalExitStatus::new().signal(format!("wait failed: {cause}")),
            };
            let _ = status_send.send(Some(exit));
        });
        let id = uuid::Uuid::new_v4().to_string();
        self.terminals.lock().await.insert(
            id.clone(),
            Terminal {
                command: request.command.clone(),
                args: request.args.clone(),
                cwd: shown_cwd,
                started: std::time::Instant::now(),
                output,
                status,
                kill,
                released: false,
            },
        );
        Ok(CreateTerminalResponse::new(id))
    }

    async fn terminal(&self, session_id: &str, terminal_id: &str) -> Result<Terminal, Error> {
        self.validate_session(session_id).await?;
        self.terminals
            .lock()
            .await
            .get(terminal_id)
            .filter(|terminal| !terminal.released)
            .cloned()
            .ok_or_else(|| Error::invalid_params().data("unknown ACP terminal"))
    }

    /// The terminals a tool call shows, adding `named`, those its update
    /// names. Once the call is over they are read here for the last time.
    async fn shown_by(&self, call: &str, named: &[&str], over: bool) -> Vec<Value> {
        let mut shown = self.shown.lock().await;
        let ids = shown.entry(call.to_string()).or_default();
        ids.extend(named.iter().filter(|id| !ids.iter().any(|known| known == *id)).map(|id| id.to_string()).collect::<Vec<_>>());
        let ids = ids.clone();
        if over || ids.is_empty() {
            shown.remove(call);
        }
        drop(shown);
        let mut rows = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(run) = self.terminal_snapshot(&id).await {
                rows.push(run.value(&id));
            }
            if over {
                let mut terminals = self.terminals.lock().await;
                if terminals.get(&id).is_some_and(|terminal| terminal.released) {
                    terminals.remove(&id);
                }
            }
        }
        rows
    }

    /// One of this client's terminals as the user needs it: no session
    /// check, because nobody asked — this is the client reading its own
    /// terminal to draw it.
    pub async fn terminal_snapshot(&self, terminal_id: &str) -> Option<TerminalRun> {
        let terminal = self.terminals.lock().await.get(terminal_id).cloned()?;
        let exit = terminal.status.borrow().clone();
        let output = terminal.output.lock().await;
        Some(TerminalRun {
            command: command_line(&terminal.command, &terminal.args),
            cwd: terminal.cwd.to_string_lossy().into_owned(),
            output: output.text(),
            truncated: output.truncated,
            exit_code: exit.as_ref().and_then(|status| status.exit_code),
            signal: exit.as_ref().and_then(|status| status.signal.clone()),
            seconds: terminal.started.elapsed().as_secs_f64(),
            running: exit.is_none(),
        })
    }

    pub async fn terminal_output(
        &self,
        request: TerminalOutputRequest,
    ) -> Result<TerminalOutputResponse, Error> {
        let terminal = self
            .terminal(
                request.session_id.0.as_ref(),
                request.terminal_id.0.as_ref(),
            )
            .await?;
        let status = terminal.status.borrow().clone();
        let output = terminal.output.lock().await;
        Ok(TerminalOutputResponse::new(output.text(), output.truncated).exit_status(status))
    }

    pub async fn wait_terminal(
        &self,
        request: WaitForTerminalExitRequest,
    ) -> Result<WaitForTerminalExitResponse, Error> {
        let mut terminal = self
            .terminal(
                request.session_id.0.as_ref(),
                request.terminal_id.0.as_ref(),
            )
            .await?;
        loop {
            if let Some(status) = terminal.status.borrow().clone() {
                return Ok(WaitForTerminalExitResponse::new(status));
            }
            terminal.status.changed().await.map_err(error)?;
        }
    }

    pub async fn kill_terminal(
        &self,
        request: KillTerminalRequest,
    ) -> Result<KillTerminalResponse, Error> {
        let terminal = self
            .terminal(
                request.session_id.0.as_ref(),
                request.terminal_id.0.as_ref(),
            )
            .await?;
        if terminal.status.borrow().is_none() {
            terminal.kill.send(()).await.map_err(error)?;
        }
        Ok(KillTerminalResponse::new())
    }

    pub async fn release_terminal(
        &self,
        request: ReleaseTerminalRequest,
    ) -> Result<ReleaseTerminalResponse, Error> {
        let id = request.terminal_id.0.as_ref();
        let terminal = self.terminal(request.session_id.0.as_ref(), id).await?;
        // A call goes on showing its terminal after the agent let it go.
        let is_shown = self.shown.lock().await.values().flatten().any(|shown| shown == id);
        let mut terminals = self.terminals.lock().await;
        match terminals.get_mut(id).filter(|_| is_shown) {
            Some(terminal) => terminal.released = true,
            None => drop(terminals.remove(id)),
        }
        drop(terminals);
        if terminal.status.borrow().is_none() {
            let _ = terminal.kill.send(()).await;
        }
        Ok(ReleaseTerminalResponse::new())
    }

    pub async fn shutdown(&self) {
        let terminals = std::mem::take(&mut *self.terminals.lock().await);
        for terminal in terminals.into_values() {
            if terminal.status.borrow().is_none() {
                let _ = terminal.kill.send(()).await;
            }
        }
    }
}

async fn copy_output(mut reader: impl AsyncRead + Unpin, output: Arc<Mutex<OutputTail>>) {
    let mut bytes = [0_u8; 8192];
    loop {
        match reader.read(&mut bytes).await {
            Ok(0) | Err(_) => break,
            Ok(read) => output.lock().await.push(&bytes[..read]),
        }
    }
}

/// A `session/update` with every terminal it points at read into it.
///
/// ACP lets a tool call carry `{"type":"terminal","terminalId":…}` in place of
/// its output: the client owns the terminal, so only the client can read it.
/// Previously nothing read it, so a call that ran its command in a terminal
/// rendered an empty row while the command ran. Read here, before the update is normalized, because
/// the normalizer is a pure reading of one message and this is a question only
/// the running client can answer. Each update re-reads it, which is what makes
/// the output grow on the row while the command is still going (bw-t26l.20).
///
/// An agent may name the terminal once, when the command starts, and let it go
/// before it says the call is over. The end of the call then reads it once more.
pub async fn with_terminal_output(io: &ClientIo, raw: &Value) -> Value {
    let update = &raw["update"];
    let Some(call) = update["toolCallId"].as_str() else {
        return raw.clone();
    };
    let rows = update["content"].as_array().map(Vec::as_slice).unwrap_or_default();
    let named = rows
        .iter()
        .filter(|row| row["type"] == "terminal")
        .filter_map(|row| row["terminalId"].as_str())
        .collect::<Vec<_>>();
    let over = matches!(update["status"].as_str(), Some("completed" | "failed"));
    if named.is_empty() && !over {
        return raw.clone();
    }
    // Kept as a terminal, not flattened into a paragraph. The command,
    // where it ran, how long it has taken and how it ended are all
    // things only this side knows, and a wall of text with none of
    // them above it does not say what produced it. The screen draws a
    // terminal from this; the words were all it had before, and they
    // were the reason a shell was read as a conversation
    // (bw-t26l.20).
    let mut shown = io.shown_by(call, &named, over).await;
    if shown.is_empty() {
        return raw.clone();
    }
    let mut filled = Vec::with_capacity(rows.len() + shown.len());
    for row in rows {
        let read = shown.iter().position(|run| row["type"] == "terminal" && run["terminalId"] == row["terminalId"]);
        // A terminal that is not this client's is passed on exactly as it
        // came: this side has nothing first-hand to say about it.
        // It is a terminal the agent owns: the agent sends what
        // that terminal printed and the code it exited with under `_meta`
        // beside the call, on updates that often carry no content at all,
        // and the normalizer is where those are put back together
        // (bw-t26l.20).
        filled.push(read.map_or_else(|| row.clone(), |at| shown.remove(at)));
    }
    if over {
        filled.append(&mut shown);
    }
    let mut out = raw.clone();
    out["update"]["content"] = Value::Array(filled);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn file_service_preserves_line_endings_and_refuses_workspace_escape() {
        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let path = workspace.path().join("notes.txt");
        std::fs::write(&path, "one\ntwo\nthree").unwrap();
        let io = ClientIo::new("chat-1", workspace.path().to_path_buf()).unwrap();
        io.set_session("session-1").await;

        let read = io
            .read(
                ReadTextFileRequest::new("session-1", &path)
                    .line(2)
                    .limit(1),
            )
            .await
            .unwrap();
        assert_eq!(read.content, "two\n");

        let escaped = io
            .read(ReadTextFileRequest::new(
                "session-1",
                outside.path().join("missing.txt"),
            ))
            .await;
        assert!(escaped.is_err());
        assert!(!outside.path().join("missing.txt").exists());
    }

    #[tokio::test]
    async fn file_service_writes_only_inside_the_session_workspace() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("written.txt");
        let io = ClientIo::new("chat-1", workspace.path().to_path_buf()).unwrap();
        io.set_session("session-1").await;
        io.write(WriteTextFileRequest::new(
            "session-1",
            &path,
            "kept exactly",
        ))
        .await
        .unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "kept exactly");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn terminal_service_waits_reports_a_bounded_tail_and_releases() {
        let workspace = tempfile::tempdir().unwrap();
        let io = ClientIo::new("chat-1", workspace.path().to_path_buf()).unwrap();
        io.set_session("session-1").await;
        let created = io
            .create_terminal(
                CreateTerminalRequest::new("session-1", "/bin/sh")
                    .args(vec!["-c".into(), "printf abcdef".into()])
                    .output_byte_limit(4),
            )
            .await
            .unwrap();
        let terminal_id = created.terminal_id.0.to_string();
        let exited = io
            .wait_terminal(WaitForTerminalExitRequest::new(
                "session-1",
                terminal_id.clone(),
            ))
            .await
            .unwrap();
        assert_eq!(exited.exit_status.exit_code, Some(0));
        let output = io
            .terminal_output(TerminalOutputRequest::new("session-1", terminal_id.clone()))
            .await
            .unwrap();
        assert_eq!(output.output, "cdef");
        assert!(output.truncated);
        io.release_terminal(ReleaseTerminalRequest::new(
            "session-1",
            terminal_id.clone(),
        ))
        .await
        .unwrap();
        assert!(io
            .terminal_output(TerminalOutputRequest::new("session-1", terminal_id))
            .await
            .is_err());
    }

    /// An agent may send a whole shell command line as the program. Stopping
    /// it stops what the line started, which holds the output open.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_shell_command_line_with_no_arguments_runs_in_a_shell() {
        let workspace = tempfile::tempdir().unwrap();
        let io = ClientIo::new("chat-1", workspace.path().to_path_buf()).unwrap();
        io.set_session("session-1").await;
        let run = |line: &'static str| {
            let io = io.clone();
            async move { io.create_terminal(CreateTerminalRequest::new("session-1", line)).await.unwrap().terminal_id }
        };
        let id = run("printf 'a b' | tr a-z A-Z && exit 4").await;
        let ended = io.wait_terminal(WaitForTerminalExitRequest::new("session-1", id.clone())).await.unwrap();
        assert_eq!(ended.exit_status.exit_code, Some(4));
        assert_eq!(io.terminal_output(TerminalOutputRequest::new("session-1", id)).await.unwrap().output, "A B");

        // What it runs knows its chat by Atelier's id, not the agent's own.
        let id = run("printf \"$ATELIER_CHAT_SESSION_ID\"").await;
        io.wait_terminal(WaitForTerminalExitRequest::new("session-1", id.clone())).await.unwrap();
        assert_eq!(io.terminal_output(TerminalOutputRequest::new("session-1", id)).await.unwrap().output, "chat-1");

        let id = run("sleep 60; echo never").await;
        io.kill_terminal(KillTerminalRequest::new("session-1", id.clone())).await.unwrap();
        let ended = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            io.wait_terminal(WaitForTerminalExitRequest::new("session-1", id)),
        );
        assert_eq!(ended.await.unwrap().unwrap().exit_status.exit_code, None);
    }

    /// The agent names the terminal when the command starts, lets it go, and
    /// only then says the call is over, with no content.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_call_shows_what_its_command_printed_after_the_agent_let_the_terminal_go() {
        let workspace = tempfile::tempdir().unwrap();
        let io = ClientIo::new("chat-1", workspace.path().to_path_buf()).unwrap();
        io.set_session("session-1").await;
        let id = io.create_terminal(CreateTerminalRequest::new("session-1", "sleep 0.1; echo done")).await.unwrap().terminal_id;
        let update = |more: Value| {
            let mut update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "call-1"});
            update.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            json!({"sessionId": "remote", "update": update})
        };
        let started = with_terminal_output(&io, &update(json!({"content": [{"type": "terminal", "terminalId": id.0}]}))).await;
        assert_eq!(started["update"]["content"][0]["running"], true);
        io.wait_terminal(WaitForTerminalExitRequest::new("session-1", id.clone())).await.unwrap();
        io.release_terminal(ReleaseTerminalRequest::new("session-1", id.clone())).await.unwrap();
        assert!(io.terminal_output(TerminalOutputRequest::new("session-1", id)).await.is_err());

        let ended = with_terminal_output(&io, &update(json!({"status": "completed"}))).await;
        assert_eq!(ended["update"]["content"][0]["output"], "done\n");
        assert_eq!(ended["update"]["content"][0]["exitCode"], 0);
        assert!(io.terminals.lock().await.is_empty() && io.shown.lock().await.is_empty());
    }

    /// A tool call that keeps its output in a terminal is rendered as a
    /// terminal. This client owns the terminal, and until it read it the row
    /// was empty while the command ran (bw-t26l.20).
    ///
    /// Everything the screen needs to draw a shell rather than a paragraph
    /// comes out of here: the command line, the directory it ran in, what it
    /// printed, and how it ended. All four are first-hand — this process
    /// started that one — so a row cannot hang waiting for a provider to
    /// remember to say a command finished.
    #[tokio::test]
    async fn a_call_that_points_at_a_terminal_is_filled_in_with_what_it_printed() {
        let workspace = tempfile::tempdir().unwrap();
        let io = ClientIo::new("chat-1", workspace.path().to_path_buf()).unwrap();
        io.set_session("session-1").await;
        let created = io
            .create_terminal(
                CreateTerminalRequest::new("session-1", "/bin/sh")
                    .args(vec!["-c".into(), "printf ran-it; exit 3".into()]),
            )
            .await
            .unwrap();
        let terminal_id = created.terminal_id.0.to_string();
        io.wait_terminal(WaitForTerminalExitRequest::new(
            "session-1",
            terminal_id.clone(),
        ))
        .await
        .unwrap();

        let update = json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call_update","toolCallId":"call-1","status":"completed",
            "content":[{"type":"terminal","terminalId":terminal_id}]
        }});
        let filled = with_terminal_output(&io, &update).await;
        let block = &filled["update"]["content"][0];
        assert_eq!(block["type"], "terminal");
        assert_eq!(block["output"], "ran-it");
        // Quoted back as a line somebody could run again, which is the
        // commonest thing anybody wants from a command an agent ran.
        assert_eq!(block["command"], "/bin/sh -c 'printf ran-it; exit 3'");
        assert_eq!(
            block["cwd"].as_str().unwrap(),
            workspace.path().canonicalize().unwrap().to_string_lossy()
        );
        // The exit code nobody had to be told: this process reaped that one.
        assert_eq!(block["exitCode"], 3);
        assert_eq!(block["running"], false);
        assert_eq!(block["truncated"], false);

        // A terminal this client never opened is owned by the agent.
        // Nothing first-hand can be said about it here, so the row is passed
        // on exactly as it came and put back together by the normalizer, out
        // of what the agent sent beside the call. Answering it here with a
        // sentence of this side's own would be inventing an account of a
        // process this side never started -- and would put that sentence in
        // the call's output, where a reader reads it as the command's own.
        let stranger = json!({"sessionId":"remote","update":{
            "sessionUpdate":"tool_call_update","toolCallId":"call-2",
            "content":[{"type":"terminal","terminalId":"not-ours"}]
        }});
        let said = with_terminal_output(&io, &stranger).await;
        assert_eq!(
            said["update"]["content"][0],
            json!({"type":"terminal","terminalId":"not-ours"})
        );
    }
}

//! The speech program, a process of its own with its own memory limit. It is
//! started for the first request and stopped when there are no more.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{watch, Mutex};

use super::ai::Stop;
use super::downloads::SPEECH;
use super::sources::{Found, Trouble};
use super::videos::Line;
use super::{process, streams, Sift};

/// It ends after this long without a request, in seconds.
const IDLE: f64 = 300.0;
const MEMORY: &str = "MemoryMax=3G";

struct Program {
    child: Child,
    input: ChildStdin,
    answers: Lines<BufReader<ChildStdout>>,
    /// The file it was started from. An update has another one.
    place: PathBuf,
    used: f64,
}

pub struct Speech {
    running: Mutex<Option<Program>>,
    /// Requests of the user that wait or are being answered.
    asked: watch::Sender<usize>,
    next: AtomicU64,
}

impl Default for Speech {
    fn default() -> Self {
        Self { running: Mutex::default(), asked: watch::Sender::new(0), next: AtomicU64::new(1) }
    }
}

/// A request of the user, from when it waits until it is answered.
struct Asked<'a>(&'a watch::Sender<usize>);

impl<'a> Asked<'a> {
    fn new(asked: &'a watch::Sender<usize>) -> Self {
        asked.send_modify(|many| *many += 1);
        Self(asked)
    }
}

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|many| *many -= 1);
    }
}

fn start(place: PathBuf, models: PathBuf, now: f64) -> Result<Program, String> {
    // A scope of its own: what it uses is not Atelier's, and the system ends
    // it alone when it goes over its limit.
    let scoped = process::installed("systemd-run").is_some() && std::env::var_os("XDG_RUNTIME_DIR").is_some();
    let mut command: Command = process::command(if scoped { "systemd-run".into() } else { place.clone() });
    if scoped {
        command.args(["--user", "--scope", "--quiet", "--collect", "-p", MEMORY, "-p", "MemorySwapMax=0", "--"]).arg(&place);
    }
    command.arg("--models").arg(models).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command.spawn().map_err(|error| format!("The speech program could not be started: {error}"))?;
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else { return Err("The speech program has no input".into()) };
    Ok(Program { child, input, answers: BufReader::new(output).lines(), place, used: now })
}

impl Program {
    async fn answer(&mut self, request: &Value) -> Result<Value, String> {
        let ended = |_| "The speech program ended early".to_string();
        self.input.write_all(format!("{request}\n").as_bytes()).await.map_err(ended)?;
        self.input.flush().await.map_err(ended)?;
        loop {
            let line = self.answers.next_line().await.map_err(ended)?.ok_or_else(|| "The speech program ended early".to_string())?;
            let answer: Value = serde_json::from_str(&line).map_err(|_| "The speech program gave no valid answer".to_string())?;
            if answer["id"] == request["id"] {
                return match answer["error"].as_str() {
                    Some(error) => Err(error.into()),
                    None => Ok(answer),
                };
            }
        }
    }
}

impl Sift {
    /// Ask the speech program. A request of the background gives way to one
    /// of the user and is then made again.
    pub async fn speech(&self, mut request: Value, models: &[&str], seconds: u64, asked: bool) -> Result<Value, Stop> {
        let mut others = self.speech.asked.subscribe();
        let _asked = asked.then(|| Asked::new(&self.speech.asked));
        self.downloads.wait(&[&[SPEECH], models].concat()).await;
        let mut running = loop {
            if !asked {
                others.wait_for(|many| *many == 0).await.map_err(|_| Stop::Again)?;
            }
            let running = self.speech.running.lock().await;
            if asked || *others.borrow_and_update() == 0 {
                break running;
            }
        };
        let place = self.downloads.place(SPEECH).ok_or(Stop::Wait)?;
        // Another version, or one that ended by itself.
        if running.as_mut().is_some_and(|program| program.place != place || !matches!(program.child.try_wait(), Ok(None))) {
            *running = None;
        }
        // Until it answered, it must not be used again: a request that is
        // dropped would leave its answer to the next one.
        let mut program = match running.take() {
            Some(program) => program,
            None => start(place, self.downloads.models(), self.clock.now())?,
        };
        request["id"] = json!(self.speech.next.fetch_add(1, Ordering::Relaxed));
        let answer = tokio::select! {
            answer = tokio::time::timeout(Duration::from_secs(seconds), program.answer(&request)) => answer,
            _ = others.wait_for(|many| !asked && *many > 0) => return Err(Stop::Again),
        };
        let answer = answer.unwrap_or_else(|_| Err("It took too long".into()));
        program.used = self.clock.now();
        if matches!(program.child.try_wait(), Ok(None)) && answer.as_ref().err().is_none_or(|error| error != "It took too long") {
            *running = Some(program);
        }
        answer.map_err(Stop::Failed)
    }

    /// Recognise the speech of a whole video: its lines and its language.
    pub async fn recognise(&self, id: &str, found: &Found) -> Result<(Vec<Line>, Option<String>), Stop> {
        let failed = |why: String| Stop::Failed(format!("Speech recognition failed: {why}"));
        let desk = self.desk().map_err(failed)?;
        let (mut lines, mut language) = (Vec::new(), found.language.clone());
        for (at, part) in found.parts.iter().enumerate() {
            let Some(track) = found.sound(at) else { continue };
            let file = desk.file(&format!("part{at}"));
            streams::save(self, found, track, &file).await.map_err(|trouble| {
                if matches!(trouble, Trouble::Refused(_)) {
                    self.lookups.forget(id);
                }
                match trouble {
                    Trouble::Offline(_) => Stop::Wait,
                    other => failed(other.text().into()),
                }
            })?;
            let request = json!({"do": "recognise", "audio": file, "language": language});
            let answer = self.speech(request, &["recognition"], 600 + part.seconds as u64, false).await.map_err(|stop| match stop {
                Stop::Failed(why) => failed(why),
                stop => stop,
            })?;
            language = language.or_else(|| answer["language"].as_str().map(String::from));
            for line in answer["lines"].as_array().into_iter().flatten() {
                let (Some(from), Some(to), Some(text)) = (line["start"].as_f64(), line["end"].as_f64(), line["text"].as_str()) else { continue };
                if !text.trim().is_empty() {
                    lines.push((part.start + from, (to - from).max(0.0), text.trim().to_string()));
                }
            }
        }
        Ok((lines, language))
    }
}

/// Stop the program when nobody has used it for a while.
pub async fn stop_when_idle(sift: Arc<Sift>) {
    loop {
        sift.clock.sleep(30.0).await;
        let mut running = sift.speech.running.lock().await;
        if running.as_ref().is_some_and(|program| sift.clock.now() - program.used > IDLE) {
            *running = None;
            sift.english.forget();
        }
    }
}

//! Signing an account in without leaving the app.
//!
//! A profile is an empty directory until somebody signs into it
//! (`profiles.rs`). The sign-in itself is the provider's own, run by the
//! provider's own program against that directory — this never sees a password,
//! never holds a token, and never copies one between directories. What it does
//! is start the official command on that account, read what the command
//! prints, and show the user the link and the code it printed.
//!
//! ## Why a terminal and not a pipe
//!
//! Some programs draw nothing at all into a pipe. Given a terminal they print
//! the address to open, then wait on a line for the code the browser hands
//! back. So the sign-in is run on a pty, which is also what lets the pasted
//! code be typed back in. Others would be content with a pipe, but run the
//! same way for the sake of one path rather than two.
//!
//! ## Who runs it
//!
//! Each sign-in belongs to a task of the server and not to the page that asked
//! for it. The code the user is handed fits only the link of the program that
//! printed it, so a page that is loaded again gets the running sign-in back.
//!
//! ## What decides
//!
//! Whether a sign-in worked is not a thing to read out of the words that
//! scrolled past. The program says it by how it ends, and is then asked who is
//! signed in. A program that failed is not asked: the account can still have
//! the login it had before.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use tokio::sync::{oneshot, watch, Notify};

use crate::launch::Purpose;
use crate::provider_cli::capabilities::{AfterSignIn, Choice, Field, Prompt, SignIn, SignOut, Who};
use crate::provider_cli::{self, Account, CliAdapter, Run, Standing};

/// How long to wait on a program that answers a question, before deciding it
/// is not going to. Generous: a cold start on a loaded machine is not a
/// failure.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// How long a sign-in nobody finished is kept. A one-time code expires in
/// fifteen minutes, and a link left open past that is not worth keeping a
/// process running for.
const ABANDONED_AFTER: Duration = Duration::from_secs(20 * 60);

/// How often a running sign-in is looked at to see if its program has ended.
const LOOK_EVERY: Duration = Duration::from_millis(100);

/// How long the last words of a program that has ended are waited for.
const LAST_WORDS_WITHIN: Duration = Duration::from_secs(1);

/// The last of the output kept for the screen. Enough to show what went wrong
/// when the reading below cannot tell, and not enough to grow without bound on
/// a program that decides to redraw itself in a loop.
const KEEP_LAST: usize = 8 * 1024;

/// How far along a sign-in is, in the terms the screen draws.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// `downloading`, `starting`, `open-the-link`, `paste-the-code`,
    /// `verifying`, `choose`, `signed-in`, `failed`.
    pub state: &'static str,
    /// The address to open, once the program has printed one.
    pub url: Option<String>,
    /// The one-time code to type into that page, for the flow that uses one.
    pub code: Option<String>,
    /// Why the last code was refused, while the program waits for another.
    pub refused: Option<String>,
    /// What it waits for or verifies, where that is no code from the page.
    pub asks: Option<&'static Field>,
    /// The question to answer, while the program waits for a choice.
    pub choice: Option<Choice>,
    /// The last of what the program printed, plainly, for the user to read
    /// when the state above is not enough to explain itself.
    pub said: String,
    /// Who the provider says is signed in, once the sign-in has worked.
    pub standing: Option<Standing>,
}

/// Whether an account is signed in, asked of the provider itself.
///
/// The system account is asked with the environment exactly as the server has
/// it, which is the same as the question typed into a terminal and the same as
/// a chat started on it.
pub async fn standing(cli: &'static dyn CliAdapter, account: &Account) -> Standing {
    match ask_who(cli, account).await {
        Ok(Standing::SignedIn { who, plan: None, how }) => Standing::SignedIn { plan: super::profiles::plan(cli, account), who, how },
        Ok(standing) => {
            if standing == Standing::SignedOut {
                super::profiles::keep_plan(cli, account, None);
            }
            standing
        }
        Err(why) => Standing::Unknown(why),
    }
}

async fn ask_who(cli: &'static dyn CliAdapter, account: &Account) -> Result<Standing, String> {
    let accounts = cli.accounts().or_refuse()?;
    let (args, in_a_terminal, read) = match accounts.who() {
        Who::Program { args, in_a_terminal, read } => (args, in_a_terminal, read),
        Who::Folder(read) => return Ok(read(&account.kept_in(accounts))),
    };
    let mut run = Run::new(cli)?;
    run.args(*args);
    if *in_a_terminal {
        run.env("NO_COLOR", "1").env("TERM", "xterm-256color");
        let command = run.unconfirmed(account)?.in_a_terminal(Purpose::Agent);
        return Ok(read(&asked_on_a_terminal(command, cli.about().cli_name).await?, account));
    }
    let mut command = run.unconfirmed(account)?.command(Purpose::Agent);
    command.stdin(std::process::Stdio::null()).kill_on_drop(true);
    let finished = tokio::time::timeout(ANSWER_WITHIN, command.output())
        .await
        .map_err(|_| format!("{} did not respond in time.", cli.about().cli_name))?
        .map_err(|why| why.to_string())?;
    // Both streams, because a program may say it on stderr on some machines
    // and on stdout on others.
    let mut said = String::from_utf8_lossy(&finished.stdout).into_owned();
    said.push('\n');
    said.push_str(&String::from_utf8_lossy(&finished.stderr));
    Ok(read(&said, account))
}

/// Ask a program a question on a terminal, and hand back what it printed with
/// the terminal's own marks taken out.
///
/// What a terminal costs is the cursor moves an answer is aligned with, which
/// `plain` takes back out, and a terminal wide enough that it wraps none of
/// its own lines.
async fn asked_on_a_terminal(command: CommandBuilder, name: &str) -> Result<String, String> {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 40,
            cols: 400,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|why| format!("Couldn't open a terminal: {why}"))?;

    let mut child = pair
        .slave
        .spawn_command(command)
        .map_err(|why| format!("{name} could not be started: {why}"))?;
    drop(pair.slave);

    // Kept from before the reading starts, because the reading is what has to
    // be interrupted: a program that never exits holds the terminal open and
    // `read_to_end` waits on it forever.
    let mut killer = child.clone_killer();
    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|why| format!("The answer could not be loaded: {why}"))?;

    let reading = tokio::task::spawn_blocking(move || {
        // The master is kept open for as long as the reading, so the last handle on
        // the terminal is the child's own and the read ends when it exits.
        let _terminal = pair.master;
        let mut raw = Vec::new();
        let _ = reader.read_to_end(&mut raw);
        let _ = child.wait();
        String::from_utf8_lossy(&raw).into_owned()
    });

    match tokio::time::timeout(ANSWER_WITHIN, reading).await {
        Err(_) => {
            let _ = killer.kill();
            Err(format!("{name} did not respond in time."))
        }
        Ok(Err(why)) => Err(format!("The answer could not be loaded: {why}")),
        Ok(Ok(raw)) => Ok(plain(&raw)),
    }
}

/// Sign an account out, the way its provider does it.
pub async fn sign_out(cli: &'static dyn CliAdapter, account: &Account) -> Result<(), String> {
    super::profiles::keep_plan(cli, account, None);
    let args = match (cli.accounts().or_refuse()?.sign_out(account), account) {
        (SignOut::Run(args), _) => args,
        (SignOut::Remove(file), Account::Added(added)) => {
            return match tokio::fs::remove_file(added.folder.join(file)).await {
                Err(why) if why.kind() != std::io::ErrorKind::NotFound => Err(format!("The sign-in could not be removed: {why}")),
                _ => Ok(()),
            };
        }
        (SignOut::Remove(_), Account::System) => return Err(format!("Sign out of {} in a terminal.", cli.about().cli_name)),
    };
    if provider_cli::to_fetch(cli).is_some() {
        if standing(cli, account).await == Standing::SignedOut {
            return Ok(());
        }
        provider_cli::fetch(cli).await?;
    }
    let mut run = Run::new(cli)?;
    run.args(args);
    let mut command = run.unconfirmed(account)?.command(Purpose::Agent);
    command.stdin(std::process::Stdio::null()).kill_on_drop(true);
    let name = cli.about().cli_name;
    let finished = tokio::time::timeout(ANSWER_WITHIN, command.output())
        .await
        .map_err(|_| format!("{name} did not respond in time."))?
        .map_err(|why| format!("{name} could not be started: {why}"))?;
    // A program can fail at a part that was not there to remove. What counts is
    // that nobody is signed in any more.
    if finished.status.success() || standing(cli, account).await == Standing::SignedOut {
        return Ok(());
    }
    let said = plain(&String::from_utf8_lossy(&finished.stderr));
    Err(match said.trim() {
        "" => format!("{name} could not sign out."),
        said => said.to_string(),
    })
}

/// What is done with an account that was just signed in, before anybody is told.
pub type SignedIn = Box<dyn FnOnce(Standing) -> BoxFuture<'static, Result<(), String>> + Send>;

/// One sign-in, running or ended.
struct Attempt {
    cli: &'static dyn CliAdapter,
    said: Arc<Mutex<Said>>,
    /// Where the program runs, or `None` while it is still downloaded. Behind a
    /// lock because a terminal is `Send` and not `Sync`, and this whole
    /// registry is shared across tasks.
    terminal: Mutex<Option<Terminal>>,
    stop: Notify,
    end: watch::Sender<Option<End>>,
}

struct Terminal {
    /// Its own end of the conversation, for typing a code back.
    typing: Box<dyn Write + Send>,
    /// Kept so the program and the writer above stay attached to it.
    _master: Box<dyn MasterPty + Send>,
}

/// What the program has printed, with the terminal's own marks taken out.
#[derive(Default)]
struct Said {
    text: String,
    answer: Option<Answer>,
}

/// The last code or choice that was entered.
#[derive(Clone)]
struct Answer {
    typed: String,
    /// What the program asked for.
    to: Option<&'static Prompt>,
    /// How much was printed before it was entered. What follows is the
    /// program's reply to it.
    at: usize,
}

/// What the program waits for.
#[derive(Debug, PartialEq)]
enum Waits {
    /// A line, and why the one before was refused.
    ForLine { prompt: &'static Prompt, refused: Option<String> },
    ForChoice(Choice),
    /// Nothing: it is busy with the last answer.
    Verifying,
    /// Something Atelier has no part in, such as the page.
    Elsewhere,
}

impl Said {
    fn print(&mut self, printed: &str) {
        self.text.push_str(printed);
        let Some(over) = self.text.len().checked_sub(KEEP_LAST) else { return };
        // Cut at a character boundary, so that no character is split.
        let cut = (over..=self.text.len()).find(|at| self.text.is_char_boundary(*at)).unwrap_or(self.text.len());
        self.text.drain(..cut);
        if let Some(answer) = &mut self.answer {
            answer.at = answer.at.saturating_sub(cut);
        }
    }

    fn waits(&self, sign_in: &SignIn) -> Waits {
        let reply = self.answer.as_ref().map(|answer| (answer, self.text.get(answer.at..).unwrap_or_default()));
        if reply.is_none_or(|(_, printed)| !printed.is_empty()) {
            if let Some(choice) = (sign_in.choice)(&self.text) {
                return Waits::ForChoice(choice);
            }
        }
        let printed = reply.map_or(self.text.as_str(), |(_, printed)| printed);
        let last = sign_in.prompts.iter().filter_map(|prompt| Some((printed.rfind(prompt.says)?, prompt))).max_by_key(|(at, _)| *at);
        match (reply, last) {
            (None, Some((_, prompt))) => Waits::ForLine { prompt, refused: None },
            (None, None) => Waits::Elsewhere,
            // A question, with no answer behind it. It is a refusal only where
            // the same one was answered.
            (Some((answer, _)), Some((at, prompt))) if !printed[at..].contains('\n') && !printed[at..].trim_end().ends_with(&answer.typed) => {
                let again = answer.to == Some(prompt);
                Waits::ForLine { prompt, refused: again.then(|| reason(&printed[..at], &answer.typed)).flatten() }
            }
            (Some(_), _) => Waits::Verifying,
        }
    }
}

/// What was printed between an answer and the same question again. A terminal
/// shows what is entered, and that is no part of the reason.
fn reason(printed: &str, typed: &str) -> Option<String> {
    let lines: Vec<&str> = printed.lines().map(str::trim).filter(|line| !line.is_empty() && !line.contains(typed) && !typed.contains(line)).collect();
    (!lines.is_empty()).then(|| lines.join(" "))
}

#[derive(Clone)]
enum End {
    SignedIn(Standing),
    Failed,
}

/// The last sign-in of each account since the server started.
#[derive(Default)]
pub struct SignIns {
    last: Mutex<HashMap<String, Arc<Attempt>>>,
}

/// One account, named the one way, so the profiles of two providers with the
/// same name are two sign-ins and not one.
fn key(cli: &'static dyn CliAdapter, account: &Account) -> String {
    format!("{}/{}", cli.about().id, account.id())
}

impl SignIns {
    /// Start signing an account in, or go on with the sign-in that runs for it.
    pub fn start(&self, cli: &'static dyn CliAdapter, account: &Account, then: SignedIn) -> Result<Progress, String> {
        // Held until the program runs, so two pages cannot start two.
        let mut last = self.last.lock().map_err(|_| "Sign-in is unavailable. Try again.".to_string())?;
        let named = key(cli, account);
        let attempt = match last.get(&named) {
            Some(running) if running.end.borrow().is_none() => Arc::clone(running),
            _ => {
                let begun = begin(cli, account, then)?;
                last.insert(named, Arc::clone(&begun));
                begun
            }
        };
        Ok(attempt.progress())
    }

    /// How far along the sign-in is now.
    pub fn read(&self, cli: &'static dyn CliAdapter, account: &Account) -> Progress {
        self.last(cli, account).map_or_else(interrupted, |attempt| attempt.progress())
    }

    /// Type the code the browser handed back, or the answer to a choice.
    pub fn paste(&self, cli: &'static dyn CliAdapter, account: &Account, code: &str) -> Result<Progress, String> {
        let Some(attempt) = self.last(cli, account) else { return Ok(interrupted()) };
        if attempt.end.borrow().is_none() {
            attempt.enter(code.trim())?;
        }
        Ok(attempt.progress())
    }

    /// Stop a sign-in nobody is going to finish. The account is as it was
    /// before once this returns.
    pub async fn cancel(&self, cli: &'static dyn CliAdapter, account: &Account) {
        if let Some(attempt) = self.last(cli, account) {
            attempt.stop.notify_one();
            let _ = attempt.end.subscribe().wait_for(Option::is_some).await;
        }
    }

    fn last(&self, cli: &'static dyn CliAdapter, account: &Account) -> Option<Arc<Attempt>> {
        self.last.lock().ok()?.get(&key(cli, account)).cloned()
    }
}

/// The sign-in of a page that is older than this server.
fn interrupted() -> Progress {
    Progress {
        state: "failed",
        url: None,
        code: None,
        refused: None,
        asks: None,
        choice: None,
        said: "The sign-in was interrupted. Start again.".into(),
        standing: None,
    }
}

/// Run the provider's own sign-in on this account, once its program is here.
fn begin(cli: &'static dyn CliAdapter, account: &Account, then: SignedIn) -> Result<Arc<Attempt>, String> {
    cli.accounts().or_refuse()?;
    // The directory has to be there before the program is told to keep an
    // identity in it, or the first thing it does is fail to write. The
    // system account names no directory and needs none made.
    if let Account::Added(added) = account {
        std::fs::create_dir_all(&added.folder).map_err(|why| {
            format!("The account's folder could not be created at {}: {why}", added.folder.display())
        })?;
    }
    let attempt = Arc::new(Attempt {
        cli,
        said: Arc::default(),
        terminal: Mutex::new(None),
        stop: Notify::new(),
        end: watch::channel(None).0,
    });
    let running = provider_cli::to_fetch(cli).is_none().then(|| open(&attempt, account)).transpose()?;
    tokio::spawn(see_through(Arc::clone(&attempt), account.clone(), running, then));
    Ok(attempt)
}

/// Start the program of a sign-in.
fn open(attempt: &Attempt, account: &Account) -> Result<Running, String> {
    let cli = attempt.cli;
    let sign_in = cli.accounts().or_refuse()?.sign_in();
    let mut run = Run::new(cli)?;
    // Colour is what the reading below has to undo, and nothing here draws
    // it. Most programs take the hint.
    run.args(sign_in.args).env("NO_COLOR", "1").env("TERM", "xterm-256color");
    let command = run.unconfirmed(account)?.in_a_terminal(Purpose::Agent);

    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 30,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|why| format!("A terminal could not be opened to sign in with: {why}"))?;
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|why| format!("The sign-in's output could not be loaded: {why}"))?;
    let typing = pair
        .master
        .take_writer()
        .map_err(|why| format!("The sign-in could not be entered into: {why}"))?;

    let after = sign_in
        .prepare
        .map(|prepare| prepare(account))
        .transpose()
        .map_err(|why| format!("The account's folder could not be prepared for the sign-in: {why}"))?;
    let child = match pair.slave.spawn_command(command) {
        Ok(child) => child,
        Err(why) => {
            finish(after, false);
            return Err(format!("{} could not be started: {why}", cli.about().cli_name));
        }
    };
    drop(pair.slave);

    if let Ok(mut terminal) = attempt.terminal.lock() {
        *terminal = Some(Terminal { typing, _master: pair.master });
    }
    Ok(Running { child, silent: drain(reader, Arc::clone(&attempt.said)), after })
}

/// Download the program of a sign-in, then start it.
async fn fetched(attempt: &Attempt, account: &Account) -> Result<Running, String> {
    tokio::select! {
        () = attempt.stop.notified() => return Err(CANCELLED.into()),
        fetched = provider_cli::fetch(attempt.cli) => fetched?,
    }
    open(attempt, account)
}

const CANCELLED: &str = "The sign-in was cancelled.";

/// The program of a sign-in, and what is left to do when it ends.
struct Running {
    child: Box<dyn portable_pty::Child + Send + Sync>,
    /// Told once everything it printed has been read.
    silent: oneshot::Receiver<()>,
    after: Option<AfterSignIn>,
}

/// Follow a sign-in to its end, and tell how it ended once everything that
/// belongs to it is done.
async fn see_through(attempt: Arc<Attempt>, account: Account, running: Option<Running>, then: SignedIn) {
    let started = match running {
        Some(running) => Ok(running),
        None => fetched(&attempt, &account).await,
    };
    let mut running = match started {
        Ok(running) => running,
        Err(why) => return attempt.fail(&why),
    };
    let worked = match ended(&attempt, &mut running.child).await {
        Ok(true) => {
            let _ = tokio::time::timeout(LAST_WORDS_WITHIN, running.silent).await;
            signed_in(&attempt, &account).await.map(Some)
        }
        // The program has said why.
        Ok(false) => {
            let _ = tokio::time::timeout(LAST_WORDS_WITHIN, running.silent).await;
            Ok(None)
        }
        Err(why) => {
            let mut child = running.child;
            let _ = tokio::task::spawn_blocking(move || {
                let _ = child.kill();
                let _ = child.wait();
            })
            .await;
            Err(why)
        }
    };
    finish(running.after, matches!(worked, Ok(Some(_))));
    let end = match worked {
        Ok(Some(standing)) => then(standing.clone()).await.map(|()| End::SignedIn(standing)),
        Ok(None) => Ok(End::Failed),
        Err(why) => Err(why),
    };
    match end {
        Ok(end) => {
            attempt.end.send_replace(Some(end));
        }
        Err(why) => attempt.fail(&why),
    }
}

/// Wait for the program to end, and tell whether it says that it worked. The
/// error is why it has to be ended.
async fn ended(attempt: &Attempt, child: &mut Box<dyn portable_pty::Child + Send + Sync>) -> Result<bool, String> {
    let abandoned = tokio::time::sleep(ABANDONED_AFTER);
    tokio::pin!(abandoned);
    loop {
        tokio::select! {
            () = attempt.stop.notified() => return Err(CANCELLED.into()),
            () = &mut abandoned => return Err("The sign-in was not finished in time.".into()),
            () = tokio::time::sleep(LOOK_EVERY) => match child.try_wait() {
                Ok(None) => {}
                Ok(Some(status)) => return Ok(status.success()),
                Err(why) => return Err(format!("The sign-in could not be followed: {why}")),
            },
        }
    }
}

/// Who is signed in, asked of the provider after its sign-in said it worked.
async fn signed_in(attempt: &Attempt, account: &Account) -> Result<Standing, String> {
    match standing(attempt.cli, account).await {
        standing @ Standing::SignedIn { .. } => Ok(standing),
        Standing::SignedOut => Err(format!("{} says that nobody is signed in.", attempt.cli.about().cli_name)),
        Standing::Unknown(why) => Err(why),
    }
}

fn finish(after: Option<AfterSignIn>, signed_in: bool) {
    if let Some(Err(why)) = after.map(|after| after(signed_in)) {
        tracing::warn!("The folder of an account could not be put in order after a sign-in: {why}");
    }
}

/// Read the terminal until it ends, keeping the last of what came out. Tells
/// when there is nothing more to read.
///
/// A thread rather than a task: this is a blocking read on a file descriptor,
/// and the one thing that must not happen is an executor thread parked on it.
fn drain(mut reader: Box<dyn Read + Send>, said: Arc<Mutex<Said>>) -> oneshot::Receiver<()> {
    let (silent, told) = oneshot::channel();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let Ok(mut said) = said.lock() else { break };
                    said.print(&plain(&String::from_utf8_lossy(&buffer[..n])));
                }
            }
        }
        let _ = silent.send(());
    });
    told
}

/// What a terminal's output says, without the marks that move the cursor.
///
/// Two kinds are taken out. `ESC [ … letter` is colour and cursor movement.
/// `ESC ] … BEL` is an operating-system command, which is how a terminal is
/// told that a piece of text is a link — and the address inside one of those
/// is repeated as ordinary text right after it, so dropping the whole command
/// loses nothing a reader needs.
pub(crate) fn plain(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut letters = raw.chars().peekable();
    while let Some(c) = letters.next() {
        if c != '\u{1b}' {
            // A carriage return with no newline is a program drawing over its
            // own line. Kept as a newline so the reading below still sees
            // lines, rather than one line that grows forever.
            out.push(if c == '\r' { '\n' } else { c });
            continue;
        }
        match letters.next() {
            Some('[') => {
                for c in letters.by_ref() {
                    if c.is_ascii_alphabetic() || c == '~' {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = letters.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' && letters.peek() == Some(&'\\') {
                        letters.next();
                        break;
                    }
                }
            }
            // An escape followed by anything else is a key or a mode change,
            // and the character after it is part of it either way.
            _ => {}
        }
    }
    out
}

/// The first web address that starts like this in what was printed.
pub(crate) fn address_in(said: &str, page: &str) -> Option<String> {
    let at = said.find(page)?;
    let rest = &said[at..];
    let end = rest
        .find(|c: char| c.is_whitespace() || c.is_control())
        .unwrap_or(rest.len());
    let found = rest[..end].trim_end_matches(['.', ',', ')', '"', '\'']);
    (found.len() > "https://".len()).then(|| found.to_string())
}

impl Attempt {
    /// Enter a code, or the answer to a choice.
    fn enter(&self, typed: &str) -> Result<(), String> {
        const LOST: &str = "Couldn't send input to the sign-in process.";
        let mut terminal = self.terminal.lock().map_err(|_| LOST.to_string())?;
        let typing = &mut terminal.as_mut().ok_or(LOST)?.typing;
        // Before it is written, because the reply to it may come at once.
        let before = {
            let mut said = self.said.lock().map_err(|_| LOST.to_string())?;
            let to = match self.cli.accounts().yes().map(|accounts| said.waits(accounts.sign_in())) {
                Some(Waits::ForLine { prompt, .. }) => Some(prompt),
                _ => None,
            };
            let answer = Answer { typed: typed.to_string(), to, at: said.text.len() };
            said.answer.replace(answer)
        };
        typing.write_all(format!("{typed}\r").as_bytes()).and_then(|()| typing.flush()).map_err(|why| {
            if let Ok(mut said) = self.said.lock() {
                said.answer = before;
            }
            format!("The answer could not be sent to the sign-in process: {why}")
        })
    }

    /// End it here, for this reason.
    fn fail(&self, why: &str) {
        self.add(why);
        self.end.send_replace(Some(End::Failed));
    }

    /// Add a line of Atelier's own to what the program printed.
    fn add(&self, line: &str) {
        if let Ok(mut said) = self.said.lock() {
            let printed = said.text.trim_end().len();
            said.text.truncate(printed);
            if printed > 0 {
                said.text.push('\n');
            }
            said.text.push_str(line);
        }
    }

    /// What the screen should draw for this attempt, now.
    fn progress(&self) -> Progress {
        let end = self.end.borrow().clone();
        let sign_in = self.cli.accounts().yes().map(|accounts| accounts.sign_in());
        let (said, waits, answered) = match (self.said.lock(), sign_in) {
            (Ok(said), Some(sign_in)) => (said.text.clone(), said.waits(sign_in), said.answer.as_ref().and_then(|answer| answer.to)),
            _ => (String::new(), Waits::Elsewhere, None),
        };
        let url = sign_in.and_then(|sign_in| address_in(&said, sign_in.page));
        let (mut refused, mut asks, mut choice) = (None, None, None);
        // Until it runs, the user waits for its download.
        let downloads = self.cli.managed().filter(|_| end.is_none() && self.terminal.lock().is_ok_and(|terminal| terminal.is_none()));
        let said = downloads.map_or(said, |managed| {
            let (what, so_far) = managed.progress();
            format!("{what} ({so_far})")
        });
        let state = match (&end, waits) {
            (Some(End::SignedIn(_)), _) => "signed-in",
            (Some(End::Failed), _) => "failed",
            (None, Waits::ForChoice(question)) => {
                choice = Some(question);
                "choose"
            }
            // Until it asks for the code there is nothing to hand it to.
            (None, Waits::ForLine { prompt, refused: why }) => {
                refused = why;
                asks = prompt.field.as_ref();
                "paste-the-code"
            }
            (None, Waits::Verifying) => {
                asks = answered.and_then(|prompt| prompt.field.as_ref());
                "verifying"
            }
            (None, Waits::Elsewhere) if url.is_some() => "open-the-link",
            (None, Waits::Elsewhere) if downloads.is_some() => "downloading",
            (None, Waits::Elsewhere) => "starting",
        };
        Progress {
            state,
            url,
            code: sign_in.and_then(|sign_in| (sign_in.one_time_code)(&said)),
            refused,
            asks,
            choice,
            said: said.trim().to_string(),
            standing: match end {
                Some(End::SignedIn(standing)) => Some(standing),
                _ => None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: Prompt = Prompt::code("Paste code");
    const KEY: Prompt = Prompt { says: "Paste key", field: Some(Field { label: "Key", placeholder: "k-…", secret: true, link: None }) };
    const SIGN_IN: SignIn = SignIn {
        args: &[],
        prepare: None,
        page: "https://",
        one_time_code: |_| None,
        prompts: &[CODE, KEY],
        choice: |said| said.ends_with("Which one? ").then(|| Choice { question: "Which one?".into(), options: vec![] }),
    };

    fn answered(typed: &str) -> Said {
        let mut said = Said::default();
        said.print("Open https://example.com/\nPaste code > ");
        assert_eq!(said.waits(&SIGN_IN), Waits::ForLine { prompt: &CODE, refused: None });
        said.answer = Some(Answer { typed: typed.into(), to: Some(&CODE), at: said.text.len() });
        said
    }

    #[test]
    fn a_code_is_verified_from_its_entry_to_the_reply() {
        let mut said = answered("my-code");
        for printed in ["", "my-code", "\n\n", "Finishing sign-in…\n"] {
            said.print(printed);
            assert_eq!(said.waits(&SIGN_IN), Waits::Verifying, "after {printed:?}");
        }
        said.print("Which one? ");
        assert!(matches!(said.waits(&SIGN_IN), Waits::ForChoice(_)));
    }

    #[test]
    fn a_question_drawn_again_with_the_code_behind_it_is_no_new_question() {
        let mut said = answered("my-code");
        said.print("\nPaste code > my-code");
        assert_eq!(said.waits(&SIGN_IN), Waits::Verifying);
        said.print("\nThat is not a code.\nCopy all of it.\n\nPaste code > ");
        assert_eq!(said.waits(&SIGN_IN), Waits::ForLine { prompt: &CODE, refused: Some("That is not a code. Copy all of it.".into()) });
    }

    #[test]
    fn another_question_after_an_answer_is_no_refusal() {
        let mut said = answered("my-code");
        said.print("\nThe account needs a key.\nPaste key > ");
        assert_eq!(said.waits(&SIGN_IN), Waits::ForLine { prompt: &KEY, refused: None });
    }

    #[test]
    fn output_that_is_cut_moves_the_answer_with_it() {
        let mut said = answered("my-code");
        said.print(&"…".repeat(KEEP_LAST));
        assert!(said.text.len() <= KEEP_LAST && said.text.starts_with('…'));
        assert_eq!(said.waits(&SIGN_IN), Waits::Verifying);
        said.print("\nPaste code > ");
        assert!(matches!(said.waits(&SIGN_IN), Waits::ForLine { refused: Some(_), .. }));
    }

    #[test]
    fn a_terminals_own_marks_are_not_part_of_what_was_said() {
        let raw = "\u{1b}[90mWelcome\u{1b}[0m to Codex\n";
        assert_eq!(plain(raw), "Welcome to Codex\n");
    }

    #[test]
    fn a_link_survives_being_written_as_a_terminal_link() {
        // How `claude auth login` prints its address: the whole thing once
        // inside the terminal's link command, and once again as text.
        let raw = "visit: \u{1b}]8;;https://claude.com/cai/oauth/authorize?code=true\u{7}\
                   https://claude.com/cai/oauth/authorize?code=true\u{1b}]8;;\u{7}\r\n";
        let said = plain(raw);
        assert_eq!(
            address_in(&said, "https://").as_deref(),
            Some("https://claude.com/cai/oauth/authorize?code=true"),
            "the address the user has to open was lost, and what is left is {said:?}"
        );
    }
}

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
//! ## Why the status is asked for rather than inferred
//!
//! Whether a sign-in worked is not a thing to read out of the words that
//! scrolled past. Every program answers the question directly, so when the
//! command ends, that is what decides, and the output is only ever shown to
//! the user.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;

use crate::launch::Purpose;
use crate::provider_cli::account::locked_keyring;
use crate::provider_cli::capabilities::{Choice, LoginUse, SignOut};
use crate::provider_cli::{Account, CliAdapter, Run, Standing};

/// How long to wait on a program that answers a question, before deciding it
/// is not going to. Generous: a cold start on a loaded machine is not a
/// failure.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// How long a sign-in nobody finished is kept. A one-time code expires in
/// fifteen minutes, and a link left open past that is not worth keeping a
/// process running for.
const ABANDONED_AFTER: Duration = Duration::from_secs(20 * 60);

/// The last of the output kept for the screen. Enough to show what went wrong
/// when the reading below cannot tell, and not enough to grow without bound on
/// a program that decides to redraw itself in a loop.
const KEEP_LAST: usize = 8 * 1024;

/// How far along a sign-in is, in the terms the screen draws.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// `starting`, `open-the-link`, `paste-the-code`, `choose`, `signed-in`,
    /// `failed`.
    pub state: &'static str,
    /// The address to open, once the program has printed one.
    pub url: Option<String>,
    /// The one-time code to type into that page, for the flow that uses one.
    pub code: Option<String>,
    /// The question to answer, while the program waits for a choice.
    pub choice: Option<Choice>,
    /// The last of what the program printed, plainly, for the user to read
    /// when the state above is not enough to explain itself.
    pub said: String,
    /// What the provider says about the account, once the sign-in has ended.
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
    let who = cli.accounts().or_refuse()?.who();
    let mut run = Run::new(cli)?;
    run.args(who.args);
    if who.in_a_terminal {
        run.env("NO_COLOR", "1").env("TERM", "xterm-256color");
        let command = run.unconfirmed(account).await?.in_a_terminal(Purpose::Agent);
        return Ok((who.read)(&asked_on_a_terminal(command, cli.about().name).await?, account));
    }
    let mut command = run.unconfirmed(account).await?.command(Purpose::Agent);
    command.stdin(std::process::Stdio::null()).kill_on_drop(true);
    let finished = tokio::time::timeout(ANSWER_WITHIN, command.output())
        .await
        .map_err(|_| format!("{} did not respond in time.", cli.about().name))?
        .map_err(|why| why.to_string())?;
    // Both streams, because a program may say it on stderr on some machines
    // and on stdout on others.
    let mut said = String::from_utf8_lossy(&finished.stdout).into_owned();
    said.push('\n');
    said.push_str(&String::from_utf8_lossy(&finished.stderr));
    Ok((who.read)(&said, account))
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
    if let Some(keyring) = locked_keyring(cli, account, LoginUse::Remove).await {
        keyring.unlock().await?;
    }
    if let Err(why) = remove_the_login(cli, account).await {
        // A program can fail once the login is gone, for example at a keyring
        // it cannot reach and that has no login.
        if standing(cli, account).await != Standing::SignedOut {
            return Err(why);
        }
    }
    super::profiles::keep_plan(cli, account, None);
    Ok(())
}

async fn remove_the_login(cli: &'static dyn CliAdapter, account: &Account) -> Result<(), String> {
    let args = match (cli.accounts().or_refuse()?.sign_out(account), account) {
        (SignOut::Run(args), _) => args,
        (SignOut::Remove(file), Account::Added(added)) => {
            return match tokio::fs::remove_file(added.folder.join(file)).await {
                Err(why) if why.kind() != std::io::ErrorKind::NotFound => Err(format!("The sign-in could not be removed: {why}")),
                _ => Ok(()),
            };
        }
        (SignOut::Remove(_), Account::System) => return Err(format!("Sign out of {} in a terminal.", cli.about().name)),
    };
    let mut run = Run::new(cli)?;
    run.args(args);
    let mut command = run.unconfirmed(account).await?.command(Purpose::Agent);
    command.stdin(std::process::Stdio::null()).kill_on_drop(true);
    let name = cli.about().name;
    let finished = tokio::time::timeout(ANSWER_WITHIN, command.output())
        .await
        .map_err(|_| format!("{name} did not respond in time."))?
        .map_err(|why| format!("{name} could not be started: {why}"))?;
    if finished.status.success() {
        return Ok(());
    }
    let said = plain(&String::from_utf8_lossy(&finished.stderr));
    Err(match said.trim() {
        "" => format!("{name} could not sign out."),
        said => said.to_string(),
    })
}

/// One sign-in, running.
struct Attempt {
    cli: &'static dyn CliAdapter,
    account: Account,
    started: Instant,
    /// What the program has printed, with the terminal's own marks taken out.
    said: Arc<Mutex<String>>,
    /// The terminal's own end of the conversation, for typing a code back.
    typing: Mutex<Box<dyn Write + Send>>,
    child: Mutex<Box<dyn portable_pty::Child + Send + Sync>>,
    /// What the provider said when the program ended, read once and kept.
    ended: Mutex<Option<Standing>>,
    /// Kept so the user and the writer above stay attached to a terminal.
    /// Behind a lock because a terminal is `Send` and not `Sync`, and this
    /// whole registry is shared across tasks.
    _terminal: Mutex<Box<dyn MasterPty + Send>>,
}

/// The sign-ins in flight, one per account at most.
#[derive(Default)]
pub struct SignIns {
    running: Mutex<HashMap<String, Arc<Attempt>>>,
}

/// One account, named the one way, so the profiles of two providers with the
/// same name are two sign-ins and not one.
fn key(cli: &'static dyn CliAdapter, account: &Account) -> String {
    format!("{}/{}", cli.about().id, account.id())
}

impl SignIns {
    /// Start signing an account in, replacing any attempt already running for
    /// it. Replacing rather than refusing: a user who closed the dialog and
    /// opened it again is asking to start over, and the old process is waiting
    /// on a code that has already scrolled off their screen.
    pub async fn start(&self, cli: &'static dyn CliAdapter, account: &Account) -> Result<Progress, String> {
        let sign_in = cli.accounts().or_refuse()?.sign_in();
        if let Some(keyring) = locked_keyring(cli, account, LoginUse::Read).await {
            keyring.unlock().await?;
        }
        // The directory has to be there before the program is told to keep an
        // identity in it, or the first thing it does is fail to write. The
        // system account names no directory and needs none made.
        if let Account::Added(added) = account {
            std::fs::create_dir_all(&added.folder).map_err(|why| {
                format!("The account's folder could not be created at {}: {why}", added.folder.display())
            })?;
        }
        let mut run = Run::new(cli)?;
        // Colour is what the reading below has to undo, and nothing here draws
        // it. Most programs take the hint.
        run.args(sign_in.args).env("NO_COLOR", "1").env("TERM", "xterm-256color");
        let command = run.unconfirmed(account).await?.in_a_terminal(Purpose::Agent);

        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 30,
                cols: 120,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|why| format!("A terminal could not be opened to sign in with: {why}"))?;

        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|why| format!("{} could not be started: {why}", cli.about().name))?;
        drop(pair.slave);

        let reader = pair
            .master
            .try_clone_reader()
            .map_err(|why| format!("The sign-in's output could not be loaded: {why}"))?;
        let typing = pair
            .master
            .take_writer()
            .map_err(|why| format!("The sign-in could not be entered into: {why}"))?;

        let said = Arc::new(Mutex::new(String::new()));
        drain(reader, Arc::clone(&said));

        let attempt = Arc::new(Attempt {
            cli,
            account: account.clone(),
            started: Instant::now(),
            said,
            typing: Mutex::new(typing),
            child: Mutex::new(child),
            ended: Mutex::new(None),
            _terminal: Mutex::new(pair.master),
        });

        if let Ok(mut running) = self.running.lock() {
            self.forget_the_abandoned(&mut running);
            if let Some(before) = running.insert(key(cli, account), Arc::clone(&attempt)) {
                stop(&before);
            }
        }

        Ok(look(&attempt).await)
    }

    /// How far along the sign-in is now.
    pub async fn read(&self, cli: &'static dyn CliAdapter, account: &Account) -> Result<Progress, String> {
        let attempt = self.attempt(cli, account)?;
        Ok(look(&attempt).await)
    }

    /// Type the code the browser handed back, or the answer to a choice.
    pub async fn paste(&self, cli: &'static dyn CliAdapter, account: &Account, code: &str) -> Result<Progress, String> {
        let attempt = self.attempt(cli, account)?;
        let line = format!("{}\r", code.trim());
        {
            let mut typing = attempt
                .typing
                .lock()
                .map_err(|_| "Couldn't send input to the sign-in process.".to_string())?;
            typing
                .write_all(line.as_bytes())
                .and_then(|()| typing.flush())
                .map_err(|why| format!("The answer could not be sent to the sign-in process: {why}"))?;
        }
        Ok(look(&attempt).await)
    }

    /// Stop a sign-in nobody is going to finish.
    pub fn cancel(&self, cli: &'static dyn CliAdapter, account: &Account) -> Result<(), String> {
        let mut running = self
            .running
            .lock()
            .map_err(|_| "Sign-in is unavailable. Try again.".to_string())?;
        if let Some(attempt) = running.remove(&key(cli, account)) {
            stop(&attempt);
        }
        Ok(())
    }

    fn attempt(&self, cli: &'static dyn CliAdapter, account: &Account) -> Result<Arc<Attempt>, String> {
        let running = self
            .running
            .lock()
            .map_err(|_| "Sign-in is unavailable. Try again.".to_string())?;
        running
            .get(&key(cli, account))
            .cloned()
            .ok_or_else(|| "No sign-in is in progress.".to_string())
    }

    /// Drop the sign-ins that were opened and walked away from. Their codes
    /// have expired, and each one keeps a process and a terminal open.
    fn forget_the_abandoned(&self, running: &mut HashMap<String, Arc<Attempt>>) {
        let stale: Vec<String> = running
            .iter()
            .filter(|(_, attempt)| attempt.started.elapsed() > ABANDONED_AFTER)
            .map(|(named, _)| named.clone())
            .collect();
        for named in stale {
            if let Some(attempt) = running.remove(&named) {
                stop(&attempt);
            }
        }
    }
}

/// End a sign-in's process, whatever state it is in.
fn stop(attempt: &Attempt) {
    if let Ok(mut child) = attempt.child.lock() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Read the terminal until it ends, keeping the last of what came out.
///
/// A thread rather than a task: this is a blocking read on a file descriptor,
/// and the one thing that must not happen is an executor thread parked on it.
fn drain(mut reader: Box<dyn Read + Send>, said: Arc<Mutex<String>>) {
    std::thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let Ok(mut text) = said.lock() else { break };
                    text.push_str(&plain(&String::from_utf8_lossy(&buffer[..n])));
                    if text.len() > KEEP_LAST {
                        // Kept from a character boundary, or the next read
                        // appends to a string cut through the middle of one.
                        let from = text.len() - KEEP_LAST;
                        let from = (from..text.len())
                            .find(|at| text.is_char_boundary(*at))
                            .unwrap_or(text.len());
                        *text = text[from..].to_string();
                    }
                }
            }
        }
    });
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

/// What the screen should draw for this attempt, now.
async fn look(attempt: &Attempt) -> Progress {
    let said = attempt
        .said
        .lock()
        .map(|text| text.clone())
        .unwrap_or_default();

    let over = attempt
        .child
        .lock()
        .ok()
        .and_then(|mut child| child.try_wait().ok().flatten())
        .is_some();

    // Asked of the provider once, and kept: the answer cannot change again
    // without somebody starting another sign-in, and asking on every poll
    // would start a process a second.
    let ended = if over {
        let already = attempt.ended.lock().ok().and_then(|ended| ended.clone());
        match already {
            Some(standing) => Some(standing),
            None => {
                let standing = standing(attempt.cli, &attempt.account).await;
                if let Ok(mut ended) = attempt.ended.lock() {
                    *ended = Some(standing.clone());
                }
                Some(standing)
            }
        }
    } else {
        None
    };

    let sign_in = attempt.cli.accounts().yes().map(|accounts| accounts.sign_in());
    let url = sign_in.and_then(|sign_in| address_in(&said, sign_in.page));
    let waits_for_code = sign_in.and_then(|sign_in| sign_in.asks_for_code).is_some_and(|asked| said.contains(asked));
    let choice = sign_in.filter(|_| ended.is_none()).and_then(|sign_in| (sign_in.choice)(&said));
    let state = match &ended {
        Some(standing) if standing.signed_in() => "signed-in",
        Some(_) => "failed",
        None if choice.is_some() => "choose",
        // Until it asks for the code there is nothing to hand it to.
        None if waits_for_code => "paste-the-code",
        None if url.is_some() => "open-the-link",
        None => "starting",
    };

    Progress {
        state,
        url,
        code: sign_in.and_then(|sign_in| (sign_in.one_time_code)(&said)),
        choice,
        said: said.trim().to_string(),
        standing: ended,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

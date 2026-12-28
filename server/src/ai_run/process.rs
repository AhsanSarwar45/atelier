//! A run's process: what goes in, what comes out, and that nothing of it is
//! left when the run ends, however it ends.

use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use super::{Failure, FailureKind};
#[cfg(unix)]
use crate::launch::end_group;
use crate::provider_cli::one_shot::{Heard, Input, Next, OneShot};

/// How long a provider may wait for a connection. One of them has no limit
/// of its own.
const NO_NETWORK: Duration = Duration::from_secs(5);

/// How long the output may stay open once the process has ended: a program
/// it left running can hold it. And how long a process may take to end once
/// it has answered.
const LAST_WORDS: Duration = Duration::from_secs(2);

/// How much of what it prints about errors is kept.
const MOST_ERRORS: u64 = 64 * 1024;

pub(super) struct Status {
    pub success: bool,
    /// Something else ended it, such as the system when memory ran out.
    pub killed: bool,
    pub errors: String,
}

/// A process and every process it started, ended when this is dropped.
struct Group {
    child: Option<Child>,
    /// Dropped once the process has ended, which is a moment after it was killed.
    ended: Option<oneshot::Sender<()>>,
}

impl Group {
    async fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        match &mut self.child {
            Some(child) => child.wait().await,
            None => std::future::pending().await,
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        // `id` is `None` once the process was read as ended. Its group is
        // then ended by `end_group`, before its number can be given again.
        let Some(id) = self.child.as_ref().and_then(Child::id) else { return };
        #[cfg(unix)]
        end_group(id);
        #[cfg(not(unix))]
        let _ = (id, self.child.as_mut().map(Child::start_kill));
        let (child, ended) = (self.child.take(), self.ended.take());
        if let (Ok(runtime), Some(mut child)) = (tokio::runtime::Handle::try_current(), child) {
            runtime.spawn(async move {
                let _ = child.wait().await;
                drop(ended);
            });
        }
    }
}

/// Run `command` with `input` on its stdin and keep in `heard` what `once`
/// reads in the lines it prints. Answers how it ended. `gone` is dropped once
/// the process has ended, also when this is cancelled.
pub(super) async fn talk(
    mut command: Command,
    input: Input,
    once: &dyn OneShot,
    limit: Duration,
    heard: &mut Heard,
    gone: oneshot::Sender<()>,
) -> Result<Status, Failure> {
    let deadline = Instant::now() + limit;
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return Err(Failure::new(FailureKind::Failed, format!("The agent could not be started: {error}"))),
    };
    #[cfg(unix)]
    let leader = child.id();
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let mut group = Group { child: Some(child), ended: Some(gone) };

    let (say, mut said) = mpsc::unbounded_channel::<Vec<u8>>();
    let (first, exchange) = match input {
        Input::Whole(all) => (all, None),
        Input::Exchange { first, read } => (first, Some(read)),
    };
    let _ = say.send(first);
    // Stdin closes once `exchange`, and `say` in it, is dropped.
    let mut exchange = exchange.map(|read| (read, say));
    let (tell_over, over) = watch::channel(false);

    let writing = async {
        // A program that ends before it read everything closes the pipe, and
        // what it printed is what matters then.
        if let Some(mut stdin) = stdin {
            while let Some(lines) = said.recv().await {
                if stdin.write_all(&lines).await.is_err() {
                    break;
                }
                let _ = stdin.flush().await;
            }
            let _ = stdin.shutdown().await;
        }
    };
    let complaining = async {
        let mut errors = Vec::new();
        if let Some(stderr) = stderr {
            let mut stderr = stderr.take(MOST_ERRORS);
            let _ = stderr.read_to_end(&mut errors).await;
            let _ = tokio::io::copy(stderr.get_mut(), &mut tokio::io::sink()).await;
        }
        String::from_utf8_lossy(&errors).trim().to_string()
    };
    let answering = async move {
        let Some(stdout) = stdout else { return Ok(()) };
        let mut lines = BufReader::new(stdout).split(b'\n');
        let mut gives_up = None;
        loop {
            let line = match gives_up {
                None => lines.next_segment().await,
                Some(at) => match tokio::time::timeout_at(at, lines.next_segment()).await {
                    Ok(line) => line,
                    Err(_) => return Err(Failure::new(FailureKind::Offline, "There is no connection to the AI provider.")),
                },
            };
            let Ok(Some(line)) = line else { return Ok(()) };
            let line = String::from_utf8_lossy(&line);
            match &mut exchange {
                None if *tell_over.borrow() => {}
                None => once.read(&line, heard),
                Some((read, say)) => match read(&line, heard) {
                    Next::Listen => {}
                    Next::Say(more) => {
                        let _ = say.send(more);
                    }
                    Next::Over => {
                        exchange = None;
                        tell_over.send_replace(true);
                    }
                },
            }
            gives_up = heard.waits_for_network.then(|| gives_up.unwrap_or_else(|| Instant::now() + NO_NETWORK));
        }
    };
    let ended = {
        let talking = async { tokio::join!(writing, complaining, answering) };
        tokio::pin!(talking);
        let lingers = async {
            if over.clone().wait_for(|over| *over).await.is_err() {
                std::future::pending::<()>().await;
            }
            tokio::time::sleep(LAST_WORDS).await;
        };
        let whole = async {
            let mut said = None;
            let status = tokio::select! {
                (_, errors, answered) = &mut talking => {
                    said = Some((errors, answered));
                    match &said {
                        Some((_, Err(_))) => None,
                        _ => Some(group.wait().await),
                    }
                }
                status = group.wait() => Some(status),
                () = lingers => None,
            };
            // What it left running would hold its output open.
            #[cfg(unix)]
            if let (Some(leader), Some(_)) = (leader, &status) {
                end_group(leader);
            }
            let (errors, answered) = match said {
                Some(said) => said,
                None if status.is_none() => (String::new(), Ok(())),
                None => tokio::time::timeout(LAST_WORDS, talking).await.map_or((String::new(), Ok(())), |(_, errors, answered)| (errors, answered)),
            };
            answered?;
            // An exchange that is over has its answer, however its program ends.
            let status = status.and_then(Result::ok);
            let success = *over.borrow() || status.is_some_and(|status| status.success());
            Ok(Status { success, killed: !success && status.is_some_and(was_killed), errors })
        };
        match tokio::time::timeout_at(deadline, whole).await {
            Ok(ended) => ended,
            Err(_) => Err(Failure::new(FailureKind::TimedOut, format!("The agent did not answer within {} seconds.", limit.as_secs()))),
        }
    };
    drop(group);
    ended
}

#[cfg(unix)]
fn was_killed(status: std::process::ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    // A program that starts the agent passes its end on as 128 + the signal.
    status.signal() == Some(libc::SIGKILL) || status.code() == Some(128 + libc::SIGKILL)
}

#[cfg(not(unix))]
fn was_killed(_: std::process::ExitStatus) -> bool {
    false
}

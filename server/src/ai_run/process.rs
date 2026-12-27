//! A run's process: what goes in, what comes out, and that nothing of it is
//! left when the run ends, however it ends.

use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::time::Instant;

use super::{Failure, FailureKind};
#[cfg(unix)]
use crate::launch::end_group;
use crate::launch::Group;
use crate::provider_cli::one_shot::{Heard, OneShot};

/// How long a provider may wait for a connection. One of them has no limit
/// of its own.
const NO_NETWORK: Duration = Duration::from_secs(5);

/// How long the output may stay open once the process has ended: a program
/// it left running can hold it.
const LAST_WORDS: Duration = Duration::from_secs(2);

/// How much of what it prints about errors is kept.
const MOST_ERRORS: u64 = 64 * 1024;

pub(super) struct Status {
    pub success: bool,
    /// Something else ended it, such as the system when memory ran out.
    pub killed: bool,
    pub errors: String,
}

/// Run `command` with `input` on its stdin and give `once` each line it
/// prints: what was heard, and how it ended.
pub(super) async fn talk(mut command: Command, input: Vec<u8>, once: &dyn OneShot, limit: Duration) -> (Heard, Result<Status, Failure>) {
    let mut heard = Heard::default();
    let deadline = Instant::now() + limit;
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut group = match command.spawn() {
        Ok(child) => Group(child),
        Err(error) => return (heard, Err(Failure::new(FailureKind::Failed, format!("The agent could not be started: {error}")))),
    };
    #[cfg(unix)]
    let leader = group.0.id();
    let (stdin, stdout, stderr) = (group.0.stdin.take(), group.0.stdout.take(), group.0.stderr.take());

    let writing = async {
        // A program that ends before it read everything closes the pipe, and
        // what it printed is what matters then.
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(&input).await;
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
    let answering = async {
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
            once.read(&String::from_utf8_lossy(&line), &mut heard);
            gives_up = heard.waits_for_network.then(|| gives_up.unwrap_or_else(|| Instant::now() + NO_NETWORK));
        }
    };

    let ended = {
        let talking = async { tokio::join!(writing, complaining, answering) };
        tokio::pin!(talking);
        let whole = async {
            let mut said = None;
            let status = tokio::select! {
                (_, errors, answered) = &mut talking => {
                    said = Some((errors, answered));
                    match &said {
                        Some((_, Err(_))) => None,
                        _ => Some(group.0.wait().await),
                    }
                }
                status = group.0.wait() => Some(status),
            };
            // What it left running would hold its output open.
            #[cfg(unix)]
            if let (Some(leader), Some(_)) = (leader, &status) {
                end_group(leader);
            }
            let (errors, answered) = match said {
                Some(said) => said,
                None => tokio::time::timeout(LAST_WORDS, talking).await.map_or((String::new(), Ok(())), |(_, errors, answered)| (errors, answered)),
            };
            answered?;
            let status = status.and_then(Result::ok);
            Ok(Status { success: status.is_some_and(|status| status.success()), killed: status.is_some_and(was_killed), errors })
        };
        match tokio::time::timeout_at(deadline, whole).await {
            Ok(ended) => ended,
            Err(_) => Err(Failure::new(FailureKind::TimedOut, format!("The agent did not answer within {} seconds.", limit.as_secs()))),
        }
    };
    drop(group);
    (heard, ended)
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

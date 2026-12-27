//! The programs Sift starts. Each has a group of its own that ends with the
//! work it was started for, and the system ends it before Atelier when
//! memory runs out.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::launch::{self, Group, Purpose};

/// How much of what a program prints about errors is kept.
const MOST_ERRORS: u64 = 64 * 1024;

/// What a program printed and how it ended.
pub struct Done {
    pub status: ExitStatus,
    pub out: Vec<u8>,
    pub errors: String,
}

pub enum Failed {
    /// It could not be started.
    Missing(String),
    TimedOut,
    /// The system or the user ended it.
    Killed,
}

impl Failed {
    pub fn why(&self, program: &str) -> String {
        match self {
            Failed::Missing(error) => format!("{program} could not be started: {error}"),
            Failed::TimedOut => format!("{program} took too long"),
            Failed::Killed => format!("{program} was ended from outside"),
        }
    }
}

/// `program`, ready to be started as one of Sift's own.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = launch::command(Purpose::Tool, program);
    #[cfg(unix)]
    command.process_group(0);
    launch::first_to_stop(&mut command);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    command
}

/// Run `command` to its end, with `input` on its stdin.
pub async fn run(mut command: Command, input: Option<Vec<u8>>, limit: Duration) -> Result<Done, Failed> {
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut group = Group(command.spawn().map_err(|error| Failed::Missing(error.to_string()))?);
    let (stdin, stdout, stderr) = (group.0.stdin.take(), group.0.stdout.take(), group.0.stderr.take());
    let writing = async {
        if let (Some(mut stdin), Some(input)) = (stdin, input) {
            let _ = stdin.write_all(&input).await;
            let _ = stdin.shutdown().await;
        }
    };
    let reading = async {
        let mut out = Vec::new();
        if let Some(mut stdout) = stdout {
            let _ = stdout.read_to_end(&mut out).await;
        }
        out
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
    let whole = async {
        let (_, out, errors) = tokio::join!(writing, reading, complaining);
        let status = group.0.wait().await.map_err(|error| Failed::Missing(error.to_string()))?;
        Ok(Done { status, out, errors })
    };
    match tokio::time::timeout(limit, whole).await {
        Ok(Ok(done)) if killed(done.status) => Err(Failed::Killed),
        Ok(done) => done,
        Err(_) => Err(Failed::TimedOut),
    }
}

#[cfg(unix)]
fn killed(status: ExitStatus) -> bool {
    std::os::unix::process::ExitStatusExt::signal(&status) == Some(libc::SIGKILL)
}

#[cfg(not(unix))]
fn killed(_: ExitStatus) -> bool {
    false
}

/// A program on the user's `PATH`.
pub fn installed(program: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).map(|folder| folder.join(program)).find(|file| runs(file))
}

#[cfg(unix)]
fn runs(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    file.metadata().is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn runs(file: &Path) -> bool {
    file.is_file()
}

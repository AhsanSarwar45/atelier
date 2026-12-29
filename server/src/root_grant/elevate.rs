//! Running a root step from Settings: through the system's password window
//! (`pkexec`), so the user types their password there and never a command.
//!
//! `ATELIER_SUDO_ELEVATE` replaces `pkexec` (tests use a stand-in), and
//! `ATELIER_SUDO_PROGRAM` the program that makes a setup code.
//! `ATELIER_SUDO_OWNER` is a user id whose programs count as root's: a test
//! cannot make a file root's own.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;

use super::setup::PROGRAM;

fn elevate() -> Vec<String> {
    match std::env::var("ATELIER_SUDO_ELEVATE") {
        Ok(words) if !words.trim().is_empty() => words.split_whitespace().map(str::to_string).collect(),
        _ => vec!["pkexec".to_string()],
    }
}

/// A command that runs `args` as root once the password is entered. It knows
/// only root's own environment, so a variable `args` needs goes through `env`.
pub fn command<S: AsRef<std::ffi::OsStr>>(args: impl IntoIterator<Item = S>) -> Command {
    let words = elevate();
    let mut command = crate::launch::blocking(crate::launch::Purpose::Update, &words[0]);
    command.args(&words[1..]).args(args);
    command
}

/// Why the password window let nothing run, from how it ended.
pub fn refusal(code: Option<i32>) -> Option<&'static str> {
    // pkexec: 126 when the window is closed, 127 when the password is wrong.
    match code {
        Some(126) => Some("Authentication canceled"),
        Some(127) => Some("Authentication failed"),
        _ => None,
    }
}

/// Whether process `pid`, started from [`command`], still waits for the
/// password. Once it is entered, the command takes the process over.
pub fn is_waiting(pid: u32) -> bool {
    let window = elevate().swap_remove(0);
    std::fs::read(format!("/proc/{pid}/cmdline"))
        .is_ok_and(|line| line.split(|byte| *byte == 0).any(|word| word == window.as_bytes()))
}

/// The program at `path`, links followed, if this user can neither change it
/// nor replace it. Nothing else may be run as root for them: any program of
/// theirs could have put it there.
pub fn root_only(path: &Path) -> Option<PathBuf> {
    let program = std::fs::canonicalize(path).ok()?;
    (is_roots(&program) && !is_writable(&program) && root_only_folder(program.parent()?).is_some()).then_some(program)
}

/// The folder at `path`, links followed, if only root can change what is in
/// it: it and every folder above it are root's, and it is closed to this user.
pub fn root_only_folder(path: &Path) -> Option<PathBuf> {
    let folder = std::fs::canonicalize(path).ok()?;
    (folder.ancestors().all(is_roots) && !is_writable(&folder)).then_some(folder)
}

fn is_roots(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let owner = std::env::var("ATELIER_SUDO_OWNER").ok().and_then(|id| id.parse().ok()).unwrap_or(0);
    std::fs::metadata(path).is_ok_and(|about| [0, owner].contains(&about.uid()))
}

fn is_writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt as _;
    // SAFETY: the path is a C string that outlives the call.
    std::ffi::CString::new(path.as_os_str().as_bytes()).is_ok_and(|path| unsafe { libc::access(path.as_ptr(), libc::W_OK) } == 0)
}

/// Runs `args` as root, through the password window, and returns what it printed.
fn as_root(args: &[String]) -> Result<String, String> {
    let out = command(args).output().map_err(|e| format!("Couldn't open the password window: {e}"))?;
    if !out.status.success() {
        return Err(refusal(out.status.code())
            .map_or_else(|| String::from_utf8_lossy(&out.stderr).trim().to_string(), str::to_string));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Runs `args` as root and reads the `code` from the JSON it prints.
fn code_from(args: &[String]) -> Result<String, String> {
    as_root(args)?
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<Value>(line).ok()?.get("code")?.as_str().map(str::to_string))
        .ok_or_else(|| "setup gave no code".to_string())
}

fn current() -> Result<String, String> {
    std::env::current_exe().map(|p| p.display().to_string()).map_err(|e| e.to_string())
}

/// `atelier sudo setup`, as root; the code for the first passkey.
pub fn setup() -> Result<String, String> {
    code_from(&[current()?, "sudo".into(), "setup".into(), "--yes".into(), "--json".into()])
}

/// `atelier sudo disable`, as root.
pub fn disable() -> Result<(), String> {
    as_root(&[current()?, "sudo".into(), "disable".into(), "--yes".into()]).map(drop)
}

/// The program that talks to the root helper as root: the root helper's own
/// root-owned copy, so the password window names a program the user cannot
/// have changed.
fn helper_program() -> Result<String, String> {
    match std::env::var("ATELIER_SUDO_PROGRAM") {
        Ok(program) if !program.is_empty() => Ok(program),
        _ if Path::new(PROGRAM).exists() => Ok(PROGRAM.to_string()),
        _ => current(),
    }
}

/// A setup code for one more passkey.
pub fn enroll_code() -> Result<String, String> {
    code_from(&[helper_program()?, "sudo".into(), "enroll-code".into(), "--json".into()])
}

/// Approves grant `id` as it was shown (`challenge`), once the user types
/// their password into the password window.
pub fn approve(id: &str, challenge: &str) -> Result<(), String> {
    as_root(&[helper_program()?, "sudo".into(), "approve".into(), id.into(), "--challenge".into(), challenge.into()]).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_the_user_can_change_is_never_run_as_root() {
        // SAFETY: reads this process's own user id.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let mine = folder.path().join("tool");
        std::fs::write(&mine, "").unwrap();
        assert_eq!(root_only(&mine), None);
        // A link to root's own program names the program, not the link.
        let link = folder.path().join("env");
        std::os::unix::fs::symlink("/usr/bin/env", &link).unwrap();
        assert_eq!(root_only(&link), std::fs::canonicalize("/usr/bin/env").ok());
    }
}

//! Running a root step from Settings: through the system's password window
//! (`pkexec`), so the owner types their password there and never a command.
//!
//! `ATELIER_SUDO_ELEVATE` replaces `pkexec` (tests use a stand-in), and
//! `ATELIER_SUDO_PROGRAM` the program that makes a setup code.

use std::{path::Path, process::Command};

use serde_json::Value;

use super::setup::PROGRAM;

fn elevate() -> Vec<String> {
    match std::env::var("ATELIER_SUDO_ELEVATE") {
        Ok(words) if !words.trim().is_empty() => words.split_whitespace().map(str::to_string).collect(),
        _ => vec!["pkexec".to_string()],
    }
}

/// Runs `args` as root, through the password window, and returns what it printed.
fn as_root(args: &[String]) -> Result<String, String> {
    let words = elevate();
    let out = Command::new(&words[0])
        .args(&words[1..])
        .args(args)
        .output()
        .map_err(|e| format!("Couldn't open the password window: {e}"))?;
    if !out.status.success() {
        // pkexec: 126 when the window is closed, 127 when the password is wrong.
        return Err(match out.status.code() {
            Some(126) => "Authentication canceled".to_string(),
            Some(127) => "Authentication failed".to_string(),
            _ => String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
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

/// The program that talks to the root helper as root: the root helper's own
/// root-owned copy, so the password window names a program the owner cannot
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

/// Approves grant `id` as it was shown (`challenge`), once the owner types
/// their password into the password window.
pub fn approve(id: &str, challenge: &str) -> Result<(), String> {
    as_root(&[helper_program()?, "sudo".into(), "approve".into(), id.into(), "--challenge".into(), challenge.into()]).map(drop)
}

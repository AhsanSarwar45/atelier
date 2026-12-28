//! Standard behaviour an adapter may choose to have, by calling it.

use std::path::Path;
use std::process::{Output, Stdio};
use std::time::Duration;

use serde_json::Value;

use super::account::Ready;
use super::releases::is_version;
use super::site::Site;
use super::Run;

const RELEASE_WAIT: Duration = Duration::from_secs(10);

/// The version an npm distribution tag points at.
pub async fn npm_release(package: &str, channel: &str) -> Result<String, String> {
    let registry = std::env::var("ATELIER_NPM_REGISTRY").unwrap_or_else(|_| "https://registry.npmjs.org".into());
    let url = format!("{}/-/package/{package}/dist-tags", registry.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .user_agent(crate::identity::NAME)
        .timeout(RELEASE_WAIT)
        .build()
        .map_err(|error| error.to_string())?;
    let response = client.get(url).send().await.map_err(|error| {
        if error.is_timeout() { "The npm registry didn't respond in time.".to_string() } else { "Can't reach the npm registry.".to_string() }
    })?;
    if !response.status().is_success() {
        return Err(format!("The npm registry returned {}.", response.status()));
    }
    let tags: Value = response.json().await.map_err(|_| "The npm registry returned an unreadable response.".to_string())?;
    tags[channel]
        .as_str()
        .filter(|version| is_version(version))
        .map(str::to_string)
        .ok_or_else(|| format!("The npm registry lists no {channel} release."))
}

/// The first word that is a version, with or without a `v` before it.
pub fn first_version(printed: &str) -> Option<String> {
    printed.split_whitespace().map(|word| word.strip_prefix('v').unwrap_or(word)).find(|word| is_version(word)).map(str::to_string)
}

/// Runs the command there and waits for it to end, however it ends.
pub async fn output(ready: &Ready, folder: &Path, within: Duration) -> Result<Output, String> {
    let mut command = ready.command(crate::launch::Purpose::Tool);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).current_dir(folder);
    let child = command.spawn().map_err(|error| format!("{} could not be started: {error}", ready.program().display()))?;
    tokio::time::timeout(within, child.wait_with_output())
        .await
        .map_err(|_| format!("{ready} did not finish within {} seconds", within.as_secs()))?
        .map_err(|error| format!("{} could not be waited for: {error}", ready.program().display()))
}

/// What a command that failed said about it.
pub fn failure(ready: &Ready, ended: &Output) -> String {
    let said = String::from_utf8_lossy(&ended.stderr).trim().to_string();
    if said.is_empty() { format!("{ready} failed") } else { said }
}

/// What the command prints for one account or project, or none when it cannot
/// start, fails, or takes longer than `within`.
pub fn printed(run: Run, site: &Site, within: Duration) -> Option<Vec<u8>> {
    let mut command = run.on_in_place(&site.account).ok()?.blocking(crate::launch::Purpose::Tool);
    command.current_dir(site.run_in());
    answered(command, within).filter(|answer| answer.status.success()).map(|answer| answer.stdout)
}

/// How the command ended and what it printed, or none when it cannot start or
/// takes longer than `within`.
pub fn answered(mut command: std::process::Command, within: Duration) -> Option<Output> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout, &mut out);
        out
    });
    let deadline = std::time::Instant::now() + within;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    Some(Output { status, stdout: reader.join().ok()?, stderr: Vec::new() })
}

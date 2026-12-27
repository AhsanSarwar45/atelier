//! Standard behaviour an adapter may choose to have, by calling it.

use std::time::Duration;

use serde_json::Value;

use super::releases::is_version;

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

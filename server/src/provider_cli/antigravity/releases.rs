//! The maker's list of releases: one file for each kind of computer.

use std::time::Duration;

use futures::future::BoxFuture;
use serde_json::Value;

use crate::provider_cli::capabilities::Releases;
use crate::provider_cli::plain;
use crate::provider_cli::releases::is_version;

use super::Antigravity;

const MANIFESTS: &str = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests";
const WAIT: Duration = Duration::from_secs(10);

impl Releases for Antigravity {
    fn channel(&self) -> String {
        "latest".into()
    }

    fn latest(&self, _: String) -> BoxFuture<'static, Result<String, String>> {
        Box::pin(async {
            let from = std::env::var("ATELIER_AGY_RELEASES").unwrap_or_else(|_| MANIFESTS.into());
            let client = reqwest::Client::builder().user_agent(crate::identity::NAME).timeout(WAIT).build().map_err(|error| error.to_string())?;
            let response = client.get(format!("{}/{}.json", from.trim_end_matches('/'), computer())).send().await.map_err(|error| {
                if error.is_timeout() { "Antigravity CLI's release server didn't respond in time.".to_string() } else { "Can't reach Antigravity CLI's release server.".to_string() }
            })?;
            if !response.status().is_success() {
                return Err(format!("Antigravity CLI's release server returned {}.", response.status()));
            }
            let newest: Value = response.json().await.map_err(|_| "Antigravity CLI's release server returned an unreadable response.".to_string())?;
            newest["version"]
                .as_str()
                .filter(|version| is_version(version))
                .map(str::to_string)
                .ok_or_else(|| "Antigravity CLI's release server names no version.".to_string())
        })
    }

    fn update(&self) -> &'static [&'static str] {
        &["update"]
    }

    fn version(&self, printed: &str) -> Option<String> {
        plain::first_version(printed)
    }
}

/// This kind of computer, in the words the files are named with.
fn computer() -> String {
    let system = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let processor = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    };
    format!("{system}_{processor}")
}

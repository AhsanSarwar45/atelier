//! The program DeepSeek publishes, and what every start of it needs.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use crate::laid_down;
use crate::provider_cli::account::Run;
use crate::provider_cli::managed::{Fetching, Managed};

/// The last argument says what the program is started for. `main.mjs` reads it.
pub const CHAT: &str = "chat";
pub const ONCE: &str = "once";

/// Names the folder of the account.
pub const HOME: &str = "DSH_HOME";
/// Names another server for the models.
pub const ADDRESS: &str = "DEEPSEEK_BASE_URL";
/// The server a key of DeepSeek's is for.
pub const API: &str = "https://api.deepseek.com";

pub static MANAGED: Managed = Managed {
    name: "DeepSeek Harness",
    folder: "deepseek-harness",
    file: "deepseek-acp",
    packaged: "deepseek-harness-sdk-runtime",
    variable: "ATELIER_ACP_DEEPSEEK_PATH",
    packages: include_str!("program.json"),
    listed: || Some(format!("{}/downloads.json", server()?)),
    start,
    fetching: Fetching::new(),
};

/// What a test has in place of all of DeepSeek's servers.
pub fn server() -> Option<String> {
    std::env::var("ATELIER_DEEPSEEK_SERVER").ok().filter(|address| !address.is_empty())
}

#[derive(rust_embed::Embed)]
#[folder = "src/provider_cli/deepseek/plugin/"]
struct Plugin;

fn start(root: &Path, run: &mut Run) -> Result<(), String> {
    let plugin = root.join("plugin");
    {
        // Another start reads the files once they are all there.
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        laid_down::install(&plugin, &laid_down::gather::<Plugin>("")?)?;
    }
    // The program refuses to start, or takes a key and addresses, from a
    // `.env` of the folder it starts in. A chat names its own folder.
    let empty = root.join("empty");
    std::fs::create_dir_all(&empty).map_err(|error| format!("{}: {error}", empty.display()))?;
    run.args(["--profile", "acp", "--patch"]).arg(plugin.join("atelier.patch.yml"));
    run.folder = Some(empty);
    run.env("DSH_TELEMETRY_DISABLED", "1");
    // It would change the permissions of every chat.
    run.env_remove("DSH_PERMISSION_MODE");
    // Where the program unpacks its libraries.
    if std::env::var_os(UNPACKED).is_none() {
        run.env(UNPACKED, root.join("unpacked"));
    }
    if let Some(server) = server().filter(|_| std::env::var_os(ADDRESS).is_none()) {
        run.env(ADDRESS, server);
    }
    Ok(())
}

const UNPACKED: &str = "PKG_NATIVE_CACHE_PATH";

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::DeepSeek;

    #[test]
    fn a_start_has_the_plugin_and_no_folder_of_the_users() {
        let root = tempfile::tempdir().unwrap();
        let mut run = Run::of(&DeepSeek, "true");
        start(root.path(), &mut run).unwrap();
        let patch = root.path().join("plugin/atelier.patch.yml");
        assert_eq!(run.args, ["--profile".into(), "acp".into(), "--patch".into(), patch.clone().into_os_string()]);
        assert!(patch.is_file() && root.path().join("plugin/main.mjs").is_file());
        assert_eq!(std::fs::read_dir(run.folder.unwrap()).unwrap().count(), 0);
    }

    #[test]
    fn every_platform_has_a_package_of_the_same_version() {
        let packages: Vec<serde_json::Value> = serde_json::from_str(MANAGED.packages).unwrap();
        assert!(packages.iter().all(|package| package["version"] == packages[0]["version"]));
        assert!(packages.iter().all(|package| package["url"].as_str().is_some_and(|url| url.starts_with("https://"))));
    }
}

//! Atomic provider-default reads and writes without a Node settings process.

use serde::Serialize;
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::provider_cli::capabilities::Defaults;
use crate::provider_cli::ProviderId;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ProviderDefaults {
    pub model: Option<String>,
    pub effort: Option<String>,
    #[serde(rename = "permissionMode")]
    pub permission_mode: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct OwnerSettings {
    pub model: Option<String>,
    pub permission_mode: Option<String>,
    pub effort: Option<String>,
}

/// Where older builds kept the auto-approve default, one file per account.
///
/// Auto-approve is the app's own setting, not the provider's, so its default
/// now lives in the app's settings with the other new-chat defaults
/// (`routes::new_chat`). This file is only read, so a default starred before
/// the move is not lost.
const OUR_DEFAULTS: &str = "atelier-defaults.json";

impl From<ProviderDefaults> for OwnerSettings {
    fn from(defaults: ProviderDefaults) -> Self {
        Self { model: defaults.model, permission_mode: defaults.permission_mode, effort: defaults.effort }
    }
}

/// Whether an older build starred auto-approve on in this account directory.
///
/// An account that starred the old "Atelier automatic" mode has
/// `"permissionMode": "atelierAuto"` there instead, which meant the same thing
/// and is read as it (bw-q8ehk.1).
pub fn legacy_auto_approve(directory: &Path) -> bool {
    let Some(settings) = fs::read(directory.join(OUR_DEFAULTS))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return false;
    };
    settings.get("autoApprove").and_then(Value::as_bool) == Some(true)
        || settings.get("permissionMode").and_then(Value::as_str)
            == Some(super::answering::ATELIER_AUTO)
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    atomic_write_as(path, bytes, None)
}

/// Replace a file, with these permissions. Without any, only the user can read
/// and write it.
pub(crate) fn atomic_write_as(path: &Path, bytes: &[u8], permissions: Option<fs::Permissions>) -> Result<(), String> {
    fs::create_dir_all(path.parent().ok_or("settings path has no parent")?)
        .map_err(|e| e.to_string())?;
    let temporary = path.with_extension(format!(
        "atelier-{}-{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|e| e.to_string())?;
        #[cfg(unix)]
        let permissions = {
            use std::os::unix::fs::PermissionsExt;
            Some(permissions.unwrap_or_else(|| fs::Permissions::from_mode(0o600)))
        };
        if let Some(permissions) = permissions {
            file.set_permissions(permissions).map_err(|e| e.to_string())?;
        }
        file.write_all(bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        fs::rename(&temporary, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

/// The folder of one account that a provider's defaults are kept in. Which
/// file in it, and how it is written, is the provider's adapter's to know.
#[derive(Clone, Debug)]
pub struct ProviderDefaultFiles {
    directory: PathBuf,
}

/// The defaults an account's own files hold.
const KINDS: [&str; 3] = ["model", "effort", "permission"];

impl ProviderDefaultFiles {
    /// The files inside one account's directory.
    pub fn in_directory(directory: &Path) -> Self {
        Self { directory: directory.to_path_buf() }
    }

    fn of(provider: &str) -> Result<&'static dyn Defaults, String> {
        crate::provider_cli::find(&ProviderId::stored(provider))?.defaults().or_refuse()
    }

    pub fn read(&self, provider: &str) -> Result<ProviderDefaults, String> {
        Self::of(provider)?.read(&self.directory)
    }

    /// `models` are the rows of the account's model list.
    pub fn write(&self, provider: &str, kind: &str, value: &str, models: &[Value]) -> Result<ProviderDefaults, String> {
        if !KINDS.contains(&kind)
            || value.is_empty()
            || value.len() > 200
        {
            return Err("provider default is invalid".into());
        }
        if kind == "permission" && value == super::answering::ATELIER_AUTO {
            return Err("auto-approve is its own setting, not a permission mode".into());
        }
        let defaults = Self::of(provider)?;
        if let Some(why) = defaults.refuses(kind, value) {
            return Err(why.into());
        }
        // The provider's own default model is what applies with none saved.
        let value = if kind == "model" { super::model_rows::chosen(provider, value) } else { Some(value) };
        defaults.write(&self.directory, kind, value, models)?;
        self.read(provider)
    }

    /// Leaves one default to the provider again.
    pub fn clear(&self, provider: &str, kind: &str, models: &[Value]) -> Result<ProviderDefaults, String> {
        if !KINDS.contains(&kind) {
            return Err("provider default is invalid".into());
        }
        Self::of(provider)?.write(&self.directory, kind, None, models)?;
        self.read(provider)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_use_the_browser_protocol_name_for_permission_mode() {
        let value = serde_json::to_value(ProviderDefaults {
            model: None,
            effort: None,
            permission_mode: Some("never".into()),
        })
        .unwrap();

        assert_eq!(value["permissionMode"], "never");
        assert!(value.get("permission_mode").is_none());
    }

    #[test]
    fn native_workbench_services_registry_preserves_provider_configuration() {
        let root = tempfile::tempdir().unwrap();
        let claude = root.path().join("claude");
        let codex = root.path().join("codex");
        fs::create_dir_all(&codex).unwrap();
        fs::write(
            codex.join("config.toml"),
            "approval_policy = \"ask\"\n[projects.x]\ntrust_level = \"trusted\"\n",
        )
        .unwrap();
        let codex_defaults = ProviderDefaultFiles::in_directory(&codex);
        let defaults = ProviderDefaultFiles::in_directory(&claude);
        codex_defaults.write("codex", "model", "gpt-5", &[]).unwrap();
        let text = fs::read_to_string(codex.join("config.toml")).unwrap();
        assert!(text.contains("model = \"gpt-5\""));
        assert!(text.contains("approval_policy = \"ask\""));
        assert!(text.contains("[projects.x]"));
        defaults.write("claude", "effort", "high", &[]).unwrap();
        assert_eq!(
            defaults.read("claude").unwrap().effort.as_deref(),
            Some("high")
        );
        defaults.write("claude", "permission", "bypassPermissions", &[]).unwrap();
        assert_eq!(defaults.read("claude").unwrap().permission_mode.as_deref(), Some("bypassPermissions"));
        codex_defaults.write("codex", "permission", "never", &[]).unwrap();
        assert_eq!(codex_defaults.read("codex").unwrap().permission_mode.as_deref(), Some("never"));
    }

    /// Ultracode is a switch Claude keeps for one session; it is not a level
    /// `effortLevel` can hold, and the CLI ignores it there.
    #[test]
    fn claude_ultracode_is_not_saved_as_the_default_effort() {
        let root = tempfile::tempdir().unwrap();
        let claude = root.path().join("claude");
        fs::create_dir_all(&claude).unwrap();
        let defaults = ProviderDefaultFiles::in_directory(&claude);
        defaults.write("claude", "effort", "high", &[]).unwrap();
        assert!(defaults.write("claude", "effort", "ultracode", &[]).is_err());
        assert_eq!(defaults.read("claude").unwrap().effort.as_deref(), Some("high"));
    }

    /// Auto-approve is not a provider default: the star for it is refused
    /// here, and starring the old automatic mode is refused too.
    #[test]
    fn auto_approve_is_not_written_into_an_accounts_settings() {
        let root = tempfile::tempdir().unwrap();
        let claude = root.path().join("claude");
        let defaults = ProviderDefaultFiles::in_directory(&claude);
        assert!(defaults.write("claude", "autoApprove", "on", &[]).is_err());
        assert!(defaults.write("claude", "permission", super::super::answering::ATELIER_AUTO, &[]).is_err());
        assert!(!claude.join(OUR_DEFAULTS).exists());
    }

    /// A default starred by an older build, in either of its two spellings,
    /// is still read.
    #[test]
    fn an_older_builds_auto_approve_default_is_still_read() {
        let root = tempfile::tempdir().unwrap();
        assert!(!legacy_auto_approve(root.path()));
        fs::write(root.path().join(OUR_DEFAULTS), r#"{"autoApprove":true}"#).unwrap();
        assert!(legacy_auto_approve(root.path()));
        fs::write(root.path().join(OUR_DEFAULTS), r#"{"permissionMode":"atelierAuto"}"#).unwrap();
        assert!(legacy_auto_approve(root.path()));
    }
}

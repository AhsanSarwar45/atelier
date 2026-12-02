//! Atomic provider-default reads and writes without a Node settings process.

use serde::Serialize;
use serde_json::{Map, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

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

pub(crate) fn managed_claude_settings() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        return PathBuf::from("/Library/Application Support/ClaudeCode/managed-settings.json");
    }
    #[cfg(target_os = "windows")]
    {
        return std::env::var_os("PROGRAMDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
            .join("ClaudeCode/managed-settings.json");
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        PathBuf::from("/etc/claude-code/managed-settings.json")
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

/// Claude's settings for a new chat on one account: the account's own
/// `settings.json`, then the project's, then managed settings, lowest
/// precedence first. Read only: steering one chat must never rewrite the
/// owner's config.
pub fn read_owner_settings(account: &Path, project: &Path) -> OwnerSettings {
    let layers = [
        account.join("settings.json"),
        project.join(".claude/settings.json"),
        project.join(".claude/settings.local.json"),
        managed_claude_settings(),
    ];
    let mut answer = OwnerSettings::default();
    for path in layers {
        let Some(settings) = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|value| value.as_object().cloned())
        else {
            continue;
        };
        if let Some(value) = settings
            .get("model")
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
        {
            answer.model = Some(value.to_string());
        }
        if let Some(value) = settings
            .get("effortLevel")
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
        {
            answer.effort = Some(value.to_string());
        }
        if let Some(value) = settings
            .get("permissions")
            .and_then(Value::as_object)
            .and_then(|permissions| permissions.get("defaultMode"))
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
        {
            answer.permission_mode = Some(value.to_string());
        }
    }
    answer
}

fn json_settings(path: &Path) -> Result<Map<String, Value>, String> {
    if !path.exists() {
        return Ok(Map::new());
    }
    serde_json::from_slice::<Value>(&fs::read(path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?
        .as_object()
        .cloned()
        .ok_or_else(|| format!("{} is not a settings object", path.display()))
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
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
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|e| e.to_string())?;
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

fn top_level_toml(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            break;
        }
        let Some((name, value)) = trimmed.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        let value = value.split('#').next()?.trim();
        if value.len() >= 2
            && matches!(value.as_bytes()[0], b'\'' | b'"')
            && value.as_bytes().last() == value.as_bytes().first()
        {
            return Some(value[1..value.len() - 1].to_string());
        }
    }
    None
}

fn set_top_level_toml(text: &str, key: &str, value: Option<&str>) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let table = lines
        .iter()
        .position(|line| line.trim_start().starts_with('['))
        .unwrap_or(lines.len());
    if let Some(at) = lines[..table].iter().position(|line| {
        line.split_once('=')
            .is_some_and(|(name, _)| name.trim() == key)
    }) {
        lines.remove(at);
    }
    if let Some(value) = value {
        let table = lines
            .iter()
            .position(|line| line.trim_start().starts_with('['))
            .unwrap_or(lines.len());
        let encoded = serde_json::to_string(value).unwrap();
        lines.insert(table, format!("{key} = {encoded}"));
    }
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    }
}

#[derive(Clone, Debug)]
pub struct ProviderDefaultFiles {
    claude: PathBuf,
    codex: PathBuf,
}

impl ProviderDefaultFiles {
    pub fn new(claude_config: &Path, codex_home: &Path) -> Self {
        Self {
            claude: claude_config.join("settings.json"),
            codex: codex_home.join("config.toml"),
        }
    }

    /// The files inside one account's directory. A profile belongs to a single
    /// provider, so only the matching one of these two is ever read or written;
    /// the other names a file that provider's CLI does not keep there.
    pub fn in_directory(directory: &Path) -> Self {
        Self::new(directory, directory)
    }

    pub fn read(&self, provider: &str) -> Result<ProviderDefaults, String> {
        match provider {
            "claude" => {
                let settings = json_settings(&self.claude)?;
                Ok(ProviderDefaults {
                    model: settings
                        .get("model")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    effort: settings
                        .get("effortLevel")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    permission_mode: settings.get("permissions").and_then(Value::as_object)
                        .and_then(|permissions| permissions.get("defaultMode"))
                        .and_then(Value::as_str).map(str::to_string),
                })
            }
            "codex" => {
                let text = fs::read_to_string(&self.codex).unwrap_or_default();
                Ok(ProviderDefaults {
                    model: top_level_toml(&text, "model"),
                    effort: top_level_toml(&text, "model_reasoning_effort"),
                    permission_mode: top_level_toml(&text, "approval_policy"),
                })
            }
            _ => Err("provider must be claude or codex".into()),
        }
    }

    pub fn write(&self, provider: &str, kind: &str, value: &str) -> Result<ProviderDefaults, String> {
        if !matches!(kind, "model" | "effort" | "permission")
            || value.is_empty()
            || value.len() > 200
        {
            return Err("provider default is invalid".into());
        }
        if kind == "permission" && value == super::answering::ATELIER_AUTO {
            return Err("auto-approve is its own setting, not a permission mode".into());
        }
        match provider {
            "claude" => {
                if kind == "effort" && value == "max" {
                    return Err("Claude does not allow Max as a persisted default".into());
                }
                // Ultracode is a session switch, not a level `effortLevel` holds.
                if kind == "effort" && value == "ultracode" {
                    return Err("Claude keeps Ultracode for one session; it is not a persisted default".into());
                }
                let mut settings = json_settings(&self.claude)?;
                let key = if kind == "model" { "model" } else if kind == "effort" { "effortLevel" } else { "permissions" };
                if kind == "permission" {
                    let permissions = settings.entry(key).or_insert_with(|| Value::Object(Map::new()));
                    permissions.as_object_mut().ok_or("Claude permissions setting is not an object")?
                        .insert("defaultMode".into(), Value::String(value.into()));
                } else if kind == "model" && value == "default" {
                    settings.remove(key);
                } else {
                    settings.insert(key.into(), Value::String(value.into()));
                }
                let mut bytes = serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?;
                bytes.push(b'\n');
                atomic_write(&self.claude, &bytes)?;
            }
            "codex" => {
                let text = fs::read_to_string(&self.codex).unwrap_or_default();
                let key = if kind == "model" { "model" } else if kind == "effort" { "model_reasoning_effort" } else { "approval_policy" };
                let value = (kind != "model" || value != "default").then_some(value);
                atomic_write(
                    &self.codex,
                    set_top_level_toml(&text, key, value).as_bytes(),
                )?;
            }
            _ => return Err("provider must be claude or codex".into()),
        }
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
        let defaults = ProviderDefaultFiles::new(&claude, &codex);
        defaults.write("codex", "model", "gpt-5").unwrap();
        let text = fs::read_to_string(codex.join("config.toml")).unwrap();
        assert!(text.contains("model = \"gpt-5\""));
        assert!(text.contains("approval_policy = \"ask\""));
        assert!(text.contains("[projects.x]"));
        defaults.write("claude", "effort", "high").unwrap();
        assert_eq!(
            defaults.read("claude").unwrap().effort.as_deref(),
            Some("high")
        );
        defaults.write("claude", "permission", "bypassPermissions").unwrap();
        assert_eq!(defaults.read("claude").unwrap().permission_mode.as_deref(), Some("bypassPermissions"));
        defaults.write("codex", "permission", "never").unwrap();
        assert_eq!(defaults.read("codex").unwrap().permission_mode.as_deref(), Some("never"));
    }

    /// Ultracode is a switch Claude keeps for one session; it is not a level
    /// `effortLevel` can hold, and the CLI ignores it there.
    #[test]
    fn claude_ultracode_is_not_saved_as_the_default_effort() {
        let root = tempfile::tempdir().unwrap();
        let claude = root.path().join("claude");
        fs::create_dir_all(&claude).unwrap();
        let defaults = ProviderDefaultFiles::new(&claude, &root.path().join("codex"));
        defaults.write("claude", "effort", "high").unwrap();
        assert!(defaults.write("claude", "effort", "ultracode").is_err());
        assert_eq!(defaults.read("claude").unwrap().effort.as_deref(), Some("high"));
    }

    /// Auto-approve is not a provider default: the star for it is refused
    /// here, and starring the old automatic mode is refused too.
    #[test]
    fn auto_approve_is_not_written_into_an_accounts_settings() {
        let root = tempfile::tempdir().unwrap();
        let claude = root.path().join("claude");
        let defaults = ProviderDefaultFiles::new(&claude, &root.path().join("codex"));
        assert!(defaults.write("claude", "autoApprove", "on").is_err());
        assert!(defaults.write("claude", "permission", super::super::answering::ATELIER_AUTO).is_err());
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

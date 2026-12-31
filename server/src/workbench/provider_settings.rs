//! One account's provider settings, read and written key by key.
//!
//! Each provider's adapter names its settings files, which may be layered, and
//! the browser wants to show a value and say which file it came from. So a read
//! answers every layer's whole document rather than a merged view, and a write
//! names the one layer it changes. Everything the patch does not name — unknown
//! keys, key order, comments, unrelated tables — must come out of a write
//! exactly as it went in.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use toml_edit::{DocumentMut, InlineTable, Item, Table};

use super::provider_defaults::{atomic_write, atomic_write_as};
use crate::provider_cli::capabilities::Settings;
use crate::provider_cli::files::{Format, SettingsFile, SettingsOf};

/// The largest patch a write accepts, so a runaway client cannot fill a disk.
const MAX_PATCH_KEYS: usize = 500;

/// Whose settings: one account's own directory, or one project's checkout.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "scope", rename_all = "camelCase")]
pub enum Scope {
    #[serde(rename_all = "camelCase")]
    Account {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile_id: Option<String>,
    },
    Project {
        #[serde(rename = "projectPath")]
        path: PathBuf,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerFile {
    pub layer: &'static str,
    pub path: PathBuf,
    pub exists: bool,
    pub writable: bool,
    /// The whole document as JSON (TOML converted). `{}` when the file is
    /// missing; `null` alongside `error` when it is there but unreadable.
    pub value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSettingsView {
    pub files: Vec<LayerFile>,
}

/// The files of one scope, weakest first. `account_dir` is the account's own
/// folder and is only consulted for the account scope.
fn files_in(settings: &dyn Settings, scope: &Scope, account_dir: &Path) -> Vec<SettingsFile> {
    settings.files(match scope {
        Scope::Account { .. } => SettingsOf::Account(account_dir),
        Scope::Project { path } => SettingsOf::Project(path),
    })
}

/// Every layer's whole document, so the browser can work out the effective
/// value and say which file it came from.
pub fn read(settings: &dyn Settings, scope: &Scope, account_dir: &Path) -> Result<ProviderSettingsView, String> {
    if let Scope::Project { path } = scope {
        if !path.is_absolute() {
            return Err("projectPath must be absolute".into());
        }
    }
    let files = files_in(settings, scope, account_dir)
        .into_iter()
        .map(|SettingsFile { layer, path, format, writable }| {
            let exists = path.is_file();
            let (value, error) = if !exists {
                (Value::Object(Map::new()), None)
            } else {
                match load(format, &path) {
                    Ok(value) => (value, None),
                    Err(error) => (Value::Null, Some(error)),
                }
            };
            LayerFile {
                layer,
                path,
                exists,
                writable,
                value,
                error,
            }
        })
        .collect();
    Ok(ProviderSettingsView { files })
}

/// Change the named keys of one layer and answer the scope as it now reads.
///
/// Each patch key is a dotted path; a `null` value deletes that key and any
/// parent object or table the deletion leaves empty. A file that is there but
/// does not parse is refused and left as it is.
pub fn write(
    settings: &dyn Settings,
    scope: &Scope,
    account_dir: &Path,
    layer: &str,
    patch: &Map<String, Value>,
) -> Result<ProviderSettingsView, String> {
    if patch.len() > MAX_PATCH_KEYS {
        return Err(format!("a patch names at most {MAX_PATCH_KEYS} keys"));
    }
    let SettingsFile { path, format, writable, .. } = files_in(settings, scope, account_dir)
        .into_iter()
        .find(|file| file.layer == layer)
        .ok_or_else(|| {
            let of = match scope {
                Scope::Account { .. } => "an account",
                Scope::Project { .. } => "a project",
            };
            format!("There are no \"{layer}\" settings for {of}.")
        })?;
    if !writable {
        return Err(format!(
            "{} is set by system policy and can't be edited here",
            path.display()
        ));
    }
    let paths: Vec<Vec<&str>> = patch
        .keys()
        .map(|key| key.split('.').collect::<Vec<_>>())
        .collect();
    if let Some(bad) = patch
        .keys()
        .zip(&paths)
        .find(|(_, parts)| parts.iter().any(|part| part.is_empty()))
    {
        return Err(format!("\"{}\" is not a settings key", bad.0));
    }
    rewrite(&path, |existing| match format {
        Format::Json => patch_json(&path, existing, &paths, patch),
        Format::Toml => patch_toml(&path, existing, &paths, patch),
    })?;
    read(settings, scope, account_dir)
}

/// Change a settings file. `edit` gets its text, or none when it is missing,
/// and answers the new contents or refuses with a sentence. The old contents
/// are kept in a backup. One file is changed at a time, so that of two changes
/// at once neither undoes the other: `edit` must not change a file itself.
pub(crate) fn rewrite(
    path: &Path,
    edit: impl FnOnce(Option<&str>) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    static CHANGING: Mutex<()> = Mutex::new(());
    let _changing = CHANGING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let existing = read_existing(path)?;
    let bytes = edit(existing.as_deref())?;
    if existing.is_none() {
        return atomic_write(path, &bytes);
    }
    fs::copy(path, backup_of(path))
        .map_err(|error| format!("{} could not be backed up: {error}", path.display()))?;
    // It may be a symlink to a file that is kept elsewhere.
    let file = fs::canonicalize(path).map_err(|error| error.to_string())?;
    let permissions = fs::metadata(&file).map_err(|error| error.to_string())?.permissions();
    atomic_write_as(&file, &bytes, Some(permissions))
}

/// Change one JSON object file with [`rewrite`]. `edit` sees the parsed object
/// (empty when the file is missing) and may refuse with a sentence.
pub(crate) fn rewrite_json(
    path: &Path,
    edit: impl FnOnce(&mut Map<String, Value>) -> Result<(), String>,
) -> Result<(), String> {
    rewrite(path, |existing| {
        let mut object = existing.map_or_else(|| Ok(Map::new()), |text| parse_json(path, text))?;
        edit(&mut object)?;
        let mut bytes =
            serde_json::to_vec_pretty(&Value::Object(object)).map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        Ok(bytes)
    })
}

/// Change one TOML file with [`rewrite`], keeping comments and unrelated
/// tables.
pub(crate) fn rewrite_toml(
    path: &Path,
    edit: impl FnOnce(&mut DocumentMut) -> Result<(), String>,
) -> Result<(), String> {
    rewrite(path, |existing| {
        let mut document = existing.map_or_else(|| Ok(DocumentMut::new()), |text| parse_toml(path, text))?;
        edit(&mut document)?;
        let mut text = document.to_string();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        Ok(text.into_bytes())
    })
}

/// Put `changes` into `whole`, object by object. `null` empties a value.
pub fn merge(whole: &mut Value, changes: &Value) {
    match (whole, changes) {
        (Value::Object(whole), Value::Object(changes)) => {
            for (name, change) in changes {
                merge(whole.entry(name.clone()).or_insert(Value::Null), change);
            }
        }
        (whole, change) => *whole = change.clone(),
    }
}

/// One JSON object file as it is, `{}` when missing.
pub(crate) fn load_json(path: &Path) -> Result<Map<String, Value>, String> {
    match read_existing(path)? {
        Some(text) => parse_json(path, &text),
        None => Ok(Map::new()),
    }
}

/// One TOML file as it is, empty when missing.
pub(crate) fn load_toml(path: &Path) -> Result<DocumentMut, String> {
    match read_existing(path)? {
        Some(text) => parse_toml(path, &text),
        None => Ok(DocumentMut::new()),
    }
}

fn read_existing(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{} could not be loaded: {error}", path.display())),
    }
}

/// `settings.json.bak` beside `settings.json`: the previous contents, kept
/// until the next write replaces it.
pub(crate) fn backup_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".bak");
    PathBuf::from(name)
}

fn load(format: Format, path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("{} could not be loaded: {error}", path.display()))?;
    match format {
        Format::Json => parse_json(path, &text).map(Value::Object),
        Format::Toml => Ok(document_to_json(&parse_toml(path, &text)?)),
    }
}

fn parse_json(path: &Path, text: &str) -> Result<Map<String, Value>, String> {
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(format!(
            "{} is not a settings object; skipped",
            path.display()
        )),
        Err(_) => Err(format!(
            "{} is not valid JSON; skipped",
            path.display()
        )),
    }
}

fn parse_toml(path: &Path, text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>()
        .map_err(|_| format!("{} is not valid TOML; skipped", path.display()))
}

// ----- JSON -----

fn patch_json(
    path: &Path,
    existing: Option<&str>,
    paths: &[Vec<&str>],
    patch: &Map<String, Value>,
) -> Result<Vec<u8>, String> {
    let mut settings = match existing {
        Some(text) => parse_json(path, text)?,
        None => Map::new(),
    };
    for (parts, value) in paths.iter().zip(patch.values()) {
        set_json(&mut settings, parts, value);
    }
    let mut bytes =
        serde_json::to_vec_pretty(&Value::Object(settings)).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn set_json(object: &mut Map<String, Value>, parts: &[&str], value: &Value) {
    let Some((head, rest)) = parts.split_first() else {
        return;
    };
    if rest.is_empty() {
        if value.is_null() {
            object.shift_remove(*head);
        } else {
            object.insert(head.to_string(), value.clone());
        }
        return;
    }
    if value.is_null() {
        if let Some(Value::Object(child)) = object.get_mut(*head) {
            set_json(child, rest, value);
            if child.is_empty() {
                object.shift_remove(*head);
            }
        }
        return;
    }
    if !matches!(object.get(*head), Some(Value::Object(_))) {
        object.insert(head.to_string(), Value::Object(Map::new()));
    }
    if let Some(Value::Object(child)) = object.get_mut(*head) {
        set_json(child, rest, value);
    }
}

// ----- TOML -----

fn patch_toml(
    path: &Path,
    existing: Option<&str>,
    paths: &[Vec<&str>],
    patch: &Map<String, Value>,
) -> Result<Vec<u8>, String> {
    let mut document = match existing {
        Some(text) => parse_toml(path, text)?,
        None => DocumentMut::new(),
    };
    let root = document.as_item_mut();
    for (parts, value) in paths.iter().zip(patch.values()) {
        set_toml(root, parts, value).map_err(|what| {
            format!("{} cannot take {}: {what}", path.display(), parts.join("."))
        })?;
    }
    let mut text = document.to_string();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text.into_bytes())
}

/// Walk `parts` down from `item`, which must be table-like, creating tables
/// on the way when setting and pruning emptied ones on the way back when
/// deleting. An inline table only holds values, so what gets inserted below
/// one is shaped by the container, not by the patch.
pub(crate) fn set_toml(item: &mut Item, parts: &[&str], value: &Value) -> Result<(), String> {
    let inline = item.is_inline_table();
    let Some(table) = item.as_table_like_mut() else {
        return Err("the key above it is not a table".into());
    };
    let Some((head, rest)) = parts.split_first() else {
        return Ok(());
    };
    if rest.is_empty() {
        if value.is_null() {
            table.remove(head);
        } else if inline {
            table.insert(head, Item::Value(json_to_value(value)));
        } else {
            table.insert(head, json_to_item(value));
        }
        return Ok(());
    }
    if value.is_null() {
        if let Some(child) = table.get_mut(head) {
            if child.is_table_like() {
                set_toml(child, rest, value)?;
                if child.as_table_like().is_some_and(|child| child.is_empty()) {
                    table.remove(head);
                }
            }
        }
        return Ok(());
    }
    if !table.get(head).is_some_and(Item::is_table_like) {
        let fresh = if inline {
            Item::Value(toml_edit::Value::InlineTable(InlineTable::new()))
        } else {
            let mut fresh = Table::new();
            fresh.set_implicit(true);
            Item::Table(fresh)
        };
        table.insert(head, fresh);
    }
    let child = table.get_mut(head).ok_or("the key could not be created")?;
    set_toml(child, rest, value)
}

/// A JSON value as something that can sit at `key = ...` in a table: objects
/// become their own `[table]`, objects inside arrays become inline tables.
fn json_to_item(value: &Value) -> Item {
    match value {
        Value::Object(map) => {
            let mut table = Table::new();
            for (key, value) in map {
                table.insert(key, json_to_item(value));
            }
            Item::Table(table)
        }
        other => Item::Value(json_to_value(other)),
    }
}

/// A JSON value as a TOML value: objects become inline tables.
fn json_to_value(value: &Value) -> toml_edit::Value {
    match value {
        Value::Null => toml_edit::Value::from(""),
        Value::Bool(flag) => toml_edit::Value::from(*flag),
        Value::Number(number) => match (number.as_i64(), number.as_f64()) {
            (Some(int), _) => toml_edit::Value::from(int),
            (None, Some(float)) => toml_edit::Value::from(float),
            (None, None) => toml_edit::Value::from(number.to_string()),
        },
        Value::String(text) => toml_edit::Value::from(text.as_str()),
        Value::Array(items) => {
            let mut array = toml_edit::Array::new();
            for item in items {
                array.push(json_to_value(item));
            }
            toml_edit::Value::Array(array)
        }
        Value::Object(map) => {
            let mut table = InlineTable::new();
            for (key, value) in map {
                table.insert(key, json_to_value(value));
            }
            toml_edit::Value::InlineTable(table)
        }
    }
}

pub(crate) fn document_to_json(document: &DocumentMut) -> Value {
    item_to_json(document.as_item())
}

pub(crate) fn item_to_json(item: &Item) -> Value {
    match item {
        Item::None => Value::Null,
        Item::Value(value) => value_to_json(value),
        Item::Table(table) => table_like_to_json(table),
        Item::ArrayOfTables(tables) => Value::Array(
            tables
                .iter()
                .map(|table| table_like_to_json(table))
                .collect(),
        ),
    }
}

fn table_like_to_json(table: &dyn toml_edit::TableLike) -> Value {
    Value::Object(
        table
            .iter()
            .map(|(key, item)| (key.to_string(), item_to_json(item)))
            .collect(),
    )
}

fn value_to_json(value: &toml_edit::Value) -> Value {
    match value {
        toml_edit::Value::String(text) => Value::String(text.value().clone()),
        toml_edit::Value::Integer(int) => Value::Number((*int.value()).into()),
        toml_edit::Value::Float(float) => Number::from_f64(*float.value())
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(float.value().to_string())),
        toml_edit::Value::Boolean(flag) => Value::Bool(*flag.value()),
        toml_edit::Value::Datetime(when) => Value::String(when.value().to_string()),
        toml_edit::Value::Array(items) => Value::Array(items.iter().map(value_to_json).collect()),
        toml_edit::Value::InlineTable(table) => table_like_to_json(table),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A provider whose own settings are one file in either format, and whose
    /// projects have two.
    struct Kept(Format);

    const JSON: &Kept = &Kept(Format::Json);
    const TOML: &Kept = &Kept(Format::Toml);

    impl Settings for Kept {
        fn pages(&self) -> &'static str {
            "{}"
        }

        fn files(&self, of: SettingsOf) -> Vec<SettingsFile> {
            let format = self.0;
            let file = |layer, path, writable| SettingsFile { layer, path, format, writable };
            match of {
                SettingsOf::Account(folder) => {
                    vec![file("own", folder.join("own.settings"), true), file("computer", folder.join("computer.settings"), false)]
                }
                SettingsOf::Project(folder) => {
                    vec![file("shared", folder.join("in/shared.settings"), true), file("mine", folder.join("in/mine.settings"), true)]
                }
            }
        }
    }

    fn account() -> Scope {
        Scope::Account { profile_id: None }
    }

    fn patch(pairs: Value) -> Map<String, Value> {
        pairs.as_object().cloned().unwrap()
    }

    #[test]
    fn native_workbench_services_provider_settings_scope_reads_the_wire_shape() {
        let scope: Scope =
            serde_json::from_value(json!({"scope":"account","profileId":"azeem","provider":"codex"}))
                .unwrap();
        assert_eq!(
            scope,
            Scope::Account {
                profile_id: Some("azeem".into())
            }
        );
        let scope: Scope =
            serde_json::from_value(json!({"scope":"project","projectPath":"/x"})).unwrap();
        assert_eq!(scope, Scope::Project { path: "/x".into() });
        assert!(serde_json::from_value::<Scope>(json!({"scope":"project"})).is_err());
    }

    #[test]
    fn of_changes_at_once_none_undoes_another() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("settings.json");
        std::thread::scope(|threads| {
            for key in 0..16 {
                let file = &file;
                threads.spawn(move || {
                    rewrite_json(file, |settings| {
                        settings.insert(key.to_string(), json!(true));
                        Ok(())
                    })
                });
            }
        });
        assert_eq!(load_json(&file).unwrap().len(), 16);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_file_stays_linked_and_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let [link, file] = ["settings.json", "kept/settings.json"].map(|name| home.path().join(name));
        fs::create_dir(home.path().join("kept")).unwrap();
        fs::write(&file, "{}").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink("kept/settings.json", &link).unwrap();
        rewrite_json(&link, |settings| {
            settings.insert("model".into(), json!("neon"));
            Ok(())
        })
        .unwrap();
        assert!(link.is_symlink());
        assert_eq!(fs::read_to_string(&file).unwrap(), "{\n  \"model\": \"neon\"\n}\n");
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o640);
    }

    #[test]
    fn native_workbench_services_provider_settings_toml_write_keeps_comments_and_other_tables() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("own.settings");
        fs::write(
            &file,
            "# how I like it\nmodel = \"gpt-5\" # pinned\napproval_policy = \"ask\"\n\n[projects.\"/x\"]\ntrust_level = \"trusted\"\n\n[sandbox_workspace_write]\nnetwork_access = false\n",
        )
        .unwrap();
        let view = write(
            TOML,
            &account(),
            home.path(),
            "own",
            &patch(json!({"sandbox_workspace_write.network_access": true, "model_reasoning_effort": "high"})),
        )
        .unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("# how I like it\n"), "{text}");
        assert!(text.contains("model = \"gpt-5\" # pinned\n"), "{text}");
        assert!(
            text.contains("[projects.\"/x\"]\ntrust_level = \"trusted\"\n"),
            "{text}"
        );
        assert!(text.contains("network_access = true"), "{text}");
        assert!(
            text.contains("model_reasoning_effort = \"high\"\n"),
            "{text}"
        );
        assert!(text.ends_with('\n'));
        assert_eq!(
            view.files[0].value["sandbox_workspace_write"]["network_access"],
            json!(true)
        );
        assert_eq!(
            view.files[0].value["projects"]["/x"]["trust_level"],
            json!("trusted")
        );
        assert!(view.files[0].exists && view.files[0].writable);
        assert_eq!(
            fs::read_to_string(backup_of(&file))
                .unwrap()
                .matches("network_access = false")
                .count(),
            1
        );
    }

    #[test]
    fn native_workbench_services_provider_settings_toml_delete_prunes_an_emptied_table() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("own.settings");
        fs::write(
            &file,
            "model = \"gpt-5\"\n\n[mcp_servers.foo]\nenabled = true\n\n[mcp_servers.bar]\ncommand = \"bar\"\n",
        )
        .unwrap();
        write(
            TOML,
            &account(),
            home.path(),
            "own",
            &patch(json!({"mcp_servers.foo.enabled": null})),
        )
        .unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(!text.contains("foo"), "{text}");
        assert!(
            text.contains("[mcp_servers.bar]\ncommand = \"bar\"\n"),
            "{text}"
        );
        write(
            TOML,
            &account(),
            home.path(),
            "own",
            &patch(json!({"mcp_servers.bar.command": null})),
        )
        .unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(text, "model = \"gpt-5\"\n");
    }

    #[test]
    fn native_workbench_services_provider_settings_toml_nested_path_makes_tables_and_inline_tables(
    ) {
        let home = tempfile::tempdir().unwrap();
        write(
            TOML,
            &account(),
            home.path(),
            "own",
            &patch(json!({
                "mcp_servers.docs.command": "npx",
                "mcp_servers.docs.args": ["-y", "docs"],
                "profiles": {"fast": {"model": "mini"}},
                "notify": [{"kind": "bell", "loud": false}]
            })),
        )
        .unwrap();
        let text = fs::read_to_string(home.path().join("own.settings")).unwrap();
        assert!(
            text.contains("[mcp_servers.docs]\ncommand = \"npx\"\nargs = [\"-y\", \"docs\"]\n"),
            "{text}"
        );
        assert!(!text.contains("[mcp_servers]\n"), "{text}");
        assert!(
            text.contains("[profiles.fast]\nmodel = \"mini\"\n"),
            "{text}"
        );
        assert!(
            text.contains("notify = [{ kind = \"bell\", loud = false }]"),
            "{text}"
        );
        let view = read(TOML, &account(), home.path()).unwrap();
        assert_eq!(view.files[0].value["notify"][0]["loud"], json!(false));
        // A key under an inline table is set as a value, never as a `[table]`.
        write(
            TOML,
            &account(),
            home.path(),
            "own",
            &patch(json!({"notify.0": null, "tui.theme.name": "dark"})),
        )
        .unwrap();
        fs::write(
            home.path().join("own.settings"),
            "tui = { theme = { name = \"light\" } }\n",
        )
        .unwrap();
        write(
            TOML,
            &account(),
            home.path(),
            "own",
            &patch(json!({"tui.theme.name": "dark", "tui.other.x": 1})),
        )
        .unwrap();
        let text = fs::read_to_string(home.path().join("own.settings")).unwrap();
        assert!(text.starts_with("tui = {"), "{text}");
        assert!(text.contains("theme = { name = \"dark\" }"), "{text}");
        assert!(text.contains("other = { x = 1 }"), "{text}");
        assert!(!text.contains("[tui"), "{text}");
    }

    #[test]
    fn native_workbench_services_provider_settings_json_write_keeps_unknown_keys_and_order() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("own.settings");
        fs::write(
            &file,
            "{\n  \"zeta\": 1,\n  \"permissions\": {\"allow\": [\"Bash\"], \"defaultMode\": \"plan\"},\n  \"alpha\": {\"nested\": true}\n}\n",
        )
        .unwrap();
        let view = write(
            JSON,
            &account(),
            home.path(),
            "own",
            &patch(json!({"permissions.defaultMode": "acceptEdits", "hooks.PreToolUse.0": "x", "model": "opus"})),
        )
        .unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(
            text,
            "{\n  \"zeta\": 1,\n  \"permissions\": {\n    \"allow\": [\n      \"Bash\"\n    ],\n    \"defaultMode\": \"acceptEdits\"\n  },\n  \"alpha\": {\n    \"nested\": true\n  },\n  \"hooks\": {\n    \"PreToolUse\": {\n      \"0\": \"x\"\n    }\n  },\n  \"model\": \"opus\"\n}\n"
        );
        assert_eq!(view.files[0].layer, "own");
        assert_eq!(view.files[0].value["permissions"]["allow"], json!(["Bash"]));
        assert_eq!(view.files[1].layer, "computer");
        assert!(!view.files[1].writable);
        write(
            JSON,
            &account(),
            home.path(),
            "own",
            &patch(json!({"hooks.PreToolUse.0": null, "alpha.nested": null})),
        )
        .unwrap();
        let after: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(after.get("hooks"), None);
        assert_eq!(after.get("alpha"), None);
        assert_eq!(after["zeta"], json!(1));
    }

    #[test]
    fn native_workbench_services_provider_settings_project_scope_names_each_file() {
        let project = tempfile::tempdir().unwrap();
        let scope = Scope::Project { path: project.path().to_path_buf() };
        let nowhere = Path::new("/nowhere");
        let view = write(JSON, &scope, nowhere, "mine", &patch(json!({"model": "small"}))).unwrap();
        assert_eq!(view.files.iter().map(|f| f.layer).collect::<Vec<_>>(), ["shared", "mine"]);
        assert!(!view.files[0].exists);
        assert_eq!(view.files[0].value, json!({}));
        assert_eq!(view.files[1].path, project.path().join("in/mine.settings"));
        assert_eq!(view.files[1].value, json!({"model": "small"}));
        assert!(!backup_of(&view.files[1].path).exists(), "a first write has nothing to back up");
        assert_eq!(
            write(JSON, &scope, nowhere, "own", &patch(json!({}))).unwrap_err(),
            "There are no \"own\" settings for a project."
        );
        assert!(read(JSON, &Scope::Project { path: "relative".into() }, nowhere).is_err());
    }

    #[test]
    fn native_workbench_services_provider_settings_refuses_read_only_and_malformed_files() {
        let home = tempfile::tempdir().unwrap();
        let change = |settings: &Kept, layer: &str, pairs: Value| write(settings, &account(), home.path(), layer, &patch(pairs));
        let error = change(JSON, "computer", json!({"model": "x"})).unwrap_err();
        assert!(error.contains("computer.settings"), "{error}");
        let file = home.path().join("own.settings");
        for (settings, broken, format) in [(JSON, "{ not json", "JSON"), (TOML, "model = \n", "TOML")] {
            fs::write(&file, broken).unwrap();
            assert_eq!(change(settings, "own", json!({"model": "x"})).unwrap_err(), format!("{} is not valid {format}; skipped", file.display()));
            assert_eq!(fs::read_to_string(&file).unwrap(), broken);
            assert!(!backup_of(&file).exists());
            let view = read(settings, &account(), home.path()).unwrap();
            assert_eq!(view.files[0].value, Value::Null);
            assert!(view.files[0].error.is_some());
        }
        assert!(change(TOML, "own", json!({"a..b": 1})).is_err());
    }
}

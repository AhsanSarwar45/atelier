//! Watcher presets: the built-in ones, project presets and global presets.
//! A saved preset with a built-in's id overrides it; a project preset
//! overrides a global preset. Deleting a saved
//! preset brings back what it replaced. A watcher keeps the copy it was added
//! with, so changing a preset changes only watchers added afterwards.

use super::ledger::{read, write};
use super::watchers::{built_in, COOLDOWN, KINDS};
use super::{ApiError, WorkbenchState};
use serde_json::{json, Value};

/// The kinds of watcher. The kind decides when it runs and where its replies
/// go (docs/designs/watchers-and-topics.md §3, §4): a guard checks each stop,
/// the Scribe keeps the ledger on a timer.
pub(super) const WATCHER_KINDS: [&str; 2] = ["guard", "scribe"];

/// Where a saved preset lives, as `(name, scope_key)`, from the least to the
/// most specific. Without a project, only the presets for every project.
fn places(project: Option<&str>) -> Vec<(&'static str, String)> {
    let mut all = vec![("install", "install".to_string())];
    if let Some(project) = project {
        all.push(("project", format!("project:{project}")));
    }
    all
}

fn place_key(project: Option<&str>, place: Option<&str>) -> Result<String, ApiError> {
    places(project).into_iter().find(|(name, _)| Some(*name) == place).map(|(_, key)| key)
        .ok_or_else(|| ApiError::from(if project.is_some() { "scope is project or install" } else { "scope is install without a project" }.to_string()))
}

/// The preset actions: `presets`, `preset.save` and `preset.delete`, for
/// `project` or, without one, for every project.
pub(super) async fn act(state: &WorkbenchState, project: Option<&str>, action: &str, ask: &Value) -> Result<Value, ApiError> {
    match action {
        "presets" => Ok(json!({"presets": effective(state, project).await?})),
        "preset.save" => save(state, project, ask).await,
        "preset.delete" => delete(state, project, ask).await,
        other => Err(format!("{other} is not a preset action").into()),
    }
}

/// Each place's saved presets, from the least to the most specific.
async fn saved(state: &WorkbenchState, project: Option<&str>) -> Result<Vec<(&'static str, Vec<Value>)>, ApiError> {
    let mut found = Vec::new();
    for (name, key) in places(project) {
        let presets = read(state, move |db| {
            let mut statement = db.prepare("SELECT preset FROM watcher_preset WHERE scope_key = ?1 ORDER BY id").map_err(|e| e.to_string())?;
            let rows = statement.query_map(rusqlite::params![key], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
            rows.map(|row| row.map_err(|e| e.to_string()).map(|text| serde_json::from_str::<Value>(&text).unwrap_or(Value::Null)))
                .collect::<Result<Vec<_>, String>>()
        }).await?;
        found.push((name, presets.into_iter().filter(Value::is_object).collect()));
    }
    Ok(found)
}

/// Every preset a chat in `project` is offered, each with `savedIn` (where
/// it is saved, or null for a built-in) and `replaces` (what it brings back
/// when deleted, or null).
pub(super) async fn effective(state: &WorkbenchState, project: Option<&str>) -> Result<Vec<Value>, ApiError> {
    let mut all: Vec<Value> = built_in().into_iter().map(|mut p| {
        p["savedIn"] = Value::Null;
        p["replaces"] = Value::Null;
        p
    }).collect();
    for (place, presets) in saved(state, project).await? {
        for mut preset in presets {
            let earlier = all.iter().position(|known| known["id"] == preset["id"]);
            preset["savedIn"] = json!(place);
            preset["replaces"] = match earlier {
                Some(at) => {
                    let mut was = all.remove(at);
                    if let Some(fields) = was.as_object_mut() {
                        fields.remove("replaces");
                    }
                    was
                }
                None => Value::Null,
            };
            all.push(preset);
        }
    }
    let order = |p: &Value| built_in().iter().position(|b| b["id"] == p["id"]).unwrap_or(usize::MAX);
    all.sort_by(|a, b| order(a).cmp(&order(b)).then_with(|| a["name"].as_str().cmp(&b["name"].as_str())));
    Ok(all)
}

/// The preset as it is stored, or why it cannot be.
fn checked(preset: &Value) -> Result<Value, String> {
    let text = |key: &str| preset.get(key).and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty());
    let id = text("id").ok_or("a preset needs an id")?;
    if id.len() > 40 || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') || id.starts_with('-') {
        return Err(format!("the id {id:?} must be up to 40 lower-case letters, digits and dashes"));
    }
    let name = text("name").ok_or("a preset needs a name")?;
    let prompt = text("prompt").ok_or("a preset needs a prompt")?;
    let scope = text("scope").unwrap_or("tree");
    if !matches!(scope, "tree" | "chat") {
        return Err(format!("scope is tree (the chat and its workers) or chat, not {scope}"));
    }
    let output = text("output").unwrap_or("notice");
    if output != "notice" {
        return Err(format!("output must be \"notice\", not {output}"));
    }
    let triggers = preset.get("triggers").cloned().unwrap_or_else(|| json!({}));
    if !triggers.is_object() {
        return Err("triggers is an object: cooldownSeconds".into());
    }
    // Events, interval and tool calls belong to the kind; any sent are dropped.
    let cooldown = match triggers.get("cooldownSeconds") {
        None | Some(Value::Null) => COOLDOWN,
        Some(value) => value.as_u64().ok_or_else(|| format!("cooldownSeconds must be an integer ≥ 0, not {value}"))?,
    };
    let returns: Vec<&str> = match preset.get("returns") {
        None | Some(Value::Null) => KINDS.to_vec(),
        Some(Value::Array(kinds)) => {
            let mut picked = Vec::new();
            for kind in kinds {
                match kind.as_str() {
                    Some(name) if KINDS.contains(&name) => {
                        if !picked.contains(&name) {
                            picked.push(name);
                        }
                    }
                    _ => return Err(format!("{kind} is not a kind of reply; use {}", KINDS.join(", "))),
                }
            }
            KINDS.iter().copied().filter(|kind| picked.contains(kind)).collect()
        }
        Some(other) => return Err(format!("returns is a list of kinds of reply, not {other}")),
    };
    if returns.is_empty() {
        return Err("a watcher returns at least one kind of reply".into());
    }
    let kind = match text("kind") {
        Some(kind) if WATCHER_KINDS.contains(&kind) => kind,
        Some(kind) => return Err(format!("{kind} is not a kind of watcher; use guard or scribe")),
        // A saved copy of a built-in keeps the built-in's kind.
        None => match super::watchers::built_in().iter().find(|b| b["id"] == id) {
            Some(built) => super::watchers::kind_of(built),
            None => super::watchers::kind_of(&json!({"returns": returns})),
        },
    };
    Ok(json!({
        "id": id, "name": name, "kind": kind, "prompt": prompt, "scope": scope, "output": output, "builtIn": false,
        "edited": true, "returns": returns, "triggers": {"cooldownSeconds": cooldown},
    }))
}

/// `preset.save`: stores `preset` for the project or every project.
async fn save(state: &WorkbenchState, project: Option<&str>, ask: &Value) -> Result<Value, ApiError> {
    let key = place_key(project, ask.get("scope").and_then(Value::as_str))?;
    let preset = checked(ask.get("preset").unwrap_or(&Value::Null)).map_err(ApiError::from)?;
    let id = preset["id"].as_str().unwrap_or_default().to_string();
    let stored = preset.clone();
    write(state, move |db| {
        db.execute(
            "INSERT INTO watcher_preset (scope_key, id, preset) VALUES (?1, ?2, ?3) ON CONFLICT(scope_key, id) DO UPDATE SET preset = excluded.preset",
            rusqlite::params![key, id, stored.to_string()],
        ).map_err(|e| e.to_string())
    }).await?;
    Ok(json!({"ok": true, "preset": preset}))
}

/// `preset.delete`: removes the preset in that scope; the built-in or global
/// preset it overrode applies again.
async fn delete(state: &WorkbenchState, project: Option<&str>, ask: &Value) -> Result<Value, ApiError> {
    let place = ask.get("scope").and_then(Value::as_str);
    let key = place_key(project, place)?;
    let id = ask.get("id").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty())
        .ok_or_else(|| ApiError::from("id is required".to_string()))?.to_string();
    let wanted = id.clone();
    let removed = write(state, move |db| {
        db.execute("DELETE FROM watcher_preset WHERE scope_key = ?1 AND id = ?2", rusqlite::params![key, wanted]).map_err(|e| e.to_string())
    }).await?;
    if removed == 0 {
        let place = if place == Some("install") { "every project" } else { "this project" };
        return Err(format!("No saved preset {id} in {place}").into());
    }
    let now = effective(state, project).await?.into_iter().find(|p| p["id"] == id.as_str());
    Ok(json!({"ok": true, "preset": now}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Value {
        json!({"id": "api-guard", "name": "API guard", "prompt": "Flag API changes.",
               "triggers": {"events": ["turn-end"], "intervalSeconds": 600, "toolCalls": 5}})
    }

    #[test]
    fn a_full_preset_is_kept_with_defaults_filled_in() {
        let preset = checked(&base()).unwrap();
        assert_eq!(preset["scope"], "tree");
        assert_eq!(preset["output"], "notice");
        assert_eq!(preset["builtIn"], false);
        assert_eq!(preset["kind"], "guard", "a preset that returns notes is a guard");
        assert_eq!(preset["edited"], true);
        assert!(preset["triggers"].get("intervalSeconds").is_none(), "the interval belongs to the kind: {preset}");
        assert_eq!(preset["triggers"]["cooldownSeconds"], COOLDOWN);
        assert_eq!(preset["returns"], json!(KINDS));
    }

    #[test]
    fn the_kinds_a_preset_returns_and_its_cooldown_are_kept() {
        let mut preset = base();
        preset["returns"] = json!(["asks", "entries", "asks"]);
        preset["triggers"]["cooldownSeconds"] = json!(600);
        let kept = checked(&preset).unwrap();
        assert_eq!(kept["returns"], json!(["entries", "asks"]));
        assert_eq!(kept["triggers"]["cooldownSeconds"], 600);
    }

    #[test]
    fn bad_triggers_and_ids_are_refused() {
        let with = |path: &str, value: Value| {
            let mut preset = base();
            preset.pointer_mut(path).map(|slot| *slot = value);
            checked(&preset)
        };
        let mut preset = base();
        preset["kind"] = json!("lunch");
        assert!(checked(&preset).unwrap_err().contains("not a kind of watcher"));
        let mut preset = base();
        preset["triggers"]["cooldownSeconds"] = json!(-1);
        assert!(checked(&preset).unwrap_err().contains("must be an integer"));
        assert!(with("/id", json!("Has Spaces")).unwrap_err().contains("lower-case"));
        assert!(with("/prompt", json!("  ")).unwrap_err().contains("prompt"));
        let mut preset = base();
        preset["returns"] = json!([]);
        assert!(checked(&preset).unwrap_err().contains("at least one"));
        preset["returns"] = json!(["gossip"]);
        assert!(checked(&preset).unwrap_err().contains("not a kind"));
    }
}

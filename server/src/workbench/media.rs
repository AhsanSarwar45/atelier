//! Native content-addressed presentation media and objective PNG evidence.

use base64::Engine;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
use std::path::Path;

const IMAGE_LIMIT: usize = 25 * 1024 * 1024;
/// What one attached file may weigh.
///
/// Far above the image limit because this is the limit for a video, and a
/// short screen recording is tens of megabytes before anyone has done anything
/// unusual. It is a limit rather than an absence of one: the bytes cross the
/// wire base64'd, which costs a third again, and a file with no limit at all is
/// a way to fill the user's disk by dragging the wrong thing into a chat.
pub const ATTACHMENT_LIMIT: usize = 100 * 1024 * 1024;
const ARTIFACT_LIMIT: usize = 1024 * 1024;
const COMPOSITION_LIMIT: usize = 8 * 1024 * 1024;
const PNG_MAGIC: &[u8] = &[137, 80, 78, 71, 13, 10, 26, 10];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageKind {
    Png,
    Jpg,
    Gif,
    Webp,
}
impl ImageKind {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpg => "jpg",
            Self::Gif => "gif",
            Self::Webp => "webp",
        }
    }
}

pub fn image_kind(bytes: &[u8]) -> Option<ImageKind> {
    if bytes.starts_with(PNG_MAGIC) {
        Some(ImageKind::Png)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageKind::Jpg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(ImageKind::Gif)
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some(ImageKind::Webp)
    } else {
        None
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn keep_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    fs::create_dir_all(path.parent().ok_or("media path has no parent")?)
        .map_err(|e| e.to_string())?;
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => file.write_all(bytes).map_err(|e| e.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

pub fn import_image(bytes: &[u8], label: &str, directory: &Path) -> Result<String, String> {
    if bytes.len() > IMAGE_LIMIT {
        return Err(format!("{label} is larger than 25 MiB"));
    }
    let kind = image_kind(bytes)
        .ok_or_else(|| format!("{label} is not a PNG, JPEG, GIF, or WebP image"))?;
    let asset = format!("{}.{}", digest(bytes), kind.extension());
    keep_new(&directory.join(&asset), bytes)?;
    Ok(asset)
}

/// The extension an attachment is kept under, read off the name it arrived with.
///
/// The name comes from a browser and is never trusted as a path: only the run
/// of letters and digits after the last dot is taken, lowercased, and only when
/// it is short enough to be a real extension. Anything else — no dot, a dot in
/// a folder name, `.tar.gz`, a name that is one long word — is kept as `bin`,
/// which serves as a download and nothing else.
pub fn attachment_extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .filter(|extension| {
            (1..=12).contains(&extension.len())
                && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
        .unwrap_or_else(|| "bin".to_string())
}

/// One attached file, kept under the digest of its own bytes.
///
/// The same store the app's presentation media uses, for the same reason: a
/// file named by its content is written once however many times it is
/// attached, and the message that carries it needs to hold only the name of it.
/// Before this, an attachment's bytes rode base64 inside the event log — so a
/// video was re-sent to every browser on every snapshot and kept in the chat
/// database for good (bw-oamr.5).
pub fn import_attachment(bytes: &[u8], name: &str, directory: &Path) -> Result<String, String> {
    if bytes.is_empty() {
        return Err(format!("{name} is empty"));
    }
    if bytes.len() > ATTACHMENT_LIMIT {
        return Err(format!("{name} is larger than 100 MiB"));
    }
    let asset = format!("{}.{}", digest(bytes), attachment_extension(name));
    keep_new(&directory.join(&asset), bytes)?;
    Ok(asset)
}

pub fn existing_image(asset: &str, directory: &Path) -> Result<String, String> {
    let Some((claimed, extension)) = asset.split_once('.') else {
        return Err("--asset must name a stored PNG, JPEG, GIF, or WebP".into());
    };
    if claimed.len() != 64
        || !claimed
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || !matches!(extension, "png" | "jpg" | "gif" | "webp")
    {
        return Err("--asset must name a stored PNG, JPEG, GIF, or WebP".into());
    }
    let bytes = fs::read(directory.join(asset))
        .map_err(|_| format!("presentation asset does not exist: {asset}"))?;
    let kind = image_kind(&bytes).map(ImageKind::extension);
    if kind != Some(extension) || digest(&bytes) != claimed {
        return Err(format!(
            "presentation asset failed content validation: {asset}"
        ));
    }
    Ok(asset.to_string())
}

const ID_LIMIT: usize = 64;

/// An identifier the user will accept: a letter, then letters, digits,
/// underscores or dashes, up to 64 characters in all.
fn identifier(value: Option<&Value>, whose: &str) -> Result<String, String> {
    let named = value
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{whose} is required and must be an id"))?;
    let mut letters = named.chars();
    let starts = letters.next().is_some_and(|one| one.is_ascii_alphabetic());
    let rest = letters.all(|one| one.is_ascii_alphanumeric() || one == '_' || one == '-');
    if !starts || !rest || named.len() > ID_LIMIT {
        return Err(format!(
            "{whose} is {named}: an id must start with a letter and contain only letters, digits, underscores or dashes, up to {ID_LIMIT} characters"
        ));
    }
    Ok(named.to_string())
}

fn boolean(object: &Row, key: &str) -> Result<(), String> {
    match object.get(key) {
        None | Some(Value::Bool(_)) => Ok(()),
        Some(_) => Err(format!("{key} must be a boolean")),
    }
}

/// Every field of a scene primitive is either one of the named strings or a
/// number; the user draws nothing it cannot read as one of the two.
fn scene_fields(item: &Row, whose: &str, worded: &[&str]) -> Result<(), String> {
    for (key, entry) in item {
        if worded.contains(&key.as_str()) {
            string(Some(entry), &format!("{whose}.{key}"), 10_000)?;
        } else {
            number(Some(entry), &format!("{whose}.{key}"))?;
        }
    }
    Ok(())
}

fn mockup_components(
    components: &Value,
    ids: &mut std::collections::BTreeSet<String>,
    navigations: &mut Vec<String>,
    toggles: &mut Vec<String>,
    depth: usize,
) -> Result<(), String> {
    if depth > 5 {
        return Err("components nest deeper than 5 levels".into());
    }
    let items = components
        .as_array()
        .ok_or("components is required and must be a list")?;
    if items.len() > 60 {
        return Err(format!(
            "a screen has {}; maximum is 60",
            many(items.len(), "component")
        ));
    }
    for item in items {
        let item = row(item, "components")?;
        only_fields(
            item,
            &[
                "id", "type", "text", "label", "placeholder", "tone", "action", "children",
            ],
            "a component",
        )?;
        let id = identifier(item.get("id"), "a component id")?;
        if !ids.insert(id.clone()) {
            return Err(format!("duplicate component id \"{id}\""));
        }
        one_of(
            item,
            "type",
            &[
                "heading", "text", "button", "input", "badge", "card", "stack", "divider",
            ],
            true,
        )?;
        for worded in ["text", "label", "placeholder"] {
            optional_string(item, worded, 200)?;
        }
        one_of(
            item,
            "tone",
            &["primary", "neutral", "success", "warning"],
            false,
        )?;
        if let Some(action) = item.get("action") {
            let action = row(action, "action")?;
            only_fields(action, &["type", "screen", "target"], "an action")?;
            match action.get("type").and_then(Value::as_str) {
                Some("navigate") => {
                    navigations.push(identifier(action.get("screen"), "action.screen")?)
                }
                Some("toggle") => toggles.push(identifier(action.get("target"), "action.target")?),
                _ => {
                    return Err(
                        "an action is navigate, naming a screen, or toggle, naming a component"
                            .into(),
                    )
                }
            }
        }
        if let Some(children) = item.get("children") {
            mockup_components(children, ids, navigations, toggles, depth + 1)?;
        }
    }
    Ok(())
}

/// The artifact contract, on the presenter's side.
/// `src/workbench/visual-artifacts.ts` holds the user's side of it and
/// `tests/fixtures/presentation-corpus.json` records the verdict both reach.
/// Until this agreed, the presenter stored an artifact the user could not
/// draw, and the user answered with "Stored artifact failed validation"
/// after the agent had already said the diagram was there.
fn composition(value: &Value) -> Result<(), String> {
    let row = value.as_object().ok_or("composition must be an object")?;
    only_fields(row, &["version", "kind", "title", "description", "width", "height", "html"], "composition")?;
    if row.get("version") != Some(&Value::from(1)) { return Err("version is required and must be 1".into()); }
    required_string(row, "title", 200)?;
    optional_string(row, "description", 1000)?;
    for (name, minimum) in [("width", 160.0), ("height", 90.0)] {
        let n = row.get(name).and_then(Value::as_f64).ok_or_else(|| format!("{name} is required"))?;
        if !n.is_finite() || n.fract() != 0.0 || n < minimum || n > 4096.0 { return Err(format!("{name} is an integer from {minimum} to 4096")); }
    }
    let html = required_string(row, "html", COMPOSITION_LIMIT)?;
    if html.len() > COMPOSITION_LIMIT { return Err("composition HTML is larger than 8 MiB".into()); }
    Ok(())
}

pub fn artifact(value: &Value) -> Result<(), String> {
    if value.get("kind").and_then(Value::as_str) == Some("composition") { return composition(value); }
    if value.get("kind").and_then(Value::as_str) == Some("mesh") { return super::mesh_model::validate(value); }
    if value.get("kind").and_then(Value::as_str) == Some("render") { return super::render_model::validate(value); }
    let object = value.as_object().ok_or("an artifact is a JSON object")?;
    if object.get("version") != Some(&Value::from(1)) {
        return Err("version is required and must be 1".into());
    }
    required_string(object, "title", 200)?;
    optional_string(object, "description", 1000)?;
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .ok_or("kind is required and must be mermaid, flow, scene, mockup, render, mesh or composition")?;
    let shared = ["version", "kind", "title", "description"];
    let with = |extra: &[&str]| -> Vec<String> {
        shared
            .iter()
            .chain(extra.iter())
            .map(|one| (*one).to_string())
            .collect()
    };
    let allowed = match kind {
        "mermaid" => with(&["source"]),
        "flow" => with(&["direction", "editable", "nodes", "edges"]),
        "scene" => with(&["viewBox", "elements", "states", "scenarios"]),
        "mockup" => with(&["initialScreen", "viewport", "screens"]),
        other => {
            return Err(format!(
                "{other} is not an artifact kind: use mermaid, flow, scene, mockup, render, mesh or composition"
            ))
        }
    };
    let allowed: Vec<&str> = allowed.iter().map(String::as_str).collect();
    only_fields(object, &allowed, kind)?;

    match kind {
        "mermaid" => {
            required_string(object, "source", 50_000)?;
        }
        "flow" => {
            one_of(object, "direction", &["RIGHT", "DOWN"], false)?;
            boolean(object, "editable")?;
            let mut ids = std::collections::BTreeSet::new();
            for node in list(object, "nodes", 2, 100)? {
                let node = row(node, "nodes")?;
                only_fields(node, &["id", "label", "detail", "color"], "a node")?;
                let id = identifier(node.get("id"), "a node id")?;
                if !ids.insert(id.clone()) {
                    return Err(format!("two nodes are called {id}: node ids are unique"));
                }
                required_string(node, "label", 200)?;
                optional_string(node, "detail", 200)?;
                optional_string(node, "color", 200)?;
            }
            let edges = object
                .get("edges")
                .and_then(Value::as_array)
                .ok_or("edges is required and must be a list")?;
            if edges.len() > 200 {
                return Err(format!(
                    "edges has {}; maximum is 200",
                    many(edges.len(), "entry")
                ));
            }
            for edge in edges {
                let edge = row(edge, "edges")?;
                only_fields(edge, &["id", "from", "to", "label", "animated"], "an edge")?;
                identifier(edge.get("id"), "an edge id")?;
                for end in ["from", "to"] {
                    let named = identifier(edge.get(end), &format!("edge.{end}"))?;
                    if !ids.contains(&named) {
                        return Err(format!(
                            "an edge names {named} as its {end}, and no node has that id"
                        ));
                    }
                }
                optional_string(edge, "label", 200)?;
                boolean(edge, "animated")?;
            }
        }
        "scene" => {
            for (at, side) in list(object, "viewBox", 4, 4)?.iter().enumerate() {
                if side.as_f64().filter(|one| one.is_finite()).is_none() {
                    return Err(format!(
                        "viewBox must be four numbers; entry {} is not a number",
                        at + 1
                    ));
                }
            }
            let mut ids = std::collections::BTreeSet::new();
            let mut paths = std::collections::BTreeSet::new();
            for element in list(object, "elements", 1, 200)? {
                let element = row(element, "elements")?;
                only_fields(
                    element,
                    &[
                        "id",
                        "type",
                        "x",
                        "y",
                        "x1",
                        "y1",
                        "x2",
                        "y2",
                        "width",
                        "height",
                        "cx",
                        "cy",
                        "r",
                        "rx",
                        "ry",
                        "d",
                        "points",
                        "text",
                        "fill",
                        "stroke",
                        "strokeWidth",
                    ],
                    "an element",
                )?;
                let id = identifier(element.get("id"), "an element id")?;
                if !ids.insert(id.clone()) {
                    return Err(format!(
                        "two elements are called {id}: element ids are unique"
                    ));
                }
                one_of(
                    element,
                    "type",
                    &[
                        "rect", "circle", "ellipse", "line", "path", "polygon", "text",
                    ],
                    true,
                )?;
                if element.get("type").and_then(Value::as_str) == Some("path")
                    && element.contains_key("d")
                {
                    paths.insert(id);
                }
                scene_fields(
                    element,
                    "an element",
                    &["id", "type", "d", "points", "text", "fill", "stroke"],
                )?;
            }
            let mut state_ids = std::collections::BTreeSet::new();
            for state in list(object, "states", 1, 30)? {
                let state = row(state, "states")?;
                only_fields(
                    state,
                    &["id", "label", "detail", "duration", "changes"],
                    "a state",
                )?;
                if !state_ids.insert(identifier(state.get("id"), "a state id")?) {
                    return Err("state ids must be unique".into());
                }
                optional_string(state, "detail", 1000)?;
                required_string(state, "label", 200)?;
                if let Some(duration) = state.get("duration") {
                    let seconds = number(Some(duration), "states[].duration")?;
                    if !(0.0..=30.0).contains(&seconds) {
                        return Err("states[].duration must be between 0 and 30 seconds".into());
                    }
                }
                let changes = state
                    .get("changes")
                    .and_then(Value::as_array)
                    .ok_or("states[].changes is required and must be a list")?;
                if changes.len() > 200 {
                    return Err(format!(
                        "a state has {}; maximum is 200",
                        many(changes.len(), "change")
                    ));
                }
                for change in changes {
                    let change = row(change, "changes")?;
                    only_fields(
                        change,
                        &[
                            "element",
                            "opacity",
                            "x",
                            "y",
                            "scale",
                            "rotate",
                            "pathLength",
                            "along",
                            "progress",
                        ],
                        "a change",
                    )?;
                    let named = identifier(change.get("element"), "change.element")?;
                    if !ids.contains(&named) {
                        return Err(format!(
                            "a change moves {named}, and no element has that id"
                        ));
                    }
                    scene_fields(change, "a change", &["element", "along"])?;
                    if change.contains_key("along") || change.contains_key("progress") {
                        let path = identifier(change.get("along"), "change.along")?;
                        let progress = number(change.get("progress"), "change.progress")?;
                        if !paths.contains(&path)
                            || path == named
                            || !(0.0..=1.0).contains(&progress)
                            || change.contains_key("x")
                            || change.contains_key("y")
                        {
                            return Err("along must name another path with d; progress is 0 to 1; omit x and y".into());
                        }
                    }
                }
            }
            if object.contains_key("scenarios") {
                let mut scenario_ids = std::collections::BTreeSet::new();
                for scenario in list(object, "scenarios", 1, 12)? {
                    let scenario = row(scenario, "scenarios")?;
                    only_fields(scenario, &["id", "label", "steps"], "a scenario")?;
                    if !scenario_ids.insert(identifier(scenario.get("id"), "scenario.id")?) {
                        return Err("scenario ids must be unique".into());
                    }
                    required_string(scenario, "label", 200)?;
                    for step in list(scenario, "steps", 1, 30)? {
                        if !state_ids.contains(&identifier(Some(step), "scenario.steps[]")?) {
                            return Err("scenario steps must name existing state ids".into());
                        }
                    }
                }
            }
        }
        "mockup" => {
            let opens = identifier(object.get("initialScreen"), "initialScreen")?;
            if let Some(viewport) = object.get("viewport") {
                let viewport = row(viewport, "viewport")?;
                only_fields(viewport, &["width", "height"], "viewport")?;
                let width = number(viewport.get("width"), "viewport.width")?;
                let height = number(viewport.get("height"), "viewport.height")?;
                if !(320.0..=1920.0).contains(&width) {
                    return Err("viewport.width must be between 320 and 1920".into());
                }
                if !(240.0..=1200.0).contains(&height) {
                    return Err("viewport.height must be between 240 and 1200".into());
                }
            }
            let mut screens = std::collections::BTreeSet::new();
            let mut components = std::collections::BTreeSet::new();
            let mut navigations = Vec::new();
            let mut toggles = Vec::new();
            for screen in list(object, "screens", 1, 20)? {
                let screen = row(screen, "screens")?;
                only_fields(screen, &["id", "title", "components"], "a screen")?;
                let id = identifier(screen.get("id"), "a screen id")?;
                if !screens.insert(id.clone()) {
                    return Err(format!("two screens are called {id}: screen ids are unique"));
                }
                required_string(screen, "title", 200)?;
                mockup_components(
                    screen
                        .get("components")
                        .ok_or("a screen must have components")?,
                    &mut components,
                    &mut navigations,
                    &mut toggles,
                    0,
                )?;
            }
            if !screens.contains(&opens) {
                return Err(format!(
                    "initialScreen is {opens}, and no screen has that id"
                ));
            }
            for named in navigations {
                if !screens.contains(&named) {
                    return Err(format!(
                        "a button navigates to {named}, and no screen has that id"
                    ));
                }
            }
            for named in toggles {
                if !components.contains(&named) {
                    return Err(format!(
                        "a button toggles {named}, and no component has that id"
                    ));
                }
            }
        }
        _ => unreachable!("the kind was matched against the field allowlist above"),
    }
    Ok(())
}

fn ordered(value: &Value) -> Value {
    match value {
        Value::Array(rows) => Value::Array(rows.iter().map(ordered).collect()),
        Value::Object(row) => {
            let mut keys: Vec<_> = row.keys().collect();
            keys.sort();
            Value::Object(
                keys.into_iter()
                    .map(|key| (key.clone(), ordered(&row[key])))
                    .collect(),
            )
        }
        _ => value.clone(),
    }
}

pub fn import_artifact(
    bytes: &[u8],
    label: &str,
    directory: &Path,
) -> Result<(String, String, String), String> {
    if bytes.len() > COMPOSITION_LIMIT { return Err(format!("{label} is larger than 8 MiB")); }
    let value: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("artifact is not valid JSON: {e}"))?;
    if value.get("kind").and_then(Value::as_str) != Some("composition") && bytes.len() > ARTIFACT_LIMIT {
        return Err(format!("{label} is larger than 1 MiB"));
    }
    artifact(&value)?;
    let mut canonical = serde_json::to_vec(&ordered(&value)).map_err(|e| e.to_string())?;
    canonical.push(b'\n');
    let asset = format!("{}.artifact.json", digest(&canonical));
    keep_new(&directory.join(&asset), &canonical)?;
    Ok((
        asset,
        value["title"].as_str().unwrap().into(),
        value["kind"].as_str().unwrap().into(),
    ))
}

/// The one contract, on the presenter's side. `src/workbench/chat-widgets.ts`
/// holds the user's side of it and `tests/fixtures/presentation-corpus.json`
/// records the verdict both must reach; a rule changed here without changing
/// the corpus fails `tests/it/the_presenter_and_the_reader_agree.rs`.
///
/// Every refusal names the field at fault, because the agent that wrote the
/// payload sees only this string and cannot look at what was drawn.
pub fn widget_block(value: &Value) -> Result<String, String> {
    let object = value.as_object().ok_or("a widget is a JSON object")?;
    let kind = object
        .get("type")
        .and_then(Value::as_str)
        .ok_or("type is required and names the kind of widget")?;
    let allowed = match kind {
        "image" => &["type", "title", "asset", "alt", "caption"][..],
        "image_compare" => &["type", "title", "mode", "before", "after"][..],
        "artifact" => &["type", "title", "kind", "asset"][..],
        "metrics" | "progress" | "timeline" => &["type", "title", "items"][..],
        "chart" => &["type", "title", "chart", "series", "data"][..],
        "table" => &["type", "title", "columns", "rows"][..],
        "video" => &["type", "title", "src", "poster"][..],
        "explainer" => &[
            "type", "layout", "title", "summary", "nodes", "edges", "steps", "evidence",
        ][..],
        "task" => &["type", "event", "task", "proposal", "detail"][..],
        "grid" => &["type", "title", "event", "grid", "cell", "template", "audit"][..],
        "taskTypes" => &["type", "projectId", "scope", "summary", "change"][..],
        "control" => &["type", "control", "params"][..],
        "root-grant" => &["type", "id"][..],
        other => {
            return Err(format!(
                "{other} is not a widget type: use metrics, chart, progress, timeline, table, video, image, image_compare, artifact, explainer, task, grid, taskTypes, control or root-grant"
            ))
        }
    };
    only_fields(object, allowed, kind)?;
    if kind == "control" {
        let id = object
            .get("control")
            .and_then(Value::as_str)
            .ok_or("control is required and names an app control: run `atelier app find`")?;
        let params = match object.get("params") {
            None => serde_json::Map::new(),
            Some(Value::Object(params)) => params.clone(),
            Some(_) => return Err("params is an object of strings".into()),
        };
        crate::workbench::controls::widget(id, &params)?;
        return Ok(format!(
            "```atelier-widget\n{}\n```\n",
            serde_json::to_string(&ordered(value)).unwrap()
        ));
    }
    if kind == "root-grant" {
        let id = object.get("id").and_then(Value::as_str).unwrap_or_default();
        if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err("id is required and names a grant: atelier sudo list shows them".into());
        }
        return Ok(format!(
            "```atelier-widget\n{}\n```\n",
            serde_json::to_string(&ordered(value)).unwrap()
        ));
    }
    optional_string(object, "title", 200)?;
    match kind {
        "image" => {
            stored_image(object.get("asset"), "asset")?;
            required_string(object, "alt", 200)?;
            optional_string(object, "caption", 200)?;
        }
        "image_compare" => {
            one_of(object, "mode", &["side_by_side", "wipe"], true)?;
            for side in ["before", "after"] {
                let shot = object
                    .get(side)
                    .and_then(Value::as_object)
                    .ok_or_else(|| format!("{side} is required and must be an object"))?;
                only_fields(shot, &["asset", "alt"], side)?;
                stored_image(shot.get("asset"), &format!("{side}.asset"))?;
                required_string(shot, "alt", 200)?;
            }
        }
        "artifact" => {
            if !asset_name(object.get("asset").unwrap_or(&Value::Null), true) {
                return Err("asset must name a stored artifact, as <64 hex characters>.artifact.json".into());
            }
            one_of(object, "kind", &["mermaid", "flow", "scene", "mockup", "render", "mesh", "composition"], true)?;
        }
        "metrics" => {
            for item in list(object, "items", 1, 6)? {
                let item = row(item, "items")?;
                only_fields(item, &["label", "value", "detail", "trend"], "items")?;
                required_string(item, "label", 200)?;
                required_string(item, "value", 200)?;
                optional_string(item, "detail", 200)?;
                one_of(item, "trend", &["up", "down", "flat"], false)?;
            }
        }
        "progress" => {
            for item in list(object, "items", 1, 12)? {
                let item = row(item, "items")?;
                only_fields(item, &["label", "value", "max", "detail"], "items")?;
                required_string(item, "label", 200)?;
                number(item.get("value"), "items[].value")?;
                if let Some(max) = item.get("max") {
                    if number(Some(max), "items[].max")? <= 0.0 {
                        return Err("items[].max must be above zero".into());
                    }
                }
                optional_string(item, "detail", 200)?;
            }
        }
        "timeline" => {
            for item in list(object, "items", 1, 20)? {
                let item = row(item, "items")?;
                only_fields(item, &["label", "detail", "status"], "items")?;
                required_string(item, "label", 200)?;
                optional_string(item, "detail", 200)?;
                one_of(item, "status", &["done", "current", "next"], false)?;
            }
        }
        "chart" => {
            one_of(object, "chart", &["bar", "line"], true)?;
            let series = list(object, "series", 1, 4)?;
            for one in series {
                let one = row(one, "series")?;
                only_fields(one, &["name", "color"], "series")?;
                required_string(one, "name", 200)?;
                optional_string(one, "color", 200)?;
            }
            let width = series.len();
            for point in list(object, "data", 1, 30)? {
                let point = row(point, "data")?;
                only_fields(point, &["label", "values"], "data")?;
                required_string(point, "label", 200)?;
                let values = point
                    .get("values")
                    .and_then(Value::as_array)
                    .ok_or("data[].values is required and must be a list of numbers")?;
                if values.len() != width {
                    return Err(format!(
                        "data[].values has {} for {}; provide one value per series",
                        many(values.len(), "number"),
                        many(width, "series entry")
                    ));
                }
                for one in values {
                    number(Some(one), "data[].values")?;
                }
            }
        }
        "table" => {
            let columns = list(object, "columns", 1, 8)?;
            for column in columns {
                string(Some(column), "columns[]", 200)?;
            }
            let width = columns.len();
            let rows = object
                .get("rows")
                .and_then(Value::as_array)
                .ok_or("rows is required and must be a list of rows")?;
            if rows.len() > 30 {
                return Err(format!(
                    "rows has {}; maximum is 30",
                    many(rows.len(), "row")
                ));
            }
            for cells in rows {
                let cells = cells
                    .as_array()
                    .ok_or("every row is a list of cells")?;
                if cells.len() != width {
                    return Err(format!(
                        "a row has {} for {}; each row must match the columns",
                        many(cells.len(), "cell"),
                        many(width, "column")
                    ));
                }
                for cell in cells {
                    string(Some(cell), "a table cell", 200)?;
                }
            }
        }
        "video" => {
            media_source(object.get("src"), "src")?;
            if object.contains_key("poster") {
                media_source(object.get("poster"), "poster")?;
            }
        }
        "explainer" => {
            one_of(object, "layout", &["flow", "sequence", "cycle", "layers"], false)?;
            optional_string(object, "summary", 200)?;
            let nodes = list(object, "nodes", 2, 12)?;
            let mut ids = std::collections::BTreeSet::new();
            for node in nodes {
                let node = row(node, "nodes")?;
                only_fields(node, &["id", "label", "detail"], "nodes")?;
                let id = required_string(node, "id", 200)?;
                required_string(node, "label", 200)?;
                optional_string(node, "detail", 200)?;
                if !ids.insert(id.to_string()) {
                    return Err(format!("two nodes are called {id}: node ids are unique"));
                }
            }
            for edge in list(object, "edges", 1, 20)? {
                let edge = row(edge, "edges")?;
                only_fields(edge, &["from", "to", "label"], "edges")?;
                for end in ["from", "to"] {
                    let named = required_string(edge, end, 200)?;
                    if !ids.contains(named) {
                        return Err(format!("an edge names {named} as its {end}, and no node has that id"));
                    }
                }
                optional_string(edge, "label", 200)?;
            }
            for step in list(object, "steps", 1, 12)? {
                let step = row(step, "steps")?;
                only_fields(step, &["label", "detail", "active"], "steps")?;
                required_string(step, "label", 200)?;
                optional_string(step, "detail", 200)?;
                let active = step
                    .get("active")
                    .and_then(Value::as_array)
                    .filter(|lit| !lit.is_empty())
                    .ok_or("steps[].active must list at least one node to highlight")?;
                for named in active {
                    let named = string(Some(named), "steps[].active", 200)?;
                    if !ids.contains(named) {
                        return Err(format!("a step highlights {named}, but no node has that id"));
                    }
                }
            }
            if let Some(evidence) = object.get("evidence") {
                let evidence = evidence
                    .as_array()
                    .filter(|lit| lit.len() <= 12)
                    .ok_or("evidence is a list of at most 12 entries")?;
                for one in evidence {
                    let one = row(one, "evidence")?;
                    only_fields(one, &["label", "path", "line"], "evidence")?;
                    required_string(one, "label", 200)?;
                    let path = required_string(one, "path", 4096)?;
                    if !absolute(path) {
                        return Err(format!("evidence[].path is {path}, and evidence paths are absolute"));
                    }
                    if let Some(line) = one.get("line") {
                        if line.as_u64().is_none_or(|at| at == 0) {
                            return Err("evidence[].line must be an integer ≥ 1".into());
                        }
                    }
                }
            }
        }
        "task" => {
            // The card `atelier task` prints: the action that produced it and
            // the task as it stood after (workbench/tasks).
            let events = [
                crate::workbench::tasks::AGENT_ACTIONS,
                crate::workbench::tasks::OWNER_ACTIONS,
            ]
            .concat();
            one_of(object, "event", &events, true)?;
            // A proposal's card carries the draft, not a task: it has no
            // number until the user says Create task.
            if object.get("event").and_then(Value::as_str) == Some("propose") {
                if object.contains_key("task") {
                    return Err("a propose card must have proposal, not task".into());
                }
                let proposal = object
                    .get("proposal")
                    .and_then(Value::as_object)
                    .ok_or("proposal is required and must be an object")?;
                required_string(proposal, "projectId", 400)?;
                if proposal.get("id").and_then(Value::as_i64).is_none_or(|n| n < 1) {
                    return Err("proposal.id is a whole number from 1 upwards".into());
                }
                let kind = required_string(proposal, "type", 40)?;
                if !crate::workbench::tasks::catalog::valid_name(kind) {
                    return Err(format!("proposal.type {kind} is not a task type name"));
                }
                required_string(proposal, "title", 480)?;
                return Ok(format!(
                    "```atelier-widget\n{}\n```\n",
                    serde_json::to_string(&ordered(value)).unwrap()
                ));
            }
            if object.contains_key("proposal") {
                return Err("only a propose card can have proposal".into());
            }
            let task = object
                .get("task")
                .and_then(Value::as_object)
                .ok_or("task is required and must be an object")?;
            required_string(task, "projectId", 400)?;
            if task.get("number").and_then(Value::as_i64).is_none_or(|n| n < 1) {
                return Err("task.number is a whole number from 1 upwards".into());
            }
            let kind = required_string(task, "type", 40)?;
            // Built-in or one a project made (tasks/catalog.rs).
            if !crate::workbench::tasks::catalog::valid_name(kind) {
                return Err(format!("task.type {kind} is not a task type name"));
            }
            required_string(task, "title", 480)?;
            one_of(task, "status", crate::workbench::tasks::STATUSES, true)?;
        }
        "taskTypes" => {
            // The card a task types change prints (tasks/catalog.rs): what
            // changed, and the change's id for the user's Undo.
            required_string(object, "projectId", 400)?;
            one_of(object, "scope", &["install", "project"], true)?;
            required_string(object, "summary", 1000)?;
            required_string(object, "change", 100)?;
        }
        "grid" => {
            // The card `atelier grid` prints (docs/grids.md): the change and
            // the grid as it stood after; a template change carries the
            // template instead of a grid.
            one_of(object, "event", crate::workbench::grids::WIDGET_EVENTS, true)?;
            let event = object.get("event").and_then(Value::as_str).unwrap_or("");
            match object.get("grid") {
                Some(Value::Object(grid)) => {
                    required_string(grid, "projectId", 400)?;
                    let slug = required_string(grid, "slug", 64)?;
                    if !crate::workbench::grids::valid_id(slug) {
                        return Err(format!("grid.slug {slug} is not a grid id"));
                    }
                    one_of(grid, "status", crate::workbench::grids::STATUSES, true)?;
                }
                None | Some(Value::Null) if event == "template" => {}
                _ => return Err("grid is required and must be an object (the grid summary)".into()),
            }
            if event == "template" {
                let template = object
                    .get("template")
                    .and_then(Value::as_object)
                    .ok_or("template is required for a template card and is an object")?;
                required_string(template, "name", 64)?;
            } else if object.get("template").is_some_and(|t| !t.is_object()) {
                return Err("template is an object".into());
            }
            if let Some(cell) = object.get("cell").filter(|c| !c.is_null()) {
                let cell = cell.as_object().ok_or("cell is an object: {row, col, state, …}")?;
                required_string(cell, "row", 64)?;
                required_string(cell, "col", 64)?;
                one_of(cell, "state", crate::workbench::grids::STATES, true)?;
            }
            if let Some(audit) = object.get("audit").filter(|a| !a.is_null()) {
                let audit = audit.as_object().ok_or("audit is an object: {passed, reopened, cells}")?;
                for key in ["passed", "reopened"] {
                    if audit.get(key).and_then(Value::as_i64).is_none_or(|n| n < 0) {
                        return Err(format!("audit.{key} is a whole number from 0 upwards"));
                    }
                }
            }
        }
        _ => unreachable!("the type was matched against the field allowlist above"),
    }
    Ok(format!(
        "```atelier-widget\n{}\n```\n",
        serde_json::to_string(&ordered(value)).unwrap()
    ))
}

type Row = serde_json::Map<String, Value>;

/// Counts in a refusal, so one of something never reads as "1 cells".
fn many(count: usize, noun: &str) -> String {
    if count == 1 {
        return format!("1 {noun}");
    }
    match noun.strip_suffix('y') {
        Some(stem) => format!("{count} {stem}ies"),
        None => format!("{count} {noun}s"),
    }
}

fn only_fields(object: &Row, allowed: &[&str], whose: &str) -> Result<(), String> {
    match object.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(unknown) => Err(format!(
            "{whose} has an unknown field {unknown}; allowed fields: {}",
            allowed.join(", ")
        )),
        None => Ok(()),
    }
}

fn row<'a>(value: &'a Value, whose: &str) -> Result<&'a Row, String> {
    value
        .as_object()
        .ok_or_else(|| format!("every entry in {whose} is an object"))
}

fn string<'a>(value: Option<&'a Value>, whose: &str, max: usize) -> Result<&'a str, String> {
    let text = value
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{whose} is required and must be a string"))?;
    if text.trim().is_empty() {
        return Err(format!("{whose} must not be empty"));
    }
    if text.len() > max {
        return Err(format!(
            "{whose} is {} characters; maximum is {max}",
            text.len()
        ));
    }
    Ok(text)
}

fn required_string<'a>(object: &'a Row, key: &str, max: usize) -> Result<&'a str, String> {
    string(object.get(key), key, max)
}

/// Absent is allowed; present-but-null is not, because the user tells the
/// two apart and a payload that means "no title" leaves the key out.
fn optional_string(object: &Row, key: &str, max: usize) -> Result<(), String> {
    match object.get(key) {
        None => Ok(()),
        Some(value) => string(Some(value), key, max).map(|_| ()),
    }
}

fn one_of(object: &Row, key: &str, allowed: &[&str], required: bool) -> Result<(), String> {
    match object.get(key) {
        None if !required => Ok(()),
        None => Err(format!("{key} is required and must be one of {}", allowed.join(", "))),
        Some(value) => match value.as_str() {
            Some(word) if allowed.contains(&word) => Ok(()),
            _ => Err(format!("{key} is one of {}", allowed.join(", "))),
        },
    }
}

fn number(value: Option<&Value>, whose: &str) -> Result<f64, String> {
    value
        .and_then(Value::as_f64)
        .filter(|one| one.is_finite())
        .ok_or_else(|| format!("{whose} is required and must be a number"))
}

fn list<'a>(object: &'a Row, key: &str, least: usize, most: usize) -> Result<&'a Vec<Value>, String> {
    let items = object
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{key} is required and must be a list"))?;
    if items.len() < least {
        return Err(format!("{key} is empty, and needs at least {least}"));
    }
    if items.len() > most {
        return Err(format!(
            "{key} has {}; maximum is {most}",
            many(items.len(), "entry")
        ));
    }
    Ok(items)
}

fn absolute(path: &str) -> bool {
    path.starts_with('/')
        || path
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
            && path.as_bytes().get(1) == Some(&b':')
            && matches!(path.as_bytes().get(2), Some(b'/' | b'\\'))
}

fn media_source(value: Option<&Value>, whose: &str) -> Result<(), String> {
    let source = string(value, whose, 4096)?;
    let scheme = ["http:", "https:", "data:video/", "blob:", "file:"]
        .iter()
        .any(|start| source.starts_with(start));
    if scheme || absolute(source) {
        return Ok(());
    }
    Err(format!(
        "{whose} is {source}: name an absolute path, or a http, https, data:video, blob or file location"
    ))
}

fn stored_image(value: Option<&Value>, whose: &str) -> Result<(), String> {
    if asset_name(value.unwrap_or(&Value::Null), false) {
        return Ok(());
    }
    Err(format!(
        "{whose} must name a stored image, as <64 hex characters> and .png, .jpg, .gif or .webp"
    ))
}

fn fenced<'a>(text: &'a str, language: &str) -> Vec<&'a str> {
    let marker = format!("```{language}");
    let mut rest = text;
    let mut found = Vec::new();
    while let Some(start) = rest.find(&marker) {
        let after = &rest[start + marker.len()..];
        let after = after
            .strip_prefix('\n')
            .or_else(|| after.trim_start_matches([' ', '\t']).strip_prefix('\n'));
        let Some(after) = after else { break };
        let Some(end) = after.find("\n```") else {
            break;
        };
        found.push(&after[..end]);
        rest = &after[end + 4..];
    }
    found
}
pub fn widget_specs(text: &str) -> Vec<Value> {
    fenced(text, "atelier-widget")
        .into_iter()
        .filter_map(|source| serde_json::from_str::<Value>(source).ok())
        .filter(|value| widget_block(value).is_ok())
        .collect()
}

fn image(cwd: &Path, named: &Value, fallback: &str) -> Option<Value> {
    let root = fs::canonicalize(cwd).ok()?;
    let path = fs::canonicalize(root.join(named["path"].as_str()?)).ok()?;
    if !path.starts_with(&root) {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let mime = match image_kind(&bytes)? {
        ImageKind::Png => "image/png",
        ImageKind::Jpg => "image/jpeg",
        ImageKind::Gif => "image/gif",
        ImageKind::Webp => "image/webp",
    };
    Some(
        serde_json::json!({"mime":mime,"dataUrl":format!("data:{mime};base64,{}",base64::engine::general_purpose::STANDARD.encode(bytes)),"alt":named["caption"].as_str().filter(|s|!s.is_empty()).unwrap_or(fallback)}),
    )
}
pub fn comparison_specs(text: &str, cwd: &Path) -> Vec<Value> {
    fenced(text,"atelier-image-compare").into_iter().filter_map(|source|serde_json::from_str::<Value>(source).ok()).filter_map(|spec|{let mode=spec["mode"].as_str().unwrap_or("side_by_side");if !matches!(mode,"side_by_side"|"wipe"){return None}Some(serde_json::json!({"mode":mode,"before":image(cwd,&spec["before"],"Before")?,"after":image(cwd,&spec["after"],"After")?}))}).collect()
}

fn option<'a>(args: &'a [String], name: &str) -> Result<Option<&'a str>, String> {
    let mut found = None;
    for pair in args.get(1..).unwrap_or_default().chunks(2) {
        if pair.len() != 2 {
            return Err(format!("missing value for {}", pair[0]));
        }
        if pair[0] == name {
            if found.is_some() {
                return Err(format!("duplicate option: {name}"));
            }
            found = Some(pair[1].as_str());
        }
    }
    Ok(found)
}

fn validate_options(args: &[String], allowed: &[&str]) -> Result<(), String> {
    for pair in args.get(1..).unwrap_or_default().chunks(2) {
        if pair.len() != 2 || pair[1].starts_with("--") {
            return Err(format!("missing value for {}", pair[0]));
        }
        if !allowed.contains(&pair[0].as_str()) {
            return Err(format!("unknown option: {}", pair[0]));
        }
    }
    for name in allowed {
        option(args, name)?;
    }
    Ok(())
}

fn uploaded<'a>(files: &'a BTreeMap<String, Vec<u8>>, name: &str) -> Result<&'a [u8], String> {
    files
        .get(name)
        .map(Vec::as_slice)
        .ok_or_else(|| format!("the presentation command did not upload {name}"))
}

fn image_asset(
    args: &[String],
    file_flag: &str,
    asset_flag: &str,
    files: &BTreeMap<String, Vec<u8>>,
    directory: &Path,
) -> Result<String, String> {
    match (option(args, file_flag)?, option(args, asset_flag)?) {
        (Some(file), None) => import_image(uploaded(files, file)?, file, directory),
        (None, Some(asset)) => existing_image(asset, directory),
        _ => Err(format!(
            "provide exactly one of {file_flag} or {asset_flag}"
        )),
    }
}

/// Render a presentation request using only files explicitly uploaded with the
/// request. This is the native counterpart of the former Node server boundary.
pub fn present_uploaded(
    args: &[String],
    stdin: &str,
    files: &BTreeMap<String, Vec<u8>>,
    directory: &Path,
) -> Result<String, String> {
    match args.first().map(String::as_str) {
        Some("widget") => {
            validate_options(args, &["--input"])?;
            let source = match option(args, "--input")? {
                Some(file) => std::str::from_utf8(uploaded(files, file)?)
                    .map_err(|_| "widget input is not UTF-8")?,
                None => stdin,
            };
            if source.trim().is_empty() {
                return Err("Widget input is empty. Use stdin or --input.".into());
            }
            let value: Value = serde_json::from_str(source)
                .map_err(|e| format!("widget input is not valid JSON: {e}"))?;
            widget_block(&value)
        }
        Some("image") => {
            validate_options(args, &["--file", "--asset", "--alt", "--caption"])?;
            let asset = image_asset(args, "--file", "--asset", files, directory)?;
            let alt = option(args, "--alt")?.ok_or("--alt is required")?;
            let mut value = serde_json::json!({"type":"image","asset":asset,"alt":alt});
            if let Some(caption) = option(args, "--caption")? {
                value["caption"] = Value::String(caption.into());
            }
            widget_block(&value)
        }
        Some("compare") => {
            validate_options(
                args,
                &[
                    "--before",
                    "--before-asset",
                    "--after",
                    "--after-asset",
                    "--before-alt",
                    "--after-alt",
                    "--mode",
                ],
            )?;
            let before = image_asset(args, "--before", "--before-asset", files, directory)?;
            let after = image_asset(args, "--after", "--after-asset", files, directory)?;
            let before_alt = option(args, "--before-alt")?.ok_or("--before-alt is required")?;
            let after_alt = option(args, "--after-alt")?.ok_or("--after-alt is required")?;
            let mode = option(args, "--mode")?.unwrap_or("side_by_side");
            if !matches!(mode, "side_by_side" | "wipe") {
                return Err("--mode must be side_by_side or wipe".into());
            }
            widget_block(&serde_json::json!({
                "type":"image_compare","mode":mode,
                "before":{"asset":before,"alt":before_alt},
                "after":{"asset":after,"alt":after_alt}
            }))
        }
        Some("artifact") => {
            validate_options(args, &["--file"])?;
            let file = option(args, "--file")?.ok_or("--file is required")?;
            let (asset, title, kind) = import_artifact(uploaded(files, file)?, file, directory)?;
            widget_block(&serde_json::json!({
                "type":"artifact","asset":asset,"title":title,"kind":kind
            }))
        }
        _ => Err("usage: atelier tool present widget|image|compare|artifact".into()),
    }
}

fn asset_name(value: &Value, artifact: bool) -> bool {
    value.as_str().is_some_and(|name| {
        let suffixes = if artifact {
            &[".artifact.json"][..]
        } else {
            &[".png", ".jpg", ".gif", ".webp"][..]
        };
        suffixes.iter().any(|suffix| {
            name.strip_suffix(suffix).is_some_and(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
        })
    })
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Dimensions {
    pub width: u32,
    pub height: u32,
}

pub fn png_dimensions(bytes: &[u8]) -> Option<Dimensions> {
    if !bytes.starts_with(PNG_MAGIC) {
        return None;
    }
    let size = Dimensions {
        width: u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?),
        height: u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?),
    };
    (size.width > 0 && size.height > 0).then_some(size)
}

/// The shape of a PNG, GIF, WebP or JPEG, read off its header.
///
/// The same reading `image-shape.ts` does in the browser. An image sent as a
/// name rather than bytes has nothing there to read, so the shape travels with
/// the name, and the page can hold the image's place before it arrives.
pub fn image_dimensions(b: &[u8]) -> Option<Dimensions> {
    let be16 = |at: usize| Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?) as u32);
    let le16 = |at: usize| Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as u32);
    let le24 = |at: usize| {
        let x = b.get(at..at + 3)?;
        Some(x[0] as u32 | (x[1] as u32) << 8 | (x[2] as u32) << 16)
    };
    let shape = if b.starts_with(PNG_MAGIC) {
        png_dimensions(b)
    } else if b.starts_with(b"GIF8") {
        Some(Dimensions {
            width: le16(6)?,
            height: le16(8)?,
        })
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        match b.get(12..16)? {
            b"VP8X" => Some(Dimensions {
                width: le24(24)? + 1,
                height: le24(27)? + 1,
            }),
            b"VP8L" => {
                let bits = u32::from_le_bytes(b.get(21..25)?.try_into().ok()?);
                Some(Dimensions {
                    width: (bits & 0x3fff) + 1,
                    height: ((bits >> 14) & 0x3fff) + 1,
                })
            }
            b"VP8 " if b.get(23..26) == Some(&[0x9d, 0x01, 0x2a]) => Some(Dimensions {
                width: le16(26)? & 0x3fff,
                height: le16(28)? & 0x3fff,
            }),
            _ => None,
        }
    } else if b.starts_with(&[0xff, 0xd8]) {
        // The size lives in whichever start-of-frame marker comes first.
        let mut at = 2;
        loop {
            if at + 9 >= b.len() {
                break None;
            }
            if b[at] != 0xff {
                at += 1;
                continue;
            }
            let marker = b[at + 1];
            if marker == 0xff || (0xd0..=0xd9).contains(&marker) || marker == 0x01 {
                at += 2;
                continue;
            }
            let frame = matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf);
            if frame {
                break Some(Dimensions {
                    width: be16(at + 7)?,
                    height: be16(at + 5)?,
                });
            }
            let length = be16(at + 2)? as usize;
            if length < 2 {
                break None;
            }
            at += 2 + length;
        }
    } else {
        None
    };
    shape.filter(|shape| shape.width > 0 && shape.height > 0)
}

#[derive(Clone, Debug, Serialize)]
pub struct PixelAlignment {
    pub basis: &'static str,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PixelComparison {
    pub method: &'static str,
    pub threshold: f64,
    pub aligned: bool,
    pub alignment: PixelAlignment,
    pub changed_pixels: Option<u64>,
    pub total_pixels: Option<u64>,
    pub difference_ratio: Option<f64>,
    #[serde(skip)]
    pub diff: Option<Vec<u8>>,
}

fn rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buffer = vec![0; reader.output_buffer_size().ok_or("PNG is too large")?];
    let output = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
    let source = &buffer[..output.buffer_size()];
    let pixels = (output.width as usize) * (output.height as usize);
    let mut out = Vec::with_capacity(pixels * 4);
    match output.color_type {
        png::ColorType::Rgba => out.extend_from_slice(source),
        png::ColorType::Rgb => {
            for px in source.chunks_exact(3) {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        png::ColorType::Grayscale => {
            for gray in source {
                out.extend_from_slice(&[*gray, *gray, *gray, 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for px in source.chunks_exact(2) {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        png::ColorType::Indexed => return Err("indexed PNG was not expanded".into()),
    }
    Ok((output.width, output.height, out))
}

pub fn compare_png(before: &[u8], after: &[u8], threshold: f64) -> PixelComparison {
    let (left, right) = match (rgba(before), rgba(after)) {
        (Ok(left), Ok(right)) => (left, right),
        _ => {
            return PixelComparison {
                method: "pixelmatch",
                threshold,
                aligned: false,
                alignment: PixelAlignment {
                    basis: "equal-pixel-dimensions",
                    width: None,
                    height: None,
                    reason: Some("both inputs must be valid PNG images".into()),
                },
                changed_pixels: None,
                total_pixels: None,
                difference_ratio: None,
                diff: None,
            }
        }
    };
    if (left.0, left.1) != (right.0, right.1) {
        return PixelComparison {
            method: "pixelmatch",
            threshold,
            aligned: false,
            alignment: PixelAlignment {
                basis: "equal-pixel-dimensions",
                width: Some(left.0),
                height: Some(left.1),
                reason: Some(format!(
                    "dimension mismatch: {}x{} versus {}x{}",
                    left.0, left.1, right.0, right.1
                )),
            },
            changed_pixels: None,
            total_pixels: None,
            difference_ratio: None,
            diff: None,
        };
    }
    let mut changed = 0u64;
    let mut diff_pixels = Vec::with_capacity(left.2.len());
    for (a, b) in left.2.chunks_exact(4).zip(right.2.chunks_exact(4)) {
        let delta = ((a[0] as f64 - b[0] as f64).powi(2)
            + (a[1] as f64 - b[1] as f64).powi(2)
            + (a[2] as f64 - b[2] as f64).powi(2))
        .sqrt()
            / (255.0 * 3f64.sqrt());
        if delta > threshold {
            changed += 1;
            diff_pixels.extend_from_slice(&[255, 0, 0, 255]);
        } else {
            let gray = ((a[0] as u16 + a[1] as u16 + a[2] as u16) / 6 + 128) as u8;
            diff_pixels.extend_from_slice(&[gray, gray, gray, 255]);
        }
    }
    let mut diff = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut diff, left.0, left.1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        if let Ok(mut writer) = encoder.write_header() {
            let _ = writer.write_image_data(&diff_pixels);
        }
    }
    let total = (left.0 as u64) * (left.1 as u64);
    PixelComparison {
        method: "pixelmatch",
        threshold,
        aligned: true,
        alignment: PixelAlignment {
            basis: "equal-pixel-dimensions",
            width: Some(left.0),
            height: Some(left.1),
            reason: None,
        },
        changed_pixels: Some(changed),
        total_pixels: Some(total),
        difference_ratio: Some(changed as f64 / total as f64),
        diff: Some(diff),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn composition_import_has_its_own_bounded_budget() {
        let directory = tempfile::tempdir().unwrap();
        let mut value = serde_json::json!({"version":1,"kind":"composition","title":"Directed explanation","width":1280,"height":720,"html":"x".repeat(1024*1024)});
        let bytes = serde_json::to_vec(&value).unwrap();
        let (asset, _, kind) = super::import_artifact(&bytes, "composition", directory.path()).unwrap();
        assert_eq!(kind, "composition");
        assert!(directory.path().join(asset).is_file());
        value["html"] = serde_json::Value::String("x".repeat(super::COMPOSITION_LIMIT));
        assert!(super::import_artifact(&serde_json::to_vec(&value).unwrap(), "large", directory.path()).is_err());
        let other = serde_json::json!({"version":1,"kind":"mermaid","title":"Graph","source":"x".repeat(1024*1024)});
        assert!(super::import_artifact(&serde_json::to_vec(&other).unwrap(), "other", directory.path()).unwrap_err().contains("1 MiB"));
    }
    use super::*;

    #[test]
    fn the_grid_widget_is_a_valid_block() {
        use serde_json::json;
        let grid = json!({"projectId": "p", "slug": "camera", "title": "Renderer camera", "status": "approved", "percent": 0});
        let block = widget_block(&json!({"type": "grid", "event": "draft", "grid": grid})).unwrap();
        assert!(block.starts_with("```atelier-widget\n") && block.contains("\"camera\""), "{block}");
        let cell = json!({"row": "glare", "col": "gpu", "state": "proved"});
        widget_block(&json!({"type": "grid", "event": "prove", "grid": grid, "cell": cell})).unwrap();
        widget_block(&json!({"type": "grid", "event": "audit", "grid": grid, "audit": {"passed": 2, "reopened": 1, "cells": []}})).unwrap();
        widget_block(&json!({"type": "grid", "event": "template", "template": {"name": "physics", "columns": []}})).unwrap();
        let refused = |value: serde_json::Value| widget_block(&value).unwrap_err();
        assert!(refused(json!({"type": "grid", "event": "draft"})).contains("grid is required"));
        assert!(refused(json!({"type": "grid", "event": "won", "grid": grid})).contains("event is one of"));
        assert!(refused(json!({"type": "grid", "event": "template"})).contains("template is required"));
        assert!(refused(json!({"type": "grid", "event": "prove", "grid": grid, "cell": {"row": "a", "col": "b", "state": "done"}})).contains("state is one of"));
        assert!(refused(json!({"type": "grid", "event": "draft", "grid": {"projectId": "p", "slug": "Camera", "status": "draft"}})).contains("not a grid id"));
        assert!(refused(json!({"type": "grid", "event": "draft", "grid": grid, "rows": []})).contains("rows"));
    }

    /// An attachment is kept by its content, under a name read off its own.
    #[test]
    fn an_attached_file_is_kept_under_the_digest_of_its_bytes() {
        let root = tempfile::tempdir().unwrap();
        let bytes = b"not an image at all".to_vec();
        let asset = import_attachment(&bytes, "notes.md", root.path()).unwrap();
        let (digest_part, extension) = asset.split_once('.').unwrap();
        assert_eq!(digest_part.len(), 64, "kept under a sha256 of its bytes");
        assert_eq!(extension, "md");
        assert_eq!(std::fs::read(root.path().join(&asset)).unwrap(), bytes);
        // The same file attached twice is one file, which is the whole point
        // of naming it by its content.
        assert_eq!(import_attachment(&bytes, "notes.md", root.path()).unwrap(), asset);
    }

    /// The name is a label, never a path. Whatever the browser sends, what
    /// comes out is one short word of letters and digits or nothing at all.
    #[test]
    fn the_extension_is_read_off_the_name_without_trusting_it() {
        assert_eq!(attachment_extension("clip.MP4"), "mp4");
        assert_eq!(attachment_extension("archive.tar.gz"), "gz");
        assert_eq!(attachment_extension("Makefile"), "bin");
        assert_eq!(attachment_extension("../../etc/passwd"), "bin");
        assert_eq!(attachment_extension("sneaky.pn/g"), "bin");
        assert_eq!(attachment_extension("sneaky.p g"), "bin");
        assert_eq!(attachment_extension("long.abcdefghijklmnop"), "bin");
        assert_eq!(attachment_extension("trailing."), "bin");
    }

    /// A limit and a floor, both said out loud rather than written silently.
    #[test]
    fn an_attachment_too_big_or_empty_is_turned_down_by_name() {
        let root = tempfile::tempdir().unwrap();
        let empty = import_attachment(&[], "nothing.txt", root.path()).unwrap_err();
        assert!(empty.contains("nothing.txt"), "{empty}");
        let huge = vec![0u8; ATTACHMENT_LIMIT + 1];
        let refused = import_attachment(&huge, "huge.mp4", root.path()).unwrap_err();
        assert!(refused.contains("huge.mp4") && refused.contains("100 MiB"), "{refused}");
    }

    fn png(colors: &[[u8; 4]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, colors.len() as u32, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&colors.concat()).unwrap();
        }
        bytes
    }
    #[test]
    fn native_workbench_services_media_validates_stores_and_compares_pixels() {
        let before = png(&[[255, 0, 0, 255], [0, 0, 0, 255]]);
        let after = png(&[[255, 0, 0, 255], [255, 255, 255, 255]]);
        let root = tempfile::tempdir().unwrap();
        let asset = import_image(&before, "before", root.path()).unwrap();
        assert_eq!(existing_image(&asset, root.path()).unwrap(), asset);
        let comparison = compare_png(&before, &after, 0.1);
        assert!(comparison.aligned);
        assert_eq!(comparison.changed_pixels, Some(1));
        assert_eq!(comparison.difference_ratio, Some(0.5));
        assert_eq!(
            png_dimensions(&before),
            Some(Dimensions {
                width: 2,
                height: 1
            })
        );

        let files = BTreeMap::from([("before.png".into(), before)]);
        let rendered = present_uploaded(
            &[
                "image".into(),
                "--file".into(),
                "before.png".into(),
                "--alt".into(),
                "A red and black image".into(),
            ],
            "",
            &files,
            root.path(),
        )
        .unwrap();
        assert!(rendered.starts_with("```atelier-widget\n"));
        assert!(rendered.contains("A red and black image"));
        assert_eq!(widget_specs(&rendered).len(), 1);
        std::fs::write(root.path().join("before.png"), &files["before.png"]).unwrap();
        std::fs::write(root.path().join("after.png"), &after).unwrap();
        let comparisons=comparison_specs("```atelier-image-compare\n{\"mode\":\"wipe\",\"before\":{\"path\":\"before.png\"},\"after\":{\"path\":\"after.png\"}}\n```",root.path());
        assert_eq!(comparisons.len(), 1);
        assert_eq!(comparisons[0]["mode"], "wipe");
        assert!(comparisons[0]["before"]["dataUrl"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));
    }
}

/// Only a successful Read's structured input identifies the file. Links in
/// tool output can come from arbitrary documents and must never be followed.
pub(super) fn read_attachment(call: &Value, cwd: &Path, directory: &Path) -> Option<Value> {
    use std::io::Read;
    let input = &call["input"];
    let path = input["file_path"].as_str().or_else(|| input["path"].as_str())?;
    let path = cwd.join(path);
    let name = path.file_name()?.to_str()?;
    let ext = attachment_extension(name);
    let video = matches!(ext.as_str(), "mp4" | "m4v" | "webm" | "mov" | "ogv");
    if !video && (!matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp")
        || call["images"].as_array().is_some_and(|images| !images.is_empty())) {
        return None;
    }
    let limit = if video { ATTACHMENT_LIMIT } else { IMAGE_LIMIT };
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > limit as u64 { return None; }
    let mut bytes = Vec::new();
    fs::File::open(&path).ok()?.take(limit as u64 + 1).read_to_end(&mut bytes).ok()?;
    let (mime, asset) = if video {
        let mime = match ext.as_str() {
            "webm" if bytes.starts_with(b"\x1a\x45\xdf\xa3") => "video/webm",
            "ogv" if bytes.starts_with(b"OggS") => "video/ogg",
            "mov" if bytes.get(4..8) == Some(b"ftyp") => "video/quicktime",
            "mp4" | "m4v" if bytes.get(4..8) == Some(b"ftyp") => "video/mp4",
            _ => return None,
        };
        (mime, import_attachment(&bytes, name, directory).ok()?)
    } else {
        let mime = match image_kind(&bytes)? {
            ImageKind::Jpg => "image/jpeg",
            ImageKind::Png => "image/png",
            ImageKind::Gif => "image/gif",
            ImageKind::Webp => "image/webp",
        };
        (mime, import_image(&bytes, name, directory).ok()?)
    };
    Some(serde_json::json!({"mime":mime,"asset":asset,"alt":name,"dataUrl":""}))
}

#[cfg(test)]
mod read_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn read_media_survives_source_removal() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for (name, bytes) in [("small.png", PNG_MAGIC), ("clip.mp4", &b"0000ftypisom"[..])] {
            fs::write(root.join(name), bytes).unwrap();
            let media = read_attachment(&json!({"input":{"file_path":name}}),root,root).unwrap();
            fs::remove_file(root.join(name)).unwrap();
            assert_eq!(fs::read(root.join(media["asset"].as_str().unwrap())).unwrap(), bytes);
        }
    }

    #[test]
    fn read_media_skips_untrusted_links() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("secret.png"), PNG_MAGIC).unwrap();
        assert!(read_attachment(&json!({"output":"[secret](secret.png)"}),root,root).is_none());
    }

    #[test]
    fn read_media_deduplicates_embedded_results() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("small.png"), PNG_MAGIC).unwrap();
        assert!(read_attachment(&json!({"input":{"path":"small.png"},"images":[{}]}),root,root).is_none());
    }
}

//! The task types: what each one promises at `create` (its plan) and what it
//! must prove at `done` (its result), checked here and nowhere else.
//!
//! The same table answers `GET /api/workbench/task-types` and
//! `atelier task types [TYPE]`, so the shape an agent is shown is the shape
//! the server accepts (docs/tasks.md, "Types").

use super::errors::Errors;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

type Row = Map<String, Value>;

/// One task type.
pub struct TaskType {
    pub name: &'static str,
    /// `done` must name commits that exist in the session's repository.
    pub code: bool,
    /// `done` goes to `review` and the user approves.
    pub review: bool,
    /// Short field descriptions, as the docs give them.
    pub plan: &'static str,
    pub result: &'static str,
    /// When to use the type, and what to use instead.
    pub description: &'static str,
    /// The default items every task of the type answers (catalog.rs):
    /// `(id, text)`.
    pub items: &'static [(&'static str, &'static str)],
}

const UI_ITEMS: &[(&str, &str)] = &[
    ("existing-components", "Uses the app's existing components and styles; nothing new is built where one already exists"),
    ("screen-sizes", "Screenshots at phone and desktop widths show nothing overflows, overlaps or is cut off"),
    ("standard-wording", "New or changed text follows the standard-wording skill"),
    ("edge-cases", "Long text, empty, loading and error states don't break the layout"),
    ("keyboard", "Every control works with the keyboard and has an accessible name"),
];

const UI_BUG_ITEMS: &[(&str, &str)] = &[
    ("repro-test", "A test reproduces the bug and fails before the fix"),
    ("existing-components", "Uses the app's existing components and styles; nothing new is built where one already exists"),
    ("screen-sizes", "Screenshots at phone and desktop widths show nothing overflows, overlaps or is cut off"),
    ("standard-wording", "New or changed text follows the standard-wording skill"),
    ("edge-cases", "Long text, empty, loading and error states don't break the layout"),
    ("keyboard", "Every control works with the keyboard and has an accessible name"),
];

const RENDER_ITEMS: &[(&str, &str)] = &[
    ("same-view", "Before and after are rendered from the same scene, camera and settings"),
    ("frame-time", "Frame time is measured before and after, and is not worse beyond noise"),
    ("artifacts", "Checked for new artifacts such as flicker, aliasing or banding, including in motion"),
];

const RENDER_BUG_ITEMS: &[(&str, &str)] = &[
    ("repro-scene", "A saved scene shows the bug, so it can be rendered again"),
    ("same-view", "Before and after are rendered from the same scene, camera and settings"),
    ("frame-time", "Frame time is measured before and after, and is not worse beyond noise"),
];

pub const TYPES: &[TaskType] = &[
    TaskType { name: "bug", code: true, review: false,
        plan: "symptom, repro_steps[], expected, actual, suspected_area?",
        result: "root_cause, fix, proof (evidence that it failed before and passes after), regression_checked[], screens[]? {name, before?, after} (required when the commits change visual files; use ui_bug or render_bug for a bug you can see)",
        description: "Something is broken: a wrong result, a crash, an error, data lost. Not for a bug you judge by looking: use ui_bug for one on a screen, render_bug for one in a 3D render.",
        items: &[
            ("repro-test", "A test reproduces the bug and fails before the fix"),
            ("same-bug-elsewhere", "Other code with the same pattern is checked for the same mistake"),
        ] },
    TaskType { name: "feature", code: true, review: false,
        plan: "outcome, criteria[] {id, text}",
        result: "criteria[] {id, met, evidence, reason?} (reason required when not met), screens[]? {name, before?, after} (required when the commits change visual files; use ui_feature or render_feature for anything visible)",
        description: "New behaviour with nothing new to see: a command, an API, a server or data feature. New work on a screen is ui_feature; in a 3D render, render_feature.",
        items: &[
            ("edge-cases", "Tests cover errors and edge cases, not just the main path"),
            ("docs-updated", "Docs are updated where the feature changes how something is used"),
        ] },
    TaskType { name: "ui_change", code: true, review: true,
        plan: "screens[] {id, name, how_to_reach, change}",
        result: "screens[] {id, before, after, notes?} (before and after are paths to two different images)",
        description: "Change how a screen that already exists in the app looks or works: layout, wording, controls, styling. A new screen or control is ui_feature; something on screen that is broken is ui_bug.",
        items: UI_ITEMS },
    TaskType { name: "ui_feature", code: true, review: true,
        plan: "outcome, screens[] {id, name, how_to_reach, shows, existed?} (shows: what the screen must show; existed: true when the screen was already there)",
        result: "screens[] {id, after, before?, notes?} (after is an image of the screen with the feature; before is an image, required when the plan item has existed: true, and different from after)",
        description: "Add something new to the app's interface: a screen, panel, dialog, control or widget. Changing one that exists is ui_change.",
        items: UI_ITEMS },
    TaskType { name: "ui_bug", code: true, review: true,
        plan: "symptom, repro_steps[], expected, actual, suspected_area?, screens[] {id, name, how_to_reach}",
        result: "root_cause, fix, screens[] {id, before, after, notes?} (before shows the bug, after shows it fixed: paths to two different images)",
        description: "A bug you can see in the app's interface: a broken or overlapping layout, cut-off text, a control that doesn't respond, the wrong state shown. A bug in a 3D render is render_bug; a wrong result with nothing to see is bug.",
        items: UI_BUG_ITEMS },
    TaskType { name: "render_bug", code: true, review: true,
        plan: "symptom, repro_steps[], expected, actual, suspected_area?, scenes[] {id, scene, camera, reference?} (camera is the camera settings as text; reference: true when a reference image must be given)",
        result: "root_cause, fix, scenes[] {id, before, after, reference?, notes?} (before is a render showing the bug, after the same scene and camera fixed: two different images; reference is required when the plan item has reference: true)",
        description: "A bug in what a 3D scene renders: wrong colours, lighting or shadows, artifacts such as flicker, aliasing or banding, missing or broken geometry. A bug in the app's interface is ui_bug.",
        items: RENDER_BUG_ITEMS },
    TaskType { name: "render_change", code: true, review: true,
        plan: "scenes[] {id, scene, camera, change, reference?} (camera is the camera settings as text; reference: true when a reference image must be given)",
        result: "scenes[] {id, before, after, reference?, notes?} (before and after are renders of the same scene and camera, two different images; reference is an image, required when the plan item has reference: true)",
        description: "Change what an existing 3D scene renders: lighting, shading, materials, post-processing, camera. A new effect or technique is render_feature; something rendering wrong is render_bug.",
        items: RENDER_ITEMS },
    TaskType { name: "render_feature", code: true, review: true,
        plan: "outcome, scenes[] {id, name, scene, camera, shows, existed?, reference?} (camera is the camera settings as text; shows: what the render must show; existed: true when the scene already rendered; reference: true when a reference image must be given)",
        result: "scenes[] {id, after, before?, reference?, notes?} (images: before is required when the plan item has existed: true and differs from after; reference is required when the plan item has reference: true)",
        description: "Add a new rendering capability to the 3D renderer: an effect, a pass, a technique. Changing how an existing scene looks is render_change.",
        items: RENDER_ITEMS },
    TaskType { name: "optimization", code: true, review: false,
        plan: "targets[] {id, name, metric, unit, baseline, target, how_measured, environment, higher_is_better?} (baseline and target are numbers; lower is better unless higher_is_better)",
        result: "method, targets[] {id, before, after, runs, why_faster?, failure_reason?} (met is worked out from after and target; why_faster required when met, failure_reason when not)",
        description: "Make something measurably faster, smaller or cheaper, with a number before and after. Not for a fix that happens to be faster: that is bug.",
        items: &[
            ("measured-runs", "Measured over several runs after a warm-up, on the same machine and build, before and after"),
            ("behaviour-unchanged", "Results are the same as before: tests pass, or outputs are compared"),
        ] },
    TaskType { name: "plan", code: false, review: true,
        plan: "question, scope, constraints[]",
        result: "document (markdown), decisions[], open_questions[], proposed_tasks[] {type, title, why}",
        description: "Plan an approach before implementing it: a written plan the user reviews, ending in proposed tasks. No code changes.",
        items: &[("options-weighed", "The options considered are listed, with why the others were rejected")] },
    TaskType { name: "investigation", code: false, review: false,
        plan: "questions[] {id, text}",
        result: "answers[] {id, answer, evidence[], confidence: low|medium|high, recommendation?}",
        description: "Answer questions about the code, a problem or a tool without changing code, with evidence for each answer.",
        items: &[] },
    TaskType { name: "refactor", code: true, review: false,
        plan: "change, reason, invariants[] {id, text}",
        result: "invariants[] {id, how_verified}, files_changed, net_lines, deviations[]",
        description: "Change how code is structured without changing what it does. Anything users would notice is not a refactor.",
        items: &[("behaviour-unchanged", "Characterisation tests pin the current behaviour and pass before and after")] },
    TaskType { name: "tests", code: true, review: false,
        plan: "behaviors[] {id, text}",
        result: "behaviors[] {id, test_path, test_name, fails_without_code, reason?} (reason required when fails_without_code is false)",
        description: "Add or fix tests for behaviour that already exists, without changing that behaviour.",
        items: &[("not-flaky", "The new tests pass several runs in a row")] },
    TaskType { name: "review", code: false, review: false,
        plan: "target (diff, branch or commit range), focus[]",
        result: "verdict: approve|changes_needed, findings[] {severity: high|medium|low, location, summary, failure_scenario}",
        description: "Review a diff, branch or range of commits and report findings. No code changes.",
        items: &[] },
    TaskType { name: "qa", code: false, review: false,
        plan: "scenarios[] {id, steps[], expected}",
        result: "scenarios[] {id, passed, evidence, notes?} (notes required when not passed)",
        description: "Test a change the way a user would, in the running app, and report what passed and failed. No code changes.",
        items: &[] },
    TaskType { name: "docs", code: true, review: false,
        plan: "audience, pages[] {id, path, change}",
        result: "pages[] {id, path, what_changed}",
        description: "Write or update documentation: guides, references, READMEs, agent guidance.",
        items: &[("commands-work", "Every command, path and option in the changed pages exists and works as written")] },
    TaskType { name: "chore", code: true, review: false,
        plan: "steps[] {id, text}",
        result: "steps[] {id, done, output?, reason?} (reason required when not done)",
        description: "Maintenance with no change in behaviour: dependencies, config, build scripts, cleanup.",
        items: &[] },
    TaskType { name: "general", code: false, review: false,
        plan: "outcome, done_when[] {id, text}",
        result: "done_when[] {id, met, evidence, reason?} (reason required when not met)",
        description: "Work that fits no other type. Pick a more specific type whenever one fits.",
        items: &[] },
];

pub fn find(name: &str) -> Option<&'static TaskType> {
    TYPES.iter().find(|kind| kind.name == name)
}

pub fn names() -> String {
    TYPES.iter().map(|kind| kind.name).collect::<Vec<_>>().join(", ")
}

/// `GET /api/workbench/task-types`.
pub fn listing() -> Value {
    json!({"types": TYPES.iter().map(|kind| json!({
        "name": kind.name, "code": kind.code, "review": kind.review,
        "plan": kind.plan, "result": kind.result,
    })).collect::<Vec<_>>()})
}

/// The check recipe for one type: its `## TYPE` section of recipes.md,
/// printed by `atelier task types TYPE` after the payloads.
pub fn recipe(name: &str) -> Option<String> {
    const RECIPES: &str = include_str!("recipes.md");
    let heading = format!("## {name}\n");
    let start = RECIPES.find(&heading)? + heading.len();
    let rest = &RECIPES[start..];
    let end = rest.find("\n## ").map(|at| at + 1).unwrap_or(rest.len());
    Some(rest[..end].trim().to_string())
}

/// A sample check for an example plan item.
fn example_check(name: &str, id: &str) -> Value {
    let (command, kind, red, files) = match name {
        "docs" => (
            "grep -q 'Quick start' README.md || { echo 'README.md has no quick start'; exit 1; }".to_string(),
            "structure", "has no quick start", json!([]),
        ),
        "refactor" => (format!("cargo test -p app --test {id}"), "characterisation", "", json!([format!("tests/{id}.rs")])),
        _ => (
            format!("cargo test -p app --test {id} -- --exact {id}_works"),
            "test", "FAILED|panicked", json!([format!("tests/{id}.rs")]),
        ),
    };
    let mut check = json!({
        "name": format!("{id}-works"), "command": command, "kind": kind,
        "given": "the state the item starts from", "when": "the behaviour happens", "then": "what the user can observe",
        "files": files,
    });
    if !red.is_empty() {
        check["red"] = json!(red);
    }
    check
}

/// An example plan with checks on every item (or, for a type with no item
/// list, in the plan's own `checks`).
pub fn with_checks(name: &str, mut plan: Value) -> Value {
    match item_lists(name) {
        Some((key, _)) => {
            for item in plan[key].as_array_mut().into_iter().flatten() {
                let id = item["id"].as_str().unwrap_or("item").to_string();
                item["checks"] = json!([example_check(name, &id)]);
            }
        }
        None => plan["checks"] = json!([example_check(name, "repro")]),
    }
    plan
}

/// A filled-in example of the `create` payload and the `done` payload for one
/// type, for an agent to copy (`atelier task types TYPE`), and its check
/// recipe.
pub fn example(name: &str) -> Option<Value> {
    let kind = find(name)?;
    let (plan, mut result) = examples(name);
    let mut done = json!({"summary": "One or two sentences on what was done."});
    if kind.code {
        done["commits"] = json!(["<sha of a commit in this worktree>"]);
    }
    done["followups"] = json!([{"type": "chore", "title": "Optional suggestion", "why": "Why it is worth doing"}]);
    // `atelier task check` takes no payload: the server runs the item's
    // checks. A task made before checks takes the item's result entry.
    let check = item_lists(name).and_then(|(_, key)| {
        let mut entry = result[key][0].clone();
        let id = entry.as_object_mut()?.remove("id")?;
        Some(json!({
            "command": format!("atelier task check N {}", id.as_str().unwrap_or("ID")),
            "payload": "none: the server runs the item's checks and marks it done when all pass",
            "entry": entry,
            "entry_is_for": "tasks made before checks only (no checks in their plan)",
        }))
    }).unwrap_or_else(|| json!({
        "command": format!("atelier task check N {}", super::checks::PLAN_ITEM),
        "payload": "none: the server runs the plan's checks",
    }));
    // Done takes no item entries: the checks met them. Visual types still
    // give their images.
    if let Some((_, key)) = item_lists(name) {
        if !is_visual(name) {
            if let Some(row) = result.as_object_mut() {
                row.remove(key);
            }
        }
    }
    done["result"] = result;
    let mut shown = json!({
        "type": kind.name, "code": kind.code, "review": kind.review,
        "plan_fields": kind.plan, "result_fields": kind.result,
        "create": {"type": kind.name, "title": "Short title (≤ 120 chars)", "why": "One line (≤ 300 chars)", "plan": with_checks(name, plan)},
    });
    shown["check"] = check;
    shown["done"] = done;
    if let Some(recipe) = recipe(name) {
        shown["recipe"] = json!(recipe);
    }
    Some(shown)
}

/// The example plan (without checks) and result (with every item's entry,
/// as a task made before checks gives it) for a type.
pub(super) fn examples(name: &str) -> (Value, Value) {
    match name {
        "bug" => (
            json!({"symptom": "Saving a draft twice loses the title", "repro_steps": ["Open a draft", "Press save twice"], "expected": "Title kept", "actual": "Title is empty", "suspected_area": "src/drafts/save.ts"}),
            json!({"root_cause": "The second save sends a stale form", "fix": "Read the form at send time", "proof": "test drafts::saves_twice failed before the fix and passes after", "regression_checked": ["drafts::autosave still passes"]}),
        ),
        "feature" => (
            json!({"outcome": "Owners can export a chat as markdown", "criteria": [{"id": "export", "text": "An Export button downloads a .md file"}, {"id": "images", "text": "Images are linked, not inlined"}]}),
            json!({"criteria": [{"id": "export", "met": true, "evidence": "e2e chat-export.spec.ts"}, {"id": "images", "met": false, "evidence": "Images are still inlined", "reason": "Needs the asset server, out of scope"}]}),
        ),
        "ui_change" => (
            json!({"screens": [{"id": "settings", "name": "Settings", "how_to_reach": "Sidebar > Settings", "change": "Group toggles under headings"}]}),
            json!({"screens": [{"id": "settings", "before": "shots/settings-before.png", "after": "shots/settings-after.png", "notes": "Dark theme checked too"}]}),
        ),
        "ui_feature" => (
            json!({"outcome": "Owners can pin a chat to the top of the list", "screens": [
                {"id": "list", "name": "Chat list", "how_to_reach": "Open a project > Chat tab", "shows": "A pin icon on each row; pinned chats first", "existed": true},
                {"id": "pinned", "name": "Pinned section", "how_to_reach": "Pin a chat from its row menu", "shows": "A Pinned heading above the pinned chats"}]}),
            json!({"screens": [
                {"id": "list", "before": "shots/list-before.png", "after": "shots/list-after.png", "notes": "Dark theme checked too"},
                {"id": "pinned", "after": "shots/pinned-after.png"}]}),
        ),
        "render_feature" => (
            json!({"outcome": "Scenes can use an HDR sky for lighting", "scenes": [
                {"id": "sponza", "name": "Sponza at noon", "scene": "scenes/sponza.gltf", "camera": "position 0 2 8, look at 0 1 0, fov 60", "shows": "Sky light and soft sky shadows", "existed": true, "reference": true}]}),
            json!({"scenes": [{"id": "sponza", "before": "renders/sponza-before.png", "after": "renders/sponza-after.png", "reference": "renders/sponza-reference.png", "notes": "1024 samples"}]}),
        ),
        "ui_bug" => (
            json!({"symptom": "Menu icons are blurry on 2x screens", "repro_steps": ["Open the app on a 2x display", "Open the settings menu"], "expected": "Sharp icons", "actual": "Blurry icons", "suspected_area": "src/icons/sprite.png",
                "screens": [{"id": "menu", "name": "Settings menu", "how_to_reach": "Header > Settings"}]}),
            json!({"root_cause": "Icons were 1x PNG sprites scaled up", "fix": "Draw the icons as inline SVG",
                "screens": [{"id": "menu", "before": "shots/menu-before.png", "after": "shots/menu-after.png", "notes": "Dark theme checked too"}]}),
        ),
        "render_bug" => (
            json!({"symptom": "Shadows flicker on the floor as the camera moves", "repro_steps": ["Open scenes/sponza.gltf", "Move the camera slowly along the hall"], "expected": "Steady shadows", "actual": "Shadow edges flicker", "suspected_area": "src/render/shadows.rs",
                "scenes": [{"id": "sponza", "scene": "scenes/sponza.gltf", "camera": "position 0 2 8, look at 0 1 0, fov 60"}]}),
            json!({"root_cause": "The shadow map was not snapped to texels, so it shimmered as the camera moved", "fix": "Snap the shadow camera to whole texels",
                "scenes": [{"id": "sponza", "before": "renders/sponza-before.png", "after": "renders/sponza-after.png", "notes": "Checked in motion too"}]}),
        ),
        "render_change" => (
            json!({"scenes": [{"id": "sponza", "scene": "scenes/sponza.gltf", "camera": "position 0 2 8, look at 0 1 0, fov 60", "change": "Soft shadows from the sun light", "reference": true}]}),
            json!({"scenes": [{"id": "sponza", "before": "renders/sponza-before.png", "after": "renders/sponza-after.png", "reference": "renders/sponza-reference.png", "notes": "1024 samples"}]}),
        ),
        "optimization" => (
            json!({"targets": [{"id": "p95", "name": "Chat open p95", "metric": "p95 latency", "unit": "ms", "baseline": 140, "target": 100, "how_measured": "bench/open.ts, 50 runs", "environment": "local release build"}]}),
            json!({"method": "Cached the transcript fold", "targets": [{"id": "p95", "before": 140, "after": 90, "runs": 50, "why_faster": "The fold is no longer rebuilt on every open"}]}),
        ),
        "plan" => (
            json!({"question": "How should tasks replace the board?", "scope": "Server and UI", "constraints": ["No data loss"]}),
            json!({"document": "# Plan\n\n…", "decisions": ["Tasks live in workbench.db"], "open_questions": ["Do we import old cards?"], "proposed_tasks": [{"type": "feature", "title": "Tasks tab", "why": "Owners need to see tasks"}]}),
        ),
        "investigation" => (
            json!({"questions": [{"id": "leak", "text": "Why does memory grow overnight?"}]}),
            json!({"answers": [{"id": "leak", "answer": "The watch poller never drops closed receivers", "evidence": ["server/src/routes/live.rs:180", "heap profile shots/heap.png"], "confidence": "medium", "recommendation": "Drop receivers on close"}]}),
        ),
        "refactor" => (
            json!({"change": "Split store.rs by table", "reason": "7000 lines is hard to review", "invariants": [{"id": "schema", "text": "The schema is unchanged"}]}),
            json!({"invariants": [{"id": "schema", "how_verified": "sqlite .schema diff is empty"}], "files_changed": 6, "net_lines": -40, "deviations": []}),
        ),
        "tests" => (
            json!({"behaviors": [{"id": "retry", "text": "A failed upload is retried once"}]}),
            json!({"behaviors": [{"id": "retry", "test_path": "server/src/upload.rs", "test_name": "a_failed_upload_is_retried_once", "fails_without_code": true}]}),
        ),
        "review" => (
            json!({"target": "main..feature-branch", "focus": ["error handling"]}),
            json!({"verdict": "changes_needed", "findings": [{"severity": "high", "location": "server/src/a.rs:10", "summary": "Unwrap on user input", "failure_scenario": "An empty body panics the handler"}]}),
        ),
        "qa" => (
            json!({"scenarios": [{"id": "login", "steps": ["Open /", "Sign in"], "expected": "The dashboard shows"}]}),
            json!({"scenarios": [{"id": "login", "passed": true, "evidence": "shots/login.png"}]}),
        ),
        "docs" => (
            json!({"audience": "New contributors", "pages": [{"id": "readme", "path": "README.md", "change": "Add a quick start"}]}),
            json!({"pages": [{"id": "readme", "path": "README.md", "what_changed": "Added a five-step quick start"}]}),
        ),
        "chore" => (
            json!({"steps": [{"id": "deps", "text": "Update reqwest to 0.12"}]}),
            json!({"steps": [{"id": "deps", "done": true, "output": "cargo build passes"}]}),
        ),
        _ => (
            json!({"outcome": "The release notes are published", "done_when": [{"id": "posted", "text": "Notes are on the site"}]}),
            json!({"done_when": [{"id": "posted", "met": true, "evidence": "https://example.com/notes"}]}),
        ),
    }
}

// ---------------------------------------------------------------- checking

const TEXT_LIMIT: usize = 20_000;
const DOCUMENT_LIMIT: usize = 200_000;

fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "true/false",
        Value::Number(_) => "a number",
        Value::String(_) => "text",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// The readers below add an error for a field that is missing or malformed.
fn object<'a>(value: &'a Value, at: &str, errors: &mut Errors) -> Option<&'a Row> {
    errors.check(value.as_object().ok_or_else(|| format!("{at} must be an object, got {}", kind_of(value))))
}

fn only(row: &Row, allowed: &[&str], at: &str, errors: &mut Errors) {
    for unknown in row.keys().filter(|key| !allowed.contains(&key.as_str())) {
        errors.add(format!("{at}: {unknown} is not a field here (allowed: {})", allowed.join(", ")));
    }
}

fn present<'a>(row: &'a Row, key: &str) -> Option<&'a Value> {
    row.get(key).filter(|value| !value.is_null())
}

fn text_value<'a>(value: &'a Value, at: &str, limit: usize) -> Result<&'a str, String> {
    let text = value
        .as_str()
        .ok_or_else(|| format!("{at} must be text, got {}", kind_of(value)))?;
    if text.trim().is_empty() {
        return Err(format!("{at} is blank"));
    }
    if text.chars().count() > limit {
        return Err(format!("{at} is {} characters; the limit is {limit}", text.chars().count()));
    }
    Ok(text)
}

/// A field's value, or None with an error saying what it must be.
fn required<'a>(row: &'a Row, key: &str, at: &str, what: &str, errors: &mut Errors) -> Option<&'a Value> {
    errors.check(present(row, key).ok_or_else(|| format!("{at}: {key} is required ({what})")))
}

fn text<'a>(row: &'a Row, key: &str, at: &str, errors: &mut Errors) -> Option<&'a str> {
    let value = required(row, key, at, "text", errors)?;
    errors.check(text_value(value, &format!("{at}: {key}"), TEXT_LIMIT))
}

fn long_text<'a>(row: &'a Row, key: &str, at: &str, errors: &mut Errors) -> Option<&'a str> {
    let value = required(row, key, at, "text", errors)?;
    errors.check(text_value(value, &format!("{at}: {key}"), DOCUMENT_LIMIT))
}

fn optional_text<'a>(row: &'a Row, key: &str, at: &str, errors: &mut Errors) -> Option<&'a str> {
    present(row, key)?;
    text(row, key, at, errors)
}

fn boolean(row: &Row, key: &str, at: &str, errors: &mut Errors) -> Option<bool> {
    let value = required(row, key, at, "true or false", errors)?;
    errors.check(value.as_bool().ok_or_else(|| format!("{at}: {key} must be true or false, got {}", kind_of(value))))
}

fn optional_boolean(row: &Row, key: &str, at: &str, errors: &mut Errors) -> Option<bool> {
    present(row, key)?;
    boolean(row, key, at, errors)
}

fn number(row: &Row, key: &str, at: &str, errors: &mut Errors) -> Option<f64> {
    let value = required(row, key, at, "a number", errors)?;
    let number = value.as_f64().filter(|n| n.is_finite());
    errors.check(number.ok_or_else(|| format!("{at}: {key} must be a number, got {}", kind_of(value))))
}

fn integer(row: &Row, key: &str, at: &str, least: i64, errors: &mut Errors) -> Option<i64> {
    let value = required(row, key, at, "a whole number", errors)?;
    errors.check(match value.as_i64() {
        None => Err(format!("{at}: {key} must be a whole number, got {}", kind_of(value))),
        Some(whole) if whole < least => Err(format!("{at}: {key} is {whole}; it must be at least {least}")),
        Some(whole) => Ok(whole),
    })
}

fn one_of<'a>(row: &'a Row, key: &str, at: &str, allowed: &[&str], errors: &mut Errors) -> Option<&'a str> {
    let word = present(row, key).and_then(|value| text_value(value, key, TEXT_LIMIT).ok());
    errors.check(match word {
        None => Err(format!("{at}: {key} is required and is one of {}", allowed.join(", "))),
        Some(word) if !allowed.contains(&word) => Err(format!("{at}: {key} is \"{word}\"; it must be one of {}", allowed.join(", "))),
        Some(word) => Ok(word),
    })
}

/// A list's entries; none when it is missing or malformed.
fn list<'a>(row: &'a Row, key: &str, at: &str, least: usize, errors: &mut Errors) -> &'a [Value] {
    let Some(value) = required(row, key, at, "a list", errors) else { return &[] };
    match value.as_array() {
        None => errors.add(format!("{at}: {key} must be a list, got {}", kind_of(value))),
        Some(items) if items.len() < least => errors.add(format!("{at}: {key} is empty; it needs at least {least}")),
        Some(items) => return items,
    }
    &[]
}

fn texts(row: &Row, key: &str, at: &str, least: usize, errors: &mut Errors) {
    let base = if at.contains(':') || at.contains('[') { format!("{at}: {key}") } else { format!("{at}.{key}") };
    for (index, item) in list(row, key, at, least, errors).iter().enumerate() {
        errors.check(text_value(item, &format!("{base}[{index}]"), TEXT_LIMIT));
    }
}

/// A path for a field inside `at`: `plan` + `criteria` reads `plan.criteria`.
fn child(at: &str, key: &str) -> String {
    format!("{at}.{key}")
}

/// The entries of a plan list, each with its path. An entry carries an `id`,
/// unique in the list, and may carry `checks`.
fn plan_items<'a>(row: &'a Row, key: &str, at: &str, allowed: &[&str], errors: &mut Errors) -> Vec<(&'a Row, String)> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut allowed = allowed.to_vec();
    allowed.push("checks");
    let mut out = Vec::new();
    for (index, item) in list(row, key, at, 1, errors).iter().enumerate() {
        let mut path = format!("{}[{index}]", child(at, key));
        let Some(entry) = object(item, &path, errors) else { continue };
        match present(entry, "id") {
            Some(Value::String(id)) if id.trim().is_empty() => errors.add(format!("{path}: id is blank")),
            Some(Value::String(id)) => {
                if id.chars().count() > 64 {
                    errors.add(format!("{path}: id is longer than 64 characters"));
                }
                match seen.get(id.as_str()) {
                    Some(first) => errors.add(format!(
                        "{path}: id \"{id}\" is already used by {}[{first}]; ids must be unique in {key}",
                        child(at, key)
                    )),
                    None => {
                        seen.insert(id, index);
                    }
                }
                path = format!("{path} (id \"{id}\")");
            }
            Some(other) => errors.add(format!("{path}: id must be text, got {}", kind_of(other))),
            None => errors.add(format!("{path}: id is required (text, unique in {key})")),
        }
        only(entry, &allowed, &path, errors);
        plan_checks(entry, &path, errors);
        out.push((entry, path));
    }
    out
}

/// The `checks` of a plan item, or the plan's own for a type with no item
/// list (bug, plan, review). `require_checks` says which are missing.
fn plan_checks(row: &Row, at: &str, errors: &mut Errors) {
    if let Some(checks) = present(row, "checks") {
        super::checks::collect_checks(checks, &child(at, "checks"), errors);
    }
}

/// The entries of a result list that must have exactly one per plan id, in
/// the result's order as `(id, entry, path)`. An entry whose id is not a plan
/// id, or is given twice, is left out.
fn covering<'a>(
    plan_ids: &[String],
    row: &'a Row,
    key: &str,
    at: &str,
    allowed: &[&str],
    errors: &mut Errors,
) -> Vec<(&'a str, &'a Row, String)> {
    let name = child(at, key);
    let what = format!("a list with one entry for each plan id: {}", plan_ids.join(", "));
    let Some(value) = required(row, key, at, &what, errors) else { return Vec::new() };
    let Some(items) = value.as_array() else {
        errors.add(format!("{at}: {key} must be a list, got {}", kind_of(value)));
        return Vec::new();
    };
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut out = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let path = format!("{name}[{index}]");
        let Some(entry) = object(item, &path, errors) else { continue };
        let Some(id) = present(entry, "id").and_then(Value::as_str) else {
            errors.add(format!("{path}: id is required and must be one of the plan ids: {}", plan_ids.join(", ")));
            continue;
        };
        if !plan_ids.iter().any(|known| known == id) {
            errors.add(format!("{path}: id \"{id}\" is not in the plan (plan ids: {})", plan_ids.join(", ")));
            continue;
        }
        if let Some(first) = seen.get(id) {
            errors.add(format!("{path}: id \"{id}\" is already covered by {name}[{first}]; give each plan id exactly once"));
            continue;
        }
        seen.insert(id, index);
        let path = format!("{path} (id \"{id}\")");
        only(entry, allowed, &path, errors);
        out.push((id, entry, path));
    }
    let missing: Vec<String> =
        plan_ids.iter().filter(|id| !seen.contains_key(id.as_str())).map(|id| format!("\"{id}\"")).collect();
    if !missing.is_empty() {
        errors.add(format!(
            "{name} does not cover plan id{} {}: every plan id needs exactly one entry (record each with `atelier task check` as you go, or give it in the done result)",
            if missing.len() == 1 { "" } else { "s" },
            missing.join(", ")
        ));
    }
    out
}

/// `{type, title, why}`, as followups and proposed tasks are written.
pub fn check_suggestion(item: &Value, at: &str, errors: &mut Errors) {
    let Some(row) = object(item, at, errors) else { return };
    only(row, &["type", "title", "why"], at, errors);
    if let Some(kind) = text(row, "type", at, errors).filter(|kind| find(kind).is_none()) {
        errors.add(format!("{at}: type \"{kind}\" is not a task type (types: {})", names()));
    }
    if let Some(title) = text(row, "title", at, errors) {
        check_title(title, &format!("{at}: title"), errors);
    }
    if let Some(why) = text(row, "why", at, errors) {
        check_why(why, &format!("{at}: why"), errors);
    }
}

pub fn check_title(title: &str, at: &str, errors: &mut Errors) {
    one_line(title, at, 120, errors);
}

pub fn check_why(why: &str, at: &str, errors: &mut Errors) {
    one_line(why, at, 300, errors);
}

/// Text that is not blank, up to `limit` characters, on one line.
fn one_line(text: &str, at: &str, limit: usize, errors: &mut Errors) {
    if text.trim().is_empty() {
        return errors.add(format!("{at} is blank"));
    }
    let count = text.chars().count();
    if count > limit {
        errors.add(format!("{at} is {count} characters; the limit is {limit}"));
    }
    if text.contains('\n') {
        errors.add(format!("{at} must be one line"));
    }
}

/// Check a plan for its type. A `mutants` key from older plans is accepted
/// and ignored.
pub fn check_plan(kind: &str, plan: &Value) -> Result<(), String> {
    let mut errors = Errors::default();
    collect_plan(kind, plan, &mut errors);
    errors.finish(Some(()))
}

/// `check_plan`, adding what it finds to `errors`.
pub fn collect_plan(kind: &str, plan: &Value, errors: &mut Errors) {
    let mut rest = plan.clone();
    let mut take = |key: &str| rest.as_object_mut().and_then(|row| row.remove(key));
    let (mutants, requirements) = (take("mutants"), take("requirements"));
    if mutants.is_some_and(|mutants| !mutants.is_boolean()) {
        errors.add("plan.mutants must be true or false");
    }
    collect_plan_fields(kind, &rest, errors);
    if let Some(requirements) = requirements {
        collect_requirements(kind, plan, &requirements, errors);
    }
}

/// The type a kind is planned and checked as: itself when built in, and
/// `general` for a type the install or project made (catalog.rs). Only a
/// kind the catalog accepted reaches a task.
pub fn shape(kind: &str) -> &str {
    if find(kind).is_some() { kind } else { "general" }
}

/// `plan.requirements[] {id, text, checks?, declined?}`: the answers to the
/// type's default items (catalog.rs). Each has checks, or a reason it does
/// not apply in `declined`, or (in a task the user made from grid cells)
/// neither yet, which `start` refuses.
fn collect_requirements(kind: &str, plan: &Value, requirements: &Value, errors: &mut Errors) {
    let at = "plan.requirements";
    let Some(list) = requirements.as_array() else {
        return errors.add(format!("{at} must be a list of {{id, text, checks}} or {{id, text, declined}}"));
    };
    let items = item_ids(kind, plan);
    let mut seen: Vec<&str> = Vec::new();
    for (index, item) in list.iter().enumerate() {
        let mut path = format!("{at}[{index}]");
        let Some(entry) = object(item, &path, errors) else { continue };
        only(entry, &["id", "text", "checks", "declined"], &path, errors);
        text(entry, "text", &path, errors);
        if let Some(id) = text(entry, "id", &path, errors) {
            if seen.contains(&id) {
                errors.add(format!("{path}: duplicate id \"{id}\" in requirements"));
            }
            if items.iter().any(|item| item == id) {
                errors.add(format!("{path}: id \"{id}\" is also a plan item; give the requirement another id"));
            }
            seen.push(id);
            path = format!("{path} (id \"{id}\")");
        }
        let declined = present(entry, "declined");
        if declined.is_some() && present(entry, "checks").is_some() {
            errors.add(format!("{path}: specify either checks or declined, not both"));
        }
        if declined.is_some_and(|reason| reason.as_str().is_none_or(|reason| reason.trim().is_empty())) {
            errors.add(format!("{path}: declined is blank; say in a line why the item does not apply"));
        }
        plan_checks(entry, &path, errors);
    }
}

/// The requirements of a plan that have neither checks nor a declined reason.
pub fn unanswered(plan: &Value) -> Vec<String> {
    plan["requirements"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| ["checks", "declined"].iter().all(|key| item.get(key).is_none_or(Value::is_null)))
        .filter_map(|item| item["id"].as_str().map(str::to_string))
        .collect()
}

fn collect_plan_fields(kind: &str, plan: &Value, errors: &mut Errors) {
    let at = "plan";
    let Some(row) = object(plan, at, errors) else { return };
    match kind {
        "bug" => {
            only(row, &["symptom", "repro_steps", "expected", "actual", "suspected_area", "checks"], at, errors);
            plan_checks(row, at, errors);
            text(row, "symptom", at, errors);
            texts(row, "repro_steps", at, 1, errors);
            text(row, "expected", at, errors);
            text(row, "actual", at, errors);
            optional_text(row, "suspected_area", at, errors);
        }
        "feature" => {
            only(row, &["outcome", "criteria"], at, errors);
            text(row, "outcome", at, errors);
            for (entry, path) in plan_items(row, "criteria", at, &["id", "text"], errors) {
                text(entry, "text", &path, errors);
            }
        }
        "ui_change" => {
            only(row, &["screens"], at, errors);
            for (entry, path) in plan_items(row, "screens", at, &["id", "name", "how_to_reach", "change"], errors) {
                text(entry, "name", &path, errors);
                text(entry, "how_to_reach", &path, errors);
                text(entry, "change", &path, errors);
            }
        }
        "ui_feature" => {
            only(row, &["outcome", "screens"], at, errors);
            text(row, "outcome", at, errors);
            for (entry, path) in plan_items(row, "screens", at, &["id", "name", "how_to_reach", "shows", "existed"], errors) {
                text(entry, "name", &path, errors);
                text(entry, "how_to_reach", &path, errors);
                text(entry, "shows", &path, errors);
                optional_boolean(entry, "existed", &path, errors);
            }
        }
        "render_feature" => {
            only(row, &["outcome", "scenes"], at, errors);
            text(row, "outcome", at, errors);
            let allowed = ["id", "name", "scene", "camera", "shows", "existed", "reference"];
            for (entry, path) in plan_items(row, "scenes", at, &allowed, errors) {
                for key in ["name", "scene", "camera", "shows"] {
                    text(entry, key, &path, errors);
                }
                optional_boolean(entry, "existed", &path, errors);
                optional_boolean(entry, "reference", &path, errors);
            }
        }
        "ui_bug" => {
            only(row, &["symptom", "repro_steps", "expected", "actual", "suspected_area", "screens"], at, errors);
            text(row, "symptom", at, errors);
            texts(row, "repro_steps", at, 1, errors);
            text(row, "expected", at, errors);
            text(row, "actual", at, errors);
            optional_text(row, "suspected_area", at, errors);
            for (entry, path) in plan_items(row, "screens", at, &["id", "name", "how_to_reach"], errors) {
                text(entry, "name", &path, errors);
                text(entry, "how_to_reach", &path, errors);
            }
        }
        "render_bug" => {
            only(row, &["symptom", "repro_steps", "expected", "actual", "suspected_area", "scenes"], at, errors);
            text(row, "symptom", at, errors);
            texts(row, "repro_steps", at, 1, errors);
            text(row, "expected", at, errors);
            text(row, "actual", at, errors);
            optional_text(row, "suspected_area", at, errors);
            for (entry, path) in plan_items(row, "scenes", at, &["id", "scene", "camera", "reference"], errors) {
                text(entry, "scene", &path, errors);
                text(entry, "camera", &path, errors);
                optional_boolean(entry, "reference", &path, errors);
            }
        }
        "visual_bug" => errors.add("visual_bug is no longer a task type: use ui_bug for a bug you see in the app's interface, or render_bug for a bug in what a 3D scene renders"),
        "render_change" => {
            only(row, &["scenes"], at, errors);
            for (entry, path) in plan_items(row, "scenes", at, &["id", "scene", "camera", "change", "reference"], errors) {
                text(entry, "scene", &path, errors);
                text(entry, "camera", &path, errors);
                text(entry, "change", &path, errors);
                optional_boolean(entry, "reference", &path, errors);
            }
        }
        "optimization" => {
            only(row, &["targets"], at, errors);
            let allowed = ["id", "name", "metric", "unit", "baseline", "target", "how_measured", "environment", "higher_is_better"];
            for (entry, path) in plan_items(row, "targets", at, &allowed, errors) {
                for key in ["name", "metric", "unit"] {
                    text(entry, key, &path, errors);
                }
                number(entry, "baseline", &path, errors);
                number(entry, "target", &path, errors);
                text(entry, "how_measured", &path, errors);
                text(entry, "environment", &path, errors);
                optional_boolean(entry, "higher_is_better", &path, errors);
            }
        }
        "plan" => {
            only(row, &["question", "scope", "constraints", "checks"], at, errors);
            plan_checks(row, at, errors);
            text(row, "question", at, errors);
            text(row, "scope", at, errors);
            texts(row, "constraints", at, 0, errors);
        }
        "investigation" => {
            only(row, &["questions"], at, errors);
            for (entry, path) in plan_items(row, "questions", at, &["id", "text"], errors) {
                text(entry, "text", &path, errors);
            }
        }
        "refactor" => {
            only(row, &["change", "reason", "invariants"], at, errors);
            text(row, "change", at, errors);
            text(row, "reason", at, errors);
            for (entry, path) in plan_items(row, "invariants", at, &["id", "text"], errors) {
                text(entry, "text", &path, errors);
            }
        }
        "tests" => {
            only(row, &["behaviors"], at, errors);
            for (entry, path) in plan_items(row, "behaviors", at, &["id", "text"], errors) {
                text(entry, "text", &path, errors);
            }
        }
        "review" => {
            only(row, &["target", "focus", "checks"], at, errors);
            plan_checks(row, at, errors);
            text(row, "target", at, errors);
            texts(row, "focus", at, 0, errors);
        }
        "qa" => {
            only(row, &["scenarios"], at, errors);
            for (entry, path) in plan_items(row, "scenarios", at, &["id", "steps", "expected"], errors) {
                texts(entry, "steps", &path, 1, errors);
                text(entry, "expected", &path, errors);
            }
        }
        "docs" => {
            only(row, &["audience", "pages"], at, errors);
            text(row, "audience", at, errors);
            for (entry, path) in plan_items(row, "pages", at, &["id", "path", "change"], errors) {
                text(entry, "path", &path, errors);
                text(entry, "change", &path, errors);
            }
        }
        "chore" => {
            only(row, &["steps"], at, errors);
            for (entry, path) in plan_items(row, "steps", at, &["id", "text"], errors) {
                text(entry, "text", &path, errors);
            }
        }
        "general" => {
            only(row, &["outcome", "done_when"], at, errors);
            text(row, "outcome", at, errors);
            for (entry, path) in plan_items(row, "done_when", at, &["id", "text"], errors) {
                text(entry, "text", &path, errors);
            }
        }
        other => errors.add(format!("type \"{other}\" is not a task type (types: {})", names())),
    }
}

/// A plan list's ids, from a plan that has already been checked.
fn plan_ids(plan: &Value, key: &str) -> Vec<String> {
    plan[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["id"].as_str().map(str::to_string))
        .collect()
}

/// Whether an optimization target was met, and how that reads in a message.
pub fn target_met(plan_target: &Value, after: f64) -> (bool, String) {
    let target = plan_target["target"].as_f64().unwrap_or(f64::NAN);
    let higher = plan_target["higher_is_better"].as_bool().unwrap_or(false);
    let met = if higher { after >= target } else { after <= target };
    let verb = if met { "meets" } else { "does not meet" };
    (met, format!("after {after} {verb} target {target}"))
}

/// The plan list a type's result answers one entry per item, as
/// `(plan key, result key)`: what `atelier task check` ticks. Types without
/// one (bug, plan, review) have nothing to tick.
pub fn item_lists(kind: &str) -> Option<(&'static str, &'static str)> {
    Some(match shape(kind) {
        "feature" => ("criteria", "criteria"),
        "general" => ("done_when", "done_when"),
        "ui_change" | "ui_feature" | "ui_bug" => ("screens", "screens"),
        "render_change" | "render_feature" | "render_bug" => ("scenes", "scenes"),
        "optimization" => ("targets", "targets"),
        "investigation" => ("questions", "answers"),
        "refactor" => ("invariants", "invariants"),
        "tests" => ("behaviors", "behaviors"),
        "qa" => ("scenarios", "scenarios"),
        "docs" => ("pages", "pages"),
        "chore" => ("steps", "steps"),
        _ => return None,
    })
}

/// The fields one result entry may carry, by type.
fn entry_fields(kind: &str) -> &'static [&'static str] {
    match shape(kind) {
        "feature" | "general" => &["id", "met", "evidence", "reason"],
        "ui_change" | "ui_feature" | "ui_bug" => &["id", "before", "after", "notes"],
        "render_change" | "render_feature" | "render_bug" => &["id", "before", "after", "reference", "notes"],
        "optimization" => &["id", "before", "after", "runs", "why_faster", "failure_reason"],
        "investigation" => &["id", "answer", "evidence", "confidence", "recommendation"],
        "refactor" => &["id", "how_verified"],
        "tests" => &["id", "test_path", "test_name", "fails_without_code", "reason"],
        "qa" => &["id", "passed", "evidence", "notes"],
        "docs" => &["id", "path", "what_changed"],
        "chore" => &["id", "done", "output", "reason"],
        _ => &["id"],
    }
}

/// Check one result entry against its plan item. Returns the reason when the
/// item was not met, None when it was.
fn check_item(kind: &str, plan_item: &Value, entry: &Row, path: &str, errors: &mut Errors) -> Option<String> {
    // The reason an unmet item needs, from the field that gives it.
    let unmet = |met: Option<bool>, key: &str, because: &str, errors: &mut Errors| -> Option<String> {
        let why = optional_text(entry, key, path, errors);
        if met != Some(false) {
            return None;
        }
        if present(entry, key).is_none() {
            errors.add(format!("{path}: {key} is required because {because}"));
        }
        why.map(str::to_string)
    };
    match shape(kind) {
        "feature" | "general" => {
            let met = boolean(entry, "met", path, errors);
            text(entry, "evidence", path, errors);
            return unmet(met, "reason", "met is false", errors);
        }
        "ui_change" | "ui_feature" | "ui_bug" | "render_change" | "render_feature" | "render_bug" => {
            // A feature's new screen or scene has nothing to show before it.
            let feature = matches!(kind, "ui_feature" | "render_feature");
            let existed = plan_item.get("existed").and_then(Value::as_bool).unwrap_or(false);
            let unshown = feature && existed && present(entry, "before").is_none();
            if unshown {
                errors.add(format!(
                    "{path}: before is required because the plan says this {} existed (existed: true): give an image of how it looked before",
                    if kind == "ui_feature" { "screen" } else { "scene" }
                ));
            }
            images(entry, path, !feature, errors);
            let wanted = plan_item.get("reference").and_then(Value::as_bool).unwrap_or(false);
            if wanted && present(entry, "reference").is_none() {
                errors.add(format!("{path}: reference is required because the plan asks for a reference image for this scene"));
            }
            if let Some(shot) = optional_text(entry, "reference", path, errors) {
                image(shot, "reference", path, errors);
            }
            optional_text(entry, "notes", path, errors);
        }
        "optimization" => {
            number(entry, "before", path, errors);
            let after = number(entry, "after", path, errors);
            integer(entry, "runs", path, 1, errors);
            optional_text(entry, "why_faster", path, errors);
            let failure = optional_text(entry, "failure_reason", path, errors);
            let (met, how) = target_met(plan_item, after?);
            let given = |key: &str| present(entry, key).is_some();
            if !met {
                if !given("failure_reason") {
                    errors.add(format!("{path}: failure_reason is required because {how}"));
                }
                return failure.map(str::to_string);
            }
            if !given("why_faster") {
                errors.add(format!("{path}: why_faster is required because {how}"));
            }
            if given("failure_reason") {
                errors.add(format!("{path}: failure_reason is only for a target that was missed, and {how}"));
            }
        }
        "investigation" => {
            text(entry, "answer", path, errors);
            texts(entry, "evidence", path, 1, errors);
            one_of(entry, "confidence", path, &["low", "medium", "high"], errors);
            optional_text(entry, "recommendation", path, errors);
        }
        "refactor" => {
            text(entry, "how_verified", path, errors);
        }
        "tests" => {
            text(entry, "test_path", path, errors);
            text(entry, "test_name", path, errors);
            let fails = boolean(entry, "fails_without_code", path, errors);
            return unmet(fails, "reason", "fails_without_code is false", errors);
        }
        "qa" => {
            let passed = boolean(entry, "passed", path, errors);
            text(entry, "evidence", path, errors);
            return unmet(passed, "notes", "passed is false", errors);
        }
        "docs" => {
            text(entry, "path", path, errors);
            text(entry, "what_changed", path, errors);
        }
        "chore" => {
            let done = boolean(entry, "done", path, errors);
            optional_text(entry, "output", path, errors);
            return unmet(done, "reason", "done is false", errors);
        }
        other => errors.add(format!("a {other} task has no plan items to check")),
    }
    None
}

/// The types whose every item is proved with images: what to use for
/// anything visible.
pub const VISUAL_TYPES: &[&str] = &["ui_change", "ui_feature", "ui_bug", "render_change", "render_feature", "render_bug"];

/// Whether a type's every item is proved with before and after images.
pub fn is_visual(kind: &str) -> bool {
    VISUAL_TYPES.contains(&kind)
}

/// One stored image: the served address an uploaded PNG, JPEG, GIF or WebP
/// file was given. A path still in the result was not uploaded: the file was
/// missing, or not an image.
fn image(shot: &str, side: &str, path: &str, errors: &mut Errors) {
    if !is_served_image(shot) {
        errors.add(format!(
            "{path}: {side} must be a path to a PNG, JPEG, GIF or WebP file in the session's folder; \"{shot}\" could not be loaded as one (missing, or not an image)"
        ));
    }
}

/// A visual item's `before` and `after`: stored images, and not the same
/// one. The served address is named by the file's SHA-256, so the same file
/// given twice has the same address. `before` may be left out where it is
/// not required (a new screen has no before).
fn images(entry: &Row, path: &str, before_required: bool, errors: &mut Errors) {
    let before = if before_required { text(entry, "before", path, errors) } else { optional_text(entry, "before", path, errors) };
    let after = text(entry, "after", path, errors);
    for (shot, side) in [(before, "before"), (after, "after")] {
        if let Some(shot) = shot {
            image(shot, side, path, errors);
        }
    }
    if before.is_some() && before == after {
        errors.add(format!(
            "{path}: before and after are the same image (the same file contents); before shows how it was, after shows the change"
        ));
    }
}

/// A plan item by its id, from a plan that has already been checked.
fn plan_item<'a>(plan: &'a Value, key: &str, id: &str) -> Option<&'a Value> {
    plan[key].as_array()?.iter().find(|item| item["id"].as_str() == Some(id))
}

/// Check every entry of a type's item list against the plan, adding each
/// unmet item to `unmet` as `id: reason`.
fn check_items(kind: &str, plan: &Value, row: &Row, at: &str, unmet: &mut Vec<String>, errors: &mut Errors) {
    let Some((plan_key, result_key)) = item_lists(kind) else { return };
    // A plan with checks: the server ran each item's checks, so done gives
    // no entries for them. Visual types still give each item's images.
    if super::checks::is_checked(plan) && !is_visual(kind) {
        if present(row, result_key).is_some() {
            errors.add(format!(
                "{at}: {result_key} is not given for a task with checks: the server ran each item's checks and ticked it. \
                 Give only the type's other fields (see `atelier task types {kind}`)"
            ));
        }
        return;
    }
    for (id, entry, path) in covering(&plan_ids(plan, plan_key), row, result_key, at, entry_fields(kind), errors) {
        let item = plan_item(plan, plan_key, id).unwrap_or(&Value::Null);
        if let Some(reason) = check_item(kind, item, entry, &path, errors) {
            unmet.push(format!("{id}: {reason}"));
        }
    }
}

/// One plan item's result entry, as `atelier task check N ITEM` records it
/// while the work goes on: the same shape and the same checks as that entry
/// in the type's `done` result. Returns the entry with its `id` and, when the
/// item was not met, the reason.
pub fn check_one(kind: &str, plan: &Value, item: &str, entry: &Value) -> Result<(Value, Option<String>), String> {
    let (plan_key, result_key) = item_lists(kind).ok_or_else(|| {
        format!("a {kind} task has no plan items to check; its whole result is given with `atelier task done`")
    })?;
    let ids = plan_ids(plan, plan_key);
    let planned = plan_item(plan, plan_key, item).ok_or_else(|| {
        format!("\"{item}\" is not an item in the plan (plan {plan_key} ids: {})", ids.join(", "))
    })?;
    let path = format!("{result_key} entry (id \"{item}\")");
    let mut errors = Errors::default();
    let Some(row) = object(entry, &path, &mut errors) else { return errors.finish(None) };
    if let Some(other) = present(row, "id").filter(|id| id.as_str() != Some(item)) {
        errors.add(format!("{path}: id is {other}, but the command names \"{item}\"; leave id out or make them match"));
    }
    only(row, entry_fields(kind), &path, &mut errors);
    let reason = check_item(kind, planned, row, &path, &mut errors);
    let mut stored = Row::new();
    stored.insert("id".into(), json!(item));
    for (key, value) in row {
        if key != "id" {
            stored.insert(key.clone(), value.clone());
        }
    }
    errors.finish(Some((Value::Object(stored), reason)))
}

/// The plan ids a type ticks, in plan order (empty for a type with none).
pub fn item_ids(kind: &str, plan: &Value) -> Vec<String> {
    item_lists(kind).map(|(plan_key, _)| plan_ids(plan, plan_key)).unwrap_or_default()
}

/// Check a result against the (approved) plan. Returns the unmet plan items,
/// each with its reason; an empty list means no unmet criteria.
pub fn check_result(kind: &str, plan: &Value, result: &Value) -> Result<Vec<String>, String> {
    let mut errors = Errors::default();
    let unmet = collect_result(kind, plan, result, &mut errors);
    errors.finish(Some(unmet))
}

/// `check_result`, adding what it finds to `errors`.
pub fn collect_result(kind: &str, plan: &Value, result: &Value, errors: &mut Errors) -> Vec<String> {
    let at = "result";
    let mut unmet = Vec::new();
    let Some(row) = object(result, at, errors) else { return unmet };
    let kind = shape(kind);
    match kind {
        "ui_bug" | "render_bug" => {
            let (_, list) = item_lists(kind).unwrap();
            only(row, &["root_cause", "fix", list], at, errors);
            text(row, "root_cause", at, errors);
            text(row, "fix", at, errors);
            check_items(kind, plan, row, at, &mut unmet, errors);
        }
        "bug" => {
            only(row, &["root_cause", "fix", "proof", "regression_checked", "screens"], at, errors);
            text(row, "root_cause", at, errors);
            text(row, "fix", at, errors);
            text(row, "proof", at, errors);
            texts(row, "regression_checked", at, 0, errors);
            screenshots(row, at, errors);
        }
        "feature" => {
            only(row, &["criteria", "screens"], at, errors);
            check_items(kind, plan, row, at, &mut unmet, errors);
            screenshots(row, at, errors);
        }
        "optimization" => {
            only(row, &["method", "targets"], at, errors);
            text(row, "method", at, errors);
            check_items(kind, plan, row, at, &mut unmet, errors);
        }
        "plan" => {
            only(row, &["document", "decisions", "open_questions", "proposed_tasks"], at, errors);
            long_text(row, "document", at, errors);
            texts(row, "decisions", at, 0, errors);
            texts(row, "open_questions", at, 0, errors);
            for (index, item) in list(row, "proposed_tasks", at, 0, errors).iter().enumerate() {
                check_suggestion(item, &format!("result.proposed_tasks[{index}]"), errors);
            }
        }
        "refactor" => {
            only(row, &["invariants", "files_changed", "net_lines", "deviations"], at, errors);
            check_items(kind, plan, row, at, &mut unmet, errors);
            integer(row, "files_changed", at, 0, errors);
            integer(row, "net_lines", at, i64::MIN, errors);
            texts(row, "deviations", at, 0, errors);
        }
        "review" => {
            only(row, &["verdict", "findings"], at, errors);
            let verdict = one_of(row, "verdict", at, &["approve", "changes_needed"], errors);
            let findings = list(row, "findings", at, 0, errors);
            if verdict == Some("changes_needed") && findings.is_empty() && present(row, "findings").is_some_and(Value::is_array) {
                errors.add("result: findings is empty, and verdict changes_needed needs at least one finding");
            }
            for (index, item) in findings.iter().enumerate() {
                let path = format!("result.findings[{index}]");
                let Some(entry) = object(item, &path, errors) else { continue };
                only(entry, &["severity", "location", "summary", "failure_scenario"], &path, errors);
                one_of(entry, "severity", &path, &["high", "medium", "low"], errors);
                text(entry, "location", &path, errors);
                text(entry, "summary", &path, errors);
                text(entry, "failure_scenario", &path, errors);
            }
        }
        other => {
            let Some((_, result_key)) = item_lists(other) else {
                errors.add(format!("type \"{other}\" is not a task type (types: {})", names()));
                return unmet;
            };
            only(row, &[result_key], at, errors);
            check_items(kind, plan, row, at, &mut unmet, errors);
        }
    }
    unmet
}

/// The optional `screens[] {name, before?, after}` of a `feature` or `bug`
/// result: screenshots of what the commits changed on screen, checked against the
/// visual types' image rule. Required when the commits change visual files
/// (`visual_files`).
fn screenshots(row: &Row, at: &str, errors: &mut Errors) {
    if present(row, "screens").is_none() {
        return;
    }
    for (index, item) in list(row, "screens", at, 1, errors).iter().enumerate() {
        let path = format!("{at}.screens[{index}]");
        let Some(entry) = object(item, &path, errors) else { continue };
        only(entry, &["name", "before", "after"], &path, errors);
        text(entry, "name", &path, errors);
        images(entry, &path, false, errors);
    }
}

/// Whether a result carries screenshots (`screenshots`).
pub fn has_screenshots(result: &Value) -> bool {
    result["screens"].as_array().is_some_and(|shots| !shots.is_empty())
}

/// The served form an uploaded image takes in a stored result.
pub const SERVED: &str = "/api/presentation-assets/";

fn is_served_image(value: &str) -> bool {
    value.strip_prefix(SERVED).is_some_and(|asset| {
        asset.rsplit_once('.').is_some_and(|(hash, extension)| {
            hash.len() == 64 && matches!(extension, "png" | "jpg" | "gif" | "webp")
        })
    })
}

/// Whether a string in a result names an image or video file by its
/// extension, so the CLI uploads it and the server stores it.
pub fn looks_like_media(value: &str) -> bool {
    let value = value.trim();
    if value.contains('\n') || value.len() > 4096 || value.starts_with(SERVED) {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    MEDIA_EXTENSIONS.iter().any(|extension| lower.ends_with(&format!(".{extension}")))
}

pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
pub const MEDIA_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "mp4", "webm", "mov", "m4v"];

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(n: char) -> String {
        format!("{SERVED}{}.png", n.to_string().repeat(64))
    }

    #[test]
    fn every_example_passes_its_own_checks() {
        for kind in TYPES {
            let (plan, mut result) = examples(kind.name);
            if let Some((_, key)) = item_lists(kind.name).filter(|_| is_visual(kind.name)) {
                for entry in result[key].as_array_mut().unwrap() {
                    for (side, shot) in [("before", 'a'), ("after", 'b'), ("reference", 'c')] {
                        if entry.get(side).is_some() {
                            entry[side] = json!(asset(shot));
                        }
                    }
                }
            }
            check_plan(kind.name, &plan).unwrap_or_else(|e| panic!("{} plan: {e}", kind.name));
            check_result(kind.name, &plan, &result)
                .unwrap_or_else(|e| panic!("{} result: {e}", kind.name));
            assert!(example(kind.name).is_some());
        }
    }

    fn plan_error(kind: &str, plan: Value) -> String {
        check_plan(kind, &plan).unwrap_err()
    }

    fn result_error(kind: &str, plan: Value, result: Value) -> String {
        check_plan(kind, &plan).unwrap();
        check_result(kind, &plan, &result).unwrap_err()
    }

    #[test]
    fn an_unknown_type_is_named_back() {
        assert!(plan_error("epic", json!({})).contains("\"epic\" is not a task type"));
    }

    #[test]
    fn bug() {
        let plan = examples("bug").0;
        assert_eq!(plan_error("bug", json!({"symptom": "x", "expected": "y", "actual": "z"})),
            "plan: repro_steps is required (a list)");
        assert_eq!(plan_error("bug", json!({"symptom": "x", "repro_steps": [], "expected": "y", "actual": "z"})),
            "plan: repro_steps is empty; it needs at least 1");
        assert_eq!(plan_error("bug", json!({"symptom": "x", "repro_steps": ["a", " "], "expected": "y", "actual": "z"})),
            "plan.repro_steps[1] is blank");
        assert_eq!(result_error("bug", plan.clone(), json!({"root_cause": "a", "fix": "b", "regression_checked": []})),
            "result: proof is required (text)");
        assert!(result_error("bug", plan, json!({"root_cause": "a", "fix": "b", "proof": "c", "regression_checked": [], "extra": 1}))
            .starts_with("result: extra is not a field here"));
    }

    #[test]
    fn feature_needs_a_reason_for_each_unmet_criterion() {
        let plan = examples("feature").0;
        let error = result_error("feature", plan.clone(), json!({"criteria": [
            {"id": "export", "met": true, "evidence": "e"},
            {"id": "images", "met": false, "evidence": "e"}]}));
        assert_eq!(error, "result.criteria[1] (id \"images\"): reason is required because met is false");
        let unmet = check_result("feature", &plan, &examples("feature").1).unwrap();
        assert_eq!(unmet, vec!["images: Needs the asset server, out of scope"]);
    }

    #[test]
    fn plan_ids_are_unique_and_present() {
        assert_eq!(plan_error("feature", json!({"outcome": "o", "criteria": [{"id": "a", "text": "t"}, {"id": "a", "text": "u"}]})),
            "plan.criteria[1]: id \"a\" is already used by plan.criteria[0]; ids must be unique in criteria");
        assert_eq!(plan_error("feature", json!({"outcome": "o", "criteria": [{"text": "t"}]})),
            "plan.criteria[0]: id is required (text, unique in criteria)");
        assert_eq!(plan_error("feature", json!({"outcome": "o", "criteria": []})),
            "plan: criteria is empty; it needs at least 1");
    }

    #[test]
    fn a_result_covers_every_plan_id_exactly_once() {
        let plan = examples("feature").0;
        assert_eq!(result_error("feature", plan.clone(), json!({"criteria": [{"id": "export", "met": true, "evidence": "e"}]})),
            "result.criteria does not cover plan id \"images\": every plan id needs exactly one entry (record each with `atelier task check` as you go, or give it in the done result)");
        assert_eq!(result_error("feature", plan.clone(), json!({"criteria": [
            {"id": "export", "met": true, "evidence": "e"}, {"id": "export", "met": true, "evidence": "e"},
            {"id": "images", "met": true, "evidence": "e"}]})),
            "result.criteria[1]: id \"export\" is already covered by result.criteria[0]; give each plan id exactly once");
        assert_eq!(result_error("feature", plan, json!({"criteria": [{"id": "nope", "met": true, "evidence": "e"}]})),
            "The payload has 2 errors:\n- result.criteria[0]: id \"nope\" is not in the plan (plan ids: export, images)\n\
             - result.criteria does not cover plan ids \"export\", \"images\": every plan id needs exactly one entry (record each with `atelier task check` as you go, or give it in the done result)");
    }

    #[test]
    fn ui_change_needs_stored_images() {
        let plan = examples("ui_change").0;
        let error = result_error("ui_change", plan.clone(), json!({"screens": [{"id": "settings", "before": "a.png", "after": asset('b')}]}));
        assert!(error.starts_with("result.screens[0] (id \"settings\"): before must be a path to a PNG"), "{error}");
        assert_eq!(result_error("ui_change", plan, json!({"screens": [{"id": "settings", "before": asset('a')}]})),
            "result.screens[0] (id \"settings\"): after is required (text)");
        assert!(plan_error("ui_change", json!({"screens": [{"id": "s", "name": "n", "change": "c"}]}))
            .contains("how_to_reach is required"));
    }

    #[test]
    fn visual_types_need_two_different_stored_images() {
        for kind in ["ui_change", "ui_bug", "render_change"] {
            let (plan, mut result) = examples(kind);
            let key = item_lists(kind).unwrap().1;
            result[key][0]["reference"] = json!(asset('c'));
            if kind != "render_change" {
                result[key][0].as_object_mut().unwrap().remove("reference");
            }
            // A path that was never uploaded: missing, or not an image.
            result[key][0]["before"] = json!("shots/missing.png");
            result[key][0]["after"] = json!(asset('b'));
            let error = result_error(kind, plan.clone(), result.clone());
            assert!(error.contains("before must be a path to a PNG") && error.contains("missing, or not an image"), "{kind}: {error}");
            result[key][0]["before"] = json!(asset('a'));
            result[key][0].as_object_mut().unwrap().remove("after");
            assert!(result_error(kind, plan.clone(), result.clone()).ends_with("after is required (text)"), "{kind}");
            // The same file for both sides.
            result[key][0]["after"] = json!(asset('a'));
            assert!(result_error(kind, plan.clone(), result.clone()).contains("before and after are the same image"), "{kind}");
            result[key][0]["after"] = json!(asset('b'));
            assert!(check_result(kind, &plan, &result).unwrap().is_empty(), "{kind}");
            // `check` is checked against the same rule.
            let mut entry = result[key][0].clone();
            entry["after"] = json!(asset('a'));
            assert!(check_one(kind, &plan, entry["id"].as_str().unwrap(), &entry).unwrap_err().contains("same image"));
        }
    }

    #[test]
    fn ui_bug_has_the_bug_fields_and_screens() {
        let plan = examples("ui_bug").0;
        let mut without = plan.clone();
        without.as_object_mut().unwrap().remove("screens");
        assert_eq!(plan_error("ui_bug", without), "plan: screens is required (a list)");
        assert!(plan_error("ui_bug", json!({"symptom": "s", "repro_steps": ["a"], "expected": "e", "actual": "a",
            "screens": [{"id": "x", "name": "n"}]})).contains("how_to_reach is required"));
        let screens = json!([{"id": "menu", "before": asset('a'), "after": asset('b')}]);
        assert_eq!(result_error("ui_bug", plan.clone(), json!({"fix": "f", "screens": screens})),
            "result: root_cause is required (text)");
        assert!(check_result("ui_bug", &plan, &json!({"root_cause": "r", "fix": "f", "screens": screens})).unwrap().is_empty());
        assert_eq!(item_lists("ui_bug"), Some(("screens", "screens")));
        assert!(find("ui_bug").unwrap().review && find("ui_bug").unwrap().code);
    }

    #[test]
    fn render_change_needs_a_reference_only_where_the_plan_asks() {
        let plan = json!({"scenes": [
            {"id": "a", "scene": "a.gltf", "camera": "fov 60", "change": "c", "reference": true},
            {"id": "b", "scene": "b.gltf", "camera": "fov 40", "change": "c"}]});
        let both = |reference: Option<String>| {
            let mut first = json!({"id": "a", "before": asset('a'), "after": asset('b')});
            if let Some(shot) = reference { first["reference"] = json!(shot); }
            json!({"scenes": [first, {"id": "b", "before": asset('c'), "after": asset('d')}]})
        };
        assert_eq!(result_error("render_change", plan.clone(), both(None)),
            "result.scenes[0] (id \"a\"): reference is required because the plan asks for a reference image for this scene");
        assert!(result_error("render_change", plan.clone(), both(Some("ref.png".into()))).contains("reference must be a path to a PNG"));
        assert!(check_result("render_change", &plan, &both(Some(asset('e')))).unwrap().is_empty());
        assert!(plan_error("render_change", json!({"scenes": [{"id": "a", "scene": "s", "change": "c"}]})).contains("camera is required"));
        assert!(plan_error("render_change", json!({"scenes": [{"id": "a", "scene": "s", "camera": "c", "change": "c", "reference": "yes"}]}))
            .contains("reference must be true or false"));
    }

    #[test]
    fn ui_feature_needs_a_before_only_for_a_screen_that_existed() {
        let plan = examples("ui_feature").0;
        let result = |list: Value, pinned: Value| json!({"screens": [list, pinned]});
        let list = json!({"id": "list", "before": asset('a'), "after": asset('b')});
        // A new screen has no before: after alone is enough.
        assert!(check_result("ui_feature", &plan, &result(list.clone(), json!({"id": "pinned", "after": asset('c')}))).unwrap().is_empty());
        // A screen that existed must show how it was.
        assert_eq!(result_error("ui_feature", plan.clone(), result(json!({"id": "list", "after": asset('b')}), json!({"id": "pinned", "after": asset('c')}))),
            "result.screens[0] (id \"list\"): before is required because the plan says this screen existed (existed: true): give an image of how it looked before");
        // A before given anyway is checked against the image rule.
        assert!(result_error("ui_feature", plan.clone(), result(list.clone(), json!({"id": "pinned", "before": "shots/x.png", "after": asset('c')})))
            .contains("missing, or not an image"));
        assert!(result_error("ui_feature", plan.clone(), result(list.clone(), json!({"id": "pinned", "before": asset('c'), "after": asset('c')})))
            .contains("before and after are the same image"));
        assert!(result_error("ui_feature", plan.clone(), result(list, json!({"id": "pinned", "after": "shots/pinned.png"})))
            .contains("after must be a path to a PNG"));
        // The plan says what each screen must show.
        assert!(plan_error("ui_feature", json!({"outcome": "o", "screens": [{"id": "a", "name": "n", "how_to_reach": "h"}]})).contains("shows is required"));
        assert_eq!(plan_error("ui_feature", json!({"screens": [{"id": "a", "name": "n", "how_to_reach": "h", "shows": "s"}]})),
            "plan: outcome is required (text)");
        assert!(plan_error("ui_feature", json!({"outcome": "o", "screens": [{"id": "a", "name": "n", "how_to_reach": "h", "shows": "s", "existed": "yes"}]}))
            .contains("existed must be true or false"));
        assert_eq!(item_lists("ui_feature"), Some(("screens", "screens")));
        assert!(find("ui_feature").unwrap().review && find("ui_feature").unwrap().code && is_visual("ui_feature"));
    }

    #[test]
    fn render_feature_needs_a_before_where_it_existed_and_a_reference_where_asked() {
        let plan = json!({"outcome": "o", "scenes": [
            {"id": "old", "name": "Old", "scene": "a.gltf", "camera": "fov 60", "shows": "s", "existed": true},
            {"id": "new", "name": "New", "scene": "b.gltf", "camera": "fov 40", "shows": "s", "reference": true}]});
        let with = |old: Value, new: Value| json!({"scenes": [old, new]});
        let old = json!({"id": "old", "before": asset('a'), "after": asset('b')});
        let new = json!({"id": "new", "after": asset('c'), "reference": asset('d')});
        assert!(check_result("render_feature", &plan, &with(old.clone(), new.clone())).unwrap().is_empty());
        assert_eq!(result_error("render_feature", plan.clone(), with(json!({"id": "old", "after": asset('b')}), new.clone())),
            "result.scenes[0] (id \"old\"): before is required because the plan says this scene existed (existed: true): give an image of how it looked before");
        assert_eq!(result_error("render_feature", plan.clone(), with(old.clone(), json!({"id": "new", "after": asset('c')}))),
            "result.scenes[1] (id \"new\"): reference is required because the plan asks for a reference image for this scene");
        assert!(result_error("render_feature", plan.clone(), with(json!({"id": "old", "before": asset('b'), "after": asset('b')}), new))
            .contains("same image"));
        assert!(plan_error("render_feature", json!({"outcome": "o", "scenes": [{"id": "a", "name": "n", "scene": "s", "shows": "s"}]})).contains("camera is required"));
        assert_eq!(item_lists("render_feature"), Some(("scenes", "scenes")));
        assert!(find("render_feature").unwrap().review && is_visual("render_feature"));
        // `check` holds one scene to the same rule.
        assert!(check_one("render_feature", &plan, "old", &json!({"after": asset('b')})).unwrap_err().contains("before is required"));
        assert!(check_one("render_feature", &plan, "new", &json!({"after": asset('b'), "reference": asset('c')})).is_ok());
    }

    #[test]
    fn feature_and_bug_results_may_carry_screenshots_held_to_the_image_rule() {
        let (plan, mut result) = examples("feature");
        result["screens"] = json!([{"name": "Export menu", "after": asset('a')}, {"name": "Chat", "before": asset('b'), "after": asset('c')}]);
        assert_eq!(check_result("feature", &plan, &result).unwrap().len(), 1, "the example misses one criterion");
        assert!(has_screenshots(&result));
        result["screens"] = json!([{"name": "Export menu", "after": "shots/menu.png"}]);
        assert!(result_error("feature", plan.clone(), result.clone()).contains("result.screens[0]: after must be a path to a PNG"));
        result["screens"] = json!([{"name": "Export menu", "before": asset('a'), "after": asset('a')}]);
        assert!(result_error("feature", plan.clone(), result.clone()).contains("result.screens[0]: before and after are the same image"));
        result["screens"] = json!([{"before": asset('a'), "after": asset('b')}]);
        assert_eq!(result_error("feature", plan.clone(), result.clone()), "result.screens[0]: name is required (text)");
        result["screens"] = json!([]);
        assert!(result_error("feature", plan, result).contains("screens is empty"));
        let (plan, mut result) = examples("bug");
        assert!(!has_screenshots(&result));
        result["screens"] = json!([{"name": "Draft", "before": asset('a'), "after": asset('b')}]);
        assert!(check_result("bug", &plan, &result).unwrap().is_empty());
        result["screens"][0]["id"] = json!("x");
        assert!(result_error("bug", plan, result).contains("id is not a field here"));
    }

    fn optimization_plan(higher: bool) -> Value {
        json!({"targets": [
            {"id": "rps", "name": "Throughput", "metric": "requests/s", "unit": "rps", "baseline": 100, "target": 150, "how_measured": "wrk", "environment": "local", "higher_is_better": true},
            {"id": "mem", "name": "Memory", "metric": "rss", "unit": "MB", "baseline": 300, "target": 200, "how_measured": "ps", "environment": "local", "higher_is_better": higher},
            {"id": "p95", "name": "Latency", "metric": "p95", "unit": "ms", "baseline": 140, "target": 100, "how_measured": "bench", "environment": "local"}]})
    }

    #[test]
    fn optimization_works_out_met_and_demands_the_matching_reason() {
        let plan = optimization_plan(false);
        let entry = |id: &str, after: f64, extra: Value| {
            let mut row = json!({"id": id, "before": 1, "after": after, "runs": 5});
            for (k, v) in extra.as_object().unwrap() { row[k] = v.clone(); }
            row
        };
        let result = json!({"method": "m", "targets": [
            entry("rps", 160.0, json!({"why_faster": "w"})),
            entry("mem", 190.0, json!({"why_faster": "w"})),
            entry("p95", 140.0, json!({}))]});
        assert_eq!(result_error("optimization", plan.clone(), result),
            "result.targets[2] (id \"p95\"): failure_reason is required because after 140 does not meet target 100");
        let result = json!({"method": "m", "targets": [
            entry("rps", 160.0, json!({})),
            entry("mem", 190.0, json!({"why_faster": "w"})),
            entry("p95", 90.0, json!({"why_faster": "w"}))]});
        assert_eq!(result_error("optimization", plan.clone(), result),
            "result.targets[0] (id \"rps\"): why_faster is required because after 160 meets target 150");
        let result = json!({"method": "m", "targets": [
            entry("rps", 120.0, json!({"failure_reason": "IO bound"})),
            entry("mem", 190.0, json!({"why_faster": "w"})),
            entry("p95", 90.0, json!({"why_faster": "w", "failure_reason": "x"}))]});
        assert!(result_error("optimization", plan.clone(), result).contains("failure_reason is only for a target that was missed"));
        let result = json!({"method": "m", "targets": [
            entry("rps", 120.0, json!({"failure_reason": "IO bound"})),
            entry("mem", 190.0, json!({"why_faster": "w"})),
            entry("p95", 100.0, json!({"why_faster": "w"}))]});
        assert_eq!(check_result("optimization", &plan, &result).unwrap(), vec!["rps: IO bound"]);
        let result = json!({"method": "m", "targets": [
            entry("rps", 160.0, json!({"why_faster": "w"})),
            {"id": "mem", "before": 1, "after": "fast", "runs": 5},
            entry("p95", 90.0, json!({"why_faster": "w"}))]});
        assert_eq!(result_error("optimization", plan.clone(), result),
            "result.targets[1] (id \"mem\"): after must be a number, got text");
        let result = json!({"method": "m", "targets": [
            entry("rps", 160.0, json!({"why_faster": "w"})),
            {"id": "mem", "before": 1, "after": 1, "runs": 0, "why_faster": "w"},
            entry("p95", 90.0, json!({"why_faster": "w"}))]});
        assert_eq!(result_error("optimization", plan, result),
            "result.targets[1] (id \"mem\"): runs is 0; it must be at least 1");
        assert_eq!(plan_error("optimization", json!({"targets": [{"id": "x", "name": "n", "metric": "m", "unit": "u", "baseline": "fast", "target": 1, "how_measured": "h", "environment": "e"}]})),
            "plan.targets[0] (id \"x\"): baseline must be a number, got text");
    }

    #[test]
    fn plan_type() {
        let plan = examples("plan").0;
        assert_eq!(result_error("plan", plan.clone(), json!({"document": "d", "decisions": [], "open_questions": [], "proposed_tasks": [{"type": "epic", "title": "t", "why": "w"}]})),
            "result.proposed_tasks[0]: type \"epic\" is not a task type (types: bug, feature, ui_change, ui_feature, ui_bug, render_bug, render_change, render_feature, optimization, plan, investigation, refactor, tests, review, qa, docs, chore, general)");
        assert_eq!(result_error("plan", plan, json!({"decisions": [], "open_questions": [], "proposed_tasks": []})),
            "result: document is required (text)");
    }

    #[test]
    fn investigation() {
        let plan = examples("investigation").0;
        assert_eq!(result_error("investigation", plan.clone(), json!({"answers": [{"id": "leak", "answer": "a", "evidence": [], "confidence": "high"}]})),
            "result.answers[0] (id \"leak\"): evidence is empty; it needs at least 1");
        assert_eq!(result_error("investigation", plan, json!({"answers": [{"id": "leak", "answer": "a", "evidence": ["x"], "confidence": "sure"}]})),
            "result.answers[0] (id \"leak\"): confidence is \"sure\"; it must be one of low, medium, high");
    }

    #[test]
    fn refactor() {
        let plan = examples("refactor").0;
        assert_eq!(result_error("refactor", plan.clone(), json!({"invariants": [{"id": "schema", "how_verified": "v"}], "files_changed": 2.5, "net_lines": 1, "deviations": []})),
            "result: files_changed must be a whole number, got a number");
        assert!(check_result("refactor", &plan, &json!({"invariants": [{"id": "schema", "how_verified": "v"}], "files_changed": 2, "net_lines": -10, "deviations": []})).unwrap().is_empty());
    }

    #[test]
    fn tests_type() {
        let plan = examples("tests").0;
        assert_eq!(result_error("tests", plan.clone(), json!({"behaviors": [{"id": "retry", "test_path": "p", "test_name": "n", "fails_without_code": false}]})),
            "result.behaviors[0] (id \"retry\"): reason is required because fails_without_code is false");
        assert_eq!(result_error("tests", plan, json!({"behaviors": [{"id": "retry", "test_path": "p", "test_name": "n"}]})),
            "result.behaviors[0] (id \"retry\"): fails_without_code is required (true or false)");
    }

    #[test]
    fn review() {
        let plan = examples("review").0;
        assert_eq!(result_error("review", plan.clone(), json!({"verdict": "changes_needed", "findings": []})),
            "result: findings is empty, and verdict changes_needed needs at least one finding");
        assert_eq!(result_error("review", plan.clone(), json!({"verdict": "approve", "findings": [{"severity": "huge", "location": "l", "summary": "s", "failure_scenario": "f"}]})),
            "result.findings[0]: severity is \"huge\"; it must be one of high, medium, low");
        assert!(check_result("review", &plan, &json!({"verdict": "approve", "findings": []})).unwrap().is_empty());
        assert_eq!(plan_error("review", json!({"focus": []})), "plan: target is required (text)");
    }

    #[test]
    fn qa() {
        let plan = examples("qa").0;
        assert_eq!(result_error("qa", plan.clone(), json!({"scenarios": [{"id": "login", "passed": false, "evidence": "e"}]})),
            "result.scenarios[0] (id \"login\"): notes is required because passed is false");
        assert_eq!(check_result("qa", &plan, &json!({"scenarios": [{"id": "login", "passed": false, "evidence": "e", "notes": "500 error"}]})).unwrap(),
            vec!["login: 500 error"]);
        assert_eq!(plan_error("qa", json!({"scenarios": [{"id": "a", "steps": [], "expected": "x"}]})),
            "plan.scenarios[0] (id \"a\"): steps is empty; it needs at least 1");
    }

    #[test]
    fn docs() {
        let plan = examples("docs").0;
        assert_eq!(result_error("docs", plan, json!({"pages": [{"id": "readme", "path": "README.md"}]})),
            "result.pages[0] (id \"readme\"): what_changed is required (text)");
        assert_eq!(plan_error("docs", json!({"pages": [{"id": "a", "path": "p", "change": "c"}]})), "plan: audience is required (text)");
    }

    #[test]
    fn chore() {
        let plan = examples("chore").0;
        assert_eq!(result_error("chore", plan.clone(), json!({"steps": [{"id": "deps", "done": false}]})),
            "result.steps[0] (id \"deps\"): reason is required because done is false");
        assert_eq!(check_result("chore", &plan, &json!({"steps": [{"id": "deps", "done": false, "reason": "blocked upstream"}]})).unwrap(),
            vec!["deps: blocked upstream"]);
    }

    #[test]
    fn general() {
        let plan = examples("general").0;
        assert_eq!(result_error("general", plan, json!({"done_when": [{"id": "posted", "met": "yes", "evidence": "e"}]})),
            "result.done_when[0] (id \"posted\"): met must be true or false, got text");
        assert_eq!(plan_error("general", json!({"outcome": "o"})), "plan: done_when is required (a list)");
    }

    #[test]
    fn media_paths_are_recognised_by_extension() {
        assert!(looks_like_media("shots/a.PNG"));
        assert!(looks_like_media("/tmp/run.webm"));
        assert!(!looks_like_media("server/src/a.rs:10"));
        assert!(!looks_like_media(&asset('a')));
    }
}

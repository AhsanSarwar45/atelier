//! A task payload is refused once, with every error in it, and no chat is
//! asked to explain the task types it did not choose (docs/tasks.md).

use std::path::Path;

use atelier::workbench::tasks::{self, catalog::Catalog, checks::{draft_check_results, CheckResults, Run}, Outcome, TaskError};
use atelier::workbench::{library, references};
use crate::gaps::*;
use serde_json::{json, Value};

/// The built-in types with their default items, as a new install has them.
fn types() -> Catalog {
    let install = tempfile::tempdir().unwrap();
    Catalog::load(install.path(), None).unwrap()
}

fn check(name: &str) -> Value {
    shell_check(name, &format!("cargo test {name}"), "FAILED|panicked", &[])
}

fn propose(store: &Db, payload: &Value) -> Result<(tasks::ProposalRow, String), TaskError> {
    tasks::propose(&store.store, "p", "s1", payload, None, 1, &types())
}

fn proposals(store: &Db) -> i64 {
    store.connection().query_row("SELECT COUNT(*) FROM task_proposal", [], |row| row.get(0)).unwrap()
}

/// Every expected error is in the refusal, each on a line of its own, and
/// nothing else is.
fn assert_errors(message: &str, expected: &[&str]) {
    let listed: Vec<&str> = message.lines().filter_map(|line| line.strip_prefix("- ")).collect();
    for error in expected {
        assert_eq!(listed.iter().filter(|line| line.contains(error)).count(), 1, "\"{error}\" is listed once:\n{message}");
    }
    assert_eq!(listed.len(), expected.len(), "only the errors in the payload are listed:\n{message}");
}

fn feature() -> Value {
    json!({"type": "feature", "title": "Export a chat", "why": "Chats cannot be shared", "plan": {
        "outcome": "A chat can be exported",
        "criteria": [
            {"id": "save", "text": "Export saves a file", "checks": [check("save")]},
            {"id": "order", "text": "Messages keep their order", "checks": [check("order")]}],
        "requirements": [
            {"id": "edge-cases", "text": "Edge cases are tested", "checks": [check("empty")]},
            {"id": "docs-updated", "text": "Docs are updated", "declined": "nothing is documented yet"}]}})
}

// --- propose and create ------------------------------------------------------

#[test]
fn a_proposal_is_refused_once_with_every_error() {
    let (_d, store) = task_store();
    let mut payload = feature();
    payload["priority"] = json!("high");
    payload["title"] = json!("t".repeat(130));
    payload["why"] = json!("w".repeat(301));
    let plan = payload["plan"].as_object_mut().unwrap();
    plan.remove("outcome");
    plan.remove("requirements");
    plan["criteria"][0] = json!({"id": "save"});
    let order = plan["criteria"][1]["checks"][0].as_object_mut().unwrap();
    order.insert("kind".into(), json!("characterisation"));
    order.remove("given");

    assert_errors(&refused(propose(&store, &payload)), &[
        "priority is not a propose field",
        "title is 130 characters; the limit is 120",
        "why is 301 characters; the limit is 300",
        "outcome is required",
        "(id \"save\"): text is required",
        "(id \"save\") has no checks",
        "given is required",
        "red is not used by a characterisation check",
        "\"edge-cases\", \"docs-updated\"",
    ]);
    assert_eq!(proposals(&store), 0, "a refused proposal is not stored");
    propose(&store, &feature()).unwrap();
}

#[test]
fn an_unknown_type_does_not_hide_the_other_errors() {
    let (_d, store) = task_store();
    let mut payload = feature();
    payload["type"] = json!("epic");
    payload["title"] = json!("t".repeat(130));
    assert_errors(&refused(propose(&store, &payload)), &["\"epic\" is not a task type", "title is 130 characters"]);
}

#[test]
fn values_of_the_wrong_shape_are_all_named() {
    let (_d, store) = task_store();
    let mut payload = feature();
    payload["plan"] = json!({"outcome": 5, "requirements": "none",
        "criteria": ["save", {"text": "no id"}, {"id": "order", "text": "x", "checks": "run it"}]});
    assert_errors(&refused(propose(&store, &payload)), &[
        "outcome must be text, got a number",
        "plan.criteria[0] must be an object, got text",
        "plan.criteria[1]: id is required",
        "plan.criteria[1] has no checks",
        "checks must be a list of checks, got text",
        "plan.requirements must be a list",
    ]);
    for (plan, expected) in [(json!("ship it"), "plan must be an object, got text"), (Value::Null, "plan is required")] {
        payload["plan"] = plan;
        let message = refused(propose(&store, &payload));
        assert!(message.contains(expected) && !message.contains("\n- "), "one error is given on its own: {message}");
    }
}

#[test]
fn a_single_error_is_given_without_a_list() {
    let (_d, store) = task_store();
    let mut payload = feature();
    payload["title"] = json!("t".repeat(130));
    assert_eq!(refused(propose(&store, &payload)), "title is 130 characters; the limit is 120");
}

/// A check's files are read even when its other fields have errors.
#[test]
fn a_missing_file_is_named_with_the_other_errors_of_its_check() {
    let (_d, store) = task_store();
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("save.sh"), "exit 1\n").unwrap();
    let mut payload = feature();
    payload["plan"]["criteria"][0]["checks"][0]["files"] = json!(["save.sh", "order.sh"]);
    payload["plan"]["criteria"][1]["checks"][0]["files"] = json!(["images.sh"]);
    payload["plan"]["criteria"][1]["checks"][0]["kind"] = json!("tset");
    payload["plan"]["criteria"][1].as_object_mut().unwrap().remove("id");
    let found = draft_check_results(folder.path(), "feature", &payload["plan"], &[]);
    let message = refused(tasks::propose(&store.store, "p", "s1", &payload, Some(&found), 1, &types()));
    assert_errors(&message, &["id is required", "\"tset\" is not a check kind", "missing from the chat's folder: order.sh, images.sh."]);
}

// --- amend and done ----------------------------------------------------------

fn ask_as_sent(store: &Db, action: &str, number: Option<i64>, payload: Value, check_results: Option<CheckResults>) -> Result<Outcome, TaskError> {
    tasks::apply(&store.store, &tasks::Request {
        action: action.into(), actor: "agent".into(), session: Some("s1".into()), project: "p".into(),
        number, payload, check_results, types: types(), now: 1, ..Default::default()
    })
}

/// A chore of one step, started.
fn started(store: &Db) -> i64 {
    let payload = json!({"type": "chore", "title": "Tidy", "why": "It is untidy",
        "plan": {"steps": [{"id": "tidy", "text": "Tidy it", "checks": [check("tidy")]}]}});
    let number = ask_as_sent(store, "create", None, payload, Some(CheckResults::default())).unwrap().task.number;
    let mut red = CheckResults::default();
    red.runs.entry("tidy".into()).or_default().insert("tidy".into(), Run {
        command: "cargo test tidy".into(), exit: 101, output: "tidy FAILED".into(), output_tail: "tidy FAILED".into(), ..Default::default() });
    ask_as_sent(store, "start", Some(number), json!({}), Some(red)).unwrap();
    number
}

#[test]
fn an_amend_is_refused_once_with_every_error() {
    let (_d, store) = task_store();
    let number = started(&store);
    let plan = json!({"steps": [{"id": "tidy", "checks": [check("tidy")]}, {"id": "sweep", "text": "Sweep it"}]});
    assert_errors(&refused(ask_as_sent(&store, "amend", Some(number), json!({"plan": plan}), Some(CheckResults::default()))), &[
        "(id \"tidy\"): text is required",
        "(id \"sweep\") has no checks",
        "reason is required",
    ]);
}

#[test]
fn an_amend_names_missing_files_with_the_other_errors() {
    let (_d, store) = task_store();
    let folder = tempfile::tempdir().unwrap();
    let number = started(&store);
    let sweep = |name: &str, file: &str| shell_check(name, "sh sweep.sh", "FAILED", &[file]);
    let mut unreadable = sweep("dust", "dust.sh");
    unreadable["kind"] = json!("tset");
    let plan = json!({"steps": [{"id": "tidy", "text": "Tidy it", "checks": [check("tidy"), sweep("floor", "floor.sh"), unreadable]}]});
    let found = draft_check_results(folder.path(), "chore", &plan, &[]);
    assert_errors(&refused(ask_as_sent(&store, "amend", Some(number), json!({"plan": plan}), Some(found))), &[
        "\"tset\" is not a check kind",
        "reason is required",
        "tidy: \"floor\" names floor.sh, which is not in the chat's folder",
        "tidy: \"dust\" names dust.sh, which is not in the chat's folder",
    ]);
}

#[test]
fn done_is_refused_once_with_every_error() {
    let (_d, store) = task_store();
    let number = started(&store);
    let payload = json!({"sumary": "Tidied", "commits": ["latest"], "followups": ["Tidy the docs"],
        "result": {"steps": [{"id": "tidy", "done": true}], "notes": "none"}});
    assert_errors(&refused(ask_as_sent(&store, "done", Some(number), payload, None)), &[
        "sumary is not a done field",
        "summary is required",
        "commits[0] \"latest\" is not a commit SHA",
        "followups[0] must be an object, got text",
        "notes is not a field here",
        "steps is not given for a task with checks",
    ]);
}

// --- no reasons for the types not chosen -------------------------------------

#[test]
fn a_task_needs_no_reason_for_each_type() {
    let (_d, store) = task_store();
    propose(&store, &feature()).unwrap();
    ask_as_sent(&store, "create", None, feature(), Some(CheckResults::default())).unwrap();
}

/// A chat opened before the rule was removed still sends its reasons.
#[test]
fn type_reasons_from_an_open_chat_are_ignored() {
    let (_d, store) = task_store();
    for reasons in [json!({"feature": "it is new"}), json!({"docs": " ", "epic": "no such type"}), json!("none"), Value::Null] {
        let mut payload = feature();
        payload["decisions"] = reasons.clone();
        propose(&store, &payload).unwrap_or_else(|error| panic!("refused with decisions {reasons}: {error:?}"));
    }
}

#[test]
fn no_chat_is_told_to_give_type_reasons() {
    let (data, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let snapshot = library::resolve(data.path(), Some(root.path() as &Path)).unwrap();
    let asked = references::block(&references::find("@task tidy the export"), &Default::default(), &snapshot).unwrap();
    assert!(asked.contains("atelier task create"), "{asked}");
    for (place, text) in [("@task", asked), ("the Tasks rules", snapshot.guidance())] {
        assert!(!text.contains("\"decisions\"") && !text.contains("`decisions`"), "{place} asks for a reason for each type");
    }
}

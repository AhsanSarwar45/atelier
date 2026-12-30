//! The grid rules are in the `atelier-grids` skill, read by a chat that works
//! on a grid, and not in the guidance every chat gets (docs/grids.md).

use atelier::workbench::library::{self, Snapshot};
use atelier::workbench::{grids, references, tasks};
use crate::gaps::*;
use serde_json::json;

const SKILL: &str = "atelier-grids";

/// One phrase from each part of the grid rules.
const RULES: &[&str] = &[
    "their only placeholder",
    "CASE <grid>/<row>/<col>/<case> PASS|FAIL",
    "`red` must contain the case id",
    "A grid has no default order",
    "after 3 rounds",
    "order → cases → reviewed → proved",
    "atelier grid prove SLUG ROW COL",
    "belong to the project, not to a branch",
    "\"cells\":[{\"grid\",\"row\",\"col\",\"reason\"}]",
    "atelier task check N ROW.COL",
];

fn snapshot() -> Snapshot {
    let (data, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    library::resolve(data.path(), Some(root.path())).unwrap()
}

/// Text on one line, so a phrase is found wherever the lines wrap.
fn joined(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn a_chat_is_not_given_the_grid_rules() {
    let guidance = joined(&snapshot().guidance());
    let given: Vec<&&str> = RULES.iter().filter(|rule| guidance.contains(**rule)).collect();
    assert!(given.is_empty(), "every chat still gets these grid rules: {given:?}");
    assert!(guidance.contains("Read `atelier-grids`"), "the Tasks rules say where the grid rules are");
}

#[test]
fn the_grids_skill_has_every_grid_rule() {
    let (_, text) = snapshot().skill_text(SKILL).unwrap();
    let text = joined(&text);
    let missing: Vec<&&str> = RULES.iter().filter(|rule| !text.contains(**rule)).collect();
    assert!(missing.is_empty(), "the skill lacks these grid rules: {missing:?}");
}

#[test]
fn work_on_a_grid_names_the_skill_to_read() {
    let (_d, store) = task_store();
    grid_without_checks(&store, "camera");
    let loaded = grids::load(store.connection(), "p", "camera").unwrap().unwrap();
    let looked = references::Looked {
        audit_slugs: vec!["camera".into()],
        grids: ["camera", "camera.glare.gpu"].iter()
            .map(|id| (id.to_string(), grids::describe(id, Some(&loaded), &Default::default(), false)))
            .collect(),
        ..Default::default()
    };
    let mut silent = Vec::new();
    for message in ["@matrix the camera area", "@audit camera", "@grid:camera what is left?", "@grid:camera.glare.gpu prove it"] {
        let block = references::block(&references::find(message), &looked, &snapshot()).unwrap();
        if !block.contains(SKILL) {
            silent.push(message.to_string());
        }
    }
    owner_says(&store, "s1", "@task prove the cell");
    let made = ask(&store, "create", None, json!({"type": "chore", "title": "Cell", "why": "Coverage",
        "plan": {"steps": [{"id": "a", "text": "Prove it", "checks": [shell_check("a", "cargo test a", "FAILED", &[])]}]},
        "cells": [{"grid": "camera", "row": "glare", "col": "gpu"}]}), None).unwrap();
    if !made.summary.contains(SKILL) {
        silent.push("a task with grid cells".into());
    }
    let mut templates = request("checks", "agent", Some("s1"), "camera");
    templates.payload = json!({"columns": [
        {"id": "gpu", "checks": [template("gpu", "cargo test --test gpu_{row}", &[])]},
        {"id": "perf", "checks": [template("perf", "cargo bench {row}", &[])]}]});
    templates.hashes = Some(json!({"files": {}}));
    apply(&store, &templates).unwrap();
    approve_cases(&store, "camera");
    let pick = grids::Pick::parse(&json!({"slug": "camera", "rows": ["sunstar"], "cols": "*", "onlyGaps": false})).unwrap();
    let (_, _, sent) = tasks::create_from_pick(&store.store, "p", "s1", &pick, &grids::Prints::new(), None, 5, &Default::default()).unwrap();
    if !format!("{sent:?}").contains(SKILL) {
        silent.push("a task the user makes from grid cells".into());
    }
    assert!(silent.is_empty(), "no mention of the {SKILL} skill for: {silent:?}");
}

//! Agents learn the `atelier` commands from the library: a few lines every
//! chat carries, and a skill per area that only a chat needing it reads.
//! Each command an agent may run names the library item that teaches it, and
//! that item must name the command, so the guidance cannot fall behind.
use serde_json::Value;
use std::{collections::BTreeMap, path::Path, process::{Command, Output}};

fn run_in(cwd: &Path, data: &Path, args: &[&str]) -> Output {
    let mut program = Command::new(env!("CARGO_BIN_EXE_atelier"));
    for (name, _) in std::env::vars() {
        if name.starts_with("ATELIER_") || name.starts_with("BEADS_WEB_") {
            program.env_remove(name);
        }
    }
    program.args(args).current_dir(cwd).env("ATELIER_DATA_DIR", data)
        .stdin(std::process::Stdio::null()).output().unwrap()
}

fn json(cwd: &Path, data: &Path, args: &[&str]) -> Value {
    let out = run_in(cwd, data, args);
    assert!(out.status.success(), "atelier {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

/// The built-in library items by ID, as a chat in a plain folder gets them
/// with every optional part of Atelier enabled.
fn library() -> BTreeMap<String, Value> {
    library_with(&["sift/enabled"])
}

fn library_with(enabled: &[&str]) -> BTreeMap<String, Value> {
    let scratch = tempfile::tempdir().unwrap();
    for file in enabled {
        let file = scratch.path().join("data").join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "").unwrap();
    }
    let snapshot = json(scratch.path(), &scratch.path().join("data"), &["tool", "skills", "list"]);
    snapshot["items"].as_array().unwrap().iter()
        .map(|row| (row["item"]["id"].as_str().unwrap().to_string(), row["item"].clone()))
        .collect()
}

/// An item's whole text: its body and every resource it carries.
fn text(item: &Value) -> String {
    let mut all = item["content"].as_str().unwrap_or_default().to_string();
    for resource in item["resources"].as_object().into_iter().flatten() {
        all.push('\n');
        all.push_str(resource.1.as_str().unwrap_or_default());
    }
    all
}

fn commands() -> Vec<Value> {
    let scratch = tempfile::tempdir().unwrap();
    json(scratch.path(), &scratch.path().join("data"), &["commands", "--json"]).as_array().unwrap().clone()
}

#[test]
fn every_agent_command_is_taught_by_the_item_it_names() {
    let library = library();
    for command in commands().iter().filter(|c| c["audience"] == "agent") {
        let path = command["path"].as_str().unwrap();
        let guide = command["guide"].as_str().unwrap_or_else(|| panic!("{path} names no guide"));
        let item = library.get(guide).unwrap_or_else(|| panic!("{path}: guide {guide} is not in the library"));
        assert!(text(item).contains(&format!("atelier {path}")), "{guide} does not teach `atelier {path}`");
    }
}

#[test]
fn the_guide_of_a_disabled_part_is_not_offered() {
    assert!(library().contains_key("atelier-sift"));
    assert!(!library_with(&[]).contains_key("atelier-sift"));
}

#[test]
fn every_group_leads_to_pinned_commands_without_loading_the_catalogue() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let data = root.join("data");
    let groups = json(root, &data, &["commands", "--groups", "--json"]);
    let groups = groups.as_array().unwrap();
    let entries = commands();
    let agent: Vec<_> = entries
        .iter()
        .filter(|c| c["audience"] == "agent")
        .collect();
    let library = library();
    let mut seen = std::collections::BTreeSet::new();
    let mut count = 0;
    for group in groups {
        let name = group["name"].as_str().unwrap();
        assert!(seen.insert(name), "duplicate group {name}");
        let members: Vec<_> = agent
            .iter()
            .filter(|c| c["path"].as_str().unwrap().split_whitespace().next() == Some(name))
            .collect();
        assert!(!members.is_empty(), "no agent commands in {name}");
        assert_eq!(group["count"], members.len());
        count += members.len();
        let guides = group["guides"].as_array().unwrap();
        for command in members {
            let path = command["path"].as_str().unwrap();
            assert!(guides.contains(&command["guide"]), "wrong guide for {path}");
            let item = &library[command["guide"].as_str().unwrap()];
            assert_eq!(item["kind"], "skill", "{path} should load on demand");
            let usage = format!("atelier {path} {}", command["args"].as_str().unwrap());
            let body = item["content"].as_str().unwrap();
            assert!(
                item["resources"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .any(|(file, page)| {
                        body.contains(file)
                            && page.as_str().is_some_and(|text| {
                                text.contains(&format!("`{}`", usage.trim_end()))
                                    && text.contains(command["summary"].as_str().unwrap())
                            })
                    }),
                "missing usage or summary for {path}"
            );
        }
    }
    assert_eq!(count, agent.len());
}

#[test]
fn area_guides_are_skills_read_only_when_needed() {
    let library = library();
    let guides: std::collections::BTreeSet<String> = commands().iter()
        .filter_map(|c| c["guide"].as_str().map(str::to_string)).collect();
    for wanted in ["atelier-workflows", "atelier-chats", "atelier-workers", "atelier-projects", "atelier-library", "atelier-settings", "atelier-memory", "atelier-browser"] {
        assert!(guides.contains(wanted), "no command is taught by {wanted}");
    }
    for guide in guides.iter().filter(|g| !matches!(g.as_str(), "atelier-presentation" | "atelier-tasks")) {
        let item = &library[guide];
        assert_eq!(item["kind"], "skill", "{guide} is a skill, so a chat sees one line of it");
        assert_eq!(item["automatic"], true, "{guide} is listed in every chat's skill index");
        let description = item["description"].as_str().unwrap_or_default();
        assert!(!description.is_empty() && description.len() <= 240, "{guide}: its index line is short ({} chars)", description.len());
    }
}

#[test]
fn the_always_on_rules_do_not_grow() {
    let library = library();
    let always = library["atelier-presentation"]["content"].as_str().unwrap();
    // 3507 plus the Ledger section every chat now carries (225 chars).
    assert!(always.len() <= 3732, "the always-on Atelier rules grew to {} chars", always.len());
}

#[test]
fn every_reference_a_skill_links_is_a_resource_it_carries() {
    let library = library();
    let link = regex::Regex::new(r"references/[A-Za-z0-9_.-]+\.(?:md|json)").unwrap();
    for (id, item) in library.iter().filter(|(_, item)| item["kind"] == "skill") {
        let resources = item["resources"].as_object().cloned().unwrap_or_default();
        for found in link.find_iter(&text(item)) {
            assert!(resources.contains_key(found.as_str()), "{id} links {} but does not carry it", found.as_str());
        }
    }
}

#[test]
fn no_guide_teaches_a_command_that_does_not_exist() {
    let library = library();
    for (id, item) in &library {
        assert!(!text(item).contains("screen-check plan"), "{id} teaches `screen-check plan`, which is not a command");
    }
}

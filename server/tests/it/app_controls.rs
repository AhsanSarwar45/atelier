//! The app's controls are written down once, in the list `atelier app
//! controls --json` prints. An agent finds the control for a question with
//! `atelier app find`, does what it may do itself on the command line, and
//! hands the user the control for anything that needs them: a sign-in, or
//! a change they must confirm. The chat draws the control as a widget, and
//! the front end's copy of the list is checked against the program's.
use serde_json::Value;
use std::{path::Path, process::{Command, Output}};

fn dead_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn run(args: &[&str]) -> Output {
    let scratch = tempfile::tempdir().unwrap();
    let mut program = Command::new(env!("CARGO_BIN_EXE_atelier"));
    // Nothing of the chat the tests may run in: its app, or the account its
    // provider is signed in to.
    program.env_clear().env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", scratch.path())
        .args(args).current_dir(scratch.path())
        .env("ATELIER_DATA_DIR", scratch.path().join("data"))
        .env("ATELIER_PORT", dead_port().to_string())
        .stdin(std::process::Stdio::null())
        .output().unwrap()
}

fn text(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

pub(crate) fn controls() -> Vec<Value> {
    let out = run(&["app", "controls", "--json", "--resolved"]);
    assert!(out.status.success(), "atelier app controls --json failed: {}", text(&out));
    serde_json::from_slice::<Value>(&out.stdout).expect("the control list is JSON")
        .as_array().expect("the control list is an array").clone()
}

fn control<'a>(all: &'a [Value], id: &str) -> &'a Value {
    all.iter().find(|c| c["id"] == id).unwrap_or_else(|| panic!("no control {id} in the list"))
}

/// The list the screens are built with.
fn for_screens() -> Value {
    let out = run(&["app", "controls", "--json", "--for-screens"]);
    assert!(out.status.success(), "the screens' list of controls failed: {}", text(&out));
    serde_json::from_slice(&out.stdout).expect("the list is JSON")
}

/// The widget fences a command printed, read back as JSON.
fn fences(out: &Output) -> Vec<Value> {
    let stdout = String::from_utf8_lossy(&out.stdout);
    stdout.split("```atelier-widget\n").skip(1)
        .map(|rest| serde_json::from_str(rest.split("\n```").next().unwrap()).expect("a fence holds JSON"))
        .collect()
}

/// Each control's place in the settings: its id, and its address from the page
/// on. The ids are held by chats, so one stays when its place moves.
const SECTIONS: &[(&str, &str)] = &[
    ("appearance", "general&find=Theme"),
    ("terminal", "general&find=Terminal"),
    ("tags", "general&find=Project%20tags"),
    ("notifications", "notifications"),
    ("android-app", "android-app"),
    ("accounts", "accounts"),
    ("default-agents", "default-agents"),
    ("search", "default-agents&find=Chat%20search"),
    ("git", "default-agents&find=Commit%20messages"),
    ("connectors", "connectors"),
    ("library", "library"),
    ("files", "library&tab=files"),
    ("claude", "claude"),
    ("codex", "codex"),
    ("task-types", "task-types"),
    ("watchers", "watchers"),
    ("sift", "sift"),
    ("limits", "limits"),
    ("storage", "storage"),
    ("memory", "storage&tab=memory"),
    ("remote", "access&tab=remote"),
    ("root-access", "access&tab=root"),
    ("about", "updates&find=Latest%20release"),
    ("dependencies", "updates&find=Provider%20CLIs"),
];
const PROJECT_SECTIONS: &[(&str, &str)] = &[
    ("project", "project"),
    ("chat-names", "project&find=Chat%20names"),
    ("connectors", "connectors"),
    ("library", "library"),
    ("files", "library&ptab=files"),
    ("claude", "claude"),
    ("codex", "codex"),
    ("task-types", "task-types"),
    ("watchers", "watchers"),
    ("workflows", "workflows"),
    ("topics", "topics"),
];

#[test]
fn every_settings_section_is_a_control_that_links_to_its_page() {
    let all = controls();
    for (section, at) in SECTIONS {
        let one = control(&all, &format!("section.{section}"));
        assert_eq!(one["link"], format!("/settings?section={at}"), "section.{section} links elsewhere");
    }
    for (section, at) in PROJECT_SECTIONS {
        let one = control(&all, &format!("project-section.{section}"));
        assert_eq!(one["link"], format!("/project?id={{project}}&settings={at}"), "project-section.{section} links elsewhere");
    }
}

/// The user is told the name they then look for in the settings.
#[test]
fn a_providers_section_is_called_what_its_settings_page_is() {
    let all = controls();
    for (id, title, summary) in [
        ("section.claude", "Claude", "Settings for Claude's defaults, connectors and plugins for each account"),
        ("section.codex", "ChatGPT", "Settings for ChatGPT's defaults, connectors and plugins for each account"),
        ("project-section.claude", "Project Claude", "Settings for the project's Claude defaults and plugins"),
        ("project-section.codex", "Project ChatGPT", "Settings for the project's ChatGPT defaults and plugins"),
    ] {
        let one = control(&all, id);
        assert_eq!((&one["title"], &one["summary"]), (&title.into(), &summary.into()), "{id}");
    }
    let files = control(&all, "section.files")["keywords"].to_string();
    assert!(files.contains("claude md") && files.contains("agents md") && !files.contains("codex md"), "{files}");
}

#[test]
fn every_control_says_where_it_lives_and_who_may_do_each_action() {
    let all = controls();
    for id in ["connector", "mcp.server", "plugin", "account", "setting"] {
        control(&all, id);
    }
    for one in &all {
        let id = one["id"].as_str().expect("every control has an id");
        assert!(one["summary"].as_str().is_some_and(|s| !s.is_empty()), "{id} has no summary");
        assert!(one["link"].as_str().is_some_and(|l| l.starts_with('/')), "{id} has no link inside the app");
        assert!(one["example"].is_object(), "{id} has no example params");
        for action in one["actions"].as_array().unwrap_or_else(|| panic!("{id} lists no actions")) {
            let actor = action["actor"].as_str().unwrap_or_default();
            assert!(matches!(actor, "agent" | "user" | "confirm"), "{id}: actor {actor:?} is not agent, user or confirm");
            assert!(action["command"].as_str().is_some_and(|c| c.starts_with("atelier ")), "{id}: an action has no command");
        }
    }
    let mcp = control(&all, "mcp.server");
    let actor = |name: &str| mcp["actions"].as_array().unwrap().iter()
        .find(|a| a["id"] == name).map(|a| a["actor"].clone()).unwrap_or(Value::Null);
    assert_eq!(actor("login"), "user", "signing in to an MCP server needs the user");
    assert_eq!(actor("logout"), "confirm", "signing out of an MCP server needs the user's OK");
}

#[test]
fn find_answers_a_question_with_the_control_that_does_it() {
    for (question, expected) in [
        ("sign in to an mcp server", "mcp.server"),
        ("turn a plugin on", "plugin"),
        ("install a plugin", "plugin"),
        ("connect slack", "section.connectors"),
        ("change the theme", "section.appearance"),
        ("default model for new chats", "setting"),
        ("watcher presets", "section.watchers"),
        ("sift", "section.sift"),
        ("project topics", "project-section.topics"),
    ] {
        let out = run(&["app", "find", question, "--json"]);
        assert!(out.status.success(), "atelier app find {question:?}: {}", text(&out));
        let found: Value = serde_json::from_slice(&out.stdout).expect("find --json prints JSON");
        assert_eq!(found[0]["id"], expected, "the first answer to {question:?} is not {expected}: {found}");
    }
}

#[test]
fn an_action_that_needs_the_person_hands_them_the_control() {
    for args in [
        &["mcp", "login", "skilltap", "--provider", "claude"][..],
        &["mcp", "logout", "skilltap", "--provider", "claude"][..],
    ] {
        let out = run(args);
        assert!(out.status.success(), "atelier {}: {}", args.join(" "), text(&out));
        let shown = fences(&out);
        assert_eq!(
            shown,
            vec![serde_json::json!({"type": "control", "control": "mcp.server", "params": {"provider": "claude", "id": "skilltap", "account": "system"}})],
            "atelier {} did not hand over the control", args.join(" ")
        );
        assert!(
            text(&out).contains("/settings?section=claude&account=system&tab=connectors&item=skilltap"),
            "atelier {} does not name the settings page: {}", args.join(" "), text(&out)
        );
    }
}

#[test]
fn app_show_presents_a_control_and_refuses_one_that_is_not_listed() {
    let out = run(&["app", "show", "plugin", "provider=claude", "id=skilltap@market"]);
    assert!(out.status.success(), "atelier app show plugin: {}", text(&out));
    assert_eq!(
        fences(&out),
        vec![serde_json::json!({"type": "control", "control": "plugin", "params": {"provider": "claude", "id": "skilltap@market", "account": "system"}})]
    );

    let out = run(&["app", "show", "no.such.control"]);
    assert!(!out.status.success(), "an unknown control was shown");
    assert!(text(&out).contains("atelier app find"), "the refusal does not point at app find: {}", text(&out));

    let out = run(&["app", "show", "mcp.server", "provider=claude"]);
    assert!(!out.status.success(), "a control missing a required param was shown");
    assert!(text(&out).contains("id"), "the refusal does not name the missing param: {}", text(&out));
}

#[test]
fn the_new_commands_are_in_the_command_list() {
    let out = run(&["commands", "--json"]);
    let listed: Value = serde_json::from_slice(&out.stdout).expect("the command list is JSON");
    let paths: Vec<&str> = listed.as_array().unwrap().iter().filter_map(|c| c["path"].as_str()).collect();
    for path in [
        "app controls", "app find", "app show",
        "mcp list", "mcp login", "mcp logout",
        "connector list", "connector show",
        "plugin list", "plugin find", "plugin show", "plugin enable", "plugin disable",
    ] {
        assert!(paths.contains(&path), "atelier {path} is not in the command list");
    }
}

#[test]
fn the_front_ends_control_list_is_the_programs() {
    let file = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/workbench/controls.generated.ts"),
    ).expect("src/workbench/controls.generated.ts exists");
    let start = file.find("= [").expect("the file exports a list") + 2;
    let end = file.rfind(']').expect("the list is closed") + 1;
    let generated: Value = serde_json::from_str(&file[start..end]).expect("the exported list is JSON");
    assert_eq!(generated, for_screens(), "regenerate with scripts/app-controls.mjs");
}

/// The screens fill in the providers that run, so their list has each
/// provider's page once and no provider's name.
#[test]
fn the_screens_list_names_no_provider() {
    let screens = for_screens();
    let ids: Vec<&str> = screens.as_array().unwrap().iter().filter_map(|c| c["id"].as_str()).collect();
    assert!(ids.contains(&"section.{provider}") && ids.contains(&"project-section.{provider}"), "{ids:?}");
    let all = controls();
    let providers: Vec<&str> = control(&all, "account")["params"][0]["values"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    for provider in &providers {
        assert!(!screens.to_string().contains(provider), "the screens' list names {provider}");
    }
    // The widget list has templates for provider pages. Commands and individual
    // settings live in the full capability inventory alongside the widgets.
    let mut expected: Vec<&str> = ids.into_iter().filter(|id| !id.contains("{provider}")).collect();
    let mut actual: Vec<&str> = all.iter().map(|c| c["id"].as_str().unwrap()).filter(|id| {
        !id.starts_with("command.") && !id.starts_with("setting.") &&
            !id.split_once("section.").is_some_and(|(_, section)| providers.contains(&section))
    }).collect();
    actual.sort_unstable();
    expected.sort_unstable();
    assert_eq!(actual, expected, "the widget controls must match by ID");
}

#[test]
fn every_control_matches_the_front_end_capability_inventory() {
    let file = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/workbench/capabilities.generated.json"),
    ).expect("src/workbench/capabilities.generated.json exists");
    let generated: Vec<Value> = serde_json::from_str(&file).expect("the capability inventory is JSON");
    let out = run(&["app", "controls", "--json"]);
    assert!(out.status.success(), "{}", text(&out));
    let actual: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert!(actual.iter().any(|v| v["id"] == "section.{provider}" && v["fields"].is_array()));
    let resolved = controls();
    for param in control(&resolved, "account")["params"][0]["values"].as_array().unwrap() {
        assert!(!file.contains(param.as_str().unwrap()), "portable inventory names {param}");
    }
    assert_eq!(generated.len(), actual.len(), "regenerate with scripts/app-controls.mjs");
    for (expected, live) in generated.iter().zip(&actual) {
        assert_eq!(expected, live, "regenerate {} with scripts/app-controls.mjs", live["id"]);
    }
}

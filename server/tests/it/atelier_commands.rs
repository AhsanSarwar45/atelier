//! Every `atelier` command is written down once, in the command list the
//! program prints with `atelier commands --json`. The chat's labels, each
//! command's `--help` and the agent guidance are all checked against that one list,
//! so a command cannot be added without the rest following it.
use serde_json::Value;
use std::{collections::BTreeSet, path::Path, process::{Command, Output}};

fn dead_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn run_in(cwd: &Path, data: &Path, args: &[&str]) -> Output {
    let mut program = Command::new(env!("CARGO_BIN_EXE_atelier"));
    for (name, _) in std::env::vars() {
        if name.starts_with("ATELIER_") || name.starts_with("BEADS_WEB_") {
            program.env_remove(name);
        }
    }
    program.args(args).current_dir(cwd)
        .env("ATELIER_DATA_DIR", data)
        .env("ATELIER_PORT", dead_port().to_string())
        .stdin(std::process::Stdio::null())
        .output().unwrap()
}

fn listed() -> Vec<Value> {
    let scratch = tempfile::tempdir().unwrap();
    let out = run_in(scratch.path(), &scratch.path().join("data"), &["commands", "--json"]);
    assert!(out.status.success(), "atelier commands --json: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice::<Value>(&out.stdout).expect("the command list is JSON")
        .as_array().expect("the command list is an array").clone()
}

fn paths(commands: &[Value]) -> BTreeSet<String> {
    commands.iter().map(|c| c["path"].as_str().expect("every command has a path").to_string()).collect()
}

/// Every command the program answers to, by its words after `atelier`.
const EXPECTED: &[&str] = &[
    "run", "init", "where", "tools", "--data-dir", "help", "version", "commands", "hook",
    "service status", "service install", "service uninstall",
    "remote status", "remote install",
    "sudo setup", "sudo disable", "sudo enroll-code", "sudo serve", "sudo approve", "sudo deny", "sudo revoke", "sudo undo",
    "sudo request", "sudo wait", "sudo status", "sudo list", "sudo extend", "sudo package", "sudo service", "sudo write", "sudo run", "sudo log",
    "tool present widget", "tool present image", "tool present compare", "tool present artifact",
    "tool screen-check capture", "tool screen-check check", "tool screen-check windows", "tool screen-check compare",
    "tool chrome up", "tool chrome env", "tool chrome status", "tool chrome down", "tool chrome mcp",
    "tool skills locations", "tool skills list", "tool skills read", "tool skills mcp",
    "tool memory locations", "tool memory list", "tool memory show", "tool memory add", "tool memory edit", "tool memory remove",
    "tool worker start", "tool worker send", "tool worker cancel", "tool worker list", "tool worker read", "tool worker stop", "tool worker close",
    "tool ledger topic create", "tool ledger topic list", "tool ledger attach", "tool ledger detach", "tool ledger add",
    "tool ledger list", "tool ledger search", "tool ledger contest", "tool ledger explain", "tool ledger finish",
    "tool ledger context", "tool ledger suggest", "tool ledger fields",
    "tool watcher presets", "tool watcher add", "tool watcher list", "tool watcher pause", "tool watcher resume",
    "tool watcher show", "tool watcher set",
    "tool watcher run", "tool watcher runs", "tool watcher remove", "tool watcher notes", "tool watcher dismiss",
    "tool watcher preset show", "tool watcher preset save", "tool watcher preset delete",
    "task types", "task types create", "task types edit", "task types disable", "task types enable", "task types undo",
    "task create", "task propose", "task start", "task check", "task block", "task unblock", "task amend",
    "task done", "task cancel", "task take", "task note", "task list", "task show",
    "grid list", "grid show", "grid next", "grid template list", "grid template set", "grid draft", "grid checks",
    "grid change", "grid order", "grid cases", "grid review", "grid discover", "grid prove", "grid verify",
    "grid na", "grid pass", "grid note", "grid reopen", "grid audit",
    "case",
    "workflow show", "workflow done", "workflow wait", "workflow block",
    "workflow list", "workflow save", "workflow delete", "workflow start", "workflow runs", "workflow stop",
    "chat list", "chat read", "chat rename", "chat reload", "chat move", "chat send", "chat who",
    "project list", "project show", "project set",
    "worktree list", "worktree delete",
    "library list", "library show", "library save", "library delete",
    "settings list", "settings get", "settings set",
    "app controls", "app find", "app show", "mcp list", "mcp login", "mcp logout",
    "connector list", "connector show",
    "plugin list", "plugin find", "plugin show", "plugin enable", "plugin disable",
    "sift videos", "sift show", "sift transcript", "sift rate", "sift save", "sift score",
    "sift topic list", "sift topic add", "sift topic edit", "sift topic delete",
    "sift settings show", "sift settings set",
];

#[test]
fn the_command_list_names_every_command_once() {
    let commands = listed();
    let named = paths(&commands);
    assert_eq!(named.len(), commands.len(), "a path is listed twice");
    let expected: BTreeSet<String> = EXPECTED.iter().map(|p| p.to_string()).collect();
    let missing: Vec<_> = expected.difference(&named).collect();
    let extra: Vec<_> = named.difference(&expected).collect();
    assert!(missing.is_empty() && extra.is_empty(), "missing {missing:?}, not expected {extra:?}");
    for command in &commands {
        let path = command["path"].as_str().unwrap();
        for field in ["summary", "example"] {
            assert!(command[field].as_str().is_some_and(|s| !s.trim().is_empty()), "{path} has no {field}");
        }
        assert!(command["example"].as_str().unwrap().starts_with(&format!("atelier {path}")), "{path}: the example runs the command itself");
        assert!(matches!(command["effect"].as_str(), Some("read" | "write" | "delete" | "run")), "{path}: effect is read, write, delete or run");
        assert!(matches!(command["audience"].as_str(), Some("agent" | "owner")), "{path}: audience is agent or owner");
    }
}

#[test]
fn chat_reload_requires_a_calling_chat_and_accepts_no_target() {
    let scratch = tempfile::tempdir().unwrap();
    let data = scratch.path().join("data");
    for (args, error) in [
        (&["chat", "reload"][..], "ATELIER_CHAT_SESSION_ID is not set"),
        (&["chat", "reload", "other-chat"], "usage: atelier chat reload"),
    ] {
        let out = run_in(scratch.path(), &data, args);
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && said.contains(error), "atelier {args:?}: {said}");
    }
}

#[test]
fn every_listed_command_prints_its_own_help_without_the_app() {
    let scratch = tempfile::tempdir().unwrap();
    let data = scratch.path().join("data");
    for command in listed() {
        let path = command["path"].as_str().unwrap();
        let mut args: Vec<&str> = path.split(' ').collect();
        args.push("--help");
        let out = run_in(scratch.path(), &data, &args);
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "atelier {path} --help failed: {}", String::from_utf8_lossy(&out.stderr));
        assert!(said.contains(command["summary"].as_str().unwrap()), "atelier {path} --help does not print its summary: {said}");
    }
    assert!(!data.exists(), "asking for help creates nothing");
}

#[test]
fn the_tool_prefix_reaches_the_same_commands() {
    let scratch = tempfile::tempdir().unwrap();
    for path in ["tool task show", "tool grid next", "tool workflow list", "tool chat list", "tool case"] {
        let mut args: Vec<&str> = path.split(' ').collect();
        args.push("--help");
        let out = run_in(scratch.path(), &scratch.path().join("data"), &args);
        assert!(out.status.success(), "atelier {path} --help: {}", String::from_utf8_lossy(&out.stderr));
    }
}

#[test]
fn a_command_that_is_not_listed_is_refused() {
    let scratch = tempfile::tempdir().unwrap();
    let data = scratch.path().join("data");
    for words in [
        &["task", "frobnicate"][..],
        &["tool", "memory", "frobnicate"],
        &["workflow", "frobnicate"],
        &["tool", "screen-check", "plan"],
        &["tool", "checks"],
        &["project", "mode"],
        &["task", "approve", "1"],
    ] {
        let out = run_in(scratch.path(), &data, words);
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "atelier {words:?} should be refused");
        assert!(said.contains("unknown command"), "atelier {words:?} names the refusal: {said}");
    }
}

#[test]
fn owner_decisions_have_no_command() {
    // `sudo approve` is the one exception: the root helper accepts it only
    // with an assertion signed by the user's passkey, which an agent cannot make.
    for path in paths(&listed()) {
        assert!(!path.contains("approve") || path == "sudo approve", "{path}: approving is the user's");
    }
}

#[test]
fn the_front_end_list_is_the_program_list() {
    let file = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/workbench/atelier-commands.generated.ts"),
    ).expect("src/workbench/atelier-commands.generated.ts exists");
    let start = file.find("ATELIER_COMMANDS = ").expect("it exports ATELIER_COMMANDS") + "ATELIER_COMMANDS = ".len();
    let end = file.rfind(" as const").expect("the list is `as const`");
    let generated: Value = serde_json::from_str(&file[start..end]).expect("the exported list is JSON");
    assert_eq!(generated, Value::Array(listed()), "regenerate with scripts/atelier-commands.mjs");
}

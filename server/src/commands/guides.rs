//! The group index, help and pinned skill references share the CLI registry.
use super::{usage_line, Spec, COMMANDS};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::io::{self, Write as _};
use std::sync::LazyLock;

#[derive(Default, Serialize)]
struct Group {
    name: &'static str,
    description: &'static str,
    guides: BTreeSet<&'static str>,
    count: usize,
}

fn description(name: &str, first: &Spec) -> &'static str {
    match name {
        "account" => "Sign-in, capacity and selection",
        "agent-file" => "Provider instruction files",
        "app" => "Find actions and show controls",
        "artifact" => "Chat artifacts and downloads",
        "attachment" => "File uploads, reuse and downloads",
        "capabilities" => "Permitted commands and tools",
        "case" => "Run a grid case",
        "chat" => "Conversations, settings and messages",
        "commands" => "Command and group index",
        "connector" => "Connected services and sign-in",
        "context" => "Chat, project and account context",
        "dashboard" => "Project activity and counts",
        "device" => "Windows, navigation and sync",
        "doctor" => "Diagnostics and recovery",
        "editor" => "Open files and diffs",
        "events" => "Watch for changes",
        "file" => "Project files and previews",
        "git" => "Branches, changes and commits",
        "grid" => "Coverage grids, audits and cases",
        "history" => "Changes and denials",
        "inbox" => "Waiting chats, errors and decisions",
        "library" => "Instructions, skills and styles",
        "marketplace" => "Plugin sources",
        "mcp" => "MCP servers and authentication",
        "memory" => "Process memory and usage",
        "mention" => "Resolve mentions",
        "notification" => "Delivery and subscriptions",
        "permissions" => "Chat and worker access",
        "plugin" => "Discovery, installation and settings",
        "presentation" => "Widgets, images and videos",
        "preset" => "Saved agent configurations",
        "process" => "Running processes",
        "project" => "Project registration and settings",
        "provider" => "Models, capabilities and defaults",
        "remote" => "Remote access and diagnostics",
        "review" => "Independent code reviews",
        "search" => "Chats, messages and files",
        "service" => "Startup service",
        "settings" => "Values, scopes and overrides",
        "sift" => "Videos, topics and scoring",
        "status" => "Current chat state",
        "storage" => "Disk usage, archives and cleanup",
        "subagent" => "Provider subagents",
        "sudo" => "Root access grants",
        "system" => "App health, paths and logs",
        "task" => "Plans, checks, evidence and progress",
        "terminal" => "Terminal sessions and output",
        "tool" => "Browser, ledger, memory, presenter and skills",
        "tool-call" => "Inspect tool calls and results",
        "undo" => "Reverse a recorded change",
        "update" => "App and provider updates",
        "usage" => "Limits, cost and consumption",
        "worker" => "Delegation, defaults and worker chats",
        "workflow" => "Stages, triggers and runs",
        "worktree" => "Git checkouts and recovery",
        _ => first.summary,
    }
}

fn group(spec: &Spec) -> &'static str {
    spec.path
        .split_once(' ')
        .map_or(spec.path, |(name, _)| name)
}

pub(super) fn print_groups(json: bool) -> io::Result<()> {
    let mut groups = BTreeMap::new();
    for spec in COMMANDS.iter() {
        let Some(guide) = spec.guide else { continue };
        let name = group(spec);
        let entry = groups.entry(name).or_insert_with(|| Group {
            name,
            description: description(name, spec),
            ..Group::default()
        });
        entry.guides.insert(guide);
        entry.count += 1;
    }
    let mut out = io::stdout().lock();
    if json {
        writeln!(
            out,
            "{}",
            serde_json::to_string(&groups.into_values().collect::<Vec<_>>())?
        )?;
    } else {
        for entry in groups.values() {
            let guides = entry.guides.iter().copied().collect::<Vec<_>>().join(", ");
            writeln!(
                out,
                "{:<15} {:<40} {}",
                entry.name, entry.description, guides
            )?;
        }
    }
    Ok(())
}

type References = BTreeMap<String, String>;

/// One page per command group, pinned with its skill. Never attach these
/// pages to instructions, whose bodies are included in every session.
static REFERENCES: LazyLock<BTreeMap<&str, References>> = LazyLock::new(|| {
    let mut guides = BTreeMap::new();
    for spec in COMMANDS.iter() {
        let Some(guide) = spec.guide else { continue };
        // `tool` covers unrelated areas. Keep each of its subgroups small.
        let name = match spec.path.strip_prefix("tool ") {
            Some(tail) => format!("tool {}", tail.split_whitespace().next().unwrap_or(tail)),
            None => group(spec).to_owned(),
        };
        let page = guides
            .entry(guide)
            .or_insert_with(References::new)
            .entry(name.clone())
            .or_insert_with(|| format!("# atelier {name}\n"));
        writeln!(page, "\n`{}`\n\n{}", usage_line(spec), spec.summary).unwrap();
        if !spec.args.is_empty() {
            writeln!(page, "\nExample\n\n```sh\n{}\n```", spec.example).unwrap();
        }
    }
    guides
});

pub(crate) fn attach(id: &str, content: &mut String, resources: &mut References) {
    let Some(pages) = REFERENCES.get(id) else {
        return;
    };
    content.push_str("\n\n## Command reference\n\nRead a page with `atelier_skill_read` or run the help command.\n");
    for (name, page) in pages {
        let path = format!("references/{}.md", name.replace(' ', "-"));
        write!(content, "\n- `{path}` — `atelier {name} --help`").unwrap();
        resources.insert(path, page.clone());
    }
}

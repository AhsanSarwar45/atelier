//! Command discovery, including actions that do not need an interactive widget.
use crate::commands::{self, Spec};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn terms(path: &str) -> &'static [&'static str] {
    match path {
        "worker switch" => &[
            "worker account",
            "worker provider",
            "worker",
            "switch account",
        ],
        "account recommend" => &[
            "review",
            "changes",
            "choose account",
            "account can review",
            "eligible",
        ],
        "doctor" => &[
            "why",
            "stopped",
            "blocked",
            "failure",
            "diagnose",
            "troubleshoot",
        ],
        "settings set" => &[
            "automatic",
            "task approval",
            "disable automatic",
            "enable automatic",
            "modify setting",
        ],
        "chat create" => &[
            "start a chat",
            "another worktree",
            "new conversation",
            "create chat",
        ],
        "account available" => &[
            "usage left",
            "accounts",
            "remaining quota",
            "limits",
            "capacity",
        ],
        "account list" => &["signed in", "signed in accounts", "profiles", "accounts"],
        "review available" => &["reviewer", "available", "independent reviewer"],
        "memory processes" => &["using", "ram", "memory", "consumption", "resident"],
        "chat restore" => &["archived chat", "restore", "unarchive"],
        "chat cancel" => &["queued message", "remove", "unsend", "cancel delivery"],
        "chat switch" => &[
            "middle",
            "turn",
            "switch provider",
            "change provider",
            "current account",
        ],
        "worker enable" => &["enable workers", "enable delegation", "orchestrator"],
        "worker defaults set" => &[
            "default worker",
            "worker model",
            "defaults",
            "worker settings",
        ],
        "undo" => &["undo", "last change", "revert", "roll back"],
        "capabilities" => &["tools", "agent", "use", "permitted", "permissions"],
        "settings describe" => &[
            "setting",
            "come from",
            "source",
            "scope",
            "origin",
            "inherited",
        ],
        "events watch" => &["finished", "when", "completion", "notify", "subscribe"],
        _ => &[],
    }
}

fn verify(c: &Spec) -> String {
    if c.effect == "read" && !commands::shows_a_control(c.path) {
        return commands::example(c);
    }
    let query = match c.path.split_whitespace().next().unwrap_or_default() {
        "chat" => "chat show ID",
        "worker" => "worker show ID",
        "account" => "account list",
        "provider" => "provider list",
        "settings" => "settings get NAME",
        "file" => "file list",
        "git" => "git status",
        "project" if c.path == "project set" => "project show",
        "project" => "project list",
        "workflow" => "workflow runs",
        "task" => "task list",
        "grid" => "grid list",
        "review" => "review status ID",
        "terminal" => "terminal list",
        "device" => "device list",
        "connector" | "mcp" => "connector list --provider PROVIDER",
        "plugin" => "plugin list --provider PROVIDER",
        "worktree" => "worktree list",
        "sift" => "sift status",
        "library" => "library list",
        "app" => "app controls",
        "permissions" => "permissions show self",
        "preset" => "preset list",
        _ => "context",
    };
    format!("atelier {query} --json")
}
fn describe(c: &Spec, action: &mut Value) {
    action["inputs"] = json!(c.args);
    action["outputs"] = commands::output(c);
    action["example"] = json!(commands::example(c));
    action["permissions"] = json!(commands::permissions(c.path));
    action["availability"] = json!("atelier capabilities --json");
    action["verify"] = json!(verify(c));
    action["recovery"] = json!(format!("atelier {} --help", c.path));
}

pub(super) fn extend(mut controls: Vec<Value>) -> Vec<Value> {
    let agent: Vec<_> = commands::COMMANDS
        .iter()
        .filter(|c| c.audience == "agent")
        .collect();
    for control in &mut controls {
        let id = control["id"].as_str().unwrap_or_default().to_owned();
        let query = match id.as_str() {
            "connector" => "connector list",
            "mcp.server" => "connector list --provider PROVIDER",
            "plugin" => "plugin list --provider PROVIDER",
            "account" => "account list",
            "setting" => "settings get GROUP",
            _ if id.starts_with("project-section.") => "project show PROJECT_ID",
            _ => "settings list",
        };
        control["read"] = json!(format!("atelier {query} --json"));
        let page = if control["can"] == "settings" {
            Some("PROVIDER")
        } else {
            id.strip_prefix("section.").filter(|id| {
                crate::provider_cli::all()
                    .iter()
                    .any(|p| p.about().id == *id)
            })
        };
        if let Some(provider) = page {
            control["fields"]=json!(["defaults","options","model","permissions","files"].map(|key|{
                json!({"key":key,"read":format!("atelier settings get provider.{key} --provider {provider} --account ID --json"),
                       "write":format!("atelier settings set provider.{key} VALUE --provider {provider} --account ID --json")})
            }));
        }
        for a in control["actions"].as_array_mut().unwrap() {
            if a["actor"] == "agent" {
                let cmd = a["command"]
                    .as_str()
                    .unwrap_or_default()
                    .trim_start_matches("atelier ");
                if let Some(c) = agent
                    .iter()
                    .filter(|c| cmd == c.path || cmd.starts_with(&format!("{} ", c.path)))
                    .max_by_key(|c| c.path.len())
                {
                    describe(c, a);
                }
            } else {
                a["reason"] = json!(match a["actor"].as_str() {
                    Some("confirm") => "Requires confirmation before disconnecting",
                    _ if a["id"] == "open" => "Interactive settings view",
                    _ => "Requires personal sign-in",
                });
                a["resume"] = json!(format!("atelier {query} --json"));
            }
        }
    }
    for c in agent {
        let mut action = json!({"id":c.path.replace(' ',"."),"label":c.summary,"actor":"agent","command":format!("atelier {}",c.path)});
        describe(c, &mut action);
        let link = match c.path.split(' ').next().unwrap_or_default() {
            "account" | "provider" => "/settings?section=accounts",
            "connector" => "/settings?section=connectors",
            "settings" | "plugin" | "mcp" => "/settings",
            "sift" => "/sift",
            "project" | "git" | "file" | "terminal" | "worktree" => "/project?id={project}",
            _ => "/",
        };
        controls.push(json!({"id":format!("command.{}",c.path.replace(' ',".")),"title":c.path,"summary":c.summary,
            "keywords":terms(c.path),"link":link,"read":action["verify"],"params":[],"example":{},"actions":[action]}));
    }
    let mut scopes = BTreeMap::<_, Vec<_>>::new();
    for line in include_str!("setting-fields.txt").lines() {
        let mut words = line.split_whitespace();
        let Some(scope) = words.next() else { continue };
        for key in words {
            scopes.entry(key).or_default().push(scope);
        }
    }
    for (key, scope) in scopes {
        let mut actions = vec![];
        for c in commands::COMMANDS
            .iter()
            .filter(|c| matches!(c.path, "settings get" | "settings set" | "settings reset"))
        {
            let mut a = json!({"id":c.path,"label":c.summary,"actor":"agent","command":format!("atelier {} {key}",c.path)});
            describe(c, &mut a);
            a["verify"] = json!(format!("atelier settings get {key} --json"));
            a["example"] = json!(format!(
                "atelier {} {key}{} --json",
                c.path,
                if c.path == "settings set" {
                    " VALUE"
                } else {
                    ""
                }
            ));
            actions.push(a);
        }
        controls.push(json!({"id":format!("setting.{key}"),"title":key,"summary":format!("Inspect or change {key}"),
            "link":"/settings","read":format!("atelier settings get {key} --json"),"keywords":[key],
            "params":[{"name":"scope","values":scope}],"example":{},"actions":actions}));
    }
    controls
}

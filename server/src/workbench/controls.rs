//! The app's controls, written down once.
//!
//! A control is one thing a person can see or change in the app: an MCP
//! server's sign-in, a plugin's switch, an account, a group of settings, or
//! a settings page. Each names the params that pick it out, the page in the
//! app that shows it, and its actions with who may take them: `agent` when a
//! chat's agent may do it itself on the command line, `user` when only the
//! person can (a sign-in), `confirm` when the user must agree first.
//!
//! An agent finds a control with `atelier app find` and hands it to the
//! person with `atelier app show`; the chat draws it as a `control` widget.
//! The widget names a control from this list and nothing else, so an agent
//! cannot draw a button of its own making. `src/workbench/controls.generated.ts`
//! is this list as the front end reads it (`scripts/app-controls.mjs`).

use serde_json::{json, Map, Value};

const PROVIDERS: &[&str] = &["claude", "codex"];

/// The settings groups an agent may read and change (`atelier settings`),
/// and the settings page that shows each.
pub const SETTING_GROUPS: &[(&str, &str)] = &[
    ("new-chat", "accounts"),
    ("search", "search"),
    ("memory", "memory"),
    ("update", "about"),
    ("commit-message", "git"),
    ("limits", "limits"),
];

/// Every settings page: its id, its name, what is on it, and words a
/// person might use for it.
const SECTIONS: &[(&str, &str, &str, &[&str])] = &[
    ("appearance", "Appearance", "theme and text size", &["theme", "dark mode", "light mode", "font", "text size", "colors", "appearance"]),
    ("notifications", "Notifications", "notifications and devices", &["notification", "notifications", "alerts", "push", "device", "sound"]),
    ("accounts", "Accounts", "provider accounts", &["account", "accounts", "profile", "provider sign in", "default account"]),
    ("library", "Agent guidance", "instructions, skills, commands and output styles", &["instructions", "skills", "commands", "output style", "guidance", "library", "agent memory"]),
    ("claude", "Claude Code", "Claude Code's defaults, MCP servers and plugins for each account", &["claude", "claude code", "mcp servers", "plugins", "hooks", "permissions"]),
    ("codex", "Codex", "Codex's defaults, MCP servers and plugins for each account", &["codex", "openai", "mcp servers", "plugins", "permissions"]),
    ("files", "Agent files", "each account's agent files", &["agent files", "claude md", "agents md", "files"]),
    ("search", "Search", "the agent that answers AI chat search", &["search", "ai search", "chat search"]),
    ("git", "Git", "the agent that writes commit messages", &["git", "commit message", "commit messages"]),
    ("task-types", "Tasks", "enabling tasks, and task types", &["tasks", "task types", "use tasks"]),
    ("limits", "Usage limits", "resuming chats after a usage limit", &["usage limit", "limits", "resume", "rate limit"]),
    ("memory", "Memory", "memory limit", &["memory", "memory limit", "ram"]),
    ("storage", "Storage", "disk use and cleanup", &["storage", "disk", "cleanup", "space"]),
    ("terminal", "Terminal", "terminal shell", &["terminal", "shell"]),
    ("remote", "Remote access", "access from other devices", &["remote", "remote access", "tailscale", "network", "phone"]),
    ("root-access", "Root access", "the passkeys that approve root access for a chat", &["root", "root access", "sudo", "passkey", "passkeys", "admin"]),
    ("dependencies", "Dependencies", "dependencies", &["dependencies", "tools", "install"]),
    ("tags", "Tags", "project tags", &["tags", "tag", "labels"]),
    ("about", "About", "version and updates", &["about", "version", "update", "updates", "upgrade"]),
];

const PROJECT_SECTIONS: &[(&str, &str, &str, &[&str])] = &[
    ("project", "Project", "the project's name and folder", &["project name", "project folder", "rename project"]),
    ("library", "Project agent guidance", "the project's instructions, skills and commands", &["project instructions", "project skills"]),
    ("chat-names", "Chat names", "chat naming template", &["chat names", "chat name template"]),
    ("task-types", "Project tasks", "enabling tasks in the project, and task types", &["project task types"]),
    ("workflows", "Workflows", "the project's workflows", &["workflow", "workflows", "triggers", "stages"]),
    ("claude", "Project Claude Code", "the project's Claude Code defaults, MCP servers and plugins", &["project mcp servers", "project plugins"]),
    ("codex", "Project Codex", "the project's Codex defaults, MCP servers and plugins", &["project codex"]),
    ("files", "Project agent files", "the project's agent files", &["project agent files"]),
];

fn action(id: &str, label: &str, actor: &str, command: &str) -> Value {
    json!({ "id": id, "label": label, "actor": actor, "command": command })
}

fn param(name: &str, values: Option<&[&str]>) -> Value {
    match values {
        Some(values) => json!({ "name": name, "values": values }),
        None => json!({ "name": name }),
    }
}

/// A param a widget may leave out. The account a control is about is one: a
/// widget drawn before it existed reads the default account.
fn optional_param(name: &str) -> Value {
    json!({ "name": name, "optional": true })
}

/// Every control, as `atelier app controls --json` prints it.
pub fn list() -> Vec<Value> {
    let groups: Vec<&str> = SETTING_GROUPS.iter().map(|(group, _)| *group).collect();
    let mut all = vec![
        json!({
            "id": "mcp.server",
            "title": "MCP server",
            "summary": "Sign in to an MCP server, sign out, or see whether it is signed in",
            "keywords": ["mcp", "mcp server", "sign in", "sign out", "login", "log in", "oauth", "connector", "authenticate", "auth", "not signed in"],
            "params": [param("provider", Some(PROVIDERS)), param("id", None), optional_param("account")],
            "link": "/settings?section={provider}&account={account}&tab=mcp&item={id}",
            "example": { "provider": "claude", "id": "linear", "account": "system" },
            "actions": [
                action("list", "List", "agent", "atelier mcp list --provider PROVIDER"),
                action("login", "Sign in", "user", "atelier mcp login ID --provider PROVIDER"),
                action("logout", "Sign out", "confirm", "atelier mcp logout ID --provider PROVIDER"),
            ],
        }),
        json!({
            "id": "plugin",
            "title": "Plugin",
            "summary": "Enable or disable a plugin",
            "keywords": ["plugin", "plugins", "enable", "disable", "enable", "disable", "extension"],
            "params": [param("provider", Some(PROVIDERS)), param("id", None), optional_param("account")],
            "link": "/settings?section={provider}&account={account}&tab=plugins&item={id}",
            "example": { "provider": "claude", "id": "skilltap@market", "account": "system" },
            "actions": [
                action("list", "List", "agent", "atelier plugin list --provider PROVIDER"),
                action("enable", "Enable", "agent", "atelier plugin enable ID --provider PROVIDER"),
                action("disable", "Disable", "agent", "atelier plugin disable ID --provider PROVIDER"),
            ],
        }),
        json!({
            "id": "account",
            "title": "Accounts",
            "summary": "Sign in to a provider account, add one or pick the default",
            "keywords": ["account", "accounts", "provider account", "sign in to claude", "sign in to codex", "signed out", "default account", "add account"],
            "params": [param("provider", Some(PROVIDERS))],
            "link": "/settings?section=accounts",
            "example": { "provider": "claude" },
            "actions": [action("signin", "Sign in", "user", "atelier app show account provider=PROVIDER")],
        }),
        json!({
            "id": "setting",
            "title": "Settings",
            "summary": "Read or change one group of the app's settings",
            "keywords": ["default model", "default provider", "new chat", "new chats", "auto approve", "permission mode", "workers", "ai search", "commit message", "memory limit", "updates", "usage limit", "resume after limit"],
            "params": [param("group", Some(&groups))],
            "link": "/settings?group={group}",
            "example": { "group": "new-chat" },
            "actions": [
                action("get", "Read", "agent", "atelier settings get GROUP"),
                action("set", "Change", "agent", "atelier settings set GROUP"),
            ],
        }),
    ];
    for (id, title, what, words) in SECTIONS {
        all.push(json!({
            "id": format!("section.{id}"),
            "title": title,
            "summary": format!("Settings for {what}"),
            "keywords": words,
            "params": [],
            "link": format!("/settings?section={id}"),
            "example": {},
            "actions": [action("open", "Open", "user", &format!("atelier app show section.{id}"))],
        }));
    }
    for (id, title, what, words) in PROJECT_SECTIONS {
        all.push(json!({
            "id": format!("project-section.{id}"),
            "title": title,
            "summary": format!("Settings for {what}"),
            "keywords": words,
            "params": [param("project", None)],
            "link": format!("/project?id={{project}}&settings={id}"),
            "example": { "project": "PROJECT_ID" },
            "actions": [action("open", "Open", "user", &format!("atelier app show project-section.{id} project=PROJECT_ID"))],
        }));
    }
    all
}

/// One control by id.
pub fn control(id: &str) -> Option<Value> {
    list().into_iter().find(|one| one["id"] == id)
}

const UNHEARD: &[&str] = &[
    "a", "an", "the", "to", "for", "of", "in", "on", "my", "how", "do", "i", "is", "it", "can", "where", "what", "with",
    "change", "set", "make", "want", "me", "please", "this", "that", "be", "from", "and", "or", "app", "atelier",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// The controls that answer `question`, best first; none when nothing matches.
pub fn find(question: &str) -> Vec<Value> {
    let asked = words(question);
    let said = format!(" {} ", asked.join(" "));
    let heard: Vec<&String> = asked.iter().filter(|w| !UNHEARD.contains(&w.as_str())).collect();
    let mut scored: Vec<(usize, usize, Value)> = list()
        .into_iter()
        .enumerate()
        .filter_map(|(at, one)| {
            let phrases: Vec<String> = one["keywords"].as_array().into_iter().flatten()
                .filter_map(Value::as_str).map(|k| words(k).join(" ")).collect();
            let named: Vec<String> = phrases.iter().flat_map(|p| words(p)).collect();
            let described = words(&format!("{} {}", one["title"].as_str().unwrap_or_default(), one["summary"].as_str().unwrap_or_default()));
            let mut score = 0;
            for phrase in &phrases {
                if said.contains(&format!(" {phrase} ")) {
                    score += 5;
                }
            }
            for word in &heard {
                if named.contains(word) {
                    score += 2;
                } else if described.contains(word) {
                    score += 1;
                }
            }
            (score > 0).then_some((score, at, one))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, one)| one).collect()
}

/// The control widget for `id` with `params`, checked against the list.
/// Every refusal names what is wrong, for the agent that asked.
pub fn widget(id: &str, params: &Map<String, Value>) -> Result<Value, String> {
    let one = control(id).ok_or_else(|| format!("{id} is not an app control: run `atelier app find` to find one"))?;
    let declared = one["params"].as_array().cloned().unwrap_or_default();
    for name in params.keys() {
        if !declared.iter().any(|p| p["name"] == name.as_str()) {
            return Err(format!("params.{name} is not a param of {id}"));
        }
    }
    for p in &declared {
        let name = p["name"].as_str().unwrap_or_default();
        let Some(value) = params.get(name) else {
            if p["optional"] == true {
                continue;
            }
            return Err(format!("params.{name} is required for {id}"));
        };
        let value = value.as_str().filter(|v| !v.trim().is_empty() && v.len() <= 200)
            .ok_or_else(|| format!("params.{name} is a string of 1 to 200 characters"))?;
        if let Some(values) = p["values"].as_array() {
            if !values.iter().any(|v| v == value) {
                let allowed: Vec<&str> = values.iter().filter_map(Value::as_str).collect();
                return Err(format!("params.{name} is one of {}", allowed.join(", ")));
            }
        }
    }
    let mut out = json!({ "type": "control", "control": id });
    if !params.is_empty() {
        out["params"] = Value::Object(params.clone());
    }
    Ok(out)
}

/// The page in the app that shows the control, with its params filled in.
pub fn link(id: &str, params: &Map<String, Value>) -> Option<String> {
    let one = control(id)?;
    let mut link = one["link"].as_str()?.to_string();
    for (name, value) in params {
        let value = value.as_str().unwrap_or_default();
        let encoded: String = value.bytes().map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        }).collect();
        link = link.replace(&format!("{{{name}}}"), &encoded);
    }
    // An optional param left out leaves its query part out, not a placeholder.
    Some(match link.split_once('?') {
        Some((path, query)) => {
            let kept: Vec<&str> = query.split('&').filter(|part| !part.contains('{')).collect();
            if kept.is_empty() { path.to_string() } else { format!("{path}?{}", kept.join("&")) }
        }
        None => link,
    })
}

/// The fence the chat draws, and a line naming the page, for a control.
pub fn handed_over(id: &str, params: &Map<String, Value>, why: &str) -> Result<String, String> {
    let shown = widget(id, params)?;
    let link = link(id, params).unwrap_or_default();
    Ok(format!(
        "{why}\nSettings: {link}\n```atelier-widget\n{}\n```\n",
        serde_json::to_string(&shown).unwrap_or_default()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> Map<String, Value> {
        pairs.iter().map(|(name, value)| (name.to_string(), json!(value))).collect()
    }

    #[test]
    fn an_mcp_server_control_names_the_account_it_is_about() {
        let given = params(&[("provider", "claude"), ("id", "plugin:skilltap:skilltap"), ("account", "tapforce")]);
        let shown = widget("mcp.server", &given).unwrap();
        assert_eq!(shown["params"]["account"], "tapforce");
        assert_eq!(
            link("mcp.server", &given).unwrap(),
            "/settings?section=claude&account=tapforce&tab=mcp&item=plugin%3Askilltap%3Askilltap"
        );
    }

    #[test]
    fn a_control_without_its_account_still_draws_and_links_to_the_default_one() {
        let given = params(&[("provider", "claude"), ("id", "linear")]);
        assert!(widget("mcp.server", &given).is_ok());
        assert_eq!(link("mcp.server", &given).unwrap(), "/settings?section=claude&tab=mcp&item=linear");
        // A required param is still required.
        assert!(widget("mcp.server", &params(&[("provider", "claude")])).is_err());
    }
}

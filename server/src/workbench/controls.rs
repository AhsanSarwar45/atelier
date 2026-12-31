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
//! is this list as the screens read it ([`for_screens`]).

use serde_json::{json, Map, Value};

use crate::provider_cli::{self, describe, files::INSTRUCTIONS, CliAdapter};

/// The providers that can do what a control needs, by the name `providers.list`
/// has for it.
fn able(what: &str) -> impl Iterator<Item = &'static dyn CliAdapter> + '_ {
    provider_cli::all().iter().copied().filter(move |cli| describe::can(*cli)[what] == true)
}

fn ids(what: &str) -> Vec<&'static str> {
    able(what).map(|cli| cli.about().id).collect()
}

/// The ids `provider` takes for connectors: every provider's agents get them.
pub fn with_connectors() -> Vec<&'static str> {
    provider_cli::all().iter().map(|cli| cli.about().id).collect()
}

/// The ids `provider` takes for plugins.
pub fn with_plugins() -> Vec<&'static str> {
    ids("plugins")
}

/// The settings groups an agent may read and change (`atelier settings`).
/// Where each is on the settings screens is `GROUP_PLACE` in settings-map.ts.
pub const SETTING_GROUPS: &[&str] = &["new-chat", "search", "memory", "update", "commit-message", "limits"];

/// A place in the settings: its id, its name, what is on it, words a person
/// might use for it, and its address after `section=` (or `settings=` in a
/// project). An id stays when its place moves, because chats hold it.
type Place = (&'static str, &'static str, &'static str, &'static [&'static str], &'static str);

/// Every place in the settings but the providers' pages ([`Providers`]). Each
/// page of settings-map.ts has at least one.
const SECTIONS: &[Place] = &[
    ("appearance", "Appearance", "theme and text size", &["theme", "dark mode", "light mode", "font", "text size", "colors", "appearance"], "general&find=Theme"),
    ("terminal", "Terminal", "terminal shell", &["terminal", "shell"], "general&find=Terminal"),
    ("tags", "Project tags", "project tags", &["tags", "tag", "labels"], "general&find=Project%20tags"),
    ("notifications", "Notifications", "notifications and devices", &["notification", "notifications", "alerts", "push", "device", "sound"], "notifications"),
    ("android-app", "Android app", "installing Atelier on an Android phone", &["android", "android app", "phone app", "mobile app", "apk", "install app", "switch server"], "android-app"),
    ("accounts", "Accounts", "provider accounts", &["account", "accounts", "profile", "provider sign in", "default account"], "accounts"),
    ("default-agents", "Default agents", "the agents of new chats, workers, chat search and commit messages", &["default agent", "default agents", "new chats", "workers", "default model"], "default-agents"),
    ("search", "Chat search", "the agent that answers AI chat search", &["search", "ai search", "chat search"], "default-agents&find=Chat%20search"),
    ("git", "Commit messages", "the agent that writes commit messages", &["git", "commit message", "commit messages"], "default-agents&find=Commit%20messages"),
    ("connectors", "Connectors", "the services and MCP servers the agents of every account can use", &["connector", "connectors", "connect", "integration", "integrations", "slack", "notion", "github", "google", "gmail", "add an mcp server", "import mcp servers"], "connectors"),
    ("library", "Agent guidance", "instructions, skills, commands and output styles", &["instructions", "skills", "commands", "output style", "guidance", "library", "agent memory"], "library"),
    (AGENT_FILES, "Agent files", "each account's agent files", &["agent files", "files"], "library&tab=files"),
    ("task-types", "Tasks", "enabling tasks, and task types", &["tasks", "task types", "use tasks"], "task-types"),
    ("watchers", "Watchers", "watcher presets", &["watcher", "watchers", "watcher preset", "judge"], "watchers"),
    ("sift", "Sift", "Sift, its accounts, agents and points", &["sift", "videos", "youtube", "bilibili", "rutube", "scoring"], "sift"),
    ("limits", "Usage limits", "resuming chats after a usage limit", &["usage limit", "limits", "resume", "rate limit"], "limits"),
    ("storage", "Storage", "disk use and cleanup", &["storage", "disk", "cleanup", "space"], "storage"),
    ("memory", "Memory limit", "memory limit", &["memory", "memory limit", "ram"], "storage&tab=memory"),
    ("remote", "Remote access", "access from other devices", &["remote", "remote access", "tailscale", "network", "phone"], "access&tab=remote"),
    ("root-access", "Root access", "the passkeys that approve root access for a chat", &["root", "root access", "sudo", "passkey", "passkeys", "admin"], "access&tab=root"),
    ("about", "Updates", "version and updates", &["about", "version", "update", "updates", "upgrade"], "updates&find=Latest%20release"),
    ("dependencies", "Provider CLIs", "provider CLIs and other tools", &["dependencies", "tools", "install", "provider cli", "cli path"], "updates&find=Provider%20CLIs"),
];

const PROJECT_SECTIONS: &[Place] = &[
    ("project", "Project", "the project's name and folder", &["project name", "project folder", "rename project"], "project"),
    ("chat-names", "Chat names", "chat naming template", &["chat names", "chat name template"], "project&find=Chat%20names"),
    ("connectors", "Project connectors", "the connectors agents can use in the project", &["project connectors", "project mcp servers"], "connectors"),
    ("library", "Project agent guidance", "the project's instructions, skills and commands", &["project instructions", "project skills"], "library"),
    (AGENT_FILES, "Project agent files", "the project's agent files", &["project agent files"], "library&ptab=files"),
    ("task-types", "Project tasks", "enabling tasks in the project, and task types", &["project task types"], "task-types"),
    ("watchers", "Project watchers", "the project's watcher presets", &["project watchers", "project watcher preset"], "watchers"),
    ("workflows", "Workflows", "the project's workflows", &["workflow", "workflows", "triggers", "stages"], "workflows"),
    ("topics", "Topics", "the project's topics and their ledgers", &["topic", "topics", "ledger", "ledgers"], "topics"),
];

/// The place the providers' own pages come after.
const AGENT_FILES: &str = "files";

/// One settings page as a control names it.
#[derive(Clone)]
struct Section {
    id: &'static str,
    title: String,
    what: String,
    words: Vec<String>,
    /// Its address, from the page's id on.
    at: String,
}

/// What a list of controls says of the providers.
struct Providers {
    /// Their own settings pages, and those of a project.
    pages: Vec<Section>,
    project_pages: Vec<Section>,
    /// The param that takes one of those that can do something, and an example.
    param: fn(&str) -> (Value, Value),
}

/// `fixed` with the providers' own pages in their place.
fn with_providers(fixed: &[Place], own: &[Section]) -> Vec<Section> {
    let mut all = Vec::new();
    for (id, title, what, words, at) in fixed {
        all.push(Section {
            id,
            title: (*title).into(),
            what: (*what).into(),
            words: words.iter().map(|word| word.to_string()).collect(),
            at: (*at).into(),
        });
        if *id == AGENT_FILES {
            all.extend(own.iter().cloned());
        }
    }
    all
}

/// What a provider's page changes: settings, or the parts of them that have a
/// place of their own on it.
fn on_the_page(cli: &dyn CliAdapter, of_project: bool) -> Vec<&'static str> {
    let parts: Vec<&str> = [
        (cli.defaults().yes().is_some(), "defaults"),
        // Those of a project are on one page for every provider.
        (!of_project, "connectors"),
        (cli.plugins().yes().is_some(), "plugins"),
    ]
    .into_iter()
    .filter_map(|(there, what)| there.then_some(what))
    .collect();
    if parts.is_empty() { vec!["settings"] } else { parts }
}

fn action(id: &str, label: &str, actor: &str, command: &str) -> Value {
    json!({ "id": id, "label": label, "actor": actor, "command": command })
}

/// A provider's settings page.
fn page(cli: &dyn CliAdapter) -> Section {
    let about = cli.about();
    let mut words: Vec<String> = [about.id, about.name, about.cli_name].iter().chain(about.aliases).map(|word| word.to_lowercase()).collect();
    words.dedup();
    words.extend(on_the_page(cli, false).iter().map(|what| what.to_string()));
    words.extend(["hooks", "permissions"].map(str::to_string));
    page_named(about.id, about.name, &joined(&on_the_page(cli, false)), words)
}

fn page_named(id: &'static str, page: &str, parts: &str, words: Vec<String>) -> Section {
    Section { id, title: page.into(), what: format!("{page}'s {parts} for each account"), words, at: id.into() }
}

/// A provider's page in the settings of a project.
fn project_page(cli: &dyn CliAdapter) -> Section {
    let about = cli.about();
    let mut words = vec![format!("project {}", about.name.to_lowercase())];
    words.extend(on_the_page(cli, true).iter().map(|what| format!("project {what}")));
    project_page_named(about.id, about.name, &joined(&on_the_page(cli, true)), words)
}

fn project_page_named(id: &'static str, page: &str, parts: &str, words: Vec<String>) -> Section {
    Section { id, title: format!("Project {page}"), what: format!("the project's {page} {parts}"), words, at: id.into() }
}

fn sections(own: &[Section]) -> Vec<Section> {
    let mut all = with_providers(SECTIONS, own);
    for page in all.iter_mut().filter(|page| page.id == AGENT_FILES) {
        for name in provider_cli::all().iter().filter_map(|cli| cli.agent_files().yes()).flat_map(|files| files.places()).filter(|place| place.category == INSTRUCTIONS).filter_map(|place| place.create) {
            let word = name.to_lowercase().replace('.', " ");
            if !page.words.contains(&word) {
                page.words.push(word);
            }
        }
    }
    all
}

/// `a, b and c`.
fn joined(words: &[&str]) -> String {
    match words {
        [] => String::new(),
        [one] => (*one).to_string(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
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

#[path = "capabilities.rs"]
mod capabilities;

/// The portable capability list uses the same provider templates as the UI.
pub fn inventory() -> Vec<Value> {
    capabilities::extend(for_screens())
}

/// Resolve provider-specific pages and choices from the registered adapters.
pub fn list() -> Vec<Value> {
    let pages = |ability: &str, of: fn(&dyn CliAdapter) -> Section| able(ability).map(of).collect();
    capabilities::extend(controls(&Providers {
        pages: pages("settings", page),
        project_pages: pages("projectSettings", project_page),
        param: |what| {
            let ids = ids(what);
            (param("provider", Some(&ids)), json!(ids.first()))
        },
    }))
}

/// Every control as the screens are built with it, which names no provider: a
/// page that each provider has is there once, with `{provider}` for its id,
/// `{page}` for its name and `{parts}` for what it changes. `can`, on such a
/// page and on a param that takes a provider, is what that provider must be
/// able to do, by its name in `providers.list`. The screens know the providers
/// that run, and fill them in (`src/workbench/controls/app-controls.ts`).
pub fn for_screens() -> Vec<Value> {
    let mut all = controls(&Providers {
        pages: vec![page_named("{provider}", "{page}", "{parts}", Vec::new())],
        project_pages: vec![project_page_named("{provider}", "{page}", "{parts}", Vec::new())],
        param: |what| (json!({ "name": "provider", "can": what }), json!("{provider}")),
    });
    for one in all.iter_mut().filter_map(Value::as_object_mut) {
        // The words `atelier app find` searches.
        one.remove("keywords");
        let can = match one["id"].as_str() {
            Some("section.{provider}") => "settings",
            Some("project-section.{provider}") => "projectSettings",
            _ => continue,
        };
        one.insert("can".into(), can.into());
    }
    all
}

fn controls(providers: &Providers) -> Vec<Value> {
    let [(mcp, with_mcp), (plugins, with_plugins), (accounts, with_accounts)] = ["mcp", "plugins", "accounts"].map(providers.param);
    let mut account_words: Vec<String> = ["account", "accounts", "provider account", "signed out", "default account", "add account"].map(str::to_string).into();
    account_words.extend(able("accounts").map(|cli| format!("sign in to {}", cli.about().name.to_lowercase())));
    let mut all = vec![
        json!({
            "id": "connector",
            "title": "Connector",
            "summary": "Connect a service or an MCP server, sign in to it again, sign out, or turn it on for this account and project",
            "keywords": ["connector", "connect", "sign in to connector", "sign out of connector", "sign-in expired", "reconnect"],
            "params": [param("id", None)],
            "link": "/settings?section=connectors&connector={id}",
            "example": { "id": "chrome" },
            "actions": [
                action("list", "List", "agent", "atelier connector list"),
                action("login", "Connect or sign in", "user", "atelier connector show NAME"),
                action("logout", "Sign out", "confirm", "atelier mcp logout ID"),
            ],
        }),
        json!({
            "id": "mcp.server",
            "title": "MCP server",
            "summary": "Sign in to an MCP server that only one account has, sign out, or see whether it is signed in",
            "keywords": ["mcp", "mcp server", "sign in", "sign out", "login", "log in", "oauth", "authenticate", "auth", "not signed in"],
            "params": [mcp, param("id", None), optional_param("account")],
            "link": "/settings?section={provider}&account={account}&tab=connectors&item={id}",
            "example": { "provider": with_mcp, "id": "linear", "account": "system" },
            "actions": [
                action("list", "List", "agent", "atelier connector list --provider PROVIDER"),
                action("login", "Sign in", "user", "atelier mcp login ID --provider PROVIDER"),
                action("logout", "Sign out", "confirm", "atelier mcp logout ID --provider PROVIDER"),
            ],
        }),
        json!({
            "id": "mcp.project-server",
            "title": "Project MCP server",
            "summary": "Sign in to an MCP server that one project has, sign out, or enable or disable it",
            "keywords": ["repository mcp server", "project mcp server", "mcp.json"],
            "params": [mcp, param("project", None), param("id", None), optional_param("account")],
            "link": "/project?id={project}&settings=connectors&pitem={provider}/{id}+{account}",
            "example": { "provider": with_mcp, "project": "PROJECT_ID", "id": "linear", "account": "system" },
            "actions": [
                action("list", "List", "agent", "atelier connector list --provider PROVIDER"),
                action("login", "Sign in", "user", "atelier mcp login ID --provider PROVIDER"),
                action("logout", "Sign out", "confirm", "atelier mcp logout ID --provider PROVIDER"),
            ],
        }),
        json!({
            "id": "plugin",
            "title": "Plugin",
            "summary": "Install a plugin, or enable or disable it",
            "keywords": ["plugin", "plugins", "install plugin", "enable", "disable", "extension"],
            "params": [plugins, param("id", None), optional_param("account")],
            "link": "/settings?section={provider}&account={account}&tab=plugins&item={id}",
            "example": { "provider": with_plugins, "id": "skilltap@market", "account": "system" },
            "actions": [
                action("list", "List", "agent", "atelier plugin list --provider PROVIDER"),
                action("find", "Search", "agent", "atelier plugin find WORDS --provider PROVIDER"),
                action("install", "Install", "user", "atelier plugin show ID --provider PROVIDER"),
                action("enable", "Enable", "agent", "atelier plugin enable ID --provider PROVIDER"),
                action("disable", "Disable", "agent", "atelier plugin disable ID --provider PROVIDER"),
            ],
        }),
        json!({
            "id": "account",
            "title": "Accounts",
            "summary": "Sign in to a provider account, add one or pick the default",
            "keywords": account_words,
            "params": [accounts],
            "link": "/settings?section=accounts",
            "example": { "provider": with_accounts },
            "actions": [action("signin", "Sign in", "user", "atelier app show account provider=PROVIDER")],
        }),
        json!({
            "id": "setting",
            "title": "Settings",
            "summary": "Read or change one group of the app's settings",
            "keywords": ["default model", "default provider", "new chat", "new chats", "auto approve", "permission mode", "workers", "ai search", "commit message", "memory limit", "updates", "usage limit", "resume after limit"],
            "params": [param("group", Some(SETTING_GROUPS))],
            "link": "/settings?group={group}",
            "example": { "group": "new-chat" },
            "actions": [
                action("get", "Read", "agent", "atelier settings get GROUP"),
                action("set", "Change", "agent", "atelier settings set GROUP"),
            ],
        }),
    ];
    for Section { id, title, what, words, at } in sections(&providers.pages) {
        all.push(json!({
            "id": format!("section.{id}"),
            "title": title,
            "summary": format!("Settings for {what}"),
            "keywords": words,
            "params": [],
            "link": format!("/settings?section={at}"),
            "example": {},
            "actions": [action("open", "Open", "user", &format!("atelier app show section.{id}"))],
        }));
    }
    for Section { id, title, what, words, at } in with_providers(PROJECT_SECTIONS, &providers.project_pages) {
        all.push(json!({
            "id": format!("project-section.{id}"),
            "title": title,
            "summary": format!("Settings for {what}"),
            "keywords": words,
            "params": [param("project", None)],
            "link": format!("/project?id={{project}}&settings={at}"),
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
    // After a `+` it is only the end of one. A filled-in value has neither sign.
    while let Some(at) = link.find("+{") {
        let end = link[at..].find('}').map_or(link.len(), |close| at + close + 1);
        link.replace_range(at..end, "");
    }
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
            "/settings?section=claude&account=tapforce&tab=connectors&item=plugin%3Askilltap%3Askilltap"
        );
    }

    #[test]
    fn a_control_without_its_account_still_draws_and_links_to_the_default_one() {
        let given = params(&[("provider", "claude"), ("id", "linear")]);
        assert!(widget("mcp.server", &given).is_ok());
        assert_eq!(link("mcp.server", &given).unwrap(), "/settings?section=claude&tab=connectors&item=linear");
        let given = params(&[("provider", "claude"), ("project", "p1"), ("id", "linear")]);
        assert_eq!(link("mcp.project-server", &given).unwrap(), "/project?id=p1&settings=connectors&pitem=claude/linear");
        // A required param is still required.
        assert!(widget("mcp.server", &params(&[("provider", "claude")])).is_err());
    }
}

//! The commands an agent uses to see its connectors, MCP servers and plugins,
//! and to show the user the one it needs: the chat draws the control, the user
//! connects, signs in or turns it on there, and Atelier tells the chat when it
//! is ready (`crate::connectors::waiting`).

use serde_json::{json, Map, Value};

use crate::connectors::agent;

use super::app_cli::{account, command, flag, input, positional, provider, this_project};
use super::{controls, memory::CHAT_ENV};

type Params = Map<String, Value>;

const VALUED: [&str; 5] = ["--provider", "--account", "--project", "--input", "--data"];
/// Plugins `atelier plugin find` prints at a time.
const FOUND: usize = 15;

fn object(value: Value) -> Params {
    value.as_object().cloned().unwrap_or_default()
}

fn this_chat() -> Option<String> {
    std::env::var(CHAT_ENV).ok().filter(|chat| !chat.is_empty())
}

/// What a command is about: the chat it runs in, or the account it names.
async fn place(rest: &[String]) -> Result<Params, String> {
    let named = ["--provider", "--account", "--project"].iter().any(|name| flag(rest, name).is_some());
    if let (false, Some(chat)) = (named, this_chat()) {
        return Ok(object(json!({"sessionId": chat})));
    }
    let mut at = account_of(rest).await?;
    at.insert("projectId".into(), project_of(rest).await.unwrap_or(Value::Null));
    Ok(at)
}

async fn account_of(rest: &[String]) -> Result<Params, String> {
    let cli = provider(rest).await?;
    Ok(object(json!({"provider": cli.about().id, "profileId": account(rest, cli).await?})))
}

/// The project a command names, or the one it runs in.
async fn project_of(rest: &[String]) -> Result<Value, String> {
    match flag(rest, "--project") {
        Some(id) => Ok(json!(id)),
        None => Ok(this_project().await?.0["id"].clone()),
    }
}

async fn ask(kind: &str, mut about: Params, name: &str, value: &str) -> Result<Value, String> {
    about.insert("type".into(), json!(kind));
    about.insert(name.into(), json!(value));
    command(Value::Object(about)).await
}

/// The command that shows a control of these, for one an agent knows by name.
pub(super) fn showing(control: &str) -> Option<&'static str> {
    match control {
        "connector" | "mcp.server" => Some("atelier connector show NAME"),
        "plugin" => Some("atelier plugin show ID"),
        _ => None,
    }
}

const NOT_READY: &str = "It is not ready yet: the user is shown it in the chat now. If you need it, end your turn: Atelier tells you here when it is ready.";

/// What the chat has already of what the user is shown.
fn said(here: &[Value]) -> String {
    let named = |one: &Value| format!("{} is in this chat already: you have its tools as `{}`.", one["title"].as_str().unwrap_or_default(), one["name"].as_str().unwrap_or_default());
    match here {
        [] => NOT_READY.into(),
        here => format!("{} Shown in the chat. If you need another one, end your turn: Atelier tells you here when it is ready.", here.iter().map(named).collect::<Vec<_>>().join(" ")),
    }
}

/// Show the user a control. A chat that lacks what it gives waits for it.
pub(super) async fn hand_over(control: &str, params: &Params) -> Result<String, String> {
    controls::widget(control, params)?;
    let plugin = if control == "plugin" { Some(plugin_state(params).await) } else { None };
    let told = match (showing(control), this_chat()) {
        (Some(_), Some(_)) if plugin == Some(PluginState::On) => "This plugin is on already. Shown in the chat.".into(),
        (Some(_), Some(chat)) => {
            let wait = json!({"type": "connectors.wait", "sessionId": chat, "control": control, "params": params});
            match command(wait).await {
                Ok(answer) => {
                    let said = said(answer["here"].as_array().map_or(&[], Vec::as_slice));
                    match plugin {
                        Some(PluginState::Off) => format!("This plugin is installed, but off. {said}"),
                        Some(PluginState::NotInstalled) => format!("This plugin is not installed. {said}"),
                        _ => said,
                    }
                }
                Err(_) => "Shown in the chat.".to_string(),
            }
        }
        _ => "Shown in the chat.".into(),
    };
    controls::handed_over(control, params, &told)
}

/// `atelier app show`: show a control by its own name. A connector or an MCP
/// server is looked up first, as the user would be shown an empty control.
pub(super) async fn show_control(control: &str, params: &Params) -> Result<String, String> {
    controls::widget(control, params)?;
    let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
    let found = match control {
        "connector" => ask("connectors.find", place(&[]).await?, "name", id).await?,
        "mcp.server" if !has_server(params).await => {
            let at = json!({"provider": params["provider"], "profileId": params.get("account")});
            ask("connectors.find", object(at), "name", id).await?
        }
        _ => return hand_over(control, params).await,
    };
    hand_over(found["control"].as_str().unwrap_or_default(), &object(found["params"].clone())).await
}

/// Whether the account has this MCP server. One whose list cannot be read is
/// taken to have it.
async fn has_server(params: &Params) -> bool {
    let listed = command(Value::Object(of_account("mcp.list", params))).await;
    listed.map_or(true, |listed| listed["servers"].as_array().into_iter().flatten().any(|server| server["id"] == params["id"]))
}

// ── connectors and MCP servers ──────────────────────────────────────────

/// `atelier connector …`. Taking a connector away is a command's to do. What
/// gives one, signs in or runs a program is the user's: those show the control.
pub async fn connector(rest: &[String]) -> Result<i32, String> {
    let Some((action, rest)) = rest.split_first() else { return Err(crate::commands::area_help("connector")) };
    if action == "list" {
        return list(rest).await;
    }
    // The command of a server has flags of its own, except for this one.
    let said = rest.strip_suffix(&["--json".to_string()][..]).unwrap_or(rest);
    let words = positional(said, &VALUED);
    let usage = || crate::commands::matched(&["connector".to_string(), action.clone()]).map_or_else(|| crate::commands::area_help("connector"), crate::commands::help_for);
    let Some(name) = words.first() else { return Err(usage()) };
    let shown = match action.as_str() {
        "show" => show(&said.join(" ")).await?,
        "login" | "reconnect" | "enable" => show(&words.join(" ")).await?,
        "add" => add(name, said).await?,
        "import" => import(said, &words.join(" ")).await?,
        "logout" | "remove" => {
            let what = if action == "logout" { "Signing out" } else { "Disconnecting" };
            let found = ask("connectors.find", place(said).await?, "name", &words.join(" ")).await?;
            let why = format!("{what} is the user's to do. It is shown in the chat.");
            controls::handed_over(found["control"].as_str().unwrap_or_default(), &object(found["params"].clone()), &why)?
        }
        "tools" => {
            let detail = ask("connectors.detail", Params::new(), "id", &connected(said, &words).await?.0).await?;
            serde_json::to_string_pretty(&detail["tools"]).unwrap_or_default() + "\n"
        }
        "cancel" => {
            // A service is not a connector yet while it is signed in to first.
            let found = found(said, &words).await?;
            // The connector these words name, then the service, which can be
            // signed in to for another account.
            let named = found["connectors"].as_array().filter(|named| named.len() == 1).map(|named| (&named[0]["id"], &named[0]["title"]));
            let mut tried = Vec::new();
            let mut said = None;
            for (id, title) in named.into_iter().chain([(&found["params"]["id"], &found["title"])]) {
                let (id, title) = (id.as_str().unwrap_or_default(), title.as_str().unwrap_or_default());
                if said.is_none() && !tried.contains(&id) {
                    let answer = ask("connectors.sign-in.cancel", Params::new(), "id", id).await?;
                    said = (answer["cancelled"] == true).then(|| format!("The sign-in of {title} is cancelled.\n"));
                    tried.push(id);
                }
            }
            said.unwrap_or_else(|| format!("{} has no sign-in to cancel.\n", found["title"].as_str().unwrap_or_default()))
        }
        "configure" => configure(connected(said, &words).await?, &given(said)?).await?,
        "disable" => disable(connected(said, &words).await?, said).await?,
        _ => return Err(crate::commands::area_help("connector")),
    };
    print!("{shown}");
    Ok(0)
}

async fn show(said: &str) -> Result<String, String> {
    let found = ask("connectors.find", place(&[]).await?, "name", said).await?;
    hand_over(found["control"].as_str().unwrap_or_default(), &object(found["params"].clone())).await
}

/// Show the user a server to connect, from the entry a configuration file has.
async fn add(name: &str, rest: &[String]) -> Result<String, String> {
    show(&json!({name: given(rest)?}).to_string()).await
}

/// Make a connector of a provider's own server. The user then gives it to the
/// accounts it is for, and signs in.
async fn import(rest: &[String], said: &str) -> Result<String, String> {
    let account = account_of(rest).await?;
    let list = |kind: &str| command(json!({"type": kind}));
    let listed = list("connectors.import.list").await?;
    let rows = listed["rows"].as_array().map_or(&[][..], Vec::as_slice);
    let row = importable(rows, &account, said)?;
    let ids = |listed: &Value| -> Vec<String> {
        listed["connectors"].as_array().into_iter().flatten().filter_map(|one| one["id"].as_str().map(str::to_string)).collect()
    };
    let before = ids(&list("connectors.list").await?);
    let after = ids(&command(json!({"type": "connectors.import", "keys": [row["key"]]})).await?);
    let Some(id) = after.into_iter().find(|id| !before.contains(id)) else { return Err(format!("{said} was not imported.")) };
    hand_over("connector", &object(json!({"id": id}))).await
}

/// The server these words name, on this account before any other.
fn importable<'r>(rows: &'r [Value], account: &Params, said: &str) -> Result<&'r Value, String> {
    let is = |name: &Value| name.as_str().is_some_and(|name| name.eq_ignore_ascii_case(said));
    let copies = |row: &'r Value| row["copies"].as_array().into_iter().flatten();
    let named: Vec<&Value> = rows.iter().filter(|row| is(&row["name"]) || copies(row).any(|copy| is(&copy["id"]))).collect();
    let here = |row: &&&'r Value| copies(row).any(|copy| copy["provider"] == account["provider"] && copy["profileId"] == account["profileId"]);
    match (named.iter().find(here), &named[..]) {
        (Some(row), _) | (None, [row]) => Ok(row),
        (None, []) => Err(format!("No account has a server {said} to import. `atelier connector list` lists the connectors and MCP servers of this chat.")),
        (None, rows) => {
            let places: Vec<&str> = rows.iter().flat_map(|row| copies(row)).filter_map(|copy| copy["name"].as_str()).collect();
            Err(format!("Several accounts have {said}: {}. Name one with --provider and --account.", places.join(", ")))
        }
    }
}

/// The JSON a command is given: `--data JSON`, else a file or standard input.
fn given(rest: &[String]) -> Result<Value, String> {
    match flag(rest, "--data") {
        Some(text) => serde_json::from_str(text).map_err(|error| format!("--data is not valid JSON: {error}")),
        None => input(rest),
    }
}

/// What these words mean, when it is a connector or can be one.
async fn found(rest: &[String], words: &[String]) -> Result<Value, String> {
    let found = ask("connectors.find", place(rest).await?, "name", &words.join(" ")).await?;
    if found["control"] != "connector" {
        let title = found["title"].as_str().unwrap_or_default();
        return Err(format!("{title} is a server of the account's or the repository's own, not a connector. See `atelier mcp --help`."));
    }
    Ok(found)
}

/// The id and the title of the one connector these words mean.
async fn connected(rest: &[String], words: &[String]) -> Result<(String, String), String> {
    let (said, found) = (words.join(" "), found(rest, words).await?);
    let text = |one: &Value, name: &str| one[name].as_str().unwrap_or_default().to_string();
    match found["connectors"].as_array().map_or(&[][..], Vec::as_slice) {
        [one] => Ok((text(one, "id"), text(one, "title"))),
        [] => Err(format!("{} is not connected. `atelier connector show {said}` lets the user connect it.", text(&found, "title"))),
        ones => Err(format!("{said} can be {}. Name one of them.", ones.iter().map(|one| text(one, "title")).collect::<Vec<_>>().join(", "))),
    }
}

/// Give a connector another name, or make it read-only.
async fn configure((id, title): (String, String), given: &Value) -> Result<String, String> {
    let known = given.as_object().is_some_and(|set| !set.is_empty() && set.keys().all(|key| ["label", "access"].contains(&key.as_str())));
    if !known || !(given["label"].is_null() || given["label"].is_string()) {
        return Err(r#"Give {"label": "NAME"}, {"access": "read"} or both."#.into());
    }
    if !(given["access"].is_null() || given["access"] == "read") {
        return Err(format!("Only the user can let {title} change things: `atelier connector show {title}`."));
    }
    if let Some(label) = given["label"].as_str() {
        ask("connectors.rename", object(json!({"id": id})), "label", label).await?;
    }
    if given["access"] == "read" {
        ask("connectors.set-access", object(json!({"id": id})), "access", "read").await?;
    }
    Ok(format!("{title} is changed.\n"))
}

async fn disable((id, title): (String, String), rest: &[String]) -> Result<String, String> {
    let mut about = account_of(rest).await?;
    about.insert("id".into(), json!(id));
    if rest.iter().any(|word| word == "--all-projects") {
        about.extend(object(json!({"type": "connectors.set-account", "projects": null})));
        command(Value::Object(about)).await?;
        return Ok(format!("{title} is off for this account.\n"));
    }
    about.extend(object(json!({"type": "connectors.set-project", "projectId": project_of(rest).await?, "on": false})));
    command(Value::Object(about)).await?;
    Ok(format!("{title} is off for this account in this project.\n"))
}

async fn list(rest: &[String]) -> Result<i32, String> {
    let told = ask("connectors.told", place(rest).await?, "words", &positional(rest, &VALUED).join(" ")).await?;
    if rest.iter().any(|word| word == "--json") {
        println!("{}", serde_json::to_string_pretty(&told).unwrap_or_default());
    } else {
        print!("{}", told["text"].as_str().unwrap_or_default());
    }
    Ok(0)
}

/// `atelier mcp list|add|login|logout`. Connecting and signing in and out are
/// the user's: these show them the control rather than act.
pub async fn mcp(rest: &[String]) -> Result<i32, String> {
    let words = positional(rest, &VALUED);
    match (words.first().map(String::as_str), words.get(1)) {
        (Some("list"), _) => list(&rest[1..]).await,
        (Some("add"), Some(id)) => {
            print!("{}", add(id, rest).await?);
            Ok(0)
        }
        (Some(action @ ("login" | "logout")), Some(id)) => {
            let found = match place(rest).await {
                Ok(place) => ask("connectors.find", place, "name", id).await,
                Err(error) => Err(error),
            };
            let (control, params) = match found {
                Ok(found) => (found["control"].as_str().unwrap_or_default().to_string(), object(found["params"].clone())),
                Err(missing) => {
                    let cli = provider(rest).await?;
                    let Some(_) = cli.mcp().yes() else { return Err(missing) };
                    let params = json!({"provider": cli.about().id, "id": id, "account": account(rest, cli).await?});
                    let params = object(params);
                    if !has_server(&params).await {
                        return Err(missing);
                    }
                    ("mcp.server".to_string(), params)
                }
            };
            let shown = if action == "login" {
                hand_over(&control, &params).await?
            } else {
                controls::handed_over(&control, &params, &format!("Signing out of {id} is the user's to do: it is shown in the chat, and pressing it opens Sign out."))?
            };
            print!("{shown}");
            Ok(0)
        }
        (Some(action @ ("login" | "logout")), None) => Err(format!("usage: atelier mcp {action} ID [--provider PROVIDER]")),
        _ => Err(crate::commands::area_help("mcp")),
    }
}

// ── plugins ─────────────────────────────────────────────────────────────

/// `atelier plugin list|find|show|enable|disable`.
pub async fn plugin(rest: &[String]) -> Result<i32, String> {
    let words = positional(rest, &VALUED);
    let json = rest.iter().any(|word| word == "--json");
    match (words.first().map(String::as_str), words.get(1)) {
        (Some("list"), _) => {
            let plugins = installed(&plugin_account(rest).await?).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&plugins).unwrap_or_default());
                return Ok(0);
            }
            if plugins.is_empty() {
                println!("No plugin is installed. `atelier plugin find WORDS` searches those that can be.");
            }
            for one in &plugins {
                println!("{:<40}{}", one["id"].as_str().unwrap_or_default(), if one["enabled"] == false { "off" } else { "on" });
            }
            Ok(0)
        }
        (Some("find"), Some(_)) => find_plugin(&plugin_account(rest).await?, &words[1..], json).await,
        (Some("show"), Some(id)) => {
            let mut params = plugin_account(rest).await?;
            let id = plugin_called(&params, id).await?;
            params.insert("id".into(), json!(id));
            print!("{}", hand_over("plugin", &params).await?);
            Ok(0)
        }
        (Some(action @ ("enable" | "disable")), Some(id)) => {
            let at = plugin_account(rest).await?;
            let Some(id) = installed(&at).await?.iter().find(|one| is_called(one, id)).map(id_of) else {
                return Err(format!("{id} is not installed. `atelier plugin list` lists the installed plugins, and `atelier plugin show {id}` lets the user install it."));
            };
            let enabled = action == "enable";
            let mut set = of_account("plugin.set-enabled", &at);
            set.extend(object(json!({"id": id, "enabled": enabled})));
            command(Value::Object(set)).await?;
            println!("{id} is {}", if enabled { "on" } else { "off" });
            Ok(0)
        }
        (Some("find"), None) => Err("usage: atelier plugin find WORDS [--provider PROVIDER]".into()),
        (Some(action @ ("show" | "enable" | "disable")), None) => Err(format!("usage: atelier plugin {action} ID [--provider PROVIDER]")),
        _ => Err(crate::commands::area_help("plugin")),
    }
}

/// The provider and account an `atelier plugin` command is about, refused for
/// a provider without plugins.
async fn plugin_account(rest: &[String]) -> Result<Params, String> {
    let cli = provider(rest).await?;
    cli.plugins().or_refuse()?;
    Ok(object(json!({"provider": cli.about().id, "account": account(rest, cli).await?})))
}

/// A command about what an account has.
fn of_account(kind: &str, at: &Params) -> Params {
    object(json!({"type": kind, "scope": "account", "provider": at["provider"], "profileId": at.get("account")}))
}

async fn installed(at: &Params) -> Result<Vec<Value>, String> {
    let listed = command(Value::Object(of_account("extensions.list", at))).await?;
    let plugins = listed["kinds"].as_array().into_iter().flatten().filter(|kind| kind["kind"] == "plugins");
    Ok(plugins.flat_map(|kind| kind["items"].as_array().cloned().unwrap_or_default()).collect())
}

async fn offered(at: &Params) -> Result<Vec<Value>, String> {
    let catalogue = command(Value::Object(of_account("plugin.catalogue", at))).await?;
    Ok(catalogue["entries"].as_array().cloned().unwrap_or_default())
}

#[derive(Clone, Copy, PartialEq)]
enum PluginState {
    On,
    Off,
    NotInstalled,
}

/// What a plugin is, by the account's list of those it has.
fn state_of(id: &Value, installed: &[Value]) -> PluginState {
    match installed.iter().find(|one| one["id"] == *id) {
        Some(plugin) if plugin["enabled"] == false => PluginState::Off,
        Some(_) => PluginState::On,
        None => PluginState::NotInstalled,
    }
}

async fn plugin_state(params: &Params) -> PluginState {
    state_of(&params["id"], &installed(params).await.unwrap_or_default())
}

/// What a plugin says of itself, to search.
fn about(plugin: &Value) -> String {
    let words = plugin["keywords"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let fields = ["id", "title", "description", "category"].map(|field| plugin[field].as_str().unwrap_or_default());
    fields.into_iter().chain(words).collect::<Vec<_>>().join(" ").to_lowercase()
}

/// The plugins a search finds: one of that very name first, then those about
/// the most of its words, and of these the ones with a word in their name.
fn matching<'a>(plugins: &'a [Value], words: &[String]) -> Vec<&'a Value> {
    let words: Vec<String> = words.iter().flat_map(|said| said.split_whitespace()).map(str::to_lowercase).collect();
    let with = |text: &str| words.iter().filter(|word| text.contains(*word)).count();
    let searched = words.join(" ");
    let is_called = |plugin: &Value| ["id", "title"].iter().any(|field| plugin[field].as_str().is_some_and(|name| name.to_lowercase().split('@').next() == Some(&searched)));
    let name = |plugin: &Value| ["id", "title"].map(|field| plugin[field].as_str().unwrap_or_default()).join(" ").to_lowercase();
    let texts: Vec<String> = plugins.iter().map(about).collect();
    let is_found = agent::found(&texts, &searched);
    let mut found: Vec<(&Value, &String)> = plugins.iter().zip(&texts).zip(is_found).filter(|(_, is_found)| *is_found).map(|(one, _)| one).collect();
    found.sort_by_key(|(plugin, text)| std::cmp::Reverse((is_called(plugin), with(text), with(&name(plugin)))));
    found.into_iter().map(|(plugin, _)| plugin).collect()
}

async fn find_plugin(at: &Params, words: &[String], json: bool) -> Result<i32, String> {
    let (plugins, has) = tokio::join!(offered(at), installed(at));
    let (plugins, has) = (plugins?, has?);
    let found = matching(&plugins, words);
    if json {
        println!("{}", serde_json::to_string_pretty(&found).unwrap_or_default());
        return Ok(0);
    }
    if found.is_empty() {
        println!("No plugin matches. `atelier connector list WORDS` searches the services the user can connect.");
        return Ok(1);
    }
    for one in found.iter().take(FOUND) {
        let text = |field: &str| one[field].as_str().unwrap_or_default();
        let installed = match state_of(&one["id"], &has) {
            PluginState::On => " (installed)",
            PluginState::Off => " (installed, off)",
            PluginState::NotInstalled => "",
        };
        let description: String = text("description").chars().take(140).collect();
        println!("{}{installed}: {description}", text("id"));
    }
    if found.len() > FOUND {
        println!("And {} more: add a word.", found.len() - FOUND);
    }
    println!("Show the user one with `atelier plugin show ID`.");
    Ok(0)
}

fn id_of(plugin: &Value) -> String {
    plugin["id"].as_str().unwrap_or_default().to_string()
}

/// Whether an agent means this plugin, by its id or by its name alone.
fn is_called(plugin: &Value, said: &str) -> bool {
    let id = plugin["id"].as_str().unwrap_or_default();
    id == said || id.split_once('@').is_some_and(|(name, _)| name == said)
}

/// The id of the plugin an agent names, installed or offered.
async fn plugin_called(at: &Params, said: &str) -> Result<String, String> {
    if let Some(one) = installed(at).await?.iter().find(|one| is_called(one, said)) {
        return Ok(id_of(one));
    }
    let offered = offered(at).await?;
    let named: Vec<&Value> = offered.iter().filter(|one| is_called(one, said)).collect();
    match named[..] {
        [one] => Ok(id_of(one)),
        [] => {
            let near: Vec<String> = matching(&offered, &[said.split('@').next().unwrap_or(said).to_string()]).into_iter().take(5).map(id_of).collect();
            let near = if near.is_empty() { String::new() } else { format!(" The closest are {}.", near.join(", ")) };
            Err(format!("No plugin is called {said}.{near} `atelier plugin find WORDS` searches them."))
        }
        _ => Err(format!("{said} can be {}. Name one of them.", named.iter().map(|one| id_of(one)).collect::<Vec<_>>().join(", "))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_named_by_a_word_come_before_those_that_mention_it() {
        let plugins = [
            json!({"id": "pictures@market", "title": "Pictures", "description": "Makes a chart of anything"}),
            json!({"id": "charts@market", "title": "Charts", "description": "Bars and lines", "keywords": ["data"]}),
            json!({"id": "line@market", "title": "Line", "description": "Messages"}),
        ];
        let ids = |words: &[&str]| {
            let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
            matching(&plugins, &words).iter().map(|one| one["id"].as_str().unwrap().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(ids(&["Chart"]), ["charts@market", "pictures@market"]);
        assert_eq!(ids(&["chart", "data"]), ["charts@market"]);
        assert_eq!(ids(&["bars", "maps"]), ["charts@market"]);
        assert_eq!(ids(&["line"]), ["line@market", "charts@market"]);
        assert!(ids(&["maps"]).is_empty());
    }
}

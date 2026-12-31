//! What the agent of a chat is told about the connectors, and what it means
//! with the name of one (`atelier connector`).

use serde::Serialize;
use serde_json::{json, Value};

use super::chat::{self, Place, Row, Shown};
use super::definitions::{self, Definition, Server};
use super::own::{self, Out, World};
use super::store::{self, Connector, Saved};
use super::CHROME;

/// A control of the app that shows something, and its name.
#[derive(Debug, Serialize, PartialEq)]
pub struct Found {
    pub control: &'static str,
    pub params: Value,
    pub title: String,
    /// The connectors it can mean: a service can be connected more than once.
    pub connectors: Vec<Named>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Named {
    pub id: String,
    pub title: String,
}

impl Found {
    fn connector(id: &str, title: impl Into<String>) -> Self {
        Self { control: "connector", params: json!({"id": id}), title: title.into(), connectors: Vec::new() }
    }

    fn service(service: &Definition) -> Self {
        Self::connector(&service.id, &service.name)
    }
}

/// The words of an address, a command or an entry of a configuration file.
fn words(said: &str) -> Vec<&str> {
    let apart = |letter: char| letter.is_whitespace() || "\"'`,[]{}".contains(letter);
    said.split(apart).map(|word| word.trim_end_matches('/')).filter(|word| !word.is_empty()).collect()
}

/// Whether `said` describes this server.
pub fn describes(said: &str, server: &Server) -> bool {
    let words = words(said);
    match server {
        Server::Remote { url } => words.contains(&url.trim_end_matches('/')),
        Server::Local { command, args } => {
            std::iter::once(command).chain(args).all(|part| words.contains(&part.trim_end_matches('/')))
        }
    }
}

fn describes_service(said: &str, service: &Definition) -> bool {
    let words = words(said);
    let mut urls = service.url().into_iter().chain(service.own.urls.iter().map(String::as_str));
    urls.any(|url| words.contains(&url.trim_end_matches('/')))
        || service.own.packages.iter().any(|known| words.iter().any(|word| own::package(word) == known))
}

/// The programs that MCP servers are started with.
const STARTERS: [&str; 12] = ["npx", "bunx", "pnpx", "uvx", "uv", "pipx", "docker", "podman", "node", "deno", "bun", "python3"];

/// Whether it is an address or a command, and not a name.
fn is_server(said: &str) -> bool {
    let words = words(said);
    let starts = words.first().is_some_and(|first| STARTERS.contains(first) || first.starts_with(['/', '~', '.']));
    said.trim_start().starts_with('{') || words.iter().any(|word| word.starts_with("https://") || word.starts_with("http://")) || (starts && words.len() > 1)
}

/// What an agent means: a service, a connector, a server of the chat's own, or
/// a server that is not here yet.
pub fn find(saved: &Saved, world: &World, place: &Place, said: &str) -> Result<Found, String> {
    let said = said.trim();
    let found = control_of(saved, world, place, said)?;
    if found.control != "connector" {
        return Ok(found);
    }
    let plan = chat::plan(saved, world, place);
    let names: Vec<(&str, &str)> = plan.servers.iter().map(|given| (given.id.as_str(), given.name.as_str())).collect();
    Ok(Found { connectors: meant(&saved.connectors, &names, found.params["id"].as_str().unwrap_or_default(), said), ..found })
}

/// The connectors that `id`, of a connector or a service, stands for. The
/// first connector of a service is told to agents by the name of the service,
/// so that name, as it is written there, means that one alone.
fn meant(connectors: &[Connector], names: &[(&str, &str)], id: &str, said: &str) -> Vec<Named> {
    let ones = || connectors.iter().filter(|one| one.id == id || one.service.as_deref() == Some(id));
    let told = |one: &&Connector| names.contains(&(one.id.as_str(), said)) || one.agent_name == said;
    let named = |one: &Connector| Named { id: one.id.clone(), title: one.title() };
    ones().find(told).map_or_else(|| ones().map(named).collect(), |one| vec![named(one)])
}

fn control_of(saved: &Saved, world: &World, place: &Place, said: &str) -> Result<Found, String> {
    let heard = said.to_lowercase();
    let is = |name: &str| name.to_lowercase() == heard;
    let all = definitions::all();
    let has_connector = |service: &&Definition| saved.connectors.iter().any(|one| one.service.as_deref() == Some(&service.id));
    let named = all.iter().find(|one| is(&one.id) || is(&one.name) || one.agent_name.as_deref().is_some_and(is));
    if let Some(service) = named.filter(has_connector) {
        return Ok(Found::service(service));
    }

    let plan = chat::plan(saved, world, place);
    let here = |one: &Connector| plan.servers.iter().any(|given| given.id == one.id && is(&given.name));
    let called = |one: &&Connector| here(one) || [&one.id, &one.agent_name, &one.name, &one.title()].into_iter().any(|name| is(name));
    if let Some(connector) = saved.connectors.iter().find(called) {
        return Ok(Found::connector(&connector.id, connector.title()));
    }
    let chrome = chat::chrome_look().0;
    if is(CHROME) || is(&chrome) {
        return Ok(Found::connector(CHROME, chrome));
    }
    let own = own::of_chat(saved, world, &place.account, place.at());
    let has = own.has.into_iter().map(|server| (server, None));
    for (server, out) in has.chain(own.left_out.into_iter().map(|(server, out)| (server, Some(out)))) {
        let title = own::catalogue(&server).0;
        if !is(&server.id) && !is(&server.name) && !is(&title) {
            continue;
        }
        // A plugin can bring a service that nobody signed in to. Atelier's own
        // sign-in is for every provider.
        if named.is_some() && own::needs_sign_in(&server) {
            continue;
        }
        let mut params = json!({"provider": place.account.provider, "id": server.id, "account": place.account.profile_id});
        let of_project = out == Some(Out::OffInProject) || own::is_of_project(&place.account, &server);
        if of_project {
            params["project"] = json!(place.project.id);
        }
        return Ok(Found { control: if of_project { "mcp.project-server" } else { "mcp.server" }, params, title, connectors: Vec::new() });
    }
    if let Some(service) = named.or_else(|| all.iter().find(|one| describes_service(said, one))) {
        return Ok(Found::service(service));
    }
    if is_server(said) {
        let known = saved.connectors.iter().find(|one| one.service.is_none() && describes(said, &one.server));
        return Ok(known.map_or_else(|| Found::connector(said, "This MCP server"), |one| Found::connector(&one.id, one.title())));
    }

    let near = all.iter().filter(|one| {
        let name = one.name.to_lowercase();
        name.contains(&heard) || heard.contains(&name) || one.words.iter().any(|word| is(word))
    });
    let near: Vec<&Definition> = near.collect();
    match near[..] {
        [one] => Ok(Found::service(one)),
        [] => Err(format!(
            "Atelier knows no service called {said}. `atelier connector list WORDS` searches them. Any other MCP server is shown by its address or its command: `atelier connector show https://…`."
        )),
        _ => {
            let names: Vec<String> = near.iter().map(|one| format!("{} (`{}`)", one.name, one.id)).collect();
            Err(format!("{said} can be {}. Name one of them.", names.join(", ")))
        }
    }
}

/// `connectors.told`: what a chat has, what it needs the user for, and what can
/// be connected, also in words.
#[derive(Serialize)]
pub struct Told {
    pub text: String,
    #[serde(flatten)]
    shown: Shown,
    services: Vec<Value>,
}

/// A few words on why the agent has to wait for the user, if it has to.
fn needs(row: &Row) -> Option<String> {
    let state = match row.state {
        store::State::Connected => None,
        store::State::SignedOut => Some("signed out"),
        store::State::Failed => Some("not working"),
    };
    let off = row.reasons.first().map(|reason| match reason.kind {
        "off" => "turned off".to_string(),
        _ => format!("turned off for this chat ({}{})", reason.text[..1].to_lowercase(), &reason.text[1..]),
    });
    match (state, off) {
        (None, None) => None,
        (Some(state), None) => Some(state.into()),
        // An agent that reads only "turned off" asks the user to sign in.
        (None, Some(off)) => Some(format!("ready, only {off}")),
        (Some(state), Some(off)) => Some(format!("{state}, and {off}")),
    }
}

fn describe(shown: &Shown, services: &[&Definition], searched: bool) -> String {
    let rows = || shown.has.iter().chain(&shown.has_not);
    let mut text = String::new();
    let mut part = |head: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            text.push_str(&format!("{head}\n{}\n", lines.join("\n")));
        }
    };
    let called = |row: &Row| {
        let access = if row.access == Some(store::Access::Read) { ", read-only" } else { "" };
        format!("- {}: `{}`{access}", row.name, row.agent_name)
    };
    part("In this chat, by the name you know it:", rows().filter(|row| needs(row).is_none()).map(called).collect());
    // The copy another one is used in place of is no news to an agent.
    let waits = rows().filter(|row| !row.reasons.iter().any(|reason| reason.kind == "replaced"));
    part("Needs the user first:", waits.filter_map(|row| Some(format!("- {}: {}", row.name, needs(row)?))).collect());
    if searched {
        part("The user can connect:", services.iter().map(|one| format!("- {} (`{}`): {}", one.name, one.id, one.description)).collect());
        return if text.is_empty() { "Nothing matches. Any MCP server can be shown by its address or its command: `atelier connector show https://…`.\n".into() } else { text };
    }
    let names: Vec<&str> = services.iter().map(|one| one.name.as_str()).collect();
    text.push_str(&format!("The user can connect: {}, and any other MCP server by its address or its command.\n", names.join(", ")));
    text
}

/// Which of these texts a search finds: those with every word of it, or, as
/// when it names two services, those with any.
pub fn found(texts: &[String], searched: &str) -> Vec<bool> {
    let searched = searched.to_lowercase();
    let words: Vec<&str> = searched.split_whitespace().collect();
    let all: Vec<bool> = texts.iter().map(|text| words.iter().all(|word| text.contains(word))).collect();
    if all.contains(&true) { all } else { texts.iter().map(|text| words.iter().any(|word| text.contains(word))).collect() }
}

/// Everything, or what `searched` finds.
pub fn told(saved: &Saved, world: &World, place: &Place, project: &str, searched: &str) -> Told {
    let mut shown = chat::shown(saved, world, place, project);
    let is_new = |service: &&Definition| !saved.connectors.iter().any(|one| one.service.as_deref() == Some(&service.id));
    let mut services: Vec<&Definition> = definitions::all().iter().filter(is_new).collect();

    let rows = shown.has.iter().chain(&shown.has_not).map(|row| format!("{} {}", row.name, row.agent_name));
    let offers = services.iter().map(|one| format!("{} {} {} {}", one.id, one.name, one.description, one.words.join(" ")));
    let texts: Vec<String> = rows.chain(offers).map(|text| text.to_lowercase()).collect();
    let mut found = found(&texts, searched).into_iter();
    let mut is_found = || found.next().unwrap_or(false);
    shown.has.retain(|_| is_found());
    shown.has_not.retain(|_| is_found());
    services.retain(|_| is_found());

    Told {
        text: describe(&shown, &services, !searched.trim().is_empty()),
        services: services.iter().map(|one| json!({"id": one.id, "name": one.name, "description": one.description})).collect(),
        shown,
    }
}

const RULES: &str = "When you need a service or a tool that is not in this chat, show the user what gives it to you: the chat draws it live, and the user connects, signs in or turns it on right there.

- `atelier connector show NAME` for a connector or an MCP server, by its name, its address or its command. `atelier connector list WORDS` searches them.{PLUGINS}
- Use these commands even when you have a tool of your own that searches, suggests or installs connectors or plugins: the user sees nothing of what such a tool offers.
- Then end your turn. Atelier tells you here when it is ready, and you carry on.
- Never ask the user for a token, send them to a terminal or a settings page, or add a server to a provider's own files.";

const PLUGIN_RULES: &str = "\n- `atelier plugin show ID` for a plugin that is not installed or is off. `atelier plugin list` says which are installed and which of them are on, and `atelier plugin find WORDS` searches those that can be installed.";

/// The part of a chat's guidance that says all this, as its agent starts.
pub fn guidance(place: &Place) -> String {
    let told = || {
        let world = World::of_chats()?;
        let plugins = own::adapter(&place.account.provider)?.plugins().yes().map_or("", |_| PLUGIN_RULES);
        let text = told(&store::read()?, &world, place, "this project", "").text;
        Ok::<_, String>(format!("# Connectors and plugins\n\n{text}\n{}", RULES.replace("{PLUGINS}", plugins)))
    };
    told().unwrap_or_else(|error| {
        tracing::warn!(chat = %place.session, %error, "A chat is not told about its connectors");
        String::new()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(value: Value) -> Server {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_server_is_known_by_its_address_or_its_command() {
        let (notes, tool) = (server(json!({"url": "https://notes.example/mcp/"})), server(json!({"command": "npx", "args": ["-y", "a-tool"]})));
        assert!(describes("https://notes.example/mcp", &notes));
        assert!(describes(r#"{"notes": {"url": "https://notes.example/mcp"}}"#, &notes));
        assert!(!describes("https://notes.example/mcp/other", &notes));
        assert!(describes("npx -y a-tool", &tool));
        assert!(describes(r#"{"command": "npx", "args": ["-y", "a-tool"]}"#, &tool));
        assert!(!describes("npx -y another-tool", &tool));
    }

    #[test]
    fn a_search_finds_what_has_every_word_or_else_each_that_it_names() {
        let texts = ["slack messages", "google calendar", "google drive"].map(str::to_string);
        assert_eq!(found(&texts, "Google calendar"), [false, true, false]);
        assert_eq!(found(&texts, "Slack Drive"), [true, false, true]);
        assert_eq!(found(&texts, ""), [true; 3]);
        assert_eq!(found(&texts, "gitlab"), [false; 3]);
    }

    /// `atelier connector list` tells an agent a connector by this name.
    #[test]
    fn the_name_an_agent_is_told_means_one_connector() {
        let one = |id: &str, label: &str, agent_name: &str| -> Connector {
            let server = json!({"url": "https://notes.example/mcp"});
            serde_json::from_value(json!({"id": id, "service": "notes", "name": "Notes", "label": label, "agentName": agent_name, "server": server})).unwrap()
        };
        let connectors = [one("1", "Acme", "notes"), one("2", "Studio", "notes-studio")];
        let meant = |id: &str, said: &str| meant(&connectors, &[("1", "notes-atelier")], id, said).into_iter().map(|one| one.title).collect::<Vec<_>>();
        assert_eq!(meant("notes", "notes"), ["Notes · Acme"]);
        assert_eq!(meant("notes", "notes-atelier"), ["Notes · Acme"]);
        assert_eq!(meant("2", "notes-studio"), ["Notes · Studio"]);
        assert_eq!(meant("notes", "Notes"), ["Notes · Acme", "Notes · Studio"]);
        assert!(meant("linear", "linear").is_empty());
    }

    #[test]
    fn a_name_is_not_a_server() {
        let known = ["https://notes.example/mcp", "npx -y a-tool", "~/tools/server --quiet", r#"{"command": "x"}"#].map(is_server);
        assert_eq!(known, [true; 4]);
        assert_eq!(["Google Drive", "slack", "docker", "my notes"].map(is_server), [false; 4]);
    }
}

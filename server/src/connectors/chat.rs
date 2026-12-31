//! What one chat is given, and what it is not and why.

use serde::Serialize;
use serde_json::{json, Value};

use super::definitions;
use super::gateway;
use super::own::{self, At, Out, World};
use super::reach::{Account, Project};
use super::store::{self, Access, Connector, Saved, State};
use super::CHROME;
use crate::workbench::chrome;
use crate::workbench::mcp_catalogue;
use crate::workbench::store::Session;

/// Whose chat it is and where.
#[derive(Clone, Debug)]
pub struct Place {
    pub session: String,
    pub account: Account,
    pub project: Project,
    pub cwd: String,
}

impl Place {
    pub fn of(session: &Session) -> Self {
        Self {
            session: session.id.clone(),
            account: Account::new(&session.provider, session.profile.as_deref()),
            project: Project { id: session.project_id.clone(), path: session.project_path.clone() },
            cwd: session.cwd.clone(),
        }
    }

    pub(crate) fn at(&self) -> At<'_> {
        At { project: &self.project.path, cwd: &self.cwd }
    }
}

/// What an agent is started with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub servers: Vec<Given>,
    /// Whether it gets Atelier's own Chrome.
    pub chrome: bool,
    /// What the agent is told, to leave out servers of its own.
    pub leave_out: Option<Value>,
}

/// A connector, as a chat has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Given {
    pub id: String,
    /// What this chat's agent calls it.
    pub name: String,
    /// What the agent read of it when it started, which it does not read again.
    read: Value,
}

/// Whether a chat can have it. One that was never signed in to has no tools.
fn is_ready(connector: &Connector) -> bool {
    store::tools(&connector.id).is_some()
}

/// What a chat gets if its agent starts now.
pub fn plan(saved: &Saved, world: &World, place: &Place) -> Plan {
    let own = own::of_chat(saved, world, &place.account, place.at());
    let given = saved.connectors.iter().filter(|connector| connector.reach.has(&place.account, &place.project));
    let servers = given.filter_map(|connector| {
        let tools = store::tools(&connector.id)?;
        // A provider can keep to its own entry of the same name.
        let taken = own.names.contains(&connector.agent_name);
        Some(Given {
            id: connector.id.clone(),
            name: if taken { format!("{}-atelier", connector.agent_name) } else { connector.agent_name.clone() },
            read: json!([connector.access, tools.names()]),
        })
    });
    Plan { servers: servers.collect(), chrome: saved.built_in(CHROME).has(&place.account, &place.project), leave_out: own.meta }
}

/// What a chat gets now.
fn now(place: &Place) -> Result<Plan, String> {
    Ok(plan(&store::read()?, &World::of_chats()?, place))
}

/// What a chat gets, with the copies its connectors take the place of switched
/// off first. A chat starts without them when they cannot be read.
pub fn start(place: &Place) -> Plan {
    let settled = World::of_chats().and_then(|world| own::settle_chat(&world, &place.account, place.at()));
    if let Err(error) = settled {
        tracing::error!(chat = %place.session, %error, "The servers that a chat's connectors replace could not be switched off");
    }
    now(place).unwrap_or_else(|error| {
        tracing::error!(chat = %place.session, %error, "A chat starts without its connectors");
        Plan { chrome: true, ..Plan::default() }
    })
}

/// The open chats that were started with something else than they get now.
pub fn changed(saved: &Saved, world: &World) -> Vec<String> {
    let open = gateway::open_chats().into_iter();
    open.filter(|(place, given)| plan(saved, world, place) != *given).map(|(place, _)| place.session).collect()
}

/// Whether this one was. Reads files.
pub fn is_behind(session: &str) -> bool {
    gateway::open_chat(session).is_some_and(|(place, given)| now(&place).is_ok_and(|now| now != given))
}

/// `connectors.chat`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    pub(super) has: Vec<Row>,
    pub(super) has_not: Vec<Row>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Row {
    id: Option<String>,
    /// For a server that is not Atelier's: its id, the place that defines it,
    /// and whether its page is the project's and not the account's.
    server: Option<String>,
    source: Option<&'static str>,
    of_project: bool,
    pub(super) name: String,
    /// What this chat's agent calls it.
    pub(super) agent_name: String,
    icon: Option<String>,
    pub(super) state: State,
    /// None for a server that Atelier does not stand between.
    pub(super) access: Option<Access>,
    pending: bool,
    pub(super) reasons: Vec<Reason>,
}

#[derive(Serialize)]
pub(super) struct Reason {
    pub(super) kind: &'static str,
    pub(super) text: String,
}

/// The icon of the service, or the one the catalogue has for a custom server.
pub fn icon(connector: &Connector) -> Option<String> {
    if let Some(service) = connector.definition() {
        return service.icon.clone();
    }
    let known = match &connector.server {
        definitions::Server::Remote { url } => mcp_catalogue::identify(None, &[], Some(url)),
        definitions::Server::Local { command, args } => mcp_catalogue::identify(Some(command), args, None),
    };
    known.and_then(|entry| entry.icon.clone())
}

/// What the catalogue knows about the server behind Atelier's own Chrome.
pub fn chrome_entry() -> Option<&'static mcp_catalogue::Entry> {
    let args = ["-y".to_string(), "chrome-devtools-mcp@latest".to_string()];
    mcp_catalogue::identify(Some("npx"), &args, None)
}

/// The name and the icon of Atelier's own Chrome.
pub fn chrome_look() -> (String, Option<String>) {
    ("Chrome DevTools".into(), Some(definitions::icon(include_bytes!("chrome.svg"))))
}

pub fn shown(saved: &Saved, world: &World, place: &Place, project_name: &str) -> Shown {
    let now = gateway::given(&place.session);
    let planned = plan(saved, world, place);
    // A chat with no agent running gets everything when it starts.
    let waits = |here: &dyn Fn(&Plan) -> bool| now.as_ref().is_some_and(|now| !here(now));
    let why_not = |reach: &super::reach::Reach| match reach.projects(&place.account) {
        None => vec![Reason { kind: "account", text: format!("Not on {}", world.title(&place.account)) }],
        Some(_) => vec![Reason { kind: "project", text: format!("Not in {project_name}") }],
    };
    let (mut has, mut has_not) = (Vec::new(), Vec::new());

    let mut add = |row: Row| if row.reasons.is_empty() { has.push(row) } else { has_not.push(row) };
    let mut connectors: Vec<&Connector> = saved.connectors.iter().collect();
    connectors.sort_by_key(|connector| connector.title().to_lowercase());
    for connector in connectors {
        let given = connector.reach.has(&place.account, &place.project);
        let called = planned.servers.iter().find(|one| one.id == connector.id).map_or(&connector.agent_name, |one| &one.name);
        add(Row {
            id: Some(connector.id.clone()),
            server: None,
            source: None,
            of_project: false,
            name: connector.title(),
            agent_name: called.clone(),
            icon: icon(connector),
            state: connector.state,
            access: Some(connector.access),
            pending: given && is_ready(connector) && waits(&|now| now.servers.iter().any(|one| one.id == connector.id)),
            reasons: if given { Vec::new() } else { why_not(&connector.reach) },
        });
    }
    if chrome::session_server(std::path::Path::new(&place.cwd)).is_some() {
        let (name, icon) = chrome_look();
        add(Row {
            id: Some(CHROME.into()),
            server: None,
            source: None,
            of_project: false,
            name,
            agent_name: CHROME.into(),
            icon,
            state: State::Connected,
            access: None,
            pending: planned.chrome && waits(&|now| now.chrome),
            reasons: if planned.chrome { Vec::new() } else { why_not(&saved.built_in(CHROME)) },
        });
    }
    let own = own::of_chat(saved, world, &place.account, place.at());
    // The provider reads its own servers when it starts.
    let left_out_now = now.as_ref().is_some_and(|now| now.leave_out != planned.leave_out);
    // The agent starts one of two copies.
    let servers = own.has.into_iter().filter(|server| server.duplicate_of.is_none()).map(|server| (server, None));
    for (server, left_out) in servers.chain(own.left_out.into_iter().map(|(server, out)| (server, Some(out)))) {
        let (name, icon) = own::catalogue(&server);
        let state = if own::needs_sign_in(&server) { State::SignedOut } else { State::Connected };
        let of_project = left_out == Some(Out::OffInProject) || own::is_of_project(&place.account, &server);
        let reasons = left_out.map(|out| {
            let off = |text: &str| Reason { kind: "off", text: text.into() };
            match out {
                Out::Replaced(id) => saved.find(&id).map_or_else(|| off("Off"), |by| Reason { kind: "replaced", text: format!("Replaced by {}", by.title()) }),
                Out::Off => off("Off"),
                Out::OffInProject => off(&format!("Off in {project_name}")),
            }
        });
        add(Row {
            id: None,
            of_project,
            agent_name: server.id.clone(),
            source: Some(server.source),
            server: Some(server.id),
            name,
            icon,
            state,
            access: None,
            pending: reasons.is_none() && left_out_now,
            reasons: reasons.into_iter().collect(),
        });
    }
    Shown { has, has_not }
}

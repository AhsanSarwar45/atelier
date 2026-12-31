//! The `connectors.*` commands. What they take and answer is described on the
//! other side, in `src/workbench/connectors.ts`.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::chat::{self, Place};
use super::definitions::{self, Definition, Kind, Server, SignIn};
use super::own::{self, World};
use super::reach::{Account, Project, Projects, Reach};
use super::store::{self, Access, Connector, Saved, Secrets, State};
use super::waiting::{self, What};
use super::{agent, credentials, gateway, net, sign_in, upstream, CHROME};
use crate::workbench::mcp_catalogue;
use crate::workbench::protocol::Command;
use crate::workbench::actor::ChatDb;

/// How long an import waits for the servers it connects to.
const IMPORT_WAITS: Duration = Duration::from_secs(5);

/// The projects of an account, by the ids the browser has for them.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Ids {
    AllBut(Vec<String>),
    Only(Vec<String>),
}

#[derive(Deserialize)]
struct Given {
    #[serde(flatten)]
    account: Account,
    projects: Ids,
}

/// An MCP server the user describes.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Custom {
    name: String,
    url: Option<String>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    command: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct New {
    service: Option<String>,
    custom: Option<Custom>,
    label: Option<String>,
    access: Access,
    accounts: Vec<Given>,
    new_accounts: bool,
    #[serde(flatten)]
    sign_in: sign_in::Given,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all_fields = "camelCase")]
enum Ask {
    #[serde(rename = "connectors.list")]
    List,
    #[serde(rename = "connectors.detail")]
    Detail { id: String },
    #[serde(rename = "connectors.connect")]
    Connect(New),
    #[serde(rename = "connectors.sign-in")]
    SignIn {
        id: String,
        #[serde(flatten)]
        given: sign_in::Given,
    },
    #[serde(rename = "connectors.sign-in.status")]
    SignInStatus { id: String },
    #[serde(rename = "connectors.sign-in.paste")]
    SignInPaste { id: String, address: String },
    #[serde(rename = "connectors.sign-in.cancel")]
    SignInCancel { id: Option<String>, attempt: Option<String> },
    #[serde(rename = "connectors.sign-out")]
    SignOut { id: String },
    #[serde(rename = "connectors.disconnect")]
    Disconnect { id: String },
    #[serde(rename = "connectors.refresh")]
    Refresh { id: String },
    #[serde(rename = "connectors.rename")]
    Rename { id: String, label: String },
    #[serde(rename = "connectors.set-access")]
    SetAccess { id: String, access: Access },
    #[serde(rename = "connectors.set-account")]
    SetAccount {
        id: String,
        #[serde(flatten)]
        account: Account,
        projects: Option<Ids>,
    },
    #[serde(rename = "connectors.set-project")]
    SetProject { id: String, project_id: String, on: bool, provider: Option<String>, profile_id: Option<String> },
    #[serde(rename = "connectors.set-new-accounts")]
    SetNewAccounts { id: String, on: bool },
    #[serde(rename = "connectors.import.list")]
    ImportList,
    #[serde(rename = "connectors.import")]
    Import { keys: Vec<String> },
    #[serde(rename = "connectors.own")]
    Own {
        #[serde(flatten)]
        account: Account,
    },
    #[serde(rename = "connectors.own.switch")]
    OwnSwitch {
        #[serde(flatten)]
        account: Account,
        source: String,
        id: String,
        on: bool,
    },
    #[serde(rename = "connectors.repository")]
    Repository { project_id: String },
    #[serde(rename = "connectors.repository.switch")]
    RepositorySwitch { project_id: String, provider: String, source: String, id: String, on: bool },
    #[serde(rename = "connectors.chat")]
    Chat { session_id: String },
    #[serde(rename = "connectors.told")]
    Told {
        #[serde(flatten)]
        at: Where,
        #[serde(default)]
        words: String,
    },
    #[serde(rename = "connectors.find")]
    Find {
        #[serde(flatten)]
        at: Where,
        name: String,
    },
    #[serde(rename = "connectors.wait")]
    Wait { session_id: String, control: String, params: Value },
}

/// The chat an agent asks for, or the account and the project it names.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Where {
    session_id: Option<String>,
    #[serde(flatten)]
    account: Option<Account>,
    project_id: Option<String>,
}

/// It, and the name of its project.
async fn place(at: Where, world: &World, database: &ChatDb) -> Result<(Place, String), String> {
    let place = match (at.session_id, at.account) {
        (Some(session), _) => Place::of(&database.get_session(session).await?.ok_or("This chat is not in Atelier any more.")?),
        (None, Some(account)) => {
            let known = at.project_id.and_then(|id| world.project(&id).ok().map(|(project, _)| project.clone()));
            let project = known.unwrap_or_else(|| Project { id: String::new(), path: world.home.display().to_string() });
            Place { session: String::new(), account, cwd: project.path.clone(), project }
        }
        (None, None) => return Err("Name a chat or an account.".into()),
    };
    let name = world.project(&place.project.id).map_or("this project", |(_, name)| name.as_str()).to_string();
    Ok((place, name))
}

/// Do work that reads and writes files, away from the threads that answer.
async fn files<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(work).await.map_err(|error| error.to_string())?
}

fn to_json(value: impl Serialize) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

/// Run one of the `connectors.*` commands.
pub async fn run(command: &Command, world: World, database: &ChatDb) -> Result<Value, String> {
    let asked: Ask = serde_json::from_value(to_json(command)?).map_err(|error| format!("The command does not read: {error}"))?;
    match asked {
        Ask::List => {}
        Ask::Detail { id } => return files(move || detail(&id)).await,
        Ask::Connect(new) => return to_json(connect(new, &world).await?),
        Ask::SignIn { id, given } => return to_json(sign_in::again(&id, given).await?),
        Ask::SignInStatus { id } => return to_json(sign_in::status(&id)),
        Ask::SignInPaste { id, address } => return sign_in::paste(&id, &address).await.map(|()| json!({"ok": true})),
        Ask::SignInCancel { id, attempt } => {
            let cancelled = id.is_some_and(|id| sign_in::cancel(&id));
            if let Some(attempt) = attempt {
                sign_in::cancel_attempt(&attempt);
            }
            return Ok(json!({"ok": true, "cancelled": cancelled}));
        }
        Ask::SignOut { id } => {
            store::read()?.find(&id).ok_or_else(store::gone)?;
            sign_in::cancel(&id);
            super::to_end(async move { credentials::sign_out(&id).await }).await??;
        }
        Ask::Disconnect { id } => {
            sign_in::cancel(&id);
            super::to_end(async move { credentials::disconnect(&id).await }).await??;
        }
        Ask::Refresh { id } => {
            // How it went is on the connector, in the list this answers with.
            if id != CHROME {
                let _ = upstream::check(&id).await;
            }
        }
        Ask::Rename { id, label } => store::change(|saved| {
            let connector = saved.find_mut(&id)?;
            connector.label = Some(label.trim().to_string()).filter(|label| !label.is_empty());
            connector.labelled = connector.label.is_some();
            Ok(())
        })?,
        Ask::SetAccess { id, access } => store::change(|saved| {
            saved.find_mut(&id)?.access = access;
            Ok(())
        })?,
        Ask::SetAccount { id, account, projects } => store::change(|saved| {
            let reach = saved.reach_mut(&id)?;
            let projects = projects.map(|ids| of_ids(ids, reach.projects(&account), &world));
            reach.set_account(&account, projects);
            Ok(())
        })?,
        Ask::SetProject { id, project_id, on, provider, profile_id } => {
            let project = world.project(&project_id)?.0.clone();
            let only = provider.map(|provider| Account::new(&provider, profile_id.as_deref()));
            let known = accounts(&world);
            store::change(|saved| {
                saved.reach_mut(&id)?.set_project(&project, on, only.as_ref(), &known);
                Ok(())
            })?;
        }
        Ask::SetNewAccounts { id, on } => {
            let known = accounts(&world);
            store::change(|saved| {
                saved.reach_mut(&id)?.set_new_accounts(on, &known);
                Ok(())
            })?;
        }
        Ask::ImportList => {
            return files(move || {
                let rows: Vec<Value> = own::importables(&store::read()?, &world).iter().map(own::Found::row).collect();
                Ok(json!({"rows": rows}))
            })
            .await
        }
        Ask::Import { keys } => import(world.clone(), keys).await?,
        Ask::Own { account } => {
            return files(move || {
                own::settle(&world)?;
                Ok(json!({"servers": own::shown(&store::read()?, &world, &account)?}))
            })
            .await
        }
        Ask::OwnSwitch { account, source, id, on } => {
            return files(move || own::switch(&world, &account, &source, &id, on).map(|()| json!({"ok": true}))).await;
        }
        Ask::Repository { project_id } => {
            return files(move || {
                let project = &world.project(&project_id)?.0;
                Ok(json!({"servers": own::repository(&store::read()?, &world, project)}))
            })
            .await
        }
        Ask::RepositorySwitch { project_id, provider, source, id, on } => {
            return files(move || {
                let project = &world.project(&project_id)?.0;
                own::switch_in_repository(&world, project, &provider, &source, &id, on).map(|()| json!({"ok": true}))
            })
            .await
        }
        Ask::Chat { session_id } => {
            let at = Where { session_id: Some(session_id), account: None, project_id: None };
            let (place, name) = place(at, &world, database).await?;
            return files(move || to_json(chat::shown(&store::read()?, &world, &place, &name))).await;
        }
        Ask::Told { at, words } => {
            let (place, name) = place(at, &world, database).await?;
            return files(move || to_json(agent::told(&store::read()?, &world, &place, &name, &words))).await;
        }
        Ask::Find { at, name } => {
            let (place, _) = place(at, &world, database).await?;
            return files(move || to_json(agent::find(&store::read()?, &world, &place, &name)?)).await;
        }
        Ask::Wait { session_id, control, params } => {
            let at = Where { session_id: Some(session_id.clone()), account: None, project_id: None };
            let (place, _) = place(at, &world, database).await?;
            let what = What::read(&control, &params)?;
            return files(move || {
                let here = what.here(&store::read()?, &world, &place);
                waiting::start(&session_id, what, &here);
                Ok(json!({"here": here}))
            })
            .await;
        }
    }
    list(world).await
}

fn accounts(world: &World) -> Vec<Account> {
    world.accounts().into_iter().map(|known| known.account).collect()
}

/// The projects the browser named. Those it does not know of, because they are
/// not in Atelier now, stay as they were in `before`.
fn of_ids(ids: Ids, before: Option<Projects>, world: &World) -> Projects {
    let find = |ids: Vec<String>, before: Vec<Project>| -> Vec<Project> {
        let unseen = before.into_iter().filter(|one| !world.projects.iter().any(|(project, _)| project.is(one)));
        let named = ids.iter().filter_map(|id| Some(world.project(id).ok()?.0.clone()));
        named.chain(unseen).collect()
    };
    match (ids, before) {
        (Ids::AllBut(ids), Some(Projects::AllBut(before))) => Projects::AllBut(find(ids, before)),
        (Ids::Only(ids), Some(Projects::Only(before))) => Projects::Only(find(ids, before)),
        (Ids::AllBut(ids), _) => Projects::AllBut(find(ids, Vec::new())),
        (Ids::Only(ids), _) => Projects::Only(find(ids, Vec::new())),
    }
}

fn to_ids(projects: &Projects, world: &World) -> Ids {
    let find = |listed: &[Project]| -> Vec<String> {
        let shown = world.projects.iter().filter(|(project, _)| listed.iter().any(|one| one.is(project)));
        shown.map(|(project, _)| project.id.clone()).collect()
    };
    match projects {
        Projects::AllBut(listed) => Ids::AllBut(find(listed)),
        Projects::Only(listed) => Ids::Only(find(listed)),
    }
}

/// The accounts that have it, as the browser reads them.
fn reach(reach: &Reach, world: &World) -> Vec<Value> {
    let given = accounts(world).into_iter().filter_map(|account| {
        let projects = to_ids(&reach.projects(&account)?, world);
        Some(json!({"provider": account.provider, "profileId": account.profile_id, "projects": projects}))
    });
    given.collect()
}

fn runs(server: &Server) -> &'static str {
    match server {
        Server::Remote { .. } => "remote",
        Server::Local { .. } => "computer",
    }
}

/// Its address or its command, as a person writes it.
fn written(server: &Server) -> String {
    match server {
        Server::Remote { url } => url.clone(),
        Server::Local { command, args } => std::iter::once(command).chain(args).map(String::as_str).collect::<Vec<_>>().join(" "),
    }
}

fn connector(connector: &Connector, world: &World) -> Value {
    // A server without a sign-in that asks for one now gets its page.
    let asks = connector.sign_in == Kind::None && connector.state == State::SignedOut && connector.url().is_some();
    json!({
        "id": connector.id, "service": connector.service, "name": connector.name, "label": connector.label,
        "address": connector.address, "agentName": connector.agent_name, "icon": chat::icon(connector),
        "runs": runs(&connector.server), "server": written(&connector.server), "builtIn": false, "access": connector.access,
        "signIn": if asks { Kind::Oauth } else { connector.sign_in }, "state": connector.state, "problem": connector.problem,
        "accounts": reach(&connector.reach, world), "newAccounts": connector.reach.new_accounts,
    })
}

fn chrome(saved: &Saved, world: &World) -> Value {
    let (name, icon) = chat::chrome_look();
    let given = saved.built_in(CHROME);
    json!({
        "id": CHROME, "service": null, "name": name, "label": null, "address": null, "agentName": CHROME, "icon": icon,
        "runs": "computer", "server": null, "builtIn": true, "access": null, "signIn": Kind::None, "state": State::Connected, "problem": null,
        "accounts": reach(&given, world), "newAccounts": given.new_accounts,
    })
}

/// A service of the list. `ready` has the programs that are signed in.
fn service(service: &Definition, ready: &HashSet<&'static str>) -> Value {
    let way = |way: &SignIn| match way {
        SignIn::Oauth { app: Some(app), .. } => {
            let redirects = if app.redirects.is_empty() { vec![sign_in::app_redirect()] } else { app.redirects.clone() };
            let saved = service.app_key().and_then(|key| store::app(&key)).is_some();
            json!({"kind": way.kind(), "app": {"page": app.page, "redirects": redirects, "needsSecret": app.client_secret, "saved": saved}})
        }
        SignIn::Key { label, page, .. } => json!({"kind": way.kind(), "key": {"page": page, "label": label}}),
        SignIn::Program { name, .. } => {
            json!({"kind": way.kind(), "program": {"name": name, "ready": ready.contains(service.id.as_str())}})
        }
        SignIn::Oauth { .. } | SignIn::None => json!({"kind": way.kind()}),
    };
    let urls: Vec<&str> = service.url().into_iter().chain(service.own.urls.iter().map(String::as_str)).collect();
    json!({
        "id": service.id, "name": service.name, "description": service.description, "words": service.words, "icon": service.icon,
        "runs": runs(&service.server), "signIn": service.sign_in.iter().map(way).collect::<Vec<_>>(),
        "own": {"urls": urls, "packages": service.own.packages},
    })
}

/// The services whose program is signed in on this computer.
async fn ready() -> HashSet<&'static str> {
    let programs = definitions::all().iter().filter_map(|service| match service.way(Kind::Program)? {
        SignIn::Program { name, command } => Some((service.id.as_str(), name, command)),
        _ => None,
    });
    let asked = programs.map(|(id, name, command)| async move { credentials::printed(name, command, false).await.ok().map(|_| id) });
    futures::future::join_all(asked).await.into_iter().flatten().collect()
}

/// Everything the screens show, and what every change answers with.
async fn list(world: World) -> Result<Value, String> {
    let ready = ready().await;
    files(move || {
        own::settle(&world)?;
        let saved = store::read()?;
        let mut sorted: Vec<&Connector> = saved.connectors.iter().collect();
        sorted.sort_by_key(|connector| connector.title().to_lowercase());
        let mut connectors: Vec<Value> = sorted.into_iter().map(|one| connector(one, &world)).collect();
        if crate::workbench::chrome::session_server(&world.home).is_some() {
            connectors.push(chrome(&saved, &world));
        }
        let services: Vec<Value> = definitions::all().iter().map(|one| service(one, &ready)).collect();
        let accounts: Vec<Value> = world
            .accounts()
            .into_iter()
            .map(|known| json!({"provider": known.account.provider, "profileId": known.account.profile_id, "name": known.name}))
            .collect();
        let projects: Vec<Value> =
            world.projects.iter().map(|(project, name)| json!({"id": project.id, "name": name, "path": project.path})).collect();
        Ok(json!({
            "connectors": connectors, "services": services, "accounts": accounts, "projects": projects,
            "importable": own::importables(&saved, &world).len(),
        }))
    })
    .await
}

fn detail(id: &str) -> Result<Value, String> {
    if id == CHROME {
        return Ok(json!({
            "id": id, "tools": [], "toolsAt": null, "url": null, "command": null, "args": [],
            "repository": chat::chrome_entry().and_then(|entry| entry.repository.as_ref()),
        }));
    }
    let saved = store::read()?;
    let connector = saved.find(id).ok_or_else(store::gone)?;
    let read = store::tools(id);
    let tool = |tool: &Value| {
        let title = tool["title"].as_str().or_else(|| tool["annotations"]["title"].as_str());
        json!({
            "name": tool["name"], "title": title, "description": tool["description"].as_str(),
            "reads": gateway::reads(connector, tool), "allowed": gateway::allowed(connector, tool),
        })
    };
    let tools: Vec<Value> = read.iter().flat_map(|read| &read.tools).map(tool).collect();
    let (url, command, args) = match &connector.server {
        Server::Remote { url } => (Some(url), None, Vec::new()),
        Server::Local { command, args } => (None, Some(command), args.clone()),
    };
    let known = mcp_catalogue::identify(command.map(String::as_str), &args, url.map(String::as_str));
    Ok(json!({
        "id": id, "tools": tools, "toolsAt": read.map(|read| read.at), "url": url, "command": command, "args": args,
        "repository": known.and_then(|entry| entry.repository.as_ref()),
    }))
}

async fn connect(new: New, world: &World) -> Result<sign_in::Started, String> {
    let (service, name, agent_name, server, secrets) = match (new.service, new.custom) {
        (Some(id), None) => {
            let service = definitions::find(&id).ok_or("This service is not in the list any more.")?;
            let agent_name = service.agent_name.clone().unwrap_or_else(|| id.clone());
            (Some(id), service.name.clone(), agent_name, service.server.clone(), Secrets::default())
        }
        (None, Some(custom)) => {
            let name = custom.name.trim().to_string();
            if name.is_empty() {
                return Err("Enter a name.".into());
            }
            let server = match (custom.url, custom.command) {
                (Some(url), None) => Server::Remote { url: net::check(&url)?.to_string() },
                (None, Some(command)) if !command.trim().is_empty() => Server::Local { command: command.trim().into(), args: custom.args },
                _ => return Err("Enter a URL or a command.".into()),
            };
            // A name in another script has no letter an agent can call it by.
            let agent_name = Some(store::slug(&name)).filter(|slug| !slug.is_empty()).unwrap_or_else(|| "connector".into());
            (None, name, agent_name, server, Secrets { headers: custom.headers, env: custom.env, ..Secrets::default() })
        }
        _ => return Err("Name a service, or describe a server.".into()),
    };
    let given = new.accounts.into_iter().map(|one| (one.account, of_ids(one.projects, None, world))).collect();
    let label = new.label.map(|label| label.trim().to_string()).filter(|label| !label.is_empty());
    let connector = Connector {
        id: uuid::Uuid::new_v4().simple().to_string(),
        service,
        name,
        labelled: label.is_some(),
        label,
        address: None,
        agent_name,
        server,
        sign_in: Kind::None,
        access: new.access,
        reach: Reach::of(given, new.new_accounts, &accounts(world)),
        state: State::Connected,
        problem: None,
        created_at: chrono::Utc::now().to_rfc3339(),
        trial: None,
    };
    sign_in::connect(connector, secrets, new.sign_in).await
}

async fn import(world: World, keys: Vec<String>) -> Result<(), String> {
    let made = files(move || own::import(&world, &keys)).await?;
    // One that takes longer, because its program is downloaded first, is
    // connected to while the list is already there.
    let checks: Vec<_> = made.into_iter().map(|id| tokio::spawn(async move { upstream::check(&id).await })).collect();
    let _ = tokio::time::timeout(IMPORT_WAITS, futures::future::join_all(checks)).await;
    Ok(())
}

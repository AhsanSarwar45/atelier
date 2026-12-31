//! The MCP servers the providers have of their own: which of them Atelier's
//! chats leave out, and which can be brought over as connectors.
//!
//! No file of a provider is changed. A chat is told what to leave out when its
//! agent starts ([`crate::provider_cli::mcp::Mcp::leave_out`]), and that is
//! kept here as one record per server.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::definitions::{self, Definition, Kind, Server as Reached, SignIn};
use super::reach::{Account, Project, Projects, Reach};
use super::store::{self, Access, Connector, OwnServer, Saved, Secrets, State};
use crate::provider_cli::mcp::{Auth, Mcp, Server};
use crate::provider_cli::{self, CliAdapter, ProviderId, Site};
use crate::workbench::mcp_catalogue;
use crate::workbench::profiles::{self, Profiles, SYSTEM};
use crate::workbench::provider_settings::Scope;

/// The accounts and the projects of this computer.
#[derive(Clone)]
pub struct World {
    pub profiles: Profiles,
    pub home: PathBuf,
    /// Each project with its name.
    pub projects: Vec<(Project, String)>,
}

/// An account that can be given a connector. Its name is none for a provider
/// that has only one.
pub struct Known {
    pub account: Account,
    pub name: Option<String>,
}

pub fn adapter(provider: &str) -> Result<&'static dyn CliAdapter, String> {
    Ok(provider_cli::find(&ProviderId::stored(provider))?)
}

impl World {
    /// This computer as a chat is started on it, which needs no projects.
    pub fn of_chats() -> Result<Self, String> {
        let home = directories::BaseDirs::new().ok_or("This computer has no home folder.")?.home_dir().to_path_buf();
        Ok(Self { profiles: profiles::ambient().ok_or("The folder that holds the accounts could not be found.")?, home, projects: Vec::new() })
    }

    /// The provider with the name of the account: "Provider · Work".
    pub fn title(&self, account: &Account) -> String {
        let provider = adapter(&account.provider).map_or(account.provider.as_str(), |cli| cli.about().name);
        match self.profiles.list(&account.provider).into_iter().find(|one| one.id == account.profile_id) {
            Some(one) => format!("{provider} · {}", one.name),
            None => provider.into(),
        }
    }

    pub fn accounts(&self) -> Vec<Known> {
        let mut all = Vec::new();
        for cli in provider_cli::all() {
            let provider = cli.about().id;
            let profiles = self.profiles.list(provider);
            if profiles.is_empty() {
                all.push(Known { account: Account::new(provider, None), name: None });
            }
            all.extend(profiles.into_iter().map(|one| Known { account: Account::new(provider, Some(&one.id)), name: Some(one.name) }));
        }
        all
    }

    pub fn site(&self, account: &Account, project: Option<&str>) -> Result<Site, String> {
        let (provider, profile) = (account.provider.as_str(), Some(account.profile_id.as_str()));
        Ok(Site {
            scope: match project {
                Some(path) => Scope::Project { path: path.into() },
                None => Scope::Account { profile_id: profile.filter(|id| *id != SYSTEM).map(str::to_string) },
            },
            home: self.home.clone(),
            folder: self.profiles.chat_dir(provider, profile),
            account: self.profiles.account(provider, profile)?,
        })
    }

    pub fn project(&self, id: &str) -> Result<&(Project, String), String> {
        self.projects.iter().find(|(project, _)| project.id == id).ok_or_else(|| "This project is not in Atelier any more.".into())
    }
}

/// Where a chat is: its project, and the folder it works in, which can be a
/// worktree of that project.
#[derive(Clone, Copy, Debug)]
pub struct At<'a> {
    pub project: &'a str,
    pub cwd: &'a str,
}

/// The servers an account brings to its chats.
fn brought(mcp: &dyn Mcp, world: &World, account: &Account, at: Option<At>) -> Vec<Server> {
    world.site(account, at.map(|at| at.cwd)).and_then(|site| mcp.brought(&site)).unwrap_or_default()
}

/// Whether an account's own files can hold a server for one folder.
fn keeps_projects(mcp: &dyn Mcp) -> bool {
    mcp.places(true).iter().any(|place| mcp.in_account(place.source))
}

fn mcp_defined(mcp: &dyn Mcp, world: &World, account: &Account, project: &str) -> Vec<Server> {
    world.site(account, Some(project)).and_then(|site| mcp.defined(&site)).unwrap_or_default()
}

fn host(url: &str) -> Option<String> {
    reqwest::Url::parse(url).ok()?.host_str().map(str::to_lowercase)
}

fn same_address(one: &str, other: &str) -> bool {
    one.trim_end_matches('/') == other.trim_end_matches('/')
}

/// `@acme/mcp@1.2.3` and `acme/mcp:latest` without the version.
pub fn package(word: &str) -> &str {
    let from = usize::from(word.starts_with('@'));
    let end = word[from..].find(['@', ':']).map_or(word.len(), |at| at + from);
    &word[..end]
}

fn is_of_service(server: &Server, service: &Definition) -> bool {
    if let Some(url) = &server.url {
        let Some(own) = host(url) else { return false };
        // A known address is a whole one or a host alone.
        return service.url().into_iter().chain(service.own.urls.iter().map(String::as_str)).any(|known| host(known).as_deref().unwrap_or(known) == own);
    }
    if let Some(command) = &server.command {
        let words = std::iter::once(command).chain(server.args.iter().flatten());
        return words.map(|word| package(word)).any(|word| service.own.packages.iter().any(|known| package(known) == word));
    }
    // One the provider only names, and gives no address of.
    let name = store::slug(&server.name);
    name == store::slug(&service.name) || service.own.names.iter().any(|known| store::slug(known) == name)
}

fn is_copy(server: &Server, connector: &Connector) -> bool {
    if let Some(service) = connector.definition() {
        return is_of_service(server, service);
    }
    match &connector.server {
        Reached::Remote { url } => server.url.as_deref().is_some_and(|own| same_address(own, url)),
        Reached::Local { command, args } => {
            server.command.as_ref() == Some(command) && server.args.as_deref().unwrap_or_default() == args.as_slice()
        }
    }
}

/// The record of one server of a provider.
#[derive(Clone, Copy)]
pub struct Key<'a> {
    pub provider: &'a str,
    pub profile: Option<&'a str>,
    pub project: Option<&'a str>,
    pub source: &'a str,
    pub id: &'a str,
}

impl Key<'_> {
    fn is(&self, own: &OwnServer) -> bool {
        own.provider == self.provider
            && own.profile.as_deref() == self.profile
            && own.project.as_deref() == self.project
            && own.source == self.source
            && own.id == self.id
    }

    pub fn record<'s>(&self, saved: &'s Saved) -> Option<&'s OwnServer> {
        saved.own.iter().find(|own| self.is(own))
    }

    pub fn keep(&self, saved: &mut Saved, on: bool, replaced_by: Option<String>) {
        saved.own.retain(|own| !self.is(own));
        saved.own.push(OwnServer {
            provider: self.provider.into(),
            profile: self.profile.map(str::to_string),
            project: self.project.map(str::to_string),
            source: self.source.into(),
            id: self.id.into(),
            on,
            replaced_by,
        });
    }
}

/// The project a server is kept for, when the account keeps it for one folder.
fn kept_for<'a>(mcp: &dyn Mcp, server: &Server, at: Option<At<'a>>) -> Option<&'a str> {
    let for_folder = !mcp.places(false).iter().any(|place| place.source == server.source)
        && mcp.places(true).iter().any(|place| place.source == server.source);
    at.filter(|_| for_folder).map(|at| at.project)
}

/// Whether a chat's agent can be told to leave this server out.
pub fn switchable(mcp: &dyn Mcp, server: &Server) -> bool {
    mcp.leave_out(&[as_left_out(server)]).is_some()
}

/// The server, with the address of the service when the provider gives none.
fn as_left_out(server: &Server) -> Server {
    let mut server = server.clone();
    if server.url.is_none() && server.command.is_none() {
        server.url = definitions::all().iter().find(|service| is_of_service(&server, service)).and_then(Definition::url).map(str::to_string);
    }
    server
}

/// Record as off each own server of `account` that a connector the account has
/// takes the place of. One the user has switched keeps its switch.
fn settle_account(saved: &mut Saved, world: &World, account: &Account, at: Option<At>) -> bool {
    let Some(mcp) = adapter(&account.provider).ok().and_then(|cli| cli.mcp().yes()) else { return false };
    let given: Vec<Connector> = saved.connectors.iter().filter(|connector| connector.reach.projects(account).is_some()).cloned().collect();
    if given.is_empty() {
        return false;
    }
    let mut changed = false;
    for server in brought(mcp, world, account, at) {
        let key = Key {
            provider: &account.provider,
            profile: Some(&account.profile_id),
            project: kept_for(mcp, &server, at),
            source: server.source,
            id: &server.id,
        };
        if key.record(saved).is_some() || !server.enabled || !switchable(mcp, &server) {
            continue;
        }
        if let Some(connector) = given.iter().find(|connector| is_copy(&server, connector)) {
            key.keep(saved, false, Some(connector.id.clone()));
            changed = true;
        }
    }
    changed
}

/// Settle the accounts themselves.
pub fn settle(world: &World) -> Result<(), String> {
    let accounts: Vec<Account> = world.accounts().into_iter().map(|known| known.account).collect();
    settle_with(|saved| accounts.iter().fold(false, |changed, account| settle_account(saved, world, account, None) || changed))
}

/// Settle what an account brings to a chat there.
pub fn settle_chat(world: &World, account: &Account, at: At) -> Result<(), String> {
    settle_with(|saved| settle_account(saved, world, account, Some(at)))
}

fn settle_with(settle: impl Fn(&mut Saved) -> bool) -> Result<(), String> {
    // Read first: most of the time there is nothing to write.
    if settle(&mut store::read()?) {
        store::change(|saved| {
            settle(saved);
            Ok(())
        })?;
    }
    Ok(())
}

/// What a chat has beside Atelier's connectors, and what it leaves out.
pub struct Chat {
    pub has: Vec<Server>,
    pub left_out: Vec<(Server, Option<String>)>,
    /// What the agent is told, to leave those out.
    pub meta: Option<Value>,
    /// Every name in the provider's files, whether it is on or off there. The
    /// provider keeps the name for itself.
    pub names: HashSet<String>,
}

/// The servers of its own that a chat on `account` has there.
pub fn of_chat(saved: &Saved, world: &World, account: &Account, at: At) -> Chat {
    let mut chat = Chat { has: Vec::new(), left_out: Vec::new(), meta: None, names: HashSet::new() };
    let Some(mcp) = adapter(&account.provider).ok().and_then(|cli| cli.mcp().yes()) else { return chat };
    let own = brought(mcp, world, account, Some(at)).into_iter().map(|server| {
        let project = kept_for(mcp, &server, Some(at));
        (server, Some(account.profile_id.as_str()), project)
    });
    let repository = mcp_defined(mcp, world, account, at.cwd).into_iter().filter(|server| !mcp.in_account(server.source));
    for (server, profile, project) in own.chain(repository.map(|server| (server, None, Some(at.project)))) {
        chat.names.insert(server.id.clone());
        let key = Key { provider: &account.provider, profile, project, source: server.source, id: &server.id };
        match key.record(saved) {
            Some(own) if !own.on && switchable(mcp, &server) => chat.left_out.push((server, own.replaced_by.clone())),
            _ if server.starts_in_a_chat() => chat.has.push(server),
            _ => {}
        }
    }
    if !chat.left_out.is_empty() {
        chat.meta = mcp.leave_out(&chat.left_out.iter().map(|(server, _)| as_left_out(server)).collect::<Vec<_>>());
    }
    chat
}

/// `connectors.own`: a server of an account's own list.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    on: bool,
    switchable: bool,
    replaced_by: Option<Value>,
    importable: bool,
    icon: Option<String>,
}

/// What Atelier adds to the provider's own list of an account's servers.
pub fn shown(saved: &Saved, world: &World, account: &Account) -> Result<BTreeMap<String, Shown>, String> {
    let Some(mcp) = adapter(&account.provider)?.mcp().yes() else { return Ok(BTreeMap::new()) };
    let show = |server: Server| {
        let key = Key { provider: &account.provider, profile: Some(&account.profile_id), project: None, source: server.source, id: &server.id };
        let switchable = switchable(mcp, &server);
        let record = key.record(saved).filter(|_| switchable);
        let shown = Shown {
            on: server.enabled && record.is_none_or(|own| own.on),
            switchable,
            replaced_by: record
                .and_then(|own| saved.find(own.replaced_by.as_deref()?))
                .map(|connector| json!({"id": connector.id, "name": connector.title()})),
            importable: is_defined(mcp, &server) && importable(mcp, saved, key, &server),
            icon: catalogue(&server).1,
        };
        (format!("{}/{}", server.source, server.id), shown)
    };
    Ok(mcp.brought(&world.site(account, None)?)?.into_iter().map(show).collect())
}

fn is_defined(mcp: &dyn Mcp, server: &Server) -> bool {
    mcp.places(false).iter().any(|place| place.source == server.source)
}

/// Switch a server of an account's own, in Atelier's chats alone.
pub fn switch(world: &World, account: &Account, source: &str, id: &str, on: bool) -> Result<(), String> {
    let cli = adapter(&account.provider)?;
    let mcp = cli.mcp().or_refuse()?;
    let site = world.site(account, None)?;
    let server = mcp.brought(&site)?.into_iter().find(|server| server.source == source && server.id == id);
    let server = server.ok_or_else(|| format!("This account has no server called {id} any more."))?;
    if !switchable(mcp, &server) {
        return Err(cannot_leave_out(cli));
    }
    // One the provider's own settings switch off comes on only there.
    if on && !server.enabled {
        mcp.switch(&site, source, id, true)?;
    }
    store::change(|saved| {
        Key { provider: &account.provider, profile: Some(&account.profile_id), project: None, source, id }.keep(saved, on, None);
        Ok(())
    })
}

fn cannot_leave_out(cli: &dyn CliAdapter) -> String {
    format!("{} cannot leave this server out of a chat.", cli.about().cli_name)
}

/// `connectors.repository`: a server a file of a project defines.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InRepository {
    provider: String,
    source: &'static str,
    id: String,
    name: String,
    icon: Option<String>,
    file: String,
    runs: &'static str,
    url: Option<String>,
    command: Option<String>,
    args: Vec<String>,
    on: bool,
    switchable: bool,
}

/// The accounts a provider can read a project on: a server its file defines is
/// approved by each account for itself.
fn accounts_of(world: &World, provider: &str) -> Vec<Account> {
    world.accounts().into_iter().map(|known| known.account).filter(|account| account.provider == provider).collect()
}

/// The servers of a project for each provider that reads its files, with those
/// an account keeps for the folder.
pub fn repository(saved: &Saved, world: &World, project: &Project) -> Vec<InRepository> {
    let mut rows: Vec<InRepository> = Vec::new();
    for cli in provider_cli::all() {
        let (Some(mcp), provider) = (cli.mcp().yes(), cli.about().id) else { continue };
        for account in accounts_of(world, provider) {
            for server in mcp_defined(mcp, world, &account, &project.path) {
                if let Some(row) = rows.iter_mut().find(|row| row.provider == provider && row.source == server.source && row.id == server.id) {
                    row.on |= server.starts_in_a_chat() && record_on(saved, mcp, &account, project, &server);
                    continue;
                }
                let named = catalogue(&server);
                rows.push(InRepository {
                    provider: provider.into(),
                    source: server.source,
                    name: named.0,
                    icon: named.1,
                    file: file_name(&server.path, Path::new(&project.path), &world.home),
                    runs: if server.is_remote() { "remote" } else { "computer" },
                    on: server.starts_in_a_chat() && record_on(saved, mcp, &account, project, &server),
                    switchable: switchable(mcp, &server),
                    id: server.id,
                    url: server.url,
                    command: server.command,
                    args: server.args.unwrap_or_default(),
                });
            }
        }
    }
    rows
}

fn record_on(saved: &Saved, mcp: &dyn Mcp, account: &Account, project: &Project, server: &Server) -> bool {
    repository_key(mcp, account, project, server.source, &server.id).record(saved).is_none_or(|own| own.on)
}

fn repository_key<'a>(mcp: &dyn Mcp, account: &'a Account, project: &'a Project, source: &'a str, id: &'a str) -> Key<'a> {
    let profile = mcp.in_account(source).then_some(account.profile_id.as_str());
    Key { provider: &account.provider, profile, project: Some(&project.path), source, id }
}

fn file_name(path: &Path, project: &Path, home: &Path) -> String {
    match (path.strip_prefix(project), path.strip_prefix(home)) {
        (Ok(inside), _) => inside.display().to_string(),
        (_, Ok(inside)) => format!("~/{}", inside.display()),
        _ => path.display().to_string(),
    }
}

/// Switch a server a project's file defines, for every account of the provider.
/// One that the provider's own settings switch off comes on there too.
pub fn switch_in_repository(world: &World, project: &Project, provider: &str, source: &str, id: &str, on: bool) -> Result<(), String> {
    let cli = adapter(provider)?;
    let mcp = cli.mcp().or_refuse()?;
    let mut keys = Vec::new();
    for account in accounts_of(world, provider) {
        let site = world.site(&account, Some(&project.path))?;
        let Some(server) = mcp.defined(&site)?.into_iter().find(|server| server.source == source && server.id == id) else { continue };
        if !switchable(mcp, &server) {
            return Err(cannot_leave_out(cli));
        }
        if on && !server.starts_in_a_chat() {
            mcp.switch(&site, source, id, true)?;
        }
        keys.push(account);
    }
    if keys.is_empty() {
        return Err(format!("{id} is not in this project any more."));
    }
    store::change(|saved| {
        for account in &keys {
            repository_key(mcp, account, project, source, id).keep(saved, on, None);
        }
        Ok(())
    })
}

/// Whether a file of the repository defines it, rather than the account.
pub fn in_repository(account: &Account, server: &Server) -> bool {
    let Some(mcp) = adapter(&account.provider).ok().and_then(|cli| cli.mcp().yes()) else { return false };
    // A plugin's server has a source that is no such place.
    mcp.places(true).iter().any(|place| place.source == server.source) && !mcp.in_account(server.source)
}

/// Whether the provider has no sign-in for a server that takes one.
pub fn needs_sign_in(server: &Server) -> bool {
    let authorized = server.headers.iter().flat_map(|headers| headers.keys()).any(|name| name.eq_ignore_ascii_case("authorization"));
    !authorized && server.auth.is_some_and(|auth| auth != Auth::SignedIn)
}

/// What a person would call a server, and its icon.
pub fn catalogue(server: &Server) -> (String, Option<String>) {
    if let Some(service) = service_of(server) {
        return (service.name.clone(), service.icon.clone());
    }
    let args = server.args.clone().unwrap_or_default();
    match mcp_catalogue::identify(server.command.as_deref(), &args, server.url.as_deref()) {
        Some(entry) => (entry.title.clone(), entry.icon.clone()),
        None => (server.name.clone(), None),
    }
}

fn service_of(server: &Server) -> Option<&'static Definition> {
    definitions::all().iter().find(|service| is_of_service(server, service))
}

/// The keys of an entry that a connector takes over. One with any other key
/// would not work the same.
const TAKEN: [&str; 14] = [
    "type", "command", "args", "env", "url", "serverUrl", "headers", "http_headers", "enabled", "disabled", "timeout",
    "startup_timeout_sec", "tool_timeout_sec", "description",
];

/// Whether a server is offered for import. One a connector has taken the place
/// of is in Atelier already, and one that cannot be left out would be in a chat
/// twice.
fn importable(mcp: &dyn Mcp, saved: &Saved, key: Key, server: &Server) -> bool {
    can_be_connector(server) && server.enabled && key.record(saved).is_none_or(|own| own.on) && switchable(mcp, server)
}

/// Whether a server can become a connector as its entry is.
fn can_be_connector(server: &Server) -> bool {
    let known = server.config.as_object().is_some_and(|entry| entry.keys().all(|key| TAKEN.contains(&key.as_str())));
    let reached = match (&server.command, &server.url) {
        (Some(_), None) => server.transport == "stdio",
        (None, Some(url)) => server.transport == "http" && super::net::check(url).is_ok(),
        _ => false,
    };
    // A variable is filled in by the provider, from a place only it knows.
    known && reached && !server.config.to_string().contains("${")
}

fn texts(map: &Option<serde_json::Map<String, Value>>) -> BTreeMap<String, String> {
    let text = |value: &Value| value.as_str().map_or_else(|| value.to_string(), str::to_string);
    map.iter().flatten().map(|(name, value)| (name.clone(), text(value))).collect()
}

/// One server as several accounts have it.
pub struct Found {
    pub key: String,
    server: Server,
    service: Option<&'static Definition>,
    /// The account, and the folder it keeps the server for.
    copies: Vec<(Known, Option<Project>, Server)>,
}

impl Found {
    fn needs_sign_in(&self) -> bool {
        match self.service {
            Some(service) => !service.sign_in.iter().any(|way| way.kind() == Kind::None),
            None => self.server.is_remote() && self.server.headers.is_none(),
        }
    }

    pub fn row(&self) -> Value {
        let (name, icon) = catalogue(&self.server);
        let copies: Vec<Value> = self
            .copies
            .iter()
            .map(|(known, _, server)| {
                json!({"provider": known.account.provider, "profileId": known.account.profile_id, "name": known.name,
                    "source": server.source, "id": server.id})
            })
            .collect();
        json!({
            "key": self.key, "name": name, "icon": icon, "service": self.service.map(|service| &service.id),
            "runs": if self.server.is_remote() { "remote" } else { "computer" },
            "needsSignIn": self.needs_sign_in(), "copies": copies,
        })
    }
}

/// The servers of the accounts that can become connectors, one for every way a
/// server is started, with all its copies.
pub fn importables(saved: &Saved, world: &World) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    for known in world.accounts() {
        let Some(mcp) = adapter(&known.account.provider).ok().and_then(|cli| cli.mcp().yes()) else { continue };
        let mut servers: Vec<(Server, Option<Project>)> =
            world.site(&known.account, None).and_then(|site| mcp.defined(&site)).unwrap_or_default().into_iter().map(|server| (server, None)).collect();
        if keeps_projects(mcp) {
            for (project, _) in &world.projects {
                let kept = mcp_defined(mcp, world, &known.account, &project.path).into_iter().filter(|server| mcp.in_account(server.source));
                servers.extend(kept.map(|server| (server, Some(project.clone()))));
            }
        }
        for (server, project) in servers {
            let key = Key {
                provider: &known.account.provider,
                profile: Some(&known.account.profile_id),
                project: project.as_ref().map(|project| project.path.as_str()),
                source: server.source,
                id: &server.id,
            };
            if !importable(mcp, saved, key, &server) {
                continue;
            }
            let copy = (Known { account: known.account.clone(), name: known.name.clone() }, project, server);
            let same = same_key(&copy.2);
            match found.iter_mut().find(|found| found.key == same) {
                Some(found) => found.copies.push(copy),
                None => {
                    // With a key of its own in it, or at another address of the
                    // service, it works as it is.
                    let bare = copy.2.headers.is_none();
                    let at = |service: &&Definition| copy.2.url.as_deref().zip(service.url()).is_some_and(|(own, url)| same_address(own, url));
                    let service = service_of(&copy.2).filter(|service| bare && at(service));
                    found.push(Found { key: same, server: copy.2.clone(), service, copies: vec![copy] });
                }
            }
        }
    }
    found
}

/// The same for two entries that start the same server with the same sign-in.
fn same_key(server: &Server) -> String {
    let start = match &server.url {
        Some(url) => json!([url.trim_end_matches('/'), texts(&server.headers)]),
        None => json!([server.command, server.args, texts(&server.env)]),
    };
    let digest = Sha256::digest(start.to_string().as_bytes());
    digest.iter().take(12).map(|byte| format!("{byte:02x}")).collect()
}

/// Make a connector of each of `keys`, for the accounts that have a copy, and
/// leave the copies out of Atelier's chats. Answers the ids that are to be
/// connected to for the first time.
pub fn import(world: &World, keys: &[String]) -> Result<Vec<String>, String> {
    let known: Vec<Account> = world.accounts().into_iter().map(|known| known.account).collect();
    let mut made = Vec::new();
    for found in importables(&store::read()?, world).into_iter().filter(|found| keys.contains(&found.key)) {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let mut reach = Reach::of(Vec::new(), false, &known);
        for (one, project, _) in &found.copies {
            let everywhere = reach.projects(&one.account).is_some_and(|projects| matches!(projects, Projects::AllBut(_)));
            match project {
                None => reach.set_account(&one.account, Some(Projects::all())),
                Some(project) if !everywhere => reach.set_project(project, true, Some(&one.account), &known),
                Some(_) => {}
            }
        }
        let secrets = Secrets { headers: texts(&found.server.headers), env: texts(&found.server.env), ..Secrets::default() };
        let (name, _) = catalogue(&found.server);
        let needs_sign_in = found.needs_sign_in();
        let connector = Connector {
            id: id.clone(),
            service: found.service.map(|service| service.id.clone()),
            name: found.service.map_or(name, |service| service.name.clone()),
            label: None,
            labelled: false,
            address: None,
            agent_name: found.server.id.clone(),
            server: match (found.service, &found.server.url) {
                (Some(service), _) => service.server.clone(),
                (None, Some(url)) => Reached::Remote { url: url.clone() },
                (None, None) => {
                    Reached::Local { command: found.server.command.clone().unwrap_or_default(), args: found.server.args.clone().unwrap_or_default() }
                }
            },
            sign_in: found.service.and_then(|service| service.sign_in.first()).map(SignIn::kind).unwrap_or_default(),
            // What it could do before, it can do still.
            access: Access::Write,
            reach,
            state: if needs_sign_in { State::SignedOut } else { State::Connected },
            problem: needs_sign_in.then(|| "Not signed in".into()),
            created_at: chrono::Utc::now().to_rfc3339(),
            trial: None,
        };
        store::save_secrets(&id, &secrets)?;
        store::change(|saved| {
            let mut connector = connector;
            connector.label = saved.free_label(&connector);
            connector.agent_name = saved.free_agent_name(&connector.agent_name, None);
            for (one, project, server) in &found.copies {
                let key = Key {
                    provider: &one.account.provider,
                    profile: Some(&one.account.profile_id),
                    project: project.as_ref().map(|project| project.path.as_str()),
                    source: server.source,
                    id: &server.id,
                };
                key.keep(saved, false, Some(connector.id.clone()));
            }
            saved.connectors.push(connector);
            Ok(())
        })?;
        made.push(id);
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_is_known_with_any_version() {
        assert_eq!(package("@acme/mcp@1.2.3"), "@acme/mcp");
        assert_eq!(package("ghcr.io/acme/mcp:latest"), "ghcr.io/acme/mcp");
        assert_eq!(package("slack-mcp-server"), "slack-mcp-server");
        assert_eq!(package("@acme/mcp"), "@acme/mcp");
    }
}

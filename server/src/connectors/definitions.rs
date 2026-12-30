//! The services Atelier knows: one JSON file each in `definitions/`, with the
//! service's icon beside it. A new service is a new file.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

use base64::Engine;
use rust_embed::Embed;
use serde::Deserialize;

/// A folder with more definitions, read when the server starts. One with the
/// id of a bundled service takes its place.
const FOLDER_ENV: &str = "ATELIER_CONNECTOR_DEFINITIONS";

#[derive(Embed)]
#[folder = "src/connectors/definitions/"]
#[include = "*.json"]
#[include = "*.svg"]
struct Bundled;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Definition {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Other words to find it by.
    #[serde(default)]
    pub words: Vec<String>,
    pub server: Server,
    /// The ways to sign in, the usual one first.
    pub sign_in: Vec<SignIn>,
    /// How to tell whose sign-in it is.
    #[serde(default)]
    pub who: Option<Who>,
    /// Tools that only read, for a service that does not mark them.
    #[serde(default)]
    pub read_tools: Vec<String>,
    /// What agents call it, when that is not the id.
    #[serde(default)]
    pub agent_name: Option<String>,
    #[serde(default)]
    pub own: Own,
    #[serde(skip)]
    pub icon: Option<String>,
}

/// How a server is reached: at an address, or by a command on this computer.
#[derive(Clone, Debug, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum Server {
    Remote {
        url: String,
    },
    Local {
        command: String,
        #[serde(default)]
        args: Vec<String>,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum SignIn {
    /// The service's own sign-in page.
    Oauth {
        /// The scopes to ask for. The service's own list when empty.
        #[serde(default)]
        scopes: Vec<String>,
        #[serde(default)]
        authorize_params: BTreeMap<String, String>,
        #[serde(default = "yes")]
        pkce: bool,
        #[serde(default)]
        app: Option<App>,
    },
    /// A token the user makes at the service.
    Key {
        label: String,
        #[serde(default)]
        page: Option<String>,
        #[serde(default = "authorization")]
        header: String,
        #[serde(default = "bearer")]
        prefix: String,
    },
    /// A command that prints the token of a program that is signed in.
    Program { name: String, command: Vec<String> },
    None,
}

fn yes() -> bool {
    true
}

fn authorization() -> String {
    "Authorization".into()
}

fn bearer() -> String {
    "Bearer ".into()
}

/// An OAuth app the user makes at a service that registers no client by itself.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct App {
    pub page: String,
    #[serde(default)]
    pub client_secret: bool,
    /// The redirect URLs to enter there, when not the exact one.
    #[serde(default)]
    pub redirects: Vec<String>,
    /// Services with the same word here use one app.
    #[serde(default)]
    pub shared: Option<String>,
}

/// JSON pointers to the name and the address of a sign-in, in the token answer
/// or in what an address answers.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Who {
    /// `token` when the token answer has it.
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    pub name: String,
    #[serde(default)]
    pub address: Option<String>,
}

/// What recognises an account's own copy of the service.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Own {
    pub names: Vec<String>,
    pub packages: Vec<String>,
    pub urls: Vec<String>,
}

impl SignIn {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Oauth { .. } => Kind::Oauth,
            Self::Key { .. } => Kind::Key,
            Self::Program { .. } => Kind::Program,
            Self::None => Kind::None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Oauth,
    Key,
    Program,
    #[default]
    None,
}

impl Definition {
    pub fn way(&self, kind: Kind) -> Option<&SignIn> {
        self.sign_in.iter().find(|way| way.kind() == kind)
    }

    pub fn url(&self) -> Option<&str> {
        match &self.server {
            Server::Remote { url } => Some(url),
            Server::Local { .. } => None,
        }
    }

    /// Where the client ID of its OAuth app is kept.
    pub fn app_key(&self) -> Option<String> {
        self.sign_in.iter().find_map(|way| match way {
            SignIn::Oauth { app: Some(app), .. } => Some(app.shared.clone().unwrap_or_else(|| self.id.clone())),
            _ => None,
        })
    }
}

pub fn icon(svg: &[u8]) -> String {
    format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(svg))
}

/// The icon of a service that has no file of its own: the first letter of its name.
fn letter(name: &str) -> String {
    let letter = name.chars().find(|c| c.is_alphanumeric()).unwrap_or('?').to_uppercase();
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><path fill="#fff" d="M0 0h32v32H0z"/><text x="16" y="22" text-anchor="middle" font-family="system-ui,sans-serif" font-size="17" font-weight="600" fill="#27272a">{letter}</text></svg>"##
    );
    icon(svg.as_bytes())
}

fn read(json: &[u8], svg: Option<&[u8]>) -> Result<Definition, String> {
    let mut definition: Definition = serde_json::from_slice(json).map_err(|error| error.to_string())?;
    definition.icon = Some(svg.map_or_else(|| letter(&definition.name), icon));
    Ok(definition)
}

fn from_folder(folder: &Path) -> Vec<Definition> {
    let Ok(files) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut found = Vec::new();
    for path in files.flatten().map(|file| file.path()).filter(|path| path.extension().is_some_and(|ending| ending == "json")) {
        let svg = std::fs::read(path.with_extension("svg")).ok();
        match std::fs::read(&path).map_err(|error| error.to_string()).and_then(|json| read(&json, svg.as_deref())) {
            Ok(definition) => found.push(definition),
            Err(error) => tracing::warn!(path = %path.display(), %error, "Could not read a connector definition"),
        }
    }
    found
}

/// Every service, by name.
pub fn all() -> &'static [Definition] {
    static ALL: OnceLock<Vec<Definition>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all: Vec<Definition> = Bundled::iter()
            .filter(|name| name.ends_with(".json"))
            .filter_map(|name| {
                let svg = Bundled::get(&name.replace(".json", ".svg")).map(|file| file.data);
                read(&Bundled::get(&name)?.data, svg.as_deref())
                    .inspect_err(|error| tracing::error!(%name, %error, "A bundled connector definition does not read"))
                    .ok()
            })
            .collect();
        for added in std::env::var_os(FOLDER_ENV).map(|folder| from_folder(Path::new(&folder))).unwrap_or_default() {
            all.retain(|known| known.id != added.id);
            all.push(added);
        }
        all.sort_by_key(|definition| definition.name.to_lowercase());
        all
    })
}

pub fn find(id: &str) -> Option<&'static Definition> {
    all().iter().find(|definition| definition.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A definition that does not read is left out of the list with only a log
    /// line, so a file added with a mistake in it fails here.
    #[test]
    fn every_bundled_definition_reads_and_can_be_connected() {
        let files = Bundled::iter().filter(|name| name.ends_with(".json"));
        for name in files {
            let definition = read(&Bundled::get(&name).unwrap().data, None).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(format!("{}.json", definition.id), name);
            assert!(!definition.sign_in.is_empty(), "{name} has no way to sign in");
            if let Some(url) = definition.url() {
                super::super::net::check(url).unwrap_or_else(|error| panic!("{name}: {error}"));
            }
        }
    }
}

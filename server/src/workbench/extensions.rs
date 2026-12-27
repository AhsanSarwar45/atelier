//! What one account or one project loads beyond its settings: the plugins and
//! the marketplaces they come from.
//!
//! Skills, subagents, hooks, output styles and rules are files, and the Agent
//! files screen lists and edits them. Every change here answers with what the
//! provider's program said and the lists as they now read.

use serde::Serialize;
use serde_json::Value;

use crate::provider_cli::plugins::{Kinds, Marketplaces, Origin, Outcome, Plugins};
use crate::provider_cli::{CliAdapter, Site};

/// One change to an account's or a project's plugins.
#[derive(Clone, Copy, Debug)]
pub enum Change<'a> {
    Switch { id: &'a str, on: bool },
    Install { id: &'a str },
    Uninstall { id: &'a str },
    InstallOffered { id: &'a str, from: Origin<'a> },
    AddMarketplace { source: &'a str },
    RemoveMarketplace { name: &'a str },
}

#[derive(Serialize)]
struct Changed {
    #[serde(flatten)]
    outcome: Outcome,
    #[serde(flatten)]
    now: Kinds,
}

fn plugins(cli: &dyn CliAdapter) -> Result<&'static dyn Plugins, String> {
    cli.plugins().or_refuse()
}

fn marketplaces(cli: &dyn CliAdapter) -> Result<&'static dyn Marketplaces, String> {
    cli.plugins().and(|plugins| plugins.marketplaces()).or_refuse()
}

/// Every kind the provider has there, each with what is there now.
pub async fn list(cli: &dyn CliAdapter, site: &Site) -> Result<Value, String> {
    wire(plugins(cli)?.kinds(site).await?)
}

pub async fn change(cli: &dyn CliAdapter, site: &Site, change: Change<'_>) -> Result<Value, String> {
    let outcome = match change {
        Change::Switch { id, on } => plugins(cli)?.switch(site, id, on).await?,
        Change::Install { id } => plugins(cli)?.install(site, id).await?,
        Change::Uninstall { id } => plugins(cli)?.uninstall(site, id).await?,
        Change::InstallOffered { id, from } => plugins(cli)?.install_offered(site, id, from).await?,
        Change::AddMarketplace { source } => marketplaces(cli)?.add(site, source).await?,
        Change::RemoveMarketplace { name } => marketplaces(cli)?.remove(site, name).await?,
    };
    wire(Changed { outcome, now: plugins(cli)?.kinds(site).await? })
}

/// What could be installed there.
pub async fn browse(cli: &dyn CliAdapter, site: &Site) -> Result<Value, String> {
    wire(plugins(cli)?.browse(site).await?)
}

pub async fn detail(cli: &dyn CliAdapter, site: &Site, id: &str) -> Result<Value, String> {
    wire(plugins(cli)?.detail(site, id).await?)
}

fn wire(answer: impl Serialize) -> Result<Value, String> {
    serde_json::to_value(answer).map_err(|e| e.to_string())
}

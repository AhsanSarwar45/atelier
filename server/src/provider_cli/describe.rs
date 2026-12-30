//! A provider as the screens read it: a row of `providers.list`.

use std::path::Path;

use serde_json::{json, Map, Value};

use super::capabilities::{Controls, Settings};
use super::files::SettingsOf;
use super::support::Support;
use super::CliAdapter;

/// What `providers.list` answers.
pub async fn list() -> Value {
    let rows = futures::future::join_all(super::all().iter().map(|cli| described(*cli))).await;
    json!({ "providers": rows, "makers": super::publishers::all(), "programs": programs() })
}

/// What the screens call a command that runs a provider's own program.
fn programs() -> Vec<Value> {
    let named = |cli: &&'static dyn CliAdapter| {
        let about = cli.about();
        let program = about.program.as_ref()?;
        Some(json!({ "program": program.name, "name": about.name, "kind": program.ran.kind, "says": program.ran.says }))
    };
    super::all().iter().filter_map(named).collect()
}

async fn described(cli: &'static dyn CliAdapter) -> Value {
    let about = cli.about();
    let now = cli.availability().await;
    let mut row = json!({
        "provider": about.id,
        "name": about.name,
        "cliName": about.cli_name,
        "available": now.available,
        "path": now.path,
        "adapterPath": now.adapter,
        "availabilityReason": now.reason,
        "installUrl": about.install_page,
        "icon": about.icon,
        "hue": about.hue,
        "badge": about.badge,
        "aliases": about.aliases,
        "startMode": cli.modes().start,
        "modes": cli.modes().known,
        "can": can(cli),
        "models": now.models,
    });
    if let Some(name) = settings_name(cli) {
        row["settingsName"] = name.into();
    }
    row
}

/// The name of the provider's settings page, where it is not its program's.
fn settings_name(cli: &dyn CliAdapter) -> Option<&'static str> {
    cli.settings().yes().map(|settings| settings.page()).filter(|page| *page != cli.about().cli_name)
}

/// Every ability of a provider: `true`, or the sentence that says why not.
pub fn can(cli: &dyn CliAdapter) -> Value {
    // Taken apart, so that a new control does not compile until it is here.
    // Two are not: the user is never offered `stop_main` by itself, and a plan
    // is answered the same way wherever its answer goes.
    let Controls { steer, stop_main: _, stop_subagent, context_breakdown, always_allow, plan_by_message: _ } = cli.controls();
    let answers = [
        ("accounts", said(cli.accounts())),
        ("severalAccounts", said(cli.accounts().and(|accounts| accounts.several()))),
        ("usage", said(cli.usage())),
        ("usageLimits", said(cli.usage().and(|usage| usage.limits()))),
        ("usageBreakdown", said(cli.usage().and(|usage| usage.breakdown()))),
        ("usageReset", said(cli.usage().and(|usage| usage.reset()))),
        ("defaults", said(cli.defaults())),
        ("settings", said(cli.settings())),
        ("projectSettings", said(project_settings(cli))),
        ("mcp", said(cli.mcp())),
        ("mcpSignIn", said(cli.mcp().and(|mcp| mcp.sign_in()))),
        ("plugins", said(cli.plugins())),
        ("marketplaces", said(cli.plugins().and(|plugins| plugins.marketplaces()))),
        ("agentFiles", said(cli.agent_files())),
        ("importChats", said(cli.records())),
        ("openInTerminal", said(cli.terminal_chats())),
        ("steer", said(steer)),
        ("stopSubagent", said(stop_subagent)),
        ("contextBreakdown", said(context_breakdown)),
        ("alwaysAllow", said(always_allow)),
        ("shortRuns", said(cli.one_shot())),
        ("updates", said(cli.releases())),
    ];
    Value::Object(answers.into_iter().map(|(ability, answer)| (ability.to_string(), answer)).collect::<Map<_, _>>())
}

/// Whether the provider's settings page has something to set for one project:
/// settings, MCP servers or plugins.
fn project_settings(cli: &dyn CliAdapter) -> Support<dyn Settings> {
    cli.settings().and(|settings| {
        let of_project = !settings.files(SettingsOf::Project(Path::new("/"))).is_empty()
            || cli.mcp().yes().is_some_and(|mcp| !mcp.places(true).is_empty())
            || cli.plugins().yes().is_some();
        if of_project { Support::Yes(settings) } else { Support::No("These settings are for an account, not for a project.") }
    })
}

fn said<T: ?Sized>(answer: Support<T>) -> Value {
    match answer {
        Support::Yes(_) => Value::Bool(true),
        Support::No(why) => why.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests of the screens read this file instead of a server.
    #[tokio::test]
    async fn the_answer_the_screens_are_tested_with_is_the_real_one() {
        let recorded: Value = serde_json::from_str(include_str!("../../tests/fixtures/providers.json")).unwrap();
        let mut answer = list().await;
        for row in answer["providers"].as_array_mut().unwrap() {
            // What is installed here is not what is installed there.
            row["available"] = false.into();
            row["models"] = json!([]);
            for found in ["path", "adapterPath", "availabilityReason"] {
                row[found] = Value::Null;
            }
        }
        let written = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/providers.json");
        if answer != recorded {
            std::fs::write(&written, format!("{answer:#}\n")).unwrap();
        }
        assert!(answer == recorded, "tests/fixtures/providers.json is out of date: copy {} over it", written.display());
    }

    #[tokio::test]
    async fn a_settings_page_is_named_when_the_program_has_another_name() {
        for cli in crate::provider_cli::all() {
            let row = described(*cli).await;
            let shown = row.get("settingsName").unwrap_or(&row["cliName"]);
            if let Some(settings) = cli.settings().yes() {
                assert_eq!(shown, settings.page());
            } else {
                assert_eq!(row.get("settingsName"), None);
            }
        }
    }
}

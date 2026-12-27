//! Keeps every model list on the provider CLIs installed now.
//!
//! A provider's models come from its CLI, and a CLI can change at any time:
//! updated here, in a terminal, or by itself. So this watches the installed
//! programs rather than the ways of updating them. When one changes, every
//! window is told to read the lists again, a stopped chat on screen is asked
//! for afresh, and connected chats are reconnected, each once its turn has
//! ended.

use std::collections::HashMap;
use std::time::Duration;

use super::WorkbenchState;
use crate::provider_cli::{self, CliAdapter};
use crate::workbench::provider_build;

/// How often the installed programs are looked at: a file's size and time.
const LOOK: Duration = Duration::from_secs(2);

pub fn watch(state: WorkbenchState) {
    tokio::spawn(async move {
        let mut watched = HashMap::new();
        for cli in provider_cli::all() {
            watched.insert(cli.provider(), Watched::new(provider_build::current(cli.provider())));
        }
        loop {
            tokio::select! {
                () = tokio::time::sleep(LOOK) => {}
                () = provider_cli::releases::an_update_finished() => {}
            }
            for cli in provider_cli::all() {
                // The program is being replaced; its end is told above.
                if provider_cli::releases::is_updating(cli.provider()) {
                    continue;
                }
                let found = provider_build::current(cli.provider());
                if found.is_none() {
                    // It may have moved, so look for it again next time.
                    crate::routes::forget_tool(cli.tool());
                }
                let Some(build) = watched.get_mut(cli.provider()).and_then(|seen| seen.look(found)) else { continue };
                follow(&state, *cli, &build).await;
            }
        }
    });
}

/// What was last seen of one CLI.
struct Watched {
    /// The build the lists are on.
    settled: Option<String>,
    /// A build seen once. An installer can write a program in several steps.
    arriving: Option<String>,
}

/// The build installed now, and whether it was not the one before.
struct Installed {
    build: String,
    changed: bool,
}

impl Watched {
    fn new(settled: Option<String>) -> Self {
        Self { settled, arriving: None }
    }

    /// The installed build, once two looks in a row have found it. Nothing
    /// while the CLI is missing: an installer removes the old one first.
    fn look(&mut self, found: Option<String>) -> Option<Installed> {
        let build = found?;
        if self.settled.as_ref() == Some(&build) {
            self.arriving = None;
            return Some(Installed { build, changed: false });
        }
        if self.arriving.as_ref() != Some(&build) {
            self.arriving = Some(build);
            return None;
        }
        self.arriving = None;
        self.settled = Some(build.clone());
        Some(Installed { build, changed: true })
    }
}

async fn follow(state: &WorkbenchState, cli: &'static dyn CliAdapter, installed: &Installed) {
    let (provider, registry) = (cli.provider(), &state.registry);
    let database = registry.database();
    let on_screen = database.watched_sessions();
    if installed.changed {
        tracing::info!(provider, "the provider's CLI changed");
        if let Err(error) = database.record_change("models", provider.to_string(), None).await {
            tracing::warn!(provider, %error, "could not tell the windows that a CLI changed");
        }
        for id in &on_screen {
            if registry.has_driver(id).await {
                continue;
            }
            if let Ok(Some(session)) = database.get_session(id.clone()).await {
                if session.provider == provider {
                    super::ask_provider_for_menu(database, &session);
                }
            }
        }
    }
    // Every look, not only on a change: an agent that was starting while the
    // CLI was replaced is found here too.
    registry.reload_onto_build(provider, &installed.build, &on_screen).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_counts_once_it_has_been_seen_twice() {
        let mut seen = Watched::new(Some("old".into()));
        let mut look = |found: Option<&str>| seen.look(found.map(str::to_string)).map(|now| (now.build, now.changed));
        assert_eq!(look(Some("old")), Some(("old".into(), false)));
        assert_eq!(look(None), None, "a missing CLI is not a change");
        assert_eq!(look(Some("half")), None);
        assert_eq!(look(Some("new")), None);
        assert_eq!(look(Some("new")), Some(("new".into(), true)));
        assert_eq!(look(Some("new")), Some(("new".into(), false)), "a change is told once");
    }
}

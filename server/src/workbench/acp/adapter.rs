//! Find the ACP programs a release ships, and start a provider's agent.

use std::path::{Path, PathBuf};

use crate::launch::{acp_agent, AcpAgent, Purpose};
use crate::provider_cli::launch::{AgentProcess, Ask, Bundled};
use crate::provider_cli::{self, installed_at, Account, Availability, CliAdapter, Refusal, Run};
use crate::workbench::repository_trust::Cleared;

/// The file a release ships it in.
pub fn executable_name(bundled: &Bundled) -> String {
    format!("{}-acp{}", bundled.name, std::env::consts::EXE_SUFFIX)
}

fn env_name(bundled: &Bundled) -> String {
    format!("ATELIER_ACP_{}_PATH", bundled.name.to_ascii_uppercase())
}

pub fn bundled_beside(program: &Path, bundled: &Bundled) -> Option<PathBuf> {
    let directory = program.parent()?;
    let name = executable_name(bundled);
    [
        directory.join("atelier-adapters").join(&name),
        directory
            .parent()
            .map(|prefix| prefix.join("libexec").join("atelier-adapters").join(&name))
            .unwrap_or_default(),
        directory
            .parent()
            .map(|prefix| prefix.join("bin").join("atelier-adapters").join(&name))
            .unwrap_or_default(),
        directory
            .parent()
            .map(|prefix| {
                prefix
                    .join("lib")
                    .join("atelier")
                    .join("atelier-adapters")
                    .join(&name)
            })
            .unwrap_or_default(),
        directory.join("adapters").join(&name),
        directory.join(&name),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file())
}

pub fn find(bundled: &Bundled) -> Option<PathBuf> {
    std::env::var_os(env_name(bundled))
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|program| bundled_beside(&program, bundled))
        })
}

/// The folder the bundled programs are in, which an update of Atelier replaces.
pub fn folder() -> Option<PathBuf> {
    let program = provider_cli::all().iter().find_map(|cli| find(cli.bundled()?))?;
    program.parent().map(Path::to_path_buf)
}

/// What starts this provider's agent, and which process is the agent.
/// `installed` is the user's own program.
fn run_with(
    cli: &'static dyn CliAdapter,
    bundled: Option<PathBuf>,
    installed: Option<&Path>,
    model: Option<&str>,
    mode: Option<&str>,
) -> Result<(Run, AgentProcess), String> {
    let launch = cli.launch(&Ask { program: installed, model, mode })?;
    let mut run = match bundled {
        Some(program) => Run::of(cli, program),
        None => Run::own(cli, installed.ok_or_else(|| format!("{} is not installed.", cli.about().name))?)?,
    };
    run.args(launch.args).env(super::super::external::OWNER_ENV, super::super::external::owner_token());
    for (name, value) in launch.env {
        run.env(name, value);
    }
    Ok((run, launch.agent))
}

/// The agent of a provider, as this account. The bundled program is what
/// speaks ACP; it is pinned, because that is part of the wire contract. What
/// it drives is the user's own program, which the user keeps current.
pub async fn agent(
    cleared: &Cleared,
    model: Option<&str>,
    mode: Option<&str>,
    account: &Account,
    environment: &[(&str, String)],
) -> Result<AcpAgent, Refusal> {
    let cli = cleared.cli();
    let bundled = match cli.bundled() {
        None => None,
        Some(bundled) => Some(find(bundled).ok_or_else(|| not_bundled(cli))?),
    };
    // Not in a unit test: the program would run with the account of whoever
    // runs the test.
    let installed = if cfg!(test) {
        None
    } else {
        provider_cli::fetch(cli).await?;
        installed_at(cli)
    };
    let (mut run, process) = run_with(cli, bundled, installed.as_deref(), model, mode)?;
    run.args(cleared.leave_out());
    for (name, value) in environment {
        run.env(name, value);
    }
    let ready = run.on(account).await?;
    let mut command = ready.command(Purpose::Agent);
    if let Some(folder) = cleared.folder().filter(|_| ready.folder().is_none()) {
        command.current_dir(folder);
    }
    Ok(acp_agent(command, process))
}

fn not_bundled(cli: &dyn CliAdapter) -> String {
    format!("the bundled {} ACP adapter was not found", cli.about().name)
}

/// Whether a chat can start on a provider: the user's own program, and the
/// bundled program that drives it where the provider needs one.
///
/// They are missing for different reasons, so each has a sentence of its own.
pub fn availability(cli: &dyn CliAdapter) -> Availability {
    let adapter = cli.bundled().map(find);
    let path = if let Some(None) = adapter { None } else { installed_at(cli) };
    let reason = match (&adapter, &path) {
        (Some(None), _) => Some(not_bundled(cli)),
        (_, None) => Some(format!("the user-installed {} provider was not found", cli.about().name)),
        _ => None,
    };
    Availability { available: reason.is_none(), path, adapter: adapter.flatten(), reason, models: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_cli::account::Added;
    use crate::provider_cli::adapter;
    use std::collections::HashMap;
    use std::ffi::{OsStr, OsString};

    fn bundled(cli: &'static dyn CliAdapter) -> &'static Bundled {
        cli.bundled().unwrap()
    }

    /// The providers whose bundled program drives one the user installed.
    fn driven() -> [&'static dyn CliAdapter; 2] {
        [adapter("claude"), adapter("codex")]
    }

    #[test]
    fn release_adapter_is_found_without_node_or_a_package_manager() {
        let root = tempfile::tempdir().unwrap();
        let program = root.path().join(if cfg!(windows) {
            "atelier.exe"
        } else {
            "atelier"
        });
        std::fs::write(&program, b"app").unwrap();
        let adapters = root.path().join("atelier-adapters");
        std::fs::create_dir(&adapters).unwrap();
        let beside = adapters.join(executable_name(bundled(adapter("claude"))));
        std::fs::write(&beside, b"adapter").unwrap();

        assert_eq!(bundled_beside(&program, bundled(adapter("claude"))), Some(beside));
    }

    #[test]
    fn release_adapter_is_found_from_a_libexec_server() {
        let root = tempfile::tempdir().unwrap();
        let program = root.path().join("libexec").join("atelier-server");
        std::fs::create_dir(program.parent().unwrap()).unwrap();
        std::fs::write(&program, b"app").unwrap();
        let adapters = root.path().join("bin").join("atelier-adapters");
        std::fs::create_dir_all(&adapters).unwrap();
        let beside = adapters.join(executable_name(bundled(adapter("claude"))));
        std::fs::write(&beside, b"adapter").unwrap();

        assert_eq!(bundled_beside(&program, bundled(adapter("claude"))), Some(beside));
    }

    #[test]
    fn versions_are_release_pinned() {
        assert_eq!(bundled(adapter("claude")).version, "0.73.0");
        assert_eq!(bundled(adapter("codex")).version, "1.8.0");
        assert_eq!(bundled(adapter("local")).version, "1.41.0");
    }

    /// What the bundled program is started with on an account.
    fn environment(cli: &'static dyn CliAdapter, installed: &str, account: &Account) -> HashMap<OsString, OsString> {
        let (run, _) = run_with(cli, Some("/bundled".into()), Some(Path::new(installed)), None, None).unwrap();
        run.unconfirmed(account)
            .unwrap()
            .blocking(Purpose::Agent)
            .get_envs()
            .filter_map(|(name, value)| Some((name.to_owned(), value?.to_owned())))
            .collect()
    }

    #[test]
    fn external_adapter_requires_a_user_provider_runtime() {
        for cli in driven() {
            assert!(run_with(cli, Some("/bundled".into()), None, None, None).is_err());
        }
    }

    /// The checklist panel needs the tools the checklist is made of.
    ///
    /// The adapter turns TodoWrite and the Task* tools into ACP `plan` updates,
    /// which is the only thing the panel is ever drawn from — and the provider
    /// withholds those tools by default on every current model, so without this
    /// the panel is unreachable through the bundled Claude runtime and the
    /// agent tells the user there is no checklist tool at all (bw-t26l.20).
    #[test]
    fn claude_adapter_keeps_the_checklist_tools_the_plan_panel_is_drawn_from() {
        let environment = environment(adapter("claude"), "/user-bin/claude", &Account::System);
        assert_eq!(environment.get(OsStr::new("CLAUDE_CODE_ENABLE_TODO_TOOLS")), Some(&OsString::from("1")));
    }

    #[test]
    fn every_external_adapter_uses_the_user_runtime_not_a_bundled_shadow() {
        for (cli, variable) in driven().into_iter().zip(["CLAUDE_CODE_EXECUTABLE", "CODEX_PATH"]) {
            let environment = environment(cli, "/user-bin/current", &Account::System);
            assert_eq!(environment.get(OsStr::new(variable)), Some(&OsString::from("/user-bin/current")));
            assert_eq!(
                environment.get(OsStr::new(super::super::super::external::OWNER_ENV)),
                Some(&OsString::from(super::super::super::external::owner_token())),
                "{} lacks this Atelier instance's ownership token",
                cli.about().name
            );
        }
    }

    #[test]
    fn local_adapter_requires_an_explicit_runtime_model() {
        let start = |model| run_with(adapter("local"), Some("/bundled".into()), None, model, None);
        assert!(start(None).is_err());
        assert!(start(Some("ollama::qwen")).is_ok());
    }

    /// The whole of running a work chat and a personal chat at once.
    ///
    /// The provider CLI keeps its login in one directory, so the only thing
    /// that makes a spawned chat sign in as a different account is this
    /// variable. A chat on the system profile must set nothing at all: its
    /// account is whichever directory the server itself booted with, which is
    /// the one the user signed into from a terminal.
    #[test]
    fn a_named_profile_points_the_cli_at_its_own_account_and_the_system_one_does_not() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().to_path_buf();
        let work = Account::Added(Added { id: "work".into(), name: "Work".into(), folder: folder.clone(), person: None });
        for (cli, variable) in driven().into_iter().zip(["CLAUDE_CONFIG_DIR", "CODEX_HOME"]) {
            let variable = OsStr::new(variable);
            let name = cli.about().name;
            assert_eq!(environment(cli, "/provider", &work).get(variable), Some(&folder.clone().into()), "{name} on a named profile");
            assert_eq!(environment(cli, "/provider", &Account::System).get(variable), None, "{name} on the system profile");
        }
    }

    /// An account whose folder is gone starts nothing, and above all not the
    /// system account.
    #[test]
    fn an_account_without_its_folder_is_an_error() {
        let gone = Added { id: "work".into(), name: "Work".into(), folder: "/no/such/folder".into(), person: None };
        for cli in driven() {
            let (run, _) = run_with(cli, Some("/bundled".into()), Some(Path::new("/provider")), None, None).unwrap();
            let refused = run.unconfirmed(&Account::Added(gone.clone())).unwrap_err();
            assert!(refused.contains("\"Work\""), "{refused}");
        }
    }
}

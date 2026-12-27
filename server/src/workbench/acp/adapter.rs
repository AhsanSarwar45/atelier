//! Locate release-bundled ACP adapter executables without a runtime package manager.

use agent_client_protocol::AcpAgentConfig;
use std::path::{Path, PathBuf};

pub const CLAUDE_ADAPTER_VERSION: &str = "0.73.0";
pub const CODEX_ADAPTER_VERSION: &str = "1.8.0";
pub const GOOSE_ADAPTER_VERSION: &str = "1.41.0";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Availability {
    pub available: bool,
    pub adapter: Option<PathBuf>,
    pub runtime: Option<PathBuf>,
    pub reason: Option<String>,
}

/// The user-owned program an ACP adapter drives.
///
/// Atelier owns and pins the protocol adapter because that is part of its wire
/// contract. It does not own the provider runtime: models, authentication and
/// capabilities belong to the provider installation the user keeps current.
struct ExternalRuntime {
    provider: &'static str,
    adapter_variable: &'static str,
}

const EXTERNAL_RUNTIMES: &[ExternalRuntime] = &[
    ExternalRuntime {
        provider: "claude",
        adapter_variable: "CLAUDE_CODE_EXECUTABLE",
    },
    ExternalRuntime {
        provider: "codex",
        adapter_variable: "CODEX_PATH",
    },
];

fn external_runtime(provider: &str) -> Option<&'static ExternalRuntime> {
    EXTERNAL_RUNTIMES
        .iter()
        .find(|runtime| runtime.provider == provider)
}

fn executable_name(provider: &str) -> String {
    let provider = if provider == crate::provider_cli::adapters::local::PROVIDER {
        "goose"
    } else {
        provider
    };
    if cfg!(windows) {
        format!("{provider}-acp.exe")
    } else {
        format!("{provider}-acp")
    }
}

fn env_name(provider: &str) -> String {
    let provider = if provider == crate::provider_cli::adapters::local::PROVIDER {
        "goose"
    } else {
        provider
    };
    format!("ATELIER_ACP_{}_PATH", provider.to_ascii_uppercase())
}

pub fn bundled_beside(program: &Path, provider: &str) -> Option<PathBuf> {
    let directory = program.parent()?;
    let name = executable_name(provider);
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

pub fn find(provider: &str) -> Option<PathBuf> {
    std::env::var_os(env_name(provider))
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|program| bundled_beside(&program, provider))
        })
}

fn launch_config_at(
    executable: PathBuf,
    provider: &str,
    model: Option<&str>,
    program: Option<&Path>,
    config_dir: Option<&Path>,
) -> Option<AcpAgentConfig> {
    let mut config = AcpAgentConfig::new(&executable).env(
        super::super::external::OWNER_ENV,
        super::super::external::owner_token(),
    );
    if provider == crate::provider_cli::adapters::local::PROVIDER {
        let (runtime, model) = crate::provider_cli::adapters::local::decode_model(model?)?;
        let root = crate::identity::data_dir()?.join("goose");
        // Older versions installed board hooks in a plugin under this home;
        // they are removed before the session reads it.
        if let Err(error) = crate::join::tidy_goose_plugin(&root) {
            eprintln!("atelier: could not remove the legacy Goose hook plugin: {error}");
        }
        config = config
            .args(["acp", "--with-builtin", "developer,summon"])
            .env("GOOSE_PATH_ROOT", root.to_string_lossy())
            .env("GOOSE_DISABLE_KEYRING", "true")
            .env("GOOSE_PROVIDER", runtime.provider())
            .env("GOOSE_MODEL", model);
        return Some(match runtime {
            crate::provider_cli::adapters::local::Runtime::Ollama => config.env("OLLAMA_HOST", runtime.endpoint()),
            crate::provider_cli::adapters::local::Runtime::OpenAiCompatible => {
                let endpoint = runtime.endpoint();
                let host = endpoint.strip_suffix("/v1").unwrap_or(&endpoint);
                config
                    .env("OPENAI_HOST", host)
                    .env("OPENAI_BASE_PATH", "v1/chat/completions")
                    .env(
                        "OPENAI_API_KEY",
                        runtime.api_key().unwrap_or_else(|| "atelier-local".into()),
                    )
            }
        });
    }
    let runtime = external_runtime(provider)?;
    config = config.env(runtime.adapter_variable, program?.to_string_lossy());
    // The whole of switching account. The adapter does not clear the
    // environment before exec'ing the provider, so the CLI reads this as its
    // own config directory and signs in as whoever that directory holds. A
    // chat on the system profile sets nothing and inherits the server's, which
    // is the account the user signed into from a terminal.
    if let Some(directory) = config_dir {
        if let Some(variable) = super::super::profiles::variable(provider) {
            config = config.env(variable, directory.to_string_lossy());
        }
    }
    if provider == "claude" {
        // The checklist panel is drawn from ACP `plan` updates, and the adapter
        // makes one out of every TodoWrite and every TaskCreate/TaskUpdate/
        // TaskList the agent runs. The provider, though, withholds those tools
        // by default from Opus 4.8, Sonnet 5, Fable 5, Mythos 5 and anything
        // newer — so on the models anyone would actually pick, the agent had no
        // way to keep a checklist, said so in its own words, and the panel that
        // this app has built, folded and drawn all along could never appear
        // (bw-t26l.20). This is the switch the provider itself documents for
        // handing them back.
        config = config.env("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1");
    }
    Some(config)
}

pub fn launch_config(
    provider: &str,
    model: Option<&str>,
    profile: Option<&str>,
) -> Option<AcpAgentConfig> {
    let adapter = find(provider)?;
    let program =
        external_runtime(provider).and_then(|runtime| crate::routes::find_tool(runtime.provider, &[]));
    // A profile the registry no longer knows must not silently fall back to
    // the user's own account: a chat pinned to a work login would quietly
    // start spending the personal one.
    let directory = match profile {
        Some(id) if id != super::super::profiles::SYSTEM => Some(
            super::super::profiles::ambient()?
                .directory(provider, id)
                .ok()?,
        ),
        _ => None,
    };
    launch_config_at(
        adapter,
        provider,
        model,
        program.as_deref(),
        directory.as_deref(),
    )
}

/// Whether this installation contains the complete pinned ACP runtime.
///
/// Provider support is an ACP bundle fact. It must not depend on whether a
/// separately installed legacy CLI happens to be on PATH, and a missing
/// companion executable must not be reported to the client as the same thing
/// as an unsupported provider.
pub fn availability(provider: &str) -> Availability {
    let Some(adapter) = find(provider) else {
        return Availability {
            available: false,
            adapter: None,
            runtime: None,
            reason: Some(format!("the bundled {provider} ACP adapter was not found")),
        };
    };
    if provider == crate::provider_cli::adapters::local::PROVIDER {
        return Availability {
            available: true,
            adapter: Some(adapter),
            runtime: None,
            reason: None,
        };
    }
    let Some(runtime) = external_runtime(provider) else {
        return Availability {
            available: false,
            adapter: Some(adapter),
            runtime: None,
            reason: Some(format!("{provider} is not a registered external provider")),
        };
    };
    let Some(program) = crate::routes::find_tool(runtime.provider, &[]) else {
        return Availability {
            available: false,
            adapter: Some(adapter),
            runtime: None,
            reason: Some(format!("the user-installed {provider} provider was not found")),
        };
    };
    Availability {
        available: true,
        adapter: Some(adapter),
        runtime: Some(program),
        reason: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let adapter = adapters.join(executable_name("claude"));
        std::fs::write(&adapter, b"adapter").unwrap();

        assert_eq!(bundled_beside(&program, "claude"), Some(adapter));
    }

    #[test]
    fn release_adapter_is_found_from_a_libexec_server() {
        let root = tempfile::tempdir().unwrap();
        let program = root.path().join("libexec").join("atelier-server");
        std::fs::create_dir(program.parent().unwrap()).unwrap();
        std::fs::write(&program, b"app").unwrap();
        let adapters = root.path().join("bin").join("atelier-adapters");
        std::fs::create_dir_all(&adapters).unwrap();
        let adapter = adapters.join(executable_name("claude"));
        std::fs::write(&adapter, b"adapter").unwrap();

        assert_eq!(bundled_beside(&program, "claude"), Some(adapter));
    }

    #[test]
    fn versions_are_release_pinned() {
        assert_eq!(CLAUDE_ADAPTER_VERSION, "0.73.0");
        assert_eq!(CODEX_ADAPTER_VERSION, "1.8.0");
        assert_eq!(GOOSE_ADAPTER_VERSION, "1.41.0");
    }

    #[test]
    fn external_adapter_requires_a_user_provider_runtime() {
        let root = tempfile::tempdir().unwrap();
        let adapter = root.path().join(executable_name("claude"));
        std::fs::write(&adapter, b"adapter").unwrap();
        assert!(launch_config_at(adapter, "claude", None, None, None).is_none());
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
        let root = tempfile::tempdir().unwrap();
        let adapter = root.path().join(executable_name("claude"));
        let program = root.path().join(if cfg!(windows) {
            "claude-provider.exe"
        } else {
            "claude-provider"
        });
        std::fs::write(&adapter, b"adapter").unwrap();
        std::fs::write(&program, b"provider").unwrap();
        let config = launch_config_at(adapter, "claude", None, Some(&program), None).unwrap();
        assert_eq!(
            config.environment().get("CLAUDE_CODE_ENABLE_TODO_TOOLS"),
            Some(&"1".to_string())
        );
    }

    #[test]
    fn every_external_adapter_uses_the_user_runtime_not_a_bundled_shadow() {
        let root = tempfile::tempdir().unwrap();
        for runtime in EXTERNAL_RUNTIMES {
            let adapter = root.path().join(executable_name(runtime.provider));
            let bundled_shadow = root.path().join(format!("{}-provider", runtime.provider));
            let installed = root.path().join("user-bin").join(runtime.provider);
            std::fs::create_dir_all(installed.parent().unwrap()).unwrap();
            std::fs::write(&adapter, b"adapter").unwrap();
            std::fs::write(&bundled_shadow, b"old bundled provider").unwrap();
            std::fs::write(&installed, b"current user provider").unwrap();

            let config =
                launch_config_at(adapter, runtime.provider, None, Some(&installed), None).unwrap();
            let expected = installed.to_string_lossy().to_string();
            assert_eq!(
                config.environment().get(runtime.adapter_variable),
                Some(&expected)
            );
            assert_ne!(
                config.environment().get(runtime.adapter_variable),
                Some(&bundled_shadow.to_string_lossy().to_string())
            );
            assert_eq!(
                config
                    .environment()
                    .get(super::super::super::external::OWNER_ENV),
                Some(&super::super::super::external::owner_token().to_string()),
                "{} provider lacks this Atelier instance's ownership token",
                runtime.provider
            );
        }
    }

    #[test]
    fn local_adapter_requires_an_explicit_runtime_model() {
        let root = tempfile::tempdir().unwrap();
        let adapter = root
            .path()
            .join(executable_name(crate::provider_cli::adapters::local::PROVIDER));
        std::fs::write(&adapter, b"adapter").unwrap();
        assert!(launch_config_at(
            adapter.clone(),
            crate::provider_cli::adapters::local::PROVIDER,
            None,
            None,
            None
        )
        .is_none());
        assert!(launch_config_at(
            adapter,
            crate::provider_cli::adapters::local::PROVIDER,
            Some("ollama::qwen"),
            None,
            None
        )
        .is_some());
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
        for runtime in EXTERNAL_RUNTIMES {
            let adapter = root.path().join(executable_name(runtime.provider));
            let installed = root.path().join(format!("{}-runtime", runtime.provider));
            std::fs::write(&adapter, b"adapter").unwrap();
            std::fs::write(&installed, b"provider").unwrap();
            let account = root
                .path()
                .join("profiles")
                .join(runtime.provider)
                .join("work");
            std::fs::create_dir_all(&account).unwrap();

            let named = launch_config_at(
                adapter.clone(),
                runtime.provider,
                None,
                Some(&installed),
                Some(&account),
            )
            .unwrap();
            let variable = super::super::super::profiles::variable(runtime.provider).unwrap();
            assert_eq!(
                named.environment().get(variable),
                Some(&account.to_string_lossy().to_string()),
                "{} on a named profile",
                runtime.provider
            );

            let system =
                launch_config_at(adapter, runtime.provider, None, Some(&installed), None).unwrap();
            assert_eq!(
                system.environment().get(variable),
                None,
                "{} on the system profile",
                runtime.provider
            );
        }
    }
}

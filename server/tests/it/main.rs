//! Every integration test, in one test program.
//!
//! Each file here was once its own program, and each program carried a whole
//! copy of the server and its dependencies. Linking seventeen of them at once
//! took more memory than a chat is allowed, so they are modules of one program
//! now, linked once.
//!
//! One area runs on its own by naming its module:
//!
//!   cargo test --test it skill_folders::
//!
//! A new integration test is a new module here, never a new file beside
//! `it/`: Cargo turns every file directly under `tests/` into a program of
//! its own.

mod a_push_reaches_a_real_device;
mod agy_app;
mod agy_accounts;
mod agy_chat;
mod agy_login;
mod agy_marketplaces;
mod agy_mcp;
mod agy_models;
mod agy_once;
mod agy_records;
mod agy_settings;
mod agy_trust;
mod agy_usage;
mod deepseek_app;
mod deepseek_service;
mod deepseek_accounts;
mod deepseek_balance;
mod deepseek_browser;
mod deepseek_chat;
mod deepseek_live;
mod deepseek_models;
mod deepseek_once;
mod deepseek_program;
mod deepseek_settings;
mod ai_runs;
mod atelier_commands;
mod atelier_commands_live;
mod atelier_command_guidance;
mod amend_applies;
mod a_session_event_reaches_the_file_on_disk;
mod a_start_leaves_the_readers_own_settings_alone;
mod build_hygiene;
mod chat_forks;
mod chat_reload;
mod check_lock_scope;
mod gaps;
mod grid_change;
mod grid_card_fixes;
mod grid_column_checks;
mod grid_next_exit;
mod grid_next_needs_check;
mod grid_next_one_cell;
mod grid_rules;
mod payload_errors;
mod proof_dependencies;
mod worktree_proofs;
mod proposal_changes;
mod carried_folders_reach_the_build;
mod retired_hooks_allow;
mod root_grant;
mod root_access_setup;
mod legacy_database_clone;
mod native_machinery;
mod no_node_runtime;
mod one_version_for_the_whole_product;
mod database_fixture;
mod sift;
mod sign_in_codes;
mod stop_and_close;
mod skill_folders;
mod skill_locations;
mod task_type_skills;
mod task_types;
mod test_server;
mod tasks_switch;
mod unknown_providers;
mod device;
mod done_needs_merge;
mod task_types_card;
mod task_types_defaults;
mod shared_memory_tool;
mod the_git_panel_speaks_to_real_git;
mod the_install_recipe_takes_over_nothing;
mod the_presenter_and_the_reader_agree;
mod team_chats;
mod usage_stop;
mod what_agents_say;
mod worker_chats;
mod worker_roles;
mod workflow_runs;
mod workflows;
mod worktree_cleanup;
mod grid_without_approvals;
mod grid_branches;
mod ledger;
mod active_command_elapsed;
mod app_controls;
mod made_up_adapter;
mod made_up_provider;
mod mcp_login;
mod message_links;
mod merge_mention;
mod leftover_agent;
mod queued_message_migration;
mod repository_trust;
mod claude_workflows;
mod live_names_the_version;
mod phone_app;
mod pins_by_importance;
mod questions_after_stop;
mod provider_model_default;
mod provider_names;
mod provider_model_lists;
mod provider_updates;
mod project_settings_location;
mod system_profile_name;
mod transcript_timestamps;
mod working_never_idle;

/// The variable that names each provider's program, naming none. An app that a
/// test starts would otherwise run the programs of this machine, with the
/// user's own accounts. A test names its stand-ins after these.
fn no_installed_programs() -> impl Iterator<Item = (&'static str, &'static str)> {
    atelier::provider_cli::all().iter().filter_map(|cli| Some((cli.about().program.as_ref()?.variable, "/no/such/program")))
}

#[test]
fn no_test_starts_the_app_with_the_programs_of_this_machine() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/it");
    let starting = concat!("\"run\", ", "\"--no-browser\"");
    let mut started = 0;
    for entry in std::fs::read_dir(&folder).unwrap().chain(std::fs::read_dir(folder.join("sift")).unwrap()) {
        let path = entry.unwrap().path();
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        if text.contains(starting) {
            started += 1;
            assert!(text.contains("crate::no_installed_programs()"), "{}", path.display());
        }
    }
    assert!(started > 1);
}

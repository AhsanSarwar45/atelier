//! Native workbench services.
//!
//! The browser-facing vocabulary and persisted chat records are the seam of
//! the Node-to-Rust migration. Keep those contracts here while individual
//! services move behind them.

pub mod acp;
pub mod actor;
pub mod added_blocks;
pub mod agent_files;
pub mod answering;
pub mod browser;
pub mod changes;
pub mod chat_name;
pub mod chrome;
pub mod cleanup;
pub mod cleanup_policy;
pub mod app_cli;
pub mod connector_cli;
pub mod cli;
pub mod disk_usage;
pub mod docker;
pub mod controls;
pub mod extensions;
pub mod external;
pub mod handback;
pub mod handoff;
pub mod hunks;
pub mod import;
pub mod item_detail;
pub mod item_text;
pub mod ledger;
pub mod ledger_cli;
pub mod orphaned_processes;
pub mod library;
pub mod agent_memory;
pub mod skill_folders;
pub mod lifecycle;
pub mod live_status;
pub mod liveness;
pub mod mcp_catalogue;
pub mod mcp_servers;
mod mcp_sign_ins;
pub mod media;
mod render_model;
mod mesh_model;
pub mod chat_processes;
pub mod maintenance;
pub mod memory;
pub mod model_rows;
pub mod limit_resume;
pub mod usage_stop;
pub mod memory_limit;
pub mod metadata;
pub mod moved_records;
pub mod notice;
pub mod profiles;
pub mod projection;
pub mod protocol;
pub mod provider;
pub mod provider_build;
pub mod provider_defaults;
pub mod provider_messages;
pub mod provider_models;
pub mod provider_reconciliation;
pub mod provider_settings;
pub mod mention;
pub mod merge_request;
pub mod records;
pub mod references;
pub mod registry;
pub mod repository_trust;
pub mod screen_check;
pub mod search_index;
pub mod search_query;
pub mod transcript_images;
pub mod session_policy;
pub mod signin;
pub mod storage_index;
#[cfg(test)]
mod read_cost_tests;
pub mod store;
pub mod summary;
pub mod grids;
pub mod tasks;
pub mod usage;
pub mod workflow_cli;
pub mod workflows;
pub mod waiting;
pub mod wire;
pub mod worktrees;

pub mod status;

#[cfg(test)]
mod worktree_tests;

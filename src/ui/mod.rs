mod agent_blocks;
mod agent_flow;
mod bridge;
mod browser_flow;
mod browser_import_flow;
mod clipboard;
mod connect_flow;
mod connection_editor_flow;
mod connection_options_map;
mod connections_flow;
mod detach_chrome;
mod detach_files;
mod detach_flow;
mod dev_unlock;
mod editor_flow;
mod external_edit_flow;
mod files_flow;
mod files_ops;
mod files_perms;
mod groups_flow;
mod inactivity_flow;
mod keychain_flow;
mod known_hosts_flow;
mod lang_flow;
mod ledger_flow;
mod login_groups;
mod logs_flow;
mod mappers;
mod notes_flow;
mod session_flow;
mod settings_flow;
mod shortcuts_flow;
mod site_logins_flow;
#[cfg(test)]
#[path = "slint_lint_tests.rs"]
mod slint_lint_tests;
mod sync_flow;
mod termius_flow;
mod theme_flow;
mod update_flow;
mod vault_look_flow;
mod window_flow;
mod workspace_actions;
mod workspace_flow;
mod workspace_layout;

slint::include_modules!();

pub use bridge::run;

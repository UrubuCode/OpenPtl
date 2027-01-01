mod agent_blocks;
mod applications_flow;
mod applications_install;
mod applications_list;
mod bridge;
mod browser_flow;
mod browser_import_flow;
mod clipboard;
mod connect_flow;
mod connection_editor_flow;
mod connection_editor_lists;
mod connection_editor_rail;
mod connection_options_map;
mod connections_flow;
mod credential_flow;
mod detach_chrome;
mod detach_files;
mod detach_flow;
mod dev_unlock;
mod editor_chrome;
mod editor_draw;
mod editor_flow;
mod editor_host;
mod editor_input;
mod editor_save;
mod editor_window;
#[cfg(test)]
mod editor_window_tests;
mod external_edit_flow;
mod files_drag;
#[cfg(test)]
mod files_drag_exits;
mod files_flow;
mod files_ops;
mod files_out;
mod files_perms;
mod files_state;
mod files_upload;
mod gauge_flow;
mod groups_flow;
mod inactivity_flow;
mod keychain_flow;
mod known_hosts_flow;
mod lang_flow;
mod ledger_flow;
mod listing;
mod login_groups;
mod logs_flow;
mod mappers;
mod mobaxterm_flow;
mod notes_flow;
#[cfg(windows)]
mod os_drag;
mod os_drop;
pub(crate) mod pick;
mod session_flow;
mod session_release;
mod settings_flow;
mod shortcuts_flow;
mod site_logins_flow;
#[cfg(test)]
mod slint_binding_tests;
#[cfg(test)]
#[path = "slint_lint_tests.rs"]
mod slint_lint_tests;
mod soft_keys;
mod sync_flow;
mod system_move;
mod terminal_pointer_flow;
mod terminal_surface_build;
mod terminal_surface_flow;
mod terminal_surface_input;
mod terminal_theme;
mod terminal_view_flow;
mod termius_flow;
mod theme_flow;
mod update_flow;
mod vault_look_flow;
mod vault_start_flow;
#[cfg(not(phone))]
mod window_flow;
mod workspace_actions;
mod workspace_bar;
mod workspace_flow;
mod workspace_free;
mod workspace_grid_flow;
mod workspace_layout;
mod workspace_model;
mod workspace_names;
mod workspace_rows;

slint::include_modules!();

pub use bridge::run;

/// Where a download lands on a phone. See `pick.rs`.
#[cfg(target_os = "android")]
pub(crate) use pick::init_downloads;

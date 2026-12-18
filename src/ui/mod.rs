mod bridge;
mod dev_unlock;
mod files_flow;
mod inactivity_flow;
mod keychain_flow;
mod known_hosts_flow;
mod ledger_flow;
mod logs_flow;
mod mappers;
mod notes_flow;
mod session_flow;
mod settings_flow;
mod sync_flow;
mod update_flow;
mod window_flow;
mod workspace_flow;

slint::include_modules!();

pub use bridge::run;

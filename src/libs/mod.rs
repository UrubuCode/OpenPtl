//! Domain layer.

// The bridge uses half of this and the application the other half.
pub mod app_identity;
pub mod browser_channel;
#[allow(dead_code)]
pub mod browser_link;
pub mod browsers;
pub mod cancel;
pub mod deeplink;
pub mod domains;
pub mod editor;
pub mod editors;
pub mod file_kind;
pub mod group_style;
pub mod groups;
pub mod instance_lock;
pub mod journal;
pub mod known_hosts;
pub mod ledger;
pub mod login_csv;
pub mod models;
pub mod mutations;
pub mod open_url;
pub mod passkey;
pub mod password;
pub mod platform;
pub mod preferences;
pub mod protocols;
pub mod secret_store;
pub mod shortcuts;
pub mod site_match;
pub mod ssh;
pub mod sync;
pub mod terminal;
pub mod terminal_art;
pub mod terminal_fonts;
pub mod terminal_keys;
pub mod terminal_links;
pub mod terminal_mouse;
pub mod terminal_pointer;
// The pixel rasteriser is not wired to the interface yet.
pub mod mobaxterm;
pub mod mobaxterm_plan;
#[allow(dead_code)]
pub mod terminal_render;
pub mod terminal_screen;
pub mod terminal_search;
pub mod termius;
pub mod totp;
pub mod updater;
pub mod vault;
pub mod vault_looks;
pub(crate) mod workspace_grid;
pub(crate) mod workspace_grid_zone;
pub mod workspace_save;

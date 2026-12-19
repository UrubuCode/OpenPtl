//! Camada de domínio.

// A ponte usa metade disto e o aplicativo a outra.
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
pub mod terminal_keys;
pub mod termius;
pub mod totp;
pub mod updater;
pub mod vault;
pub mod vault_looks;

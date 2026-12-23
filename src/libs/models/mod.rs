#![allow(dead_code)]

//! Serialized domain models, split by area.
//!
//! The order of the fields and of the enum variants defines the binary format
//! of the vault's local files: changing it invalidates existing vaults. What
//! travels between devices is the mutation log, in encrypted JSON, and that
//! does not depend on position.

pub mod agent_access;
pub mod apps;
pub mod base;
pub mod connection_options;
pub mod enrolment;
pub mod groups;
pub mod notes;
pub mod passkeys;
pub mod runtime;
pub mod secret;
pub mod settings;
pub mod site_logins;
pub mod storage;
pub mod sync;

pub use agent_access::*;
pub use apps::*;
pub use base::*;
pub use connection_options::*;
pub use enrolment::*;
pub use groups::*;
pub use notes::*;
pub use passkeys::*;
pub use runtime::*;
pub use secret::SecretString;
pub use settings::*;
pub use site_logins::*;
pub use storage::*;
pub use sync::*;

#[cfg(test)]
mod tests;

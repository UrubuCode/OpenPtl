#![allow(dead_code)]

//! Modelos serializados do domínio, divididos por área.
//!
//! A ordem dos campos e das variantes de enum define o formato binário dos
//! arquivos locais do cofre: alterá-la invalida vaults existentes. O que
//! trafega entre dispositivos é o log de mutações, em JSON cifrado, e esse
//! não depende de posição.

pub mod agent_access;
pub mod apps;
pub mod base;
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

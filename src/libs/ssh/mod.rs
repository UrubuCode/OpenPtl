//! Transporte SSH: verificação de host, sessão e canais.

pub mod keygen;
pub mod session;
pub mod verify;

pub use session::{ConnectError, Credential, SshSession};

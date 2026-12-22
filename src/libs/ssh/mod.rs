//! SSH transport: host verification, session and channels.

pub mod algorithms;
pub mod attempt;
mod auth;
pub mod certificate;
pub mod exec;
pub mod forward;
mod handshake;
pub mod keygen;
pub mod monitor;
pub mod monitor_disks;
pub mod options;
pub mod platform;
pub mod progress;
pub mod proxy;
pub mod session;
pub mod socks;
#[cfg(test)]
pub mod test_server;
mod tunnel_serve;
pub mod verify;

pub use attempt::{ConnectError, Credential, SessionSettings, Target, UntrustedHost};
pub use session::SshSession;

//! OpenPtl as a library: everything except the window.
//!
//! # Why the crate is split
//!
//! Android needs a `cdylib` with an `android_main`, and a binary cannot be
//! one.
//!
//! # One interface layer, two forms
//!
//! `src/ui` serves the computer AND the phone. Every piece of state lives in a
//! Slint global and the window component holds none of it, so the flows do not
//! know which window they drive: `ui/main.slint` and `ui/mobile.slint` both
//! export an `AppWindow` and the same globals (`ui/exports.slint`), and
//! `build.rs` compiles one of them and sets `cfg(phone)` for the second.
//!
//! Two questions, kept apart on purpose:
//!
//! - `cfg(phone)` is the FORM: one block at a time, no window frame, nothing
//!   detached. A computer can be built in it, to look at the screens.
//! - `target_os = "android"` is the PLATFORM: which crates exist there. No
//!   `arboard`, no `rfd`, no winit, no `keyring`.

mod backend;
mod constants;
pub mod http;
mod lang;
mod libs;
mod mcp;
pub mod permissions;
mod ui;

/// The phone's entry point. See `mobile.rs`.
#[cfg(target_os = "android")]
mod mobile;

/// Opens the window.
pub fn run_window() -> anyhow::Result<()> {
    ui::run()
}

/// Runs as the MCP bridge on stdio: `openptl mcp`.
pub fn run_bridge(token: Option<String>) -> anyhow::Result<()> {
    mcp::run(token)
}

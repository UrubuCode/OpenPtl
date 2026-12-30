//! OpenPtl as a library: everything except the window.
//!
//! # Why the crate is split
//!
//! Android needs a `cdylib` with an `android_main`, and a binary cannot be
//! one. Splitting also draws the line that already existed in fact: `libs`,
//! `backend`, `http` and `permissions` know nothing about the desktop
//! interface — nothing in them mentions `crate::ui` — so they are the part
//! that can be built for a phone. `ui` is the desktop front end: it is the
//! only place that reaches for the clipboard (`arboard`), for native file
//! dialogs (`rfd`) and for winit, and none of the three exists on Android.
//!
//! So `ui` is compiled out there rather than stubbed. A stub would be a
//! second desktop interface pretending to work; a phone needs its own
//! screens, over this same core.

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod backend;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub mod backend;

mod constants;
pub mod http;
mod lang;
mod libs;
mod mcp;
pub mod permissions;

/// The phone's entry point and its one screen. See `mobile.rs`.
#[cfg(target_os = "android")]
mod mobile;

/// The desktop interface. Absent on a phone, on purpose — see above.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod ui;

/// Opens the window. Desktop only.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn run_window() -> anyhow::Result<()> {
    ui::run()
}

/// Runs as the MCP bridge on stdio: `openptl mcp`.
pub fn run_bridge(token: Option<String>) -> anyhow::Result<()> {
    mcp::run(token)
}

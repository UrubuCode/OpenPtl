#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backend;
mod constants;
pub mod http;
mod lang;
mod libs;
mod mcp;
pub mod permissions;
mod ui;

fn main() -> anyhow::Result<()> {
    // A IA inicia o próprio executável como ponte; a release é um arquivo só.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|argument| argument == "mcp")
    {
        return mcp::run();
    }
    ui::run()
}

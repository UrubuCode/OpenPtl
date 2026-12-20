//! Brings in the sessions that MobaXterm keeps on this computer.
//!
//! MobaXterm stores them in `MobaXterm.ini` (installed edition:
//! `%APPDATA%\MobaXterm\`; portable edition: next to the executable), as one
//! line per session under `[Bookmarks]` / `[Bookmarks_N]`. The same lines are in
//! `.mxtsessions` and `.moba` exports, which this reader accepts too.
//!
//! Here we only read: nothing in MobaXterm's folder is created, altered or
//! locked, and nothing that is read goes to disk or to the journal.
//!
//! **No secret is read.** The sections that hold passwords and credentials
//! (`[Passwords]`, `[Credentials]`, `[Sesspass]`, `[Misc]`) are never looked at:
//! the parser keeps no line outside the bookmark sections. A session carries
//! name, folder, host, port and user, nothing else.
//!
//! The layout is the community's reverse engineering, not a Mobatek document, so
//! anything that does not match exactly is skipped and counted, never guessed.

// The reading layer lands before the screen that uses it, so nothing calls
// these yet. Holding the parser back until the import flow exists would mean
// reviewing the format study and the interface in one go.
#![allow(dead_code)]

mod parse;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};

pub use parse::parse;

/// Larger than any real session file; refuses a file that is not one.
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// What a session opens. Only these two are read; the rest is skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ssh,
    Sftp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub name: String,
    /// Folder names, from the root down to its own. Empty at the root.
    pub folder: Vec<String>,
    pub kind: Kind,
    pub host: String,
    pub port: u16,
    /// `None` when MobaXterm was told to use its default login, which is set
    /// in the application and is not in the session.
    pub user: Option<String>,
    /// The session goes through an SSH gateway or a proxy. Host and port alone
    /// do not reach the server, and the plan has to say so.
    pub routed: bool,
}

/// Why a line did not become a session. A reason, not a sentence: whoever shows
/// it looks the sentence up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    /// A session type this reader does not know. Carries MobaXterm's number.
    UnsupportedType(String),
    /// The line does not have the shape of a session.
    Malformed,
    MissingHost,
    InvalidPort,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub name: String,
    pub reason: Skip,
}

#[derive(Debug, Default)]
pub struct Found {
    pub sessions: Vec<Session>,
    /// Every folder named in the file, empty ones included.
    pub folders: Vec<Vec<String>>,
    pub skipped: Vec<Skipped>,
}

impl Found {
    /// "Imported N of M" needs both numbers.
    pub fn total(&self) -> usize {
        self.sessions.len() + self.skipped.len()
    }
}

/// The `MobaXterm.ini` files that exist here. The portable edition lives next to
/// its executable, wherever that is: for it the person picks the file.
pub fn candidates() -> Vec<PathBuf> {
    let Some(dirs) = directories::BaseDirs::new() else {
        return Vec::new();
    };
    // Roaming application data on Windows.
    let installed = dirs.config_dir().join("MobaXterm").join("MobaXterm.ini");
    [installed]
        .into_iter()
        .filter(|path| path.is_file())
        .collect()
}

/// Reads a `MobaXterm.ini`, `.mxtsessions` or `.moba` file.
pub fn read(path: &Path) -> Result<Found> {
    let meta = std::fs::metadata(path).with_context(|| "The file cannot be opened.")?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(anyhow!("This is not a MobaXterm session file."));
    }
    let bytes = std::fs::read(path).with_context(|| "The file cannot be read.")?;
    let text = decode(&bytes);
    if !has_bookmarks(&text) {
        return Err(anyhow!("There are no MobaXterm sessions in this file."));
    }
    Ok(parse(&text))
}

fn has_bookmarks(text: &str) -> bool {
    text.lines().any(parse::is_bookmark_header)
}

/// Windows writes UTF-8 (with or without a mark), UTF-16 with a mark, or the
/// ANSI page, which MobaXterm's own exports use.
fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, u16::from_be_bytes);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|&byte| windows_1252(byte)).collect(),
    }
}

fn utf16(bytes: &[u8], word: fn([u8; 2]) -> u16) -> String {
    // A trailing odd byte is dropped: a half code unit cannot be decoded,
    // and `as_chunks` hands it back separately.
    let words: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| word(*pair))
        .collect();
    String::from_utf16_lossy(&words)
}

fn windows_1252(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž',
        '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}',
        'ž', 'Ÿ',
    ];
    match byte {
        0x80..=0x9F => HIGH[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

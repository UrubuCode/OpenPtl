use serde::{Deserialize, Serialize};

/// Highlight colour of the note. The order defines the binary format of `notes.bin`:
/// new variants go at the end.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum NoteColor {
    #[default]
    Default,
    Yellow,
    Blue,
    Green,
    Pink,
    Purple,
    Red,
    Orange,
    Cyan,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub color: NoteColor,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub pinned: bool,
}

/// Contents of `notes.bin`. Its own file, like the known_hosts one: that way
/// notes do not change the positional layout of profile.bin, which would
/// invalidate the vaults that already exist.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NotesBinPayload {
    pub version: u32,
    #[serde(default)]
    pub notes: Vec<Note>,
}

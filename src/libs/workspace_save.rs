//! A saved workspace: the layout, what each cell opens, and where each SFTP
//! panel was. Storage is `libs::vault::workspace_saves`; this file is the
//! shape and the rules for reading it back.
//!
//! The tree holds **slots**, never connection ids: the same connection can be
//! open twice, and a tree refuses duplicate leaves. A table beside it maps
//! slot -> connection id, block kind and SFTP folder.
//!
//! **Only ids, never addresses.** A saved layout that carried a host would let
//! whoever writes the file (step 5b: whoever writes the remote folder) point
//! the application at a server the user never registered. Reopening resolves
//! each id against the vault and goes through normal host confirmation.
//!
//! **What is not saved:** the terminal's folder, scrollback or running
//! process (terminal output is hostile input, `libs/terminal.rs`), AI blocks
//! (confirmed in the window every time), blocks detached into a window.
//!
//! Records are kept as raw JSON until they are read. One that does not parse
//! or validate is listed as unreadable and survives every rewrite untouched:
//! a build that cannot read a record must never delete it.

// Waits for the save button and the connection-list entry (step 5a, UI part).
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::libs::workspace_grid::{Grid, Node, Rect, MIN_CELL_HEIGHT, MIN_CELL_WIDTH};

/// Slots per saved workspace. A tree is at most 16 deep with 4 children, which
/// is billions of leaves; nobody has that many terminals, and data from
/// outside must not make us build them.
pub const MAX_SLOTS: usize = 64;
const MAX_NAME: usize = 200;
const MAX_LABEL: usize = 120;
const MAX_ID: usize = 128;
const MAX_PATH: usize = 4096;
/// Saved workspaces per vault.
pub const MAX_SAVED: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedFormat {
    Grid,
    Free,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedKind {
    Ssh,
    Sftp,
    SshSftp,
    /// A kind written by a newer build. The slot is kept and opens empty.
    #[serde(other)]
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedSlot {
    /// Id of a connection in the vault. Resolved when opening, never trusted.
    pub connection_id: String,
    pub kind: SavedKind,
    /// Cosmetic name for the placeholder when the connection is gone. Never
    /// used to find a connection.
    #[serde(default)]
    pub label: String,
    /// Folder of the SFTP panel, for `Sftp` and `SshSftp`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sftp_path: Option<String>,
}

/// A free-format block as fractions of the area, so it crosses screen sizes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FreeRect {
    pub slot: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedWorkspace {
    pub id: String,
    pub name: String,
    pub format: SavedFormat,
    /// The grid's tree; `None` for the free format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) tree: Option<Node>,
    /// The free format's rectangles; empty for the grid.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub free: Vec<FreeRect>,
    pub slots: BTreeMap<String, SavedSlot>,
    #[serde(default)]
    pub saved_at: i64,
}

impl SavedWorkspace {
    /// Checks every invariant and returns the validated grid (empty for the
    /// free format). Everything that reads a record goes through here.
    pub(crate) fn validate(&self) -> Result<Grid> {
        check_text("name", &self.name, MAX_NAME, false)?;
        check_text("id", &self.id, MAX_ID, false)?;
        if self.slots.is_empty() || self.slots.len() > MAX_SLOTS {
            return Err(anyhow!("A saved workspace needs 1 to {MAX_SLOTS} slots"));
        }
        for (slot, entry) in &self.slots {
            check_text("slot id", slot, MAX_ID, false)?;
            check_text("connection id", &entry.connection_id, MAX_ID, false)?;
            check_text("label", &entry.label, MAX_LABEL, true)?;
            if let Some(path) = &entry.sftp_path {
                check_text("sftp path", path, MAX_PATH, false)?;
            }
        }
        let wanted: BTreeSet<&String> = self.slots.keys().collect();
        let grid = match self.format {
            SavedFormat::Grid => {
                if !self.free.is_empty() || self.tree.is_none() {
                    return Err(anyhow!("A grid workspace needs a tree and no free rects"));
                }
                // Not a raw deserialise: synced data is not trusted.
                Grid::from_tree(self.tree.clone())
                    .map_err(|error| anyhow!("Saved tree refused: {error:?}"))?
            }
            SavedFormat::Free => {
                if self.tree.is_some() {
                    return Err(anyhow!("A free workspace has no tree"));
                }
                self.check_free()?;
                Grid::new()
            }
        };
        let found: BTreeSet<String> = match self.format {
            SavedFormat::Grid => grid.blocks().into_iter().collect(),
            SavedFormat::Free => self.free.iter().map(|r| r.slot.clone()).collect(),
        };
        if found.len() != wanted.len() || !wanted.iter().all(|slot| found.contains(*slot)) {
            return Err(anyhow!(
                "The layout and the slot table name different slots"
            ));
        }
        Ok(grid)
    }

    fn check_free(&self) -> Result<()> {
        let mut seen = HashSet::new();
        for rect in &self.free {
            let sane = [rect.x, rect.y, rect.width, rect.height]
                .iter()
                .all(|v| v.is_finite())
                && rect.x >= 0.0
                && rect.y >= 0.0
                && rect.width > 0.0
                && rect.height > 0.0
                && rect.x + rect.width <= 1.0 + 1e-3
                && rect.y + rect.height <= 1.0 + 1e-3;
            if !sane || !seen.insert(rect.slot.as_str()) {
                return Err(anyhow!("A free rect is out of range or repeated"));
            }
        }
        Ok(())
    }

    /// Prepares the workspace to open in an area of `width` x `height`:
    /// resolves each connection id against `known`, never refusing for a
    /// missing connection or a small screen.
    pub fn restore(&self, known: &HashSet<String>, width: i32, height: i32) -> Result<Restored> {
        let grid = self.validate()?;
        let slots = self
            .slots
            .iter()
            .map(|(slot, saved)| RestoredSlot {
                slot: slot.clone(),
                connection_id: saved.connection_id.clone(),
                kind: saved.kind,
                label: saved.label.clone(),
                sftp_path: saved.sftp_path.clone(),
                state: if saved.kind == SavedKind::Unsupported {
                    SlotState::Unsupported
                } else if known.contains(&saved.connection_id) {
                    SlotState::Ready
                } else {
                    SlotState::MissingConnection
                },
            })
            .collect();

        let (free, cramped) = match self.format {
            SavedFormat::Grid => {
                let cells = grid.layout(width, height).cells;
                let cramped = cells.iter().filter(|c| c.cramped).map(|c| c.block.clone());
                (Vec::new(), cramped.collect())
            }
            SavedFormat::Free => {
                let rects: Vec<(String, Rect)> = self
                    .free
                    .iter()
                    .map(|r| (r.slot.clone(), pixels(r, width, height)))
                    .collect();
                let cramped = rects
                    .iter()
                    .filter(|(_, rect)| {
                        rect.width < MIN_CELL_WIDTH || rect.height < MIN_CELL_HEIGHT
                    })
                    .map(|(slot, _)| slot.clone())
                    .collect();
                (rects, cramped)
            }
        };
        Ok(Restored {
            name: self.name.clone(),
            format: self.format,
            grid,
            free,
            slots,
            cramped,
        })
    }
}

fn pixels(rect: &FreeRect, width: i32, height: i32) -> Rect {
    let scale =
        |fraction: f32, extent: i32| (f64::from(fraction) * f64::from(extent)).round() as i32;
    Rect {
        x: scale(rect.x, width),
        y: scale(rect.y, height),
        width: scale(rect.width, width),
        height: scale(rect.height, height),
    }
}

fn check_text(what: &str, value: &str, max: usize, may_be_empty: bool) -> Result<()> {
    if (value.is_empty() && !may_be_empty)
        || value.chars().count() > max
        || value.chars().any(|c| c == '\0')
    {
        return Err(anyhow!(
            "Saved workspace field `{what}` is empty, too long or has a NUL"
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotState {
    Ready,
    /// The connection is no longer in the vault. The cell stays and the
    /// caller shows what is missing (`label`).
    MissingConnection,
    /// A block kind this build does not know. Same treatment.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RestoredSlot {
    pub slot: String,
    pub connection_id: String,
    pub kind: SavedKind,
    pub label: String,
    pub sftp_path: Option<String>,
    pub state: SlotState,
}

/// What the caller needs to rebuild a workspace.
#[derive(Debug, Clone)]
pub struct Restored {
    pub name: String,
    pub format: SavedFormat,
    /// Validated; empty for the free format. A slot whose connection is gone
    /// is still in it. The caller may `remove` it if it prefers no cell.
    pub(crate) grid: Grid,
    /// Pixel rectangles for the free format.
    pub(crate) free: Vec<(String, Rect)>,
    pub slots: Vec<RestoredSlot>,
    /// Slots whose cell is under the 200x120 floor on this screen. The
    /// workspace opens anyway; the interface must show them.
    pub cramped: Vec<String>,
}

impl Restored {
    pub fn missing(&self) -> Vec<&RestoredSlot> {
        self.slots
            .iter()
            .filter(|s| s.state != SlotState::Ready)
            .collect()
    }
}

/// The content of `workspaces.bin`. Records stay raw until read.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SavedFile {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub records: Vec<Value>,
}

/// One entry of the list.
#[derive(Debug, Clone)]
pub enum SavedEntry {
    Readable(Box<SavedWorkspace>),
    /// Shown in the list as unreadable; never dropped.
    Unreadable {
        id: Option<String>,
        reason: String,
    },
}

impl SavedFile {
    pub fn entries(&self) -> Vec<SavedEntry> {
        self.records.iter().map(read_record).collect()
    }

    pub fn get(&self, id: &str) -> Option<Result<SavedWorkspace>> {
        let record = self.records.iter().find(|r| id_of(r) == Some(id))?;
        Some(match read_record(record) {
            SavedEntry::Readable(saved) => Ok(*saved),
            SavedEntry::Unreadable { reason, .. } => Err(anyhow!(reason)),
        })
    }

    /// Validates, then replaces by id or appends. Other records are untouched.
    pub fn upsert(&mut self, saved: &SavedWorkspace) -> Result<()> {
        saved.validate()?;
        let value = serde_json::to_value(saved)?;
        let position = self
            .records
            .iter()
            .position(|r| id_of(r) == Some(saved.id.as_str()));
        match position {
            Some(index) => self.records[index] = value,
            None if self.records.len() >= MAX_SAVED => {
                return Err(anyhow!("Too many saved workspaces"))
            }
            None => self.records.push(value),
        }
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.records.len();
        self.records.retain(|r| id_of(r) != Some(id));
        self.records.len() != before
    }
}

fn id_of(record: &Value) -> Option<&str> {
    record.get("id")?.as_str()
}

fn read_record(record: &Value) -> SavedEntry {
    let id = id_of(record).map(str::to_string);
    match serde_json::from_value::<SavedWorkspace>(record.clone()) {
        Ok(saved) => match saved.validate() {
            Ok(_) => SavedEntry::Readable(Box::new(saved)),
            Err(error) => SavedEntry::Unreadable {
                id,
                reason: error.to_string(),
            },
        },
        Err(error) => SavedEntry::Unreadable {
            id,
            reason: error.to_string(),
        },
    }
}

#[cfg(test)]
#[path = "workspace_save_tests.rs"]
pub(crate) mod tests;

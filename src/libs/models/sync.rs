use serde::{Deserialize, Serialize};

use super::base::BackendMessage;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncState {
    pub connected: bool,
    pub status: String,
    pub message: BackendMessage,
    pub last_sync_at: Option<String>,
    pub pending_user_code: Option<String>,
    pub verification_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncLoggedUser {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub picture_url: Option<String>,
}

/// Where a vault synchronizes to.
///
/// The order of the variants is the format of `sync_target.bin`: a new variant
/// goes at the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SyncDestination {
    #[default]
    Drive,
    GitHub,
}

/// Synchronization destination chosen for a vault.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SyncTarget {
    pub destination: SyncDestination,
    /// `owner/name` of the repository, when the destination is GitHub and the
    /// application's installation releases more than one.
    pub repository: Option<String>,
}

/// Contents of `sync_target.bin`. Its own file because the local format is
/// positional: one more field in `AppSettings` would invalidate the vaults that
/// already exist.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncTargetBinPayload {
    pub version: u32,
    pub target: SyncTarget,
    /// The destination was changed and has not yet received the complete state.
    /// The batches already confirmed at the previous destination left the queue,
    /// so only a snapshot carries to the new one what this device has.
    pub needs_seed: bool,
}

impl SyncState {
    pub fn idle(message: impl Into<BackendMessage>) -> Self {
        Self {
            connected: false,
            status: "idle".to_string(),
            message: message.into(),
            last_sync_at: None,
            pending_user_code: None,
            verification_url: None,
        }
    }

    pub fn ok(message: impl Into<BackendMessage>, last_sync_at: Option<String>) -> Self {
        Self {
            connected: true,
            status: "ok".to_string(),
            message: message.into(),
            last_sync_at,
            pending_user_code: None,
            verification_url: None,
        }
    }

    pub fn error(message: impl Into<BackendMessage>) -> Self {
        Self {
            connected: false,
            status: "error".to_string(),
            message: message.into(),
            last_sync_at: None,
            pending_user_code: None,
            verification_url: None,
        }
    }
}

// Per-file conflict resolution — `SyncConflict*`, `SyncKeepSide` and the
// result of the recovery probe — was removed along with the fixed-file scheme
// on Drive. The mutation log reconciles field by field, with the logical
// clock, and has no question to ask the user.

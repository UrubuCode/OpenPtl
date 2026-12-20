use serde::{Deserialize, Serialize};

/// A group of connections. It can sit inside another one.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Group {
    pub id: String,
    pub name: String,
    /// Empty at the root.
    pub parent_id: String,
    pub created_at: i64,
    /// Id from the `libs::group_style` table. Empty is the default.
    ///
    /// It comes after `created_at` and never before: `groups.bin` is positional,
    /// and a field in the middle would scramble what is already written. Adding
    /// one here works because this file is derived from the mutation log, which
    /// stores groups field by field, in JSON, and tolerates a missing one.
    pub color: String,
    pub icon: String,
}

/// Which folder a connection is in. With no record, it is at the root.
///
/// One record per connection, not a list inside the folder: two devices that
/// move different connections into the same folder do not overwrite each other.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Placement {
    /// The connection's id.
    pub id: String,
    pub group_id: String,
}

/// Contents of `groups.bin`. Its own file because `ConnectionProfile` is
/// positional: one more field would invalidate the vaults that exist.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct GroupsBinPayload {
    pub version: u32,
    pub groups: Vec<Group>,
    pub places: Vec<Placement>,
}

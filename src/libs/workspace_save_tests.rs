use super::*;
use crate::libs::workspace_grid::Direction;
use serde_json::json;

fn slot(connection: &str, kind: SavedKind, path: Option<&str>) -> SavedSlot {
    SavedSlot {
        connection_id: connection.into(),
        kind,
        label: format!("name of {connection}"),
        sftp_path: path.map(str::to_string),
    }
}

/// Two slots on the SAME connection, one with an SFTP folder.
pub(crate) fn sample(id: &str) -> SavedWorkspace {
    let mut grid = Grid::single("s1");
    let _ = grid.insert("s2", None, (1600, 900)).expect("insert");
    let _ = grid.insert("s3", None, (1600, 900)).expect("insert");
    SavedWorkspace {
        id: id.into(),
        name: "Daily".into(),
        format: SavedFormat::Grid,
        tree: grid.tree().cloned(),
        free: Vec::new(),
        slots: BTreeMap::from([
            ("s1".into(), slot("c1", SavedKind::Ssh, None)),
            (
                "s2".into(),
                slot("c1", SavedKind::Sftp, Some("/srv/secret-folder")),
            ),
            (
                "s3".into(),
                slot("c2", SavedKind::SshSftp, Some("/var/log")),
            ),
        ]),
        saved_at: 0,
    }
}

fn known(ids: &[&str]) -> HashSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

#[test]
fn workspace_save_round_trips_and_keeps_sftp_paths() {
    let saved = sample("w1");
    let mut file = SavedFile::default();
    file.upsert(&saved).expect("upsert");
    let text = serde_json::to_string(&file).expect("json");
    let back: SavedFile = serde_json::from_str(&text).expect("parse");
    let read = back.get("w1").expect("there").expect("readable");
    assert_eq!(read, saved);
    assert_eq!(
        read.slots["s2"].sftp_path.as_deref(),
        Some("/srv/secret-folder")
    );
    assert_eq!(read.slots["s3"].sftp_path.as_deref(), Some("/var/log"));
}

#[test]
fn workspace_save_same_connection_in_two_slots() {
    let restored = sample("w")
        .restore(&known(&["c1", "c2"]), 1600, 900)
        .expect("restore");
    let of_c1 = restored
        .slots
        .iter()
        .filter(|s| s.connection_id == "c1")
        .count();
    assert_eq!(of_c1, 2);
    assert!(restored.missing().is_empty());
    assert_eq!(restored.grid.blocks().len(), 3);
}

#[test]
fn workspace_save_missing_connection_marks_the_slot_and_loads() {
    let restored = sample("w")
        .restore(&known(&["c2"]), 1600, 900)
        .expect("restore");
    let missing = restored.missing();
    assert_eq!(missing.len(), 2);
    assert!(missing
        .iter()
        .all(|s| s.state == SlotState::MissingConnection));
    assert_eq!(missing[0].label, "name of c1");
    assert_eq!(restored.grid.blocks().len(), 3, "the cell stays");
    let ready = restored.slots.iter().find(|s| s.slot == "s3").expect("s3");
    assert_eq!(ready.state, SlotState::Ready);
}

#[test]
fn workspace_save_refuses_trees_that_fail_validation() {
    let leaf = |id: &str| Node::Leaf { block: id.into() };
    let mut bad = sample("w");
    // Duplicate leaves.
    bad.tree = Some(Node::Split {
        direction: Direction::Row,
        ratios: vec![0.5, 0.5],
        children: vec![leaf("s1"), leaf("s1")],
        area: true,
    });
    assert!(bad.validate().is_err());
    // A lone split.
    bad.tree = Some(Node::Split {
        direction: Direction::Row,
        ratios: vec![1.0],
        children: vec![leaf("s1")],
        area: false,
    });
    assert!(bad.validate().is_err());
    // A bad ratio.
    bad.tree = Some(Node::Split {
        direction: Direction::Row,
        ratios: vec![f32::NAN, 0.5],
        children: vec![leaf("s1"), leaf("s2")],
        area: false,
    });
    assert!(bad.validate().is_err());
    // Too deep.
    let mut deep = leaf("s1");
    for _ in 0..20 {
        deep = Node::Split {
            direction: Direction::Row,
            ratios: vec![0.5, 0.5],
            children: vec![deep, leaf("x")],
            area: false,
        };
    }
    bad.tree = Some(deep);
    assert!(bad.validate().is_err());
    // Slot table and tree disagree.
    let mut mismatch = sample("w");
    mismatch.slots.remove("s3");
    assert!(mismatch.validate().is_err());
    let mut file = SavedFile::default();
    assert!(file.upsert(&mismatch).is_err() && file.records.is_empty());
}

#[test]
fn workspace_save_small_screen_opens_flagged_never_refused() {
    let restored = sample("w")
        .restore(&known(&["c1", "c2"]), 300, 200)
        .expect("restore");
    assert!(!restored.cramped.is_empty());
    let roomy = sample("w")
        .restore(&known(&["c1", "c2"]), 1600, 900)
        .expect("restore");
    assert!(roomy.cramped.is_empty());

    let mut free = sample("f");
    free.format = SavedFormat::Free;
    free.tree = None;
    free.free = ["s1", "s2", "s3"]
        .iter()
        .enumerate()
        .map(|(i, s)| FreeRect {
            slot: s.to_string(),
            x: i as f32 * 0.3,
            y: 0.0,
            width: 0.3,
            height: 0.5,
        })
        .collect();
    assert!(free
        .restore(&known(&[]), 1600, 900)
        .expect("big")
        .cramped
        .is_empty());
    assert_eq!(
        free.restore(&known(&[]), 600, 400)
            .expect("small")
            .cramped
            .len(),
        3
    );
}

#[test]
fn workspace_save_unknown_fields_and_kinds_do_not_break_reading() {
    // A record from a build with one more field, and a kind we do not know.
    let mut record = serde_json::to_value(sample("w")).expect("value");
    record["from_the_future"] = json!({"a": 1});
    record["slots"]["s1"]["kind"] = json!("telnet");
    let file = SavedFile {
        version: 1,
        records: vec![record],
    };
    let read = file.get("w").expect("there").expect("readable");
    assert_eq!(read.slots["s1"].kind, SavedKind::Unsupported);
    let restored = read
        .restore(&known(&["c1", "c2"]), 1600, 900)
        .expect("restore");
    let s1 = restored.slots.iter().find(|s| s.slot == "s1").expect("s1");
    assert_eq!(s1.state, SlotState::Unsupported);
}

#[test]
fn workspace_save_unreadable_record_survives_rewrites() {
    let garbage = json!({"id": "bad", "name": 5});
    let mut file = SavedFile {
        version: 1,
        records: vec![garbage.clone()],
    };
    file.upsert(&sample("w1")).expect("upsert");
    assert!(file.remove("w1"));
    assert_eq!(file.records, vec![garbage]);
    let entries = file.entries();
    assert!(matches!(&entries[0], SavedEntry::Unreadable { id: Some(id), .. } if id == "bad"));
}

#[test]
fn workspace_save_upsert_replaces_by_id() {
    let mut file = SavedFile::default();
    let mut saved = sample("w1");
    file.upsert(&saved).expect("first");
    saved.name = "Renamed".into();
    file.upsert(&saved).expect("second");
    assert_eq!(file.records.len(), 1);
    assert_eq!(file.get("w1").expect("there").expect("ok").name, "Renamed");
}

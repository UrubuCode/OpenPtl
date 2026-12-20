//! The folder tree, built from the vault's loose records.
//!
//! The records come from several devices, and merging them may not form a
//! tree: a folder whose parent another device deleted, or two that were put
//! inside each other at the same time. Nothing may vanish from the screen for that, so
//! whatever has no place shows at the root.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::models::{Group, GroupsBinPayload};

/// The root's id.
pub const ROOT: &str = "";

#[derive(Default)]
pub struct GroupTree {
    groups: BTreeMap<String, Group>,
    places: HashMap<String, String>,
}

impl GroupTree {
    pub fn new(payload: GroupsBinPayload) -> Self {
        let mut tree = Self {
            groups: payload
                .groups
                .into_iter()
                .map(|group| (group.id.clone(), group))
                .collect(),
            places: payload
                .places
                .into_iter()
                .map(|place| (place.id, place.group_id))
                .collect(),
        };
        let parents: Vec<(String, String)> = tree
            .groups
            .keys()
            .map(|id| (id.clone(), tree.sound_parent(id)))
            .collect();
        for (id, parent) in parents {
            if let Some(group) = tree.groups.get_mut(&id) {
                group.parent_id = parent;
            }
        }
        tree
    }

    /// The declared parent, or the root if it does not exist or closes a cycle. Of a cycle
    /// only one folder rises, the one with the lowest id, so every device decides alike.
    fn sound_parent(&self, id: &str) -> String {
        let declared = |id: &str| {
            let parent = &self.groups.get(id)?.parent_id;
            self.groups.contains_key(parent).then_some(parent.as_str())
        };
        let Some(parent) = declared(id) else {
            return ROOT.into();
        };
        let mut lowest = id;
        let mut seen = HashSet::from([id]);
        let mut at = parent;
        while at != id {
            // A cycle further up, which this folder is not part of.
            if !seen.insert(at) {
                return parent.into();
            }
            lowest = lowest.min(at);
            let Some(next) = declared(at) else {
                return parent.into();
            };
            at = next;
        }
        if lowest == id { ROOT } else { parent }.into()
    }

    pub fn get(&self, id: &str) -> Option<&Group> {
        self.groups.get(id)
    }

    /// Folders directly inside `id`, by name.
    pub fn children(&self, id: &str) -> Vec<&Group> {
        let inside = self.groups.values().filter(|group| group.parent_id == id);
        let mut inside: Vec<_> = inside.collect();
        inside.sort_by_key(|group| (group.name.to_lowercase(), &group.id));
        inside
    }

    /// From the root down to `id`, inclusive.
    pub fn path(&self, id: &str) -> Vec<&Group> {
        let mut path = Vec::new();
        let mut at = self.groups.get(id);
        while let Some(group) = at {
            path.insert(0, group);
            at = self.groups.get(&group.parent_id);
        }
        path
    }

    /// `Clients / Marke`; empty at the root.
    pub fn label(&self, id: &str) -> String {
        let names = self.path(id).into_iter().map(|group| group.name.as_str());
        names.collect::<Vec<_>>().join(" / ")
    }

    /// The connection's folder, or the root.
    pub fn group_of(&self, connection_id: &str) -> &str {
        let place = self.places.get(connection_id).map(String::as_str);
        place
            .filter(|id| self.groups.contains_key(*id))
            .unwrap_or(ROOT)
    }

    /// `id` is inside `inside`, at any level, or is itself.
    pub fn is_within(&self, id: &str, inside: &str) -> bool {
        inside == ROOT || self.path(id).iter().any(|group| group.id == inside)
    }

    /// All of them, in tree order.
    pub fn all(&self) -> Vec<&Group> {
        let mut found = Vec::new();
        let mut waiting: Vec<&Group> = self.children(ROOT).into_iter().rev().collect();
        while let Some(group) = waiting.pop() {
            waiting.extend(self.children(&group.id).into_iter().rev());
            found.push(group);
        }
        found
    }

    /// Folder with this name inside `parent`.
    pub fn find(&self, parent: &str, name: &str) -> Option<&Group> {
        let wanted = name.trim().to_lowercase();
        let mut inside = self.children(parent).into_iter();
        inside.find(|group| group.name.to_lowercase() == wanted)
    }
}

#[cfg(test)]
mod tests {
    use super::super::models::Placement;
    use super::*;

    fn tree(groups: &[(&str, &str)], places: &[(&str, &str)]) -> GroupTree {
        let groups = groups.iter().map(|(id, parent)| Group {
            id: (*id).into(),
            name: id.to_uppercase(),
            parent_id: (*parent).into(),
            created_at: 0,
            ..Group::default()
        });
        let places = places.iter().map(|(id, group)| Placement {
            id: (*id).into(),
            group_id: (*group).into(),
        });
        GroupTree::new(GroupsBinPayload {
            version: 1,
            groups: groups.collect(),
            places: places.collect(),
        })
    }

    fn ids(groups: Vec<&Group>) -> Vec<&str> {
        groups.into_iter().map(|group| group.id.as_str()).collect()
    }

    #[test]
    fn folders_nest_and_know_their_path() {
        let tree = tree(
            &[("b", ""), ("a", ""), ("a2", "a"), ("a1", "a"), ("x", "a1")],
            &[("loja", "x"), ("velha", "sumiu")],
        );
        assert_eq!(ids(tree.children(ROOT)), ["a", "b"]);
        assert_eq!(ids(tree.all()), ["a", "a1", "x", "a2", "b"]);
        assert_eq!(tree.label("x"), "A / A1 / X");
        assert_eq!(tree.group_of("loja"), "x");
        assert_eq!(tree.group_of("velha"), ROOT, "the folder no longer exists");
        assert_eq!(tree.group_of("nunca"), ROOT);
        assert!(tree.is_within("x", "a") && tree.is_within("x", "x"));
        assert!(tree.is_within("x", ROOT) && !tree.is_within("a", "x"));
        assert_eq!(tree.find("a", " A1 ").expect("find").id, "a1");
        assert!(tree.find(ROOT, "a1").is_none());
    }

    #[test]
    fn nothing_disappears_when_the_records_do_not_form_a_tree() {
        // `c` and `d` inside each other; `e` hanging off the cycle; `f` with no parent.
        let tree = tree(
            &[
                ("c", "d"),
                ("d", "c"),
                ("e", "d"),
                ("f", "sumiu"),
                ("g", "g"),
            ],
            &[],
        );
        assert_eq!(ids(tree.children(ROOT)), ["c", "f", "g"]);
        assert_eq!(ids(tree.all()), ["c", "d", "e", "f", "g"]);
        assert_eq!(tree.label("e"), "C / D / E");
    }
}

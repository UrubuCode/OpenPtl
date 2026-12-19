//! A árvore de pastas, a partir dos registros soltos do cofre.
//!
//! Os registros vêm de vários aparelhos, e a junção deles pode não formar uma
//! árvore: uma pasta cujo pai outro aparelho excluiu, ou duas que foram postas
//! uma dentro da outra ao mesmo tempo. Nada pode sumir da tela por isso, então
//! o que não tem lugar aparece na raiz.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::models::{Group, GroupsBinPayload};

/// O id da raiz.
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

    /// O pai declarado, ou a raiz se ele não existe ou fecha um ciclo. Do ciclo
    /// só uma pasta sobe, a de menor id, para todo aparelho decidir igual.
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
            // Um ciclo mais acima, do qual esta pasta não faz parte.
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

    /// Pastas diretamente dentro de `id`, por nome.
    pub fn children(&self, id: &str) -> Vec<&Group> {
        let inside = self.groups.values().filter(|group| group.parent_id == id);
        let mut inside: Vec<_> = inside.collect();
        inside.sort_by_key(|group| (group.name.to_lowercase(), &group.id));
        inside
    }

    /// Da raiz até `id`, inclusive.
    pub fn path(&self, id: &str) -> Vec<&Group> {
        let mut path = Vec::new();
        let mut at = self.groups.get(id);
        while let Some(group) = at {
            path.insert(0, group);
            at = self.groups.get(&group.parent_id);
        }
        path
    }

    /// `Clientes / Marke`; vazio na raiz.
    pub fn label(&self, id: &str) -> String {
        let names = self.path(id).into_iter().map(|group| group.name.as_str());
        names.collect::<Vec<_>>().join(" / ")
    }

    /// A pasta da conexão, ou a raiz.
    pub fn group_of(&self, connection_id: &str) -> &str {
        let place = self.places.get(connection_id).map(String::as_str);
        place
            .filter(|id| self.groups.contains_key(*id))
            .unwrap_or(ROOT)
    }

    /// `id` está em `inside`, em qualquer nível, ou é a própria.
    pub fn is_within(&self, id: &str, inside: &str) -> bool {
        inside == ROOT || self.path(id).iter().any(|group| group.id == inside)
    }

    /// Todas, em ordem de árvore.
    pub fn all(&self) -> Vec<&Group> {
        let mut found = Vec::new();
        let mut waiting: Vec<&Group> = self.children(ROOT).into_iter().rev().collect();
        while let Some(group) = waiting.pop() {
            waiting.extend(self.children(&group.id).into_iter().rev());
            found.push(group);
        }
        found
    }

    /// Pasta com este nome dentro de `parent`.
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
        assert_eq!(tree.group_of("velha"), ROOT, "a pasta não existe mais");
        assert_eq!(tree.group_of("nunca"), ROOT);
        assert!(tree.is_within("x", "a") && tree.is_within("x", "x"));
        assert!(tree.is_within("x", ROOT) && !tree.is_within("a", "x"));
        assert_eq!(tree.find("a", " A1 ").expect("achar").id, "a1");
        assert!(tree.find(ROOT, "a1").is_none());
    }

    #[test]
    fn nothing_disappears_when_the_records_do_not_form_a_tree() {
        // `c` e `d` uma dentro da outra; `e` pendurada no ciclo; `f` sem pai.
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

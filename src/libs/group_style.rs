//! Colour and icon of a group: what the person picks to recognize the group
//! at a glance, without reading the name.
//!
//! Two tables of text, for the same reason as the platforms: the stored id is
//! a stable word (`ambar`, `servidor`), and not a `#rrggbb` nor a
//! file path. A hex stored in the vault would not know how to lighten in the light
//! theme, and a stored path would break the day the SVG moved
//! elsewhere. The id survives both.
//!
//! Empty is the default, always. A group created before this version, or created
//! by a device that does not know it, arrives here with both fields empty and
//! shows up with the desktop icon in amber — which is exactly how
//! it appeared before.

/// The colours offered. The shade itself is the theme's decision, in
/// `ui/theme/group-style.slint`: only the list of what exists lives here.
///
/// The **first** is the default, what a group with no choice shows. Taking the
/// default from the order, instead of keeping it in a separate constant, prevents
/// the two from silently disagreeing.
pub const COLOURS: &[&str] = &[
    "ambar", "azul", "verde", "roxo", "rosa", "vermelho", "ciano", "cinza",
];

/// The icons offered, by the name of the SVG in `assets/icons/`.
///
/// Chosen among those the program already draws: a new set just for
/// this would be more download weight than help for whoever is organizing.
pub const ICONS: &[&str] = &[
    "workspace",
    "server",
    "globe",
    "security",
    "key",
    "terminal",
    "files",
    "chip",
    "archive",
    "home",
    "bot",
    "notes",
];

/// Accepts what is in the table, and empty, which is the default.
///
/// Rejecting the unknown is the point: an id that comes from another, newer
/// device cannot become some colour on screen without anyone knowing why.
pub fn is_colour(id: &str) -> bool {
    id.is_empty() || COLOURS.contains(&id)
}

pub fn is_icon(id: &str) -> bool {
    id.is_empty() || ICONS.contains(&id)
}

/// Keeps only what the table knows. The rest becomes the default, silently: a
/// group with a strange colour is still a group, and hiding the group would be worse.
pub fn clean_colour(id: &str) -> String {
    if is_colour(id) {
        id.into()
    } else {
        String::new()
    }
}

pub fn clean_icon(id: &str) -> String {
    if is_icon(id) {
        id.into()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ids_are_unique() {
        for table in [COLOURS, ICONS] {
            let mut seen = std::collections::BTreeSet::new();
            for id in table {
                assert!(seen.insert(*id), "{id} appears twice");
            }
        }
    }

    /// The default lives in three places, and all three must agree.
    ///
    /// Here is the truth; `ui/theme/group-style.slint` decides how it
    /// looks, and `ui/components/style-picker.slint` decides which cell is
    /// marked when the person has not chosen anything yet. Changing the default in just
    /// one would leave the picker marking one colour and the card showing another.
    #[test]
    fn the_defaults_agree_everywhere() {
        let picker = std::fs::read_to_string("ui/components/style-picker.slint")
            .expect("ui/components/style-picker.slint is gone");
        for id in [COLOURS[0], ICONS[0]] {
            assert!(
                picker.contains(&format!("== \"\" && id == \"{id}\"")),
                "the picker does not mark {id} as the default",
            );
        }
    }

    /// Every icon offered MUST exist on disk.
    ///
    /// Offering an icon that does not load would give an empty cell in the picker,
    /// and empty is indistinguishable from "has not loaded yet".
    #[test]
    fn every_offered_icon_exists() {
        for id in ICONS {
            let path = format!("assets/icons/{id}.svg");
            assert!(
                std::path::Path::new(&path).exists(),
                "the picker offers {path}, which does not exist",
            );
        }
    }

    /// The Slint table MUST know every id from here, in both directions.
    #[test]
    fn the_slint_table_knows_every_choice() {
        let source = std::fs::read_to_string("ui/theme/group-style.slint")
            .expect("ui/theme/group-style.slint is gone");

        for id in COLOURS {
            assert!(
                source.contains(&format!("\"{id}\"")),
                "the theme does not know the colour {id}",
            );
        }
        for id in ICONS {
            assert!(
                source.contains(&format!("\"{id}\"")),
                "the theme does not know the icon {id}",
            );
        }
    }

    #[test]
    fn the_unknown_becomes_the_default() {
        assert_eq!(clean_colour("azul"), "azul");
        assert_eq!(clean_colour(""), "");
        assert_eq!(clean_colour("fucsia-neon"), "");
        assert_eq!(clean_icon("chip"), "chip");
        assert_eq!(clean_icon("../../etc/passwd"), "");
    }
}

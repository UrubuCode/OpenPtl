//! Ordering a list area, in one place.
//!
//! Sorting happens in Rust and not in Slint because Slint's `for` walks a
//! model and cannot reorder it — and because the order belongs to the data,
//! not to the drawing. It lives here, and not once per flow, because five
//! areas sort by the same two questions: the name, and when it happened.

use super::ListSort;

/// Orders `items` in place.
///
/// `name` is what A to Z reads, and `when` is the seconds the area counts as
/// "recent" — created, changed, last connected: each area decides, and that is
/// why it is a closure and not a field.
///
/// An area with no date passes `|_| 0`, and then `Newest` and `Oldest` fall
/// back to the name rather than to the order the vault happened to store
/// things in. That order is not wrong so much as arbitrary, and arbitrary
/// looks broken: the same list, asked the same question, would answer
/// differently after an edit. Such an area must also leave `SortMenu::dated`
/// off, so the two orders are never offered where nothing can answer them.
pub fn order<T>(
    items: &mut [T],
    sort: ListSort,
    name: impl Fn(&T) -> String,
    when: impl Fn(&T) -> i64,
) {
    match sort {
        // Case-insensitively: nobody reading a list puts `Web` before `api`.
        ListSort::AZ => items.sort_by_key(|item| name(item).to_lowercase()),
        ListSort::ZA => items.sort_by_key(|item| std::cmp::Reverse(name(item).to_lowercase())),
        // The name breaks the tie, so two things made in the same second do
        // not swap places between one drawing and the next.
        ListSort::Newest => {
            items.sort_by_key(|item| (std::cmp::Reverse(when(item)), name(item).to_lowercase()));
        }
        ListSort::Oldest => items.sort_by_key(|item| (when(item), name(item).to_lowercase())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(items: &[(&str, i64)]) -> Vec<(String, i64)> {
        items
            .iter()
            .map(|(name, when)| ((*name).to_string(), *when))
            .collect()
    }

    fn names(items: &[(String, i64)]) -> Vec<&str> {
        items.iter().map(|(name, _)| name.as_str()).collect()
    }

    fn sorted(sort: ListSort) -> Vec<&'static str> {
        let mut items = named(&[("web", 30), ("Api", 10), ("db", 20)]);
        order(&mut items, sort, |item| item.0.clone(), |item| item.1);
        // Leaked so the test reads as the list it is comparing.
        names(&items)
            .into_iter()
            .map(|name| Box::leak(name.to_string().into_boxed_str()) as &str)
            .collect()
    }

    /// Upper and lower case sort together: a list with `Api` among `db` and
    /// `web` would otherwise put every capital first, which reads as unsorted.
    #[test]
    fn a_to_z_ignores_case() {
        assert_eq!(sorted(ListSort::AZ), ["Api", "db", "web"]);
    }

    #[test]
    fn z_to_a_is_the_other_way_round() {
        assert_eq!(sorted(ListSort::ZA), ["web", "db", "Api"]);
    }

    #[test]
    fn newest_counts_down_and_oldest_counts_up() {
        assert_eq!(sorted(ListSort::Newest), ["web", "db", "Api"]);
        assert_eq!(sorted(ListSort::Oldest), ["Api", "db", "web"]);
    }

    /// With no date, both orders answer by name instead of by whatever order
    /// the vault stored things in — which changes under the person's feet.
    #[test]
    fn with_no_date_the_name_decides() {
        for sort in [ListSort::Newest, ListSort::Oldest] {
            let mut items = named(&[("web", 0), ("Api", 0), ("db", 0)]);
            order(&mut items, sort, |item| item.0.clone(), |_| 0);
            assert_eq!(names(&items), ["Api", "db", "web"], "{sort:?}");
        }
    }

    /// Two made in the same second keep a fixed order, so the list does not
    /// shuffle between one drawing and the next.
    #[test]
    fn a_tie_is_broken_by_the_name() {
        let mut items = named(&[("web", 10), ("api", 10)]);
        order(
            &mut items,
            ListSort::Newest,
            |item| item.0.clone(),
            |item| item.1,
        );
        assert_eq!(names(&items), ["api", "web"]);
    }
}

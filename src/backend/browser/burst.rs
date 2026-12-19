//! A rate limit on how many distinct passwords the extension may take
//! without the person seeing it.
//!
//! The origin check in `items.rs` compares the origin the CLIENT sends with
//! the addresses stored in the login. That defends against a *page* asking
//! for another site's password. It does not defend against the extension
//! itself: the listing already hands out each login's addresses, so a
//! compromised extension can walk the list and ask for every secret while
//! quoting each item's own origin. Every request passes.
//!
//! So the comment in `approval.rs` — "without this barrier a compromised
//! extension would take every password at once and in silence" — was only
//! half true. This closes the "in silence" half: past a handful of distinct
//! logins in a few minutes, the next one has to be confirmed in the window.
//!
//! It does not stop a patient attacker, and it is not meant to. Draining a
//! vault one approval at a time is a different, visible, slow attack, and
//! the person gets to watch it happen.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a delivery counts against the limit.
const WINDOW: Duration = Duration::from_secs(5 * 60);
/// Distinct logins that may be delivered inside the window before the next
/// one needs confirmation. A person filling forms touches one or two sites
/// in five minutes; eight is already generous.
const LIMIT: usize = 8;

#[derive(Default)]
pub(super) struct BurstGuard {
    recent: Mutex<VecDeque<(Instant, String)>>,
}

impl BurstGuard {
    /// Records a delivery and says whether this one is over the limit.
    ///
    /// Asking twice for the same login does not count twice: a form that
    /// fills, fails and fills again is ordinary, and would otherwise trip
    /// the limit on its own.
    pub(super) fn over_limit(&self, item: &str) -> bool {
        let Ok(mut recent) = self.recent.lock() else {
            // A poisoned lock must not become free access.
            return true;
        };

        let now = Instant::now();
        while recent
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) > WINDOW)
        {
            recent.pop_front();
        }

        if recent.iter().any(|(_, seen)| seen == item) {
            return false;
        }
        if recent.len() >= LIMIT {
            return true;
        }
        recent.push_back((now, item.to_string()));
        false
    }

    /// Forgets everything. Used when the vault locks: the count belongs to
    /// an open session, and holding it across a lock would make the first
    /// delivery after unlocking look like the ninth.
    pub(super) fn forget(&self) {
        if let Ok(mut recent) = self.recent.lock() {
            recent.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_deliveries_pass() {
        let guard = BurstGuard::default();
        for index in 0..LIMIT {
            assert!(!guard.over_limit(&format!("item-{index}")), "{index}");
        }
    }

    #[test]
    fn one_past_the_limit_has_to_be_confirmed() {
        let guard = BurstGuard::default();
        for index in 0..LIMIT {
            guard.over_limit(&format!("item-{index}"));
        }
        assert!(guard.over_limit("item-new"));
    }

    /// The same login twice is a retry, not a sweep.
    #[test]
    fn asking_again_for_the_same_login_is_free() {
        let guard = BurstGuard::default();
        for _ in 0..LIMIT * 3 {
            assert!(!guard.over_limit("the-same-one"));
        }
    }

    #[test]
    fn forgetting_starts_the_count_over() {
        let guard = BurstGuard::default();
        for index in 0..LIMIT {
            guard.over_limit(&format!("item-{index}"));
        }
        assert!(guard.over_limit("item-new"));
        guard.forget();
        assert!(!guard.over_limit("item-new"));
    }
}

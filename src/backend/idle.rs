//! When an open vault locks itself.
//!
//! Two clocks, not one, and the difference between them is the whole point.
//!
//! **The short one** is the inactivity timeout the person configures. Any
//! activity postpones it, including an approved application's: an AI working
//! through a long job, or the extension filling forms, is work happening, and
//! locking in the middle of it is how a security control becomes the thing
//! people turn off.
//!
//! **The ceiling** is the longest the vault may stay open at all, and only
//! the PERSON postpones it. An application cannot move it, by any amount, for
//! any reason.
//!
//! Without the ceiling the first clock is worth little: an approved
//! application that asks for anything every few minutes keeps the vault open
//! forever, and the extension already did exactly that. Approving an
//! application says what it may do; it does not say how long the master key
//! stays in memory while nobody is at the machine.
//!
//! The rule that comes out of the two: with you there, it stays open; with
//! you away and an application busy, it runs to the ceiling and locks. The
//! worst case stops being "all night" and becomes "two hours".

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::Backend;
use crate::libs::models::VaultStatus;

pub(super) struct IdleClock {
    /// Last activity of any kind. Postponed by anyone.
    last: Mutex<Instant>,
    /// Last activity of the PERSON. Only they postpone it.
    present: Mutex<Instant>,
}

impl IdleClock {
    pub(super) fn new() -> Self {
        let now = Instant::now();
        Self {
            last: Mutex::new(now),
            present: Mutex::new(now),
        }
    }

    /// An application did something. Postpones the short clock only.
    pub(super) fn touch(&self) {
        if let Ok(mut last) = self.last.lock() {
            *last = Instant::now();
        }
    }

    /// The person did something. Postpones both.
    pub(super) fn touch_present(&self) {
        self.touch();
        if let Ok(mut present) = self.present.lock() {
            *present = Instant::now();
        }
    }

    fn idle_for(&self) -> Option<Duration> {
        Some(self.last.lock().ok()?.elapsed())
    }

    fn away_for(&self) -> Option<Duration> {
        Some(self.present.lock().ok()?.elapsed())
    }
}

impl Backend {
    /// The person moved, typed or clicked. Cheap: called on every move.
    pub fn touch_activity(&self) {
        self.idle.touch_present();
    }

    /// Locks the vault if it is open and either clock ran out.
    ///
    /// Returns the new state only when it actually locked. The short limit
    /// comes from the vault's own settings; the ceiling from this device's
    /// preferences, because it is about who can walk up to this machine.
    pub fn lock_if_idle(&self) -> Option<VaultStatus> {
        let status = self.status().ok()?;
        if status.locked || !status.initialized {
            self.touch_activity();
            return None;
        }

        let minutes = self.settings().ok()?.inactivity_lock_minutes;
        if self.idle_limit_passed(minutes) || self.standby_limit_passed() {
            return self.lock().ok();
        }
        None
    }

    fn idle_limit_passed(&self, minutes: u32) -> bool {
        let Some(idle) = self.idle.idle_for() else {
            return false;
        };
        idle >= Duration::from_secs(u64::from(minutes) * 60)
    }

    /// The ceiling. Zero turns it off, for whoever wants it off.
    fn standby_limit_passed(&self) -> bool {
        let minutes = crate::libs::preferences::load().standby_lock_minutes;
        if minutes == 0 {
            return false;
        }
        let Some(away) = self.idle.away_for() else {
            return false;
        };
        away >= Duration::from_secs(u64::from(minutes) * 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An application's activity must NOT move the ceiling.
    ///
    /// This is the whole reason there are two clocks. If `touch` moved both,
    /// a client asking for anything every few minutes would keep the master
    /// key in memory for as long as it cared to.
    #[test]
    fn only_the_person_moves_the_ceiling() {
        let clock = IdleClock::new();
        std::thread::sleep(Duration::from_millis(20));

        let away_before = clock.away_for().expect("clock");
        clock.touch();
        let away_after = clock.away_for().expect("clock");
        assert!(
            away_after >= away_before,
            "application activity must not renew the ceiling",
        );
        assert!(
            clock.idle_for().expect("clock") < away_after,
            "but it must postpone the short clock",
        );
    }

    #[test]
    fn the_person_moves_both() {
        let clock = IdleClock::new();
        std::thread::sleep(Duration::from_millis(20));

        clock.touch_present();
        let away = clock.away_for().expect("clock");
        assert!(
            away < Duration::from_millis(20),
            "the ceiling went back to zero"
        );
    }
}

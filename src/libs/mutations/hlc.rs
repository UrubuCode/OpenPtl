use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Hybrid logical clock.
///
/// The `wall` stays readable to the user, but the order never depends on it
/// alone: two devices with different clocks still produce a coherent sequence
/// because the receiver moves its own clock forward to the largest value
/// seen. Ordering by creation date on Drive would not work — it records when
/// the file was uploaded, not when the change happened, and a device that
/// stayed offline would overwrite newer edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub struct Hlc {
    pub wall: i64,
    pub counter: u32,
}

/// Complete stamp of an operation. The `device` is the final tie-break: without it,
/// two devices generating the same `Hlc` would apply different orders and the
/// state would diverge silently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Stamp {
    pub hlc: Hlc,
    pub device: Uuid,
}

impl Stamp {
    pub fn new(hlc: Hlc, device: Uuid) -> Self {
        Self { hlc, device }
    }
}

/// How far ahead of ours a remote clock may be and still be accepted.
const MAX_CLOCK_SKEW_SECONDS: i64 = 24 * 60 * 60;

/// Clock generator, kept together with the local state.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct HlcClock {
    last: Hlc,
}

impl HlcClock {
    /// Stamps a local operation.
    pub fn tick(&mut self, now: i64) -> Hlc {
        if now > self.last.wall {
            self.last = Hlc {
                wall: now,
                counter: 0,
            };
        } else {
            self.last.counter = self.last.counter.saturating_add(1);
        }
        self.last
    }

    /// Absorbs the stamp of a received batch. Calling this when applying remote
    /// mutations is what guarantees causality: an edit made after seeing the
    /// other device's change gets a larger stamp, even with the wall clock
    /// running behind.
    pub fn observe(&mut self, remote: Hlc, now: i64) -> Hlc {
        // A remote clock far ahead drags every device along with it: the
        // `wall` stops meaning time and every future local edit is born
        // behind, until the real clock catches up. Causality survives, the
        // readability of the dates does not.
        //
        // Accepting up to a day ahead covers a badly configured time zone and a
        // clock that is off without letting 2099 through. Beyond that, the batch is applied
        // (the CRDT is commutative) but does not advance the clock.
        let remote_wall = remote.wall.min(now.saturating_add(MAX_CLOCK_SKEW_SECONDS));
        let remote = Hlc {
            wall: remote_wall,
            counter: remote.counter,
        };

        let wall = now.max(self.last.wall).max(remote.wall);
        let counter = if wall == self.last.wall && wall == remote.wall {
            self.last.counter.max(remote.counter).saturating_add(1)
        } else if wall == self.last.wall {
            self.last.counter.saturating_add(1)
        } else if wall == remote.wall {
            remote.counter.saturating_add(1)
        } else {
            0
        };
        self.last = Hlc { wall, counter };
        self.last
    }

    pub fn last(&self) -> Hlc {
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frozen_clock_still_advances_the_counter() {
        let mut clock = HlcClock::default();
        let first = clock.tick(100);
        let second = clock.tick(100);
        assert!(second > first);
        assert_eq!(second.wall, 100);
        assert_eq!(second.counter, 1);
    }

    #[test]
    fn a_clock_that_goes_backwards_never_produces_an_older_stamp() {
        let mut clock = HlcClock::default();
        let first = clock.tick(500);
        let second = clock.tick(10);
        assert!(second > first);
        assert_eq!(second.wall, 500);
    }

    #[test]
    fn observing_a_future_remote_stamp_pulls_the_local_clock_forward() {
        let mut clock = HlcClock::default();
        clock.tick(100);
        let observed = clock.observe(
            Hlc {
                wall: 9_000,
                counter: 3,
            },
            120,
        );
        assert_eq!(observed.wall, 9_000);
        assert!(observed.counter > 3);

        // A later local edit has to end up after what was observed.
        let local = clock.tick(130);
        assert!(local > observed);
    }

    #[test]
    fn the_device_breaks_ties_between_identical_clocks() {
        let hlc = Hlc {
            wall: 7,
            counter: 0,
        };
        let low = Stamp::new(hlc, Uuid::from_u128(1));
        let high = Stamp::new(hlc, Uuid::from_u128(2));
        assert!(high > low);
    }
    /// An absurdly advanced remote clock does not drag ours along.
    ///
    /// Without the ceiling, a device with its clock at 2099 made every local
    /// edit of the others be born behind until real time caught up, and the
    /// `wall` stopped meaning time.
    #[test]
    fn an_absurdly_fast_remote_clock_is_capped() {
        let agora = 1_700_000_000;
        let mut clock = HlcClock::default();
        let futuro = Hlc {
            wall: agora + 10 * 365 * 24 * 60 * 60,
            counter: 0,
        };

        let visto = clock.observe(futuro, agora);
        assert!(
            visto.wall <= agora + 24 * 60 * 60,
            "the local clock must not go to 2099: {} ",
            visto.wall
        );
    }

    /// A small drift is still absorbed: a badly configured time zone and an off
    /// clock are common and must not block convergence.
    #[test]
    fn a_small_skew_is_still_absorbed() {
        let agora = 1_700_000_000;
        let mut clock = HlcClock::default();
        let adiantado = Hlc {
            wall: agora + 600,
            counter: 3,
        };

        let visto = clock.observe(adiantado, agora);
        assert_eq!(visto.wall, agora + 600);
        assert_eq!(visto.counter, 4);
    }
}

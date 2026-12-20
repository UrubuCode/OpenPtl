//! Cancel token shared between the vault and synchronization.
//!
//! The vault cancels synchronously, from inside `lock()`, while the sync round
//! waits asynchronously in `select!`. Hence the pair of flag plus `Notify`: the
//! flag answers whoever only wants to ask, and the `Notify` wakes whoever is
//! parked on a network call.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::Notify;

#[derive(Debug, Default)]
struct Shared {
    cancelled: AtomicBool,
    notify: Notify,
}

/// Cancels work in flight. Cloning hands out another handle to the same signal.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    shared: Arc<Shared>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.shared.cancelled.store(true, Ordering::SeqCst);
        // `notify_waiters` does not keep the notification for someone who is not yet
        // waiting; the flag covers that case, and whoever waits later already finds it
        // set.
        self.shared.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.shared.cancelled.load(Ordering::SeqCst)
    }

    /// Returns when the token is cancelled. Returns at once if it already is.
    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        loop {
            let waiting = self.shared.notify.notified();
            if self.is_cancelled() {
                return;
            }
            waiting.await;
            if self.is_cancelled() {
                return;
            }
        }
    }
}

/// Cancels the token when dropped.
///
/// It is what guarantees that locking the vault, switching vaults or closing the
/// application brings down the round in flight, without depending on someone
/// remembering to call `cancel`.
#[derive(Debug)]
pub struct CancelOnDrop {
    token: CancelToken,
}

impl CancelOnDrop {
    pub fn new(token: CancelToken) -> Self {
        Self { token }
    }

    pub fn token(&self) -> CancelToken {
        self.token.clone()
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_token_is_not_cancelled() {
        assert!(!CancelToken::new().is_cancelled());
    }

    #[test]
    fn cancelling_is_visible_through_every_clone() {
        let token = CancelToken::new();
        let clone = token.clone();
        token.cancel();
        assert!(clone.is_cancelled());
    }

    #[test]
    fn dropping_the_guard_cancels() {
        let token = CancelToken::new();
        {
            let _guard = CancelOnDrop::new(token.clone());
            assert!(!token.is_cancelled());
        }
        assert!(token.is_cancelled());
    }
}

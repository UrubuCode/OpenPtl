//! Which file the editor is waiting for, and which one it holds.
//!
//! Opening reads the file on another thread, and two opens can be in flight at
//! once. The answer of a read that is no longer the one the user asked for must
//! be thrown away: installing it would leave the text of one server under the
//! session of another, and the next save would write it there.

/// One request to open a file: its identity, plus a serial so that asking for
/// the same file twice still tells the two answers apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    serial: u64,
    pub session: String,
    pub path: String,
}

/// The document the user asked for last.
#[derive(Default)]
pub struct Requests {
    next: u64,
    current: Option<Ticket>,
}

impl Requests {
    /// A new request replaces whatever was being waited for.
    pub fn begin(&mut self, session: &str, path: &str) -> Ticket {
        self.next += 1;
        let ticket = Ticket {
            serial: self.next,
            session: session.to_string(),
            path: path.to_string(),
        };
        self.current = Some(ticket.clone());
        ticket
    }

    /// Whether `ticket` is still what the user asked for. Only then may its
    /// answer be installed, and only then is a save result about this document.
    pub fn accepts(&self, ticket: &Ticket) -> bool {
        self.current.as_ref() == Some(ticket)
    }

    /// The document that is open or loading.
    pub fn current(&self) -> Option<&Ticket> {
        self.current.as_ref()
    }

    /// Nothing is open: every answer still in flight becomes stale.
    pub fn cancel(&mut self) {
        self.current = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Open A on session 1, then B on session 2: when A's read arrives last it
    /// is refused, so B's session never ends up holding A's text.
    #[test]
    fn a_late_read_of_an_older_request_is_refused() {
        let mut requests = Requests::default();
        let first = requests.begin("s1", "/etc/nginx.conf");
        let second = requests.begin("s2", "/etc/nginx.conf");

        // The answers arrive in the opposite order.
        assert!(!requests.accepts(&first));
        assert!(requests.accepts(&second));
        assert_eq!(requests.current().unwrap().session, "s2");
    }

    /// The same file asked for twice is still two requests.
    #[test]
    fn reopening_the_same_file_invalidates_the_first_answer() {
        let mut requests = Requests::default();
        let first = requests.begin("s1", "/a");
        let second = requests.begin("s1", "/a");
        assert!(!requests.accepts(&first));
        assert!(requests.accepts(&second));
    }

    /// Closing while a read is in flight: the answer finds nothing to join.
    #[test]
    fn a_cancelled_request_accepts_nothing() {
        let mut requests = Requests::default();
        let ticket = requests.begin("s1", "/a");
        requests.cancel();
        assert!(!requests.accepts(&ticket));
        assert!(requests.current().is_none());
    }
}

//! The SFTP half of a connection's settings, turned into what the library
//! and the transfer code want.
//!
//! Zero means "the library decides" for every number here, as everywhere in
//! the model. Anything else is clamped to a range that works: `russh-sftp`
//! already clamps to what the server advertises in `limits@openssh.com`, so a
//! value past that would silently do nothing and look like a broken setting.

use russh_sftp::client::Config;

use super::ConnectionOptions;

/// Allowed `(min, max)` of each numeric setting, as typed. Zero is always
/// allowed on top of these and means "the library's own value".
///
/// Requests in flight: past 64 the pipeline is already full on any link
/// and each request holds a buffer; below 1 nothing moves.
pub const SFTP_REQUESTS: (u32, u32) = (1, 64);
/// Write packet size in KiB. OpenSSH servers accept writes up to 256 KiB and
/// many cap lower; 4 KiB is the smallest size worth the per-packet overhead.
pub const SFTP_BLOCK_KB: (u32, u32) = (4, 256);
/// Reply timeout in seconds. Under 5 a busy server fails spuriously; past
/// ten minutes a dead one is never noticed.
pub const SFTP_REPLY_SECONDS: (u32, u32) = (5, 600);
/// Speed limit in KB/s. The ceiling is only a guard against a typo; the floor
/// keeps a transfer from stalling under the reply timeout.
pub const SFTP_SPEED_LIMIT_KB: (u32, u32) = (8, 10_000_000);

/// Headroom the protocol adds around a write's payload.
const PACKET_OVERHEAD: u32 = 4096;

/// What to do when a transfer's destination already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SftpConflict {
    Ask,
    Overwrite,
    Resume,
    Rename,
    Skip,
}

impl SftpConflict {
    /// An unknown word — written by a newer device — is `Ask`, the choice
    /// that never destroys anything without the person seeing it.
    pub fn from_stored(word: &str) -> Self {
        match word {
            "overwrite" => Self::Overwrite,
            "resume" => Self::Resume,
            "rename" => Self::Rename,
            "skip" => Self::Skip,
            _ => Self::Ask,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Overwrite => "overwrite",
            Self::Resume => "resume",
            Self::Rename => "rename",
            Self::Skip => "skip",
        }
    }
}

/// Zero stays zero ("the library decides"); anything else is brought into
/// range.
fn clamped(value: u32, (low, high): (u32, u32)) -> Option<u32> {
    (value != 0).then(|| value.clamp(low, high))
}

impl ConnectionOptions {
    /// The conflict policy, with an unknown stored word read as `Ask`.
    pub fn sftp_conflict(&self) -> SftpConflict {
        SftpConflict::from_stored(&self.sftp_on_conflict)
    }

    /// Bytes per second, or `None` for unlimited.
    pub fn sftp_speed_limit(&self) -> Option<u64> {
        clamped(self.sftp_speed_limit_kb, SFTP_SPEED_LIMIT_KB).map(|kb| u64::from(kb) * 1024)
    }

    /// The library's configuration with the person's choices applied. What
    /// they left at zero stays at the library's own value.
    pub fn sftp_config(&self) -> Config {
        let mut config = Config::default();
        if let Some(requests) = clamped(self.sftp_requests_in_flight, SFTP_REQUESTS) {
            config.max_concurrent_reads = requests as usize;
            config.max_concurrent_writes = requests as usize;
        }
        if let Some(kib) = clamped(self.sftp_block_size_kb, SFTP_BLOCK_KB) {
            let block = kib * 1024;
            config.max_write_packet_len = block;
            // A packet bigger than the cap would be refused by our own reader.
            config.max_packet_len = config.max_packet_len.max(block + PACKET_OVERHEAD);
        }
        if let Some(seconds) = clamped(self.sftp_reply_timeout_seconds, SFTP_REPLY_SECONDS) {
            config.request_timeout_secs = u64::from(seconds);
        }
        config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(change: impl FnOnce(&mut ConnectionOptions)) -> Config {
        let mut options = ConnectionOptions::default();
        change(&mut options);
        options.sftp_config()
    }

    #[test]
    fn zero_leaves_the_library_values() {
        let config = ConnectionOptions::default().sftp_config();
        let library = Config::default();
        assert_eq!(config.max_concurrent_reads, library.max_concurrent_reads);
        assert_eq!(config.max_write_packet_len, library.max_write_packet_len);
        assert_eq!(config.request_timeout_secs, library.request_timeout_secs);
        assert_eq!(config.max_packet_len, library.max_packet_len);
        assert_eq!(ConnectionOptions::default().sftp_speed_limit(), None);
    }

    #[test]
    fn requests_in_flight_are_clamped() {
        assert_eq!(
            with(|o| o.sftp_requests_in_flight = 1_000).max_concurrent_reads,
            64
        );
        assert_eq!(
            with(|o| o.sftp_requests_in_flight = 1_000).max_concurrent_writes,
            64
        );
        assert_eq!(
            with(|o| o.sftp_requests_in_flight = 8).max_concurrent_reads,
            8
        );
    }

    #[test]
    fn the_block_size_is_clamped_and_the_packet_cap_follows() {
        assert_eq!(
            with(|o| o.sftp_block_size_kb = 1).max_write_packet_len,
            4 * 1024
        );
        let big = with(|o| o.sftp_block_size_kb = 9_999);
        assert_eq!(big.max_write_packet_len, 256 * 1024);
        assert!(big.max_packet_len >= big.max_write_packet_len + PACKET_OVERHEAD);
    }

    #[test]
    fn the_reply_timeout_is_clamped() {
        assert_eq!(
            with(|o| o.sftp_reply_timeout_seconds = 1).request_timeout_secs,
            5
        );
        assert_eq!(
            with(|o| o.sftp_reply_timeout_seconds = 99_999).request_timeout_secs,
            600
        );
        assert_eq!(
            with(|o| o.sftp_reply_timeout_seconds = 30).request_timeout_secs,
            30
        );
    }

    #[test]
    fn the_speed_limit_is_clamped_and_in_bytes() {
        let mut options = ConnectionOptions {
            sftp_speed_limit_kb: 1,
            ..ConnectionOptions::default()
        };
        assert_eq!(options.sftp_speed_limit(), Some(8 * 1024));
        options.sftp_speed_limit_kb = 500;
        assert_eq!(options.sftp_speed_limit(), Some(500 * 1024));
        options.sftp_speed_limit_kb = u32::MAX;
        assert_eq!(options.sftp_speed_limit(), Some(10_000_000 * 1024));
    }

    /// A newer device may write a policy this build has never heard of.
    #[test]
    fn an_unknown_conflict_policy_falls_back_to_ask() {
        let mut options = ConnectionOptions::default();
        for (word, expected) in [
            ("overwrite", SftpConflict::Overwrite),
            ("resume", SftpConflict::Resume),
            ("rename", SftpConflict::Rename),
            ("skip", SftpConflict::Skip),
            ("ask", SftpConflict::Ask),
            ("merge-by-magic", SftpConflict::Ask),
            ("", SftpConflict::Ask),
        ] {
            options.sftp_on_conflict = word.into();
            assert_eq!(options.sftp_conflict(), expected, "{word}");
        }
    }
}

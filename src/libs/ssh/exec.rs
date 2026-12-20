//! Run a command and collect the result, without a terminal.
//!
//! Each command opens its own channel: directory and variables do not pass from
//! one to the next, and the output comes separate from the errors, with the exit code.

use std::collections::VecDeque;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use russh::{ChannelMsg, Sig};

use super::SshSession;
use crate::libs::cancel::CancelToken;

/// Kept ceiling of each stream: half from the start, half from the end.
pub const OUTPUT_LIMIT: usize = 64 * 1024;
/// Time for the server to receive the request to end before we close.
const FAREWELL: Duration = Duration::from_millis(500);
/// `SSH_EXTENDED_DATA_STDERR`, from RFC 4254.
const STDERR: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Finished,
    TimedOut,
    Cancelled,
    /// The connection dropped before the command finished.
    Lost,
}

#[derive(Debug)]
pub struct ExecOutput {
    pub stdout: Captured,
    pub stderr: Captured,
    /// Absent when the command was cut off or killed by a signal.
    pub exit_code: Option<u32>,
    pub ended: Ended,
}

/// Start and end of a stream, without keeping the middle. What explains a
/// failure is usually at one of the ends.
#[derive(Debug)]
pub struct Captured {
    half: usize,
    head: Vec<u8>,
    tail: VecDeque<u8>,
    omitted: u64,
}

impl Captured {
    pub fn new(limit: usize) -> Self {
        Self {
            half: limit / 2,
            head: Vec::new(),
            tail: VecDeque::new(),
            omitted: 0,
        }
    }

    pub fn push(&mut self, data: &[u8]) {
        let room = self.half - self.head.len();
        let (first, rest) = data.split_at(room.min(data.len()));
        self.head.extend_from_slice(first);
        // Of a block larger than the room, only the end matters.
        let skipped = rest.len().saturating_sub(self.half);
        self.omitted += skipped as u64;
        self.tail.extend(&rest[skipped..]);
        let excess = self.tail.len().saturating_sub(self.half);
        self.tail.drain(..excess);
        self.omitted += excess as u64;
    }

    pub fn omitted(&self) -> u64 {
        self.omitted
    }

    pub fn text(&self) -> String {
        let tail: Vec<u8> = self.tail.iter().copied().collect();
        if self.omitted == 0 {
            // Together: a character may be split between the halves.
            return String::from_utf8_lossy(&[&self.head[..], &tail].concat()).into_owned();
        }
        format!(
            "{}\n[... {} bytes omitted ...]\n{}",
            String::from_utf8_lossy(&self.head),
            self.omitted,
            String::from_utf8_lossy(&tail)
        )
    }
}

impl SshSession {
    /// Runs until it finishes, the deadline passes or it is cancelled.
    ///
    /// `live` receives each piece as soon as it arrives, and whether it came from the errors.
    ///
    /// When cut off, the server gets a request to end, but many ignore it:
    /// the process may keep running there, and whoever shows the result has to say so.
    pub async fn exec(
        &self,
        command: &str,
        limit: Duration,
        cancel: &CancelToken,
        mut live: impl FnMut(&[u8], bool) + Send,
    ) -> Result<ExecOutput> {
        let mut output = ExecOutput {
            stdout: Captured::new(OUTPUT_LIMIT),
            stderr: Captured::new(OUTPUT_LIMIT),
            exit_code: None,
            ended: Ended::Finished,
        };
        let deadline = tokio::time::sleep(limit);
        tokio::pin!(deadline);

        // Opening the channel counts too: a mute server cannot hold us here.
        let mut channel = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                output.ended = Ended::Cancelled;
                return Ok(output);
            }
            () = &mut deadline => {
                output.ended = Ended::TimedOut;
                return Ok(output);
            }
            channel = self.open_channel() => channel?,
        };
        channel
            .exec(true, command)
            .await
            .context("Failed to send the command")?;

        loop {
            let message = tokio::select! {
                // The cut comes first: with endless output, it would never get a turn.
                biased;
                () = cancel.cancelled() => {
                    output.ended = Ended::Cancelled;
                    break;
                }
                () = &mut deadline => {
                    output.ended = Ended::TimedOut;
                    break;
                }
                message = channel.wait() => message,
            };
            match message {
                Some(ChannelMsg::Data { data }) => {
                    live(&data, false);
                    output.stdout.push(&data);
                }
                Some(ChannelMsg::ExtendedData { data, ext: STDERR }) => {
                    live(&data, true);
                    output.stderr.push(&data);
                }
                Some(ChannelMsg::ExitStatus { exit_status }) => {
                    output.exit_code = Some(exit_status);
                }
                Some(ChannelMsg::Failure) => {
                    return Err(anyhow!("The server does not accept running commands"));
                }
                Some(ChannelMsg::Close) => return Ok(output),
                None => {
                    if output.exit_code.is_none() {
                        output.ended = Ended::Lost;
                    }
                    return Ok(output);
                }
                Some(_) => {}
            }
        }
        let _ = tokio::time::timeout(FAREWELL, async {
            let _ = channel.signal(Sig::TERM).await;
            let _ = channel.close().await;
        })
        .await;
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_server::TestServer;
    use super::*;

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn short_output_is_kept_whole_even_with_split_characters() {
        let mut captured = Captured::new(6);
        // The "ã" falls exactly in the middle of the two halves.
        captured.push("ab\u{e3}o".as_bytes());
        assert_eq!((captured.text().as_str(), captured.omitted()), ("abão", 0));
    }

    #[test]
    fn a_flood_keeps_only_both_ends() {
        let mut captured = Captured::new(OUTPUT_LIMIT);
        captured.push(b"inicio");
        for _ in 0..160 {
            captured.push(&[b'x'; 64 * 1024]);
        }
        captured.push(b"fim");
        let total = 6 + 160 * 64 * 1024 + 3;
        assert_eq!(captured.omitted(), total - OUTPUT_LIMIT as u64);
        let text = captured.text();
        assert!(text.starts_with("inicio") && text.ends_with("fim"));
        assert!(text.len() < OUTPUT_LIMIT + 100);
    }

    #[tokio::test]
    async fn output_errors_and_exit_code_come_apart() {
        let server = TestServer::start().await;
        let session = server.session().await;
        let done = session
            .exec("misto", LONG, &CancelToken::new(), |_, _| {})
            .await;
        let done = done.expect("run");
        assert_eq!(done.stdout.text(), "saida");
        assert_eq!(done.stderr.text(), "erro");
        assert_eq!((done.exit_code, done.ended), (Some(3), Ended::Finished));
    }

    #[tokio::test]
    async fn a_command_without_end_stops_at_the_deadline() {
        let server = TestServer::start().await;
        let session = server.session().await;
        for command in ["parado", "enxurrada"] {
            let limit = Duration::from_millis(300);
            let done = session
                .exec(command, limit, &CancelToken::new(), |_, _| {})
                .await;
            let done = done.expect("run");
            assert_eq!((done.exit_code, done.ended), (None, Ended::TimedOut));
            assert!(done.stdout.text().len() < OUTPUT_LIMIT + 100);
        }
        // The connection keeps serving.
        let next = session
            .exec("misto", LONG, &CancelToken::new(), |_, _| {})
            .await;
        assert_eq!(next.expect("run").exit_code, Some(3));
    }

    #[tokio::test]
    async fn cancelling_stops_the_wait() {
        let server = TestServer::start().await;
        let session = server.session().await;
        let cancel = CancelToken::new();
        let stop = async {
            server.received("parado").await;
            cancel.cancel();
        };
        let (done, ()) = tokio::join!(session.exec("parado", LONG, &cancel, |_, _| {}), stop);
        assert_eq!(done.expect("run").ended, Ended::Cancelled);
    }
}

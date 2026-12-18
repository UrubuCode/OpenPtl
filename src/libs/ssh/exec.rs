//! Executar um comando e colher o resultado, sem terminal.
//!
//! Cada comando abre o próprio canal: pasta e variáveis não passam de um para o
//! outro, e a saída vem separada dos erros, com o código de saída.

use std::collections::VecDeque;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use russh::{ChannelMsg, Sig};

use super::SshSession;
use crate::libs::cancel::CancelToken;

/// Teto guardado de cada fluxo: metade do começo, metade do fim.
pub const OUTPUT_LIMIT: usize = 64 * 1024;
/// Tempo para o servidor receber o pedido de encerrar antes de fecharmos.
const FAREWELL: Duration = Duration::from_millis(500);
/// `SSH_EXTENDED_DATA_STDERR`, da RFC 4254.
const STDERR: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Finished,
    TimedOut,
    Cancelled,
    /// A conexão caiu antes de o comando terminar.
    Lost,
}

#[derive(Debug)]
pub struct ExecOutput {
    pub stdout: Captured,
    pub stderr: Captured,
    /// Ausente quando o comando foi cortado ou morto por um sinal.
    pub exit_code: Option<u32>,
    pub ended: Ended,
}

/// Começo e fim de um fluxo, sem guardar o meio. O que explica uma falha
/// costuma estar numa das pontas.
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
        // De um bloco maior que o espaço só o final interessa.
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
            // Juntos: um caractere pode estar partido entre as metades.
            return String::from_utf8_lossy(&[&self.head[..], &tail].concat()).into_owned();
        }
        format!(
            "{}\n[... {} bytes omitidos ...]\n{}",
            String::from_utf8_lossy(&self.head),
            self.omitted,
            String::from_utf8_lossy(&tail)
        )
    }
}

impl SshSession {
    /// Executa até terminar, vencer o prazo ou ser cancelado.
    ///
    /// `live` recebe cada pedaço assim que chega, e se veio dos erros.
    ///
    /// Cortado, o servidor recebe um pedido de encerrar, mas muitos o ignoram:
    /// o processo pode continuar lá, e quem mostra o resultado precisa dizer.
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

        // Abrir o canal também conta: um servidor mudo não pode prender aqui.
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
            .context("Falha ao enviar o comando")?;

        loop {
            let message = tokio::select! {
                // O corte vem antes: com saída sem parar, ele nunca teria vez.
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
                    return Err(anyhow!("O servidor não aceita executar comandos"));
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
        // O "ã" cai exatamente no meio das duas metades.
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
        let done = done.expect("executar");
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
            let done = done.expect("executar");
            assert_eq!((done.exit_code, done.ended), (None, Ended::TimedOut));
            assert!(done.stdout.text().len() < OUTPUT_LIMIT + 100);
        }
        // A conexão continua servindo.
        let next = session
            .exec("misto", LONG, &CancelToken::new(), |_, _| {})
            .await;
        assert_eq!(next.expect("executar").exit_code, Some(3));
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
        assert_eq!(done.expect("executar").ended, Ended::Cancelled);
    }
}

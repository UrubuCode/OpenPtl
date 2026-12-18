//! Perguntas ao usuário, uma por vez, e a espera pela resposta.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::oneshot;

use super::connections::Stop;

/// Tempo para responder, contado de quando a pergunta aparece.
pub(super) const ASK_LIMIT: Duration = Duration::from_secs(2 * 60);

const GONE: &str = "O pedido foi cancelado antes da resposta. Nada foi executado.";
const REFUSED: &str = "O usuário recusou. Não insista: pergunte a ele.";
const LATE: &str = "O usuário não respondeu a tempo na janela do OpenPtl. Nada foi executado.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionKind {
    /// `free`: depois de conectar, nenhum comando será perguntado.
    Connect {
        free: bool,
    },
    Command(String),
    /// Alterar o cofre: o que muda, linha a linha.
    Change {
        detail: String,
        destructive: bool,
    },
    /// Servidor que este cofre ainda não conhece.
    Host {
        fingerprint: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentQuestion {
    pub id: u64,
    pub kind: QuestionKind,
    /// Nome e endereço: quem responde precisa reconhecer o servidor.
    pub server: String,
    /// O nome que a IA declarou. Nada garante que seja verdade.
    pub agent: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentAnswer {
    Refuse,
    Allow,
    /// Este comando e os próximos desta conexão.
    AllowAll,
}

#[derive(Default)]
pub(super) struct Questions {
    /// Quem pergunta espera a vez aqui: outra IA não troca o que está na tela.
    turn: tokio::sync::Mutex<()>,
    slot: Mutex<Slot>,
}

#[derive(Default)]
struct Slot {
    last_id: u64,
    asked: Option<(AgentQuestion, oneshot::Sender<AgentAnswer>)>,
}

impl Questions {
    /// `Err` diz à IA por que não houve um sim.
    pub(super) async fn ask(
        &self,
        kind: QuestionKind,
        server: &str,
        agent: &str,
        limit: Duration,
        stop: &Stop,
    ) -> Result<AgentAnswer, &'static str> {
        let _turn = tokio::select! {
            biased;
            () = stop.wait() => return Err(GONE),
            turn = self.turn.lock() => turn,
        };
        let (reply, answered) = oneshot::channel();
        let id = {
            let mut slot = self.slot();
            slot.last_id += 1;
            let question = AgentQuestion {
                id: slot.last_id,
                kind,
                server: server.to_string(),
                agent: agent.to_string(),
            };
            slot.asked = Some((question, reply));
            slot.last_id
        };
        let outcome = tokio::select! {
            biased;
            () = stop.wait() => Err(GONE),
            answer = answered => match answer {
                Ok(AgentAnswer::Refuse) | Err(_) => Err(REFUSED),
                Ok(answer) => Ok(answer),
            },
            () = tokio::time::sleep(limit) => Err(LATE),
        };
        self.slot().asked.take_if(|(question, _)| question.id == id);
        outcome
    }

    pub(super) fn current(&self) -> Option<AgentQuestion> {
        let slot = self.slot();
        slot.asked.as_ref().map(|(question, _)| question.clone())
    }

    /// Resposta a uma pergunta que já saiu da tela não vale para a seguinte.
    pub(super) fn answer(&self, id: u64, answer: AgentAnswer) {
        let asked = self.slot().asked.take_if(|(question, _)| question.id == id);
        if let Some((_, reply)) = asked {
            let _ = reply.send(answer);
        }
    }

    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }
}

//! Questions to the user, one at a time, and the wait for the answer.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::oneshot;

use super::connections::Stop;
use super::credential::Given;

/// Time to answer, counted from when the question appears.
pub(super) const ASK_LIMIT: Duration = Duration::from_secs(2 * 60);

const GONE: &str = "The request was cancelled before an answer. Nothing was executed.";
const REFUSED: &str = "The user refused. Do not insist: ask them.";
const LATE: &str = "The user did not answer in time in the OpenPtl window. Nothing was executed.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionKind {
    /// `free`: after connecting, no command will be asked about.
    Connect {
        free: bool,
    },
    Command(String),
    /// A program this vault does not know asking to be recognised.
    Pairing {
        code: String,
    },
    /// Changing the vault: what changes, line by line.
    Change {
        detail: String,
        destructive: bool,
    },
    /// A server this vault does not know yet.
    Host {
        fingerprint: String,
    },
    /// Permissions the application does not hold and is asking for now.
    ///
    /// The point of asking at runtime: what the person set in the window
    /// is the standing grant, and an application should be able to need
    /// one more thing for one task without them going to configure it.
    /// What is granted this way lasts as long as the grant own window and
    /// no longer -- otherwise "temporary" becomes permanent by
    /// accumulation, which is the opposite of what the window is for.
    Scopes {
        ids: Vec<String>,
        /// Its window had run out: a yes renews what it held before too.
        renews: bool,
    },
    /// A server in the vault that this application was not released to.
    /// `app` is what the person calls it, not what it says about itself.
    Release {
        app: String,
    },
    /// The connection has nothing to sign in with. Only the window answers,
    /// with `give`.
    Credential,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentQuestion {
    pub id: u64,
    pub kind: QuestionKind,
    /// Name and address: whoever answers has to recognize the server.
    pub server: String,
    /// The name the AI declared. Nothing guarantees it is true.
    pub agent: String,
    /// The identity the channel PROVED, or the reserved one of the
    /// built-in bridge. Unlike `agent`, this is not what it said about
    /// itself -- what is granted here is written against this.
    pub key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentAnswer {
    Refuse,
    Allow,
    /// This command and the next ones of this connection.
    AllowAll,
}

/// What the window sends back.
struct Reply {
    answer: AgentAnswer,
    credential: Option<Given>,
}

#[derive(Default)]
pub(super) struct Questions {
    /// Whoever asks waits its turn here: another AI does not swap what is on
    /// the screen.
    turn: tokio::sync::Mutex<()>,
    slot: Mutex<Slot>,
}

#[derive(Default)]
struct Slot {
    last_id: u64,
    asked: Option<(AgentQuestion, oneshot::Sender<Reply>)>,
}

impl Questions {
    /// `Err` tells the AI why there was no yes.
    pub(super) async fn ask(
        &self,
        kind: QuestionKind,
        server: &str,
        agent: &str,
        key: &str,
        limit: Duration,
        stop: &Stop,
    ) -> Result<AgentAnswer, &'static str> {
        let reply = self.put(kind, server, agent, key, limit, stop).await?;
        Ok(reply.answer)
    }

    /// Asks for something to sign in with. A yes that carries nothing is a no.
    pub(super) async fn ask_credential(
        &self,
        server: &str,
        agent: &str,
        key: &str,
        stop: &Stop,
    ) -> Result<Given, &'static str> {
        let kind = QuestionKind::Credential;
        let reply = self.put(kind, server, agent, key, ASK_LIMIT, stop).await?;
        reply.credential.ok_or(REFUSED)
    }

    async fn put(
        &self,
        kind: QuestionKind,
        server: &str,
        agent: &str,
        key: &str,
        limit: Duration,
        stop: &Stop,
    ) -> Result<Reply, &'static str> {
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
                key: key.to_string(),
            };
            slot.asked = Some((question, reply));
            slot.last_id
        };
        let outcome = tokio::select! {
            biased;
            () = stop.wait() => Err(GONE),
            answer = answered => match answer {
                Ok(Reply { answer: AgentAnswer::Refuse, .. }) | Err(_) => Err(REFUSED),
                Ok(reply) => Ok(reply),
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

    /// An answer to a question that already left the screen does not count for
    /// the next one.
    pub(super) fn answer(&self, id: u64, answer: AgentAnswer) {
        self.reply(
            id,
            Reply {
                answer,
                credential: None,
            },
        );
    }

    /// The answer to a credential question.
    pub(super) fn give(&self, id: u64, credential: Given) {
        self.reply(
            id,
            Reply {
                answer: AgentAnswer::Allow,
                credential: Some(credential),
            },
        );
    }

    fn reply(&self, id: u64, reply: Reply) {
        let asked = self.slot().asked.take_if(|(question, _)| question.id == id);
        if let Some((_, waiting)) = asked {
            let _ = waiting.send(reply);
        }
    }

    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }
}

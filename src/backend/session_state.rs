//! O estado de uma sessao, como a interface precisa ve-lo.
//!
//! Fora de `sessions.rs`, que cuida de abrir e manter: ali sao as transicoes,
//! aqui e a leitura. O arquivo tambem ja nao cabia no limite de linhas.

use super::sessions::SessionState;
use super::Backend;

impl Backend {
    /// Texto do estado quando a sessão ainda não tem grade.
    ///
    /// `None` quando ela está aberta: aí a grade é que manda.
    pub fn session_status(&self, session_id: &str) -> Option<String> {
        let sessions = self.sessions.lock().ok()?;
        match &sessions.get(session_id)?.state {
            SessionState::Connecting => Some("Conectando...".to_string()),
            SessionState::AwaitingHost(text) => Some(text.clone()),
            SessionState::Failed(reason) => Some(format!("Nao foi possivel conectar: {}", reason)),
            // Sem grade a desenhar, o estado e o unico conteudo que o bloco de
            // arquivos tem para mostrar enquanto nada foi listado.
            SessionState::Browsing(_) => None,
            SessionState::Open(_) => None,
        }
    }

    /// Em que pé está a sessão, para o bloco saber o que desenhar.
    ///
    /// Texto e não enum: atravessa para o Slint, e um enum repetido dos dois
    /// lados custaria mais em sincronia do que a comparação que ele evita.
    /// Sessão que não existe devolve vazio — é o bloco que ainda não tem uma.
    pub fn session_phase(&self, session_id: &str) -> &'static str {
        let Ok(sessions) = self.sessions.lock() else {
            return "";
        };

        match sessions.get(session_id).map(|open| &open.state) {
            Some(SessionState::Connecting) => "connecting",
            Some(SessionState::AwaitingHost(_)) => "challenge",
            Some(SessionState::Failed(_)) => "failed",
            Some(SessionState::Open(_)) | Some(SessionState::Browsing(_)) => "ready",
            None => "",
        }
    }
}

impl Backend {
    /// De qual perfil veio uma sessão.
    ///
    /// Necessário para repetir a conexão depois de o usuário confirmar o host:
    /// a confirmação chega com o id da SESSÃO, e conectar pede o do PERFIL.
    pub fn session_profile(&self, session_id: &str) -> Option<String> {
        let sessions = self.sessions.lock().ok()?;
        Some(sessions.get(session_id)?.profile_id.clone())
    }
}

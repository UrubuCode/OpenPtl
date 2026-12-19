//! Leitura e entrada de uma sessao aberta: cursor, tipo e colagem.
//!
//! Separado de `sessions`, que ja cuida do ciclo de vida e passou do limite
//! de linhas. Aqui so entra o que a interface consulta ou envia.

use std::sync::Arc;

use super::sessions::SessionState;
use super::Backend;

impl Backend {
    /// Onde está o cursor da sessão, em (coluna, linha).
    pub fn terminal_cursor(&self, session_id: &str) -> (i32, i32) {
        let emulator = {
            let Ok(sessions) = self.sessions.lock() else {
                return (0, 0);
            };
            match sessions.get(session_id) {
                Some(open) => Arc::clone(&open.emulator),
                None => return (0, 0),
            }
        };

        emulator.lock().map(|term| term.cursor()).unwrap_or((0, 0))
    }
}

impl Backend {
    /// A sessão é só de navegação, sem shell?
    ///
    /// Decide o tipo do bloco: um perfil só de SFTP abre explorador de
    /// arquivos, não terminal.
    pub fn session_is_browsing(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(session_id).map(|open| open.browse))
            .unwrap_or(false)
    }

    /// A sessão está pronta para receber um pedido de SFTP?
    ///
    /// Diferente de `session_is_browsing`, que responde pela INTENÇÃO: aquele
    /// é um sinalizador gravado na abertura e já vale verdadeiro antes do
    /// handshake. Confundir os dois foi o que fez o explorador pedir a
    /// listagem no instante em que o bloco nasceu, receber "a conexão ainda
    /// está abrindo" e nunca mais tentar.
    pub fn session_is_live(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .ok()
            .and_then(|sessions| {
                sessions.get(session_id).map(|open| {
                    matches!(
                        open.state,
                        SessionState::Open(_) | SessionState::Browsing(_)
                    )
                })
            })
            .unwrap_or(false)
    }
    /// O perfil só faz transferência de arquivos?
    ///
    /// Lido do perfil e não da sessão: o bloco abre antes do handshake
    /// terminar, então o estado ainda é `Connecting`.
    pub fn profile_is_browsing(&self, profile_id: &str) -> bool {
        self.connection(profile_id)
            .map(|profile| {
                // Pergunta a tabela de protocolos, e nao a dois nomes fixos:
                // quando o RDP entrar, "so arquivos" tera de continuar
                // significando "nenhum dos protocolos abre terminal".
                let supported = profile.protocols.clone();
                crate::libs::protocols::has_files(&supported)
                    && !crate::libs::protocols::has_shell(&supported)
            })
            .unwrap_or(false)
    }
}

impl Backend {
    /// Cola texto na sessão, entre colchetes quando o programa remoto pediu.
    ///
    /// A colagem entre colchetes é de segurança, não de conforto: envolvida em
    /// `ESC[200~`/`ESC[201~`, o shell trata o conteúdo como texto e NÃO o
    /// executa, mesmo que traga uma quebra de linha. Sem isso, colar algo que
    /// termina em nova linha roda o comando sem o usuário confirmar.
    pub fn session_paste(&self, id: &str, bytes: Vec<u8>) {
        let emulator = self
            .sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(id).map(|open| Arc::clone(&open.emulator)));
        let bracketed = emulator
            .and_then(|term| term.lock().ok().map(|term| term.bracketed_paste()))
            .unwrap_or(false);

        if !bracketed {
            self.session_send(id, bytes);
            return;
        }

        let mut payload = Vec::with_capacity(bytes.len() + 12);
        payload.extend_from_slice(b"\x1b[200~");
        payload.extend_from_slice(&bytes);
        payload.extend_from_slice(b"\x1b[201~");
        self.session_send(id, payload);
    }
}

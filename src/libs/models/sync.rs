use serde::{Deserialize, Serialize};

use super::base::BackendMessage;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncState {
    pub connected: bool,
    pub status: String,
    pub message: BackendMessage,
    pub last_sync_at: Option<String>,
    pub pending_user_code: Option<String>,
    pub verification_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncLoggedUser {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub picture_url: Option<String>,
}

/// Para onde um cofre sincroniza.
///
/// A ordem das variantes é o formato de `sync_target.bin`: variante nova
/// entra no fim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SyncDestination {
    #[default]
    Drive,
    GitHub,
}

/// Destino de sincronização escolhido para um cofre.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SyncTarget {
    pub destination: SyncDestination,
    /// `dono/nome` do repositório, quando o destino é o GitHub e a
    /// instalação do aplicativo libera mais de um.
    pub repository: Option<String>,
}

/// Conteúdo de `sync_target.bin`. Arquivo próprio porque o formato local é
/// posicional: um campo a mais em `AppSettings` invalidaria os cofres que já
/// existem.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncTargetBinPayload {
    pub version: u32,
    pub target: SyncTarget,
    /// O destino foi trocado e ainda não recebeu o estado completo. Os lotes
    /// já confirmados no destino anterior saíram da fila, então só um
    /// snapshot leva ao novo o que este aparelho tem.
    pub needs_seed: bool,
}

impl SyncState {
    pub fn idle(message: impl Into<BackendMessage>) -> Self {
        Self {
            connected: false,
            status: "idle".to_string(),
            message: message.into(),
            last_sync_at: None,
            pending_user_code: None,
            verification_url: None,
        }
    }

    pub fn ok(message: impl Into<BackendMessage>, last_sync_at: Option<String>) -> Self {
        Self {
            connected: true,
            status: "ok".to_string(),
            message: message.into(),
            last_sync_at,
            pending_user_code: None,
            verification_url: None,
        }
    }

    pub fn error(message: impl Into<BackendMessage>) -> Self {
        Self {
            connected: false,
            status: "error".to_string(),
            message: message.into(),
            last_sync_at: None,
            pending_user_code: None,
            verification_url: None,
        }
    }
}

// A resolução de conflito por arquivo — `SyncConflict*`, `SyncKeepSide` e o
// resultado da sondagem de recuperação — foi removida junto com o esquema de
// arquivos fixos no Drive. O log de mutações reconcilia por campo, com o
// relógio lógico, e não tem pergunta a fazer ao usuário.

//! Abrir um arquivo remoto num editor instalado na máquina.
//!
//! Não existe "editar direto": o editor local só sabe abrir arquivo local.
//! O caminho é baixar para um temporário, abrir ali, vigiar a data de
//! modificação e reenviar quando ela mudar. É o que todo cliente de SFTP faz,
//! e é por isso que fechar o editor sem salvar não manda nada.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, SystemTime};

use anyhow::{anyhow, Result};

use super::Backend;
use crate::libs::editors::{self, ExternalEditor};

/// De quanto em quanto tempo o temporário é conferido.
///
/// Dois segundos: rápido o bastante para parecer imediato depois de um
/// Ctrl+S, e devagar o bastante para não custar nada. Vigiar com evento do
/// sistema de arquivos traria uma dependência inteira para ganhar um segundo.
const WATCH_INTERVAL: Duration = Duration::from_secs(2);

/// Quanto tempo o vigia sobrevive sem nenhuma mudança.
///
/// Oito horas. Sem teto, cada arquivo aberto deixaria uma thread viva até o
/// aplicativo fechar, e quem edita dezenas por dia acumularia dezenas delas.
const WATCH_LIMIT: Duration = Duration::from_secs(8 * 60 * 60);

impl Backend {
    /// Os editores instalados nesta máquina.
    pub fn external_editors(&self) -> Vec<ExternalEditor> {
        editors::detect()
    }

    /// Baixa o arquivo, abre no editor escolhido e reenvia quando ele mudar.
    ///
    /// Devolve um canal com os avisos do vigia, para a interface dizer o que
    /// aconteceu sem precisar perguntar.
    /// `Arc<Self>` e nao `&self`: o vigia vive numa thread propria e precisa
    /// segurar o backend enquanto o arquivo estiver aberto no editor.
    pub fn edit_externally(
        self: &std::sync::Arc<Self>,
        session_id: &str,
        remote_path: &str,
        editor: &ExternalEditor,
    ) -> Result<Receiver<String>> {
        let contents = self.sftp_read_text(session_id, remote_path)?;
        let local = scratch_path(remote_path)?;

        if let Some(parent) = local.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&local, &contents)?;

        std::process::Command::new(&editor.command)
            .arg(&local)
            .spawn()
            .map_err(|error| anyhow!("Nao consegui abrir {}: {error}", editor.label))?;

        let (sender, receiver) = mpsc::channel();
        let facade = std::sync::Arc::clone(self);
        let session = session_id.to_string();
        let remote = remote_path.to_string();
        let name = short_name(remote_path);

        std::thread::spawn(move || {
            let started = SystemTime::now();
            let mut last = modified_at(&local);

            loop {
                std::thread::sleep(WATCH_INTERVAL);

                // O arquivo sumiu: o editor foi fechado e limpou, ou alguém
                // apagou. Parar é melhor do que reenviar um vazio.
                let Some(current) = modified_at(&local) else {
                    let _ = sender.send(format!("Parei de vigiar {name}."));
                    return;
                };

                if Some(current) != last {
                    last = Some(current);
                    let message = match std::fs::read_to_string(&local) {
                        Ok(text) => match facade.sftp_write_text(&session, &remote, &text) {
                            Ok(()) => format!("{name} enviado de volta."),
                            Err(error) => format!("Nao consegui enviar {name}: {error}"),
                        },
                        Err(error) => format!("Nao consegui ler {name}: {error}"),
                    };

                    // Receptor fechado significa que a janela se foi.
                    if sender.send(message).is_err() {
                        return;
                    }
                }

                if started.elapsed().unwrap_or_default() > WATCH_LIMIT {
                    let _ = sender.send(format!("Parei de vigiar {name} por inatividade."));
                    return;
                }
            }
        });

        Ok(receiver)
    }
}

/// Onde o arquivo baixado fica.
///
/// Numa pasta por execução, dentro do temporário do sistema, e com o nome
/// original: o editor mostra o nome na aba e escolhe o realce pela extensão,
/// e um nome aleatório perderia os dois.
fn scratch_path(remote_path: &str) -> Result<PathBuf> {
    let name = remote_path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty() && *name != "." && *name != "..")
        .ok_or_else(|| anyhow!("Caminho remoto sem nome de arquivo"))?;

    // O nome vem do servidor: sanear é obrigatório, senão um `..` escolhido
    // por ele escreveria fora da pasta temporária.
    let safe: String = name
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();

    Ok(std::env::temp_dir()
        .join("openptl-edit")
        .join(uuid::Uuid::new_v4().to_string())
        .join(safe))
}

fn short_name(remote_path: &str) -> String {
    remote_path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(remote_path)
        .to_string()
}

fn modified_at(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O nome vem do servidor: um `..` escolhido por ele nao pode escapar da
    /// pasta temporaria.
    #[test]
    fn a_hostile_remote_name_stays_inside_the_scratch_folder() {
        let path = scratch_path("/etc/nginx.conf").unwrap();
        assert_eq!(path.file_name().unwrap(), "nginx.conf");

        let path = scratch_path("/tmp/C:mau.dll").unwrap();
        assert_eq!(path.file_name().unwrap(), "C_mau.dll");

        assert!(scratch_path("/").is_err());
        assert!(scratch_path("..").is_err());
    }

    /// Duas aberturas do mesmo arquivo nao disputam o mesmo temporario.
    #[test]
    fn each_opening_gets_its_own_folder() {
        let first = scratch_path("/etc/hosts").unwrap();
        let second = scratch_path("/etc/hosts").unwrap();
        assert_ne!(first, second);
        assert_eq!(first.file_name(), second.file_name());
    }
}

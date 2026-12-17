//! Trava de instância única por diretório de dados.
//!
//! Dois processos do OpenPtl na mesma máquina liam, modificavam e regravavam
//! `mutations.bin` sem nenhuma trava. A gravação virou atômica, o que impede
//! arquivo pela metade, mas não impede a perda clássica de atualização: os dois
//! leem o mesmo diário, cada um aplica a sua mutação, e o segundo a gravar
//! apaga o lote do primeiro. O lote perdido nunca sobe para o Drive.
//!
//! A trava é o próprio arquivo: criá-lo com `create_new` falha se já existir, o
//! que é atômico no sistema de arquivos. Um arquivo deixado para trás por uma
//! queda é adotado se o processo que o escreveu não existir mais.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};

const LOCK_FILE_NAME: &str = "openptl.lock";

/// Trava viva. Solta o arquivo ao ser descartada.
#[derive(Debug)]
pub struct InstanceLock {
    path: PathBuf,
}

impl InstanceLock {
    /// Toma a trava do diretório de dados.
    ///
    /// Devolve erro se outro processo vivo já a tem.
    pub fn acquire(data_dir: &Path) -> Result<Self> {
        fs::create_dir_all(data_dir)
            .with_context(|| format!("Falha ao criar diretorio {}", data_dir.display()))?;
        let path = data_dir.join(LOCK_FILE_NAME);

        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let _ = write!(file, "{}", std::process::id());
                Ok(Self { path })
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                Self::adopt_if_stale(&path)
            }
            Err(error) => {
                Err(error).with_context(|| format!("Falha ao criar trava {}", path.display()))
            }
        }
    }

    /// Adota uma trava cujo dono não existe mais.
    ///
    /// Sem isto, uma queda do aplicativo deixaria o cofre inacessível até o
    /// usuário apagar o arquivo à mão — o que é pior que o problema que a trava
    /// resolve.
    fn adopt_if_stale(path: &Path) -> Result<Self> {
        let owner = fs::read_to_string(path)
            .ok()
            .and_then(|value| value.trim().parse::<u32>().ok());

        match owner {
            Some(pid) if process_is_alive(pid) => Err(anyhow!(
                "O OpenPtl ja esta aberto neste computador (processo {})",
                pid
            )),
            _ => {
                // Dono morto ou arquivo ilegível: reescreve com o nosso id. Não
                // é apagar e recriar, para não abrir janela entre as duas
                // operações.
                fs::write(path, std::process::id().to_string())
                    .with_context(|| format!("Falha ao adotar trava {}", path.display()))?;
                Ok(Self {
                    path: path.to_path_buf(),
                })
            }
        }
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(target_os = "windows")]
fn process_is_alive(pid: u32) -> bool {
    // `tasklist` sem depender de crate de sistema. Saida em CSV e comparacao
    // com o campo entre aspas: `contains(pid)` casava com qualquer numero que
    // tivesse aquele trecho, e o PID 0 e o System Idle Process, que existe.
    //
    // Na duvida respondemos "vivo": um falso positivo so recusa a abertura, um
    // falso negativo deixaria duas instancias mexendo no mesmo diario.
    let needle = format!("\"{pid}\"");
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).contains(&needle))
        .unwrap_or(true)
}

#[cfg(not(target_os = "windows"))]
fn process_is_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
        || std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|status| status.success())
            .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn a_second_instance_is_refused() {
        let temp = tempdir().expect("temp");
        let _first = InstanceLock::acquire(temp.path()).expect("primeira instancia");
        assert!(
            InstanceLock::acquire(temp.path()).is_err(),
            "a segunda instancia precisa ser recusada"
        );
    }

    #[test]
    fn the_lock_is_released_on_drop() {
        let temp = tempdir().expect("temp");
        {
            let _lock = InstanceLock::acquire(temp.path()).expect("trava");
        }
        assert!(
            InstanceLock::acquire(temp.path()).is_ok(),
            "soltar a trava precisa liberar a proxima abertura"
        );
    }

    /// Uma trava deixada por uma queda nao pode travar o cofre para sempre.
    #[test]
    fn a_stale_lock_is_adopted() {
        let temp = tempdir().expect("temp");
        // PID improvavel. O 0 nao serve: no Windows e o System Idle Process,
        // que existe de verdade.
        fs::write(temp.path().join(LOCK_FILE_NAME), "4294967294").expect("write");

        assert!(
            InstanceLock::acquire(temp.path()).is_ok(),
            "trava orfa precisa ser adotada"
        );
    }
}

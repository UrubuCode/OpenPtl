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
                let _ = write!(file, "{}", lock_contents());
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
        // Formato `<pid> <executavel>`. O nome importa tanto quanto o numero:
        // sem ele, um PID reusado por outro programa travaria o cofre para
        // sempre.
        let stored = fs::read_to_string(path).unwrap_or_default();
        let mut parts = stored.split_whitespace();
        let owner = parts.next().and_then(|value| value.parse::<u32>().ok());
        let owner_name = parts.next().unwrap_or("").to_string();

        match owner {
            Some(pid) if !owner_name.is_empty() && process_is_alive(pid, &owner_name) => {
                Err(anyhow!(
                    "O OpenPtl ja esta aberto neste computador (processo {})",
                    pid
                ))
            }
            _ => {
                // Dono morto, PID reusado ou arquivo de formato antigo:
                // reescreve com o nosso. Nao e apagar e recriar, para nao abrir
                // janela entre as duas operacoes.
                fs::write(path, lock_contents())
                    .with_context(|| format!("Falha ao adotar trava {}", path.display()))?;
                Ok(Self {
                    path: path.to_path_buf(),
                })
            }
        }
    }
}

/// O que vai dentro da trava.
fn lock_contents() -> String {
    format!("{} {}", std::process::id(), own_process_name())
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// O processo que escreveu a trava ainda está vivo?
///
/// Confere PID **e** nome do executável. Só o PID não basta: o sistema reusa
/// números, e um programa qualquer que herde o PID da instância anterior
/// travaria o cofre para sempre — foi exatamente o que aconteceu na primeira
/// versão disto.
///
/// Na dúvida respondemos "vivo": falso positivo só recusa a abertura, falso
/// negativo deixaria duas instâncias mexendo no mesmo diário.
#[cfg(target_os = "windows")]
fn process_is_alive(pid: u32, name: &str) -> bool {
    // A saída CSV do tasklist é `"nome.exe","pid",...`, então comparar os dois
    // campos entre aspas evita casar com um número solto no meio de outro.
    let expected = format!("\"{name}\",\"{pid}\"");
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).contains(&expected))
        .unwrap_or(true)
}

#[cfg(not(target_os = "windows"))]
fn process_is_alive(pid: u32, name: &str) -> bool {
    // `comm` é o nome do executável, truncado em 15 bytes no Linux; comparar
    // por prefixo cobre isso sem precisar de outra fonte.
    if let Ok(comm) = fs::read_to_string(format!("/proc/{pid}/comm")) {
        let comm = comm.trim();
        return name.starts_with(comm) || comm.starts_with(name);
    }

    std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "comm="])
        .output()
        .map(|out| {
            let comm = String::from_utf8_lossy(&out.stdout);
            let comm = comm.trim();
            !comm.is_empty() && (name.starts_with(comm) || comm.starts_with(name))
        })
        .unwrap_or(true)
}

/// Nome do executável deste processo, para gravar na trava.
fn own_process_name() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "openptl".to_string())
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

    /// Um PID REUSADO por outro programa nao pode travar o cofre.
    ///
    /// A primeira versao guardava so o numero, e o sistema reusa PIDs: depois
    /// de uma queda, qualquer programa que herdasse aquele numero deixava o
    /// aplicativo sem abrir, para sempre. Aconteceu de verdade no teste manual.
    #[test]
    fn a_reused_pid_from_another_program_does_not_lock_us_out() {
        let temp = tempdir().expect("temp");

        // PID deste proprio processo de teste -- existe com certeza -- mas com
        // o nome de outro executavel.
        let alheio = format!("{} programa-alheio.exe", std::process::id());
        fs::write(temp.path().join(LOCK_FILE_NAME), alheio).expect("write");

        assert!(
            InstanceLock::acquire(temp.path()).is_ok(),
            "PID vivo de OUTRO programa nao pode ser tratado como nossa instancia"
        );
    }

    /// Trava de formato antigo, so com o numero, tambem e adotada.
    #[test]
    fn a_lock_without_a_name_is_adopted() {
        let temp = tempdir().expect("temp");
        fs::write(
            temp.path().join(LOCK_FILE_NAME),
            std::process::id().to_string(),
        )
        .expect("write");
        assert!(InstanceLock::acquire(temp.path()).is_ok());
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

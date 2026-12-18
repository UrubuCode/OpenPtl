//! Ponte entre a extensão do navegador e o OpenPtl aberto.
//!
//! O navegador inicia este processo e conversa por stdin/stdout. Aqui só se
//! repassam quadros para o canal local do aplicativo: nada de trava de
//! instância, de diretório de dados aberto nem de chave. Nada além do
//! protocolo pode sair em stdout.

#[path = "../libs/browser_link.rs"]
mod browser_link;

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use browser_link::{channel_path, read_frame, reply, write_frame};
use serde_json::{json, Value};

fn main() -> io::Result<()> {
    let channel = storage_root().map(|root| channel_path(&root));
    let connect = || match &channel {
        Some(path) => open_channel(path),
        None => Err(io::ErrorKind::NotFound.into()),
    };
    relay(&mut io::stdin().lock(), &mut io::stdout().lock(), connect)
}

/// Repassa cada pedido e a sua resposta. Sem aplicativo do outro lado, a
/// própria ponte responde `app_fechado`.
fn relay<C: Read + Write>(
    input: &mut impl Read,
    output: &mut impl Write,
    connect: impl Fn() -> io::Result<C>,
) -> io::Result<()> {
    let mut channel = None;
    while let Some(request) = read_frame(input)? {
        if channel.is_none() {
            channel = connect().ok();
        }
        let answer = channel
            .as_mut()
            .and_then(|channel| exchange(channel, &request).ok());
        match answer {
            Some(answer) => write_frame(output, &answer)?,
            None => {
                channel = None;
                write_frame(output, closed(&request).to_string().as_bytes())?;
            }
        }
    }
    Ok(())
}

fn exchange(channel: &mut (impl Read + Write), request: &[u8]) -> io::Result<Vec<u8>> {
    write_frame(channel, request)?;
    read_frame(channel)?.ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
}

fn closed(request: &[u8]) -> Value {
    let request: Value = serde_json::from_slice(request).unwrap_or_default();
    let id = request["id"].as_str().unwrap_or_default();
    reply(id, "estado", json!({ "estado": "app_fechado" }))
}

/// O mesmo diretório que o `VaultRegistry` usa; aqui só o caminho interessa.
fn storage_root() -> Option<PathBuf> {
    // Para testar a extensão com um cofre descartável.
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("OPENPTL_E2E_DIR") {
        return Some(PathBuf::from(dir).join("OpenPtl"));
    }
    let dirs = directories::ProjectDirs::from("com", "urubucode", "openptl")?;
    Some(dirs.data_dir().join("OpenPtl"))
}

#[cfg(windows)]
fn open_channel(path: &Path) -> io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    /// Quem estiver do outro lado pode nos identificar, não agir por nós.
    const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
    const ERROR_PIPE_BUSY: i32 = 231;

    let mut attempts = 0;
    loop {
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(path);
        match opened {
            // Outra ponte acabou de tomar a vaga; o aplicativo já abre outra.
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY) && attempts < 20 => {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            other => return other,
        }
    }
}

#[cfg(unix)]
fn open_channel(path: &Path) -> io::Result<std::os::unix::net::UnixStream> {
    std::os::unix::net::UnixStream::connect(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Aplicativo de mentira: guarda o que recebe e devolve o que foi pronto.
    struct Fake {
        answers: io::Cursor<Vec<u8>>,
    }

    impl Read for Fake {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.answers.read(buffer)
        }
    }

    impl Write for Fake {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            Ok(buffer.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn run(connect: impl Fn() -> io::Result<Fake>) -> Value {
        let mut input = Vec::new();
        write_frame(&mut input, br#"{"v":1,"id":"a","tipo":"estado"}"#).expect("pedido");
        let mut output = Vec::new();
        relay(&mut input.as_slice(), &mut output, connect).expect("repasse");
        let body = read_frame(&mut output.as_slice())
            .expect("ler")
            .expect("resposta");
        serde_json::from_slice(&body).expect("json")
    }

    #[test]
    fn the_answer_of_the_app_is_relayed_untouched() {
        let answer = run(|| {
            let mut answers = Vec::new();
            write_frame(&mut answers, br#"{"id":"a","tipo":"x"}"#)?;
            Ok(Fake {
                answers: io::Cursor::new(answers),
            })
        });
        assert_eq!(answer, json!({ "id": "a", "tipo": "x" }));
    }

    #[test]
    fn without_the_app_the_bridge_says_it_is_closed() {
        let refused = run(|| Err(io::ErrorKind::NotFound.into()));
        assert_eq!(refused["dados"]["estado"], "app_fechado");
        assert_eq!(refused["id"], "a");

        // Aceitou e caiu antes de responder.
        let dropped = run(|| {
            Ok(Fake {
                answers: io::Cursor::new(Vec::new()),
            })
        });
        assert_eq!(dropped["dados"]["estado"], "app_fechado");
    }
}

//! Escuta de um canal local: named pipe no Windows, socket de arquivo nos
//! demais. Quem usa decide o que se fala por ele.

use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::Semaphore;

#[cfg(windows)]
pub(super) type Stream = tokio::net::windows::named_pipe::NamedPipeServer;
#[cfg(unix)]
pub(super) type Stream = tokio::net::UnixStream;

/// Escuta até o runtime encerrar, com até `limit` conexões ao mesmo tempo. Só
/// volta se não conseguir abrir o canal.
pub(super) async fn listen<F>(
    path: PathBuf,
    limit: usize,
    attend: impl Fn(Stream) -> F,
) -> io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let slots = Arc::new(Semaphore::new(limit));
    let mut door = Door::open(path)?;
    loop {
        let client = door.next().await?;
        let Ok(slot) = Arc::clone(&slots).acquire_owned().await else {
            return Ok(());
        };
        let attending = attend(client);
        tokio::spawn(async move {
            let _slot = slot;
            attending.await;
        });
    }
}

#[cfg(windows)]
struct Door {
    path: PathBuf,
    server: Stream,
}

#[cfg(windows)]
impl Door {
    fn open(path: PathBuf) -> io::Result<Self> {
        // `first_pipe_instance` falha se outro programa já ocupou o nome.
        let server = tokio::net::windows::named_pipe::ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .create(&path)?;
        Ok(Self { path, server })
    }

    async fn next(&mut self) -> io::Result<Stream> {
        self.server.connect().await?;
        let next = tokio::net::windows::named_pipe::ServerOptions::new()
            .reject_remote_clients(true)
            .create(&self.path)?;
        Ok(std::mem::replace(&mut self.server, next))
    }
}

#[cfg(unix)]
struct Door(tokio::net::UnixListener);

#[cfg(unix)]
impl Door {
    fn open(path: PathBuf) -> io::Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        // Sobra de uma queda. A trava de instância garante que não é de outro
        // OpenPtl aberto.
        let _ = std::fs::remove_file(&path);
        let listener = tokio::net::UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self(listener))
    }

    async fn next(&mut self) -> io::Result<Stream> {
        Ok(self.0.accept().await?.0)
    }
}

//! Navegação remota por SFTP, escrevendo no `FileStore`.
//!
//! A listagem acontece sobre a sessão aberta — um canal novo na mesma conexão,
//! nunca um handshake novo. Sem sessão não há o que listar, e a página diz isso
//! em vez de ficar vazia sem explicação.

use std::cell::RefCell;
use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{AppWindow, FileRow, FileStore, SessionStore};
use crate::backend::Backend;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window.global::<FileStore>().on_path_requested(move |path| {
        if let Some(window) = handle.upgrade() {
            load(&window, &facade, &path);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window.global::<FileStore>().on_parent_requested(move || {
        if let Some(window) = handle.upgrade() {
            let current = window.global::<FileStore>().get_path().to_string();
            let parent = Backend::sftp_parent(&current);
            load(&window, &facade, &parent);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window.global::<FileStore>().on_reload_requested(move || {
        if let Some(window) = handle.upgrade() {
            let current = window.global::<FileStore>().get_path().to_string();
            load(&window, &facade, &current);
        }
    });
}

/// Uma listagem pronta para a tela: o caminho canônico e as linhas.
pub(super) struct Listing {
    pub path: String,
    pub rows: Vec<FileRow>,
}

/// Lê um diretório remoto e monta as linhas.
///
/// Compartilhada entre o painel e a janela destacada. Cada um guarda o
/// resultado no seu lugar — o `FileStore` da janela ou as propriedades da
/// outra —, mas montar a lista duas vezes faria as duas divergirem no dia em
/// que uma coluna mudar.
pub(super) fn listing(backend: &Backend, session: &str, path: &str) -> anyhow::Result<Listing> {
    // O caminho mostrado e o canonico que o servidor devolveu, nunca o pedido:
    // publicar o pedido faria "." e links aparecerem na barra.
    let (shown, entries) = backend.sftp_list(session, path)?;

    let mut rows = Vec::with_capacity(entries.len() + 1);

    // O ".." e uma linha da lista, e nao so o botao da barra: subir e o gesto
    // mais frequente do explorador, e e onde todo mundo procura por ele.
    if shown != "/" {
        rows.push(FileRow {
            kind: "folder".into(),
            name: "..".into(),
            path: "..".into(),
            is_dir: true,
            size: SharedString::new(),
            modified_at: SharedString::new(),
            mode: SharedString::new(),
            mode_bits: 0,
        });
    }
    rows.extend(entries.into_iter().map(|entry| FileRow {
        // Pasta e pasta, mesmo chamando-se `logs.json`: a extensao nao decide
        // o que ja se sabe pelo tipo da entrada.
        kind: if entry.is_dir {
            "folder".into()
        } else {
            crate::libs::file_kind::classify(&entry.name).into()
        },
        name: entry.name.into(),
        path: entry.path.into(),
        is_dir: entry.is_dir,
        size: if entry.is_dir {
            SharedString::new()
        } else {
            human_size(entry.size).into()
        },
        mode: mode_text(entry.mode, entry.is_dir).into(),
        mode_bits: entry.mode as i32,
        modified_at: entry.modified_at.into(),
    }));

    Ok(Listing { path: shown, rows })
}

/// Relista a pasta que está aberta.
///
/// Depois de criar, apagar ou enviar: sem isto a tela segue mostrando o
/// diretório como estava antes da operação, e o usuário repete o comando
/// achando que falhou.
pub(super) fn reload(window: &AppWindow, backend: &Backend) {
    let current = window.global::<FileStore>().get_path().to_string();
    load(window, backend, &current);
}

/// Lê um diretório remoto e publica as linhas.
fn load(window: &AppWindow, backend: &Backend, path: &str) {
    let store = window.global::<FileStore>();
    let session = window.global::<SessionStore>().get_active().to_string();

    if session.is_empty() {
        store.set_message("Abra uma conexao para navegar nos arquivos.".into());
        store.set_rows(ModelRc::new(VecModel::from(Vec::<FileRow>::new())));
        return;
    }

    match listing(backend, &session, path) {
        Ok(found) => {
            store.set_path(found.path.into());
            store.set_rows(ModelRc::new(VecModel::from(found.rows)));
            store.set_message(SharedString::new());
        }
        Err(error) => {
            store.set_message(format!("{}", error).into());
        }
    }
}

/// As permissões no formato `rwxr-xr-x`, como todo cliente SFTP mostra.
///
/// Texto e não número porque é o que se lê sem traduzir. O octal continua
/// existindo para o diálogo de edição, que é onde ele serve.
pub(super) fn mode_text(mode: u32, is_dir: bool) -> String {
    let mut out = String::with_capacity(10);
    out.push(if is_dir { 'd' } else { '-' });

    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 0o7;
        out.push(if bits & 0o4 != 0 { 'r' } else { '-' });
        out.push(if bits & 0o2 != 0 { 'w' } else { '-' });
        out.push(if bits & 0o1 != 0 { 'x' } else { '-' });
    }

    out
}
/// Tamanho legível. Base 1024, como todo cliente SFTP mostra.
pub(super) fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;

    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }

    if unit == 0 {
        format!("{} {}", bytes, UNITS[0])
    } else {
        format!("{:.1} {}", value, UNITS[unit])
    }
}

thread_local! {
    /// A sessão cuja raiz já foi listada.
    ///
    /// Antes isso era inferido de "o caminho ou a mensagem não estão vazios",
    /// e a inferência travava a tela: QUALQUER mensagem — inclusive uma
    /// passageira, como "a conexão ainda está abrindo" — valia por "já
    /// listei", e o explorador nunca mais tentava. Ficava preso num texto que
    /// tinha deixado de ser verdade segundos depois.
    static LISTED: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Lista a raiz assim que a sessão de navegação fica pronta.
///
/// Chamado a cada aviso de redesenho. Sem isto o bloco de arquivos abria
/// vazio e esperava um clique em "Recarregar" que o usuário não tinha motivo
/// para dar: nada na tela dizia que faltava um passo.
pub fn refresh(window: &AppWindow, backend: &Backend) {
    let session = window.global::<SessionStore>().get_active().to_string();
    let store = window.global::<FileStore>();

    // Trocou de sessão: o que está na tela é da anterior. Limpar aqui é o que
    // impede a listagem de um servidor de sobreviver à troca para outro.
    if LISTED.with(|listed| *listed.borrow() != session) {
        LISTED.with(|listed| listed.borrow_mut().clear());
        store.set_path("".into());
        store.set_message("".into());
        store.set_rows(ModelRc::new(VecModel::from(Vec::<FileRow>::new())));
    }

    // `is_browsing` sozinho nao basta: ele responde pela intencao, e e
    // verdadeiro desde antes do handshake. Pedir a listagem ali devolvia "a
    // conexao ainda esta abrindo", e a tentativa ja tinha sido gasta.
    if session.is_empty()
        || !backend.session_is_browsing(&session)
        || !backend.session_is_live(&session)
    {
        return;
    }

    // Já listada: relistar a cada quadro inundaria o servidor de pedidos.
    if LISTED.with(|listed| *listed.borrow() == session) {
        return;
    }

    LISTED.with(|listed| *listed.borrow_mut() = session);
    load(window, backend, ".");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O formato `rwxr-xr-x` e o que se le sem traduzir; o octal fica para o
    /// dialogo, que e onde ele serve.
    #[test]
    fn permissions_read_the_way_every_client_shows_them() {
        assert_eq!(mode_text(0o755, true), "drwxr-xr-x");
        assert_eq!(mode_text(0o644, false), "-rw-r--r--");
        assert_eq!(mode_text(0o600, false), "-rw-------");
        assert_eq!(mode_text(0o777, false), "-rwxrwxrwx");
        assert_eq!(mode_text(0o000, false), "----------");
    }
    #[test]
    fn sizes_read_in_binary_units() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(999), "999 B");
        assert_eq!(human_size(1024), "1.0 KiB");
        assert_eq!(human_size(1536), "1.5 KiB");
        assert_eq!(human_size(1024 * 1024 * 3), "3.0 MiB");
    }

    /// O pai da raiz e a raiz: subir alem dela nao pode gerar caminho vazio.
    #[test]
    fn the_parent_of_root_is_root() {
        assert_eq!(Backend::sftp_parent("/"), "/");
        assert_eq!(Backend::sftp_parent("/home"), "/");
        assert_eq!(Backend::sftp_parent("/home/dani/docs"), "/home/dani");
        assert_eq!(Backend::sftp_parent("/home/dani/"), "/home");
    }
}

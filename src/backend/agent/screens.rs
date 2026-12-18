//! O terminal de cada conexão da IA, para o usuário assistir ao vivo.
//!
//! Só de leitura: não há shell do outro lado, e cada comando é um canal à
//! parte. Some ao trancar o cofre, porque a saída pode conter segredo.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::libs::cancel::CancelToken;
use crate::libs::terminal::{Emulator, Row};

const DIM: &str = "\x1b[90m";
const CYAN: &str = "\x1b[36m";
const RED: &str = "\x1b[31m";
const RESET: &str = "\x1b[0m";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentScreen {
    /// O id da conexão.
    pub id: String,
    pub title: String,
}

struct Screen {
    shown: AgentScreen,
    server: String,
    emulator: Emulator,
    open: bool,
    /// A próxima escrita começa numa linha nova?
    fresh: bool,
    vault: CancelToken,
}

#[derive(Default)]
pub(super) struct Screens {
    list: Mutex<Vec<Screen>>,
    revision: AtomicU64,
}

impl Screens {
    /// Uma tela por servidor: a nova conexão toma o lugar das já encerradas.
    pub(super) fn open(&self, id: &str, server: &str, title: &str, vault: &CancelToken) {
        let mut list = self.lock();
        list.retain(|screen| screen.open || screen.server != server);
        list.push(Screen {
            shown: AgentScreen {
                id: id.to_string(),
                title: title.to_string(),
            },
            server: server.to_string(),
            emulator: Emulator::new(100, 24),
            open: true,
            fresh: true,
            vault: vault.clone(),
        });
        drop(list);
        self.note(id, "IA conectada. Fechar este bloco corta o acesso dela.");
    }

    /// Anotação nossa, em cinza.
    pub(super) fn note(&self, id: &str, text: &str) {
        self.with(id, |screen| screen.line(&format!("{DIM}{text}{RESET}")));
    }

    /// O comando, já com tudo à vista.
    pub(super) fn command(&self, id: &str, agent: &str, visible: &str) {
        let text = visible.replace('\n', "\r\n");
        self.with(id, |screen| {
            screen.line(&format!("{CYAN}{agent} >{RESET} {text}"));
        });
    }

    /// Um pedaço da saída, como chegou.
    pub(super) fn output(&self, id: &str, data: &[u8], error: bool) {
        let shown = printable(data);
        self.with(id, |screen| {
            if error {
                screen.emulator.feed(RED.as_bytes());
            }
            screen.emulator.feed(&shown);
            if error {
                screen.emulator.feed(RESET.as_bytes());
            }
            if let Some(last) = shown.last() {
                screen.fresh = *last == b'\n';
            }
        });
    }

    pub(super) fn close(&self, id: &str) {
        self.note(id, "Conexão encerrada.");
        self.with(id, |screen| screen.open = false);
    }

    pub(super) fn remove(&self, id: &str) {
        self.lock().retain(|screen| screen.shown.id != id);
        self.changed();
    }

    pub(super) fn resize(&self, id: &str, cols: u16, rows: u16) {
        self.with(id, |screen| screen.emulator.resize(cols, rows));
    }

    pub(super) fn all(&self) -> Vec<AgentScreen> {
        let list = self.lock();
        list.iter().map(|screen| screen.shown.clone()).collect()
    }

    pub(super) fn rows(&self, id: &str) -> Vec<Row> {
        let list = self.lock();
        let found = list.iter().find(|screen| screen.shown.id == id);
        found.map_or_else(Vec::new, |screen| screen.emulator.rows())
    }

    pub(super) fn revision(&self) -> u64 {
        // Passa pela limpeza: trancar também é novidade para a tela.
        drop(self.lock());
        self.revision.load(Ordering::Relaxed)
    }

    fn with(&self, id: &str, change: impl FnOnce(&mut Screen)) {
        let mut list = self.lock();
        if let Some(screen) = list.iter_mut().find(|screen| screen.shown.id == id) {
            change(screen);
            self.changed();
        }
    }

    fn changed(&self) {
        self.revision.fetch_add(1, Ordering::Relaxed);
    }

    /// Descarta as telas de um cofre que já trancou.
    fn lock(&self) -> MutexGuard<'_, Vec<Screen>> {
        let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
        let before = list.len();
        list.retain(|screen| !screen.vault.is_cancelled());
        if list.len() != before {
            self.changed();
        }
        list
    }
}

impl Screen {
    fn line(&mut self, text: &str) {
        if !self.fresh {
            self.emulator.feed(b"\r\n");
        }
        self.emulator.feed(text.as_bytes());
        self.emulator.feed(b"\r\n");
        self.fresh = true;
    }
}

/// Tira os controles da saída. Uma sequência de escape poderia limpar a tela ou
/// subir o cursor e reescrever o que o usuário está conferindo.
fn printable(data: &[u8]) -> Vec<u8> {
    let mut shown = Vec::with_capacity(data.len());
    for byte in data {
        match byte {
            b'\n' => shown.extend_from_slice(b"\r\n"),
            b'\t' | b'\r' => shown.push(*byte),
            0..=0x1f | 0x7f => {}
            _ => shown.push(*byte),
        }
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(screens: &Screens, id: &str) -> Vec<String> {
        let line = |row: &Row| {
            let spans = row.spans.iter().map(|span| span.text.as_str());
            spans.collect::<String>().trim_end().to_string()
        };
        let mut lines: Vec<_> = screens.rows(id).iter().map(line).collect();
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        lines
    }

    #[test]
    fn output_cannot_rewrite_what_is_on_the_screen() {
        let screens = Screens::default();
        screens.open("a", "loja", "Loja", &CancelToken::new());
        screens.command("a", "Claude", "rm -rf x⏎\nls");
        // Limpar a tela, subir o cursor, apagar a linha.
        screens.output("a", b"um\n\x1b[2J\x1b[H\x1b[2Kdois", false);
        screens.note("a", "terminou");
        let shown = text(&screens, "a");
        assert_eq!(
            shown[1..5],
            ["Claude > rm -rf x⏎", "ls", "um", "[2J[H[2Kdois"]
        );
        assert_eq!(shown[5], "terminou", "em linha própria");
    }

    #[test]
    fn a_new_connection_replaces_the_closed_one_and_locking_erases_all() {
        let screens = Screens::default();
        let vault = CancelToken::new();
        let ids = || -> Vec<String> { screens.all().into_iter().map(|s| s.id).collect() };
        screens.open("a", "loja", "Loja", &vault);
        screens.open("b", "loja", "Loja", &vault);
        assert_eq!(ids(), ["a", "b"], "aberta não some");
        screens.close("a");
        screens.open("c", "loja", "Loja", &vault);
        assert_eq!(ids(), ["b", "c"]);
        let before = screens.revision();
        vault.cancel();
        assert!(screens.revision() > before);
        assert!(ids().is_empty() && screens.rows("b").is_empty());
    }
}

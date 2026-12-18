//! Atalhos de teclado: publica a lista, grava as trocas e executa.
//!
//! A tabela é `libs/shortcuts.rs`. Aqui só mora o que é de interface: o que
//! a tela mostra, o que uma tecla faz, e o momento em que o usuário está
//! gravando uma combinação nova.

use std::cell::RefCell;
use std::collections::BTreeMap;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::WorkspaceStore;
use super::{AppWindow, ConnectionStore, SettingsStore, ShellStore, ShortcutRow, ShortcutStore};
use crate::libs::preferences;
use crate::libs::shortcuts::Shortcut;
use crate::libs::shortcuts::{self, Binding};

thread_local! {
    /// O que o usuário trocou. Mantido em memória para a tecla não custar uma
    /// leitura de disco a cada toque.
    static CUSTOM: RefCell<BTreeMap<String, Binding>> = const { RefCell::new(BTreeMap::new()) };
    /// O atalho que espera uma tecla, se algum.
    static CAPTURING: RefCell<Option<Shortcut>> = const { RefCell::new(None) };
}

pub fn bind(window: &AppWindow) {
    CUSTOM.with(|custom| *custom.borrow_mut() = preferences::load().shortcuts);
    publish(window);

    let handle = window.as_weak();
    window
        .global::<ShortcutStore>()
        .on_capture_started(move |id| {
            if let Some(window) = handle.upgrade() {
                CAPTURING.with(|slot| *slot.borrow_mut() = Shortcut::parse(&id));
                window.global::<ShortcutStore>().set_capturing(id);
                window.global::<ShortcutStore>().set_message("".into());
            }
        });

    let handle = window.as_weak();
    window
        .global::<ShortcutStore>()
        .on_capture_cancelled(move || {
            if let Some(window) = handle.upgrade() {
                stop_capturing(&window);
            }
        });

    let handle = window.as_weak();
    window.global::<ShortcutStore>().on_captured(
        move |text: slint::SharedString, ctrl, shift, alt| {
            if let Some(window) = handle.upgrade() {
                capture(&window, &text, ctrl, shift, alt);
            }
        },
    );

    let handle = window.as_weak();
    window
        .global::<ShortcutStore>()
        .on_reset_requested(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            CUSTOM.with(|custom| {
                custom.borrow_mut().remove(id.as_str());
            });
            store();
            publish(&window);
        });

    // A tecla que ninguem mais quis vira acao do painel, se houver atalho.
    let handle = window.as_weak();
    window
        .global::<ShellStore>()
        .on_shortcut_pressed(move |text, ctrl, shift, alt| {
            handle.upgrade().is_some_and(|window| {
                super::shortcuts_flow::panel_key(&window, &text, ctrl, shift, alt)
            })
        });
}

/// Grava a combinação que o usuário acabou de pressionar.
fn capture(window: &AppWindow, text: &str, ctrl: bool, shift: bool, alt: bool) {
    let Some(target) = CAPTURING.with(|slot| *slot.borrow()) else {
        return;
    };

    // Escape desiste. Sem saída o usuário ficaria preso num campo que engole
    // toda tecla que ele tentasse usar para sair dele.
    if text == "\u{1b}" {
        stop_capturing(window);
        return;
    }

    let Some(binding) = Binding::capture(text, ctrl, shift, alt) else {
        window
            .global::<ShortcutStore>()
            .set_message("Use Ctrl ou Alt junto: tecla sozinha pertence ao texto.".into());
        return;
    };

    // Dois atalhos do mesmo escopo com a mesma tecla deixariam um deles morto
    // sem nada na tela dizendo por quê.
    let taken = current().into_iter().find(|(other, existing)| {
        *other != target && other.scope() == target.scope() && *existing == binding
    });

    if let Some((other, _)) = taken {
        window.global::<ShortcutStore>().set_message(
            format!(
                "{} ja usa {} em {}.",
                other.label(),
                binding.text(),
                other.scope()
            )
            .into(),
        );
        return;
    }

    let is_default = binding == target.default_binding();
    CUSTOM.with(|custom| {
        let mut custom = custom.borrow_mut();
        // Voltar ao padrao apaga a entrada em vez de grava-la: assim um padrao
        // que mude numa versao futura ainda alcanca quem nunca trocou nada.
        if is_default {
            custom.remove(target.id());
        } else {
            custom.insert(target.id().to_string(), binding);
        }
    });

    store();
    stop_capturing(window);
    publish(window);
}

fn stop_capturing(window: &AppWindow) {
    CAPTURING.with(|slot| *slot.borrow_mut() = None);
    window.global::<ShortcutStore>().set_capturing("".into());
    window.global::<ShortcutStore>().set_message("".into());
}

fn store() {
    let snapshot = CUSTOM.with(|custom| custom.borrow().clone());
    // Falhar ao gravar nao desfaz: o atalho ja vale nesta sessao, e so a
    // memoria entre sessoes se perde.
    let _ = preferences::set_shortcuts(snapshot);
}

fn current() -> Vec<(Shortcut, Binding)> {
    CUSTOM.with(|custom| shortcuts::effective(&custom.borrow()))
}

fn publish(window: &AppWindow) {
    let rows: Vec<ShortcutRow> = current()
        .into_iter()
        .map(|(shortcut, binding)| {
            let fallback = shortcut.default_binding();
            ShortcutRow {
                id: shortcut.id().into(),
                label: shortcut.label().into(),
                scope: shortcut.scope().into(),
                keys: binding.text().into(),
                changed: binding != fallback,
                default_keys: fallback.text().into(),
            }
        })
        .collect();

    window
        .global::<ShortcutStore>()
        .set_rows(ModelRc::new(VecModel::from(rows)));
}

/// Uma tecla que ninguém mais quis. Devolve se virou ação.
///
/// Só chega aqui o que o item focado recusou — ver `ui/main.slint`. É o que
/// impede um Ctrl+W do painel de fechar o bloco enquanto o terminal está
/// recebendo exatamente essa tecla.
pub fn panel_key(window: &AppWindow, text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
    // Gravando uma combinação, toda tecla pertence à gravação.
    if CAPTURING.with(|slot| slot.borrow().is_some()) {
        capture(window, text, ctrl, shift, alt);
        return true;
    }

    let bindings = current();
    let Some(action) = shortcuts::resolve(&bindings, "Painel", text, ctrl, shift, alt) else {
        return false;
    };

    match action {
        Shortcut::NewConnection => window.global::<ConnectionStore>().invoke_create_requested(),
        Shortcut::NewTab => window.global::<WorkspaceStore>().invoke_tab_created(),
        Shortcut::TidyBlocks => window.global::<WorkspaceStore>().invoke_blocks_tidied(),
        Shortcut::CloseBlock => {
            // O bloco ativo e o que a propria lista marca: o estado dele
            // mora no Rust do workspace, e perguntar a lista evita um
            // segundo lugar guardando quem esta na frente.
            let blocks = window.global::<WorkspaceStore>().get_blocks();
            let Some(active) = blocks.iter().find(|row| row.active) else {
                return false;
            };
            window
                .global::<WorkspaceStore>()
                .invoke_block_closed(active.session.clone());
        }
        Shortcut::OpenSettings => window
            .global::<ShellStore>()
            .set_section(super::Section::Settings),
        Shortcut::LockVault => window.global::<SettingsStore>().invoke_lock_requested(),
        Shortcut::TerminalCopy | Shortcut::TerminalPaste => return false,
    }

    true
}

/// A combinação do terminal que esta tecla dispara, se alguma.
pub fn terminal_action(text: &str, ctrl: bool, shift: bool, alt: bool) -> Option<Shortcut> {
    shortcuts::resolve(&current(), "Terminal", text, ctrl, shift, alt)
}

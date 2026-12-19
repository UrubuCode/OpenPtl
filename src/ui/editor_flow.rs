//! O editor de texto remoto, ligado ao `FileStore`.
//!
//! O editor vive aqui e não no bloco porque o bloco é uma view: a Slint
//! recebe só a imagem já rasterizada e devolve teclas e cliques. Um editor
//! por vez, de propósito — abrir dois exigiria um por sessão, e isso espera
//! o estado por sessão que o resto do workspace também espera.

use std::cell::RefCell;
use std::sync::Arc;

use cosmic_text::{Action, Color, Motion};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};

use super::{AppWindow, BlockKind, FileStore, SessionStore, Theme};
use crate::backend::Backend;
use crate::libs::editor::{Palette, TextEditor};

thread_local! {
    static OPEN: RefCell<Option<TextEditor>> = const { RefCell::new(None) };
    /// O tamanho que a view mediu por último.
    ///
    /// Guardado aqui porque a medida chega enquanto o arquivo ainda está
    /// sendo lido: sem ela, o editor nasceria com área zero e a primeira
    /// pintura sairia vazia até o usuário mexer na janela.
    static LAST_SIZE: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// Corpo da fonte do editor, em pixels.
const FONT_SIZE: f32 = 14.0;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_editor_open_requested(move |path| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            open(&window, Arc::clone(&facade), &path);
        });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_resized(move |width, height| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            LAST_SIZE.with(|size| size.set((width.max(1) as u32, height.max(1) as u32)));
            OPEN.with(|slot| {
                if let Some(editor) = slot.borrow_mut().as_mut() {
                    editor.resize(width.max(1) as u32, height.max(1) as u32);
                }
            });
            draw(&window);
        });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_key_pressed(move |text, ctrl, shift| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let Some(action) = to_action(&text, ctrl, shift) else {
                return;
            };
            OPEN.with(|slot| {
                if let Some(editor) = slot.borrow_mut().as_mut() {
                    editor.act(action);
                }
            });
            draw(&window);
        });

    let handle = window.as_weak();
    window.global::<FileStore>().on_editor_clicked(move |x, y| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        OPEN.with(|slot| {
            if let Some(editor) = slot.borrow_mut().as_mut() {
                editor.act(Action::Click { x, y });
            }
        });
        draw(&window);
    });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_scrolled(move |delta| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            OPEN.with(|slot| {
                if let Some(editor) = slot.borrow_mut().as_mut() {
                    editor.scroll(delta);
                }
            });
            draw(&window);
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_editor_save_requested(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            save(&window, &facade);
        });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_close_requested(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            OPEN.with(|slot| *slot.borrow_mut() = None);
            let store = window.global::<FileStore>();
            store.set_editor_path("".into());
            store.set_editor_dirty(false);
            store.set_editor_message("".into());
        });
}

/// Abre um arquivo remoto no editor e cria o bloco que o mostra.
fn open(window: &AppWindow, backend: Arc<Backend>, path: &str) {
    // O duplo clique obedece à escolha nas Configurações. Abrir sempre no
    // embutido obrigaria quem prefere o próprio editor a passar pelo menu
    // toda vez, que é o atrito que a preferência existe para tirar.
    let preferred = crate::libs::preferences::load().editor;
    if !preferred.is_empty() {
        super::external_edit_flow::open_with(window, &backend, path, &preferred);
        return;
    }

    open_internal(window, backend, path)
}

/// Abre no editor embutido.
fn open_internal(window: &AppWindow, backend: Arc<Backend>, path: &str) {
    let session = window.global::<SessionStore>().get_active().to_string();
    let store = window.global::<FileStore>();

    // O bloco abre AGORA. Ler um arquivo por SSH leva o tempo que a rede
    // levar, e esperar aqui congelava a janela inteira sem nada na tela
    // dizendo que o duplo clique tinha pegado.
    OPEN.with(|slot| *slot.borrow_mut() = None);
    store.set_editor_path(path.into());
    store.set_editor_dirty(false);
    store.set_editor_message("".into());
    store.set_editor_loading(true);
    store.set_editor_surface(slint::Image::default());

    let name = path.rsplit('/').next().unwrap_or(path);
    super::workspace_flow::open_session_block(window, &session, name, BlockKind::Editor);

    let handle = window.as_weak();
    let target = path.to_string();
    std::thread::spawn(move || {
        let outcome = backend.sftp_read_text(&session, &target);
        let _ = handle.upgrade_in_event_loop(move |window| {
            let store = window.global::<FileStore>();
            store.set_editor_loading(false);

            match outcome {
                Ok(contents) => {
                    OPEN.with(|slot| {
                        *slot.borrow_mut() = Some(TextEditor::open(&target, &contents, FONT_SIZE));
                    });
                    // O tamanho ja foi medido pela view enquanto carregava.
                    let (width, height) = LAST_SIZE.with(|size| size.get());
                    OPEN.with(|slot| {
                        if let Some(editor) = slot.borrow_mut().as_mut() {
                            editor.resize(width.max(1), height.max(1));
                        }
                    });
                    draw(&window);
                }
                // A recusa fica no proprio bloco do editor: o usuario pediu
                // para abrir ESTE arquivo, e e ali que ele esta olhando.
                Err(error) => store.set_editor_message(format!("{error}").into()),
            }
        });
    });
}

fn save(window: &AppWindow, backend: &Backend) {
    let session = window.global::<SessionStore>().get_active().to_string();
    let store = window.global::<FileStore>();

    let Some((path, text)) = OPEN.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|editor| (editor.path().to_string(), editor.text()))
    }) else {
        return;
    };

    match backend.sftp_write_text(&session, &path, &text) {
        Ok(()) => {
            OPEN.with(|slot| {
                if let Some(editor) = slot.borrow_mut().as_mut() {
                    editor.mark_saved();
                }
            });
            store.set_editor_dirty(false);
            store.set_editor_message("Salvo.".into());
        }
        Err(error) => store.set_editor_message(format!("{error}").into()),
    }
}

/// Rasteriza o editor e publica a imagem.
fn draw(window: &AppWindow) {
    let palette = palette(window);
    let store = window.global::<FileStore>();

    let dark = window.global::<Theme>().get_dark();

    OPEN.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(editor) = slot.as_mut() else {
            return;
        };

        // O realce segue o tema: trocar para claro com as cores do escuro
        // deixaria os comentarios ilegiveis sobre papel branco.
        editor.set_dark(dark);

        let (width, height) = editor.size();
        if width == 0 || height == 0 {
            return;
        }

        let pixels = editor.render(palette);
        let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, width, height);
        store.set_editor_surface(Image::from_rgba8(buffer));
        store.set_editor_dirty(editor.dirty());

        let (line, column) = editor.cursor();
        store.set_editor_cursor(format!("{line}:{column}").into());
    });
}

/// As cores do editor, tiradas do tema em vigor.
fn palette(window: &AppWindow) -> Palette {
    let theme = window.global::<Theme>();
    Palette {
        background: to_color(theme.get_terminal_bg()),
        text: to_color(theme.get_terminal_fg()),
        cursor: to_color(theme.get_accent()),
        // A seleção é translúcida: opaca, ela apagaria o realce debaixo.
        selection: with_alpha(to_color(theme.get_accent()), 70),
        selected_text: to_color(theme.get_text_primary()),
    }
}

fn to_color(color: slint::Color) -> Color {
    Color::rgba(color.red(), color.green(), color.blue(), color.alpha())
}

fn with_alpha(color: Color, alpha: u8) -> Color {
    Color::rgba(color.r(), color.g(), color.b(), alpha)
}

/// Traduz uma tecla do Slint numa ação do editor.
///
/// Os códigos são os mesmos que o terminal usa, e estão em
/// `libs/terminal_keys.rs`; aqui eles viram movimento em vez de bytes.
fn to_action(text: &str, ctrl: bool, shift: bool) -> Option<Action> {
    let first = text.chars().next()?;

    let motion = match first {
        '\u{F700}' => Some(Motion::Up),
        '\u{F701}' => Some(Motion::Down),
        '\u{F702}' => Some(if ctrl {
            Motion::PreviousWord
        } else {
            Motion::Left
        }),
        '\u{F703}' => Some(if ctrl {
            Motion::NextWord
        } else {
            Motion::Right
        }),
        '\u{F729}' => Some(Motion::Home),
        '\u{F72B}' => Some(Motion::End),
        '\u{F72C}' => Some(Motion::PageUp),
        '\u{F72D}' => Some(Motion::PageDown),
        _ => None,
    };

    if let Some(motion) = motion {
        return Some(Action::Motion(motion));
    }

    match first {
        // Backspace apaga atras; Delete apaga a frente. Os dois caiam no
        // mesmo lugar, e a tecla Delete nao fazia o que diz.
        '\u{0008}' => Some(Action::Backspace),
        '\u{007f}' => Some(Action::Delete),
        '\u{000a}' | '\u{000d}' => Some(Action::Enter),
        '\u{0009}' => Some(if shift {
            Action::Unindent
        } else {
            Action::Indent
        }),
        '\u{001b}' => Some(Action::Escape),
        // Ctrl segurado é atalho, não texto: deixar passar escreveria o
        // caractere de controle dentro do arquivo.
        _ if ctrl => None,
        _ if first.is_control() => None,
        _ => Some(Action::Insert(first)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ctrl segurado nao escreve: sem isto um Ctrl+S gravaria um U+0013 no
    /// arquivo antes de salvar.
    #[test]
    fn a_shortcut_never_becomes_text() {
        assert!(to_action("s", true, false).is_none());
        assert!(to_action("\u{13}", true, false).is_none());
        assert!(matches!(
            to_action("s", false, false),
            Some(Action::Insert('s'))
        ));
    }

    #[test]
    fn the_arrows_move_instead_of_typing() {
        assert!(matches!(
            to_action("\u{F700}", false, false),
            Some(Action::Motion(Motion::Up))
        ));
        assert!(matches!(
            to_action("\u{F702}", true, false),
            Some(Action::Motion(Motion::PreviousWord))
        ));
    }

    /// Tab com Shift tira um nivel, que e o que todo editor faz.
    #[test]
    fn tab_indents_and_shift_tab_does_the_opposite() {
        assert!(matches!(
            to_action("\t", false, false),
            Some(Action::Indent)
        ));
        assert!(matches!(
            to_action("\t", false, true),
            Some(Action::Unindent)
        ));
    }
}

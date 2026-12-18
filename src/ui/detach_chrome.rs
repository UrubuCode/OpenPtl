//! Moldura própria da janela de bloco destacado.
//!
//! A janela roda com `no-frame`, então arrastar, maximizar, minimizar e fechar
//! precisam existir aqui. É o mesmo trabalho que `window_flow` faz para a
//! janela principal, repetido porque `AppWindow` e `BlockWindow` são tipos
//! distintos e os globais do Slint não atravessam janelas.

use slint::{ComponentHandle, LogicalPosition};

use super::BlockWindow;

/// Liga arrastar e os três botões de janela.
pub fn bind(window: &BlockWindow) {
    // Onde a janela estava quando o gesto começou.
    //
    // Guardado em vez de relido a cada movimento: `set_position` não tem
    // efeito imediato, então reler logo em seguida devolvia o valor antigo e o
    // deslocamento entrava duas vezes — era o que fazia a janela tremer.
    let origin = std::rc::Rc::new(std::cell::Cell::new((0.0_f32, 0.0_f32)));

    let handle = window.as_weak();
    let slot = std::rc::Rc::clone(&origin);
    window.on_drag_started(move || {
        if let Some(window) = handle.upgrade() {
            let at = window
                .window()
                .position()
                .to_logical(window.window().scale_factor());
            slot.set((at.x, at.y));
        }
    });

    let handle = window.as_weak();
    let slot = std::rc::Rc::clone(&origin);
    window.on_dragged(move |dx, dy| {
        let Some(window) = handle.upgrade() else {
            return;
        };

        // Arrastar uma janela maximizada a restaura, como manda o
        // comportamento habitual do sistema.
        if window.window().is_maximized() {
            window.window().set_maximized(false);
            window.set_chrome_maximized(false);
            let at = window
                .window()
                .position()
                .to_logical(window.window().scale_factor());
            slot.set((at.x, at.y));
            return;
        }

        let (x, y) = slot.get();
        let next = (x + dx, y + dy);
        window
            .window()
            .set_position(LogicalPosition::new(next.0, next.1));
        slot.set(next);
    });

    let handle = window.as_weak();
    window.on_minimize_requested(move || {
        if let Some(window) = handle.upgrade() {
            window.window().set_minimized(true);
        }
    });

    let handle = window.as_weak();
    window.on_maximize_toggled(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let next = !window.window().is_maximized();
        window.window().set_maximized(next);
        window.set_chrome_maximized(next);
    });
}

//! O tema de cores, aplicado a cada janela.
//!
//! A preferência mora fora do cofre (`libs/preferences.rs`) porque precisa
//! valer na tela de destravar. Daqui ela vai para o global `Theme`, que
//! resolve sozinho o caso "seguir o sistema" — quem sabe o esquema do sistema
//! é o Slint, não nós.
//!
//! Aplicar janela por janela não é redundância: globais do Slint **não são
//! compartilhados entre janelas**. Uma janela destacada nasce no padrão e
//! ficaria escura num produto claro se ninguém lhe dissesse.

use std::cell::Cell;

use slint::ComponentHandle;

use super::{AppWindow, BlockWindow, Theme};
use crate::libs::preferences::{self, Preferences, ThemePreference};

thread_local! {
    /// O que vale agora, para as janelas que nascerem depois.
    static CURRENT: Cell<ThemePreference> = const { Cell::new(ThemePreference::System) };
}

/// Lê o disco e aplica na janela principal.
pub fn bind(window: &AppWindow) {
    let chosen = preferences::load().theme;
    CURRENT.set(chosen);
    window
        .global::<Theme>()
        .set_preference(chosen.as_str().into());
}

/// Troca o tema, grava e aplica. Devolve o que ficou valendo.
pub fn choose(window: &AppWindow, value: &str) -> ThemePreference {
    let chosen = ThemePreference::parse(value);
    CURRENT.set(chosen);
    window
        .global::<Theme>()
        .set_preference(chosen.as_str().into());

    // Falhar ao gravar não desfaz a escolha: o tema já está na tela, e só a
    // memória entre sessões se perde. Dizer "não consegui" para uma cor seria
    // mais ruído do que ajuda.
    let _ = preferences::save(&Preferences { theme: chosen });

    chosen
}

/// O tema que vale, para uma janela que acabou de nascer.
pub fn apply_to_block(window: &BlockWindow) {
    let chosen = CURRENT.get();
    window
        .global::<Theme>()
        .set_preference(chosen.as_str().into());
}

/// O que está valendo, para a interface mostrar escolhido.
pub fn current() -> ThemePreference {
    CURRENT.get()
}

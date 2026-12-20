//! Fluxo de configurações e bloqueio manual do cofre.
//!
//! O rascunho da interface cobre apenas as preferências cujo comportamento já
//! existe no binário nativo. As demais continuam guardadas no cofre intactas:
//! salvar aqui nunca as sobrescreve com valores inventados.

use std::sync::Arc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::{AppWindow, SelectOption, SettingsDraft, SettingsStore};
use crate::backend::Backend;
use crate::libs::models::AppSettings;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    bind_theme(window);
    super::lang_flow::bind(window);
    bind_editor(window, &backend);
    bind_master_password(window, Arc::clone(&backend));
    let handle = window.as_weak();
    let saving = Arc::clone(&backend);
    window.global::<SettingsStore>().on_saved(move |draft| {
        let Some(window) = handle.upgrade() else {
            return;
        };

        let outcome = saving
            .settings()
            .and_then(|current| saving.settings_update(merge(current, &draft)));

        match outcome {
            Ok(saved) => {
                window.global::<SettingsStore>().set_draft(to_draft(&saved));
                window
                    .global::<SettingsStore>()
                    .set_message("Preferências salvas.".into());
            }
            Err(error) => window
                .global::<SettingsStore>()
                .set_message(format!("{error}").into()),
        }
    });

    let handle = window.as_weak();
    window.global::<SettingsStore>().on_lock_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        match backend.lock() {
            Ok(status) => super::bridge::apply_vault_status(&window, status),
            Err(error) => window
                .global::<SettingsStore>()
                .set_message(format!("{error}").into()),
        }
    });
}

pub fn refresh(window: &AppWindow, backend: &Backend) {
    match backend.settings() {
        Ok(settings) => window
            .global::<SettingsStore>()
            .set_draft(to_draft(&settings)),
        Err(error) => window
            .global::<SettingsStore>()
            .set_message(format!("{error}").into()),
    }
}

fn to_draft(settings: &AppSettings) -> SettingsDraft {
    SettingsDraft {
        inactivity_lock_minutes: settings.inactivity_lock_minutes.to_string().into(),
        // Deste aparelho, nao do cofre: o teto e sobre quem pode chegar
        // perto desta maquina.
        standby_lock_minutes: crate::libs::preferences::load()
            .standby_lock_minutes
            .to_string()
            .into(),
        auto_reconnect_enabled: settings.auto_reconnect_enabled,
        reconnect_delay_seconds: settings.reconnect_delay_seconds.to_string().into(),
        terminal_copy_on_select: settings.terminal_copy_on_select,
        terminal_right_click_paste: settings.terminal_right_click_paste,
        terminal_ctrl_shift_shortcuts: settings.terminal_ctrl_shift_shortcuts,
    }
}

/// Aplica o rascunho sobre as configurações vindas do cofre, preservando todo
/// campo que a interface ainda não expõe.
fn merge(mut settings: AppSettings, draft: &SettingsDraft) -> AppSettings {
    settings.inactivity_lock_minutes = parse_or_keep(
        &draft.inactivity_lock_minutes,
        settings.inactivity_lock_minutes,
    );
    let standby = crate::libs::preferences::load().standby_lock_minutes;
    let _ = crate::libs::preferences::set_standby_lock_minutes(parse_or_keep(
        &draft.standby_lock_minutes,
        standby,
    ));
    settings.auto_reconnect_enabled = draft.auto_reconnect_enabled;
    settings.reconnect_delay_seconds = parse_or_keep(
        &draft.reconnect_delay_seconds,
        settings.reconnect_delay_seconds,
    );
    settings.terminal_copy_on_select = draft.terminal_copy_on_select;
    settings.terminal_right_click_paste = draft.terminal_right_click_paste;
    settings.terminal_ctrl_shift_shortcuts = draft.terminal_ctrl_shift_shortcuts;
    settings
}

/// Texto inválido mantém o valor atual em vez de zerar a preferência.
fn parse_or_keep(value: &slint::SharedString, current: u32) -> u32 {
    value.trim().parse().unwrap_or(current)
}

/// Troca de senha mestre. O resultado aparece na própria seção de segurança,
/// não numa mensagem global: é ali que o usuário está olhando.
fn bind_master_password(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    window.global::<SettingsStore>().on_master_password_changed(
        move |current, next, confirmation| {
            let Some(window) = handle.upgrade() else {
                return;
            };

            match backend.change_master_password(&current, &next, &confirmation) {
                Ok(()) => window
                    .global::<SettingsStore>()
                    .set_password_message("Senha mestre atualizada.".into()),
                Err(error) => window
                    .global::<SettingsStore>()
                    .set_password_message(format!("{error}").into()),
            }
        },
    );
}

/// Tema de cores. Fora de `SettingsDraft` porque vive fora do cofre.
fn bind_theme(window: &AppWindow) {
    super::theme_flow::bind(window);
    window
        .global::<SettingsStore>()
        .set_theme(super::theme_flow::current().as_str().into());

    let handle = window.as_weak();
    window
        .global::<SettingsStore>()
        .on_theme_chosen(move |value| {
            if let Some(window) = handle.upgrade() {
                let chosen = super::theme_flow::choose(&window, &value);
                window
                    .global::<SettingsStore>()
                    .set_theme(chosen.as_str().into());
            }
        });
}

/// Qual editor o duplo clique usa. Fora de `SettingsDraft` porque vive fora
/// do cofre, pela mesma razão do tema.
fn bind_editor(window: &AppWindow, backend: &Backend) {
    let store = window.global::<SettingsStore>();

    // "Embutido" encabeça a lista e é o padrão: é o único que sempre existe,
    // e os outros dependem do que a máquina tem instalado.
    let mut options = vec![SelectOption {
        id: "".into(),
        label: "Editor embutido".into(),
    }];
    options.extend(
        backend
            .external_editors()
            .into_iter()
            .map(|editor| SelectOption {
                id: editor.id.into(),
                label: editor.label.into(),
            }),
    );

    let chosen = crate::libs::preferences::load().editor;
    let label = options
        .iter()
        .find(|option| option.id == chosen.as_str())
        .map(|option| option.label.clone())
        // O editor escolhido foi desinstalado: dizer isso é melhor do que
        // mostrar um campo em branco e deixar o usuário adivinhar.
        .unwrap_or_else(|| "Editor que nao esta mais instalado".into());

    store.set_editors(ModelRc::new(VecModel::from(options)));
    store.set_editor(chosen.into());
    store.set_editor_label(label);

    let handle = window.as_weak();
    store.on_editor_chosen(move |id| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let _ = crate::libs::preferences::set_editor(id.to_string());
        let store = window.global::<SettingsStore>();
        store.set_editor(id.clone());
        let chosen: Vec<SelectOption> = store.get_editors().iter().collect();
        if let Some(found) = chosen.iter().find(|option| option.id == id) {
            store.set_editor_label(found.label.clone());
        }
    });
}

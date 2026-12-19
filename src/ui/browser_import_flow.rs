//! Importar senhas de navegador: escolher, ensinar, conferir e guardar.
//!
//! Quatro passos porque o terceiro é de outra pessoa: entre "abrir o
//! navegador" e "ler o arquivo" quem trabalha é o usuário, e a tela precisa
//! esperar sem fingir que está fazendo algo.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{AppWindow, BrowserImportStore, ImportBrowserRow, ImportStep, ImportedLoginRow};
use crate::backend::{Backend, ImportOutcome, ImportPlan};

thread_local! {
    /// A prévia fica aqui entre conferir e guardar.
    ///
    /// Não vai para o global do Slint porque carrega as senhas: o que a tela
    /// recebe é só título, site e usuário. O `CLAUDE.md` manda a lista ter
    /// resumo, e o segredo só sair do cofre para preencher um formulário.
    static PLAN: RefCell<Option<ImportPlan>> = const { RefCell::new(None) };
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let store = window.global::<BrowserImportStore>();

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_open_requested(move || {
        if let Some(window) = handle.upgrade() {
            let store = window.global::<BrowserImportStore>();
            let rows: Vec<ImportBrowserRow> = facade
                .browsers_installed()
                .into_iter()
                .map(|found| ImportBrowserRow {
                    id: found.id.into(),
                    label: found.label.into(),
                })
                .collect();
            store.set_browsers(ModelRc::new(VecModel::from(rows)));
            reset(&store);
            store.set_open(true);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_browser_chosen(move |id| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<BrowserImportStore>();
        let Some(found) = facade
            .browsers_installed()
            .into_iter()
            .find(|item| id == item.id)
        else {
            store.set_error("Este navegador não está mais instalado".into());
            return;
        };

        let steps: Vec<SharedString> = found.steps.iter().map(SharedString::from).collect();

        // O endereco vai para a area de transferencia porque o Chromium NAO
        // aceita pagina interna na linha de comando — e defesa dele, nao
        // defeito nosso. Colar e o unico caminho, entao pelo menos nao se
        // digita.
        super::clipboard::copy(&found.passwords_url);
        store.set_chosen_label(found.label.as_str().into());
        store.set_steps(ModelRc::new(VecModel::from(steps)));
        store.set_step(ImportStep::Steps);

        // Abrir falhar não impede nada: a pessoa chega à página sozinha, e o
        // passo a passo continua na tela.
        if let Err(error) = facade.browser_open(&id) {
            store.set_error(format!("{error}").into());
        } else {
            store.set_error(SharedString::new());
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_file_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let Some(path) = pick_csv() else {
            return;
        };
        read_file(&window, &facade, path);
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_import_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<BrowserImportStore>();
        if store.get_busy() {
            return;
        }

        // Sai do `thread_local` por valor: a gravação acontece noutra thread,
        // e deixar a cópia com as senhas aqui só aumentaria o tempo em que
        // elas existem em claro.
        let Some(plan) = PLAN.with(|slot| slot.borrow_mut().take()) else {
            return;
        };
        store.set_busy(true);
        store.set_progress_done(0);
        store.set_progress_total(plan.fresh() as i32);
        store.set_progress_label("Preparando…".into());

        let stepping = handle.clone();
        let deliver = handle.clone();
        let opened = Arc::clone(&facade);
        facade.browser_csv_import_async(
            plan,
            move |done, total| {
                // Vem da thread de gravação: tocar num global de fora do laço
                // de eventos é o erro que o Slint não perdoa.
                let _ = stepping.upgrade_in_event_loop(move |window| {
                    let store = window.global::<BrowserImportStore>();
                    store.set_progress_done(done as i32);
                    // A última etapa é a escrita no cofre, que é uma só e não
                    // tem passos: dizer o nome dela evita a barra parecer
                    // travada no fim.
                    store.set_progress_label(if done >= total {
                        "Gravando no cofre…".into()
                    } else {
                        SharedString::from("Preparando…")
                    });
                });
            },
            move |saved| {
                let _ = deliver.upgrade_in_event_loop(move |window| {
                    let store = window.global::<BrowserImportStore>();
                    store.set_busy(false);
                    match saved {
                        Ok(outcome) => {
                            store.set_summary(summary_of(&outcome).into());
                            store.set_step(ImportStep::Done);
                            store.set_error(SharedString::new());
                            super::site_logins_flow::refresh(&window, &opened);
                        }
                        Err(error) => store.set_error(format!("{error}").into()),
                    }
                });
            },
        );
    });

    let handle = window.as_weak();
    store.on_file_remove_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<BrowserImportStore>();
        let path = store.get_file_path().to_string();
        match std::fs::remove_file(&path) {
            Ok(()) => {
                store.set_file_removed(true);
                store.set_error(SharedString::new());
            }
            Err(error) => store.set_error(format!("Não deu para apagar: {error}").into()),
        }
    });

    let handle = window.as_weak();
    store.on_dismissed(move || {
        if let Some(window) = handle.upgrade() {
            let store = window.global::<BrowserImportStore>();
            store.set_open(false);
            reset(&store);
            PLAN.with(|slot| slot.borrow_mut().take());
        }
    });
}

/// Pede a prévia e volta pelo laço de eventos.
///
/// O trabalho sai da thread da interface; a resposta precisa voltar para ela,
/// porque os globais do Slint só podem ser tocados de lá.
fn read_file(window: &AppWindow, backend: &Arc<Backend>, path: PathBuf) {
    window.global::<BrowserImportStore>().set_busy(true);

    let deliver = window.as_weak();
    let shown = path.display().to_string();
    backend.browser_csv_plan_async(path, move |outcome| {
        let _ = deliver.upgrade_in_event_loop(move |window| {
            let store = window.global::<BrowserImportStore>();
            store.set_busy(false);

            match outcome {
                Ok(plan) => {
                    let rows: Vec<ImportedLoginRow> = plan
                        .rows
                        .iter()
                        .map(|row| ImportedLoginRow {
                            title: row.title.as_str().into(),
                            site: row.site.as_str().into(),
                            username: row.username.as_str().into(),
                            repeated: row.repeated,
                        })
                        .collect();

                    store.set_summary(preview_of(plan.rows.len(), plan.fresh()).into());
                    store.set_rows(ModelRc::new(VecModel::from(rows)));
                    store.set_file_path(shown.into());
                    store.set_file_removed(false);
                    store.set_step(ImportStep::Preview);
                    store.set_error(SharedString::new());
                    PLAN.with(|slot| *slot.borrow_mut() = Some(plan));
                }
                Err(error) => store.set_error(format!("{error}").into()),
            }
        });
    });
}

/// Diálogo do sistema. Modal de propósito: é o usuário escolhendo.
fn pick_csv() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Escolher o arquivo exportado")
        .add_filter("CSV de senhas", &["csv"])
        .pick_file()
}

fn preview_of(total: usize, fresh: usize) -> String {
    let repeated = total.saturating_sub(fresh);
    match (fresh, repeated) {
        (0, 0) => "O arquivo não trouxe nenhuma senha.".into(),
        (0, _) => format!("Todas as {repeated} senhas do arquivo já estão no cofre."),
        (_, 0) => format!("{fresh} senhas para guardar."),
        _ => format!("{fresh} senhas para guardar; {repeated} já estão no cofre e ficam de fora."),
    }
}

fn summary_of(outcome: &ImportOutcome) -> String {
    let saved = match outcome.added {
        0 => "Nada foi guardado.".to_string(),
        1 => "Uma senha guardada no cofre.".to_string(),
        count => format!("{count} senhas guardadas no cofre."),
    };
    // A recusa e dita, e nao engolida: uma linha com endereco que o cofre
    // nao aceita some em silencio se ninguem contar.
    match outcome.refused {
        0 => saved,
        1 => format!("{saved} Uma linha foi recusada por endereco invalido."),
        many => format!("{saved} {many} linhas foram recusadas por endereco invalido."),
    }
}

fn reset(store: &BrowserImportStore) {
    store.set_step(ImportStep::Browser);
    store.set_rows(ModelRc::new(VecModel::<ImportedLoginRow>::default()));
    store.set_steps(ModelRc::new(VecModel::<SharedString>::default()));
    store.set_summary(SharedString::new());
    store.set_error(SharedString::new());
    store.set_file_path(SharedString::new());
    store.set_file_removed(false);
    store.set_busy(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_counts_what_stays_out() {
        assert!(preview_of(0, 0).contains("nenhuma"));
        assert!(preview_of(3, 0).contains("3 senhas do arquivo"));
        assert!(preview_of(3, 3).contains("3 senhas para guardar"));
        let mixed = preview_of(5, 2);
        assert!(mixed.contains("2 senhas"), "{mixed}");
        assert!(mixed.contains("3 já estão"), "{mixed}");
    }

    #[test]
    fn the_summary_speaks_portuguese_for_one() {
        let one = ImportOutcome {
            added: 1,
            refused: 0,
        };
        assert!(summary_of(&one).contains("Uma senha"));
        let many = ImportOutcome {
            added: 4,
            refused: 0,
        };
        assert!(summary_of(&many).starts_with("4 senhas"));
        let none = ImportOutcome {
            added: 0,
            refused: 0,
        };
        assert!(summary_of(&none).contains("Nada"));
        let mixed = ImportOutcome {
            added: 2,
            refused: 3,
        };
        assert!(
            summary_of(&mixed).contains("3 linhas"),
            "conta as recusadas"
        );
    }
}

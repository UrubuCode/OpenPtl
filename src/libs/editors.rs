//! Editores externos instalados na máquina.
//!
//! Um arquivo remoto não se abre direto num editor local: ele é baixado para
//! um temporário, aberto ali, e reenviado quando muda. Este módulo cuida só
//! de **quais** editores existem; abrir e vigiar é de quem chama.
//!
//! A procura é por caminhos conhecidos e pelo `PATH`, nunca por registro do
//! sistema: é a mesma lista nas três plataformas, e um editor que não esteja
//! em nenhum dos dois lugares o usuário aponta à mão nas configurações.

use std::path::PathBuf;

/// Um editor que dá para abrir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalEditor {
    /// Identificador estável, para gravar a escolha.
    pub id: String,
    pub label: String,
    pub command: PathBuf,
}

/// Os editores que procuramos, em ordem de preferência.
///
/// O par é (id, nome na tela, executáveis). Vários executáveis por editor
/// porque o mesmo programa se chama diferente conforme a instalação: o VS
/// Code é `code` no PATH e `Code.exe` na pasta dele.
const KNOWN: [(&str, &str, &[&str]); 6] = [
    ("vscode", "Visual Studio Code", &["code", "code-insiders"]),
    ("zed", "Zed", &["zed", "zeditor"]),
    ("sublime", "Sublime Text", &["subl", "sublime_text"]),
    ("neovim", "Neovim", &["nvim"]),
    ("notepadpp", "Notepad++", &["notepad++"]),
    ("vim", "Vim", &["vim"]),
];

/// Procura os editores instalados.
pub fn detect() -> Vec<ExternalEditor> {
    KNOWN
        .iter()
        .filter_map(|(id, label, binaries)| {
            binaries.iter().find_map(|binary| {
                which(binary).map(|command| ExternalEditor {
                    id: (*id).to_string(),
                    label: (*label).to_string(),
                    command,
                })
            })
        })
        .collect()
}

/// O caminho de um executável, se ele existir.
///
/// Percorre o `PATH` à mão em vez de chamar `where` ou `which`: lançar um
/// processo por candidato, seis vezes, a cada abertura do menu, custaria mais
/// do que ler uma variável de ambiente.
fn which(binary: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;

    for folder in std::env::split_paths(&path) {
        for candidate in candidates(binary) {
            let full = folder.join(&candidate);
            if full.is_file() {
                return Some(full);
            }
        }
    }

    None
}

/// Os nomes de arquivo que um executável pode ter nesta plataforma.
fn candidates(binary: &str) -> Vec<String> {
    if cfg!(windows) {
        // No Windows o executável raramente é o nome puro: o VS Code instala
        // um `code.cmd`, e procurar só por `code` não acharia nada.
        ["exe", "cmd", "bat", "com"]
            .iter()
            .map(|ext| format!("{binary}.{ext}"))
            .chain(std::iter::once(binary.to_string()))
            .collect()
    } else {
        vec![binary.to_string()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No Windows o nome puro quase nunca e o executavel: `code` e um
    /// `code.cmd`, e procurar so pelo nome nao acharia nada.
    #[test]
    fn windows_looks_for_the_script_extensions_too() {
        let found = candidates("code");
        if cfg!(windows) {
            assert!(found.contains(&"code.cmd".to_string()));
            assert!(found.contains(&"code.exe".to_string()));
            assert!(found.contains(&"code".to_string()));
        } else {
            assert_eq!(found, vec!["code".to_string()]);
        }
    }

    /// Cada editor conhecido tem id unico: a escolha e gravada por id.
    #[test]
    fn every_known_editor_has_its_own_id() {
        let mut ids: Vec<&str> = KNOWN.iter().map(|(id, _, _)| *id).collect();
        ids.sort_unstable();
        let total = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), total);
    }

    /// Procurar nao pode falhar nem travar, mesmo sem nenhum editor.
    #[test]
    fn detecting_never_panics() {
        let _ = detect();
    }
}

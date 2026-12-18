//! Verificações sobre os arquivos `.slint`, feitas como teste.
//!
//! O Slint aceita em silêncio coisas que só aparecem na tela: componente sem
//! base vira 0×0 sem aviso, e callback sem handler devolve o padrão do tipo.
//! Conveniente para compilar página sem backend, caro quando o silêncio esconde
//! um defeito. Estes testes trocam o silêncio por falha de build.

use std::fs;
use std::path::{Path, PathBuf};

/// Todo arquivo `.slint` do projeto.
fn slint_files() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "slint") {
                out.push(path);
            }
        }
    }

    let mut out = Vec::new();
    walk(Path::new("ui"), &mut out);
    out
}

/// Todo componente declara de quem herda.
///
/// Sem base, a raiz é o builtin `Empty`, que fora de um layout assume o tamanho
/// implícito — zero — e é centralizado na janela. Foi assim que `Overlays`
/// ficou 0×0 e levou junto a modal de conexões, a gaveta do keychain e a
/// confirmação de chave de host: a propriedade de abertura mudava certo, só não
/// havia área onde desenhar.
#[test]
fn every_component_declares_what_it_inherits() {
    let mut faltando = Vec::new();

    for path in slint_files() {
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        for (number, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            let declaration = trimmed
                .strip_prefix("export component ")
                .or_else(|| trimmed.strip_prefix("component "));

            let Some(rest) = declaration else {
                continue;
            };
            // `Nome {` sem `inherits` no meio.
            if rest.trim_end().ends_with('{') && !rest.contains(" inherits ") {
                faltando.push(format!("{}:{}: {}", path.display(), number + 1, trimmed));
            }
        }
    }

    assert!(
        faltando.is_empty(),
        "componente sem `inherits` vira 0x0 e some da tela:\n{}",
        faltando.join("\n")
    );
}

/// Toda modal e gaveta recorta o próprio painel.
///
/// Com `clip`, geometria quebrada faz o painel sumir — sintoma óbvio. Sem ele,
/// o conteúdo transborda e aparece solto sobre a página, sem fundo atrás, que é
/// bem mais difícil de ligar à causa.
#[test]
fn modal_and_drawer_clip_their_panel() {
    for name in ["ui/patterns/modal.slint", "ui/patterns/drawer.slint"] {
        let content = fs::read_to_string(name).unwrap_or_default();
        assert!(
            content.contains("clip: true"),
            "{} precisa recortar o painel: sem isso, geometria quebrada vaza \
             conteudo em vez de sumir",
            name
        );
    }
}

/// Linha de lista deve ter altura mínima, e não só altura.
///
/// Dentro de um layout quem decide é a altura preferida, e um `Rectangle`
/// cujos filhos estão todos posicionados à mão não tem nenhuma: o layout
/// esmaga a linha para zero. Foi o que aconteceu com a tabela do explorador
/// quando o corpo da linha passou a viver dentro de um retângulo próprio,
/// para poder deslizar e ganhar sombra ao ser segurado.
///
/// O Slint recusa `height` e `min-height` juntos, então quem é item de lista
/// declara só `min-height`. Esta verificação é estreita de propósito: vale
/// para os componentes que um `for` instancia dentro de um layout.
#[test]
fn a_list_row_declares_a_minimum_height() {
    const ROWS: [&str; 1] = ["ui/components/file-line.slint"];

    for path in ROWS {
        let source = fs::read_to_string(path).expect("linha de lista sumiu do projeto");

        assert!(
            source.contains("min-height:"),
            "{path} nao declara min-height: dentro de um layout a linha vira 0px",
        );
    }
}

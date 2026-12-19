//! Cor e ícone de um grupo: o que a pessoa escolhe para reconhecer o grupo
//! de relance, sem ler o nome.
//!
//! Duas tabelas de texto, pela mesma razão das plataformas: o id gravado é
//! uma palavra estável (`ambar`, `servidor`), e não um `#rrggbb` nem um
//! caminho de arquivo. Um hex gravado no cofre não saberia clarear no tema
//! claro, e um caminho gravado quebraria no dia em que o SVG mudasse de
//! lugar. O id sobrevive aos dois.
//!
//! Vazio é o padrão, sempre. Um grupo criado antes desta versão, ou criado
//! por um aparelho que não a conhece, chega aqui com os dois campos vazios e
//! aparece com o ícone da área de trabalho em âmbar — que é exatamente como
//! ele aparecia antes.

/// As cores oferecidas. O tom em si é decisão do tema, em
/// `ui/theme/group-style.slint`: aqui só mora a lista do que existe.
///
/// A **primeira** é o padrão, o que um grupo sem escolha mostra. Tirar o
/// padrão da ordem, em vez de guardá-lo numa constante à parte, impede que
/// os dois discordem calados.
pub const COLOURS: &[&str] = &[
    "ambar", "azul", "verde", "roxo", "rosa", "vermelho", "ciano", "cinza",
];

/// Os ícones oferecidos, pelo nome do SVG em `assets/icons/`.
///
/// Escolhidos entre os que o programa já desenha: um conjunto novo só para
/// isto seria mais peso de download do que ajuda para quem organiza.
pub const ICONS: &[&str] = &[
    "workspace",
    "server",
    "globe",
    "security",
    "key",
    "terminal",
    "files",
    "chip",
    "archive",
    "home",
    "bot",
    "notes",
];

/// Aceita o que está na tabela, e vazio, que é o padrão.
///
/// Rejeitar o desconhecido é o ponto: um id que vem de outro aparelho mais
/// novo não pode virar cor nenhuma na tela sem que se saiba por quê.
pub fn is_colour(id: &str) -> bool {
    id.is_empty() || COLOURS.contains(&id)
}

pub fn is_icon(id: &str) -> bool {
    id.is_empty() || ICONS.contains(&id)
}

/// Guarda só o que a tabela conhece. O resto vira o padrão, em silêncio: um
/// grupo com cor estranha é um grupo, e esconder o grupo seria pior.
pub fn clean_colour(id: &str) -> String {
    if is_colour(id) {
        id.into()
    } else {
        String::new()
    }
}

pub fn clean_icon(id: &str) -> String {
    if is_icon(id) {
        id.into()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ids_are_unique() {
        for table in [COLOURS, ICONS] {
            let mut seen = std::collections::BTreeSet::new();
            for id in table {
                assert!(seen.insert(*id), "{id} aparece duas vezes");
            }
        }
    }

    /// O padrao mora em tres lugares, e os tres tem de concordar.
    ///
    /// Aqui esta a verdade; `ui/theme/group-style.slint` decide como ele
    /// aparece, e `ui/components/style-picker.slint` decide qual celula fica
    /// marcada quando a pessoa ainda nao escolheu nada. Trocar o padrao em um
    /// so deixaria o seletor marcando uma cor e o cartao mostrando outra.
    #[test]
    fn the_defaults_agree_everywhere() {
        let picker = std::fs::read_to_string("ui/components/style-picker.slint")
            .expect("ui/components/style-picker.slint sumiu");
        for id in [COLOURS[0], ICONS[0]] {
            assert!(
                picker.contains(&format!("== \"\" && id == \"{id}\"")),
                "o seletor nao marca {id} como padrao",
            );
        }
    }

    /// Todo icone oferecido TEM de existir no disco.
    ///
    /// Oferecer um icone que nao carrega daria uma celula vazia no seletor,
    /// e vazio e indistinguivel de "ainda nao carregou".
    #[test]
    fn every_offered_icon_exists() {
        for id in ICONS {
            let path = format!("assets/icons/{id}.svg");
            assert!(
                std::path::Path::new(&path).exists(),
                "o seletor oferece {path}, que nao existe",
            );
        }
    }

    /// A tabela do Slint TEM de conhecer todo id daqui, nos dois sentidos.
    #[test]
    fn the_slint_table_knows_every_choice() {
        let source = std::fs::read_to_string("ui/theme/group-style.slint")
            .expect("ui/theme/group-style.slint sumiu");

        for id in COLOURS {
            assert!(
                source.contains(&format!("\"{id}\"")),
                "o tema nao conhece a cor {id}",
            );
        }
        for id in ICONS {
            assert!(
                source.contains(&format!("\"{id}\"")),
                "o tema nao conhece o icone {id}",
            );
        }
    }

    #[test]
    fn the_unknown_becomes_the_default() {
        assert_eq!(clean_colour("azul"), "azul");
        assert_eq!(clean_colour(""), "");
        assert_eq!(clean_colour("fucsia-neon"), "");
        assert_eq!(clean_icon("chip"), "chip");
        assert_eq!(clean_icon("../../etc/passwd"), "");
    }
}

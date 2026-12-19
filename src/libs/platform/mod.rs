//! Que sistema roda do outro lado, e como mostrá-lo.
//!
//! Uma tabela, não um enum: a identidade é um texto estável (`ubuntu`,
//! `windows-11`, `freebsd`) e tudo o mais — rótulo, cor, ícone — sai dela.
//! Enum seria o caminho natural em Rust, e é o errado aqui por três razões:
//!
//! O formato local é posicional, então um valor gravado tem de sobreviver a
//! versões que não conhecem os novos. Texto sobrevive; variante nova no meio
//! de um enum não.
//!
//! Cada protocolo descobre a plataforma do seu jeito — SSH lê
//! `/etc/os-release`, RDP vai ler a versão que o servidor anuncia, SMB o
//! dialeto negociado. O que eles têm em comum é o **resultado**, e é ele que
//! mora aqui.
//!
//! E acrescentar Windows 11, Rocky ou Alpine passa a ser uma linha nesta
//! tabela mais um SVG, sem tocar em quem desenha nem em quem detecta.

mod detect;
pub mod store;

pub use detect::{from_os_release, from_windows_version};

/// Uma plataforma conhecida.
///
/// Só identidade e nome: o ícone e a cor são decisão do tema e vivem em
/// `ui/theme/platform.slint`. Guardá-los aqui também criaria dois lugares
/// para a mesma escolha, e o segundo envelheceria calado.
pub struct Platform {
    /// Texto estável, gravado em disco. Nunca mude um que já saiu em versão.
    pub id: &'static str,
    pub label: &'static str,
}

/// A tabela. Acrescentar plataforma é acrescentar linha aqui, e o par dela
/// em `ui/theme/platform.slint`, que dá o ícone e a cor. Um teste falha se
/// os dois saírem de sincronia.
pub const CATALOGUE: &[Platform] = &[
    p("ubuntu", "Ubuntu"),
    p("debian", "Debian"),
    p("fedora", "Fedora"),
    p("rhel", "Red Hat"),
    p("centos", "CentOS"),
    p("rocky", "Rocky Linux"),
    p("almalinux", "AlmaLinux"),
    p("arch", "Arch Linux"),
    p("alpine", "Alpine"),
    p("opensuse", "openSUSE"),
    p("gentoo", "Gentoo"),
    p("linux", "Linux"),
    p("freebsd", "FreeBSD"),
    p("openbsd", "OpenBSD"),
    p("netbsd", "NetBSD"),
    p("macos", "macOS"),
    // Windows entra agora, mesmo sem RDP: a detecção por SSH já encontra
    // servidores com OpenSSH no Windows, e deixar o buraco para depois
    // garantiria que a tabela precisasse mudar de forma quando o RDP chegar.
    p("windows-7", "Windows 7"),
    p("windows-8", "Windows 8"),
    p("windows-10", "Windows 10"),
    p("windows-11", "Windows 11"),
    p("windows-server", "Windows Server"),
    p("windows", "Windows"),
];

const fn p(id: &'static str, label: &'static str) -> Platform {
    Platform { id, label }
}

/// A plataforma de um id, se a tabela a conhecer.
pub fn find(id: &str) -> Option<&'static Platform> {
    CATALOGUE.iter().find(|platform| platform.id == id)
}

/// O nome de uma plataforma, para a interface mostrar.
///
/// Vazio quando não se sabe: inventar "Desconhecido" ocuparia a linha com
/// uma palavra que não diz nada, e a ausência já diz que ainda não
/// conectamos.
pub fn label_of(id: &str) -> &'static str {
    find(id).map(|platform| platform.label).unwrap_or_default()
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Id duplicado faria `find` devolver a primeira por acaso.
    #[test]
    fn every_platform_has_its_own_id() {
        let mut ids: Vec<&str> = CATALOGUE.iter().map(|platform| platform.id).collect();
        ids.sort_unstable();
        let total = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), total, "ha id repetido no catalogo");
    }

    /// A reserva que o detector usa quando nao reconhece o sistema TEM de
    /// existir na tabela, senao ele devolve um id que nao desenha nada.
    #[test]
    fn the_detector_fallback_is_in_the_catalogue() {
        assert!(find("linux").is_some());
        assert!(find("windows").is_some());
    }

    /// Todo SVG que o tema referencia TEM de existir: um caminho errado
    /// desenha nada, e nada e indistinguivel de "ainda nao detectei".
    ///
    /// Le os caminhos do proprio arquivo do tema, e nao de uma lista aqui:
    /// assim o teste confere o que e usado de verdade.
    #[test]
    fn every_icon_the_theme_names_exists() {
        let source = std::fs::read_to_string("ui/theme/platform.slint")
            .expect("ui/theme/platform.slint sumiu");

        let mut found = 0;
        for piece in source.split("assets/icons/os/").skip(1) {
            let Some(name) = piece.split('"').next() else {
                continue;
            };
            let path = format!("assets/icons/os/{name}");
            assert!(
                std::path::Path::new(&path).exists(),
                "o tema aponta para {path}, que nao existe",
            );
            found += 1;
        }

        assert!(found > 0, "o tema nao referencia nenhum icone");
    }

    /// A tabela do Slint TEM de conhecer todo id daqui.
    ///
    /// Divergir em silencio daria icone vazio para um sistema recem-
    /// acrescentado, e vazio e indistinguivel de "ainda nao detectei" — o
    /// pior resultado possivel, porque esconde o proprio defeito.
    #[test]
    fn the_slint_table_knows_every_platform() {
        let source = std::fs::read_to_string("ui/theme/platform.slint")
            .expect("ui/theme/platform.slint sumiu");

        for platform in CATALOGUE {
            let needle = format!("\"{}\"", platform.id);
            assert!(
                source.contains(&needle),
                "{} nao aparece em ui/theme/platform.slint",
                platform.id,
            );
        }
    }
}

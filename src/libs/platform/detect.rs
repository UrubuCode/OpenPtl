//! Como cada protocolo chega a um id de plataforma.
//!
//! Só a tradução mora aqui — texto bruto que veio do servidor, id da tabela.
//! Quem obtém esse texto é o protocolo: o SSH roda `/etc/os-release`, e o RDP
//! e o SMB, quando existirem, lerão o que o servidor anuncia no aperto de
//! mão. Separar assim é o que permite acrescentar um protocolo sem mexer em
//! quem desenha.

use super::find;

/// O id a partir do `/etc/os-release` de um sistema tipo Unix.
///
/// Usa `ID` e, se ele for desconhecido, `ID_LIKE` — é para isso que `ID_LIKE`
/// existe. Um `ID=rocky` numa versão que ainda não conheça o Rocky cai em
/// `rhel` e desenha o ícone certo da família, em vez de nada.
pub fn from_os_release(text: &str) -> &'static str {
    let id = field(text, "ID");
    if let Some(found) = id.as_deref().and_then(find) {
        return found.id;
    }

    // `ID_LIKE` traz uma lista separada por espaço, da mais próxima à mais
    // distante: `ID_LIKE="rhel centos fedora"`.
    if let Some(like) = field(text, "ID_LIKE") {
        for candidate in like.split_whitespace() {
            if let Some(found) = find(candidate) {
                return found.id;
            }
        }
    }

    if id.is_some() || text.contains("PRETTY_NAME") {
        // Respondeu, mas nada que a tabela conheca: ainda e um Unix, e o
        // icone generico diz mais do que um vazio.
        return "linux";
    }

    ""
}

/// O id a partir da versão que um servidor Windows anuncia.
///
/// Serve ao RDP e ao SMB, que ainda não existem, e já ao OpenSSH rodando no
/// Windows. A versão vem como `10.0.22631` ou texto solto com o nome.
pub fn from_windows_version(text: &str) -> &'static str {
    let lower = text.to_lowercase();

    if lower.contains("server") {
        return "windows-server";
    }

    // O Windows 11 se identifica como 10.0, e só a compilação os separa: a
    // 22000 é a primeira dele. Sem isso, todo Windows 11 apareceria como 10.
    if let Some(build) = build_number(&lower) {
        return if build >= 22000 {
            "windows-11"
        } else {
            "windows-10"
        };
    }

    for (needle, id) in [
        ("windows 11", "windows-11"),
        ("windows 10", "windows-10"),
        ("windows 8", "windows-8"),
        ("windows 7", "windows-7"),
    ] {
        if lower.contains(needle) {
            return id;
        }
    }

    if lower.contains("windows") {
        return "windows";
    }

    ""
}

/// O terceiro número de uma versão `10.0.22631`.
fn build_number(text: &str) -> Option<u32> {
    let start = text.find("10.0.")?;
    text[start + 5..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect::<String>()
        .parse()
        .ok()
}

/// O valor de um campo do `os-release`, sem aspas.
///
/// Comparação do nome em maiúscula e valor em minúscula: o arquivo é
/// `CHAVE=valor`, e os ids da tabela são minúsculos.
fn field(text: &str, name: &str) -> Option<String> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == name)
        .map(|(_, value)| {
            value
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_lowercase()
        })
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_common_distributions_are_recognised() {
        assert_eq!(from_os_release("ID=ubuntu\nVERSION_ID=\"24.04\""), "ubuntu");
        assert_eq!(from_os_release("ID=debian"), "debian");
        assert_eq!(from_os_release("ID=\"arch\""), "arch");
        assert_eq!(from_os_release("ID=alpine"), "alpine");
        assert_eq!(from_os_release("ID=freebsd"), "freebsd");
    }

    /// `ID_LIKE` existe exatamente para o caso de a tabela nao conhecer o
    /// `ID`: melhor o icone da familia certa do que nenhum.
    #[test]
    fn an_unknown_id_falls_back_to_the_family_it_declares() {
        let text = "ID=navegador-os\nID_LIKE=\"rhel centos fedora\"";
        assert_eq!(from_os_release(text), "rhel");

        let text = "ID=pop\nID_LIKE=ubuntu debian";
        assert_eq!(from_os_release(text), "ubuntu");
    }

    /// Respondeu algo que nao reconhecemos: ainda e Linux.
    #[test]
    fn something_unknown_is_still_linux() {
        assert_eq!(from_os_release("PRETTY_NAME=\"Alguma coisa\""), "linux");
        assert_eq!(from_os_release("ID=inexistente"), "linux");
    }

    /// Nao respondeu nada: nao inventamos plataforma.
    #[test]
    fn no_answer_means_no_platform() {
        assert_eq!(from_os_release(""), "");
        assert_eq!(from_os_release("   \n  "), "");
    }

    /// O Windows 11 se declara 10.0; so a compilacao os separa.
    #[test]
    fn eleven_is_told_apart_from_ten_by_the_build() {
        assert_eq!(from_windows_version("10.0.22631"), "windows-11");
        assert_eq!(from_windows_version("10.0.22000"), "windows-11");
        assert_eq!(from_windows_version("10.0.19045"), "windows-10");
        assert_eq!(from_windows_version("Windows 11 Pro"), "windows-11");
        assert_eq!(from_windows_version("Windows 7"), "windows-7");
        assert_eq!(
            from_windows_version("Windows Server 2022"),
            "windows-server"
        );
        assert_eq!(from_windows_version("algo"), "");
    }
}

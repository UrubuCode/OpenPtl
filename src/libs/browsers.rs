//! Navegadores instalados, e onde cada um guarda o botão de exportar senhas.
//!
//! O OpenPtl **não lê** o banco de senhas de navegador nenhum. Decifrar o
//! `Login Data` do Chromium com a DPAPI é possível, e é literalmente o que um
//! ladrão de credenciais faz: mesmo arquivo, mesma chamada, mesma sequência.
//! A Microsoft criou o App-Bound Encryption para impedir isso, e um antivírus
//! que marcasse o OpenPtl por fazê-lo estaria certo.
//!
//! O que existe aqui é só a porta da frente: abrir o navegador na página de
//! senhas dele, explicar o passo a passo, e esperar o arquivo que a pessoa
//! decidiu exportar. A diferença para o leitor do Termius é que o Termius não
//! tem exportação nenhuma — quando existe caminho sancionado, usar o outro é
//! escolha, e não necessidade.
//!
//! Chave de acesso não entra: a chave privada nasce no TPM e não sai de lá,
//! por construção. O caminho para movê-las é o CXF da FIDO Alliance, que o
//! Windows ainda não implementou. Quando implementar, entra como mais um
//! formato de arquivo nesta mesma tela.

use std::path::PathBuf;
use std::process::Command;

use anyhow::{anyhow, Result};

/// A família decide o passo a passo: os Chromium têm todos a mesma tela.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Chromium,
    Firefox,
}

/// Um navegador que o programa sabe encontrar.
pub struct Spec {
    /// Texto estável. Nunca mude um que já saiu em versão.
    pub id: &'static str,
    pub label: &'static str,
    pub family: Family,
    /// A página de senhas, do próprio navegador. É constante nossa, e nunca
    /// vem de fora: é argumento de linha de comando para um executável.
    pub passwords_url: &'static str,
    /// Onde procurar, relativo às pastas de programas e à do usuário.
    pub windows_paths: &'static [&'static str],
}

/// A tabela. Acrescentar navegador é acrescentar linha.
pub const CATALOGUE: &[Spec] = &[
    Spec {
        id: "edge",
        label: "Microsoft Edge",
        family: Family::Chromium,
        passwords_url: "edge://wallet/passwords",
        windows_paths: &[
            "{pf86}/Microsoft/Edge/Application/msedge.exe",
            "{pf}/Microsoft/Edge/Application/msedge.exe",
        ],
    },
    Spec {
        id: "chrome",
        label: "Google Chrome",
        family: Family::Chromium,
        passwords_url: "chrome://password-manager/passwords",
        windows_paths: &[
            "{pf}/Google/Chrome/Application/chrome.exe",
            "{pf86}/Google/Chrome/Application/chrome.exe",
            "{local}/Google/Chrome/Application/chrome.exe",
        ],
    },
    Spec {
        id: "brave",
        label: "Brave",
        family: Family::Chromium,
        passwords_url: "brave://password-manager/passwords",
        windows_paths: &[
            "{pf}/BraveSoftware/Brave-Browser/Application/brave.exe",
            "{pf86}/BraveSoftware/Brave-Browser/Application/brave.exe",
            "{local}/BraveSoftware/Brave-Browser/Application/brave.exe",
        ],
    },
    Spec {
        id: "vivaldi",
        label: "Vivaldi",
        family: Family::Chromium,
        passwords_url: "vivaldi://settings/passwords",
        windows_paths: &[
            "{local}/Vivaldi/Application/vivaldi.exe",
            "{pf}/Vivaldi/Application/vivaldi.exe",
        ],
    },
    Spec {
        id: "opera",
        label: "Opera",
        family: Family::Chromium,
        passwords_url: "opera://settings/passwords",
        windows_paths: &["{local}/Programs/Opera/opera.exe"],
    },
    Spec {
        id: "firefox",
        label: "Mozilla Firefox",
        family: Family::Firefox,
        passwords_url: "about:logins",
        windows_paths: &[
            "{pf}/Mozilla Firefox/firefox.exe",
            "{pf86}/Mozilla Firefox/firefox.exe",
        ],
    },
];

/// Um navegador achado no disco.
#[derive(Debug, Clone)]
pub struct Found {
    pub id: String,
    pub label: String,
    pub executable: PathBuf,
    pub passwords_url: String,
    /// O caminho até o botão, em palavras, para quem está olhando a tela.
    pub steps: Vec<String>,
}

/// Os que existem neste computador, na ordem da tabela.
pub fn installed() -> Vec<Found> {
    CATALOGUE.iter().filter_map(locate).collect()
}

fn locate(spec: &Spec) -> Option<Found> {
    let executable = spec.windows_paths.iter().find_map(|pattern| {
        let path = PathBuf::from(expand(pattern)?);
        path.is_file().then_some(path)
    })?;

    Some(Found {
        id: spec.id.to_string(),
        label: spec.label.to_string(),
        executable,
        passwords_url: spec.passwords_url.to_string(),
        steps: steps_for(spec),
    })
}

/// Troca `{pf}`, `{pf86}` e `{local}` pelas pastas do sistema.
fn expand(pattern: &str) -> Option<String> {
    let var = |name: &str| std::env::var(name).ok();
    let replaced = pattern
        .replace("{pf86}", &var("ProgramFiles(x86)")?)
        .replace("{pf}", &var("ProgramFiles")?)
        .replace("{local}", &var("LOCALAPPDATA")?);
    Some(replaced)
}

fn steps_for(spec: &Spec) -> Vec<String> {
    match spec.family {
        Family::Chromium => vec![
            format!(
                "O {} abre. Cole {} na barra de endereços e tecle Enter — o endereço já está copiado.",
                spec.label, spec.passwords_url,
            ),
            "Clique nos três pontos ao lado de “Senhas salvas” e escolha “Exportar senhas”.".into(),
            "O Windows vai pedir a sua identificação — é o próprio navegador conferindo que é você."
                .into(),
            "Salve o arquivo .csv onde preferir; em seguida escolha esse arquivo aqui.".into(),
        ],
        Family::Firefox => vec![
            format!(
                "O {} abre. Cole {} na barra de endereços e tecle Enter — o endereço já está copiado.",
                spec.label, spec.passwords_url,
            ),
            "Clique nos três pontos no canto superior direito e escolha “Exportar contas”.".into(),
            "Confirme; o Firefox vai pedir a senha do Windows.".into(),
            "Salve o arquivo .csv onde preferir; em seguida escolha esse arquivo aqui.".into(),
        ],
    }
}

/// Traz o navegador para a frente. **Sem** o endereço como argumento.
///
/// O Chromium ignora de propósito qualquer `chrome://`, `edge://` ou
/// `brave://` passado na linha de comando — é uma defesa dele, para que
/// nenhum programa de fora mande o navegador abrir uma página interna. Passar
/// mesmo assim não dá erro: abre a página inicial, e quem está olhando acha
/// que o OpenPtl errou o endereço.
///
/// Então aqui só se abre o navegador, e a página fica com a pessoa: o
/// endereço vai para a área de transferência e o primeiro passo manda colar.
/// É um passo a mais, e é o único caminho que funciona de verdade.
pub fn open(id: &str) -> Result<()> {
    let found = installed()
        .into_iter()
        .find(|item| item.id == id)
        .ok_or_else(|| anyhow!("Este navegador não está instalado aqui"))?;

    Command::new(&found.executable)
        .spawn()
        .map(|_| ())
        .map_err(|error| anyhow!("Não deu para abrir o navegador: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ids_are_unique_and_every_one_has_a_page() {
        let mut seen = std::collections::BTreeSet::new();
        for spec in CATALOGUE {
            assert!(seen.insert(spec.id), "{} aparece duas vezes", spec.id);
            assert!(!spec.windows_paths.is_empty(), "{} sem caminho", spec.id);
            assert!(
                spec.passwords_url.contains("://") || spec.passwords_url.starts_with("about:"),
                "{} com endereco estranho",
                spec.id,
            );
        }
    }

    /// Nenhum endereco da tabela pode ser http(s).
    ///
    /// Sao todos paginas internas do proprio navegador. Um `https://` aqui
    /// mandaria a pessoa para um site, que e exatamente o passo que um golpe
    /// de phishing precisaria.
    #[test]
    fn no_page_points_to_the_web() {
        for spec in CATALOGUE {
            assert!(
                !spec.passwords_url.starts_with("http"),
                "{} aponta para a web",
                spec.id,
            );
        }
    }

    #[test]
    fn every_browser_explains_itself() {
        for spec in CATALOGUE {
            let steps = steps_for(spec);
            assert!(steps.len() >= 3, "{} explica de menos", spec.id);
            assert!(
                steps.iter().any(|step| step.contains(".csv")),
                "{} nao diz o que fazer com o arquivo",
                spec.id,
            );
        }
    }

    #[test]
    fn an_unknown_browser_is_refused() {
        assert!(!CATALOGUE.iter().any(|spec| spec.id == "netscape"));
        assert!(open("netscape").is_err());
    }
}

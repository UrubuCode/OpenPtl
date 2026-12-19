//! Leitura do CSV que um navegador exporta.
//!
//! O arquivo é texto puro — o próprio navegador avisa isso ao exportar —, e
//! por isso ele é o elo fraco enquanto existir. Aqui ele é lido uma vez, para
//! a memória, e nada do conteúdo entra em log, mensagem de erro ou prévia de
//! senha. A tela oferece apagá-lo no fim.
//!
//! O analisador é nosso, e não uma dependência: são cinco colunas e as regras
//! de aspas do RFC 4180. Uma caixa de senhas com crase, vírgula e quebra de
//! linha dentro de um campo é o caso NORMAL aqui, não o exótico, então a
//! parte que importa é justamente a que um `split(',')` erraria.

use anyhow::{anyhow, Result};

use super::models::SecretString;

/// Teto do arquivo. Um cofre de navegador com dez mil senhas não chega perto
/// disso; o limite existe para um arquivo trocado não virar consumo de
/// memória sem fim.
pub const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// Uma linha lida. O que vier sem senha ou sem endereço não chega aqui.
#[derive(Debug, Clone)]
pub struct Imported {
    pub title: String,
    pub url: String,
    pub username: String,
    pub password: SecretString,
    pub note: String,
}

/// Divide o texto em registros e campos, respeitando aspas.
///
/// `""` dentro de um campo entre aspas é uma aspa literal, e a quebra de
/// linha entre aspas pertence ao campo.
fn split_records(text: &str) -> Vec<Vec<String>> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();

    while let Some(letter) = chars.next() {
        match letter {
            '"' if quoted => {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            }
            '"' => quoted = true,
            ',' if !quoted => record.push(std::mem::take(&mut field)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            other => field.push(other),
        }
    }

    if !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }

    records
}

/// Onde está cada coisa, pelo cabeçalho.
///
/// Pela posição não dava: o Chromium exporta `name,url,username,password,note`
/// e o Firefox `url,username,password,...` com mais seis colunas. Ler pelo
/// nome também sobrevive a uma coluna nova no meio, que já aconteceu.
struct Columns {
    title: Option<usize>,
    url: Option<usize>,
    username: Option<usize>,
    password: Option<usize>,
    note: Option<usize>,
}

impl Columns {
    fn read(header: &[String]) -> Result<Self> {
        let at = |names: &[&str]| {
            header.iter().position(|column| {
                let name = column.trim().trim_start_matches('\u{feff}').to_lowercase();
                names.contains(&name.as_str())
            })
        };

        let columns = Self {
            title: at(&["name", "title"]),
            url: at(&["url", "login_uri", "origin_url", "web site", "website"]),
            username: at(&["username", "login_username", "user"]),
            password: at(&["password", "login_password"]),
            note: at(&["note", "notes", "comment"]),
        };

        if columns.password.is_none() || columns.url.is_none() {
            return Err(anyhow!(
                "Este arquivo não parece um CSV de senhas: faltam as colunas de endereço e senha"
            ));
        }
        Ok(columns)
    }

    fn get(&self, row: &[String], which: Option<usize>) -> String {
        which
            .and_then(|index| row.get(index))
            .map(|value| value.trim().to_string())
            .unwrap_or_default()
    }
}

/// Lê o conteúdo de um CSV exportado por navegador.
///
/// Linha sem senha é descartada em silêncio: o Firefox exporta entradas de
/// "nunca salvar para este site", que são endereço sem credencial nenhuma.
pub fn parse(text: &str) -> Result<Vec<Imported>> {
    let records = split_records(text);
    let header = records
        .first()
        .ok_or_else(|| anyhow!("O arquivo está vazio"))?;
    let columns = Columns::read(header)?;

    let mut found = Vec::new();
    for row in records.iter().skip(1) {
        // Linha em branco no fim do arquivo é comum e não é erro.
        if row.iter().all(|field| field.trim().is_empty()) {
            continue;
        }

        let password = columns.get(row, columns.password);
        let url = columns.get(row, columns.url);
        if password.is_empty() || url.is_empty() {
            continue;
        }

        let title = match columns.get(row, columns.title) {
            name if !name.is_empty() => name,
            // O Firefox não exporta nome: o domínio é o melhor que há.
            _ => host_of(&url),
        };

        found.push(Imported {
            title,
            url,
            username: columns.get(row, columns.username),
            password: password.into(),
            note: columns.get(row, columns.note),
        });
    }

    Ok(found)
}

/// O domínio de um endereço, para servir de nome.
fn host_of(url: &str) -> String {
    let without_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(without_scheme)
        .trim_start_matches("www.")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_what_chromium_exports() {
        let text = "name,url,username,password,note\n\
                    Exemplo,https://exemplo.com/login,ana,segredo,\n";
        let found = parse(text).expect("ler");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Exemplo");
        assert_eq!(found[0].username, "ana");
        assert_eq!(found[0].password.expose(), "segredo");
    }

    #[test]
    fn it_reads_what_firefox_exports() {
        let text = "\"url\",\"username\",\"password\",\"httpRealm\",\"guid\"\n\
                    \"https://www.exemplo.com\",\"ana\",\"segredo\",\"\",\"x\"\n";
        let found = parse(text).expect("ler");
        assert_eq!(found.len(), 1);
        // Sem coluna de nome, o dominio vira o nome.
        assert_eq!(found[0].title, "exemplo.com");
    }

    /// O caso que um `split(',')` erraria, e que aqui e o normal.
    #[test]
    fn a_password_may_hold_a_comma_a_quote_and_a_newline() {
        let text = "name,url,username,password,note\n\
                    \"Casa, a\",https://a.com,ana,\"p,a\"\"s\nword\",\"nota, dela\"\n";
        let found = parse(text).expect("ler");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Casa, a");
        assert_eq!(found[0].password.expose(), "p,a\"s\nword");
        assert_eq!(found[0].note, "nota, dela");
    }

    #[test]
    fn a_row_without_a_password_is_dropped() {
        let text = "name,url,username,password,note\n\
                    Sem senha,https://a.com,ana,,\n\
                    Com senha,https://b.com,ana,x,\n";
        let found = parse(text).expect("ler");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Com senha");
    }

    #[test]
    fn a_file_that_is_not_a_password_csv_is_refused() {
        let error = parse("a,b,c\n1,2,3\n").expect_err("recusar");
        let text = format!("{error}");
        assert!(text.contains("CSV de senhas"), "{text}");
    }

    /// A mensagem de erro NAO pode carregar o conteudo do arquivo.
    #[test]
    fn the_refusal_never_quotes_the_file() {
        let error = parse("coluna\nsenha-secreta-do-usuario\n").expect_err("recusar");
        let text = format!("{error}");
        assert!(!text.contains("senha-secreta"), "{text}");
    }

    #[test]
    fn an_empty_file_is_refused() {
        assert!(parse("").is_err());
    }

    #[test]
    fn the_byte_order_mark_does_not_hide_the_first_column() {
        let text = "\u{feff}name,url,username,password\nA,https://a.com,ana,x\n";
        assert_eq!(parse(text).expect("ler").len(), 1);
    }
}

//! Reading the CSV that a browser exports.
//!
//! The file is plain text — the browser itself warns of this when exporting — and
//! so it is the weak link for as long as it exists. Here it is read once, into
//! memory, and none of the content enters a log, an error message or a password
//! preview. The screen offers to delete it at the end.
//!
//! The parser is ours, not a dependency: it is five columns and the quoting
//! rules of RFC 4180. A password box with backticks, commas and line breaks
//! inside a field is the NORMAL case here, not the exotic one, so the
//! part that matters is precisely the one a `split(',')` would get wrong.

use anyhow::{anyhow, Result};

use super::models::SecretString;

/// Ceiling of the file. A browser vault with ten thousand passwords does not come near
/// it; the limit exists so a swapped file does not turn into endless
/// memory consumption.
pub const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// A line read. Whatever comes without a password or without an address does not get here.
#[derive(Debug, Clone)]
pub struct Imported {
    pub title: String,
    pub url: String,
    pub username: String,
    pub password: SecretString,
    pub note: String,
}

/// Splits the text into records and fields, respecting quotes.
///
/// `""` inside a quoted field is a literal quote, and the line
/// break between quotes belongs to the field.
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

/// Where each thing is, by the header.
///
/// By position it would not work: Chromium exports `name,url,username,password,note`
/// and Firefox `url,username,password,...` with six more columns. Reading by
/// name also survives a new column in the middle, which has already happened.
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
                "This file does not look like a password CSV: the address and password columns are missing"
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

/// Reads the content of a CSV exported by a browser.
///
/// A line without a password is dropped silently: Firefox exports entries of
/// "never save for this site", which are an address with no credential at all.
pub fn parse(text: &str) -> Result<Vec<Imported>> {
    let records = split_records(text);
    let header = records
        .first()
        .ok_or_else(|| anyhow!("The file is empty"))?;
    let columns = Columns::read(header)?;

    let mut found = Vec::new();
    for row in records.iter().skip(1) {
        // A blank line at the end of the file is common and is not an error.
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
            // Firefox does not export a name: the domain is the best there is.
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

/// The domain of an address, to serve as a name.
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
        let found = parse(text).expect("read");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Exemplo");
        assert_eq!(found[0].username, "ana");
        assert_eq!(found[0].password.expose(), "segredo");
    }

    #[test]
    fn it_reads_what_firefox_exports() {
        let text = "\"url\",\"username\",\"password\",\"httpRealm\",\"guid\"\n\
                    \"https://www.exemplo.com\",\"ana\",\"segredo\",\"\",\"x\"\n";
        let found = parse(text).expect("read");
        assert_eq!(found.len(), 1);
        // Without a name column, the domain becomes the name.
        assert_eq!(found[0].title, "exemplo.com");
    }

    /// The case a `split(',')` would get wrong, and which here is the normal one.
    #[test]
    fn a_password_may_hold_a_comma_a_quote_and_a_newline() {
        let text = "name,url,username,password,note\n\
                    \"Casa, a\",https://a.com,ana,\"p,a\"\"s\nword\",\"nota, dela\"\n";
        let found = parse(text).expect("read");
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
        let found = parse(text).expect("read");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Com senha");
    }

    #[test]
    fn a_file_that_is_not_a_password_csv_is_refused() {
        let error = parse("a,b,c\n1,2,3\n").expect_err("refuse");
        let text = format!("{error}");
        assert!(text.contains("password CSV"), "{text}");
    }

    /// The error message must NOT carry the content of the file.
    #[test]
    fn the_refusal_never_quotes_the_file() {
        let error = parse("coluna\nsenha-secreta-do-usuario\n").expect_err("refuse");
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
        assert_eq!(parse(text).expect("read").len(), 1);
    }
}

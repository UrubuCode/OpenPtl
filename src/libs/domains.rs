//! Agrupar logins por domínio, para procurar sem abrir tudo.
//!
//! A lista mostra o domínio e o que há dentro — `2 domínios, 3 contas` — e os
//! subdomínios e as contas só aparecem ao abrir o grupo.
//!
//! **O índice NÃO fica em claro no disco.** A tentação é essa: domínio e
//! contagem parecem inofensivos perto de uma senha. Não são. A lista de onde
//! alguém tem conta diz o banco, o emprego, o plano de saúde — é o que um
//! invasor procura primeiro, e serve de mapa para phishing dirigido. Então o
//! agrupamento é calculado em memória, a partir do resumo que o cofre já
//! devolve decifrado, e nada novo é gravado.
//!
//! Isso sai barato porque `site_logins.bin` é UM arquivo: abri-lo custa uma
//! decifragem, não uma por login. Um índice à parte economizaria quase nada e
//! custaria um arquivo a mais para vazar.

use std::collections::BTreeMap;

/// O domínio que junta um grupo.
///
/// Quem decide é a Public Suffix List, pelo `psl`: saber que `com.br` é um
/// sufixo e `com.br` sozinho não é domínio de ninguém não é regra que se
/// escreva à mão. A lista tem milhares de entradas, muda sozinha, e toda
/// tabela caseira acerta o próprio país e erra o resto.
///
/// Sem resposta — host sem ponto, endereço IP, sufixo puro — o host vale por
/// si: agrupar de menos é melhor do que juntar o que não é parente.
pub fn registrable(host: &str) -> String {
    let host = host.trim().trim_end_matches('.').to_lowercase();
    // Endereco IP nao tem sufixo publico, e a lista nao sabe disso: ela
    // devolve os dois ultimos numeros como se fossem dominio e sufixo, e
    // dois servidores da mesma rede acabariam no mesmo grupo por acidente.
    if host.parse::<std::net::IpAddr>().is_ok() {
        return host;
    }
    psl::domain_str(&host).map(str::to_string).unwrap_or(host)
}

/// O host de um endereço guardado.
///
/// O IPv6 vem entre colchetes — `https://[2001:db8::1]:8443` —, e é por isso
/// que a porta não se corta em qualquer dois-pontos: o endereço é feito
/// deles. Os colchetes saem, porque quem procura digita o endereço, não a
/// pontuação da URL.
pub fn host_of(uri: &str) -> String {
    let without_scheme = uri.split_once("://").map(|(_, rest)| rest).unwrap_or(uri);
    let authority = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(without_scheme);

    let host = match authority.strip_prefix('[') {
        // Entre colchetes: tudo até o fecho é o endereço, dois-pontos e tudo.
        Some(rest) => rest.split(']').next().unwrap_or(rest),
        // Fora deles, o primeiro dois-pontos começa a porta.
        None => authority.split(':').next().unwrap_or(authority),
    };
    host.to_lowercase()
}

/// Um login, reduzido ao que a busca precisa. Sem senha, como toda lista.
pub struct Entry {
    pub id: String,
    pub title: String,
    pub username: String,
    pub host: String,
}

/// Um domínio e o que há dentro dele.
pub struct Group {
    pub domain: String,
    /// Os hosts distintos, em ordem.
    pub hosts: Vec<String>,
    pub accounts: Vec<Entry>,
}

impl Group {
    pub fn domain_count(&self) -> usize {
        self.hosts.len()
    }
}

/// Junta os logins por domínio, já filtrados pela busca.
///
/// A busca casa com o domínio, com o host, com o título e com o usuário.
/// Procurar pelo subdomínio inteiro tem de achar o grupo dele e mostrar a
/// conta lá dentro — por isso o filtro roda ANTES do agrupamento, e o grupo
/// sobrevive se qualquer conta dele casar.
pub fn group(entries: Vec<Entry>, query: &str) -> Vec<Group> {
    let needle = query.trim().to_lowercase();
    let mut buckets: BTreeMap<String, Group> = BTreeMap::new();

    for entry in entries {
        let domain = registrable(&entry.host);
        if !needle.is_empty() && !matches(&entry, &domain, &needle) {
            continue;
        }

        let group = buckets.entry(domain.clone()).or_insert_with(|| Group {
            domain,
            hosts: Vec::new(),
            accounts: Vec::new(),
        });
        if !entry.host.is_empty() && !group.hosts.contains(&entry.host) {
            group.hosts.push(entry.host.clone());
        }
        group.accounts.push(entry);
    }

    for group in buckets.values_mut() {
        group.hosts.sort();
    }
    buckets.into_values().collect()
}

fn matches(entry: &Entry, domain: &str, needle: &str) -> bool {
    domain.contains(needle)
        || entry.host.contains(needle)
        || entry.title.to_lowercase().contains(needle)
        || entry.username.to_lowercase().contains(needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(host: &str, user: &str) -> Entry {
        Entry {
            id: format!("{host}/{user}"),
            title: host.into(),
            username: user.into(),
            host: host.into(),
        }
    }

    /// Sufixo de duas partes nao pode virar o dominio do grupo.
    #[test]
    fn a_two_part_suffix_is_not_the_domain() {
        assert_eq!(registrable("loja.exemplo.com.br"), "exemplo.com.br");
        assert_eq!(registrable("a.b.exemplo.co.uk"), "exemplo.co.uk");
        assert_eq!(registrable("exemplo.com.br"), "exemplo.com.br");
    }

    #[test]
    fn an_ordinary_domain_keeps_two_labels() {
        assert_eq!(registrable("mail.exemplo.com"), "exemplo.com");
        assert_eq!(registrable("exemplo.com"), "exemplo.com");
    }

    /// Sem resposta da lista, o host vale por si.
    #[test]
    fn what_has_no_suffix_stands_alone() {
        assert_eq!(registrable("localhost"), "localhost");
    }

    /// Endereco IP nao se agrupa pelos numeros finais.
    ///
    /// A lista publica nao conhece IP e devolveria os dois ultimos rotulos
    /// como se fossem dominio e sufixo: toda a 192.168.0.x cairia num grupo
    /// chamado "0.10", e vizinhos de rede virariam parentes.
    #[test]
    fn an_ip_address_is_its_own_group() {
        assert_eq!(registrable("192.168.0.10"), "192.168.0.10");
        assert_eq!(registrable("10.0.0.1"), "10.0.0.1");
        assert_eq!(registrable("2001:db8::1"), "2001:db8::1");
        assert_eq!(registrable("::1"), "::1");
    }

    /// O IPv6 vem entre colchetes, e e feito de dois-pontos.
    #[test]
    fn a_bracketed_address_survives_the_port() {
        assert_eq!(host_of("https://[2001:db8::1]:8443/entrar"), "2001:db8::1");
        assert_eq!(host_of("https://[2001:DB8::1]"), "2001:db8::1");
        assert_eq!(host_of("https://[::1]:3000"), "::1");
        // E continua sendo o proprio grupo depois de extraido.
        assert_eq!(
            registrable(&host_of("https://[2001:db8::1]:8443")),
            "2001:db8::1"
        );
    }

    #[test]
    fn the_host_comes_out_of_the_address() {
        assert_eq!(
            host_of("https://loja.exemplo.com/entrar"),
            "loja.exemplo.com"
        );
        assert_eq!(host_of("https://exemplo.com:8443"), "exemplo.com");
        assert_eq!(host_of("exemplo.com"), "exemplo.com");
    }

    #[test]
    fn subdomains_gather_under_one_domain() {
        let found = group(
            vec![
                entry("loja.exemplo.com.br", "ana"),
                entry("painel.exemplo.com.br", "ana"),
                entry("painel.exemplo.com.br", "bruno"),
            ],
            "",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].domain, "exemplo.com.br");
        assert_eq!(found[0].domain_count(), 2, "dois dominios");
        assert_eq!(found[0].accounts.len(), 3, "tres contas");
    }

    /// Procurar pelo subdominio tem de achar o GRUPO dele.
    #[test]
    fn searching_a_subdomain_finds_its_domain() {
        let found = group(
            vec![
                entry("loja.exemplo.com.br", "ana"),
                entry("outro.com", "ana"),
            ],
            "loja.exemplo",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].domain, "exemplo.com.br");
        assert_eq!(found[0].accounts.len(), 1);
    }

    #[test]
    fn searching_the_domain_brings_every_subdomain() {
        let found = group(
            vec![
                entry("loja.exemplo.com.br", "ana"),
                entry("painel.exemplo.com.br", "ana"),
                entry("outro.com", "ana"),
            ],
            "exemplo",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].accounts.len(), 2);
    }

    #[test]
    fn the_search_also_looks_at_the_user_and_the_title() {
        let entries = || vec![entry("a.com", "ana"), entry("b.com", "bruno")];
        assert_eq!(group(entries(), "bruno").len(), 1);
        assert_eq!(group(entries(), "b.com").len(), 1);
        assert_eq!(group(entries(), "ninguem").len(), 0);
    }
}

//! Grouping logins by domain, to search without opening everything.
//!
//! The list shows the domain and what is inside — `2 domains, 3 accounts` — and the
//! subdomains and accounts only appear when the group is opened.
//!
//! **The index is NOT kept in the clear on disk.** The temptation is there: domain and
//! count look harmless next to a password. They are not. The list of where
//! someone has an account says the bank, the job, the health plan — it is what an
//! attacker looks for first, and it serves as a map for targeted phishing. So the
//! grouping is computed in memory, from the summary the vault already
//! returns decrypted, and nothing new is written.
//!
//! This comes cheap because `site_logins.bin` is ONE file: opening it costs one
//! decryption, not one per login. A separate index would save almost nothing and
//! would cost one more file to leak.

use std::collections::BTreeMap;

/// The domain that gathers a group.
///
/// The Public Suffix List decides, through `psl`: knowing that `com.br` is a
/// suffix and `com.br` alone is nobody's domain is not a rule to
/// write by hand. The list has thousands of entries, changes on its own, and every
/// home-made table gets its own country right and the rest wrong.
///
/// With no answer — host without a dot, IP address, bare suffix — the host stands for
/// itself: grouping too little is better than joining what is not related.
pub fn registrable(host: &str) -> String {
    let host = host.trim().trim_end_matches('.').to_lowercase();
    // An IP address has no public suffix, and the list does not know that: it
    // returns the last two numbers as if they were domain and suffix, and
    // two servers on the same network would end up in the same group by accident.
    if host.parse::<std::net::IpAddr>().is_ok() {
        return host;
    }
    psl::domain_str(&host).map(str::to_string).unwrap_or(host)
}

/// The host of a stored address.
///
/// IPv6 comes in brackets — `https://[2001:db8::1]:8443` —, and that is why
/// the port is not cut at just any colon: the address is made
/// of them. The brackets go away, because whoever searches types the address, not the
/// punctuation of the URL.
pub fn host_of(uri: &str) -> String {
    let without_scheme = uri.split_once("://").map(|(_, rest)| rest).unwrap_or(uri);
    let authority = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(without_scheme);

    let host = match authority.strip_prefix('[') {
        // In brackets: everything up to the closing bracket is the address, colons and all.
        Some(rest) => rest.split(']').next().unwrap_or(rest),
        // Outside them, the first colon starts the port.
        None => authority.split(':').next().unwrap_or(authority),
    };
    host.to_lowercase()
}

/// A login, reduced to what the search needs. No password, like every list.
pub struct Entry {
    pub id: String,
    pub title: String,
    pub username: String,
    pub host: String,
}

/// A domain and what is inside it.
pub struct Group {
    pub domain: String,
    /// The distinct hosts, in order.
    pub hosts: Vec<String>,
    pub accounts: Vec<Entry>,
}

impl Group {
    pub fn domain_count(&self) -> usize {
        self.hosts.len()
    }
}

/// Groups the logins by domain, already filtered by the search.
///
/// The search matches the domain, the host, the title and the user.
/// Searching for the whole subdomain must find its group and show the
/// account inside — that is why the filter runs BEFORE the grouping, and the group
/// survives if any account of it matches.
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

    /// A two-part suffix cannot become the domain of the group.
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

    /// With no answer from the list, the host stands for itself.
    #[test]
    fn what_has_no_suffix_stands_alone() {
        assert_eq!(registrable("localhost"), "localhost");
    }

    /// An IP address is not grouped by its final numbers.
    ///
    /// The public list does not know IP and would return the last two labels
    /// as if they were domain and suffix: the whole 192.168.0.x would land in a group
    /// called "0.10", and network neighbours would become relatives.
    #[test]
    fn an_ip_address_is_its_own_group() {
        assert_eq!(registrable("192.168.0.10"), "192.168.0.10");
        assert_eq!(registrable("10.0.0.1"), "10.0.0.1");
        assert_eq!(registrable("2001:db8::1"), "2001:db8::1");
        assert_eq!(registrable("::1"), "::1");
    }

    /// IPv6 comes in brackets, and is made of colons.
    #[test]
    fn a_bracketed_address_survives_the_port() {
        assert_eq!(host_of("https://[2001:db8::1]:8443/entrar"), "2001:db8::1");
        assert_eq!(host_of("https://[2001:DB8::1]"), "2001:db8::1");
        assert_eq!(host_of("https://[::1]:3000"), "::1");
        // And it keeps being its own group after being extracted.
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
        assert_eq!(found[0].domain_count(), 2, "two domains");
        assert_eq!(found[0].accounts.len(), 3, "three accounts");
    }

    /// Searching by the subdomain must find its GROUP.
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

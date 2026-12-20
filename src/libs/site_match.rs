//! Decides whether a stored login applies to the open site.
//!
//! Pure module: takes text, returns yes or no. A mistake here hands a password to
//! a fake site, so when in doubt the answer is no.

use reqwest::Url;

use super::models::{SiteMatch, SiteUri};

/// The `origin` is the tab's, read by the extension from the browser API.
pub fn matches(saved: &SiteUri, origin: &str) -> bool {
    let (Ok(site), Ok(page)) = (Url::parse(&saved.uri), Url::parse(origin)) else {
        return false;
    };
    let secure = match page.scheme() {
        "https" => true,
        // Without encryption, only for whoever was stored that way.
        "http" => site.scheme() == "http",
        _ => false,
    };
    let (Some(wanted), Some(host)) = (site.host_str(), page.host_str()) else {
        return false;
    };
    let exact = wanted == host && site.port_or_known_default() == page.port_or_known_default();
    secure
        && match saved.matching {
            SiteMatch::Never => false,
            SiteMatch::Host => exact,
            SiteMatch::BaseDomain => match (registrable(&site), registrable(&page)) {
                (Some(left), Some(right)) => left == right,
                // IP, `localhost` and public suffix have no base domain.
                _ => exact,
            },
        }
}

/// `account.example.com.br` → `example.com.br`, by the public suffix list,
/// with the private section: `a.github.io` and `b.github.io` have different owners.
fn registrable(url: &Url) -> Option<&str> {
    let host = url.domain()?;
    host.contains('.').then(|| psl::domain_str(host))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(saved: &str, matching: SiteMatch, origin: &str) -> bool {
        let uri = saved.to_string();
        matches(&SiteUri { uri, matching }, origin)
    }

    #[test]
    fn the_base_domain_covers_subdomains_and_nothing_else() {
        let saved = "https://conta.exemplo.com.br";
        for yes in [
            "https://conta.exemplo.com.br",
            "https://exemplo.com.br",
            "https://a.b.exemplo.com.br:8443",
        ] {
            assert!(check(saved, SiteMatch::BaseDomain, yes), "{yes}");
        }
        for no in [
            "https://outro.com.br",
            "https://com.br",
            "https://exemplo.com",
            "https://exemplo.com.br.atacante.org",
            "https://falsoexemplo.com.br",
            "http://exemplo.com.br",
            "ftp://exemplo.com.br",
            "null",
            "",
        ] {
            assert!(!check(saved, SiteMatch::BaseDomain, no), "{no}");
        }
    }

    #[test]
    fn neighbours_on_a_shared_suffix_are_strangers() {
        let saved = "https://maria.github.io";
        assert!(check(saved, SiteMatch::BaseDomain, saved));
        assert!(!check(
            saved,
            SiteMatch::BaseDomain,
            "https://joao.github.io"
        ));
        assert!(!check(saved, SiteMatch::BaseDomain, "https://github.io"));
    }

    #[test]
    fn exact_hosts_compare_the_port_and_never_is_never() {
        let saved = "https://conta.exemplo.com";
        assert!(check(saved, SiteMatch::Host, "https://conta.exemplo.com"));
        for no in [
            "https://exemplo.com",
            "https://x.conta.exemplo.com",
            "https://conta.exemplo.com:8443",
        ] {
            assert!(!check(saved, SiteMatch::Host, no), "{no}");
        }
        assert!(!check(saved, SiteMatch::Never, saved));
    }

    #[test]
    fn local_addresses_need_the_same_port() {
        for saved in ["http://localhost:8080", "http://192.168.0.10:8080"] {
            assert!(check(saved, SiteMatch::BaseDomain, saved));
            let other = saved.replace("8080", "9090");
            assert!(!check(saved, SiteMatch::BaseDomain, &other), "{other}");
        }
        assert!(!check(
            "http://192.168.0.10",
            SiteMatch::BaseDomain,
            "http://192.168.0.11"
        ));
    }

    #[test]
    fn a_lookalike_in_unicode_is_another_domain() {
        let fake = Url::parse("https://exempl\u{43e}.com").expect("url");
        let origin = fake.origin().ascii_serialization();
        assert!(!check(
            "https://exemplo.com",
            SiteMatch::BaseDomain,
            &origin
        ));
    }
}

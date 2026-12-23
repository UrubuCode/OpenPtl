use super::*;

/// Fetches the official list of authentication servers published in the
/// repository.
///
/// It is queried on every login so that a change of address or `client_id`
/// reaches the devices without requiring an application update. The result is
/// merged with what the user registered: the official list adds and updates,
/// and never deletes what is local.
pub async fn fetch_official_servers() -> Result<Vec<AuthServer>> {
    let client = Client::builder()
        .timeout(AUTH_SERVERS_TIMEOUT)
        .build()
        .context("Failed to prepare the HTTP client")?;

    let response = client
        .get(AUTH_SERVERS_URL)
        .header("User-Agent", RELEASE_USER_AGENT)
        .send()
        .await
        .context("Failed to query the official server list")?;

    let status = response.status();
    if !status.is_success() {
        return Err(anyhow!("The official list answered {}", status));
    }

    let servers: Vec<AuthServer> = response
        .json()
        .await
        .context("The official server list is in an invalid format")?;

    Ok(servers.into_iter().filter_map(normalize).collect())
}

/// Discards malformed entries instead of letting the whole list fail: one
/// broken item in the repository must not prevent login.
fn normalize(mut server: AuthServer) -> Option<AuthServer> {
    server.id = server.id.trim().to_string();
    server.label = server.label.trim().to_string();
    server.address = server.address.trim().trim_end_matches('/').to_string();

    if server.id.is_empty() || server.label.is_empty() {
        return None;
    }
    // `https` only. The address receives the Drive refresh token; accepting `http`
    // handed the credential to whoever was on the path, and the server list
    // comes in part from the official repository.
    if !server.address.starts_with("https://") {
        return None;
    }

    server.client_id = server
        .client_id
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    server.from_remote = true;
    Some(server)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(id: &str, address: &str) -> AuthServer {
        AuthServer {
            id: id.to_string(),
            label: "OpenPtl".to_string(),
            address: address.to_string(),
            author: None,
            official: true,
            client_id: Some("  abc  ".to_string()),
            from_remote: false,
        }
    }

    #[test]
    fn a_valid_entry_is_marked_as_coming_from_the_official_list() {
        let normalized = normalize(server("default", "https://auth.exemplo/")).unwrap();
        assert!(normalized.from_remote);
        assert_eq!(normalized.address, "https://auth.exemplo");
        assert_eq!(normalized.client_id.as_deref(), Some("abc"));
    }

    #[test]
    fn an_entry_without_a_usable_address_is_dropped() {
        assert!(normalize(server("default", "ftp://auth")).is_none());
        // `http` also fails: the address receives the Drive refresh token, and the
        // list comes in part from the official repository.
        assert!(normalize(server("default", "http://auth.exemplo")).is_none());
        assert!(normalize(server("", "https://auth")).is_none());
    }
}

/// Fetches the published extensions catalogue.
///
/// Failing is ordinary and never fatal: the built-in entries are written
/// in the interface, so the catalogue is useful offline and this only
/// adds to it.
pub async fn fetch_extensions() -> Result<Vec<crate::libs::models::ExtensionEntry>> {
    let client = Client::builder()
        .timeout(AUTH_SERVERS_TIMEOUT)
        .build()
        .context("Failed to prepare the HTTP client")?;

    let response = client
        .get(crate::constants::EXTENSIONS_URL)
        .header("User-Agent", RELEASE_USER_AGENT)
        .send()
        .await
        .context("Failed to query the extensions list")?;

    if !response.status().is_success() {
        return Err(anyhow!(
            "The extensions list answered {}",
            response.status()
        ));
    }
    response
        .json()
        .await
        .context("The extensions list is in an invalid format")
}

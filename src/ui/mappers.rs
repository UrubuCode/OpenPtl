//! Conversions between domain models and the structures exposed to Slint.
//!
//! Isolating the translation here keeps the bridge focused on user intents and
//! guarantees that no secret of the profile leaks into display-only fields.

use slint::SharedString;

use super::{ConnectionDraft, ConnectionRow};
use crate::libs::deeplink::DeepLink;
use crate::libs::groups::GroupTree;
use crate::libs::models::{ConnectionProfile, ConnectionProtocol, SecretString};

const DEFAULT_SSH_PORT: u16 = 22;

/// `known` comes ready from outside, read ONCE per refresh of the list.
///
/// Reading the file in here would cost one disk read per connection, and the
/// list is rebuilt on every key typed in the search: with two hundred
/// connections that would be two hundred reads per character.
pub fn to_row(
    profile: &ConnectionProfile,
    groups: &GroupTree,
    known: &std::collections::BTreeMap<String, String>,
) -> ConnectionRow {
    let group = groups.group_of(&profile.id);
    ConnectionRow {
        group_id: group.into(),
        group: groups.label(group).into(),
        id: profile.id.as_str().into(),
        name: profile.name.as_str().into(),
        host: profile.host.as_str().into(),
        port: profile.port.to_string().into(),
        username: profile.username.as_str().into(),
        protocols: protocol_summary(profile).into(),
        remote_path: profile.remote_path.clone().unwrap_or_default().into(),
        has_ssh: profile.supports(ConnectionProtocol::Ssh),
        has_sftp: profile.supports(ConnectionProtocol::Sftp),
        // Local cache: the list appears before any connection, so what is
        // known from earlier openings is what draws the icon.
        platform: known.get(&profile.id).cloned().unwrap_or_default().into(),
        platform_label: known
            .get(&profile.id)
            .map(|id| crate::libs::platform::label_of(id))
            .unwrap_or_default()
            .into(),
    }
}

/// The draft carries password and key because the form needs to edit them; the
/// list row never receives those fields.
pub fn to_draft(profile: &ConnectionProfile) -> ConnectionDraft {
    ConnectionDraft {
        id: profile.id.as_str().into(),
        name: profile.name.as_str().into(),
        host: profile.host.as_str().into(),
        port: profile.port.to_string().into(),
        username: profile.username.as_str().into(),
        password: profile
            .password
            .as_ref()
            .map(|v| v.expose())
            .unwrap_or_default()
            .into(),
        private_key: profile
            .private_key
            .as_ref()
            .map(|v| v.expose())
            .unwrap_or_default()
            .into(),
        keychain_id: profile.keychain_id.clone().unwrap_or_default().into(),
        remote_path: profile.remote_path.clone().unwrap_or_default().into(),
        use_ssh: profile.supports(ConnectionProtocol::Ssh),
        use_sftp: profile.supports(ConnectionProtocol::Sftp),
        // Whoever knows the folders is `connections_flow`.
        ..Default::default()
    }
}

pub fn empty_draft() -> ConnectionDraft {
    ConnectionDraft {
        port: SharedString::from(DEFAULT_SSH_PORT.to_string()),
        use_ssh: true,
        use_sftp: true,
        ..Default::default()
    }
}

pub fn from_draft(draft: &ConnectionDraft) -> ConnectionProfile {
    let mut protocols = Vec::new();
    if draft.use_ssh {
        protocols.push(ConnectionProtocol::Ssh);
    }
    if draft.use_sftp {
        protocols.push(ConnectionProtocol::Sftp);
    }

    ConnectionProfile {
        id: draft.id.to_string(),
        name: draft.name.trim().to_string(),
        host: draft.host.trim().to_string(),
        port: draft.port.trim().parse().unwrap_or(DEFAULT_SSH_PORT),
        username: draft.username.trim().to_string(),
        password: optional(&draft.password).map(SecretString::from),
        private_key: optional(&draft.private_key).map(SecretString::from),
        keychain_id: optional(&draft.keychain_id),
        remote_path: optional(&draft.remote_path),
        protocols,
    }
}

/// The protocols of a profile, by the names the protocol table gives.
///
/// It walks the table instead of listing `if`s: with RDP and SMB, each new
/// protocol would need one more `if` here, and forgetting one would leave the
/// profile showing less than it does.
fn protocol_summary(profile: &ConnectionProfile) -> String {
    crate::libs::protocols::CATALOGUE
        .iter()
        .filter(|item| profile.supports(item.protocol.clone()))
        .map(|item| item.label)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// An empty field in the form means "no value", not a stored empty string.
fn optional(value: &SharedString) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Draft pre-filled from an external address.
///
/// The link only suggests: nothing is written to the vault and no connection
/// is opened until the user confirms. An address coming from outside must not
/// be able to make the application connect by itself to an arbitrary server.
pub fn draft_from_link(link: &DeepLink) -> ConnectionDraft {
    ConnectionDraft {
        name: link.host.as_str().into(),
        host: link.host.as_str().into(),
        port: link.port.to_string().into(),
        username: link.username.clone().unwrap_or_default().into(),
        use_ssh: link.protocol == ConnectionProtocol::Ssh,
        use_sftp: link.protocol == ConnectionProtocol::Sftp,
        ..empty_draft()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(protocol: ConnectionProtocol, username: Option<&str>) -> DeepLink {
        DeepLink {
            protocol,
            host: "host.local".to_owned(),
            port: 2200,
            username: username.map(|value| value.to_owned()),
        }
    }

    #[test]
    fn a_link_fills_the_form_without_touching_the_vault() {
        let draft = draft_from_link(&link(ConnectionProtocol::Ssh, Some("deploy")));

        assert_eq!(draft.host, "host.local");
        assert_eq!(draft.port, "2200");
        assert_eq!(draft.username, "deploy");
        assert!(
            draft.id.is_empty(),
            "the draft does not point to a saved profile"
        );
        assert!(draft.password.is_empty(), "a link never carries a secret");
    }

    #[test]
    fn the_protocol_of_the_link_is_the_one_selected() {
        let sftp = draft_from_link(&link(ConnectionProtocol::Sftp, None));
        assert!(sftp.use_sftp);
        assert!(!sftp.use_ssh);
    }
}

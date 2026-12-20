//! The rail of the connection screen, built in Rust.
//!
//! Slint cannot build a nested model in an expression, so the rail is one
//! flat list of headers and items, and Rust is who knows which sections hold
//! something other than the default: that is a comparison against the
//! domain's own `Default`, and a second copy of it written in the interface
//! would drift at the first new setting.

use slint::{ModelRc, SharedString, VecModel};

use super::connection_options_map::to_draft;
use super::mappers::empty_draft;
use super::{ConnectionDraft, ConnectionOptionsDraft, RailItem};
use crate::lang;
use crate::libs::models::ConnectionOptions;

/// The ten sections, in the order the rail shows them.
/// The sections the rail offers.
///
/// There is no `transfers`. The transfer settings — keep timestamps, what to
/// do when a file exists, upload under a temporary name, speed limit — are
/// stored but nothing acts on them yet, so a section for them would be a page
/// of switches that change nothing. It comes back with the behaviour.
#[cfg(test)]
pub const SECTIONS: [&str; 9] = [
    "general",
    "signin",
    "ssh",
    "environment",
    "tunnels",
    "sftp",
    "network",
    "route",
    "algorithms",
];

/// The section that holds a draft field, by its Slint name.
///
/// This is where an error is sent to be seen: a message about a setting the
/// person cannot see is a message they cannot act on.
pub fn section_of(field: &str) -> Option<&'static str> {
    Some(match field {
        "name" | "host" | "port" | "group-id" => "general",
        "username" | "password" | "private-key" | "keychain-id" => "signin",
        "protocol" => "general",
        "terminal-type" | "command-on-connect" | "monitor-interval-seconds" => "ssh",
        "environment" => "environment",
        "forwards" => "tunnels",
        // Every SFTP field lands on the SFTP page, the ones whose own
        // section is not built yet included: if one is ever refused, that is
        // where a person would go looking for it.
        "remote-path"
        | "sftp-start-directory"
        | "sftp-requests-in-flight"
        | "sftp-block-size-kb"
        | "sftp-reply-timeout-seconds"
        | "sftp-speed-limit-kb" => "sftp",
        "connect-timeout-seconds" | "keepalive-seconds" => "network",
        "proxy-port" | "proxy-host" | "proxy-connection-id" => "route",
        _ => return None,
    })
}

/// What the rail needs to know about the connection being edited.
pub struct RailState<'a> {
    pub draft: &'a ConnectionDraft,
    pub options: &'a ConnectionOptionsDraft,
    pub use_ssh: bool,
    pub use_sftp: bool,
}

pub fn build(state: &RailState) -> ModelRc<RailItem> {
    let modified = modified_sections(state.draft, state.options);
    let item = |id: &str, label: &str| RailItem {
        id: id.into(),
        label: label.into(),
        modified: modified.contains(&id),
        ..Default::default()
    };
    // A header's id is the protocol its switch turns, so the page can say
    // which one was flipped; the rail never selects a header.
    let header = |id: &str, label: &str, switch: Option<bool>| RailItem {
        id: id.into(),
        label: label.into(),
        is_header: true,
        has_switch: switch.is_some(),
        switch_on: switch.unwrap_or(false),
        ..Default::default()
    };

    ModelRc::new(VecModel::from(vec![
        header("", &lang::tr("CONNECTION"), None),
        item("general", &lang::tr("General")),
        item("signin", &lang::tr("Sign-in")),
        header("ssh", &lang::tr("SSH TERMINAL"), Some(state.use_ssh)),
        item("ssh", &lang::tr("Terminal")),
        item("environment", &lang::tr("Environment")),
        item("tunnels", &lang::tr("Tunnels")),
        header("sftp", &lang::tr("SFTP FILES"), Some(state.use_sftp)),
        item("sftp", &lang::tr("Browser")),
        header("", &lang::tr("ADVANCED"), None),
        item("network", &lang::tr("Network")),
        item("route", &lang::tr("Route")),
        item("algorithms", &lang::tr("Algorithms")),
    ]))
}

fn any_chosen(rows: &ModelRc<super::AlgorithmRow>) -> bool {
    use slint::Model;
    rows.iter().any(|row| row.chosen)
}

fn count<T: Clone + 'static>(rows: &ModelRc<T>) -> usize {
    use slint::Model;
    rows.row_count()
}

/// The sections that hold something other than the default.
///
/// Name, host and username are not counted for `general` and `signin`: they
/// are required, so a dot there would be on for every connection that exists
/// and would say nothing.
pub fn modified_sections(
    draft: &ConnectionDraft,
    options: &ConnectionOptionsDraft,
) -> Vec<&'static str> {
    let base = to_draft(&ConnectionOptions::default());
    let empty = empty_draft();
    let mut found = Vec::new();
    let mut mark = |id: &'static str, changed: bool| {
        if changed {
            found.push(id);
        }
    };

    mark(
        "general",
        draft.port != empty.port || !draft.group_id.is_empty(),
    );
    mark(
        "signin",
        !draft.password.is_empty()
            || !draft.private_key.is_empty()
            || !draft.keychain_id.is_empty()
            || options.use_agent != base.use_agent,
    );
    mark(
        "ssh",
        options.terminal_type != base.terminal_type
            || options.command_on_connect != base.command_on_connect
            || options.monitor != base.monitor
            || options.monitor_interval_seconds != base.monitor_interval_seconds,
    );
    mark("environment", count(&options.environment) > 0);
    mark("tunnels", count(&options.forwards) > 0);
    // The hidden-files and symlink settings have no page of their own yet,
    // and are checked anyway: one can arrive from a device that knows a
    // section this build does not, and a dot is how the person finds out.
    mark(
        "sftp",
        options.sftp_start_directory != base.sftp_start_directory
            || options.sftp_show_hidden != base.sftp_show_hidden
            || options.sftp_follow_symlinks != base.sftp_follow_symlinks
            || options.sftp_requests_in_flight != base.sftp_requests_in_flight
            || options.sftp_block_size_kb != base.sftp_block_size_kb
            || options.sftp_reply_timeout_seconds != base.sftp_reply_timeout_seconds
            || draft.remote_path != empty.remote_path,
    );
    mark(
        "network",
        options.connect_timeout_seconds != base.connect_timeout_seconds
            || options.keepalive_seconds != base.keepalive_seconds
            || options.compression != base.compression,
    );
    mark(
        "route",
        options.proxy_kind != base.proxy_kind
            || options.proxy_connection_id != base.proxy_connection_id
            || options.proxy_host != base.proxy_host
            || options.proxy_port != base.proxy_port
            || options.proxy_username != base.proxy_username
            || options.proxy_password != base.proxy_password,
    );
    mark(
        "algorithms",
        any_chosen(&options.key_exchange)
            || any_chosen(&options.ciphers)
            || any_chosen(&options.macs)
            || any_chosen(&options.host_keys),
    );
    found
}

/// The defaults a blank field falls back to, as text, taken from where the
/// library and the domain keep them. A number typed here would be a default
/// that disagrees with itself the day the real one moves.
pub struct Defaults {
    pub keepalive: SharedString,
    pub connect_timeout: SharedString,
    pub sftp_requests: SharedString,
    pub sftp_block: SharedString,
    pub sftp_timeout: SharedString,
}

pub fn defaults() -> Defaults {
    let options = ConnectionOptions::default();
    let sftp = options.sftp_config();
    Defaults {
        keepalive: crate::libs::models::KEEPALIVE_DEFAULT_SECONDS
            .to_string()
            .into(),
        connect_timeout: crate::libs::ssh::options::reach_limit(&options)
            .as_secs()
            .to_string()
            .into(),
        sftp_requests: sftp.max_concurrent_reads.to_string().into(),
        sftp_block: (sftp.max_write_packet_len / 1024).to_string().into(),
        sftp_timeout: sftp.request_timeout_secs.to_string().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_untouched_connection_marks_no_section() {
        let found = modified_sections(&empty_draft(), &to_draft(&ConnectionOptions::default()));
        assert!(found.is_empty(), "{found:?} marked on a default");
    }

    #[test]
    fn a_changed_setting_marks_its_own_section_only() {
        let mut options = to_draft(&ConnectionOptions::default());
        options.proxy_host = "gate".into();
        assert_eq!(modified_sections(&empty_draft(), &options), vec!["route"]);
    }

    #[test]
    fn every_section_has_a_name_in_the_rail() {
        use slint::Model;
        let draft = empty_draft();
        let options = to_draft(&ConnectionOptions::default());
        let rail = build(&RailState {
            draft: &draft,
            options: &options,
            use_ssh: true,
            use_sftp: true,
        });
        let ids: Vec<String> = rail.iter().map(|item| item.id.to_string()).collect();
        for section in SECTIONS {
            assert!(ids.iter().any(|id| id == section), "{section} not in rail");
        }
    }

    /// Every field `from_draft` can blame has a section, or the person is
    /// shown an error about a setting they cannot see.
    #[test]
    fn every_field_the_map_can_refuse_has_a_section() {
        let source = include_str!("connection_options_map.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        let mut seen = 0;
        for quoted in production.split('"').skip(1).step_by(2) {
            let is_field =
                quoted.contains('-') && quoted.chars().all(|c| c.is_ascii_lowercase() || c == '-');
            if !is_field {
                continue;
            }
            seen += 1;
            let section = section_of(quoted)
                .unwrap_or_else(|| panic!("{quoted} is refused but has no section"));
            assert!(SECTIONS.contains(&section), "{quoted} maps to {section}");
        }
        assert!(
            production.contains("\"forwards\""),
            "the tunnel rows are blamed as `forwards`"
        );
        assert!(section_of("forwards").is_some());
        assert!(seen >= 6, "expected the numeric fields, found {seen}");
    }
}

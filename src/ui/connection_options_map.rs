//! Translating a connection's settings between the domain and the screen.
//!
//! Every number crosses as text. A Slint `int` cannot be empty, and empty is
//! a meaning here: it is "whatever the library chooses". Writing zero into
//! the field instead would turn "I never decided" into "I decided zero", and
//! the two behave differently — zero keepalive means no keepalive at all.

use slint::{ModelRc, SharedString, VecModel};

use super::{AlgorithmRow, ConnectionOptionsDraft, EnvironmentRow, ForwardRow};
use crate::lang;
use crate::libs::models::{
    ConnectionOptions, EnvironmentVariable, Forward, ForwardKind, Proxy, ProxyKind, SftpConflict,
    SFTP_BLOCK_KB, SFTP_REPLY_SECONDS, SFTP_REQUESTS, SFTP_SPEED_LIMIT_KB,
};
use crate::libs::ssh::algorithms::{self, Category};

/// A number for the screen. Zero reads as empty, because zero is how the
/// domain spells "not set".
fn number(value: u64) -> SharedString {
    if value == 0 {
        SharedString::new()
    } else {
        value.to_string().into()
    }
}

fn rows<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn kind_id(kind: ForwardKind) -> &'static str {
    match kind {
        ForwardKind::Local => "local",
        ForwardKind::Remote => "remote",
        ForwardKind::Dynamic => "dynamic",
    }
}

fn kind_of(id: &str) -> ForwardKind {
    match id {
        "remote" => ForwardKind::Remote,
        "dynamic" => ForwardKind::Dynamic,
        _ => ForwardKind::Local,
    }
}

fn proxy_id(kind: ProxyKind) -> &'static str {
    match kind {
        ProxyKind::Direct => "direct",
        ProxyKind::Jump => "jump",
        ProxyKind::Http => "http",
        ProxyKind::Socks5 => "socks5",
    }
}

fn proxy_of(id: &str) -> ProxyKind {
    match id {
        "jump" => ProxyKind::Jump,
        "http" => ProxyKind::Http,
        "socks5" => ProxyKind::Socks5,
        _ => ProxyKind::Direct,
    }
}

/// Why a tunnel cannot be opened as written, for the row to say so.
///
/// Said on the row and not at save time: a list where one row is wrong and
/// the save button simply refuses leaves the person hunting for which row.
fn problem_with(forward: &Forward) -> SharedString {
    if forward.bind_port == 0 {
        return lang::tr("Choose a port to listen on").into();
    }
    if forward.kind != ForwardKind::Dynamic
        && (forward.target_host.is_empty() || forward.target_port == 0)
    {
        return lang::tr("Choose the destination").into();
    }
    SharedString::new()
}

/// The algorithms of one category, with the person's choice marked.
///
/// The offer comes from the library, never from a table written here: a name
/// typed by hand is a name the server refuses for a reason nobody can see.
/// An empty choice marks nothing, and the screen says that means the
/// library's own order.
fn algorithms_of(category: Category, chosen: &[String]) -> ModelRc<AlgorithmRow> {
    let offered = algorithms::available(category);
    rows(
        offered
            .into_iter()
            .map(|choice| AlgorithmRow {
                chosen: chosen.contains(&choice.id),
                label: choice.id.as_str().into(),
                id: choice.id.into(),
                weak: choice.weak,
            })
            .collect(),
    )
}

fn chosen_in(model: &ModelRc<AlgorithmRow>) -> Vec<String> {
    use slint::Model;
    model
        .iter()
        .filter(|row| row.chosen)
        .map(|row| row.id.to_string())
        .collect()
}

pub fn to_draft(options: &ConnectionOptions) -> ConnectionOptionsDraft {
    ConnectionOptionsDraft {
        use_agent: options.use_agent,

        terminal_type: options.terminal_type.as_str().into(),
        command_on_connect: options.command_on_connect.as_str().into(),
        environment: rows(
            options
                .environment
                .iter()
                .map(|variable| EnvironmentRow {
                    name: variable.name.as_str().into(),
                    value: variable.value.as_str().into(),
                })
                .collect(),
        ),

        connect_timeout_seconds: number(options.connect_timeout_seconds.into()),
        keepalive_seconds: number(options.keepalive_seconds.into()),
        compression: options.compression,

        key_exchange: algorithms_of(Category::KeyExchange, &options.key_exchange),
        ciphers: algorithms_of(Category::Cipher, &options.ciphers),
        macs: algorithms_of(Category::Mac, &options.macs),
        host_keys: algorithms_of(Category::HostKey, &options.host_keys),

        proxy_kind: proxy_id(options.proxy.kind).into(),
        proxy_connection_id: options.proxy.connection_id.as_str().into(),
        // Filled by the flow, which is the one that knows the other
        // connections by name.
        proxy_connection_label: SharedString::new(),
        proxy_host: options.proxy.host.as_str().into(),
        proxy_port: number(options.proxy.port.into()),
        proxy_username: options.proxy.username.as_str().into(),
        proxy_password: options.proxy.password.as_str().into(),

        forwards: rows(options.forwards.iter().map(forward_row).collect()),

        monitor: options.monitor,
        monitor_interval_seconds: number(options.monitor_interval_seconds.into()),

        sftp_start_directory: options.sftp_start_directory.as_str().into(),
        sftp_keep_timestamps: options.sftp_keep_timestamps,
        sftp_keep_permissions: options.sftp_keep_permissions,
        sftp_on_conflict: options.sftp_conflict().as_str().into(),
        sftp_temporary_name: options.sftp_temporary_name,
        sftp_show_hidden: options.sftp_show_hidden,
        sftp_speed_limit_kb: number(options.sftp_speed_limit_kb.into()),
        sftp_requests_in_flight: number(options.sftp_requests_in_flight.into()),
        sftp_block_size_kb: number(options.sftp_block_size_kb.into()),
        sftp_reply_timeout_seconds: number(options.sftp_reply_timeout_seconds.into()),
        sftp_fsync: options.sftp_fsync,
        sftp_follow_symlinks: options.sftp_follow_symlinks,
    }
}

fn forward_row(forward: &Forward) -> ForwardRow {
    ForwardRow {
        id: forward.id.as_str().into(),
        kind: kind_id(forward.kind).into(),
        enabled: forward.enabled,
        bind_host: forward.bind_host.as_str().into(),
        bind_port: number(forward.bind_port.into()),
        target_host: forward.target_host.as_str().into(),
        target_port: number(forward.target_port.into()),
        problem: problem_with(forward),
    }
}

/// A draft the model cannot take, and which field to blame.
///
/// Wrapping used to hide this: a port of 70000 became 4464 without a word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// The draft field, in the Slint spelling (`proxy-port`, `sftp-block-size-kb`).
    /// A tunnel row is blamed as `forwards`.
    pub field: &'static str,
    /// Already translated, ready to show next to the field.
    pub message: String,
}

fn not_a_number(field: &'static str, text: &str, largest: u64) -> Refused {
    Refused {
        field,
        message: lang::tr_args(
            "\"{}\" is not a whole number from 0 to {}",
            &[&text.trim(), &largest],
        ),
    }
}

/// A number from the screen that must fit `T`. Empty is zero ("not set");
/// anything that is not a number, or does not fit, is refused.
fn bounded<T: TryFrom<u64>>(
    field: &'static str,
    text: &SharedString,
    largest: u64,
) -> Result<T, Refused> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return T::try_from(0).map_err(|_| not_a_number(field, trimmed, largest));
    }
    trimmed
        .parse::<u64>()
        .ok()
        .and_then(|value| T::try_from(value).ok())
        .ok_or_else(|| not_a_number(field, trimmed, largest))
}

fn seconds(field: &'static str, text: &SharedString) -> Result<u32, Refused> {
    bounded(field, text, u64::from(u32::MAX))
}

fn port(field: &'static str, text: &SharedString) -> Result<u16, Refused> {
    bounded(field, text, u64::from(u16::MAX))
}

/// A number with a working range. Zero stays zero ("the library decides");
/// anything else outside the range is refused rather than silently clamped,
/// because a field that stores other than what it shows is a field that lies.
fn within(
    field: &'static str,
    text: &SharedString,
    (low, high): (u32, u32),
) -> Result<u32, Refused> {
    let value = seconds(field, text)?;
    if value == 0 || (low..=high).contains(&value) {
        return Ok(value);
    }
    Err(Refused {
        field,
        message: lang::tr_args(
            "Use a value from {} to {}, or leave it empty",
            &[&low, &high],
        ),
    })
}

/// The model out of the draft, or the first field that cannot be taken.
pub fn from_draft(id: &str, draft: &ConnectionOptionsDraft) -> Result<ConnectionOptions, Refused> {
    use slint::Model;

    let mut forwards = Vec::new();
    for row in draft.forwards.iter() {
        forwards.push(Forward {
            id: row.id.to_string(),
            kind: kind_of(&row.kind),
            enabled: row.enabled,
            bind_host: row.bind_host.trim().to_string(),
            bind_port: port("forwards", &row.bind_port)?,
            target_host: row.target_host.trim().to_string(),
            target_port: port("forwards", &row.target_port)?,
        });
    }

    Ok(ConnectionOptions {
        id: id.to_string(),
        use_agent: draft.use_agent,

        terminal_type: draft.terminal_type.trim().to_string(),
        command_on_connect: draft.command_on_connect.trim().to_string(),
        environment: draft
            .environment
            .iter()
            .filter(|row| !row.name.trim().is_empty())
            .map(|row| EnvironmentVariable {
                name: row.name.trim().to_string(),
                value: row.value.to_string(),
            })
            .collect(),

        connect_timeout_seconds: seconds(
            "connect-timeout-seconds",
            &draft.connect_timeout_seconds,
        )?,
        keepalive_seconds: seconds("keepalive-seconds", &draft.keepalive_seconds)?,
        compression: draft.compression,

        key_exchange: chosen_in(&draft.key_exchange),
        ciphers: chosen_in(&draft.ciphers),
        macs: chosen_in(&draft.macs),
        host_keys: chosen_in(&draft.host_keys),

        proxy: Proxy {
            kind: proxy_of(&draft.proxy_kind),
            connection_id: draft.proxy_connection_id.to_string(),
            host: draft.proxy_host.trim().to_string(),
            port: port("proxy-port", &draft.proxy_port)?,
            username: draft.proxy_username.trim().to_string(),
            password: draft.proxy_password.to_string(),
        },

        forwards,

        monitor: draft.monitor,
        monitor_interval_seconds: seconds(
            "monitor-interval-seconds",
            &draft.monitor_interval_seconds,
        )?,

        sftp_start_directory: draft.sftp_start_directory.trim().to_string(),
        sftp_keep_timestamps: draft.sftp_keep_timestamps,
        sftp_keep_permissions: draft.sftp_keep_permissions,
        sftp_on_conflict: SftpConflict::from_stored(&draft.sftp_on_conflict)
            .as_str()
            .to_string(),
        sftp_temporary_name: draft.sftp_temporary_name,
        sftp_show_hidden: draft.sftp_show_hidden,
        sftp_speed_limit_kb: within(
            "sftp-speed-limit-kb",
            &draft.sftp_speed_limit_kb,
            SFTP_SPEED_LIMIT_KB,
        )?,
        sftp_requests_in_flight: within(
            "sftp-requests-in-flight",
            &draft.sftp_requests_in_flight,
            SFTP_REQUESTS,
        )?,
        sftp_block_size_kb: within(
            "sftp-block-size-kb",
            &draft.sftp_block_size_kb,
            SFTP_BLOCK_KB,
        )?,
        sftp_reply_timeout_seconds: within(
            "sftp-reply-timeout-seconds",
            &draft.sftp_reply_timeout_seconds,
            SFTP_REPLY_SECONDS,
        )?,
        sftp_fsync: draft.sftp_fsync,
        sftp_follow_symlinks: draft.sftp_follow_symlinks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> SharedString {
        value.into()
    }

    /// Zero is how the domain spells "not set", and the field has to be
    /// empty for that. Showing "0" would say the person chose zero.
    #[test]
    fn a_setting_nobody_chose_crosses_as_an_empty_field() {
        let draft = to_draft(&ConnectionOptions::default());
        assert_eq!(draft.keepalive_seconds, "");
        assert_eq!(draft.sftp_block_size_kb, "");
        assert_eq!(draft.proxy_kind, "direct");
        assert_eq!(draft.sftp_on_conflict, "ask");
        assert!(draft.sftp_temporary_name);
    }

    #[test]
    fn a_number_survives_the_round_trip() {
        let options = ConnectionOptions {
            id: "abc".into(),
            keepalive_seconds: 30,
            sftp_block_size_kb: 64,
            sftp_on_conflict: "rename".into(),
            sftp_keep_timestamps: false,
            ..ConnectionOptions::default()
        };
        let back = from_draft("abc", &to_draft(&options)).unwrap();
        assert_eq!(back, options);
    }

    /// An untouched draft must come back equal to the defaults, or saving
    /// would store a record of nothing.
    #[test]
    fn an_untouched_draft_is_the_default() {
        let back = from_draft("abc", &to_draft(&ConnectionOptions::default())).unwrap();
        assert_eq!(
            back,
            ConnectionOptions {
                id: "abc".into(),
                ..ConnectionOptions::default()
            }
        );
    }

    #[test]
    fn empty_is_not_set_and_garbage_is_refused() {
        assert_eq!(seconds("f", &text("")).unwrap(), 0);
        assert_eq!(seconds("f", &text("  ")).unwrap(), 0);
        assert_eq!(seconds("f", &text(" 12 ")).unwrap(), 12);
        assert!(seconds("f", &text("12x")).is_err());
        assert!(seconds("f", &text("-1")).is_err());
    }

    /// 70000 used to wrap to 4464 without a word.
    #[test]
    fn a_port_out_of_range_is_refused_not_wrapped() {
        assert_eq!(port("p", &text("65535")).unwrap(), 65535);
        let refused = port("proxy-port", &text("70000")).unwrap_err();
        assert_eq!(refused.field, "proxy-port");
        let mut draft = to_draft(&ConnectionOptions::default());
        draft.proxy_port = text("70000");
        assert_eq!(from_draft("abc", &draft).unwrap_err().field, "proxy-port");
    }

    #[test]
    fn an_sftp_number_outside_its_range_is_refused() {
        let mut draft = to_draft(&ConnectionOptions::default());
        draft.sftp_requests_in_flight = text("500");
        assert_eq!(
            from_draft("abc", &draft).unwrap_err().field,
            "sftp-requests-in-flight"
        );
        draft.sftp_requests_in_flight = text("8");
        draft.sftp_reply_timeout_seconds = text("1");
        assert_eq!(
            from_draft("abc", &draft).unwrap_err().field,
            "sftp-reply-timeout-seconds"
        );
        draft.sftp_reply_timeout_seconds = text("");
        assert!(from_draft("abc", &draft).is_ok());
    }

    /// A conflict policy the screen sends that this build does not know is
    /// stored as `ask`, never as the unknown word.
    #[test]
    fn an_unknown_conflict_policy_is_stored_as_ask() {
        let mut draft = to_draft(&ConnectionOptions::default());
        draft.sftp_on_conflict = text("from-the-future");
        assert_eq!(from_draft("abc", &draft).unwrap().sftp_on_conflict, "ask");
    }

    /// An empty name is a row somebody started and abandoned; sending it
    /// would ask the server for a variable with no name.
    #[test]
    fn an_unnamed_variable_is_dropped() {
        let options = ConnectionOptions {
            environment: vec![
                EnvironmentVariable {
                    name: "LANG".into(),
                    value: "pt_BR.UTF-8".into(),
                },
                EnvironmentVariable {
                    name: "  ".into(),
                    value: "orphan".into(),
                },
            ],
            ..ConnectionOptions::default()
        };
        let back = from_draft("abc", &to_draft(&options)).unwrap();
        assert_eq!(back.environment.len(), 1);
        assert_eq!(back.environment[0].name, "LANG");
    }

    #[test]
    fn a_tunnel_says_what_is_missing() {
        let bare = Forward {
            kind: ForwardKind::Local,
            ..Forward::default()
        };
        assert!(!problem_with(&bare).is_empty());

        let listening = Forward {
            kind: ForwardKind::Local,
            bind_port: 8080,
            ..Forward::default()
        };
        assert!(!problem_with(&listening).is_empty());

        let whole = Forward {
            kind: ForwardKind::Local,
            bind_port: 8080,
            target_host: "10.0.0.1".into(),
            target_port: 80,
            ..Forward::default()
        };
        assert!(problem_with(&whole).is_empty());
    }

    /// A SOCKS proxy has no fixed destination, so it is complete with a port.
    #[test]
    fn a_dynamic_tunnel_is_complete_with_a_port_alone() {
        let dynamic = Forward {
            kind: ForwardKind::Dynamic,
            bind_port: 1080,
            ..Forward::default()
        };
        assert!(problem_with(&dynamic).is_empty());
    }
}

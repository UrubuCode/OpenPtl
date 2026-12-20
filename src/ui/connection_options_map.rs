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
    ConnectionOptions, EnvironmentVariable, Forward, ForwardKind, Proxy, ProxyKind,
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

/// A number from the screen. Anything that is not a number reads as not set,
/// which is what a half-typed field holds while someone is typing in it.
fn parse(value: &SharedString) -> u64 {
    value.trim().parse().unwrap_or(0)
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
        return lang::tr("Choose where it comes out").into();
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
        keyboard_interactive: options.keyboard_interactive,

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
        keepalive_max: number(options.keepalive_max.into()),
        inactivity_timeout_seconds: number(options.inactivity_timeout_seconds.into()),
        tcp_nodelay: options.tcp_nodelay,
        compression: options.compression,
        window_size: number(options.window_size.into()),
        maximum_packet_size: number(options.maximum_packet_size.into()),
        rekey_bytes: number(options.rekey_bytes),
        rekey_seconds: number(options.rekey_seconds.into()),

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

pub fn from_draft(id: &str, draft: &ConnectionOptionsDraft) -> ConnectionOptions {
    use slint::Model;

    ConnectionOptions {
        id: id.to_string(),
        use_agent: draft.use_agent,
        keyboard_interactive: draft.keyboard_interactive,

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

        connect_timeout_seconds: parse(&draft.connect_timeout_seconds) as u32,
        keepalive_seconds: parse(&draft.keepalive_seconds) as u32,
        keepalive_max: parse(&draft.keepalive_max) as u32,
        inactivity_timeout_seconds: parse(&draft.inactivity_timeout_seconds) as u32,
        tcp_nodelay: draft.tcp_nodelay,
        compression: draft.compression,
        window_size: parse(&draft.window_size) as u32,
        maximum_packet_size: parse(&draft.maximum_packet_size) as u32,
        rekey_bytes: parse(&draft.rekey_bytes),
        rekey_seconds: parse(&draft.rekey_seconds) as u32,

        key_exchange: chosen_in(&draft.key_exchange),
        ciphers: chosen_in(&draft.ciphers),
        macs: chosen_in(&draft.macs),
        host_keys: chosen_in(&draft.host_keys),

        proxy: Proxy {
            kind: proxy_of(&draft.proxy_kind),
            connection_id: draft.proxy_connection_id.to_string(),
            host: draft.proxy_host.trim().to_string(),
            port: parse(&draft.proxy_port) as u16,
            username: draft.proxy_username.trim().to_string(),
            password: draft.proxy_password.to_string(),
        },

        forwards: draft
            .forwards
            .iter()
            .map(|row| Forward {
                id: row.id.to_string(),
                kind: kind_of(&row.kind),
                enabled: row.enabled,
                bind_host: row.bind_host.trim().to_string(),
                bind_port: parse(&row.bind_port) as u16,
                target_host: row.target_host.trim().to_string(),
                target_port: parse(&row.target_port) as u16,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Zero is how the domain spells "not set", and the field has to be
    /// empty for that. Showing "0" would say the person chose zero, and a
    /// keepalive of zero is a real and different setting.
    #[test]
    fn a_setting_nobody_chose_crosses_as_an_empty_field() {
        let draft = to_draft(&ConnectionOptions::default());
        assert_eq!(draft.keepalive_seconds, "");
        assert_eq!(draft.window_size, "");
        assert_eq!(draft.proxy_kind, "direct");
    }

    #[test]
    fn a_number_survives_the_round_trip() {
        let options = ConnectionOptions {
            id: "abc".into(),
            keepalive_seconds: 30,
            rekey_bytes: 1_073_741_824,
            ..ConnectionOptions::default()
        };
        let back = from_draft("abc", &to_draft(&options));
        assert_eq!(back.keepalive_seconds, 30);
        assert_eq!(back.rekey_bytes, 1_073_741_824);
    }

    /// Someone is always halfway through typing. A field holding "1" and a
    /// field holding "1x" must both be survivable, never a panic.
    #[test]
    fn a_half_typed_number_reads_as_not_set() {
        assert_eq!(parse(&"".into()), 0);
        assert_eq!(parse(&"  ".into()), 0);
        assert_eq!(parse(&"12x".into()), 0);
        assert_eq!(parse(&" 12 ".into()), 12);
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
        let back = from_draft("abc", &to_draft(&options));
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

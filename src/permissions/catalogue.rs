//! The scopes themselves.
//!
//! # Only a leaf is ever granted
//!
//! `connections.sftp` is a heading on the consent screen, never an id. If a
//! parent could be held, adding a leaf under it later would hand that leaf
//! to everyone who had agreed to the parent — a permission nobody was asked
//! for, arriving in an update.
//!
//! # A scope enters this table with its first route
//!
//! Not before. A scope the person can grant and no route consults is a
//! sentence on the consent screen that does nothing, which is worse than a
//! missing feature: it buys agreement for a reach that is not real yet, and
//! the day the route appears the grant is already there.
//!
//! The names reserved for the rest of the product live in
//! `docs/plans/2026-12-23-escopos-anexo.md` and are added here as their
//! routes land.

use super::{Group, Per, Scope};

const fn scope(
    id: &'static str,
    group: Group,
    per: Per,
    label: &'static str,
    caution: &'static str,
) -> Scope {
    Scope {
        id,
        group,
        per,
        label,
        caution,
    }
}

// Vaults.
pub const VAULTS_LIST: &str = "vaults.list";

// Connections, as profiles.
pub const CONNECTIONS_LIST: &str = "connections.list";
pub const CONNECTIONS_READ: &str = "connections.read";
pub const CONNECTIONS_WRITE: &str = "connections.write";
pub const CONNECTIONS_IMPORT: &str = "connections.import";

// What may be done over a connection.
pub const SSH_EXEC: &str = "connections.ssh.exec";
pub const SFTP_LIST: &str = "connections.sftp.list";
pub const SFTP_READ: &str = "connections.sftp.read";
pub const SFTP_WRITE: &str = "connections.sftp.write";
pub const SFTP_CHMOD: &str = "connections.sftp.chmod";

// Site logins.
pub const WEBSITES_LIST: &str = "websites.list";
pub const WEBSITES_FILL: &str = "websites.fill";
pub const WEBSITES_REVEAL: &str = "websites.reveal";
pub const WEBSITES_WRITE: &str = "websites.write";

// Passkeys.
pub const PASSKEYS_LIST: &str = "passkeys.list";
pub const PASSKEYS_USE: &str = "passkeys.use";

pub const CATALOGUE: &[Scope] = &[
    scope(
        VAULTS_LIST,
        Group::Vaults,
        Per::Nothing,
        "See which vaults exist, by name",
        // The list is not harmless just because it decrypts nothing: the
        // labels are usually a client, an employer, a side project.
        "A vault's name often says who it is for.",
    ),
    scope(
        CONNECTIONS_LIST,
        Group::Connections,
        Per::Nothing,
        "See which connections you released to it",
        "Only the name and the protocols. Never the address.",
    ),
    scope(
        CONNECTIONS_READ,
        Group::Connections,
        Per::Nothing,
        "See every connection: name, address, port and username",
        "Never a password or a key.",
    ),
    scope(
        CONNECTIONS_WRITE,
        Group::Connections,
        Per::Nothing,
        "Create, move, rename and delete connections",
        "Every change is shown to you as an exact list before it happens.",
    ),
    scope(
        CONNECTIONS_IMPORT,
        Group::Connections,
        Per::Nothing,
        "Import connections from another program installed here",
        // The source file is writable by any program of this user, so an
        // import is content from outside arriving with host keys in it.
        "What is imported can carry host keys, which you are asked about one by one.",
    ),
    scope(
        SSH_EXEC,
        Group::Ssh,
        Per::Connection,
        "Run commands on the connections you release",
        "Reaches everything the server account can do. Only on the connections you release, one by one.",
    ),
    scope(
        SFTP_LIST,
        Group::Sftp,
        Per::Connection,
        "See the names of files and folders",
        "Names, sizes and dates. Not the contents.",
    ),
    scope(
        SFTP_READ,
        Group::Sftp,
        Per::Connection,
        "Download files",
        "Reaches every file the server account can read, including keys and settings kept there.",
    ),
    scope(
        SFTP_WRITE,
        Group::Sftp,
        Per::Connection,
        "Upload, rename and delete files",
        // The honest wording. On an ordinary account a written file is a
        // command that runs later: authorized_keys, a shell profile, a cron.
        "On a server that also runs commands, this reaches as much as running them.",
    ),
    scope(
        SFTP_CHMOD,
        Group::Sftp,
        Per::Connection,
        "Change the permissions of a file",
        // Its own switch because on an SFTP-only account, where no command
        // runs, this is the way data becomes a program.
        "This is what can make an uploaded file executable.",
    ),
    scope(
        WEBSITES_LIST,
        Group::Websites,
        Per::Nothing,
        "See your logins: name, username and address",
        "",
    ),
    scope(
        WEBSITES_FILL,
        Group::Websites,
        Per::Nothing,
        "Fill in passwords and verification codes",
        // The origin check compares an origin the CLIENT sends against the
        // addresses of the login asked for, and the listing already hands
        // out those addresses. It stops the page, not the application.
        "In practice this reaches the password of every login in the vault.",
    ),
    scope(
        WEBSITES_REVEAL,
        Group::Websites,
        Per::Nothing,
        "Show you a password in full",
        "Asked in the window every time, however many permissions it holds.",
    ),
    scope(
        WEBSITES_WRITE,
        Group::Websites,
        Per::Nothing,
        "Create, change and delete logins",
        "What is deleted goes to the bin and is gone for good in 30 days.",
    ),
    scope(
        PASSKEYS_LIST,
        Group::Passkeys,
        Per::Nothing,
        "See which passkeys exist",
        "",
    ),
    scope(
        PASSKEYS_USE,
        Group::Passkeys,
        Per::Nothing,
        "Create and use passkeys",
        // Conditional on purpose: the master password is asked when the
        // site requires the person to be verified, and not otherwise. The
        // previous wording promised it always, which was not true.
        "When a site requires verifying you, your master password is asked in the window.",
    ),
];

/// Who covers whom. The holder is first.
///
/// One rule, and the reason is the shape of the alternative: an application
/// that may run commands can already `cat` a file in both directions, so
/// withholding the typed file routes would not take a single byte away from
/// it — it would only push it to do the same thing through a command, where
/// the person reads a shell line instead of seeing a named transfer.
///
/// `sftp.write` does NOT cover `sftp.read`. Writing a file and reading one
/// are two different reaches, and a deploy tool has no business reading the
/// server's keys because it may upload.
pub const COVERS: &[(&str, &str)] = &[
    (SSH_EXEC, SFTP_LIST),
    (SSH_EXEC, SFTP_READ),
    (SSH_EXEC, SFTP_WRITE),
    (SSH_EXEC, SFTP_CHMOD),
];

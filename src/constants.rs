//! Domain constants shared between the vault, the protocols and the presentation layer.

/// Service used as the namespace in the operating system's keychain.
pub const APP_KEYRING_SERVICE: &str = "com.urubucode.openptl";

/// Root folder of the local encrypted storage.
pub const STORAGE_DIR_NAME: &str = "OpenPtl";
/// Folder that groups the vaults. Each vault has its own directory inside
/// it, holding the complete set of encrypted files.
pub const VAULTS_DIR_NAME: &str = "vaults";
/// Index of the existing vaults and of which one is selected. It is not
/// encrypted: it holds only a label and a date, never content — the same level
/// of exposure as `openptl.bin`, which already carries the salt and verifier in
/// the clear.
pub const VAULTS_REGISTRY_FILE_NAME: &str = "vaults.bin";
/// Label of the vault created when migrating a single-vault installation.
pub const DEFAULT_VAULT_LABEL: &str = "Pessoal";
/// Leftovers from earlier installations, deleted on open. No current version
/// reads either of the two.
pub const LEGACY_VAULT_FILE_NAME: &str = "vault.enc.json";
pub const LEGACY_PROFILE_DIR_NAME: &str = "default";
/// Label limit, so the index does not become a dumping ground for text.
pub const VAULT_LABEL_MAX_LEN: usize = 60;
/// The vault's main metadata file.
pub const OPENPTL_FILE_NAME: &str = "openptl.bin";
/// File holding the encrypted profiles payload.
pub const PROFILE_FILE_NAME: &str = "profile.bin";
/// Encrypted index of the existing host and keychain ids.
pub const MANIFEST_FILE_NAME: &str = "manifest.bin";
/// Encrypted known_hosts store, in its own file.
pub const KNOWN_HOSTS_FILE_NAME: &str = "known_hosts.bin";
/// The user's notes, in their own file for the same reason as known_hosts.
pub const NOTES_FILE_NAME: &str = "notes.bin";
/// Site logins, in their own file for the same reason.
pub const SITE_LOGINS_FILE_NAME: &str = "site_logins.bin";
/// Connection folders.
pub const GROUPS_FILE_NAME: &str = "groups.bin";

/// Everything about a connection that is not its address. Its own file
/// because `ConnectionProfile` is positional: a field added there would
/// invalidate every vault that exists.
pub const CONNECTION_OPTIONS_FILE_NAME: &str = "connection_options.bin";
/// Site passkeys.
pub const PASSKEYS_FILE_NAME: &str = "passkeys.bin";
/// Previous passwords and the trash of site logins. Local to this device.
pub const SITE_ARCHIVE_FILE_NAME: &str = "site_archive.bin";
/// What the AI may use. Local to this device.
pub const AGENT_ACCESS_FILE_NAME: &str = "agent_access.bin";
/// Applications authorized on this device. Encrypted JSON, not bincode:
/// the list of scopes is going to grow.
pub const APPS_FILE_NAME: &str = "apps.bin";
/// Saved workspaces: layout, slots and SFTP folders. Local to this device for
/// now. Encrypted JSON inside, so a field added later does not break old files.
pub const WORKSPACE_SAVES_FILE_NAME: &str = "workspaces.bin";
pub const AGENT_MANAGE_FILE_NAME: &str = "agent_manage.bin";
/// Authorized browser extensions. Local to this device.
pub const BROWSER_PAIRINGS_FILE_NAME: &str = "browser_pairings.bin";
/// Key that identifies this application to the extensions.
pub const KEYRING_BROWSER_IDENTITY: &str = "browser-identity";
/// Digests of the keys already paired, so they can be recognized while the vault is locked.
pub const KEYRING_BROWSER_KNOWN: &str = "browser-known";
/// Synchronization destination of the vault (Drive or GitHub). Local to this
/// device: it does not enter the mutation log.
pub const SYNC_TARGET_FILE_NAME: &str = "sync_target.bin";
/// The vault's automatic synchronization preference.
pub const AUTO_SYNC_FILE_NAME: &str = "auto_sync.bin";

/// Appearance preferences, outside the vault: they apply before it opens.
pub const PREFERENCES_FILE_NAME: &str = "preferences.json";

/// Platform discovered for each connection. Derived cache, outside the vault.
pub const PLATFORMS_FILE_NAME: &str = "platforms.json";
/// State of the mutation log: logical clock, upload queue and CRDT map.
/// It never goes to Drive: it is the device's local journal.
pub const MUTATIONS_FILE_NAME: &str = "mutations.bin";

/// Wrapper of the master key, opened by a Ledger's signature. Optional and
/// local only: it never goes to Drive.
pub const LEDGER_FILE_NAME: &str = "ledger.bin";

/// Extension expected on encrypted payload files.
pub const STORAGE_FILE_EXTENSION: &str = "bin";

/// Version of the vault's header and files.
///
/// Reset to 1 with the wrapped-key format: the previous one derived the
/// cipher key straight from the password, had no AAD and no domain
/// separation, and no vault in that format needs to be read — the project was
/// not in use.
pub const CURRENT_STORAGE_VERSION: u32 = 1;
/// Version of the encrypted payload's schema.
pub const CURRENT_PAYLOAD_VERSION: u32 = 1;
/// Version of the mutation batch format exchanged between devices.
///
/// 2: `site_login` exists. 3: `passkey` exists. 4: `group` and `placement`
/// exist. 5: the group has `color` and `icon`. Only a batch that carries the
/// new domain uses the new version, so an out-of-date device keeps syncing
/// until someone stores one.
///
/// Version 5 was needed, not a precaution: the diff emits `Set field = null`
/// for every field the journal has and the local model does not
/// (`libs/mutations/diff.rs`). Without raising the version, a device still on
/// 4 would silently erase the color and icon this one just wrote, every time
/// it touched the group. Stopping synchronization and saying
/// `sync_requires_update` is loud; undoing someone's choice without telling
/// them is worse.
/// 6: a connection carries settings of its own, in `connection_options.bin`.
/// Asked of the other devices only once somebody opens the advanced screen
/// and changes something, so a vault nobody configured keeps syncing with a
/// device that has not updated.
pub const MUTATION_SCHEMA_VERSION: u32 = 6;

/// The version of a batch carrying a folder and no connection settings.
pub const MUTATION_GROUP_SCHEMA_VERSION: u32 = 5;
/// The version of a batch with a passkey and no folders.
pub const MUTATION_PASSKEY_SCHEMA_VERSION: u32 = 3;
/// The version of a batch with a site login and no passkey.
pub const MUTATION_LOGIN_SCHEMA_VERSION: u32 = 2;
/// The version of a batch with no new domain.
pub const MUTATION_BASE_SCHEMA_VERSION: u32 = 1;

/// Auxiliary keychain keys used by synchronization.
pub const KEYRING_REFRESH_TOKEN: &str = "google-drive-refresh-token";
pub const KEYRING_USER_EMAIL: &str = "google-user-email";
pub const KEYRING_USER_NAME: &str = "google-user-name";
pub const KEYRING_USER_PICTURE: &str = "google-user-picture";

/// Google Drive identifiers used by the remote storage.
pub const DRIVE_FOLDER_MIME_TYPE: &str = "application/vnd.google-apps.folder";
pub const DRIVE_ROOT_FOLDER_NAME: &str = "OpenPtl";
pub const DRIVE_TOP_PARENT_ID: &str = "root";

/// Prefix of the remote header, versioned by UUIDv7.
///
/// Versioned because Drive has no compare-and-swap: changing the master
/// password publishes a NEW header instead of rewriting the old one. With a
/// fixed name, `ensure_remote_header` saw that one already existed and never
/// updated it, so a new device needed the OLD password forever.
pub const REMOTE_HEADER_PREFIX: &str = "header-";
/// Prefix of the remote snapshots. It is the only name metadata we expose to
/// Drive: without it, finding the snapshot would require downloading the
/// whole folder.
pub const REMOTE_SNAPSHOT_PREFIX: &str = "snapshot-";
/// Number of remote batches that triggers compaction into a new snapshot.
pub const REMOTE_COMPACTION_THRESHOLD: usize = 200;

/// Maximum wait for the browser to come back during login.
pub const AUTH_CALLBACK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

/// Official list of authentication servers. It is fetched on every login and
/// merged with the servers the user registered locally.
pub const AUTH_SERVERS_URL: &str =
    "https://raw.githubusercontent.com/UrubuCode/OpenPtl/refs/heads/main/auth-servers.json";
/// Maximum time to fetch the official list. Failing here does not prevent
/// login: the application carries on with the servers it already knows.
pub const AUTH_SERVERS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Version manifests published with each release.
pub const RELEASE_MANIFEST_STABLE_URL: &str =
    "https://github.com/UrubuCode/OpenPtl/releases/latest/download/latest.json";
pub const RELEASE_MANIFEST_CANARY_URL: &str =
    "https://github.com/UrubuCode/OpenPtl/releases/download/canary-latest/latest.json";

/// Minisign public key of the releases. It is the same one the Tauri
/// installer used: artifacts already published remain valid.
pub const RELEASE_PUBLIC_KEY: &str =
    "untrusted comment: minisign public key: 6E304272803B7E81\nRWSBfjuAckIwbu3kj/A7fXPqRAm0U4Vdh6hB//vYmtuMTglvEJrhxqZx\n";

/// Identification sent when querying the releases.
pub const RELEASE_USER_AGENT: &str = "OpenPtl-Updater";

/// Suggested name for the private repository that holds the vaults on GitHub.
/// When the application's installation grants access to more than one
/// repository and none was chosen, this is the one looked for.
pub const GITHUB_DEFAULT_REPOSITORY_NAME: &str = "openptl-vault";
/// Version of the GitHub REST API requested on every request.
pub const GITHUB_API_VERSION: &str = "2022-11-28";
/// Identification sent to GitHub, which refuses requests without it.
pub const GITHUB_USER_AGENT: &str = "OpenPtl";
/// Message of every commit generated by synchronization. Fixed on purpose: the
/// repository history must not tell what changed or on which device.
pub const GITHUB_COMMIT_MESSAGE: &str = "sync";
/// Largest object accepted for upload. The contents API receives the file in
/// base64 inside a JSON body; above this the upload is refused here, with a
/// clear error.
pub const GITHUB_MAX_OBJECT_BYTES: usize = 50 * 1024 * 1024;
/// Attempts at a GitHub call before giving up, counting waits for rate limits
/// and write contention on the same branch.
pub const GITHUB_REQUEST_ATTEMPTS: u32 = 4;
/// Maximum wait for a rate limit. Above this the round fails with the reason,
/// instead of looking stuck.
pub const GITHUB_RATE_LIMIT_MAX_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// `client_id` of the "OpenPtl" GitHub App. It is public: the device flow does
/// not use a `client_secret`. Registered at github.com/settings/apps; if empty,
/// login through GitHub is refused.
pub const GITHUB_APP_CLIENT_ID: &str = "Iv23li2umd9mFpLj33Ai";
/// Page where the user installs the application on the vault's repository, in
/// the form `https://github.com/apps/<slug>/installations/new`.
pub const GITHUB_APP_INSTALL_URL: &str = "https://github.com/apps/openptl/installations/new";
/// Endpoints of the device flow. They live on github.com, not on the API.
pub const GITHUB_DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
pub const GITHUB_TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
/// Only addresses under this prefix are opened in the browser during login.
pub const GITHUB_VERIFICATION_PREFIX: &str = "https://github.com/";
/// GitHub refresh token in the keychain. Its own key: Drive's is still
/// `KEYRING_REFRESH_TOKEN`, and one session does not erase the other.
pub const KEYRING_GITHUB_REFRESH_TOKEN: &str = "github-refresh-token";
pub const KEYRING_GITHUB_USER_LOGIN: &str = "github-user-login";
/// Interval between polls when GitHub does not give one.
pub const GITHUB_DEVICE_DEFAULT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);
/// How much the interval grows on each `slow_down`, as RFC 8628 requires.
pub const GITHUB_DEVICE_SLOW_DOWN_STEP: std::time::Duration = std::time::Duration::from_secs(5);
/// Validity of the code when GitHub does not give one.
pub const GITHUB_DEVICE_DEFAULT_EXPIRY: std::time::Duration = std::time::Duration::from_secs(900);
/// Consecutive network failures tolerated while waiting for confirmation.
pub const GITHUB_DEVICE_MAX_NETWORK_FAILURES: u32 = 3;
/// Margin before expiry at which the access token is already renewed.
pub const GITHUB_TOKEN_REFRESH_MARGIN: std::time::Duration = std::time::Duration::from_secs(300);
/// Maximum time of each login request.
pub const GITHUB_AUTH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// The catalogue of known extensions, published in the repository.
///
/// Same shape and the same reason as `AUTH_SERVERS_URL`: a client that
/// changes how it is registered reaches the devices without an update of
/// OpenPtl. What is built in does not come from here -- only the third
/// parties, and for those the catalogue carries links and never
/// instructions, because whoever explains how to install Cursor is
/// Cursor.
pub const EXTENSIONS_URL: &str =
    "https://raw.githubusercontent.com/UrubuCode/OpenPtl/refs/heads/main/extensions.json";

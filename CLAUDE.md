# CLAUDE.md — OpenPtl

## Overview

OpenPtl is a native cross-platform application for managing SSH and SFTP connections. The backend is **stable Rust**, the interface is declarative **Slint**, and async work runs on Tokio. There is no WebView, Node, npm or bundler: the binary draws its own interface.

## Current state: rebuild in progress

The SSH/SFTP transport, the terminal emulator and the file editor **have been removed** so they can be rewritten properly. This is deliberate, not breakage.

Every Slint page is still in place and still renders. Pages whose backend is gone render empty — connections can be created and listed but not opened, the file browser lists nothing, the workspace creates no blocks, and the log page is empty because only the transport ever wrote to the journal.

What still works end to end: vault unlock, connection records, notes, keychain, settings, known hosts, Drive sync and the updater.

Do not "fix" an empty page by deleting it. Do not reintroduce `russh`, `alacritty_terminal` or `cosmic-text` without being asked.

## Project layout

```text
build.rs                      # Compiles ui/main.slint into Rust
ui/
  main.slint                  # AppWindow: composition only — no properties, no callbacks
  theme/{tokens,typography,palette}.slint
  models/                     # Structs shared with Rust, plus Section, LogRow, ServerRow
  state/                      # Domain globals (*Store) — the UI state layer
  components/                 # Primitives: UiTextInput, UiTextArea, UiButton, UiField, UiToggle
  patterns/                   # Modal, ListPanel, PageHeader, MasterPasswordForm
  layout/{sidebar,titlebar,app-shell,overlays}.slint
  pages/                      # One screen per file
src/
  main.rs                     # Binary entry point
  constants.rs                # Domain limits, file names and URLs
  backend/                    # The UI's single facade onto the domain
    mod.rs                    # Vault, connections, settings, keychain, notes, known hosts
    vaults.rs                 # Vault index and lifecycle of the open one
    sync.rs                   # Drive synchronization
    update.rs                 # Update check and download
  libs/
    models/                   # Serialized models, by domain
    mutations/                # Mutation log: HLC, operations, CRDT state
    vault/                    # Encrypted persistence and lifecycle
    sync/                     # OAuth, Drive, remote layout, official servers
    known_hosts.rs            # OpenSSH known_hosts format: read and revoke
    journal.rs                # In-memory run log (no writer while the transport is gone)
    deeplink.rs               # Addresses that open the application
    updater.rs                # Manifest and minisign verification
    secret_store.rs           # System keychain
  ui/
    bridge.rs                 # Wires the Slint globals
    mappers.rs                # Domain <-> Slint translation
    *_flow.rs                 # One flow per interface area; each owns one Store
server/                       # Cloudflare worker: Google OAuth broker
```

## Essential commands

```bash
cargo run
cargo build --release
cargo test
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
```

## Code conventions

Every Rust file stays under **500 lines** and every `.slint` file under **250**. Keep types, persistence, transport, application and presentation in separate modules. Prefer small functions, explicit names, errors with context, and domain-oriented interfaces.

The `backend` layer is the only facade the UI uses. The interface turns user actions into calls on that facade and holds presentation state only; business rules belong to the domain modules. The UI never knows about tokio or any transport crate.

No blocking work runs inside a Slint callback. Long operations go to the runtime and come back through the event loop via `upgrade_in_event_loop`. Every callback closure uses `as_weak()`; capturing the strong handle creates a cycle and leaks the window.

## The Slint state layer

`AppWindow` holds **no properties and no callbacks**. It is composition only. State lives in domain globals under `ui/state/`, one per writer on the Rust side, which maps almost one-to-one onto the `*_flow.rs` files.

| Global | Written by |
| --- | --- |
| `ShellStore` | `bridge.rs` — section, sidebar, account panel, version, storage path |
| `WindowStore` | `window_flow.rs` |
| `VaultStore` | `bridge.rs` |
| `ConnectionStore` | `bridge.rs` |
| `KeychainStore` | `keychain_flow.rs` |
| `KnownHostsStore` | `known_hosts_flow.rs` |
| `NoteStore` | `notes_flow.rs` |
| `SettingsStore` | `settings_flow.rs` |
| `SyncStore` | `sync_flow.rs` |
| `UpdateStore` | `update_flow.rs` |
| `LogStore` | `logs_flow.rs` |
| `WorkspaceStore` | `workspace_flow.rs` |
| `SessionStore` | nobody yet — awaiting the transport rewrite |
| `FileStore` | nobody yet — awaiting the transport rewrite |

Rules that follow from this:

A new field is declared **once**, in its global. Adding it to `AppWindow` and forwarding it down is what this layer exists to stop.

Pages (`ui/pages/`) and layout read globals directly. Components (`ui/components/`) and patterns (`ui/patterns/`) stay pure and take properties, so they remain reusable with different data. `WorkspaceBlock` is the deliberate exception: its body reads `SessionStore` and `FileStore` because the same block must render in a detached window too.

Text input goes through `UiTextInput` (single line) or `UiTextArea` (multi line). Do not declare a raw `TextInput` outside those two: placeholder, focus border and selection colours are already solved there, and `UiField` and `UiSearchField` build on the same primitive.

Purely presentational state that only one file reads stays local to that file. State the Rust side never touches but more than one file reads goes in `ShellStore`.

The global is borrowed from the window: `window.global::<T>()` cannot be stored in a struct or moved into a closure. Obtain it again after each `upgrade()`.

Every global must be re-exported from `main.slint`, otherwise Rust cannot see it and `cargo build` fails with "global not found".

A callback with no handler returns the type's default without error. That is what lets the pages without a backend still compile — and also what makes a forgotten `on_*` fail silently.

`SessionStore` and `FileStore` hold the properties and callbacks orphaned by the removal. The transport rewrite should write against them without touching `main.slint`.

Name globals `*Store`, not `*State`: `VaultState` is already a struct, and a global cannot share its name.

Nothing in `state/` may import from `pages/` or `layout/` — that inverts the dependency. Shared types go to `models/`.

## Workspace blocks

Block state already lives in Rust, in `workspace_flow.rs`: `Workspaces { tabs, active, focused, canvas, next_id }`, with `Tab { blocks: Vec<Block> }`. Slint only ever receives a projection through `publish()`. The Slint component is a view and owns nothing — keep it that way.

**A block must be able to leave the workspace and become its own window when dragged out.** Design for this, because retrofitting it is far more expensive.

Two Slint facts constrain the design:

Globals are **not shared between windows**. Each window holds its own instance, initialized independently, and `fn global<T: Global<Self>>` binds the global to the component type. A detached block window cannot read `WorkspaceStore` from `AppWindow`.

Slint **cannot reparent a live component**. Dragging a block out is not moving it: it is destroying the block in the workspace and creating an equivalent one in a new window.

Therefore Rust is the single source of truth and pushes state into each window's globals. Session, terminal grid and remote path must be keyed by session id in Rust, so a block is only a view of a session and any window can render it.

Slint gives no cross-window drag-and-drop and no drop event. Detecting the drag-out is comparing block coordinates against the canvas bounds; re-docking means comparing window rectangles on release. Pointer events keep arriving outside the window while the button is held — `window_flow.rs` already relies on that to drag window edges.

Each detached window is a real OS window with its own render surface. Keyboard focus and shortcuts need per-window handling.

## Vault

A user can have **several vaults** — personal, work, client. Each is a sealed directory at `OpenPtl/vaults/<id>` with its own master password, mutation log and remote folder `OpenPtl/<id>`; `vaults.bin` at the root is only the index, holding label and date, no content. `VaultManager` does not know other vaults exist: `VaultRegistry` picks the directory. Switching vaults locks the previous one before opening the next, and a single-vault installation is adopted into `vaults/<id>` on first run.

Separating by directory rather than by file prefix is what will allow vaults of remote origin later: a whole vault is a movable unit.

The vault stores profiles, credentials, notes and settings in encrypted binary files, protected with XChaCha20-Poly1305.

### The key hierarchy

**The master password never encrypts data.** It derives, through Argon2id, a wrapping key whose only job is to unwrap a random 32-byte master key stored in `openptl.bin`. The master key then yields one subkey per domain through HKDF-SHA256.

```text
password --Argon2id(kdf params from header)--> wrapping key
wrapping key --unwrap--> master key (32 random bytes)
master key --HKDF--> LocalFile | Journal | RemoteObject
```

That indirection is why changing the password rewrites 32 bytes in the header and touches no data file. The previous format had the password encrypt everything directly; a password change had to re-encrypt the whole vault, and re-encrypting half of it destroyed notes, the journal and synchronization. There is a test, `changing_the_master_password_keeps_every_file_readable`, whose only purpose is to keep that from coming back.

Changing the password does **not** revoke anything: whoever copied the old header still opens the vault with the old password. Real revocation means rotating the master key and re-encrypting, which is a separate operation and needs its own button.

**There is no key verifier.** Unwrapping is the verification. A stored `SHA256(key || constant)` would be one more thing derived from the key sitting in a header that goes to Drive.

### Argon2id parameters

256 MiB, 3 passes, 1 lane — measured at **505 ms** per unlock against 32 ms for the old 19 MiB profile (`cargo run --release --example bench_kdf`). The OWASP floor is calibrated for servers authenticating thousands of times a second; here the cost is paid once per unlock, and the remote header gives an attacker an offline dictionary target, so it is worth spending. `p=1` because the `argon2` crate runs lanes sequentially.

The parameters live **in the header**, authenticated as AAD by the wrapper, so hardening them later needs no format break and tampering with them invalidates the wrapper instead of cheapening the attack. The client still refuses anything below 64 MiB / t=2. Minimum password length is 12.

`argon2` and `blake2` are built at `opt-level = 3` in both profiles; `opt-level = "s"` made the KDF slow enough that hardening it punished the user rather than the attacker.

### AAD

Every encrypted file carries associated data binding it to `vault_id`, kind and record id. Without it, swapping `<idA>.bin` for `<idB>.bin` went unnoticed and the content was even relabelled with the id from the filename. Remote objects carry their own AAD separating batch from snapshot by design rather than by accident of JSON shape.

### Format rules

**The local format is positional (bincode).** Adding a field to an already-persisted struct invalidates every existing vault. New data goes into its own `.bin` file, the way `known_hosts.bin` and `notes.bin` do. A new enum variant goes at the **end**, never in the middle. The exception is `mutations.bin`, which uses encrypted JSON: the CRDT map stores field values as `serde_json::Value`, which a positional format cannot read back.

The XChaCha20-Poly1305 nonce is always random. Deriving it from the content revealed which files held the same thing, and would not survive the log, where distinct batches can carry identical content.

A vault this build cannot open is **moved aside** to `<id>.incompatible-<epoch>`, never deleted. The version sits in a plaintext, unauthenticated field: deleting on its word meant one corrupted byte destroyed the vault.

`known_hosts` is materialized in plaintext at `vaults/<id>/known_hosts` while the vault is open, because the transport needs a file. `lock()` deletes it — it is the complete inventory of servers. Reading it back never uses `unwrap_or_default`: a decryption failure became empty content, and the system's `~/.ssh/known_hosts` was then imported over the top, silently discarding confirmed hosts.

## Synchronization

Drive offers no compare-and-swap, so **nothing shared is ever rewritten**. Each local change becomes an immutable batch of mutations in a `<uuidv7>.bin` file; convergence comes from the logical clock inside the payload, never from upload order or `createdTime`, which record when the file was uploaded and not when the change happened.

The remote folder holds three things: `header.bin` with the KDF parameters and the wrapped master key — no secret derived from the key, but it is what lets a new device reach the same key; `snapshot-<uuidv7>.bin` with the complete state, published on compaction; and the batches. Batch names are opaque on purpose: prefixing them with the device would tell Google how many devices exist and which one changes most.

**Nothing from the remote folder is trusted by its filename.** Whoever can write there controls every name. `MutationStore::adopt` therefore **merges** the snapshot field by field, highest stamp winning — it never assigns `self.state`. Assigning was what let an attacker roll every device back permanently by re-uploading an old snapshot under a larger name: batches after it were already in `applied_mutations` and never replayed, so a rotated credential came back and a revoked host came back. The base snapshot only ever moves forward, and a snapshot whose internal `snapshot_id` does not match its filename is discarded. Two tests cover this; `an_old_snapshot_cannot_roll_the_device_back` fails if `adopt` goes back to assigning, and it only does so because the later batches are marked pushed — a version of that test with the batches still queued passes even against the bug, because `adopt` replays the local queue.

The flow is **local-first**: a change takes effect on this device before any network call and joins the upload queue. Uploading first would make the application unusable offline while gaining no security. Mutations are per-field, and removal is a tombstone; a real delete would let a late mutation resurrect the record.

The list of authentication servers is fetched from `auth-servers.json` in the repository on each login and merged with the one the user registered. The official list adds and updates; it never deletes local entries, and servers marked `from_remote` do not enter the log — they have their own origin.

Secrets must not appear in logs, error messages, configuration files or interface snapshots. Interface lists carry a summary; the full content leaves the vault only to fill an edit form.

Initialization requires password confirmation. SSH connection blocks unknown hosts until the user confirms the fingerprint the server presents, and `known_hosts` is only recaptured into the vault after the session opens.

## Protocols and libraries

| Area | Library | Why |
| --- | --- | --- |
| Update | `minisign-verify` | same key that signed the Tauri releases |
| Drive and HTTP | `reqwest` + `rustls` | |
| Vault crypto | `argon2` + `chacha20poly1305` | Argon2id wraps the master key; XChaCha20-Poly1305 encrypts, with a 192-bit random nonce |
| Key separation | `hkdf` | one subkey per domain, so no key encrypts two kinds of thing |
| Memory hygiene | `zeroize` | master key and password live in `Zeroizing`, cleared on drop |
| System keychain | `keyring` | OAuth refresh token only — the vault key never goes there |

To be chosen again during the transport rewrite — these were the previous picks and the reasoning still holds:

| Area | Previous library | Why |
| --- | --- | --- |
| SSH | `russh` | |
| SFTP | `russh-sftp` | |
| Terminal | `alacritty_terminal` | grid, scrollback and escapes, already tested |
| Editor | `cosmic-text` + `syntect` | Slint's `TextEdit` does not style per span |

The editor rasterized into a `SharedPixelBuffer` shown as an `Image`. Slint also exposes `set_rendering_notifier` with `GraphicsAPI::NativeOpenGL` for raw GL drawing, should some surface need it.

## Security

A deep link **fills the form and stops**: it does not write to the vault and does not connect. An address from outside must not point the application at an arbitrary server without the user seeing and confirming it.

An update reaches disk only after the minisign signature checks out, and installing is always an explicit click. Downloading from Drive replaces the local vault only when the remote actually carries content.

## Known issues

`bridge.rs` runs `backend.unlock` (Argon2id) inside the Slint callback for `VaultStore.submitted`, which blocks the event loop and violates the rule above. The `busy` flag set around it is never drawn. Fix this when extracting `vault_flow.rs` out of `bridge.rs`.

`bridge.rs` is 422 lines and still owns `VaultStore` and `ConnectionStore`. Splitting it into `vault_flow.rs` and `connections_flow.rs` would restore one-global-per-flow and leave `bridge.rs` with `run()` alone.

Detaching a block into its own window is designed for but not implemented: there is no `BlockWindow`, no `detach_flow.rs`, and `Block` has no field saying which window it belongs to.

### Open security findings

These come from an audit of the vault and are not yet fixed. They are ordered by severity.

**Batch retention.** Drive silently retaining or deleting batches is still undetectable. Detecting it needs a per-device sequence number and a hash of the previous batch in each one, plus a version vector in the snapshot.

**The sync round is not bound to its vault.** `sync_now` captures the key and `vault_id` from vault A, then re-locks `self.vault` several times while `reopen_vault` can swap the manager underneath. Switching vaults mid-round can materialize A's batches inside B and upload B's queue to A's folder — mixing the contexts vaults exist to separate. Check `vault.vault_id() == context.vault_id` after every re-lock and cancel on switch or lock. `VAULT_SCOPE` being a global is part of this.

**The OAuth callback.** No `state` and no PKCE on the client, so anything that hits the loopback port inside the five-minute window injects an attacker's refresh token and the vault starts syncing to their Drive. The worker accepts `http://localhost.evil.com` as a redirect. The AES key is `SHA256(client_id)` and `client_id` is public, so that encryption protects nothing; the plaintext `refresh_token=` query path still exists, and the token is POSTed to every fallback server, `http://` included.

**`known_hosts` while unlocked.** Another process of the same user can append a line during the session; the connection then accepts that host without asking, and `capture_known_hosts` carries it into the vault and to every device. Verifying the host key in the russh handler against the decrypted list, with no file at all, is the real fix and belongs to the transport rewrite.

**Writes are not atomic.** `fs::write` straight to the target in `persistence.rs`, `crypto.rs` and `vault/mutations.rs`. A crash mid-write leaves the manifest and the files inconsistent. Use a temporary file, `fsync`, then `rename`.

**Remote metadata.** Batch filenames are `<uuidv7>.bin`, and UUIDv7 carries the millisecond the edit happened locally — more than Drive's own `createdTime` would reveal, and contrary to the intent of an opaque name. There is no size padding, so "edited a field" is distinguishable from "added a private key". Use UUIDv4 for the filename, keep the v7 inside the payload, and pad in bands.

## Before delivering

Run formatting, tests, Clippy with warnings as errors, and a release build. Review with `git diff`, confirm there are no references to Tauri, WebView, npm or React, and manually verify startup, unlock, connection creation, password change, vault lock and reopen. Host confirmation, terminal and SFTP browsing cannot be verified until the transport is rewritten.

After touching the KDF, re-measure with `cargo run --release --example bench_kdf` and put the number in this file. A parameter change nobody timed is a guess.

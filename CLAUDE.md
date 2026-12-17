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

The vault stores profiles, credentials, notes and settings in encrypted binary files. The master password derives the key with Argon2id and the content is protected with XChaCha20-Poly1305.

**The local format is positional (bincode).** Adding a field to an already-persisted struct invalidates every existing vault. New data goes into its own `.bin` file, the way `known_hosts.bin` and `notes.bin` do. Any change that touches the format must preserve the historical order of enums and include a compatibility test. The exception is `mutations.bin`, which uses encrypted JSON: the CRDT map stores field values as `serde_json::Value`, which a positional format cannot read back.

The XChaCha20-Poly1305 nonce is always random. Deriving it from the content revealed which files held the same thing, and would not survive the log, where distinct batches can carry identical content.

## Synchronization

Drive offers no compare-and-swap, so **nothing shared is ever rewritten**. Each local change becomes an immutable batch of mutations in a `<uuidv7>.bin` file; convergence comes from the logical clock inside the payload, never from upload order or `createdTime`, which record when the file was uploaded and not when the change happened.

The remote folder holds three things: `header.bin` with the salt and the master key verifier — no secret, but it is what lets a new device derive the same key; `snapshot-<uuidv7>.bin` with the complete state, published on compaction; and the batches. Batch names are opaque on purpose: prefixing them with the device would tell Google how many devices exist and which one changes most.

The flow is **local-first**: a change takes effect on this device before any network call and joins the upload queue. Uploading first would make the application unusable offline while gaining no security. Mutations are per-field, and removal is a tombstone; a real delete would let a late mutation resurrect the record.

The list of authentication servers is fetched from `auth-servers.json` in the repository on each login and merged with the one the user registered. The official list adds and updates; it never deletes local entries, and servers marked `from_remote` do not enter the log — they have their own origin.

Secrets must not appear in logs, error messages, configuration files or interface snapshots. Interface lists carry a summary; the full content leaves the vault only to fill an edit form.

Initialization requires password confirmation. SSH connection blocks unknown hosts until the user confirms the fingerprint the server presents, and `known_hosts` is only recaptured into the vault after the session opens.

## Protocols and libraries

| Area | Library | Why |
| --- | --- | --- |
| Update | `minisign-verify` | same key that signed the Tauri releases |
| Drive and HTTP | `reqwest` + `rustls` | |
| Vault crypto | `argon2` + `chacha20poly1305` | |
| System keychain | `keyring` | OAuth refresh token and vault key |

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

## Before delivering

Run formatting, tests, Clippy with warnings as errors, and a release build. Review with `git diff`, confirm there are no references to Tauri, WebView, npm or React, and manually verify startup, unlock, connection creation, vault lock and reopen. Host confirmation, terminal and SFTP browsing cannot be verified until the transport is rewritten.

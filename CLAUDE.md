# CLAUDE.md — OpenPtl

## Overview

OpenPtl is a native cross-platform application for managing SSH and SFTP connections. The backend is **stable Rust**, the interface is declarative **Slint**, and async work runs on Tokio. There is no WebView, Node, npm or bundler: the binary draws its own interface.

## Current state

The transport rewrite is done: `russh`, `russh-sftp`, `alacritty_terminal`
and `cosmic-text` are back, and connections open, browse and edit files.
The note that said they had been removed described a state that ended
several deliveries ago.

What is in progress is the **application and permission layer** that
replaces the two bespoke surfaces: see `docs/api-de-aplicativos.md`.
`src/permissions.rs` holds the scopes, `apps.bin` the grants, and
`src/http/` the routes. The transports do not call the route layer yet —
the browser path and the AI path still answer through their own request
enums — and the browser extension is being rewritten against the new
shape, so it is knowingly broken in the meantime.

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
    sync.rs                   # Synchronization with the vault's destination (Drive or GitHub)
    update.rs                 # Update check and download
  libs/
    models/                   # Serialized models, by domain
    mutations/                # Mutation log: HLC, operations, CRDT state
    vault/                    # Encrypted persistence and lifecycle
    sync/                     # Storage trait, Drive, GitHub, logins, remote layout, official servers
    known_hosts.rs            # OpenSSH known_hosts: parse, identify, render
    journal.rs                # In-memory run log; sync writes gap warnings to it
    deeplink.rs               # Addresses that open the application
    updater.rs                # Manifest and minisign verification
    secret_store.rs           # System keychain (OAuth token only)
    cancel.rs                 # Cancel token shared by the vault and sync
  mcp/                        # `openptl mcp`: bridge between an AI and the open app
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
cargo audit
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
| `ConnectionStore` | `connections_flow.rs` |
| `GroupStore` | `groups_flow.rs` |
| `KeychainStore` | `keychain_flow.rs` |
| `KnownHostsStore` | `known_hosts_flow.rs` |
| `NoteStore` | `notes_flow.rs` |
| `SettingsStore` | `settings_flow.rs` |
| `SyncStore` | `sync_flow.rs` |
| `UpdateStore` | `update_flow.rs` |
| `LogStore` | `logs_flow.rs` |
| `WorkspaceStore` | `workspace_flow.rs` |
| `SessionStore` | `session_flow.rs` |
| `FileStore` | `files_flow.rs` |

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

The parameters live **in the header**, authenticated as AAD by the wrapper, so hardening them later needs no format break and tampering with them invalidates the wrapper instead of cheapening the attack. The client still refuses anything below 64 MiB / t=2. Minimum password length is 8 — a product decision; at 532 ms a dictionary run is expensive, but a short password stays the weak link in this model.

`argon2` and `blake2` are built at `opt-level = 3` in both profiles; `opt-level = "s"` made the KDF slow enough that hardening it punished the user rather than the attacker.

### AAD

Every encrypted file carries associated data binding it to `vault_id`, kind and record id. Without it, swapping `<idA>.bin` for `<idB>.bin` went unnoticed and the content was even relabelled with the id from the filename. Remote objects carry their own AAD separating batch from snapshot by design rather than by accident of JSON shape.

### Format rules

**The local format is positional (bincode).** Adding a field to an already-persisted struct invalidates every existing vault. New data goes into its own `.bin` file, the way `known_hosts.bin` and `notes.bin` do. A new enum variant goes at the **end**, never in the middle. The exception is `mutations.bin`, which uses encrypted JSON: the CRDT map stores field values as `serde_json::Value`, which a positional format cannot read back.

The XChaCha20-Poly1305 nonce is always random. Deriving it from the content revealed which files held the same thing, and would not survive the log, where distinct batches can carry identical content.

A vault this build cannot open is **moved aside** to `<id>.incompatible-<epoch>`, never deleted. The version sits in a plaintext, unauthenticated field: deleting on its word meant one corrupted byte destroyed the vault.

### Known hosts

One record per (host pattern, public key), with a deterministic id of `SHA-256(host_token \n key_type \n key)`, so two devices that accept the same key converge on the same record without coordinating. It used to be a single record holding the whole file in one field: LWW over the entire file meant a host accepted from stale content silently undid another device's revocation.

The key is part of the identity on purpose. ed25519 and rsa for one server coexist, and rotation becomes a tombstone plus a new record. If the key were merely a field of (host, port), two devices accepting *different* keys — one of them possibly a man in the middle — would be reconciled silently by LWW.

**Revocation is a tombstone**, not a `revoked` field: a boolean would reopen LWW over the revocation and force every consumer to remember to filter.

**Capture is additive only** and never infers removal from a missing line. Reading the working file once used `unwrap_or_default`, so a failure became empty content — with one record per host that would be permanent mass revocation. Removing is an explicit vault operation that regenerates the file.

The system's `~/.ssh/known_hosts` is imported **once, at vault creation**. Doing it on every unlock with an empty vault meant revoking the last host brought the whole system file back on the next open.

The file is materialized in plaintext at `vaults/<id>/known_hosts` while the vault is open, because the transport needs a file. `lock()` deletes it — it is the complete inventory of servers. Rendering is explicitly ordered, not by `live_records`, which sorts by id and therefore by hash.

## Synchronization

Drive offers no compare-and-swap, so **nothing shared is ever rewritten**. Each local change becomes an immutable batch of mutations in a `<uuidv7>.bin` file; convergence comes from the logical clock inside the payload, never from upload order or `createdTime`, which record when the file was uploaded and not when the change happened.

The remote folder holds three things: `header.bin` with the KDF parameters and the wrapped master key — no secret derived from the key, but it is what lets a new device reach the same key; `snapshot-<uuidv7>.bin` with the complete state, published on compaction; and the batches. Batch names are opaque on purpose: prefixing them with the device would tell Google how many devices exist and which one changes most.

**Nothing from the remote folder is trusted by its filename.** Whoever can write there controls every name. `MutationStore::adopt` therefore **merges** the snapshot field by field, highest stamp winning — it never assigns `self.state`. Assigning was what let an attacker roll every device back permanently by re-uploading an old snapshot under a larger name: batches after it were already in `applied_mutations` and never replayed, so a rotated credential came back and a revoked host came back. The base snapshot only ever moves forward, and a snapshot whose internal `snapshot_id` does not match its filename is discarded. Two tests cover this; `an_old_snapshot_cannot_roll_the_device_back` fails if `adopt` goes back to assigning, and it only does so because the later batches are marked pushed — a version of that test with the batches still queued passes even against the bug, because `adopt` replays the local queue.

**A round proves it owns the vault.** `VaultManager::begin_sync` hands out a `SyncSession` — session id, `vault_id`, key, cancel token — and every sync method calls `authorize` under the lock before touching disk. Locking or switching vaults drops the session guard, whose `Drop` cancels the round. Without this, switching to vault B mid-round materialized A's batches into B, uploaded B's queue into A's folder encrypted with A's key, and published B's snapshot where A's other devices would merge it. Rounds are single-flight: a request during a round schedules the next one instead of queueing a task whose context can go stale.

**Every object is read and written with the `vault_id` passed in**, never from ambient state. The old `VAULT_SCOPE` global meant `delete_remote_backup` and `probe_remote` read a scope nobody had set for that call.

**Batches carry `seq`, `prev`, `chain` and `seen`; snapshots carry `frontier`.** The chain includes the `vault_id`, so a batch cannot be presented as belonging to another vault, and `ingest` refuses one whose chain does not verify — a forked history, which happens when someone copies a vault directory. `open_gaps` finds a hole in a device's sequence and the round records it in the journal. A gap never blocks: the LWW merge is commutative, so an out-of-order batch applies immediately and sits in `beyond` until the missing one arrives.

**Compaction deletes only what this device absorbed** — Drive file ids present in `applied_files` — and the round merges *every* unseen snapshot, not just the newest. Two devices cross the global compaction threshold together, so this is the common case, not the rare one: reading only the newest snapshot meant the other device's snapshot was never read by anyone and the next compaction deleted it, taking with it the only copy of a batch it covered.

**Removal wins, with causal resurrection.** `Op::Create` declares the tombstone its author knew about, and `is_live` is `created.is_some() && deleted <= acked`. An edit from a device that never learned of the deletion does not bring the record back. The old rule — any field newer than the tombstone revives it — resurrected credentials with the new name and an *empty secret*, because `to_object` drops fields older than the tombstone; the next capture then wrote those empties out as first-class `Set`s with fresh stamps.

**Uploads are one request** (`uploadType=multipart`). With create-then-PATCH, another device listing in between downloaded zero bytes and marked the file unreadable forever. Unreadable files now go to quarantine and are retried three times before being given up, and a batch whose `schema_version` is newer than this build stops the round with `sync_requires_update` instead of being marked.

**Transport sits behind the `RemoteStore` trait** (`libs/sync/store.rs`). The round, in `steps.rs`, does not know whether it talks to Drive, to GitHub or to the in-memory store the tests use; `SyncManager` only resolves the store and calls the steps. Each vault picks **one** destination, kept in `sync_target.bin` - its own file, local to the device, outside the log. With no file the destination is Drive. Changing the destination flags a seed: the next round publishes a snapshot, because batches already confirmed at the previous destination have left the queue.

**On GitHub the vault lives in a private repository**, one directory per vault, with the same layout. Files go up through the contents API (one commit each, fixed message) and are never updated; a file's id is its blob SHA, listing uses the trees API and download uses the blob endpoint. Access comes from a GitHub App installed on that repository alone, and login is the device flow: no `client_secret`, no `server/` broker. The access token stays in memory and the refresh token, which GitHub rotates on every use, goes to the keychain. A public repository is refused - the remote header is an offline dictionary target. Compaction deletes batches from the directory but git history keeps them: the repository only grows.

The flow is **local-first**: a change takes effect on this device before any network call and joins the upload queue. Uploading first would make the application unusable offline while gaining no security. Mutations are per-field, and removal is a tombstone; a real delete would let a late mutation resurrect the record.

The list of authentication servers is fetched from `auth-servers.json` in the repository on each login and merged with the one the user registered. The official list adds and updates; it never deletes local entries, and servers marked `from_remote` do not enter the log — they have their own origin.

Secrets must not appear in logs, error messages, configuration files or interface snapshots. Interface lists carry a summary; the full content leaves the vault only to fill an edit form.

Initialization requires password confirmation. SSH connection blocks unknown hosts until the user confirms the fingerprint the server presents, and `known_hosts` is only recaptured into the vault after the session opens.

## Language

**The code is English.** Every identifier, every comment, every log line and
every error message in the source. A log has to be readable by whoever
receives it, and a comment by whoever inherits the file.

**What a person reads goes through a catalogue.** The English sentence is the
key, and `lang/<tag>.json` maps it to the translation:

```json
{ "Unlock vault": "Destrancar cofre" }
```

Both sides read that one file. In Slint it is `text: @tr("Unlock vault");`; in
Rust it is `lang::tr("Unlock vault")`, with `tr_args` for placeholders and
`tr_n` for plurals. English needs no catalogue, because it is the literal in
the source: a sentence nobody translated falls back to English one sentence at
a time, so a half-translated catalogue is a mixed screen and never a broken
one.

`build.rs` turns each catalogue into a gettext `.po` under `OUT_DIR` and the
Slint compiler bundles every language into the binary. This is Slint's
*bundled translations* path, which is pure Rust (`rspolib`); the `gettext`
feature is off and must stay off, because it would put a C library in the
tree.

**No catalogue is ever read from disk.** The approval dialogs are where the
person decides, and a file any process of this user could rewrite would be able
to reword the question they are answering. The preference only chooses among
the languages already compiled in.

Switching language republishes nothing: every `@tr` is a binding that depends
on the language index of the Slint context, so the detached `BlockWindow`
follows on its own. What does not follow is a sentence Rust already pushed into
a store, so `lang_flow::choose` clears the transient ones rather than leaving a
stale sentence in the previous language.

The chosen language lives in `preferences.json`, outside the vault, for the
reason the theme does: the unlock screen has to be in the right language and
there is no key yet when it is drawn. Empty means follow the machine, matched
by whole tag first and then by language, so a `pt-PT` system lands on `pt-BR`
rather than on English.

### Never translated

The journal, the MCP channel, the routes under `src/http`, the browser channel
and every wire identifier. An error code is an identifier, not a sentence:
`src/http` answers `missing_scope`, and whoever shows it looks the sentence up.

A `const` cannot call the catalogue, so a table of sentences — `permissions.rs`
scopes, `ConnectView::hint` — holds the English and the caller translates it
where it is drawn. That is also what makes a language switch reach a dialog
already on screen.

### What the tests hold down

`src/lang/catalog_tests.rs` refuses a translation that drops a placeholder
(only `{n}` may be spelled out in words), a plural with the wrong number of
forms, and an entry whose English sentence no longer exists in the source.
`ui::lang_flow` proves the catalogue reached the bundle, which otherwise fails
by quietly showing English and nothing else.

The extension carries its own copy of the same design in
`extension/src/lang/`, with its own preference in `storage.local`. The
manifest cannot use it — the browser reads those strings itself — so
`build.ts` generates `_locales/` for that handful of keys, and they follow the
browser's language rather than the preference.

## Browser extension

`extension/` is a Manifest V3 extension for Firefox, Chrome and Edge, written in **TypeScript** and bundled with **Bun**: `bun run build` writes `dist/`, which is what gets loaded. The manifest is generated from `src/manifest.ts`, so every permission carries the reason it is there — a list with no reasons is how an extension ends up asking for the web because a file that no longer exists once needed it.

Access to pages is an **optional** permission, requested at runtime from a click. As a required one the browser demands "read and change all your data on all websites" before the person has seen the extension do anything; without it the popup still lists and copies, and only the in-page parts are missing.

It holds no vault: every request goes through `openptl-native-host` (`src/bin/`), which only relays, to `src/backend/browser/`. Requests travel inside an encrypted channel (`libs/browser_channel.rs` and `extension/src/link/`, which must stay in step: the labels, the ORDER of the four crossings and the counters). The channel is served in development builds only, and the installer does not ship the bridge yet.

**The extension is an application like any other.** It speaks the route layer — `{method, path, body}` carried by `backend/browser/calls.rs` into `src/http` — and not a verb per feature. That is what makes "there is no unlock route" true for the browser as well: two of those verbs were unlocking and changing the master password. The call is answered BEFORE the locked-vault guard, deliberately, so 423 and 401 come from the single door; `app_key` is filled in from the key the channel derived and never read from the body. It enrols with the same one-time code as the MCP bridge (`libs/models/enrolment.rs`), made in the Applications window — the commitment-and-revealed-salt ceremony is gone, having proved the same thing by a second mechanism with a single user. A wrong code is answered inside the channel, because an `Err` there tears the connection down and a typo cost a reconnect.

`extension/README.md` carries the layout, the dependency direction (`ui → background → domain → link → protocol`) and the table of features waiting on a route: save and edit, reveal, one-time codes, passkeys and history went with the verbs, and come back as each route lands with its own scope.

**A password goes out only to its own site.** The origin comes from the browser tab, never from the page, and `libs/site_match.rs` compares it. The extension may list names, usernames and addresses of the whole vault; the password of a login from another site needs a yes in the application window (`approval.rs`).

**Passkeys are signed here.** `libs/passkey.rs` builds what the site checks; the private key lives in `passkeys.bin` and never leaves the application. The `user verified` flag is set only after the master password was typed in the application window for that same challenge, never because the page asked for it. Only the top frame is served, and anything the extension cannot answer falls back to the browser.

`site_archive.bin` keeps the last ten passwords of each login and deleted logins for 30 days, on this device only. Deleted passkeys have no trash.

`MUTATION_SCHEMA_VERSION` is 3 since `passkey`; a batch or snapshot carries the lowest version that knows its content, so an older application keeps syncing until someone stores a passkey.

## AI access (MCP)

`openptl mcp` is the same executable acting as a stdio MCP server (`src/mcp/`). It opens no window, takes no instance lock and reads no vault: it translates MCP into requests on a local channel served by `src/backend/agent/`. Nothing but protocol may reach stdout there.

**The user is the only barrier.** Any program of the same user can open the channel and nothing it says about itself can be proved, so everything starts off, only released servers are visible (what is missing — a scope, a release, a credential — is asked in the window by the operation itself, `backend/agent/escalate.rs`; a no is not asked again for a minute), every connection is confirmed in the window, and every command too unless the user chose otherwise. Permissions live in `agent_access.bin`, per vault and per device, never synced. There is no read-only mode, because filtering commands cannot guarantee one.

**Losing access closes the connections; locking does not.** Access being cut — the button, a release removed, the switch turned off — closes them. Locking the vault takes away the right to ACT and nothing else: every request already answers `LOCKED` before touching anything, the command in flight stops (`Stop::wait` carries the vault token), and the connection stays. `Stop::wait_closing`, which is what `keep` waits on, deliberately leaves the vault out. Closing on a lock meant locking for a minute cost the AI its server, its block and whatever it was in the middle of. The user's own SSH sessions survive a lock as they always did.

Because the signal no longer closes anything, **switching or deleting a vault cuts explicitly**, in `Backend::reopen_vault`: a switch fires the same signal as a lock and the agent cannot tell them apart, but the grant that authorised a connection lives in the vault going away and `apps.bin` is per vault. The screens follow the same rule — see the AI blocks above: locking wipes what is on them and keeps them, because the block going away took the connection with it.

**A connection always has a screen.** Each one gets a read-only terminal block (`BlockKind::Agent`) that opens by itself and shows commands and output live. `ui/agent_blocks.rs` cuts any connection whose block, tab or window was closed, so an AI is never connected out of sight. Escape sequences are stripped from that output: they could rewrite what the user is checking. These blocks are drawn by the same `Surface` as a normal session, from a `Screen` that `backend/agent/screens.rs` reads off its own `Emulator` (no cursor), and read `SessionStore.terminal-frames` by session id. Keys and gestures ARE wired there, in the workspace and in a detached window, and what keeps the block read-only is the other END: a screen is not a session, so it has no input channel, and typing or pasting lands nowhere however hard anything tries. Wiring nothing instead took away selecting and copying, which are local and were the one thing worth having there — a drag selected nothing, so Ctrl+Shift+C had nothing to copy and answered with silence. `Backend::terminal_pointer` therefore falls back to `agent::screens` when the id is not a session: the gesture used to arrive and find no grid to act on.

**Moving a file between two servers never passes through the application.**
`backend/agent/transfer.rs` streams one connection's SFTP into another's and
answers with the byte count and a SHA-256 of what landed. `read_file` plus
`write_file` also work, but they carry base64 in 32 KiB pieces, so every byte
enters the caller's context on the way out and leaves it again on the way in —
an 88 KB dump costs around 270 thousand tokens and has to be retyped without a
slip, which only the hash at the end catches. The alternative people reach for
is worse: a temporary key in the source server's `authorized_keys` and `scp`,
which changes access configuration on a live server to make up for a missing
verb. Both ends are checked separately, read on the source and write on the
destination, each against that connection's own row; there is **no new scope**,
because the two existing ones already say exactly this. One question names both
servers, and the bytes land through a part file with the account's umask, never
executable. The byte path has no automated test: the test SSH server has no
SFTP subsystem, so nothing in the suite exercises any SFTP verb end to end.

**Organizing the vault asks for its own scopes**: `connections.read` to list, `connections.write` to create, edit, move, delete, group and clear, `connections.import` for Termius (`backend/agent/manage.rs`). With `connections.read` the AI sees name, address and user of every connection, never a secret. Every change is confirmed with the exact list; the proposal is computed again after the yes and must be identical. Changing address, port or user drops that server's release, otherwise the AI could point a saved password at another host.

Commands and output never go to the journal; they stay in memory for the AI page until the vault locks. `visible_command` in `ui/agent_flow.rs` spells out newlines, bidi and invisible characters so nobody approves a line they cannot see.

With `OPENPTL_E2E_DIR` set, a development build uses that directory instead of the real data; `agent_e2e_world` fills one for a rehearsal with the real window.

## A connection's settings

Creating and editing a connection is a **screen**, `Section::connection-editor`,
not a dialog. Protocol tabs at the top — SSH, SFTP, room for more — and under
SSH a second row: Basic first, then Authentication, Terminal, Network,
Algorithms, Proxy and Forwarding. Basic is complete on its own: someone who
opens no other tab can still save a connection that works.

Everything that is not the address lives in `connection_options.bin`, keyed by
connection id. It is a separate file because `ConnectionProfile` is positional
bincode and a field added there invalidates every existing vault — and a
settings file is the one file certain to keep growing. Like `groups.bin`, the
file is a **cache of the mutation log**: a new field makes it unreadable, the
reader notices and rebuilds from the log, which is JSON and keeps each field
apart. `MUTATION_SCHEMA_VERSION` is 6 since settings, and only a batch that
carries one asks for it; folders still ask for 5.

**Zero and the empty list mean "whatever the library chooses"**, never a copy
of today's default. A stored default freezes a choice the person never made,
and improving the default later would not reach anyone who had opened the
screen once. `connection_options_save` therefore drops settings equal to the
defaults instead of storing them.

**`decode_bin` refuses leftover bytes.** bincode is positional, so a file
written by a build with one more field decodes perfectly on a build with one
fewer: every known field lands, the new one stays in the buffer, and the byte
count used to be discarded. The older build then read a valid-looking value
with the tail missing — for a list, an empty list — and the next
`capture_mutations` would tell every other device to delete the lot. The files
with a log fallback never reached it, because nothing had failed.

### The algorithm lists come from the library

`libs/ssh/algorithms.rs` builds the key-exchange, cipher, MAC and host-key
lists from russh's own tables, never from a table typed here: a name typed by
hand is a name the server refuses for a reason nobody can see. A test asserts
every offered id parses back into its russh type, and another reads
`connection-editor-algorithms.slint` to prove the category ids the screen
sends are ids Rust knows — a toggle whose id does not match does nothing, in
silence.

Nothing ticked means the library's order, which is the safe one. A list
narrows that order rather than replacing the vault's host-key reordering, and
narrowing the key-exchange list **re-appends the extension markers**, because
without them a narrowed list silently loses strict KEX and with it the
Terrapin protection.

### What a server may refuse

`env` goes out with no reply wanted, so `AcceptEnv` decides and a refusal is
never a failure. An agent key refused means the next key, then the stored
credential. A narrowed algorithm list can make a server unreachable, which is
the point of the setting. Compression is a request. None of these is treated
as an error on our side.

## Opening a connection

`Backend::session_open` always returns a session, even without a credential: every failure must show in the block, never in a field no screen draws. `SshSession::connect_with` reports each step to `libs/ssh/progress.rs` (credential, server, identity, access, session), and `ui/components/connect-view.slint` covers the block until it opens. Retrying and accepting a host reuse the same session. The text of a step never carries a secret. A host whose key changed must never look like a new one.

## The terminal

One renderer. `libs/terminal_render` rasterises a `Screen` (what `Emulator::screen_cached` reads off alacritty) into a picture, and `ui/terminal_surface_flow.rs` keeps one `Surface` per session and hands Slint an `Image` per frame, only when something changed. Slint draws nothing of the grid: `TerminalSurface` is an `Image` and a `TouchArea` that report PHYSICAL pixels, and the cell under a position is `Surface::hit` in Rust. A session, an AI connection and a detached window all go through it. There is no span-based path any more, and no preference to choose one.

## SSH certificates

An OpenSSH user certificate is stored in the key's `public_key` field, because it already contains the public key: no new field, no schema bump. `libs/ssh/certificate.rs` tells them apart by the type name. Connecting tries the certificate, then the key alone; an expired or mismatched one is named in the error. Host certificates are still refused.

## Folders

Connections live in nested folders, in `groups.bin`: the folders, and one `Placement` per connection, so two devices moving different connections never overwrite each other. `ConnectionProfile` is positional and could not take the field. `libs/groups.rs` turns the records into a tree. Records merged from several devices may not form one (a deleted parent, two folders moved into each other), and whatever has no place shows at the root: nothing disappears. Deleting a folder deletes no connection; its content moves up one level. `MUTATION_SCHEMA_VERSION` is 4 since folders, asked of other devices only once someone makes one.

In Slint, editing a field of a property bound to its source breaks that binding. Forms copy the draft again every time they open (`changed shown`).

## Importing from Termius

`libs/termius/` reads the local data of an installed Termius, which has no export. It is an IndexedDB over LevelDB with each sensitive field sealed (XSalsa20-Poly1305) by a key Termius keeps in the system keychain. The reader never writes to that folder, which is why it is ours: a LevelDB library recovers the database on open. Plain text exists only in memory, and the preview keeps none of it: importing reads again. `plan.rs` only adds, and never replaces a trusted host key the vault already has. Works on Windows; macOS is written but untested, Linux is refused.

## Protocols and libraries

| Area | Library | Why |
| --- | --- | --- |
| Update | `minisign-verify` | same key that signed the Tauri releases |
| Drive and HTTP | `reqwest` + `rustls` | also the GitHub device flow, which lives on github.com and not on the API |
| GitHub API | `octocrab` | contents, trees and blobs with no `git` installed; built with `rustls` + `ring` only, no JWT and no tracing |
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

### Applications

An application is identified by its **public key**, never by a name or an
icon it sends: on a local channel nothing a program says about itself can
be proved, and a hostile one would pick the name and icon of the real
extension. Pairing proves *continuity*, not identity, and that is the most
any operating system allows here, because the process that opens the
channel is always our own bridge.

A scope is a **ceiling, never a licence**. Three classes, fixed in code and
not promotable by any scope: covered by a grant; always asked in the
window; never served. `src/permissions.rs` names all three.

Authorizing an application happens **only in the window**. `app-register`
and `app-update` exist in the routes to be refused: a program that could
widen its own scopes would make every other check decoration.

There is **no unlock route**, and the master password never crosses an
application. Two clocks bound how long the vault stays open: the
inactivity timeout, which any activity postpones including an approved
application's, and the standby ceiling in `preferences.json`, which only
the person postpones. Without the second, a client asking for anything
every few minutes keeps the master key in memory indefinitely — which the
extension already did.

`apps.bin` stays **out of the mutation log**: approving a program here must
not approve it on the other devices.

## Known issues

`bridge.rs` still owns `VaultStore`. Splitting it into `vault_flow.rs` would leave `bridge.rs` with `run()` alone.

Detaching a block into its own window is designed for but not implemented: there is no `BlockWindow`, no `detach_flow.rs`, and `Block` has no field saying which window it belongs to.

Joining a vault that already exists on Drive works in the backend — `Backend::remote_vaults` and `Backend::vault_join_remote` — but has no screen. Until it does, a second device cannot be set up through the interface.

Storing a vault on GitHub works in the backend - `Backend::set_sync_target`, the device-flow login, `Backend::remote_vaults_at` and `Backend::vault_join_remote_at` - but has no screen, and the GitHub App is not registered yet: `GITHUB_APP_CLIENT_ID` and `GITHUB_APP_INSTALL_URL` in `constants.rs` are empty, and while they are the login refuses with the reason. The plan is in `docs/plans/2026-12-17-cofre-no-github.md`.

**Two plans are agreed in shape and not started.** Read them before touching the areas they cover, because each one reverses or constrains something this file states:

`docs/plans/2026-12-23-interface-e-cofres.md` — the action strip spread to every area (search, split "New X", grid/list, sort), Known Hosts without a visible file path, a drawer in place of the connection-editor **screen** (a deliberate reversal of the decision recorded above), Windows Hello keys in the keychain (TPM-bound, never exportable, so they cannot sync), hidden keychain entries, and a vault whose key is kept in another vault's keychain so both can be shown at once. The window-frame bugs (border drawn when maximised, close-button glow outside the frame) are written up there with the files to look at.

`docs/plans/2026-12-22-api-de-aplicacoes.md` — the application API: the AI area becomes Applications, every slow call becomes an *operation* read by long-poll, SFTP becomes first-class, and the scope catalogue grows a tree (`connections.*` replacing `servers.*`) with per-connection narrowing where **effective = global scope ∩ per-connection scope**. Two things it settles that are easy to get wrong: no route may ever accept raw stdin, because that is what keeps typed pointer and keypress scopes from being decoration; and the identity question on stdio is **already answered and shipped**, differently from how that document first proposed it. A third-party bridge pairs by key, with a signed challenge. The BUILT-IN bridge does not: it is this very executable, so `backend/peer.rs` asks the operating system who opened the pipe and OpenPtl writes the reserved identity `builtin:mcp` itself. Asking our own binary to carry a keypair so it could introduce itself to us bought a pairing step and no security -- and what the recognition does not buy is trust, because the bridge is a relay anyone able to start a program can start and drive. That is why connecting is still confirmed in the window and the grant still has a window of its own.

### Open security findings

Everything else from the vault and sync audits is fixed. What remains:

**The OAuth callback.** No `state` and no PKCE on the client, so anything that hits the loopback port inside the five-minute window injects an attacker's refresh token and the vault starts syncing to their Drive. The worker accepts `http://localhost.evil.com` as a redirect. The AES key is `SHA256(client_id)` and `client_id` is public, so that encryption protects nothing; the plaintext `refresh_token=` query path still exists, and the token is POSTed to every fallback server, `http://` included. Fixing it means changing `server/` too, so the worker has to ship first, accepting both shapes for one version.

**`known_hosts` while unlocked.** Another process of the same user can append a line to the working file during the session; the connection then accepts that host without asking. Capture is additive, so it reaches the vault and every device. Verifying the host key in the russh handler against the decrypted list, with no file at all, is the real fix.

**The extension reaches every password.** The origin check compares an
origin the CLIENT sends against the addresses of the login being asked
for, and the listing already hands out those addresses — so a compromised
extension can walk the list quoting each item's own origin. It protects
against the page, not against the client. `backend/browser/burst.rs` caps
the pace (eight distinct logins in five minutes, then the window asks),
which closes "at once and in silence" but not a patient attacker. The real
fix is the scope layer, and that cap has to be shared with `src/http/`
before any third party is served there.

**Remote metadata.** Batch filenames are `<uuidv7>.bin`, and UUIDv7 carries the millisecond the edit happened locally — more than Drive's own `createdTime` would reveal, and contrary to the intent of an opaque name. There is no size padding, so "edited a field" is distinguishable from "added a private key". Use UUIDv4 for the filename, keep the v7 inside the payload, and pad in bands.

**No single-instance lock.** Two processes of the app on one machine read, modify and rewrite `mutations.bin` with no file lock. A lockfile per vault directory would settle it.

**Drive query interpolation.** `ensure_named_folder` builds `name='{}'` without escaping. Harmless while `vault_id` is a locally generated UUID; stops being harmless when vaults of remote origin exist.

**Clock skew.** `HlcClock::observe` accepts any remote `wall`. A device whose clock reads 2099 drags everyone with it. Causality survives, but `wall` stops meaning time. Quarantining batches more than a day ahead would cap it.

**A coherent stale view of the whole folder** is undetectable from inside: every per-batch check passes. Showing "last change received from each device" is the mitigation, not a fix.


## Before delivering

Run formatting, tests, Clippy with warnings as errors, `cargo audit`, and a release build. Review with `git diff`, confirm there are no references to Tauri, WebView, npm or React, and manually verify startup, unlock, connection creation, password change, vault lock and reopen. Host confirmation, terminal and SFTP browsing cannot be verified until the transport is rewritten.

`cargo audit` is in the list because this vault holds credentials and private SSH keys: a known flaw in a crypto or network dependency matters more here than binary size. Running it once already found 18, including `rustls-webpki` accepting distrusted intermediates — the TLS trust for talking to Google — and `rustls` exposing TLS secrets through `Debug`. It is **not** enforced in CI yet: the job exists on the local `ci-audit` branch and needs a token with `workflow` scope to be pushed. Until then it is on whoever delivers.

Read its output rather than only its exit code. Plain `cargo audit` fails on vulnerabilities and only warns about unmaintained crates, which is deliberate: at least one of those has no published fix, and a red build nobody can fix becomes a red build everybody ignores.

After touching the KDF, re-measure with `cargo run --release --example bench_kdf` and put the number in this file. A parameter change nobody timed is a guess.

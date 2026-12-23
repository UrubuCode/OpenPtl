# OpenPtl application API: route tree proposal (v1)

Status: proposal for review. Nothing in the repository was changed.
Covers the `/v1` tree, SSH sessions and SFTP as first-class areas, and the
model for anything that takes time. Written against `src/http/`,
`src/permissions.rs`, `src/backend/agent/` and `docs/api-de-aplicativos.md`
as they are on `main`.

## 0. The decisions, first

1. **One model for everything slow: the operation.** A `POST` that may wait
   for the person, or for a server, answers `202` at once with an operation.
   The client follows it with a long-poll `GET` and gives up with `DELETE`.
   Approval, command output, upload and download are four uses of one state
   machine, not four mechanisms.
2. **Only `GET` waits.** `POST` and `DELETE` answer at once; `GET` and `PUT`
   are safe to repeat. That is the whole retry story, and it needs no
   idempotency key.
3. **No server push.** Output is pulled with a cursor. Push would need either
   an unbounded outbox inside the process that holds the master key, or a
   bounded one that drops, and recovering from a drop needs a cursor anyway.
4. **Sessions and operations die with the channel.** No resumption after a
   reconnect in v1. The wire shape (offset-addressed chunks) already allows
   adding it later without a format change.
5. **SSH stays discrete.** One command, one operation, one text the person
   can read. No interactive shell, no PTY, no stdin.
6. **Bytes cross the channel; OpenPtl never opens a local path an application
   names.** Chunks are 32 KiB, base64, strictly sequential by byte offset.
   An upload goes to a temporary name on the server and is renamed into place
   on commit.
7. **One new scope, `servers.read`.** It is the only enforceable lesser
   ceiling on a server. Writing a file stays under `servers.use`, because on
   an ordinary account writing a file is running a command.
8. **No new always-ask entry for transfers.** Upload and download follow the
   server's release, exactly like a command. `Connect` gets a wider meaning:
   the dialog names what the session may do, and a session never gains a
   capability after the yes.

Sections 9 and 10 list what I would push back on in the brief and what I am
unsure about.

## 1. What changes in the existing layer

Stated up front because the table below depends on it.

| Today | Proposed | Why |
| --- | --- | --- |
| `Call { method, path, body, app_key }` | add `query` (flat string map); the transport envelope adds a correlation `id` | A remote path contains `/`, and `path` is split on `/` with empty parts dropped, so a path can never be a route segment. A `GET` body would not survive a real HTTP front, should one ever exist. |
| `Method { Get, Post, Delete }` | add `Put`, used by one route (upload data) | `PUT` says "repeat me freely", which is the contract a chunk at a byte offset needs. |
| `dispatch` is synchronous | it has to await | A long-poll parks a call for up to 30 s. |
| `Call.app_key` deserializes from the message | the transport stamps it; whatever the client wrote there is discarded | With `#[serde(default)]` on that field, a transport that decodes `Call` straight from client bytes lets the client name its own identity. |
| `Reply::bad_request("could not read the connections")` | `error` is always a code; a sentence, when there is one, goes in `detail` | The contract says an error code is an identifier. Today some are sentences. |
| `Reply::not_found()` answers `unknown_route` for an unreleased server too | `unknown_route` for a path shape the table does not have; `not_found` for a valid shape whose target is absent **or not yours** | Both still hide existence. The split only tells a client author a typo from a refusal, and the route table is public anyway. |
| areas: vaults, apps, websites, connections | add `sessions`, `operations` | Flat ids. A session id is a random 128-bit value owned by one channel; nesting it under the connection would only make every route check two ids. |

Transport envelope, same on both transports, one JSON message of at most
64 KiB each way (the limit both `browser_link.rs` and `agent/server.rs`
already enforce):

```
-> { "id": 7, "method": "GET", "path": "/v1/operations/3f…", "query": { "wait": "20" }, "body": null }
<- { "id": 7, "status": 200, "body": { … } }
-> { "cancel": 7 }        gives up on call 7. It does NOT cancel the operation.
```

Cancelling a call and cancelling an operation are separate on purpose. Today
they are the same thing, so a client that stops waiting kills the command,
and a reply lost in transit loses the result ("the command may have been
executed" is a message the bridge has today).

## 2. Rules every route follows

**Order of checks, fixed:**

1. path shape not in the table: `404 unknown_route` (static, says nothing about the vault)
2. vault locked: `423 vault_locked`
3. key unknown or forgotten: `401 unauthorized_app`
4. scope missing: `403 missing_scope`, naming the smallest scope that would do
5. target absent or not yours: `404 not_found`
6. body or query malformed: `400 invalid_request` with `field`
7. state or capacity: `409`, `413`, `429`

Lookup (5) comes before validation (6). The other order lets a client tell a
server that exists from one that does not by sending a malformed body to
both.

**Two ways to wait, and which route uses which:**

| Pattern | Used by | Why this one |
| --- | --- | --- |
| `428 waiting_for_person`, ask the same request again | `GET` routes that hand out a secret | The asker is often gone when the person answers: switching to the OpenPtl window closes the extension popup. The pending yes is keyed by (key, item) and holds for a short while, as `approval.rs` does today. |
| `202` with an operation | every `POST` with an effect | Asking the same `POST` again cannot be told from asking twice. The operation id is what makes "the same request" a fact. |

A `GET` never creates anything. A `POST` that needs the person never blocks.

**Status codes.** Existing: 200, 400, 401, 403, 404, 423, 428. Added:

| Code | When |
| --- | --- |
| 202 | an operation was created; read `state`, it may already be terminal |
| 409 | the request is well-formed and the state is wrong: `wrong_offset`, `not_ready`, `incomplete`, `session_busy`, `not_in_session`, `protocol_not_enabled` |
| 413 | `too_large`: a chunk over `chunk_max`, a command over 8 KiB |
| 429 | `too_many_sessions`, `too_many_operations`, `too_many_calls` |
| 502 | `remote_error`: the server answered and refused, on a synchronous route |
| 504 | `server_timeout`: the server did not answer a synchronous route in time |

**The remote server's refusals never borrow our codes.** "Permission denied"
from the server is `502 remote_error` with `remote: "permission_denied"`,
never `403`. Otherwise a client cannot tell "OpenPtl said no" from "the
server said no", and only one of those is solved by asking the person for a
scope. `remote` is a code mapped from the SFTP status; the server's free text
is not forwarded.

## 3. The route tree

All under `/v1`. "Asks" is `always` (class 2, whatever the scope), `release`
(asked when the server is released with `ask_every_command`, shown in the
block otherwise) or `-`.

### 3.1 Vaults and the application itself

| Method | Path | Scope | Asks | Request | Response | Errors |
| --- | --- | --- | --- | --- | --- | --- |
| GET | `/vaults` | `sites.list` | - | - | `{ vaults: [{ id, label }] }` | 401 403 423 |
| POST | `/vaults/lock` | none, known key | - | - | `{ locked: true }` | 401 |
| GET | `/apps/me` | none, known key | - | - | `{ label, kind, scopes, servers: [{ connection, ask_every_command }], vault: { id, label }, limits }` | 401 423 |
| any | `/app-register`, `/app-update` | - | - | - | - | 403 `register_in_window_only` |

Two changes here. `lock` should require a known key: it needs no scope, but
today it does not look at the caller at all, and with this proposal a lock
tears down every other application's sessions and transfers. `apps/me` gains
`vault` (the open one only, which the application is already authorized in)
and `limits`, so a client reads `chunk_max` and `wait_max` instead of
hard-coding them.

### 3.2 Websites

The first two rows exist. The rest give `sites.fill` and `sites.write`
routes to stand on; they are not the focus of this proposal and are here so
the table is complete.

| Method | Path | Scope | Asks | Request | Response | Errors |
| --- | --- | --- | --- | --- | --- | --- |
| GET | `/websites` | `sites.list` | - | query `origin?` | `{ logins: [{ id, title, username, sites, has_code }] }` | 401 403 423 |
| GET | `/websites/{id}/secret` | `sites.fill` | `SecretBurst`, and a login of another site | query `origin` | `{ username, password }` | 404 428 |
| GET | `/websites/{id}/code` | `sites.fill` | as above | query `origin` | `{ code, remaining_seconds }`, never the seed | 404 428 |
| POST | `/websites` | `sites.write` | - | the draft | `{ id }` | 400 |
| POST | `/websites/{id}` | `sites.write` | - | fields to change; absent stays | `{ id }` | 400 404 |
| DELETE | `/websites/{id}` | `sites.write` | - | - | `{}` (to the bin) | 404 |

`passkeys.use` has no route yet either. Signing with user verification is a
`POST` that waits for the master password in the window, so by rule 2 it is
an operation (`POST /passkeys/{id}/assert` answering 202). I did not design
that area.

### 3.3 Connections

| Method | Path | Scope | Asks | Request | Response | Errors |
| --- | --- | --- | --- | --- | --- | --- |
| GET | `/connections` | `servers.read` | - | - | `{ connections: [{ id, name, protocols, ask_every_command }] }`, released ones only, no address | 401 403 423 |
| POST | `/connections/{id}/connect` | `servers.read` | **always** (`Connect`, then `NewHostKey` if the key is new) | `{ use?: ["commands", "files"] }` | 202 `{ operation }`, result `{ session }` | 403 404 409 429 |
| GET | `/connections/tree` | `servers.organize` | - | - | folders and every connection: `{ id, name, address, port, username, group, protocols, has_credential }` | 401 403 423 |
| POST | `/connections/changes` | `servers.organize` | **always** (`Organize`), the exact list | `{ changes: [ … ] }` | 202 `{ operation }`, result `{ applied, created: [id] }` | 400 403 |

`connect` changes from "428, always" to "202, always". It keeps the name
already published. `use` omitted means everything the grant and the
connection's protocols allow; asking for `commands` without `servers.use` is
`403 missing_scope`, asking for something the connection's protocols do not
include is `409 protocol_not_enabled`.

`changes` takes a batch because every batch is one question in the window.
The proposal is recomputed after the yes and must be identical, as
`manage.rs` does today. A change never carries a secret, and creating a
connection does not release it to its creator (see 9.6).

### 3.4 Sessions and commands

| Method | Path | Scope | Asks | Request | Response | Errors |
| --- | --- | --- | --- | --- | --- | --- |
| GET | `/sessions` | `servers.read` | - | - | `{ sessions: [session] }`, this channel's only | 401 403 423 |
| GET | `/sessions/{sid}` | `servers.read` | - | - | `{ session }` | 404 |
| DELETE | `/sessions/{sid}` | `servers.read` | - | - | `{}`; ends its operations too | 404 |
| POST | `/sessions/{sid}/exec` | `servers.use` | release | `{ command, timeout_seconds? }` | 202 `{ operation }`, result `{ exit_code }` | 403 404 409 `session_busy` or `not_in_session`, 413 |

```
session = { id, connection, commands: bool, files: "none" | "read" | "write",
            ask_every_command: bool, opened_at }
```

### 3.5 Files

The remote path travels in the query or the body, never in the route. Paths
are absolute; `GET /files` with no `path` answers the start directory, and
every reply carries the resolved `path`.

| Method | Path | Scope | Asks | Request | Response | Errors |
| --- | --- | --- | --- | --- | --- | --- |
| GET | `/sessions/{sid}/files` | `servers.read` | - | query `path?`, `after?`, `limit?` | `{ path, entries: [entry], next }` | 404 409 502 504 |
| GET | `/sessions/{sid}/files/stat` | `servers.read` | - | query `path` | `{ entry }` | 404 409 502 504 |
| POST | `/sessions/{sid}/files/download` | `servers.read` | release | `{ path }` | 202 `{ operation }`; while `running`: `{ size, modified }` | 404 409 429 |
| POST | `/sessions/{sid}/files/upload` | `servers.use` | release | `{ path, size, overwrite?, sha256?, mode?, source_name? }` | 202 `{ operation }`, result `{ path, size, sha256 }` | 403 404 409 429 |
| POST | `/sessions/{sid}/files/mkdir` | `servers.use` | release | `{ path }` | 202 `{ operation }` | 403 404 409 |
| POST | `/sessions/{sid}/files/rename` | `servers.use` | release | `{ from, to, overwrite? }` | 202 `{ operation }` | 403 404 409 |
| POST | `/sessions/{sid}/files/delete` | `servers.use` | release | `{ path }` | 202 `{ operation }` | 403 404 409 |

```
entry = { name, kind: "file" | "dir" | "link" | "other", size, modified, mode, target? }
```

Listing pages by name: `after` is the last name seen, order is bytewise.
There is no server-side cursor, so there is no directory handle to leak when
a client walks away mid-listing.

`delete` removes a file or an **empty** directory. There is no recursive
delete: it would be a walk OpenPtl performs on the application's word,
following whatever the server lists. An application with commands writes
`rm -r` and the person reads it.

List and stat are never asked, even with `ask_every_command`. The connect
dialog already said this session may read files, and one question per
directory is how a person learns to click yes without reading. They are
shown in the block. This is a judgment call; see 10.3.

### 3.6 Operations

| Method | Path | Scope | Request | Response | Errors |
| --- | --- | --- | --- | --- | --- |
| GET | `/operations/{op}` | that of the route that created it | query `cursor?`, `wait?` (0 to 30), `encoding?` | `{ operation, output? }` | 404 |
| DELETE | `/operations/{op}` | same | - | `{}` | 404 |
| PUT | `/operations/{op}/data` | `servers.use` | query `offset`; body `{ data }` (base64) | `{ received }` | 404, 409 `wrong_offset` or `not_ready` (both carry `received`), 413 |
| GET | `/operations/{op}/data` | `servers.read` | query `offset`, `limit?` | `{ offset, data, eof }` | 404, 409 `not_ready`, 502 |
| POST | `/operations/{op}/commit` | `servers.use` | - | `{ operation }` | 404, 409 `incomplete` (carries `received`) |

The scope is checked again on every call, and so is the release. Removing a
scope stops a transfer at its next chunk without anyone having to hang up.

## 4. The operation

```
operation = {
  id, kind, session?,
  state:  "pending" | "waiting_for_person" | "running" | "done" | "failed",
  asking: "connect" | "host_key" | "command" | "transfer" | "change",   only while waiting
  error:  …, remote?: …,                                                only when failed
  result: { … },                                                        only when done
  received?, size?,                                                     transfers
  cursor
}
```

| `kind` | Created by | `running` means | `result` |
| --- | --- | --- | --- |
| `connect` | `POST /connections/{id}/connect` | reaching the server, authenticating | `{ session }` |
| `exec` | `POST /sessions/{sid}/exec` | the command runs | `{ exit_code }` |
| `upload` | `POST …/files/upload` | chunks are accepted | `{ path, size, sha256 }` |
| `download` | `POST …/files/download` | the file is open; ranges are served | `{ served }` |
| `change` | `mkdir`, `rename`, `delete` | the request is at the server | `{}` |
| `organize` | `POST /connections/changes` | applying | `{ applied, created }` |

`error` values: `refused`, `approval_timeout`, `cancelled`, `timeout`,
`session_closed`, `connection_lost`, `unreachable`, `auth_failed`,
`host_key_changed`, `changed`, `already_exists`, `abandoned`,
`integrity_mismatch`, `remote_error`.

`done` for a command means it exited on its own, with any exit code: a
non-zero exit is a result, not a failure of the operation. `timeout`,
`cancelled` and `connection_lost` are `failed`, and carry
`may_still_run: true`, because the server is asked to end the command and
many ignore it.

`refused` says nothing more. `host_key_changed` is terminal and can never be
turned into a question: a host whose key changed must never look like a new
one. `changed` is today's "the user changed this server, connect again".

**The approved thing is the operation, frozen at the `POST`.** Nothing about
it can be altered afterwards, so what the person read is what runs. The
command text is executed byte for byte: there is no `cwd` field for OpenPtl
to splice into a shell line, because quoting done on the person's behalf is
text they did not read.

### 4.1 Reading: the long-poll

`GET /operations/{op}?cursor=C&wait=20` answers immediately if anything
changed since `C` (or no cursor was sent), otherwise holds for up to `wait`
seconds and then answers with the same cursor. For a command, the reply
carries the new output:

```
output = { chunks: [{ stream: "stdout" | "stderr", text }], skipped, more }
```

One cursor over both streams, so the order they were interleaved in
survives; two byte offsets could not say which came first. `encoding=base64`
swaps `text` for `data` when the bytes matter; the default is lossy UTF-8,
holding back a split character until its rest arrives. State and output come
in one reply so "it finished" and "this is all of it" are never two reads
with a gap between.

A parked wait wakes at once when the vault locks (answering 423), when the
application is forgotten (401), or when the session is cut (200 with a
terminal operation).

**Output is a bounded window, and loss is stated.** The server keeps the
last 1 MiB per operation. A reader that fell behind gets `skipped: <bytes>`
and continues from the oldest byte kept. The alternative is to stop reading
the SSH channel until the client catches up, which lets a client that stops
polling freeze a remote process holding a lock, and stalls the person's own
live view. A command whose whole output matters writes it to a file, and the
file is downloaded. Today's behaviour is already lossy (64 KiB, head and
tail), so nothing is taken away.

**The poll is the activity.** A long-poll postpones the inactivity clock; an
operation nobody polls postpones nothing. Abandoned work therefore cannot
keep the vault open, and the standby ceiling stays the person's alone.

### 4.2 Why not the alternatives

**A blocking call** (today's `connect` and `execute`) is the simplest and
fails three ways: the client's own timeout is shorter than a person's minute
plus a ten-minute command; giving up on the wait kills the work; and a lost
reply loses the result with no way to ask again.

**Server push** has the best latency and I argue against it:

- The writer in `agent/server.rs` is an unbounded queue. Pushed output to a
  client that is not reading grows without limit inside the process that
  holds the master key. A bounded queue has to drop, and recovering from a
  drop needs a cursor and a read route, which is this design with a second
  mechanism on top.
- MCP cannot deliver a push to the model. The bridge would buffer it and
  offer a tool to read the buffer: polling, one layer further out.
- It is a second message shape on two transports, one of them implemented
  twice (`browser_channel.rs` and `extension/src/link/`, which "must stay in
  step").
- The one consumer that needs output as it happens is the person, and they
  already have it in the block.

A parked long-poll answers on the first byte, so the latency lost is one
round trip on a local pipe. If push is ever wanted it should be a hint with
no payload ("operation X changed"), after which the client does the same
`GET`. That can be added without touching anything here.

**Polling without waiting** costs a busy loop or a visible delay. `wait`
removes both for the price of one parked call per watched operation, out of
16.

## 5. SSH: the shape, and what is not offered

Open with `connect`, run with `exec`, read with the operation, interrupt with
`DELETE /operations/{op}`, close with `DELETE /sessions/{sid}`.

Three things change from today's one-shot `execute`: output is readable
while the command runs; giving up on a wait no longer interrupts the
command; and the result survives a slow client, for five minutes.

What does not change, deliberately:

- **Each command starts from scratch**, on its own channel. A persistent
  shell carries state the window never showed: a directory, an alias, a
  half-open heredoc. The person would approve `rm -rf *` without knowing
  where.
- **No interactive shell, no PTY, no stdin.** Ask-every-command cannot be
  enforced over keystrokes, and input fed to a command is content nobody
  approved. A file goes through upload, where it has a name and a size.
- **One command at a time per session** (`409 session_busy`). The block is
  one screen, and two commands interleaved on it are something the person
  cannot follow.
- **`timeout_seconds` stays 1 to 600, default 60.** Raising the ceiling is
  now possible, since output no longer waits for the end. I would leave it
  until someone needs it.

**Every session has a block**, files-only ones included. It shows each
command, each listing, each transfer with path, size and direction. Closing
the block, its tab or its window cuts the session, as `agent_blocks.rs` does
today. Transfers go to the in-memory activity with path, size and hash, and
to the journal only as "a file was sent to <server>": paths are content.

## 6. SFTP: transfers

### 6.1 Where the bytes are

**OpenPtl never opens a file on this computer because an application named
it.** Bytes arrive and leave as chunks on the channel; where they come from
or land locally is the client's business.

The reason is not exfiltration of local files: a local process of the same
user reads them without our help. It is that the application process would
be opening paths chosen by someone else with its own authority. A source of
`\\host\share\x` makes Windows authenticate to that host; a destination in
the startup folder is code execution; and every later bug in path handling
would be a bug in the process holding the master key. The bridge
(`openptl mcp`) is a separate process with no vault, started by the AI
client, and that is where local reading and writing belong.

So `source_name` on an upload is the client's word. The dialog shows it
labelled as such, the way the application name is treated today ("nothing
guarantees it is true"). What the dialog can state as fact: the server, the
destination path (rendered with invisible and bidi characters spelled out,
like `visible_command`), the size, and whether a file is already there.

**Nothing is staged on this computer.** A chunk goes to the server as it
arrives. Chunks sent before the yes are refused (`409 not_ready`), because
accepting them would mean buffering an unapproved file in memory or on disk.

### 6.2 Upload

```
POST /sessions/{sid}/files/upload   { path, size, overwrite, sha256? }   -> 202 pending
   (OpenPtl checks the destination; asks if the release says so)         -> running
PUT  /operations/{op}/data?offset=0       { data }   -> { received: 32768 }
PUT  /operations/{op}/data?offset=32768   { data }   -> { received: 65536 }
…
POST /operations/{op}/commit                          -> done { path, size, sha256 }
```

- **Sequential, by byte offset.** The only state a client needs to resume
  within a channel is one number, and the hash is computed as bytes pass.
- **`size` is declared first and enforced.** The dialog shows it, and the
  application cannot send more than the person saw.
- **A temporary name, then a rename.** Data goes to
  `.<name>.<op>.openptl-part` beside the destination and is renamed into
  place by `commit`. An upload that dies never leaves half a file under the
  real name. Replacing reuses the move-aside of `sftp_replace.rs` where the
  server has no atomic rename.
- **`overwrite` is false unless sent.** An existing destination fails the
  operation with `already_exists` before the person is asked. With
  `overwrite`, the dialog says a file is being replaced.
- **`sha256`, when declared, is checked at commit**; a mismatch discards the
  temporary file. The reply always carries the hash of what was sent. It
  vouches for what crossed the channel, not for the server's disk: reading
  300 MB back would double the transfer.
- **`chunk_max` is 32 KiB of raw bytes**, read from `/apps/me`. Base64 makes
  it about 43 KiB; the encrypted channel wraps that in base64 once more
  (about 57 KiB), and it
  still fits the 64 KiB frame. 300 MB is about 9,600 round trips.

| Case | Answer |
| --- | --- |
| `offset` equals `received` | written; new `received` |
| chunk lies wholly below `received` (a duplicate) | 200 with the current `received`; nothing is written and nothing compared |
| anything else (a gap, a partial overlap) | `409 wrong_offset` with `received`; the client continues from there |
| second chunk sent before the first is acknowledged | resolves itself as `wrong_offset`; pipelining is not supported |
| `commit` with `received` below `size` | `409 incomplete`; the operation stays `running` |

A duplicate is not compared with what was written, because the earlier bytes
are no longer here. The hash at commit is what covers content.

The cost of this shape is one round trip per 32 KiB. On a local pipe I
expect the SSH link to be the bottleneck, but I have not measured it. If it
is too slow, raise `chunk_max` (which means raising the frame ceiling on
both transports) before adding pipelining.

### 6.3 Download

```
POST /sessions/{sid}/files/download   { path }        -> 202, then running { size, modified }
GET  /operations/{op}/data?offset=0&limit=32768       -> { offset, data, eof: false }
…
DELETE /operations/{op}                                -> closes it
```

The file is opened **before** the person is asked and read through that same
handle after, so what was approved is the file that is read, whatever
happens to the name in between. Reads are by offset and may start anywhere:
the tail of a log does not cost the whole log. A repeated read returns the
same bytes; there is no duplicate case.

A download has no commit. It ends when the client deletes it or when 60
seconds pass with no read, and both are `done`.

### 6.4 Reconnect, and abandonment

**Reconnect: nothing survives the channel.** A new channel starts empty, the
old ids answer 404, and an interrupted upload starts again from zero.

This is today's rule ("a bridge that leaves takes its requests and
connections with it") and I would keep it for v1. Resuming needs a session
that uses a stored credential to stay alive with nobody attached, and to be
handed to whoever next presents the key. On the stdio path nothing proves
possession of a key yet (9.5). It also buys something: on a live channel
messages are ordered and delivered once (the encrypted channel's counters
refuse repetition, omission and reordering), so a `POST` whose reply never
arrived can only mean the channel died and everything it started is gone.
That is why no route needs an idempotency key.

The price is real: a 300 MB upload at 90% restarts if the bridge crashes.
The chunk routes are already offset-addressed and repeatable, so a grace
period ("the same key may re-attach for 30 seconds") can be added later with
no change to the wire. I would wait to see whether it happens in practice.

| What happens | Sessions | Operations | Upload in progress | The client sees |
| --- | --- | --- | --- | --- |
| Vault locks (button, inactivity, ceiling) | all cut | all dropped | temporary file removed, best effort | 423 on everything, parked waits included; old ids are 404 after unlock |
| Person closes the block, tab or window | that one cut | fail `session_closed` | removed | terminal operation; session 404 |
| Scope removed, server unreleased or edited, application forgotten | cut | fail | removed | 403, 404 or 401 at the next call |
| Channel closes | this channel's cut | dropped | removed | nothing; the next channel starts empty |
| `DELETE /operations/{op}` | - | `cancelled`; a pending question leaves the screen | removed | 200 |
| Person says no | kept | fail `refused` | - | terminal operation |
| No answer in 2 minutes | kept | fail `approval_timeout` | - | terminal operation |
| No chunk for 60 s | kept | fail `abandoned` | removed | terminal operation |
| SSH link drops | cut | fail `connection_lost` | **may remain**; the server is unreachable | terminal operation |
| Finished and never read | - | forgotten after 5 minutes | - | 404 |

Two honest limits. A command that was cut may keep running on the server,
and the reply says so. A temporary upload file can be left behind when the
link dies before it is removed; its name is recognisable and the block says
which one.

## 7. Scopes

**Proposed catalogue: seven.** Today's six, plus one.

| Scope | Label | Caution |
| --- | --- | --- |
| `servers.read` (new) | See and download files on released servers | Reaches every file the server account can read, including keys and settings kept there. Cannot run commands or change anything. |
| `servers.use` (reworded) | Connect to released servers, run commands and change files | Applies only to the servers you release, one by one. |

`servers.use` covers `servers.read`: a route asking for the smaller is
satisfied by the larger, written in one table in `permissions.rs`. The
release list (`App::server`) applies to both.

**Do files need their own scope? One of them does.** A scope is a ceiling,
so count the ceilings:

- Commands: everything the account can do.
- Writing files: everything the account can do. `authorized_keys`, a shell
  profile, a cron file: a written file is a command that runs later.
- Reading files: everything the account can read, and nothing changes.

Two ceilings, so two scopes. Reading is separable because SFTP's verbs are
typed and we choose which ones we send. That is the difference from
commands, where the project already concluded there is no read-only mode
because filtering cannot guarantee one. `servers.read` is that read-only
mode: an AI that may look at a server and not touch it.

**Is writing separable from reading? From reading, yes. From commands, no.**
A `files.write` scope would name the same ceiling as `servers.use` under a
milder word, and a person would grant "upload files" more readily than "run
commands" while handing over the same thing. That is the list that reads as
fine-grained and is not.

Where the argument is weakest: on a chrooted, SFTP-only account, writing
really is only writing, and there the `servers.use` label warns of more than
is true. A deploy tool that only uploads will have to ask for a scope that
says "run commands". I prefer warning too much to promising a limit the
server does not keep, but it is a real cost.

A connection whose protocols do not include SSH gets a session with
`commands: false` whatever the scope. That limit comes from what we send,
not from the server, and the documentation should say so.

**Existing grants.** An application that already holds `servers.use` gains
the typed file routes without being asked again. Its ceiling does not move
(it could already `cat` in both directions), which is why I think this is
acceptable; the label has to be reworded in the same release.

**Not proposed, and likely to be asked for:** a per-server limit ("commands
on staging, read-only on production"). That is where granularity would
actually matter. `AppServer` is JSON with defaults, so a `read_only` flag can
be added later with no route change, because the session already reports
what it may do.

**Also not proposed: a path fence** ("only under `/srv/app`"). Symlinks make
a path check a suggestion unless every component is resolved on every call,
and it is still a race. If it ever exists it must be described as a
convenience, not a boundary.

Naming: `servers.read` keeps the prefix that says "the release list
applies". `files.read` is the alternative and reads as local files. Cheap to
change now, impossible after it ships.

## 8. The three classes after this proposal

### 8.1 Always asked

No new variant. Two existing ones do more work:

- **`Connect`** covers opening any session, and the dialog names what it may
  do: run commands, read files, change files. The set is frozen at the yes.
  A session never gains a capability; wanting one means connecting again
  and being asked again. Without that, a session approved as "read files"
  could become a shell after a scope change the person made for another
  reason.
- **`NewHostKey`** is reached from inside a connect operation
  (`asking: "host_key"`). An application cannot pre-accept a fingerprint.
- **`Organize`** is reached through `POST /connections/changes`.

### 8.2 Upload and download: asked per the release, not always

| Operation | Released with `ask_every_command` | Released without |
| --- | --- | --- |
| list, stat | shown | shown |
| download | asked: server, path, size, "handed to <application>" | shown |
| upload | asked: server, destination, size, new or replacing, declared source | shown |
| mkdir, rename, delete | asked: the exact paths | shown |
| exec | asked: the command | shown |

**Why not always:** an application released without per-command questions
already moves any bytes in either direction, with `cat` and a redirect. A
question on the typed route and none on the untyped one stops nobody. It
pushes the application to the route where the person sees less (a base64
blob in a command instead of a path and a size), and it teaches the person
that the questions are noise. It is the read-only-mode argument again: a
barrier that picking another verb gets around is not a barrier.

Class 2 is for what a wrong answer cannot take back *beyond what was already
conceded*. Releasing a server without questions conceded the server.

What does not change either way: every transfer is on the block and in the
activity list, with path, size, direction and hash.

**"Allow all" never grants more than the kind being looked at.** Today it
frees the rest of the connection. With three kinds of question it should
free reads when answered on a download; reads and file changes when answered
on an upload, a rename or a delete; and everything when answered on a
command. A yes given while looking at a log download must not release
commands.

**If you would rather ask more**, the cheapest strict variant is: file
changes (upload, rename, delete) always ask, on sessions that have no
commands. That is the one place where there is no other verb to go around
the question. I left it out because the person chose that release for that
server, but it is a defensible line and costs one branch.

One risk worth writing in the consent text rather than hiding: with commands
or file writes, an application can plant its own key on the server and from
then on reach it without OpenPtl, with no window and no block, surviving
"cut access". No route design prevents that. Looking for `authorized_keys`
in a path is defeated by a rename.

### 8.3 Never served, additions

- **a file on this computer, read or written by OpenPtl at an application's
  request** (6.1);
- overriding a changed host key;
- an interactive shell or input to a command (not a secret, but a route that
  must not appear: it dissolves per-command approval).

## 9. What I would push back on

1. **"Design what happens on reconnect"** reads as "design resumption". I
   propose that nothing resumes in v1, and say what that costs (6.4).
2. **"Which new operations must be always-asked"** presumes some are. For
   transfers I argue none (8.2), and put the strictness in what a session
   may do and in what OpenPtl will never open.
3. **`POST /vaults/lock` with no caller check** was harmless when locking
   took nothing away. Here it cancels other applications' transfers. It
   should need a known key.
4. **`GET /vaults` behind `sites.list`** leaves a servers-only application
   unable to say which vault is open, and nudges it to ask for a scope about
   logins to find out. `vault` on `/apps/me` solves that without widening
   the list.
5. **Identity on stdio.** "Identity is the caller's public key" holds on the
   browser channel, which proves possession. The agent pipe has no key
   today: any process of the user opens it. The `servers.*` routes need a
   pairing for the bridge before they mean anything there, and wherever the
   bridge keeps its key, another process of the same user can read it. That
   is the stated limit (continuity, not identity), but it should be decided
   before the MCP rewrite, not during it.
6. **"Create an SFTP connection and send a file to it"**, if it means
   creating the *profile*: a change carries no secret, and a new connection
   is not released to its creator, so the application cannot connect to
   what it just made. I would keep it that way. Releasing a server is
   widening a grant, and letting an application ask for it is `app-update`
   by another name. The person adds the credential and releases it in the
   window; the reply to the change says `released: false`.
7. **Swagger.** The original idea had `openptl/swagger`. A served UI is
   rightly refused, but a static OpenAPI file in the repository, checked by
   a test against the route table, gives third parties the same thing with
   nothing served. Worth doing once the table settles.
8. **Tokens with an expiry**, from the original idea, were replaced by the
   key, and rightly. The one property lost is that a grant lapses. `App`
   already has `last_seen_at`; a grant unused for 90 days could ask again.
   Not a route question, but this is where it would otherwise be forgotten.

## 10. Where I am unsure

1. **Dropping output versus holding the remote command back** (4.1). I chose
   dropping. If a real client needs complete output of a long command and
   cannot write it to a file first, this is the decision to revisit.
2. **Throughput of 32 KiB chunks** (6.2). Reasoned, not measured.
3. **List and stat never asked** (3.5). The alternative, asking for the
   first listing of each session, is cheap and may be what a careful person
   expects from "ask every time".
4. **No scope for writing files alone** (7). Right by the ceiling argument,
   and awkward for upload-only tools.
5. **`pending` as a fifth state** exists only for the short check before an
   upload asks. It could be folded into `running` at the cost of `running`
   not always meaning "send chunks now".
6. **File names that are not UTF-8.** SFTP names are bytes. A lossy `name`
   cannot be sent back to address the file. Either such entries carry a
   base64 form as well, or they are listed and cannot be touched. I have not
   picked.
7. **Merged vaults.** If two vaults are ever shown as one, items need a
   `vault` field. Adding it later is compatible; assuming ids are unique
   across vaults is not something I checked.

## 11. How the MCP bridge would use this

Not part of the contract; included to show the brief's case works.

| Tool | Routes |
| --- | --- |
| `list_servers` | `GET /connections` |
| `connect` | `POST …/connect`, then waits on the operation |
| `execute` | `POST …/exec`, waits up to its own budget, returns output so far and the operation id if still running |
| `read_output`, `interrupt` | `GET` and `DELETE /operations/{op}` |
| `list_files`, `stat_file` | the two `GET …/files` routes |
| `upload_file(local_path or content, remote_path)` | `upload`, a loop of `PUT`, `commit`; the bridge reads the local file |
| `download_file(remote_path, local_path)` | `download`, a loop of `GET …/data`; the bridge writes the local file |
| `read_file(remote_path, max_bytes)` | `download` with one ranged read, for a small text file the model should see |
| `make_directory`, `rename_file`, `delete_file` | the three `POST` routes |
| `disconnect` | `DELETE /sessions/{sid}` |

The model never sees base64 and never holds 300 MB. A tool that would
outlast the client's timeout returns "still waiting for the person" with the
operation id instead of failing, which today's two-minute blocking `connect`
cannot do. When the AI client cancels a tool call, the bridge sends
`DELETE /operations/{op}`: pressing stop is meant to stop the command.

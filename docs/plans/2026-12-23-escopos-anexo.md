# OpenPtl scopes: one catalogue for every resource (proposal)

Status: proposal for review. Nothing in the repository was changed.
Builds on section 10 of `docs/plans/2026-12-22-api-de-aplicacoes.md` and
applies its method to the rest of the product. Written against
`src/permissions.rs`, `src/libs/models/apps.rs`, `src/libs/vault/apps.rs`,
`src/http/`, `src/backend/` and the models as they are on `main`.

It also folds in the decision that arrived while it was being written:
**SSH becomes interactive.** An application may press keys and click in a
terminal. That overturns "SSH stays discrete" from the route proposal; 3.3
designs it and says what it costs.

## 0. The decisions, first

1. **34 scopes over 11 resources**, replacing six over three. The list is
   longer because it covers almost four times the product, not because it
   slices finer: outside `connections` it is 21 scopes over 10 resources,
   the two per resource it always was.
2. **Only leaves are granted.** `connections.sftp` is a heading on the
   consent screen, never an id in `apps.bin`. A parent that implied its
   children would hand every holder the leaf added next year.
3. **One implication in the whole catalogue:** `connections.ssh.exec` covers
   the four `connections.sftp.*` leaves. Nothing else covers anything.
4. **Narrowing lives in grant rows, for two resources:** connections (nine
   scopes) and notes (two). Not logins, not passkeys, not folders. Per vault
   needs no row: `apps.bin` is already one file per vault.
5. **A row is only ever written by the person, in the window.** Nothing is
   born released, to its creator or to anyone.
6. **Interaction is typed events, never bytes.** A key is a name from a
   fixed table, a click is a cell and a button, text is a string shown as a
   string. OpenPtl encodes all three. No route takes raw input for a
   session, and that goes on the never-served list, because it is the one
   condition the interactive leaves stand on.
7. **`keypress` and `pointer` are switches on `exec`, not smaller
   ceilings.** A terminal is a shell, so it needs `exec`. What the two
   leaves decide is whether an application that already runs commands may
   also work in a way the person follows by watching instead of reading.
   Their value is the grant *without* them: commands on production, one
   readable line at a time.
8. **Two resources get no scope at all** (applications, update) **and three
   get a read scope and no write** (settings, sync, logs). "Permissions for
   every resource" is honoured as a row in a table for every resource; for
   some the row says *never*.
9. **16 scopes have a route that exists or is already planned.** The other
   18 are names fixed now so they are consistent later; each enters
   `CATALOGUE` in the commit that adds its first route, not before.
10. **Seven of the 34 grant nothing but the right to raise a question.**
    That is by design and the consent screen says so.

Section 8 lists what I refused although it was asked for, what I conceded
against my own earlier position, and seven things in today's code this pass
found to be untrue or open.

## 1. The test a split has to pass

Section 10 of the plan gave the method. Stated as three questions, all of
which need a yes:

1. **Is the reach different?** Two verbs that reach the same thing get one
   scope, whatever they are called.
2. **Can we enforce it?** The verb is typed and we choose whether to send
   it. A limit that depends on reading a string the server interprets is
   not a limit (`connections.ssh.read`).
3. **Would some client plausibly want one without the other?** A split
   nobody would ever ask for separately is a line the person learns to
   skip.

Failing (1) merges. Failing (2) means no scope: either the thing is class 3
or the label would be a lie. Failing only (3) is marked **thin** below, so
you can cut it knowing what you lose.

One rule about wording, which section 10 used without naming: **a leaf is
named for the narrowest thing that is true.** `known-hosts.revoke`, not
`known-hosts.write`. A bigger verb added later then needs a new id and a new
yes, instead of arriving inside a word the person already agreed to.

## 2. Naming

```
<resource>.<leaf>                      vaults.list, websites.fill
connections.<protocol>.<leaf>          connections.sftp.read
```

- **Depth is two.** Three only under `connections`, where the middle
  segment is a protocol. The connection editor already has protocol tabs
  with "room for more"; a third protocol gets its own segment and its own
  leaves without touching an existing id. Never four:
  `connections.ssh.pointer.move` is refused on depth as well as on merit
  (3.3).
- **Dot separates levels; a hyphen joins words inside one segment**
  (`known-hosts`). No underscore, no uppercase. The pattern is
  `[a-z]+(-[a-z]+)*` per segment and a test holds it.
- **The root is the word the product and the route already use**, plural
  where the product says it in the plural. Where a route area exists the
  two are the same word. That is the argument that renamed `servers`, and
  it applies once more: the route is `/v1/websites` and the scope is
  `sites.*`. I rename it to `websites.*` in the same migration. Cheap now,
  impossible after it ships; if you would rather keep `sites`, nothing else
  in this document depends on it.
- **The leaf names the one thing it does.** Three have a fixed meaning
  everywhere: `list` is names and never content, `read` is content and
  never a stored secret, `write` is create, change and delete. Every other
  leaf is specific: `exec`, `keypress`, `fill`, `revoke`.
- **A parent is never a scope.** No id may be a prefix of another id, and a
  test holds that too. Ticking a heading on the consent screen ticks its
  leaves, visibly, and writes N lines. It is a way to fill the form, the
  same answer section 10.4 gave to "global".

Why leaves only: the refused global release was refused because it reaches
instances that do not exist yet. A parent that implies its children reaches
*scopes* that do not exist yet. Adding a leaf under `connections.sftp` must
not hand it to everyone who once agreed to `connections.sftp`.

## 3. The catalogue, resource by resource

For each: the ceilings that exist, the ids with the exact label and fine
print, what always asks, what is never served, and whether a grant row
narrows it. "v1" marks a scope whose route exists or is in the approved
plan; "later" is a name reserved for when its route is written.

"Asks" in the tables: `-` covered by the grant; `release` follows the
connection's `ask_every_command`; `always` is class 2.

### 3.1 Vaults

**Ceilings.** Two. Knowing the names of the *other* vaults (a vault label is
usually a client's or an employer's name). And being allowed to interrupt
the person to ask for more unlocked time. Everything else about a vault is
either free or never.

| Scope | Label | Fine print | Asks | |
| --- | --- | --- | --- | --- |
| `vaults.list` | See the names of your vaults | A vault's name is often a client's or an employer's. | - | v1 |
| `vaults.extend` | Ask you to keep the vault open longer | It can only ask. You answer in the window every time. | always | later |

**Free to any known key:** locking; and in `/apps/me`, the open vault's id
and label and when each of the two clocks will lock it. An application that
may work in a vault may know which one it is and how long it has.

**`vaults.switch` is not a scope**, although it was on the list. Switching
is locking (free) plus pointing the unlock screen at a vault the caller can
name (`vaults.list`). It reaches nothing those two do not. If it is ever
served it is served under `vaults.list`.

**Never served, with the reason for each addition:**

- creating a vault, changing the master password, enabling or disabling the
  Ledger or recovery: each of them moves the master password or what
  replaces it, and that never crosses an application;
- deleting a vault: no bin, one wrong yes loses everything, and an
  application is only ever authorized *inside* one vault;
- a vault's label, icon or colour: they are what the unlock screen shows,
  and an application that could change them could dress one vault as
  another at the moment the master password is typed;
- the length of either clock (`inactivity_lock_minutes`,
  `standby_lock_minutes`): they bound how long the master key stays in
  memory, and "only the person postpones" is worth nothing if a program
  sets the number.

**Narrowing.** Per vault, and it already exists: `apps.bin` lives inside the
vault directory, so a key approved in one vault is `unauthorized_app` in
the next. No row is needed and none should be added. `vaults.list` is the
one scope that looks past that wall, which is why it is its own line.

### 3.2 Connections

Profiles, folders, per-connection settings, algorithms, sessions, files,
terminals and tunnels. This is where most of the catalogue is, because it
is the one resource with two protocols and typed verbs under them.

**Ceilings and switches.** Thirteen lines where section 10.2 had five:

| Scope | Label | Fine print | Asks | |
| --- | --- | --- | --- | --- |
| `connections.list` | See which connections you released to it | Name and protocols only. Never the address. | - | v1, thin |
| `connections.read` | See every connection: name, address, username and folder | The whole map of your servers, released or not, with their tunnels and startup settings. Never a password or a key. | - | v1 |
| `connections.write` | Ask to create, change, move and delete connections and folders | Every change is shown to you first. Changing an address points a saved password at another host. | always | v1 |
| `connections.import` | Ask to import connections from Termius or MobaXterm on this computer | Brings their saved passwords and keys into your vault. The application does not see them. | always | v1 |
| `connections.automate` | Ask to set what a connection does by itself: startup command, environment, tunnels, proxy and algorithms | What is set here applies every time you open that connection, with nobody asking again. Only on the connections you release. | always | later |
| `connections.ssh.exec` | Run commands on the connections you release | Reaches everything the server account can do, its files included. | release | v1 |
| `connections.ssh.keypress` | Press keys in a terminal it opens on the connections you release | It works in a live shell: a key or a line acts on whatever is running there at that moment, another server included. You follow it by watching. | release | later |
| `connections.ssh.pointer` | Click and scroll in that terminal | Only when the program on screen asks for the mouse. A click lands where the screen is now, not where it was when the application looked. | release | later, thin |
| `connections.ssh.forward` | Ask to open tunnels through the connections you release | A tunnel lets programs on this computer reach the server's network, or lets the server reach this computer. | always | later |
| `connections.sftp.list` | See file and folder names on the connections you release | Names, sizes and dates of everything the server account can see. Not the contents. | - | v1 |
| `connections.sftp.read` | Download files from the connections you release | Reaches every file the server account can read, including keys and settings kept there. Changes nothing. | release | v1 |
| `connections.sftp.write` | Upload, rename and delete files on the connections you release | On a server that also gives a shell, a written file is a command that runs later. | release | v1 |
| `connections.sftp.chmod` | Change file permissions on the connections you release | Can make an uploaded file executable. | release | v1 |

What changed from section 10.2, and why:

- **`organize` splits into `read` and `write`**, the two names you asked
  for. They are two reaches: the map of the infrastructure, which changes
  nothing, and the power to repoint it. An inventory tool wants the first
  alone. Neither covers the other: `write` without `read` is "create, and
  touch only what it created", which is coherent and smaller.
- **`connections.sftp.list` is a third SFTP ceiling, and I was wrong to
  merge it.** I counted two (reading, writing) and refused `list-files`.
  Names without contents is a smaller reach than contents, `readdir` and
  `stat` are verbs we choose to send, and a disk-usage or "is the release
  there" check wants exactly that. `stat` goes here; a download reports the
  size of its one file under `read`.
- **`connections.sftp.chmod` is its own leaf, as you decided, and your
  reason is the right one:** SFTP has no shell beside it, so on an
  SFTP-only connection `chmod` is the step from data to program and
  deserves its own switch. One rule makes it true rather than decorative:
  **the upload route's `mode` is gated by it too.** Without this scope a
  file is created with no execute or setuid bits and `setstat` is refused;
  otherwise an application without `chmod` would simply upload the file
  already executable.
- **`connections.ssh` still has no read/write/create**, same reason as
  before. It gains three leaves that can be kept: `keypress` and `pointer`
  (3.3) and `forward`. A remote tunnel lets the *server* reach services on
  this computer, which no command run on the server can do; that is a
  ceiling `exec` does not have.
- **Folders get no scope of their own.** A folder holds a name and a
  position. Moving things between folders is `write`; seeing them is
  `read`. `connections.folders.*` would be two words for one reach.
- **Per-connection settings split by what they can do, not by which file
  they are in.** `connection_options.bin` holds two different things.
  Tuning (timeouts, keepalive, terminal type, compression, the SFTP
  display and transfer settings) can at worst break a connection and
  belongs to `write`. But `command_on_connect`, `environment`, `proxy`,
  `forwards`, `use_agent` and the algorithm lists make a connection *do*
  something on its own: run a command in the person's own session, route
  through a host the application chose, open a port, or change which host
  key type is expected, which can turn "the key changed" into "new host".
  A scope that let an application write those under the word "settings"
  would be `connections.ssh.exec` on every connection, released or not,
  with no block and no question at the moment it runs. So they are
  `connections.automate`: its own scope, always asked in its own dialog
  with the values spelled out the way `visible_command` does, and only on
  a connection whose row carries it.

**The one implication.** `connections.ssh.exec` covers `sftp.list`,
`sftp.read`, `sftp.write` and `sftp.chmod`. A shell does all four, always.
Without the rule, an application that holds commands is refused on the
typed file routes and goes to `cat` and `chmod` in a command line, which is
where the person sees less. `sftp.write` does **not** cover `sftp.read`: on
a chrooted account a write-only drop is a real, smaller grant, and nothing
pushes anyone to a worse route by keeping them apart. `exec` does not cover
`forward`, and it does not cover `keypress` or `pointer` either: those are
not smaller than `exec`, they are a different way of working that the
person switches on separately (3.3).

**Always asked:** `Connect` (any session, and the dialog names each thing
the session may do, a terminal included), `NewHostKey`, `Organize` (every
`write`, and every import as the exact list), plus two new entries:
`Automate` and `Tunnel`. A tunnel is asked every time and not "per the
release" because releasing a server conceded the server; a tunnel opens a
door on this computer, and it stays open after the question.

**Never served:**

- the password or private key a connection uses (existing);
- **which stored credential a connection uses.** It is the one write that
  sends a stored password to an address an application chose: create a
  connection to a host it controls, bind the production password, and wait
  for the person to open it and accept an unknown host as they always do
  for a new connection. The `Organize` list would be the only barrier and
  the person is trained to approve it. The person binds credentials in the
  window, as section 14 of the plan already assumed;
- reading back a proxy password or the *value* of an environment variable.
  `read` shows names; values are where people keep tokens;
- a tunnel bound to anything but loopback at an application's request: it
  hands the server's network to the whole LAN;
- overriding a changed host key; a local file named by the application
  (both from the route proposal);
- raw bytes for a session's input, and a stored credential typed into a
  terminal (both in 3.3);
- a MobaXterm file at a path the application names. Only the installed
  one: OpenPtl does not open a local path on an application's word.

**Narrowing: yes, and this is the resource it was designed for.** Section 4
has the row. Nine of the thirteen scopes may appear in a row (the four
`ssh.*`, the four `sftp.*`, `automate`); `list`, `read`, `write` and
`import` are about the inventory and are never narrowed. Per-folder release
is refused for the reason global was: it reaches connections that are moved
into the folder later.

Two things an imported or created connection must not do: it is not
released to whoever caused it, and **an import triggered by an application
brings no host keys.** Termius's local store is sealed with a key in the
system keychain, which any program of this user can read, so an application
could write that store and then ask for the import. Host keys arriving that
way would skip `NewHostKey`. They are confirmed at the first connection
instead.

### 3.3 The interactive terminal

You decided an AI must be able to drive interactive programs: click in a
TUI, press `ctrl+c`, answer a prompt, take a picture of the block. This
section designs that and does not re-argue it. It does say plainly what
changes hands.

#### The condition everything stands on

**No route takes bytes for a session's input. Ever.** A mouse report is
`ESC [ < 0 ; 12 ; 5 M` on stdin and `ctrl+c` is `0x03` on stdin. If the API
accepted bytes, `pointer`, `keypress` and "answer a prompt" would be one
thing under three names, and each name would be `connections.ssh.read`
again: a limit announced and enforced nowhere. So an application sends
**typed events** and OpenPtl writes the bytes:

| Event | Shape | Needs | What OpenPtl does |
| --- | --- | --- | --- |
| key | `{ key: "ctrl+c" }`, a name from a fixed table | `keypress` | encodes it for the mode the program asked for (`libs/terminal_keys`) |
| pointer | `{ pointer: "press" \| "release" \| "move" \| "wheel-up" \| "wheel-down", col, row, button? }` | `pointer` | encodes it only if the program asked for the mouse (`libs/terminal_mouse`); otherwise `409 mouse_not_requested`, never a fallback |
| text | `{ text: "y" }`, printable characters only | `exec` | refuses any control character, escape included; shows it as text |

"Raw bytes for a session's input" goes on the never-served list. It is not
a detail of this feature; it is the feature's foundation, and the day a
`data` field appears on that route the three scopes become decoration.

#### Where the line is, and what the key table may hold

**The key table has no printable characters.** Named keys (Enter, Tab,
Escape, Backspace, Delete, arrows, Home, End, Page Up and Down,
F1 to F12) and chords of Ctrl or Alt with a letter. Nothing else.

A printable character is text, and text travels as a `text` event, shown to
the person as the string it is. If the table admitted letters, an
application could spell a command one key at a time and the person would
be shown forty key names instead of one line: the same reach, made
unreadable. So "answer a prompt" is two events, `text: "y"` and
`key: "enter"`, and the person reads `y`.

**Does `keypress` reach less than `exec`? No, and the design does not
pretend it does.** At a shell prompt, Up and Enter re-run any line of the
history, and on a shell with menu completion Tab, arrows and Enter can
assemble a command out of names that exist. That is bounded but it is a
shell, and a terminal *is* a shell. Therefore:

- **a terminal needs `exec` on that connection.** A terminal handed to an
  application that may not run commands would be a shell with the label
  "no commands" on it;
- `keypress` and `pointer` are **switches on top of `exec`**. They add no
  reach on the server that `exec` did not have. What they add is a way of
  working the person can only follow by watching;
- which is why the grant worth having is the one **without** them: `exec`
  alone keeps SSH discrete on that connection, one readable line at a
  time. With per-connection rows that is "interactive on staging, discrete
  on production", and it is the reason these are two leaves and not a
  field of `exec`.

The analysis I was handed said the split earns its place the way SFTP's
does, because typed events let `pointer` alone be held without arbitrary
input. I agree with the mechanism and not with the conclusion: typed
events make the switches *enforceable*, but `pointer` alone or `keypress`
alone has nothing to act on, since the thing they act on is a shell. They
are honest as switches, not as smaller ceilings, and the labels above are
written that way.

#### `pointer.move` and `pointer.clicks`: one leaf

Motion alone reaches hover, and almost no terminal program does anything on
hover. No client wants motion without clicks, and a drag is motion with a
button held, so the two cannot even be separated cleanly. The split is
cheap and buys nothing: one `connections.ssh.pointer`. I would go one step
further and call `pointer` itself **thin**: it is a second switch for the
same mode as `keypress`. It is kept because you asked for it and because
clicks have a failure keys have less of, which the fine print names: the
screen can redraw between the look and the click.

#### `print`: a format, not a scope

A picture of an application's **own** terminal reaches nothing its own
terminal did not already give it: the same `Screen`, through
`terminal_render` instead of as lines. I recommend **no scope**: the screen
of a session is readable, as text or as a picture, by the application that
holds the session. If you want the switch anyway it is one line
(`connections.ssh.print`, "Take pictures of the terminal it opened",
"Shows nothing that terminal did not already give it. Never a block of
yours."), and it would be the only scope in the catalogue with no ceiling
behind it.

What must be pinned, because this is where `print` would become very
large: **what is on a terminal of yours is never served, as text or as a
picture, and neither is a picture of the window.** That is screen capture
of the person's work. A release would bound where the watching starts and
not what is seen (a terminal shows whatever is reached from it), and an
application that needs to see a server now has a way that has a block:
its own terminal there.

A picture of a terminal leaves this computer for whoever runs the model,
and a terminal shows secrets. That is equally true of the text, so it
belongs in the fine print of `exec` and `keypress` on the consent screen
and not in a scope of its own.

#### What a terminal session needs that `exec` did not

Read before writing: `backend/agent/screens.rs` already gives each AI
connection its own `Emulator` and hands the rasteriser a `Screen`;
`libs/terminal_mouse` already answers "does this gesture go to the program,
and as what"; `libs/terminal_keys` already encodes keys per mode. What is
new is small in code and large in meaning.

- **A session is discrete or a terminal, chosen at connect**
  (`use: ["commands"]` or `["terminal"]`), with one block each. Discrete
  commands and a live shell do not share a screen: one is a transcript
  OpenPtl writes, the other is a grid the server draws.
- **The size belongs to the application.** `cols` and `rows` at connect,
  within limits, and a `resize` route. The block letterboxes. If the
  person's layout resized the PTY, every coordinate the application just
  read would be stale.
- **A screen is read as state, not as a stream.**
  `GET /sessions/{sid}/screen?since=<revision>&wait=20` answers
  `{ revision, cols, rows, cursor, alt_screen, mouse, lines }` and parks
  like any other long-poll. There is no byte cursor and nothing is
  "skipped": a slow reader misses intermediate frames and loses nothing
  that is still true. The picture is an operation read through the
  existing `data` route, because a PNG does not reliably fit one 64 KiB
  frame.
- **Input is a batch, and the batch is the operation.**
  `POST /sessions/{sid}/input { events: [...], expect_revision? }` answers
  202 like every other `POST` with an effect. On a row with
  `ask_every_command` the batch is asked as the exact list, in words,
  beside a picture of the screen; otherwise it is shown. Asking per key
  would be twenty questions for twenty arrows. `expect_revision` lets a
  client refuse to click on a screen that moved (`409 screen_changed`); it
  is optional because a TUI with a clock never holds still.
- **Clipboard, title and link sequences from the server are dropped** for
  an application's terminal. A server must not write the person's
  clipboard through an AI's block.

#### What it costs

1. **An approved input no longer says where it lands.** `rm -rf *` as a
   discrete command starts from the home directory, every time. As a line
   typed into a terminal it lands wherever the shell is, in whatever
   program is in front, on whatever host that shell has reached. The
   dialog shows the screen, and the screen is drawn by the server.
2. **The block stops being a transcript.** Today output has its escape
   sequences stripped "because they could rewrite what the user is
   checking". A TUI *is* escape sequences. So in a terminal session the
   grid belongs to the server, and the trusted record of what the
   application sent moves **outside the grid**: a strip in OpenPtl's own
   chrome and the activity list. Nothing the application did may be
   recorded only inside a surface the server can repaint.
3. **Elevation persists.** With discrete commands every `sudo` is its own
   readable line. In a terminal, one `sudo -i` makes every later key run
   as root. OpenPtl never types a stored credential into a terminal for an
   application (never served); an application that knows a password can
   type it.
4. **The release bounds where it starts, not where it goes.** `ssh other`
   inside the terminal reaches a server nobody released, password prompt
   and all. The fine print of `keypress` says "another server included"
   for this reason.
5. **"Ask every command" becomes "ask every batch"**, and a person asked
   to approve lists of arrow keys will turn it off. On a terminal row the
   realistic control is the block and the cut, not the question.
6. **The person does not type there, in this design.** The block stays
   closed to the person's own keys: two typists on one terminal is a race,
   and it is how a `sudo` password ends up typed into an application's
   shell. This is a choice, not a necessity (section 9).

#### The lines that have to be edited on purpose

So that this is a decision and not a drift:

- `CLAUDE.md`, "AI access": "Each one gets a read-only terminal block"
  and "Nothing is wired for keys or gestures there" stop being true.
  The replacement: *the person's* keys and gestures are not wired there;
  an application's typed events reach its own terminal through
  `src/http`, and no route carries bytes.
- `CLAUDE.md`, same paragraph: "Escape sequences are stripped from that
  output" holds for discrete sessions only. For a terminal session the
  sentence to write is cost 2 above.
- `backend/agent/screens.rs`, header: "Read-only: there is no shell on the
  other side", and "No cursor, because nobody types here".
- The route proposal: decision 5 ("SSH stays discrete"), section 5 ("No
  interactive shell, no PTY, no stdin"), and the never-served entry "an
  interactive shell or input to a command", which becomes "raw bytes for a
  session's input".

### 3.4 Keychain

**Ceilings.** Three. The inventory. Adding a key nobody else holds. Adding
a secret the application also holds.

| Scope | Label | Fine print | Asks | |
| --- | --- | --- | --- | --- |
| `keychain.list` | See your saved credentials: name, kind and public key | Never a password, a passphrase or a private key. | - | later |
| `keychain.generate` | Generate SSH keys in your vault and see their public half | The private half is made here and never leaves. | - | later |
| `keychain.write` | Add passwords and keys it supplies, and rename credentials | A secret the application supplies is one it also keeps. Deleting or replacing one asks you every time: there is no bin. | add: -, delete or replace: always | later |

`generate` and `write` are split because the reach differs: a generated key
is one no third party has; a supplied key is one the application keeps a
copy of, and if the person later installs it on servers the application
reaches them without OpenPtl. An AI setting up key login needs the first
and should not have to be given the second.

**Always asked (new, `DeleteForGood`):** deleting an entry, or replacing its
secret. The keychain has no bin and the entry may be the only copy of a
private key.

**Never served:** the password, private key **or passphrase** of any entry
(the existing line names only connections; it should name the keychain).
And **signing with a stored key on an application's behalf**, the way an
SSH agent would: that is the key's whole power, pointed at any host,
outside the release list and with no block.

**There is no `keychain.read`, and one case deserves a decision rather than
a default.** Entries of kind `Secret` authenticate no connection. Serving
them would turn the keychain into a secrets manager for scripts, which is a
product decision before it is a permission. If you want it, it is
`keychain.secrets.read` by per-entry release, never vault-wide, and the
never-served line has to be reworded to exclude that kind. I left it out.

**Narrowing.** None for the three above.

### 3.5 Known hosts

**Ceilings.** Two. The list is "the complete inventory of servers", in the
words of the code that deletes it on lock: every host ever accepted,
whether or not a connection is saved for it. And removing trust.

| Scope | Label | Fine print | Asks | |
| --- | --- | --- | --- | --- |
| `known-hosts.read` | See the servers you trust and their key fingerprints | Every server you ever accepted, saved as a connection or not. | - | later |
| `known-hosts.revoke` | Ask to stop trusting a server's key | After that, a different key at the same address is offered to you as a new server instead of being refused. Reaches every device that syncs. | always | later |

**Always asked (new, `RevokeHostKey`).** The fine print is the reason: a
revocation is how "the key changed", a refusal, becomes "new host", a
question. The dialog has to say that sentence.

**Never served: a host key the server did not present.** A key enters the
vault only when a server showed it during a connection the person was
asked about. A provisioning tool that knows the fingerprint from a cloud
API has a legitimate use for pre-trust, and this is the class-3 entry I am
least sure of (section 9). I chose the invariant because it is one
sentence and everything else about known hosts leans on it.

**Narrowing.** None.

### 3.6 Notes

**Ceilings.** Two, and both are per note. A note is a runbook or a dump of
recovery codes, and only the person knows which.

| Scope | Label | Fine print | Asks | |
| --- | --- | --- | --- | --- |
| `notes.read` | Read the notes you release, one by one | Notes often hold passwords and recovery codes. Release only what the application needs. | - | later |
| `notes.write` | Create notes, and change the ones you release | A change replaces the text for good: notes have no history and no bin. It cannot read back a note it created unless you release it. | create and change: -, delete: always | later |

There is **no `notes.list`**. Listing answers the released notes only, the
way `connections.list` does. A vault-wide list of titles sounds harmless
and is not: "AWS root" is a title.

There is no "all notes". An exporter cannot be written against this, and I
think that is right until someone needs one: for an AI, the alternative is
a single tick that hands over every note the person ever writes.

**Always asked:** deleting a note (`DeleteForGood`). Honest limit: an
application released for writing can blank a note instead of deleting it,
and that is not asked. Releasing a note for writing concedes that note; the
row says so.

**Narrowing: yes.** This is the one place besides connections where I would
spend the machinery. `AppNote { note_id, scopes }`, same rule. Creating a
note needs only the global `notes.write`; touching an existing one needs
the row as well.

### 3.7 Site logins, their history and the bin

**Ceilings.** Five. Today's three, plus two the extension's old channel
served without naming.

| Scope | Label | Fine print | Asks | |
| --- | --- | --- | --- | --- |
| `websites.list` | See your logins: name, username and address | | - | v1 |
| `websites.fill` | Fill in passwords and verification codes | In practice this reaches the password of every login in the vault. | - until `SecretBurst` | v1 |
| `websites.reveal` | Ask to show a login's notes and previous passwords | Notes often hold recovery codes, which get past two-step verification for good. You are asked for each login. | always | v1 |
| `websites.write` | Create, change and delete logins | What is deleted goes to the bin and is gone for good in 30 days. | - | v1 |
| `websites.restore` | See and restore deleted logins | It cannot empty the bin. | - | later, thin |

The first, second and fourth labels are today's, word for word, so the
catalogue keys and the test that pins the `fill` caution do not move.

- **`reveal` is a real ceiling `fill` does not have.** A password gets
  through one sign-in. The notes field is where recovery codes live, and a
  recovery code is the seed's cousin: handing it over once is handing over
  the second factor for good. Previous passwords are often still valid
  somewhere else. A form filler needs neither. Asked per login, with the
  60-second window `approval.rs` already has.
- **`restore` is thin.** Deleted logins are a slightly different set from
  live ones and that is all. If you want fewer lines, fold restoring into
  `write` and listing into `list`. I kept it because you named the bin
  twice and because of the next point.
- **Emptying the bin is never served, and that is what keeps `write` in
  class 1.** Deleting a login asks nobody *because* the bin gives the
  person 30 days. A route that empties it turns every delete into a
  permanent one with no question. Same for `site_logins_clear`, which
  skips the bin by design.

**Always asked:** `SecretBurst` (existing; the cap in `browser/burst.rs`
must be shared with `src/http/` before anyone is served, as the known
issue says), `RevealLogin` (new), and one conditional, `LoginAddress`
(new): **adding or changing the address of an existing login is asked when
the application does not also hold `websites.fill`.** With `fill` it
already reaches the password and gains nothing. Without it, repointing a
login at an origin it controls is how a write-only client gets a password
filled into its own page. It is the `Organize` argument, for sites.

**Never served:** the seed of a verification code (existing); emptying the
bin or the whole section; importing a CSV from a path the application
names (the route for that is N calls to `websites.write`).

One route-level rule that is really a ceiling: **"is this password already
saved?" is served under `fill`, never under `write`.** The old channel has
it as `Compare`. An oracle that answers "same password?" is the password, a
guess at a time, at local speed.

**Narrowing: no, and deliberately.** A per-login row is a yes given once
and forgotten; for a secret, the question at the moment of use is the
better instance-level control, and `RevealAny` and the burst cap already
are that. A browser extension also cannot work from a list: it has to fill
the login you create tomorrow. "All logins" reaching future logins is not
the mistake "all connections" was, because nothing here uses a stored
credential in the person's name against a host the application picked.

### 3.8 Passkeys

**Ceilings.** Two: the map of where you have accounts, and signing in as
you.

| Scope | Label | Fine print | Asks | |
| --- | --- | --- | --- | --- |
| `passkeys.list` | See your passkeys: site and account | Every site where you have one. | - | v1 |
| `passkeys.use` | Create passkeys and sign in with them | Can sign you in at any site where you hold a passkey. Your master password is asked only when the site demands verification. | verification: always | v1 |

- **Create and use stay one scope.** Their reach differs (creating adds a
  key and signs in nowhere), so the split passes tests 1 and 2. It fails
  test 3: no WebAuthn client wants one without the other.
- **Today's caution is not true, and this is the most important line in
  this section.** It says "Signing still asks for your master password in
  the window." `passkey_use` asks only when `verify` is set, and `verify`
  arrives in the request, from the client. With `verify: false` and an
  origin of its choosing, a paired client gets an assertion with no window
  at all. The label above says what the scope really reaches. Separately
  from wording: signatures should count against the same burst cap as
  passwords.

**Always asked:** `PasskeyVerification` (existing).

**Never served:** the private key (existing), which includes any export.

**Not served yet:** deleting a passkey. No bin, and the account behind it
may have no other way in. If it is ever served it is `passkeys.delete`
under `DeleteForGood`. I did not add an id for a route nobody has asked
for.

**Narrowing.** No, for the reasons in 3.7.

### 3.9 Settings and preferences

**Ceilings.** One, and it is small.

| Scope | Label | Fine print | Asks | |
| --- | --- | --- | --- | --- |
| `settings.read` | See your settings | Includes paths on this computer and how long the vault stays open. It cannot change any of them. | - | later, thin |

Free in `/apps/me`: theme and language, so a client can match the window
without asking for anything.

**There is no `settings.write`, and I would not add one.** Field by field,
everything in `AppSettings` and `preferences.json` is one of two things:

| Field | Why an application does not write it |
| --- | --- |
| `inactivity_lock_minutes`, `standby_lock_minutes` | the two clocks (3.1) |
| `external_editor_command`, `preferred_editor`, `editor` | names a program this computer runs the next time the person opens a file: local code execution by settings |
| `known_hosts_path` | names the file host trust is read from |
| `selected_auth_server_id`, the auth server list | where the OAuth token is sent |
| `sync_*`, update channel | whether and where the vault is uploaded; which code holds the master key |
| `modified_files_upload_policy` | set to `Auto`, it removes a question the person chose to be asked |
| `debug_logs_enabled` | widens what `logs.read` reaches |
| `language` | the consent dialogs are drawn in it. Catalogues are compiled in so that no process can reword the question; switching to a language the person cannot read does the same thing from the other side |
| shortcuts | which key does what, in the window where the person answers |
| theme, terminal font and size, copy and paste behaviour, workspace format | decoration. Reaches nothing, and a scope whose reach is nothing teaches the person that the lines on the screen do not matter |

The first nine rows are never served. The last is simply not served.

**Narrowing.** None.

### 3.10 Logs

**Ceilings.** One. The journal is 500 lines in memory, and it is not a
small thing: it names every server a session was opened with, every site a
passkey was used at, and what other applications did. It looks across
every other wall in this document at low resolution.

| Scope | Label | Fine print | Asks | |
| --- | --- | --- | --- | --- |
| `logs.read` | Read the activity log | Names the servers you opened, the sites you signed in to and what other applications did, during this run. | - | later |

**Never served:** writing to the journal or clearing it. A log an
application can write in is no longer evidence, and one it can clear is how
it removes its own lines. Also another application's commands and output
(3.13).

**Narrowing.** None.

### 3.11 Sync

**Ceilings.** One.

| Scope | Label | Fine print | Asks | |
| --- | --- | --- | --- | --- |
| `sync.read` | See whether the vault is synchronizing, and with which account | Shows the name and e-mail of that account. | - | later, thin |

**Never served: everything that decides where the vault goes.** The
destination (Drive or GitHub, and which repository), login and logout,
joining a remote vault, listing remote vaults, the forced directions
(`sync_push`, `sync_pull`). An application that could retarget sync would
send the vault and its header, which is an offline dictionary target, to a
place of its choosing. The login half also starts an OAuth flow whose
callback is an open finding.

**Not served: starting a round.** It reaches nothing the timer does not
reach by itself a few minutes later, so there is no ceiling to name and a
`sync.run` would be a line with nothing behind it. If a client needs to
flush what it just wrote, serve it under the write scope that wrote it.

**Narrowing.** None. The destination is per vault already.

### 3.12 Workspace, blocks and the person's own sessions

Two kinds of session exist and the catalogue must not blur them. An
**application's** session (route areas `sessions` and `operations`) has a
block, a release and no scope of its own: every call is checked against the
scope of what it does, on its connection. What follows is about the
**person's** tabs, blocks and terminals.

**Ceilings.** Two that can be served.

| Scope | Label | Fine print | Asks | |
| --- | --- | --- | --- | --- |
| `workspace.read` | See what is open: tabs, blocks and the connection in each | Names every connection you have open, released or not. Never what is on the screen. | - | later, thin |
| `workspace.write` | Arrange tabs and blocks, and ask to open a connection for you | Opening asks you every time. It cannot close a block with a live session, and cannot use a session it asked you to open. | open: always | later |

- `workspace.write` opening a connection is `Connect`: a stored credential
  used in the person's name. The application gets no handle on the session
  that results. This is the deep-link rule (fills the form and stops) with
  a question in place of the form.
- Saved workspaces are part of the same two scopes. They hold ids and
  never addresses, by design, so they add no reach.

**Never served:**

- **what is on a terminal of yours, as text or as a picture** (3.3). The
  first draft of this document had it as a per-connection scope,
  `terminals.read`. I moved it here once the application got a terminal of
  its own: the legitimate use ("look at this server and help") now has a
  route with a block, and what was left was watching the person work;
- **keystrokes or clicks into a terminal of yours.** The ceiling would be
  whatever that shell is at that instant: root after `sudo`, a second
  server, a database prompt, with the person's own authentication behind
  it. An application's terminal at least starts from a release and a
  block;
- **closing a block that has a live session.** It ends whatever runs
  there, and no question can show what that is;
- **borrowing a session of yours** for commands or files. An application
  opens its own.

**Narrowing.** None. The two scopes are about the window.

The person's own SSH sessions survive a lock; the API does not. A locked
vault answers 423 to everything, and an application's terminal is cut with
its session.

### 3.13 The applications themselves

**No scope exists here and none can.** You asked for one and the honest
answer is this table:

| Operation | Rule |
| --- | --- |
| see its own grant (`/apps/me`) | free to a known key |
| narrow its own grant, or forget itself | free to a known key. From a route, a grant only ever shrinks |
| ask for more | opens the window and answers 428; grants nothing (section 5 of the plan). No scope can gate it, since it is how scopes are obtained; it is rate-limited instead |
| register, widen, release a connection or a note | the window only (`Register`, existing) |
| see or change another application's grant, or read what it did | never. The first is reconnaissance, the second is `app-update` by proxy |

### 3.14 Update

**No scope.** `/apps/me` carries the version, which a client needs to know
what it can call. Checking, downloading, installing and choosing the
channel are never served: installing is always an explicit click, and the
channel decides which code runs with the master key in memory.

### 3.15 Imports and the bin

Both are covered where they belong rather than as roots, because neither is
a resource: an import is a way of writing connections
(`connections.import`, 3.2) and the only bin in the product belongs to site
logins (`websites.restore`, 3.7). Notes, credentials and passkeys have no
bin, which is why deleting them is `DeleteForGood`.

## 4. Narrowing: the rows

Section 10.3 settled the rule. This section says which resources get a row,
and the four things a row needs that 10.3 did not mention.

```rust
pub struct App {
    pub key: String,
    pub label: String,
    pub kind: String,
    /// Leaves only. What the person agreed to once, in the window.
    pub scopes: Vec<String>,
    /// Was `servers`. The alias reads the old name.
    #[serde(alias = "servers")]
    pub connections: Vec<AppConnection>,
    /// Arrives with the first notes route.
    pub notes: Vec<AppNote>,
    pub paired_at: i64,
    pub last_seen_at: i64,
}

pub struct AppConnection {
    pub connection_id: String,
    pub scopes: Vec<String>,
    pub ask_every_command: bool,
    /// Host, port and username at the moment the person released it.
    pub pinned: String,
}

pub struct AppNote {
    pub note_id: String,
    pub scopes: Vec<String>,
}
```

| Resource | Row? | Why |
| --- | --- | --- |
| connections | yes: the four `ssh.*`, the four `sftp.*`, `automate` | instances differ in what they are worth, and the person tells them apart by name |
| notes | yes: `read`, `write` | same; and there is no question at the moment of use to fall back on |
| vaults | no row; the file | `apps.bin` is per vault |
| logins, passkeys | no | the question at the moment of use is the better control, and a filler has to reach tomorrow's login (3.7) |
| folders | no | reaches what is moved in later |
| keychain, known hosts, settings, logs, sync, workspace | no | the scope is about the set, or the instance has no meaning to an application |

The rules:

1. **Effective = reaches(global) and reaches(row), computed at every
   check.** Section 10.3 says the row is "a subset, never a superset". Do
   not store that as an invariant and trust it: compute the intersection.
   Then removing a global scope needs no rewrite of the rows, and putting
   it back restores what the person had chosen.
2. **A row is written only in the window.** Not by `connections.write`, not
   by an import, not by creating a note. This is the one sentence that
   keeps "release" from becoming `app-update` under another name.
3. **A row may hold only scopes that narrow by that resource.** Each scope
   says so in the catalogue (`per`), and anything else is dropped from a
   row on save. `connections.read` in a row would read as "may see this
   one's address" and mean nothing.
4. **A row is pinned to the address it was released for.** Today
   `manage.rs` drops the release when the *AI* changes address, port or
   user. Nothing does when the person edits the connection, or when the
   edit arrives by sync from another device, possibly approved there by
   someone answering a different question. The row releases an id, and the
   id's meaning can move under it. With `pinned`, a row whose connection no
   longer matches is inert and shown as such until the person releases it
   again. This needs no hook in any path that edits a connection.
5. **An orphan row grants nothing and is not deleted behind the person's
   back.** The connection is looked up by id and is not there. The
   application's page shows it and offers to clear it. This is where a row
   beats a scope string: an orphan string is silently dropped by `clean`,
   an orphan row is typed data that simply matches nothing.
6. **`ask_every_command` covers** commands, input batches in a terminal,
   downloads, uploads, renames, deletes and `chmod`. It never covers
   listing, `stat` or reading a screen, as section 11 of the plan proposes.

The screen that edits rows is a table on the application's page: one line
per released connection, one column per thing the *global* grant reaches
(commands, terminal, mouse, tunnels, files as none / names / read / write,
permissions, automation) and the ask toggle. A column the global grant does
not reach is not drawn, so the person never ticks something that would do
nothing.

## 5. The whole list, the count, and the screen

| # | Scope | Class | Row | |
| --- | --- | --- | --- | --- |
| 1 | `vaults.list` | covered | | v1 |
| 2 | `vaults.extend` | always asked | | later |
| 3 | `connections.list` | covered | | v1, thin |
| 4 | `connections.read` | covered | | v1 |
| 5 | `connections.write` | always asked | | v1 |
| 6 | `connections.import` | always asked | | v1 |
| 7 | `connections.automate` | always asked | connection | later |
| 8 | `connections.ssh.exec` | per release | connection | v1 |
| 9 | `connections.ssh.keypress` | per release | connection | later |
| 10 | `connections.ssh.pointer` | per release | connection | later, thin |
| 11 | `connections.ssh.forward` | always asked | connection | later |
| 12 | `connections.sftp.list` | covered | connection | v1 |
| 13 | `connections.sftp.read` | per release | connection | v1 |
| 14 | `connections.sftp.write` | per release | connection | v1 |
| 15 | `connections.sftp.chmod` | per release | connection | v1 |
| 16 | `keychain.list` | covered | | later |
| 17 | `keychain.generate` | covered | | later |
| 18 | `keychain.write` | covered; delete asked | | later |
| 19 | `known-hosts.read` | covered | | later |
| 20 | `known-hosts.revoke` | always asked | | later |
| 21 | `notes.read` | covered | note | later |
| 22 | `notes.write` | covered; delete asked | note | later |
| 23 | `websites.list` | covered | | v1 |
| 24 | `websites.fill` | covered until the burst cap | | v1 |
| 25 | `websites.reveal` | always asked | | v1 |
| 26 | `websites.write` | covered | | v1 |
| 27 | `websites.restore` | covered | | later, thin |
| 28 | `passkeys.list` | covered | | v1 |
| 29 | `passkeys.use` | covered; verification asked | | v1 |
| 30 | `settings.read` | covered | | later, thin |
| 31 | `logs.read` | covered | | later |
| 32 | `sync.read` | covered | | later, thin |
| 33 | `workspace.read` | covered | | later, thin |
| 34 | `workspace.write` | covered; opening asked | | later |

34 scopes. 16 for v1, 18 later. 7 that only license a question (2, 5, 6,
7, 11, 20, 25). 11 that narrow by row. 6 marked thin.

### Is 34 justified against "six, deliberately"?

`permissions.rs` says a longer list reads as fine-grained and is not,
because what matters is which of the three classes an operation falls
into. **That sentence stays true and should stay in the file.** None of the
34 moves an operation between classes; class 2 and class 3 are still fixed
in code. What the six could not do is two other things:

- **cover the product.** They named three resources. Fourteen of the 34
  exist only because vaults, the keychain, known hosts, notes, settings,
  logs, sync and the workspace had no scope at all, and without one the
  only choices are "any paired application may" and "nobody may";
- **name the ceilings that turned out to be enforceable.** Reading files
  without changing them, seeing names without contents, the map without
  the power to redraw it, commands without a live terminal. Each of those
  is a grant somebody will want to give *instead of* the bigger one, and
  under the six they could only give the bigger one.

Where the growth is: connections went from 2 to 13, websites from 3 to 5,
passkeys from 1 to 2, and eight new resources brought 14. Outside
connections the density did not move.

Where I think it is honest to say a line is here mainly because it was
asked for:

| Scope | What you lose by cutting it |
| --- | --- |
| `connections.ssh.pointer` | the mouse becomes part of `keypress`; one switch for the interactive mode instead of two |
| `websites.restore` | restoring folds into `write`, the list of deleted logins into `list` |
| `settings.read`, `sync.read`, `workspace.read` | a diagnostics client has to be told the three things by the person |
| `connections.list` | an application addresses released connections by id from `/apps/me`, without names |

Cutting all six leaves 28. I would not cut below that: every remaining
line passed all three tests, with one declared exception: `keypress` is a
switch on `exec` rather than a smaller ceiling, and is labelled as one.

And where the old warning still bites, so I refused: `ssh.read/write`,
`pointer.move` against `pointer.clicks`, `print` as a scope,
`vaults.switch`, `settings.write`, anything under `apps` or `update`,
`sync.run`, `notes.list`, `keychain.read`, upload against write, a scope
per folder, and a parent that stands for its children. Each of those would
be a line that sounds like a limit and is not one, or a limit on nothing.

### The consent screen never shows 34

It shows what one application asks for. The extension asks for six
(`websites.*` without `restore`, `passkeys.*`); an AI bridge for five to
eight. Three rules keep it readable when someone asks for more:

1. **Grouped by root**, under a heading that is not itself tickable as a
   scope (it ticks its leaves).
2. **Three bands inside the request, by what the tick really does**, since
   that is the thing the old comment said matters:
   *Without asking you* (class 1, vault-wide); *Only on what you release,
   one by one* (the row scopes); *Only by asking you each time* (the seven).
   A person who reads nothing else learns from the band how much the tick
   gives away.
3. **"Asks for N of 34" at the top.** A request for 20 should look like a
   request for 20 before anyone reads a line of it.

## 6. The three classes after this proposal

### Always asked (`AlwaysAsk`)

Existing: `Register`, `Connect`, `NewHostKey`, `PasskeyVerification`,
`Organize`, `SecretBurst`, `ExtendUnlock`. Six more, each of which arrives
with the scope that reaches it:

| New entry | Reached through | Why a scope cannot stand in for the person |
| --- | --- | --- |
| `RevealLogin` | `websites.reveal` | recovery codes are permanent; one silent read is every future sign-in |
| `LoginAddress` | `websites.write` without `websites.fill` | repoints a stored password at an origin the application chose |
| `DeleteForGood` | `keychain.write`, `notes.write` | no bin; the entry may be the only copy |
| `RevokeHostKey` | `known-hosts.revoke` | turns a refusal into a question, on every device |
| `Automate` | `connections.automate` | what is approved runs later, unseen, every time |
| `Tunnel` | `connections.ssh.forward` | opens a door on this computer that stays open |

`Organize` also carries imports, as it does on the AI path today.
`SecretBurst` should count passkey signatures. Input batches in a terminal
are **not** here: they follow the release, like a command, for the reason
transfers do (section 11 of the plan).

### Never served (`NEVER_SERVED`)

Today's four, and what this catalogue adds. Grouped by the reason, because
the reason is what stops someone adding a scope for one of them later.

**Secrets at rest.** The password, private key or passphrase of a
connection or keychain entry (widened from "of an SSH connection"). The
seed of a verification code. The private key of a passkey. The master
password. A proxy password or the value of an environment variable.

**The person's own seat.** What is on a terminal of theirs, as text or
picture, and any picture of the window. Keys or clicks into a terminal of
theirs. Closing or borrowing a session of theirs. Answering a question in
the window.

**Raw input.** Bytes for a session's input: every key, click and text is a
typed event OpenPtl encodes. A stored credential typed into a terminal.

**What decides trust.** How the vault opens (master password, Ledger,
recovery) and for how long (both clocks). A vault's label and look.
Creating or deleting a vault. Where the vault synchronizes and as whom.
Installing an update or changing its channel. The language of the dialogs
and the shortcuts of the window. Which stored credential a connection
uses. A host key no server presented, and overriding one that changed.
Signing with a stored SSH key on an application's behalf.

**This computer.** A local file or program named by an application: a path
to read or write, an editor command, a `known_hosts` path, a CSV or
MobaXterm file to import. A tunnel bound beyond loopback.

**What cannot be taken back in bulk.** Emptying the bin; clearing a whole
section.

**The evidence.** Writing to the log or clearing it.

**Other applications.** Their grants, their activity; and widening its
own.

"Not served yet" is deliberately a different list (deleting a passkey,
starting a sync round, secrets of kind `Secret`, decoration settings).
`NEVER_SERVED` is a promise, and a promise padded with "not yet" stops
being one.

## 7. Migration, and the change to `permissions.rs`

### 7.1 Old ids to new

`app_save` runs `clean()` on every save, and `clean()` drops what it does
not know. So a rename with no mapping does not fail: it empties every
grant the first time anything is saved. The mapping is applied **on read**,
in `VaultManager::apps()`, in memory, before anything can call `clean`; the
next save persists it under a bumped `version`. Applying it inside
`app_save` is the trap, because `clean` has already run there.

| Old id | New ids | Why these |
| --- | --- | --- |
| `sites.list` | `websites.list` | the rename. **Not** `vaults.list`, although the route checked this scope: no transport ever called that route, so no person ever watched a client use it |
| `sites.fill` | `websites.fill`, `websites.reveal` | the paired extension reached history and the edit form through its own channel. `reveal` now asks every time, which narrows and breaks nothing |
| `sites.write` | `websites.write` | the old channel had no bin operation, so not `restore` |
| `passkeys.use` | `passkeys.list`, `passkeys.use` | its label was "List, create and use" |
| `servers.use` | `connections.list`, `connections.ssh.exec` | it gated the listing too. `exec` covers the four `sftp.*`, so the reach is what section 10.1 intended with one line fewer to forget when a leaf is added. Not `keypress`, `pointer` or `forward`: those are new and need a yes |
| `servers.organize` | `connections.read`, `connections.write`, `connections.import` | the AI's organize permission included the Termius import |

Rows: each `AppServer { connection_id, ask_every_command }` becomes
`AppConnection { connection_id, scopes: ["connections.ssh.exec"],
ask_every_command, pinned: <current host, port, user> }`. Pinning at
migration is the one place a pin is taken without the person looking; the
alternative is to make every existing release inert, which punishes the
person for updating.

The rule the table follows: **a migration maps what a paired client really
reached through a transport that worked**, not what a route nobody called
would have allowed. It never widens.

`agent_access.bin` and `agent_manage.bin` are **not** migrated, because
there is nothing to migrate onto: the AI path has no key. They prefill the
pairing dialog the first time the bridge pairs (enabled: `connections.list`
and `connections.ssh.exec`; each server as a row, `Ask` as
`ask_every_command`; organize on: `read`, `write`, `import`), shown ticked,
and the person confirms. That is `Register`, which is always asked anyway.

A test holds the table: every old id maps only to ids `find` knows, and
`clean(migrate(x))` loses nothing for each of the six.

One more correction while in that function: the comment on `clean` says an
unknown id "comes from a newer device". `apps.bin` never syncs, so it comes
from a newer build on *this* device, after a downgrade. Dropping it on save
means downgrade-then-upgrade loses the scope. Ignore unknown ids at check
time and keep them in the file, the way saved workspaces keep a record they
cannot read.

### 7.2 What `permissions.rs` becomes

Three additions and no framework: one field, one table, one function.

```rust
pub struct Scope {
    pub id: &'static str,
    pub label: &'static str,
    pub caution: &'static str,
    /// What a grant row may narrow this by. `Vault` means no row.
    pub per: Per,
}

pub enum Per { Vault, Connection, Note }

/// The only implication in the catalogue. One step, never a chain: no id
/// appears on both sides, and a test holds that.
const COVERS: &[(&str, &str)] = &[
    (CONNECTIONS_SSH_EXEC, CONNECTIONS_SFTP_LIST),
    (CONNECTIONS_SSH_EXEC, CONNECTIONS_SFTP_READ),
    (CONNECTIONS_SSH_EXEC, CONNECTIONS_SFTP_WRITE),
    (CONNECTIONS_SSH_EXEC, CONNECTIONS_SFTP_CHMOD),
];

/// Whether what is held reaches what is wanted: the id, or one covering it.
pub fn reaches(held: &[String], wanted: &str) -> bool {
    held.iter()
        .any(|id| id == wanted || COVERS.contains(&(id.as_str(), wanted)))
}
```

and in `apps.rs`:

```rust
impl App {
    pub fn allows(&self, scope: &str) -> bool {
        reaches(&self.scopes, scope)
    }

    /// The scope, on this connection: both the grant and the row.
    pub fn allows_on(&self, scope: &str, connection: &ConnectionProfile) -> bool {
        self.allows(scope)
            && self.connections.iter().any(|row| {
                row.connection_id == connection.id
                    && row.pinned == pin_of(connection)
                    && reaches(&row.scopes, scope)
            })
    }
}
```

- **Parent and child are not represented.** There is no tree in the code.
  The heading on the consent screen is the text before the first dot,
  looked up in a small `HEADINGS` table of root and label. A test asserts
  no id is a prefix of another and every root has a heading. That is the
  whole of "hierarchical".
- **The intersection is the `&&` above.** No stored subset, no
  normalization pass.
- **`COVERS` stays this size.** The criterion for a new pair is not "the
  bigger one includes the smaller"; it is "without the pair, a holder of
  the bigger one is pushed to a route where the person sees less". Only
  `exec` over the typed file routes meets it. `read` does not cover
  `list`: the screen ticks both, and nobody is pushed anywhere.
- **"A terminal needs `exec`" is not in this file.** It is one check where
  the session is opened, next to the one that says a session never gains a
  capability after the yes. A `NEEDS` table here would be the framework.
- **`missing_scope` names the leaf the route asked for**, never the one
  that would cover it. A client that needs to list files is told
  `connections.sftp.list`, not "ask for commands".
- **The file splits in three**, because 34 entries with their comments do
  not fit under 500 lines with the classes and the tests:
  `permissions/mod.rs` (the three classes, `Scope`, `reaches`),
  `permissions/catalogue.rs` (the table), `permissions/migrate.rs` (7.1).
- **Tests to add, in the voice of the ones there:**
  `no_scope_is_a_prefix_of_another`, `every_root_has_a_heading`,
  `covering_is_one_step`, `a_row_scope_is_one_that_narrows`,
  `signing_with_a_passkey_admits_its_reach` (the twin of the `fill` test),
  `the_old_ids_all_land_on_known_ones`, and in `src/http`,
  `no_route_takes_bytes_for_input`.

## 8. Pushback, concessions, and what this pass found

### Refused, although asked for

1. `connections.ssh.pointer.move` and `.clicks` as two scopes. One leaf
   (3.3).
2. `connections.ssh.print` as a scope. The route, yes; the scope has no
   ceiling behind it (3.3). One line if you overrule me.
3. Presenting `keypress` or `pointer` as smaller than `exec`. They are
   switches on it, and the labels say so (3.3).
4. Scopes for applications and for update; a write scope for settings and
   sync (3.9, 3.11, 3.13, 3.14).
5. `vaults.switch`, `notes.list`, `keychain.read`, a scope per folder, a
   parent standing for its children.

### Conceded

1. **Interactive SSH.** Designed as asked, with the costs written down.
2. **`connections.sftp.list`.** I merged it into `read` last round and
   should not have.
3. **`connections.sftp.chmod`**, on your reasoning, with the `mode` rule
   that makes it hold.
4. **`terminals.read`, which I had drafted, withdrawn.** Once an
   application has its own terminal, reading the person's is only
   watching them.

### Found in the code as it is

1. **The `passkeys.use` caution is false.** `verify` comes from the
   client (`backend/browser/passkeys.rs`), so signing asks for the master
   password only when the caller says it should.
2. **"Options" contain commands.** `command_on_connect`, `environment`,
   `proxy`, `forwards` and the algorithm lists sit in the same file as
   the keepalive. Any route that writes "the settings of a connection"
   under an organize scope is remote execution on every connection.
3. **An import can carry host keys past `NewHostKey`**, and its source can
   be written by any program of this user.
4. **`Compare` is a password oracle** if it is ever served under anything
   but `fill`.
5. **The old browser channel still has `Unlock { password }` and
   `UnlockLedger`.** They contradict "there is no unlock route" and must
   not be carried into the rewrite by habit.
6. **A release follows an id whose address can change under it** (rule 4
   in section 4).
7. **`clean()` on save turns a rename into silent loss**, and its comment
   describes a sync that does not happen (7.1).

## 9. Where I am unsure

1. **Whether the person should be able to type into an application's
   terminal.** I closed it (3.3, cost 6). The case for opening it is real:
   the person types the `sudo` password, the application never learns it.
   The case against is that everything after runs as root in a shell an
   application drives. If you open it, it wants its own visible state on
   the block ("you typed here").
2. **A terminal that is not a shell.** If a row could name the program
   (`htop`, `k9s`) and the terminal ran only that, `keypress` and
   `pointer` *would* be smaller ceilings than `exec`, and useful ones. I
   left it out because judging what a given program lets arrows and clicks
   do is then the person's job, and `mc` runs files on Enter.
3. **`known-hosts`: pre-trust as class 3.** Defensible as class 2 with a
   dialog that says the key came from the application and not from the
   server.
4. **`websites.reveal` always asking.** Right for recovery codes, possibly
   heavy for someone who opens password history often.
5. **Per-note rows.** I think notes are the one resource besides
   connections that earns them. It is still a second copy of the release
   machinery for a resource with no route yet.
6. **`connections.automate` as a scope rather than never.** It is asked
   every time and row-bound, and it is still "approve once, runs
   forever". If no client needs it, do not ship it.
7. **`sites` to `websites`.** Consistent with renaming `servers`; costs
   one line of migration; purely a matter of which word you want to read
   for the next few years.
8. **Reading the person's terminal as never.** If you want "look at my
   terminal and help", it comes back as a row-narrowed scope, and its
   label has to say the release does not bound what is seen.

## 10. Resources the brief did not list

Each is placed above; listed here so none is decided by omission.

| Resource | Where it landed |
| --- | --- |
| Tunnels, saved and live (`backend/forwarding.rs`) | `connections.automate`, `connections.ssh.forward` |
| The Ledger as a way to unlock (`backend/ledger.rs`) | never (how the vault opens) |
| The live gauge strip (`backend/monitor.rs`) | not served; it samples the server from the person's session |
| Saved workspaces (`workspaces.bin`) | `workspace.read`, `workspace.write` |
| A vault's look (`vault_looks.rs`) | never |
| Shortcuts, language, theme (`preferences.json`) | never, never, free in `/apps/me` |
| Auth servers (the OAuth brokers) | never |
| External editors and editing a remote file locally | never (this computer) |
| Browser CSV import of logins | never by path; N calls to `websites.write` |
| The password generator | free to a known key: it reaches nothing |
| Deep links | not an application surface; unchanged |
| The approval queue | an application sees and cancels its own operations; nothing else |

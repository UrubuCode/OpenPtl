# OpenPtl — browser extension

Fills logins kept in the OpenPtl vault. **It holds no vault of its own**: it
has no copy of anything, it is never told the master password, and with the
application closed it can show nothing at all. Everything it displays came
from OpenPtl over a local channel, one request at a time.

## The shape

```text
src/
  protocol/     THE CONTRACT with OpenPtl, mirroring src/http in the app.
                routes.ts is the only place a path is written; scopes.ts the
                only place a permission id is; errors.ts the only place a
                refusal code is. Types only — no logic, no transport.
  link/         The transport, and the only folder that knows what a frame
                is. identity.ts holds this extension's permanent key as a
                non-extractable CryptoKey; crypto.ts and session.ts mirror
                src/libs/browser_channel.rs. Exports exactly two functions:
                call() and enrol().
  domain/       One folder per subject — logins, vault, apps, connections.
                Thin by design: the rules about who may see what live in
                OpenPtl, and duplicating them here would mean two answers to
                the same question. The one real rule is logins/match.ts.
  background/   The service worker: the only part that talks to link/.
                messages.ts is its contract with the popup, router.ts turns
                one message into one domain call, overview.ts is the popup's
                single round trip.
  content/      What runs inside a page, injected for one gesture. Assumes
                the DOM lies, and decides nothing about permissions.
  ui/           The popup. Five screens, no state of its own: every action
                that could change something calls refresh().
  lang/         English sentence as key, pt-BR.json as the translation.
tests/          Bun tests over the pure logic.
public/         popup.html, popup.css, offscreen.html, the icons.
```

The dependency direction never reverses: `ui → background → domain → link →
protocol`. Nothing in `protocol/` imports anything; nothing above `link/`
opens a port.

## How it registers

There is no pairing ceremony. In OpenPtl, the person opens **Applications**,
adds this extension — naming it and ticking what it may do — and gets a
one-time code. They paste the code into the popup; it binds the key this
extension generated on first run, which never leaves the browser, to the
entry they prepared. The code is 80 bits, lasts ten minutes and is spent on
first use.

The same code, the same way, as the MCP bridge. An application is an
application.

## What it cannot do, by construction

- **Unlock the vault.** OpenPtl serves no route that opens it, so a locked
  vault means one screen pointing at the window. The master password never
  crosses an application.
- **Show a password.** Filling and copying are the whole surface; there is no
  route that reveals one, so no screen here can.
- **Change its own permissions.** `app-register` and `app-update` exist in
  OpenPtl's routes in order to be refused.
- **Open a server.** It can list the ones released to it. Opening is
  confirmed in the OpenPtl window, every time.

What protects a password from a compromised *extension* is not the matching
in `domain/logins/match.ts` — that runs here and could simply be skipped. It
is the grant, the confirmation in the window, and the rate limit in
`src/backend/browser/burst.rs`.

## Still waiting on a route

These were in the previous extension and are not here, because the route
layer does not serve them yet. They come back as each route lands, with its
scope and its confirmation:

| Feature | Needs |
| --- | --- |
| Save and edit a login | `POST /v1/websites` (`websites.write`) |
| Show a password | `websites.reveal` |
| One-time codes | a route that answers a code, never the seed |
| Passkeys | `passkeys.list`, `passkeys.use` |
| Password history | a route over `site_archive.bin` |

## Building

```bash
bun install
bun run build       # writes dist/, loadable unpacked
bun run typecheck
bun test
```

`dist/` is what a store receives. Nothing is minified and nothing is fetched
at runtime: the submitted code reads as the code in this repository, which is
the first thing a reviewer checks.

The channel is served by development builds of OpenPtl only, and the
installer does not ship the native bridge yet — so a release build of OpenPtl
will answer nothing.

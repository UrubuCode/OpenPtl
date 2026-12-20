/**
 * Passkeys, in the isolated world: takes the request from the page script,
 * asks the person, and relays it to the background.
 *
 * The page never talks to the vault directly. It posts a message, this
 * module shows the question, and only an answer the person gave travels
 * back — which is why the `user verified` flag can mean something: it is
 * set after the master password was typed in the application window, never
 * because the page asked for it.
 */
import { api } from "../browser.ts";
import { prefsReady } from "../background/prefs.ts";
import { t } from "../lang/index.ts";
import { createPanel, type Panel } from "./overlay.ts";

const POLL_MS = 800;

/** The page's readiness request, which the field list shows. */
export interface Waiting {
  list(): Promise<Array<{ id: string; username: string }>>;
  use(id: string): void;
}

interface State {
  waiting: Waiting | null;
}

const state: State = { waiting: null };

const ask = <T>(message: unknown): Promise<T | null> =>
  api.runtime.sendMessage(message).catch(() => null) as Promise<T | null>;

const sleep = (ms: number): Promise<void> =>
  new Promise((resolve) => setTimeout(resolve, ms));

/**
 * The person refused or closed. The wording is the browser's own, so a
 * site cannot tell our refusal from a native one — telling them apart
 * would let a site detect the extension.
 */
class Refused extends Error {
  constructor(
    name = "NotAllowedError",
    message = "The operation either timed out or was not allowed.",
  ) {
    super(message);
    this.name = name;
  }
}

/** Let the browser handle it. */
const BROWSER = Symbol("browser");

type Choice = string | typeof BROWSER;

/** Shows a box and waits for the choice. Closing without choosing refuses. */
function choose(
  signal: AbortSignal,
  build: (panel: Panel, pick: (value: Choice) => () => void) => void,
): Promise<Choice> {
  return new Promise((resolve, reject) => {
    const panel = createPanel();
    const cancel = (): void => panel.close();
    signal.addEventListener("abort", cancel);
    panel.onclose = () => {
      signal.removeEventListener("abort", cancel);
      reject(new Refused());
    };
    build(panel, (value) => () => {
      resolve(value);
      panel.close();
    });
  });
}

interface Request {
  domain?: string;
  allowed?: string[];
  username?: string;
  [field: string]: unknown;
}

interface Available {
  domain: string;
  passkeys: Array<{ id: string; username: string }>;
  state?: string;
}

/** The site's keys, after unlocking if need be. */
async function available(request: Request, signal: AbortSignal): Promise<Available | null> {
  const { domain, allowed = [] } = request;
  for (let asked = false; ; asked = true) {
    const found = await ask<Available>({ kind: "passkeys", domain, allowed });
    if (found?.passkeys) return found;
    // With no application there is nothing to offer, and the site must not
    // hang waiting for us.
    if (found?.state !== "locked") return null;

    if (!asked) {
      const choice = await choose(signal, (panel, pick) => {
        panel.text(t("The vault is locked"), "title");
        panel.text(t("This site asked for a passkey."));
        panel.buttons([
          [t("Unlock"), pick("open"), true],
          [t("Use the browser"), pick(BROWSER)],
        ]);
      });
      if (choice === BROWSER) return null;
      await ask({ kind: "open" });
    }
    await sleep(POLL_MS);
    if (signal.aborted) throw new Refused();
  }
}

/** Repeats while the master password has not been typed in the application. */
async function complete(message: unknown, signal: AbortSignal): Promise<unknown> {
  let note: Panel | undefined;
  try {
    for (;;) {
      const reply = (await ask<{ kind: string; data: unknown }>(message)) ?? {
        kind: "",
        data: null,
      };
      if (reply.kind === "passkey_created" || reply.kind === "passkey_used") return reply.data;
      if (reply.kind === "passkey_exists") {
        throw new Refused("InvalidStateError", "The authenticator was previously registered.");
      }
      if (reply.kind !== "waiting_verification" || signal.aborted) throw new Refused();

      if (!note) {
        note = createPanel();
        note.text(t("Confirm in the OpenPtl window"), "title");
        note.text(
          t("This site requires verifying that it is you. Type the master password there, never on the page."),
        );
      }
      await sleep(POLL_MS);
    }
  } finally {
    note?.close();
  }
}

async function create(request: Request, signal: AbortSignal): Promise<unknown> {
  const found = await available(request, signal);
  if (!found) return null;
  const choice = await choose(signal, (panel, pick) => {
    panel.text(t("Create a passkey in OpenPtl?"), "title");
    panel.text(`${request.username || t("No username")} · ${found.domain}`);
    panel.buttons([
      [t("Create"), pick("create"), true],
      [t("Use the browser"), pick(BROWSER)],
    ]);
  });
  return choice === BROWSER ? null : complete({ kind: "create_passkey", ...request }, signal);
}

const use = (request: Request, item: string, signal: AbortSignal): Promise<unknown> =>
  complete({ kind: "use_passkey", ...request, item }, signal);

async function enter(request: Request, signal: AbortSignal): Promise<unknown> {
  const found = await available(request, signal);
  if (!found?.passkeys.length) return null;
  const choice = await choose(signal, (panel, pick) => {
    panel.text(t("Sign in with your passkey"), "title");
    for (const { id, username } of found.passkeys) panel.row(username, found.domain, pick(id));
    panel.link(t("Use the browser"), pick(BROWSER));
  });
  return choice === BROWSER ? null : use(request, choice as string, signal);
}

/** Answers only when the person picks from the field list. */
function offer(request: Request, signal: AbortSignal): Promise<unknown> {
  return new Promise((resolve, reject) => {
    const waiting: Waiting = {
      list: async () =>
        (await ask<{ passkeys?: Array<{ id: string; username: string }> }>({
          kind: "passkeys",
          ...request,
        }))?.passkeys ?? [],
      use: (id) => use(request, id, signal).then(resolve, reject),
    };
    state.waiting = waiting;
    signal.addEventListener("abort", () => {
      if (state.waiting === waiting) state.waiting = null;
    });
  });
}

const ACTIONS: Record<string, (request: Request, signal: AbortSignal) => Promise<unknown>> = {
  create,
  sign_in: enter,
  offer,
};

declare global {
  // eslint-disable-next-line no-var
  var openptlPasskeysReady: boolean | undefined;
}

export function startPasskeys(): void {
  if (globalThis.openptlPasskeysReady) return;
  globalThis.openptlPasskeysReady = true;
  globalThis.openptlPasskeys = state;

  addEventListener("message", (event: MessageEvent) => {
    const name = String((event.data as { openptl?: string })?.openptl ?? "");
    const action = Object.hasOwn(ACTIONS, name) && ACTIONS[name];
    const [port] = event.ports;
    // This window only: frames and other pages post messages too, and one
    // of them asking on another's behalf is the whole attack.
    if (!action || !port || event.source !== window) return;

    const cancel = new AbortController();
    port.onmessage = () => cancel.abort();
    port.postMessage("received");
    // The panels are text the person reads: the language has to be in force
    // before the first one, and the acknowledgement above cannot wait for it.
    prefsReady()
      .then(() => action((event.data as { data: Request }).data, cancel.signal))
      .then(
        (answer) => port.postMessage(answer),
        (error: Error) => port.postMessage({ error: error.name, message: error.message }),
      );
  });
}

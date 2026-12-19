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
import { createPanel, type Panel } from "./overlay.ts";

const POLL_MS = 800;

/** The page's readiness request, which the field list shows. */
export interface Waiting {
  list(): Promise<Array<{ id: string; usuario: string }>>;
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
const BROWSER = Symbol("navegador");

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
  dominio?: string;
  permitidas?: string[];
  usuario?: string;
  [field: string]: unknown;
}

interface Available {
  dominio: string;
  chaves: Array<{ id: string; usuario: string }>;
  estado?: string;
}

/** The site's keys, after unlocking if need be. */
async function available(request: Request, signal: AbortSignal): Promise<Available | null> {
  const { dominio, permitidas = [] } = request;
  for (let asked = false; ; asked = true) {
    const found = await ask<Available>({ tipo: "chaves", dominio, permitidas });
    if (found?.chaves) return found;
    // With no application there is nothing to offer, and the site must not
    // hang waiting for us.
    if (found?.estado !== "trancado") return null;

    if (!asked) {
      const choice = await choose(signal, (panel, pick) => {
        panel.text("O cofre está trancado", "titulo");
        panel.text("Este site pediu uma chave de acesso.");
        panel.buttons([
          ["Destrancar", pick("abrir"), true],
          ["Usar o navegador", pick(BROWSER)],
        ]);
      });
      if (choice === BROWSER) return null;
      await ask({ tipo: "abrir" });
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
      const reply = (await ask<{ tipo: string; dados: unknown }>(message)) ?? {
        tipo: "",
        dados: null,
      };
      if (reply.tipo === "chave_criada" || reply.tipo === "chave_usada") return reply.dados;
      if (reply.tipo === "chave_ja_existe") {
        throw new Refused("InvalidStateError", "The authenticator was previously registered.");
      }
      if (reply.tipo !== "aguardando_verificacao" || signal.aborted) throw new Refused();

      if (!note) {
        note = createPanel();
        note.text("Confirme na janela do OpenPtl", "titulo");
        note.text(
          "Este site exige verificar que é você. Digite a senha mestre lá, nunca na página.",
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
    panel.text("Criar chave de acesso no OpenPtl?", "titulo");
    panel.text(`${request.usuario || "Sem usuário"} · ${found.dominio}`);
    panel.buttons([
      ["Criar", pick("criar"), true],
      ["Usar o navegador", pick(BROWSER)],
    ]);
  });
  return choice === BROWSER ? null : complete({ tipo: "criar_chave", ...request }, signal);
}

const use = (request: Request, item: string, signal: AbortSignal): Promise<unknown> =>
  complete({ tipo: "usar_chave", ...request, item }, signal);

async function enter(request: Request, signal: AbortSignal): Promise<unknown> {
  const found = await available(request, signal);
  if (!found?.chaves.length) return null;
  const choice = await choose(signal, (panel, pick) => {
    panel.text("Entrar com a chave de acesso", "titulo");
    for (const { id, usuario } of found.chaves) panel.row(usuario, found.dominio, pick(id));
    panel.link("Usar o navegador", pick(BROWSER));
  });
  return choice === BROWSER ? null : use(request, choice as string, signal);
}

/** Answers only when the person picks from the field list. */
function offer(request: Request, signal: AbortSignal): Promise<unknown> {
  return new Promise((resolve, reject) => {
    const waiting: Waiting = {
      list: async () =>
        (await ask<{ chaves?: Array<{ id: string; usuario: string }> }>({
          tipo: "chaves",
          ...request,
        }))?.chaves ?? [],
      use: (id) => use(request, id, signal).then(resolve, reject),
    };
    state.waiting = waiting;
    signal.addEventListener("abort", () => {
      if (state.waiting === waiting) state.waiting = null;
    });
  });
}

const ACTIONS: Record<string, (request: Request, signal: AbortSignal) => Promise<unknown>> = {
  criar: create,
  entrar: enter,
  oferecer: offer,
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
    port.postMessage("recebido");
    action((event.data as { dados: Request }).dados, cancel.signal).then(
      (answer) => port.postMessage(answer),
      (error: Error) => port.postMessage({ erro: error.name, mensagem: error.message }),
    );
  });
}

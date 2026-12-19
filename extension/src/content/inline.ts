/**
 * The OpenPtl icon inside login fields, and the list it opens.
 *
 * The list carries only names and users. Choosing one sends the id to the
 * background, and it is the background that asks for the password and
 * fills — a secret never travels to a content script that the page shares
 * a process with.
 *
 * This is the file the manifest and `executeScript` name; it pulls in the
 * detection and the overlay, so the three can never be out of step.
 */
import { api } from "../browser.ts";
import { fill, find, look, write } from "./detect.ts";
import { createHost, createPanel, honest, LOGO } from "./overlay.ts";
import { startCapture } from "./capture.ts";

declare global {
  // eslint-disable-next-line no-var
  var openptlInline: boolean | undefined;
  // eslint-disable-next-line no-var
  var openptlPasskeys:
    | {
        waiting:
          | { list(): Promise<Array<{ id: string; usuario: string }>>; use(id: string): void }
          | null;
      }
    | undefined;
}

// Turning the option on injects into open tabs, which may already have it.
if (!globalThis.openptlInline) {
  globalThis.openptlInline = true;
  start();
  // Same bundle, same injection: the icon and the save offer always agree
  // about what a form is because they read the same detection.
  startCapture();
}

function start(): void {
  const SIZE = 22;
  const GAP = 8;
  const WAIT_MS = 250;

  const { host, root } = createHost(false);
  const icons = new Map<HTMLInputElement, HTMLButtonElement>();
  const shownAt = performance.now();

  const ask = <T>(message: unknown): Promise<T | null> =>
    api.runtime.sendMessage(message).catch(() => null) as Promise<T | null>;

  const CLOSED: Record<string, [string, string]> = {
    app_fechado: ["O OpenPtl está fechado", "Abra o aplicativo neste computador"],
    trancado: ["O cofre está trancado", "Clique para destrancar"],
    nao_pareado: ["Extensão não conectada", "Clique para conectar ao OpenPtl"],
    aguardando: ["Falta confirmar no OpenPtl", "Clique para ver o código"],
  };

  interface ListAnswer {
    logins: Array<{ id: string; titulo: string; usuario: string }>;
    estado?: string;
  }

  async function openMenu(field: HTMLInputElement): Promise<void> {
    const answer = (await ask<ListAnswer>({ tipo: "lista" })) ?? {
      logins: [],
      estado: "app_fechado",
    };
    const { logins, estado } = answer;
    const { fresh = [] } = find();
    const waiting = globalThis.openptlPasskeys?.waiting;
    const passkeys = estado || !waiting ? [] : await waiting.list();

    const panel = createPanel(field);
    const then = (action: () => void) => () => {
      panel.close();
      action();
    };

    const openWindow = then(async () => {
      if (await ask({ tipo: "abrir" })) return;
      // The browser refuses `openPopup` outside a gesture it recognizes;
      // saying so is better than a button that silently does nothing.
      const note = createPanel(field);
      note.text("Clique no ícone do OpenPtl na barra do navegador.");
    });

    if (estado) {
      const [title, subtitle] = CLOSED[estado] ?? CLOSED["app_fechado"]!;
      panel.row(title, subtitle, openWindow);
    } else if (fresh.includes(field)) {
      panel.row(
        "Usar uma senha nova",
        "Gera, preenche e guarda no histórico do Gerador",
        then(async () => {
          const password = await ask<string>({ tipo: "gerar" });
          if (password) for (const target of fresh) write(target, password);
        }),
      );
    } else {
      for (const { id, usuario } of passkeys) {
        panel.row(usuario, "Chave de acesso", then(() => waiting!.use(id)));
      }
      for (const { id, titulo, usuario } of logins) {
        panel.row(
          titulo,
          usuario || "Sem usuário",
          then(() => void ask({ tipo: "usar", item: id })),
        );
      }
      if (!logins.length && !passkeys.length) {
        panel.row("Nenhum login para este site", "Abrir o OpenPtl para adicionar", openWindow);
      }
    }

    if (!estado) panel.link("Abrir o OpenPtl", openWindow);
    panel.focus();
  }

  function createIcon(field: HTMLInputElement): HTMLButtonElement {
    const button = document.createElement("button");
    button.type = "button";
    button.title = "Preencher com o OpenPtl";
    button.setAttribute("aria-label", button.title);
    button.style.cssText = `all:initial;position:absolute;width:${SIZE}px;height:${SIZE}px;cursor:pointer;background:url("${LOGO}") center/contain no-repeat`;
    // Without this the field loses focus before the click lands.
    button.addEventListener("mousedown", (event) => event.preventDefault());
    button.addEventListener("click", (event) => {
      if (honest(host, event, shownAt)) void openMenu(field);
    });
    root.append(button);
    return button;
  }

  function targets(): HTMLInputElement[] {
    if (document.visibilityState !== "visible") return [];
    const { user, password, code = [], fresh = [] } = find();
    return [user, password, code[0], fresh[0]].filter(
      (field): field is HTMLInputElement =>
        Boolean(field) && field!.getBoundingClientRect().width > 80,
    );
  }

  function place(): void {
    const fields = targets();
    for (const [field, button] of icons) {
      if (fields.includes(field)) continue;
      button.remove();
      icons.delete(field);
    }
    if (!fields.length) {
      host.remove();
      return;
    }
    if (!host.isConnected) document.documentElement.append(host);

    // Where `absolute` starts depends on the site; measure, do not assume.
    const base = host.getBoundingClientRect();
    for (const field of fields) {
      const button = icons.get(field) ?? createIcon(field);
      icons.set(field, button);
      const box = field.getBoundingClientRect();
      button.style.left = `${box.right - base.left - SIZE - GAP}px`;
      button.style.top = `${box.top - base.top + (box.height - SIZE) / 2}px`;
    }
  }

  let scheduled = false;
  function schedule(): void {
    if (scheduled) return;
    scheduled = true;
    // Wait, and only then ask for idle time: an animated page should not
    // pay for our layout work on every frame.
    setTimeout(() => {
      requestIdleCallback(
        () => {
          scheduled = false;
          place();
        },
        { timeout: 1000 },
      );
    }, WAIT_MS);
  }

  // `class` and `style` are left out: animation changes them constantly.
  // What they show or hide surfaces in the focus and transition events.
  new MutationObserver(schedule).observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["type", "hidden", "disabled", "readonly"],
    childList: true,
    subtree: true,
  });
  for (const name of [
    "scroll",
    "resize",
    "focusin",
    "click",
    "transitionend",
    "animationend",
    "visibilitychange",
  ]) {
    addEventListener(name, schedule, { capture: true, passive: true });
  }
  schedule();
}

// `executeScript` injects this bundle and then calls these by name, so they
// have to be reachable from the page world's globalThis: a module export is
// invisible to it.
globalThis.openptlForms = { look, fill };

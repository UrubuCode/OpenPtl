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
import { prefsReady } from "../background/prefs.ts";
import { t } from "../lang/index.ts";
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
          | { list(): Promise<Array<{ id: string; username: string }>>; use(id: string): void }
          | null;
      }
    | undefined;
}

// Turning the option on injects into open tabs, which may already have it.
if (!globalThis.openptlInline) {
  globalThis.openptlInline = true;
  // The icon's tooltip is text, so it waits for the language like the rest.
  void prefsReady().then(start);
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

  /** Title and subtitle for a vault that cannot answer, by the application's own state name. */
  function closedNotice(state: string): [string, string] {
    switch (state) {
      case "locked":
        return [t("The vault is locked"), t("Click to unlock")];
      case "not_paired":
        return [t("Extension not connected"), t("Click to connect to OpenPtl")];
      case "waiting":
        return [t("Needs confirming in OpenPtl"), t("Click to see the code")];
      default:
        return [t("OpenPtl is closed"), t("Open the application on this computer")];
    }
  }

  interface ListAnswer {
    logins: Array<{ id: string; title: string; username: string }>;
    state?: string;
  }

  async function openMenu(field: HTMLInputElement): Promise<void> {
    // The language is in force only once the preference has been read.
    await prefsReady();
    const answer = (await ask<ListAnswer>({ kind: "list" })) ?? {
      logins: [],
      state: "app_closed",
    };
    const { logins, state } = answer;
    const { fresh = [] } = find();
    const waiting = globalThis.openptlPasskeys?.waiting;
    const passkeys = state || !waiting ? [] : await waiting.list();

    const panel = createPanel(field);
    const then = (action: () => void) => () => {
      panel.close();
      action();
    };

    const openWindow = then(async () => {
      if (await ask({ kind: "open" })) return;
      // The browser refuses `openPopup` outside a gesture it recognizes;
      // saying so is better than a button that silently does nothing.
      const note = createPanel(field);
      note.text(t("Click the OpenPtl icon on the browser toolbar."));
    });

    if (state) {
      const [title, subtitle] = closedNotice(state);
      panel.row(title, subtitle, openWindow);
    } else if (fresh.includes(field)) {
      panel.row(
        t("Use a new password"),
        t("Generates, fills and keeps it in the Generator history"),
        then(async () => {
          const password = await ask<string>({ kind: "generate" });
          if (password) for (const target of fresh) write(target, password);
        }),
      );
    } else {
      for (const { id, username } of passkeys) {
        panel.row(username, t("Passkey"), then(() => waiting!.use(id)));
      }
      for (const { id, title, username } of logins) {
        panel.row(
          title,
          username || t("No username"),
          then(() => void ask({ kind: "use", item: id })),
        );
      }
      if (!logins.length && !passkeys.length) {
        panel.row(t("No login for this site"), t("Open OpenPtl to add one"), openWindow);
      }
    }

    if (!state) panel.link(t("Open OpenPtl"), openWindow);
    panel.focus();
  }

  function createIcon(field: HTMLInputElement): HTMLButtonElement {
    const button = document.createElement("button");
    button.type = "button";
    // `start()` only runs after the preference was read, so the language is
    // already in force when the tooltip is made.
    button.title = t("Fill with OpenPtl");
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

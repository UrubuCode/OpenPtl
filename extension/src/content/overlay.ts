/**
 * The pieces the extension draws inside the page: the field icon, the
 * list, and the questions.
 *
 * All of it lives in a CLOSED shadow root, which the page cannot read. The
 * page can still move the element from outside, so every click checks that
 * what the person saw was really visible and on top — otherwise a site
 * could park an invisible OpenPtl panel under a "Play" button and harvest
 * whatever the click produced.
 */

// A random tag name, and nothing loaded from the extension: a site should
// not be able to tell that OpenPtl is installed.
const letters = [...crypto.getRandomValues(new Uint8Array(10))].map((byte) =>
  String.fromCharCode(97 + (byte % 26)),
);
const TAG = `${letters.slice(0, 5).join("")}-${letters.slice(5).join("")}`;

export const LOGO = `data:image/svg+xml,${encodeURIComponent(
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="32" height="32" rx="8" fill="#4589f7"/><g fill="none" stroke="#fff" stroke-linecap="round" stroke-linejoin="round" stroke-width="2.2"><rect x="6" y="7" width="20" height="14" rx="2.5"/><path d="M12 25.5h8M16 14.5V17"/></g><circle cx="16" cy="12.6" r="1.9" fill="#fff"/></svg>',
)}`;

/** A click before this belongs to whoever was about to click something else. */
const SETTLE_MS = 350;

const STYLE = `
  * { box-sizing: border-box; margin: 0; }
  .box { position: absolute; display: grid; gap: 8px; padding: 14px; border: 1px solid light-dark(#c3c8d4, #383b45); border-radius: 12px; background: light-dark(#fff, #191a1f); color: light-dark(#181b23, #e7e9ef); font: 13px/1.45 "Segoe UI", system-ui, sans-serif; box-shadow: 0 8px 28px rgb(0 0 0 / 28%); color-scheme: light dark; overflow-wrap: anywhere; }
  .titulo { display: flex; align-items: center; gap: 9px; font-size: 14px; font-weight: 600; }
  .titulo::before { content: ""; width: 20px; height: 20px; background: url('${LOGO}') center/contain no-repeat; flex: none; }
  p, small { color: light-dark(#5b6374, #949cac); }
  button { font: inherit; color: inherit; border: 0; background: none; border-radius: 8px; cursor: pointer; }
  button:focus-visible { outline: 2px solid light-dark(#1f62d0, #7aaefa); outline-offset: 1px; }
  .buttons { display: flex; gap: 8px; flex-wrap: wrap; }
  .buttons button { padding: 8px 13px; border: 1px solid light-dark(#c3c8d4, #383b45); }
  .buttons .main { border-color: transparent; background: light-dark(#1f62d0, #4589f7); color: light-dark(#fff, #08142b); font-weight: 600; }
  .link { justify-self: start; padding: 2px 0; color: light-dark(#1f62d0, #7aaefa); font-size: 12px; }
  .list { padding: 6px; gap: 2px; }
  .row { display: block; width: 100%; padding: 8px 10px; text-align: start; }
  .row:hover, .row:focus-visible { background: light-dark(#eceff6, #282b33); }
  .row b, .row small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .row b { font-size: 13px; font-weight: 600; }
  .row small { font-size: 12px; }
`;

export interface Host {
  host: HTMLElement;
  root: ShadowRoot;
}

export function createHost(fixed: boolean): Host {
  const host = document.createElement(TAG);
  host.style.cssText = `all:initial;position:${fixed ? "fixed" : "absolute"};top:0;left:0;z-index:2147483647`;
  return { host, root: host.attachShadow({ mode: "closed" }) };
}

/**
 * Is the element in sight, and is it the one receiving the click there?
 *
 * Four checks, each for a different trick: `isTrusted` rejects a synthetic
 * click, visibility and opacity reject a hidden overlay, `elementFromPoint`
 * rejects one covered by the page, and the settle time rejects a panel that
 * appeared under a cursor already on its way down.
 */
export function honest(host: HTMLElement, event: MouseEvent, since: number): boolean {
  const visible = host.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true });
  const faded = Number(getComputedStyle(host).opacity) < 0.9;
  const onTop =
    event.detail === 0 || document.elementFromPoint(event.clientX, event.clientY) === host;
  return event.isTrusted && visible && !faded && onTop && performance.now() - since > SETTLE_MS;
}

export interface Panel {
  onclose: (() => void) | null;
  close(): void;
  text(text: string, className?: string): void;
  buttons(items: Array<[string, () => void, boolean?]>): void;
  link(label: string, action: () => void): void;
  row(title: string, subtitle: string, action: () => void): void;
  focus(): void;
}

let panel: Panel | null = null;

/**
 * A floating box, one at a time. With no anchor it sits in the page's
 * corner; with one, under the field.
 */
export function createPanel(anchor?: HTMLElement): Panel {
  panel?.close();
  const { host, root } = createHost(!anchor);

  const style = document.createElement("style");
  style.textContent = STYLE;
  const box = document.createElement("div");
  box.className = anchor ? "box list" : "box";
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-label", "OpenPtl");
  root.append(style, box);
  document.documentElement.append(host);
  const since = performance.now();

  if (anchor) {
    const base = host.getBoundingClientRect();
    const field = anchor.getBoundingClientRect();
    box.style.left = `${field.left - base.left}px`;
    box.style.top = `${field.bottom - base.top + 4}px`;
    box.style.width = `${Math.min(360, Math.max(240, field.width))}px`;
  } else {
    box.style.cssText = "top:16px;width:min(340px, calc(100vw - 32px))";
    box.style.left = "calc(100vw - min(340px, 100vw - 32px) - 32px)";
  }

  const add = (name: string, className = "", text = ""): HTMLElement => {
    const element = document.createElement(name);
    if (className) element.className = className;
    if (text) element.textContent = text;
    return element;
  };

  const onClick = (element: HTMLElement, action: () => void): void => {
    element.addEventListener("click", (event) => {
      if (honest(host, event, since)) action();
    });
  };

  const outside = (event: PointerEvent): void => {
    if (anchor && !event.composedPath().includes(host)) self.close();
  };
  const escape = (event: KeyboardEvent): void => {
    if (event.key === "Escape") self.close();
  };

  const self: Panel = {
    onclose: null,
    close() {
      host.remove();
      removeEventListener("pointerdown", outside, true);
      removeEventListener("keydown", escape, true);
      if (panel === self) panel = null;
      self.onclose?.();
    },
    text: (text, className = "") => {
      box.append(add("p", className, text));
    },
    buttons(items) {
      const line = add("div", "buttons");
      for (const [label, action, main] of items) {
        const button = add("button", main ? "main" : "", label);
        onClick(button, action);
        line.append(button);
      }
      box.append(line);
    },
    link(label, action) {
      const button = add("button", "link", label);
      onClick(button, action);
      box.append(button);
    },
    /** A two-line row, with arrow keys moving between them. */
    row(title, subtitle, action) {
      const button = add("button", "row");
      button.append(add("b", "", title), add("small", "", subtitle));
      onClick(button, action);
      button.addEventListener("keydown", (event) => {
        const step = { ArrowDown: "nextElementSibling", ArrowUp: "previousElementSibling" }[
          event.key
        ];
        if (!step) return;
        event.preventDefault();
        (button[step as "nextElementSibling"] as HTMLElement | null)?.focus?.();
      });
      box.append(button);
    },
    focus: () => box.querySelector("button")?.focus(),
  };

  addEventListener("pointerdown", outside, true);
  addEventListener("keydown", escape, true);
  panel = self;
  return self;
}

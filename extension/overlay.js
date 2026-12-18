// Peças que a extensão desenha dentro da página: o ícone nos campos, a lista e
// as perguntas. Script comum, injetado depois de `detect.js`.
//
// Tudo vive num shadow root fechado, que a página não lê. Ela ainda pode mexer
// no elemento por fora, então cada clique confere se o que o usuário viu estava
// mesmo visível e por cima.

globalThis.openptlOverlay ??= (() => {
  // Nome sorteado e nada carregado da extensão: um site não deve descobrir que
  // o OpenPtl está instalado.
  const letters = [...crypto.getRandomValues(new Uint8Array(10))].map((byte) => String.fromCharCode(97 + (byte % 26)));
  const TAG = `${letters.slice(0, 5).join("")}-${letters.slice(5).join("")}`;
  const LOGO = `data:image/svg+xml,${encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="32" height="32" rx="8" fill="#4589f7"/><g fill="none" stroke="#fff" stroke-linecap="round" stroke-linejoin="round" stroke-width="2.2"><rect x="6" y="7" width="20" height="14" rx="2.5"/><path d="M12 25.5h8M16 14.5V17"/></g><circle cx="16" cy="12.6" r="1.9" fill="#fff"/></svg>')}`;
  /** Clique antes disso é de quem ia clicar em outra coisa. */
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

  function createHost(fixed) {
    const host = document.createElement(TAG);
    host.style.cssText = `all:initial;position:${fixed ? "fixed" : "absolute"};top:0;left:0;z-index:2147483647`;
    return { host, root: host.attachShadow({ mode: "closed" }) };
  }

  /** O elemento está à vista e é ele que recebe o clique naquele ponto? */
  function honest(host, event, since) {
    const visible = host.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true });
    const faded = Number(getComputedStyle(host).opacity) < 0.9;
    const onTop = event.detail === 0 || document.elementFromPoint(event.clientX, event.clientY) === host;
    return event.isTrusted && visible && !faded && onTop && performance.now() - since > SETTLE_MS;
  }

  let panel;

  /**
   * Caixa flutuante, uma por vez. Sem `anchor`, no canto da página; com ele,
   * embaixo do campo.
   */
  function createPanel(anchor) {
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

    const add = (name, className, text) => {
      const element = document.createElement(name);
      if (className) element.className = className;
      if (text) element.textContent = text;
      return element;
    };
    const onClick = (element, action) =>
      element.addEventListener("click", (event) => {
        if (honest(host, event, since)) action();
      });

    const outside = (event) => {
      if (anchor && !event.composedPath().includes(host)) self.close();
    };
    const escape = (event) => {
      if (event.key === "Escape") self.close();
    };
    const self = {
      /** Chamado ao fechar, por qualquer motivo. */
      onclose: null,
      close() {
        host.remove();
        removeEventListener("pointerdown", outside, true);
        removeEventListener("keydown", escape, true);
        if (panel === self) panel = null;
        self.onclose?.();
      },
      text: (text, className = "") => box.append(add("p", className, text)),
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
      /** Linha de duas alturas, com setas do teclado entre elas. */
      row(title, subtitle, action) {
        const button = add("button", "row");
        button.append(add("b", "", title), add("small", "", subtitle));
        onClick(button, action);
        button.addEventListener("keydown", (event) => {
          const step = { ArrowDown: "nextElementSibling", ArrowUp: "previousElementSibling" }[event.key];
          if (!step) return;
          event.preventDefault();
          button[step]?.focus?.();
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

  return { createHost, createPanel, honest, LOGO };
})();

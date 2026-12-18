// Ícone do OpenPtl dentro dos campos de login, e a lista que ele abre. Vem
// depois de `detect.js` e `overlay.js`.
//
// A lista traz só nome e usuário. Escolher um manda o id ao fundo, e é ele que
// pede a senha e preenche.

(() => {
  // Ligar a opção injeta nas abas abertas, que podem já ter o ícone.
  if (globalThis.openptlInline) return;
  globalThis.openptlInline = true;

  const api = globalThis.browser ?? globalThis.chrome;
  const { find, write } = globalThis.openptlForms;
  const { createHost, createPanel, honest, LOGO } = globalThis.openptlOverlay;
  const SIZE = 22;
  const GAP = 8;
  const WAIT_MS = 250;

  const { host, root } = createHost(false);
  const icons = new Map();
  const shownAt = performance.now();
  const ask = (message) => api.runtime.sendMessage(message).catch(() => null);

  const CLOSED = {
    app_fechado: ["O OpenPtl está fechado", "Abra o aplicativo neste computador"],
    trancado: ["O cofre está trancado", "Clique para destrancar"],
    nao_pareado: ["Extensão não conectada", "Clique para conectar ao OpenPtl"],
    aguardando: ["Falta confirmar no OpenPtl", "Clique para ver o código"],
  };

  async function openMenu(field) {
    const { logins, estado } = (await ask({ tipo: "lista" })) ?? { estado: "app_fechado" };
    const { fresh = [] } = find();
    const { waiting } = globalThis.openptlPasskeys ?? {};
    const passkeys = estado || !waiting ? [] : await waiting.list();
    const panel = createPanel(field);
    const then = (action) => () => {
      panel.close();
      action();
    };
    const openWindow = then(async () => {
      if (await ask({ tipo: "abrir" })) return;
      const note = createPanel(field);
      note.text("Clique no ícone do OpenPtl na barra do navegador.");
    });

    if (estado) {
      panel.row(...(CLOSED[estado] ?? CLOSED.app_fechado), openWindow);
    } else if (fresh.includes(field)) {
      panel.row("Usar uma senha nova", "Gera, preenche e guarda no histórico do Gerador", then(async () => {
        const password = await ask({ tipo: "gerar" });
        if (password) for (const target of fresh) write(target, password);
      }));
    } else {
      for (const { id, usuario } of passkeys) {
        panel.row(usuario, "Chave de acesso", then(() => waiting.use(id)));
      }
      for (const { id, titulo, usuario } of logins) {
        panel.row(titulo, usuario || "Sem usuário", then(() => ask({ tipo: "usar", item: id })));
      }
      if (!logins.length && !passkeys.length) panel.row("Nenhum login para este site", "Abrir o OpenPtl para adicionar", openWindow);
    }
    if (!estado) panel.link("Abrir o OpenPtl", openWindow);
    panel.focus();
  }

  function createIcon(field) {
    const button = document.createElement("button");
    button.type = "button";
    button.title = "Preencher com o OpenPtl";
    button.setAttribute("aria-label", button.title);
    button.style.cssText = `all:initial;position:absolute;width:${SIZE}px;height:${SIZE}px;cursor:pointer;background:url("${LOGO}") center/contain no-repeat`;
    // Sem isto o campo perde o foco antes do clique.
    button.addEventListener("mousedown", (event) => event.preventDefault());
    button.addEventListener("click", (event) => {
      if (honest(host, event, shownAt)) openMenu(field);
    });
    root.append(button);
    return button;
  }

  function targets() {
    if (document.visibilityState !== "visible") return [];
    const { user, password, code = [], fresh = [] } = find();
    return [user, password, code[0], fresh[0]].filter((field) => field?.getBoundingClientRect().width > 80);
  }

  function place() {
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
    // A origem do `absolute` depende do site; mede em vez de supor.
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
  function schedule() {
    if (scheduled) return;
    scheduled = true;
    // Espera e só então pede tempo ocioso: página animada não paga por isto.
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

  // `class` e `style` ficam de fora: animação os muda sem parar. O que elas
  // mostram ou escondem aparece nos eventos de foco e de transição.
  new MutationObserver(schedule).observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["type", "hidden", "disabled", "readonly"],
    childList: true,
    subtree: true,
  });
  for (const name of ["scroll", "resize", "focusin", "click", "transitionend", "animationend", "visibilitychange"]) {
    addEventListener(name, schedule, { capture: true, passive: true });
  }
  schedule();
})();

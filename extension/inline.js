// Ícone do OpenPtl dentro dos campos de login. Só roda se o usuário ligar a
// opção, que pede permissão para todos os sites. Vem depois de `detect.js`.
//
// Não conhece login nenhum e não fala com o OpenPtl: o clique só abre a janela
// da extensão, que a página não alcança. Por isso não há o que roubar aqui.

(() => {
  // Ligar a opção injeta nas abas abertas, que podem já ter o ícone.
  if (globalThis.openptlInline) return;
  globalThis.openptlInline = true;

  const api = globalThis.browser ?? globalThis.chrome;
  const { find } = globalThis.openptlForms;
  const SIZE = 22;
  const GAP = 8;
  const WAIT_MS = 250;
  // Desenhado aqui: um arquivo da extensão alcançável pela página diria a
  // qualquer site que o OpenPtl está instalado. Pelo mesmo motivo o nome do
  // elemento é sorteado.
  const ICON = `url("data:image/svg+xml,${encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="32" height="32" rx="8" fill="#4589f7"/><g fill="none" stroke="#fff" stroke-linecap="round" stroke-linejoin="round" stroke-width="2.2"><rect x="6" y="7" width="20" height="14" rx="2.5"/><path d="M12 25.500h8M16 14.500v2.500"/></g><circle cx="16" cy="12.600" r="1.900" fill="#fff"/></svg>')}")`;
  const letters = [...crypto.getRandomValues(new Uint8Array(10))].map((byte) => String.fromCharCode(97 + (byte % 26)));

  const host = document.createElement(`${letters.slice(0, 5).join("")}-${letters.slice(5).join("")}`);
  host.style.cssText = "all:initial;position:absolute;top:0;left:0;z-index:2147483647";
  // Fechado: a página não lê nem mexe no que há dentro.
  const root = host.attachShadow({ mode: "closed" });
  const icons = new Map();

  function createIcon() {
    const button = document.createElement("button");
    button.type = "button";
    button.title = "Preencher com o OpenPtl";
    button.setAttribute("aria-label", button.title);
    button.style.cssText = `all:initial;position:absolute;width:${SIZE}px;height:${SIZE}px;cursor:pointer;background:center/contain no-repeat`;
    button.style.backgroundImage = ICON;
    // Sem isto o campo perde o foco antes do clique.
    button.addEventListener("mousedown", (event) => event.preventDefault());
    button.addEventListener("click", async (event) => {
      // Só gente: script da página não abre a janela.
      if (!event.isTrusted) return;
      const opened = await api.runtime.sendMessage({ tipo: "abrir" }).catch(() => false);
      if (!opened) button.title = "Clique no ícone do OpenPtl na barra do navegador";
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
      const button = icons.get(field) ?? createIcon();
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

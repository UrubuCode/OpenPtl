// Ícone do OpenPtl dentro dos campos de login. Só roda se o usuário ligar a
// opção, que pede permissão para todos os sites.
//
// Não conhece login nenhum e não fala com o OpenPtl: o clique só abre a janela
// da extensão, que a página não alcança. Por isso não há o que roubar aqui.

(() => {
  // Ligar a opção injeta nas abas abertas, que podem já ter o ícone.
  if (globalThis.openptlInline) return;
  globalThis.openptlInline = true;

  const api = globalThis.browser ?? globalThis.chrome;
  const SIZE = 22;
  const GAP = 8;

  const host = document.createElement("openptl-icons");
  host.style.cssText = "all:initial;position:absolute;top:0;left:0;z-index:2147483647";
  // Fechado: a página não lê nem mexe no que há dentro.
  const root = host.attachShadow({ mode: "closed" });
  const icons = new Map();

  function usable(field) {
    const box = field.getBoundingClientRect();
    return (
      !field.disabled &&
      !field.readOnly &&
      box.width > 80 &&
      box.height > 16 &&
      field.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })
    );
  }

  /** Senhas de login e o campo de usuário logo antes de cada uma. */
  function loginFields() {
    const inputs = [...document.querySelectorAll("input")].filter(usable);
    const found = new Set();
    for (const [index, field] of inputs.entries()) {
      if (field.type !== "password" || field.autocomplete === "new-password") continue;
      found.add(field);
      const user = inputs
        .slice(0, index)
        .filter((other) => ["text", "email", "tel"].includes(other.type) && other.form === field.form)
        .at(-1);
      if (user) found.add(user);
    }
    for (const field of inputs) {
      if (field.autocomplete.split(" ").includes("username")) found.add(field);
    }
    return found;
  }

  function createIcon() {
    const button = document.createElement("button");
    button.type = "button";
    button.title = "Preencher com o OpenPtl";
    button.setAttribute("aria-label", button.title);
    button.style.cssText = `all:initial;position:absolute;width:${SIZE}px;height:${SIZE}px;cursor:pointer;border-radius:6px;background:url("${api.runtime.getURL("icons/48.png")}") center/contain no-repeat`;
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

  function place() {
    const fields = document.visibilityState === "visible" ? loginFields() : new Set();
    for (const [field, button] of icons) {
      if (fields.has(field)) continue;
      button.remove();
      icons.delete(field);
    }
    if (!fields.size) {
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
    setTimeout(() => {
      scheduled = false;
      place();
    }, 100);
  }

  new MutationObserver(schedule).observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["class", "style", "type", "hidden", "disabled"],
    childList: true,
    subtree: true,
  });
  for (const name of ["scroll", "resize", "focusin", "transitionend", "visibilitychange"]) {
    addEventListener(name, schedule, { capture: true, passive: true });
  }
  schedule();
})();

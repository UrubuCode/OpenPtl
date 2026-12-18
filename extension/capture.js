// Percebe um login enviado e, se deu certo, pergunta se quer guardar. Vem
// depois de `detect.js` e `overlay.js`.
//
// "Deu certo" é o formulário de senha sumir, na mesma página ou na seguinte.
// Senha errada costuma deixar o formulário no lugar, e aí não se pergunta nada.

(() => {
  if (globalThis.openptlCapture) return;
  globalThis.openptlCapture = true;

  const api = globalThis.browser ?? globalThis.chrome;
  const { find } = globalThis.openptlForms;
  const { createPanel } = globalThis.openptlOverlay;
  const WATCH_MS = 10_000;
  const STEP_MS = 400;
  const SETTLE_MS = 900;

  const ask = (message) => api.runtime.sendMessage(message).catch(() => null);
  const hasPassword = () => ["login", "cadastro", "troca"].includes(find().kind);

  let watching;
  /** Já houve envio nesta página: quem decide a oferta é `watch`. */
  let sent = false;

  function watch() {
    clearInterval(watching);
    const end = Date.now() + WATCH_MS;
    watching = setInterval(async () => {
      const gone = !hasPassword();
      if (!gone && Date.now() < end) return;
      clearInterval(watching);
      if (gone) offer(await ask({ tipo: "login_sumiu" }));
    }, STEP_MS);
  }

  function capture() {
    const { kind, user, password, fresh } = find();
    const usuario = user?.value.trim() ?? "";
    if (kind === "usuario") {
      if (usuario) ask({ tipo: "usuario_enviado", usuario });
      return;
    }
    const senha = (fresh?.[0] ?? password)?.value;
    if (!senha) return;
    sent = true;
    ask({ tipo: "login_enviado", usuario, senha });
    watch();
  }

  // Na captura: o site pode parar o evento ou limpar os campos logo depois.
  addEventListener("submit", capture, { capture: true });
  addEventListener(
    "keydown",
    (event) => {
      if (event.isTrusted && event.key === "Enter" && event.composedPath()[0].localName === "input") capture();
    },
    { capture: true },
  );
  addEventListener(
    "click",
    (event) => {
      if (!event.isTrusted) return;
      const pressed = event
        .composedPath()
        .some((node) => node.matches?.('button, input[type="submit"], input[type="button"], [role="button"], a'));
      if (pressed) capture();
    },
    { capture: true },
  );

  function offer(found) {
    if (!found) return;
    const update = found.acao === "atualizar";
    const panel = createPanel();
    const answer = async (resposta) => {
      panel.close();
      const said = await ask({ tipo: "oferta_respondida", resposta });
      if (!said) return;
      const note = createPanel();
      note.text(said, "titulo");
      setTimeout(note.close, 3000);
    };
    panel.text(update ? "Atualizar a senha no OpenPtl?" : "Salvar este login no OpenPtl?", "titulo");
    panel.text([found.usuario || "Sem usuário", update ? found.titulo : found.host].join(" · "));
    panel.buttons([
      [update ? "Atualizar" : "Salvar", () => answer("sim"), true],
      ["Revisar", () => answer("revisar")],
      ["Agora não", () => answer("nao")],
    ]);
    panel.link("Nunca neste site", () => answer("nunca"));
  }

  // O login pode ter terminado na página anterior. Espera a página assentar:
  // a tela de "senha errada" às vezes é montada depois.
  setTimeout(async () => {
    // Com um envio rápido, duas ofertas disputariam a tela e o clique se perderia.
    if (window === top && !sent) offer(await ask({ tipo: "pagina_chegou", pede_senha: hasPassword() }));
  }, SETTLE_MS);
})();

// Chaves de acesso, no mundo isolado: recebe o pedido de `passkeys-page.js`,
// pergunta ao usuário e repassa ao fundo. Vem depois de `overlay.js`.

(() => {
  if (globalThis.openptlPasskeys) return;
  const api = globalThis.browser ?? globalThis.chrome;
  const { createPanel } = globalThis.openptlOverlay;
  const POLL_MS = 800;

  /** Pedido de prontidão da página, que a lista no campo mostra. */
  const state = (globalThis.openptlPasskeys = { waiting: null });

  const ask = (message) => api.runtime.sendMessage(message).catch(() => null);
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

  /** O usuário recusou ou fechou. O texto é o mesmo que o navegador usa. */
  class Refused extends Error {
    constructor(name = "NotAllowedError", message = "The operation either timed out or was not allowed.") {
      super(message);
      this.name = name;
    }
  }
  /** Que o navegador atenda. */
  const BROWSER = Symbol("navegador");

  /** Mostra uma caixa e espera a escolha. Fechar sem escolher recusa. */
  function choose(signal, build) {
    return new Promise((resolve, reject) => {
      const panel = createPanel();
      const cancel = () => panel.close();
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

  /** Chaves do site, depois de destrancar se preciso. */
  async function available({ dominio, permitidas = [] }, signal) {
    for (let asked = false; ; asked = true) {
      const found = await ask({ tipo: "chaves", dominio, permitidas });
      if (found?.chaves) return found;
      // Sem o aplicativo não há o que oferecer, e o site não deve travar.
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

  /** Repete enquanto a senha mestre não for digitada no aplicativo. */
  async function complete(message, signal) {
    let note;
    try {
      for (;;) {
        const { tipo, dados } = (await ask(message)) ?? {};
        if (tipo === "chave_criada" || tipo === "chave_usada") return dados;
        if (tipo === "chave_ja_existe") {
          throw new Refused("InvalidStateError", "The authenticator was previously registered.");
        }
        if (tipo !== "aguardando_verificacao" || signal.aborted) throw new Refused();
        if (!note) {
          note = createPanel();
          note.text("Confirme na janela do OpenPtl", "titulo");
          note.text("Este site exige verificar que é você. Digite a senha mestre lá, nunca na página.");
        }
        await sleep(POLL_MS);
      }
    } finally {
      note?.close();
    }
  }

  async function create(request, signal) {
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

  const use = (request, item, signal) => complete({ tipo: "usar_chave", ...request, item }, signal);

  async function enter(request, signal) {
    const found = await available(request, signal);
    if (!found?.chaves.length) return null;
    const choice = await choose(signal, (panel, pick) => {
      panel.text("Entrar com a chave de acesso", "titulo");
      for (const { id, usuario } of found.chaves) panel.row(usuario, found.dominio, pick(id));
      panel.link("Usar o navegador", pick(BROWSER));
    });
    return choice === BROWSER ? null : use(request, choice, signal);
  }

  /** Só responde quando o usuário escolhe na lista do campo. */
  function offer(request, signal) {
    return new Promise((resolve, reject) => {
      const waiting = {
        list: async () => (await ask({ tipo: "chaves", ...request }))?.chaves ?? [],
        use: (id) => use(request, id, signal).then(resolve, reject),
      };
      state.waiting = waiting;
      signal.addEventListener("abort", () => {
        if (state.waiting === waiting) state.waiting = null;
      });
    });
  }

  const ACTIONS = { criar: create, entrar: enter, oferecer: offer };

  addEventListener("message", (event) => {
    const action = Object.hasOwn(ACTIONS, event.data?.openptl ?? "") && ACTIONS[event.data.openptl];
    const [port] = event.ports;
    // Só esta janela: quadros e outras páginas também mandam mensagens.
    if (!action || !port || event.source !== window) return;
    const cancel = new AbortController();
    port.onmessage = () => cancel.abort();
    port.postMessage("recebido");
    action(event.data.dados, cancel.signal).then(
      (answer) => port.postMessage(answer),
      (error) => port.postMessage({ erro: error.name, mensagem: error.message }),
    );
  });
})();

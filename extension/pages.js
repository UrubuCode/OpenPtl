// Lado do fundo para o que roda dentro das páginas: quais scripts entram, a
// lista nos campos, a oferta de salvar e o número no ícone.
//
// O script na página nunca recebe senha guardada. O endereço vem sempre da aba,
// e não do que o script diz.

import { api } from "./api.js";
import { saveDraft } from "./draft.js";
import { fillTab, originOf } from "./fill-tab.js";
import { rememberGenerated } from "./history.js";
import { ALL_SITES } from "./inline-option.js";
import { generate } from "./password.js";
import { loadPrefs, pref, setPref } from "./prefs.js";
import { onFlashEnd, openWindow } from "./quick.js";
import { compareLogin, listLogins, NotReady, passkey, saveLogin, updatePassword } from "./requests.js";

const CAPTURE_MS = 2 * 60 * 1000;

// --- Scripts nas páginas ----------------------------------------------------

function wantedScripts() {
  const fields = [pref("icon") && "inline.js", pref("offerSave") && "capture.js"].filter(Boolean);
  const scripts = [];
  if (fields.length) {
    scripts.push({ id: "icone-nos-campos", js: ["detect.js", "overlay.js", ...fields], runAt: "document_idle" });
  }
  if (pref("passkeys")) {
    // Antes do site, que pode guardar a função original ao carregar.
    scripts.push({ id: "chaves-de-acesso", js: ["overlay.js", "passkeys.js"], runAt: "document_start" });
    scripts.push({ id: "chaves-na-pagina", js: ["passkeys-page.js"], runAt: "document_start", world: "MAIN" });
  }
  return scripts;
}

/** Deixa as páginas de acordo com a permissão e os ajustes de agora. */
async function syncPages() {
  await loadPrefs();
  const allowed = await api.permissions.contains({ origins: ALL_SITES });
  const wanted = allowed ? wantedScripts() : [];
  const same = (left, right) => left.id === right.id && left.js.join() === right.js.join();
  const registered = await api.scripting.getRegisteredContentScripts();
  const old = registered.filter((script) => !wanted.some((other) => same(script, other)));
  const fresh = wanted.filter((script) => !registered.some((other) => same(script, other)));
  if (old.length) await api.scripting.unregisterContentScripts({ ids: old.map(({ id }) => id) });
  if (!fresh.length) return;
  await api.scripting.registerContentScripts(fresh.map((script) => ({ ...script, matches: ALL_SITES })));
  // As abas já abertas não recarregam sozinhas.
  for (const tab of await api.tabs.query({ url: ALL_SITES })) {
    for (const { js, world = "ISOLATED" } of fresh) {
      api.scripting.executeScript({ target: { tabId: tab.id }, files: js, world }).catch(() => {}); // loja de extensões não aceita
    }
  }
}

// --- Oferta de salvar -------------------------------------------------------

const key = (tab) => `captura:${tab.id}`;

async function readCapture(tab) {
  const { [key(tab)]: saved } = await api.storage.session.get(key(tab));
  return saved && Date.now() - saved.at < CAPTURE_MS ? saved : null;
}

const writeCapture = (tab, capture) => api.storage.session.set({ [key(tab)]: { ...capture, at: Date.now() } });
const dropCapture = (tab) => api.storage.session.remove(key(tab));

/** Compara com o cofre e devolve o que perguntar, ou nada. */
async function offerFor(tab) {
  const capture = await readCapture(tab);
  if (!capture?.senha) return null;
  const { origin, usuario, senha } = capture;
  const { host } = new URL(origin);
  if (pref("ignored").includes(host)) {
    await dropCapture(tab);
    return null;
  }
  let found = { resultado: "novo" };
  try {
    found = await compareLogin(origin, usuario, senha);
  } catch (error) {
    // Trancado ainda dá para oferecer: salvar pede para destrancar.
    if (!(error instanceof NotReady) || !error.estado.startsWith("trancado")) throw error;
  }
  if (found.resultado === "igual") {
    await dropCapture(tab);
    return null;
  }
  await writeCapture(tab, { ...capture, item: found.item ?? "" });
  return { acao: found.item ? "atualizar" : "salvar", usuario, host, titulo: found.titulo };
}

/** Leva o que foi digitado para o formulário da janela da extensão. */
async function review(tab, { origin, item, usuario, senha }) {
  const values = { titulo: "", usuario, senha, totp: "", notas: "", enderecos: new URL(origin).host, exato: false, sem_codigo: false };
  if (origin.startsWith("http:")) values.enderecos = origin;
  // Editar: só a senha muda; o resto vem do cofre.
  await saveDraft({ origin, item, values: item ? { senha } : values });
  await openWindow(tab);
}

async function answerOffer(tab, answer) {
  const capture = await readCapture(tab);
  await dropCapture(tab);
  if (!capture?.senha) return null;
  const { origin, item, usuario, senha } = capture;
  if (answer === "nunca") {
    await setPref("ignored", [...pref("ignored"), new URL(origin).host]);
    return "Não pergunto mais neste site. Dá para desfazer em Ajustes.";
  }
  if (answer === "revisar") await review(tab, capture);
  if (answer !== "sim") return null;
  try {
    if (item) {
      await updatePassword(origin, item, senha);
      return "Senha atualizada. A anterior ficou guardada.";
    }
    const login = { item: "", titulo: "", usuario, senha, notas: "", enderecos: [origin], exato: false };
    const { mensagem } = await saveLogin(origin, login);
    counts.clear();
    return mensagem ?? "Login salvo no OpenPtl.";
  } catch (error) {
    if (!(error instanceof NotReady)) throw error;
    await review(tab, capture);
    return null;
  }
}

// --- Lista nos campos -------------------------------------------------------

async function menuFor(origin) {
  try {
    const logins = await listLogins(origin);
    return { logins: logins.map(({ id, titulo, usuario }) => ({ id, titulo, usuario })) };
  } catch (error) {
    if (error instanceof NotReady) return { estado: error.estado };
    throw error;
  }
}

async function useLogin(tab, origin, id) {
  const login = (await listLogins(origin)).find((found) => found.id === id);
  return login ? (await fillTab(tab.id, origin, login)).outcome : null;
}

async function newPassword() {
  const { password } = generate(pref("generator"));
  await rememberGenerated(password);
  return password;
}

// --- Chaves de acesso -------------------------------------------------------

const list = (value) => (Array.isArray(value) ? value.map(String) : []);

/** `{ dominio, chaves }`, `{ estado }` ou nada quando a página não pode pedir. */
async function passkeysFor(origem, { dominio, permitidas }) {
  try {
    const { tipo, dados } = await passkey("listar_chaves", { origem, dominio, permitidas: list(permitidas) });
    return tipo === "chaves" ? dados : null;
  } catch (error) {
    if (error instanceof NotReady) return { estado: error.estado };
    throw error;
  }
}

// Campo por campo: o pedido vem da página e não escolhe o endereço.
const createPasskey = (origem, { dominio, nome_do_site, conta, usuario, nome, desafio, excluidas, verificar }) =>
  passkey("criar_chave", { origem, dominio, nome_do_site, conta, usuario, nome, desafio, excluidas: list(excluidas), verificar });
const usePasskey = (origem, { dominio, item, desafio, verificar }) =>
  passkey("usar_chave", { origem, dominio, item, desafio, verificar });

// --- Número no ícone --------------------------------------------------------

/** Cada consulta inicia a ponte; navegar no mesmo site não precisa de outra. */
const COUNT_MS = 30_000;
const counts = new Map();

async function showCount(tab) {
  const origin = originOf(tab);
  if (!origin || !pref("count")) {
    await api.action.setBadgeText({ tabId: tab.id, text: "" });
    return;
  }
  let known = counts.get(origin);
  if (!known || Date.now() - known.at > COUNT_MS) {
    const { logins = [] } = await menuFor(origin);
    known = { at: Date.now(), total: logins.length };
    counts.set(origin, known);
  }
  await api.action.setBadgeBackgroundColor({ tabId: tab.id, color: "#1f62d0" });
  await api.action.setBadgeText({ tabId: tab.id, text: known.total ? String(known.total) : "" });
}

// --- Ligações ---------------------------------------------------------------

const HANDLERS = {
  abrir: ({ tab }) => openWindow(tab).then(() => true),
  lista: ({ origin }) => menuFor(origin),
  usar: ({ tab, origin }, { item }) => useLogin(tab, origin, item),
  gerar: () => newPassword(),
  chaves: ({ origin }, message) => passkeysFor(origin, message),
  criar_chave: ({ origin }, message) => createPasskey(origin, message),
  usar_chave: ({ origin }, message) => usePasskey(origin, message),
  usuario_enviado: ({ tab, origin }, { usuario }) => writeCapture(tab, { origin, usuario }),
  async login_enviado({ tab, origin }, { usuario, senha }) {
    const before = await readCapture(tab);
    // Login em duas etapas: o usuário veio na tela anterior.
    const earlier = before?.origin === origin ? before.usuario : "";
    await writeCapture(tab, { origin, usuario: usuario || earlier, senha });
  },
  login_sumiu: ({ tab }) => offerFor(tab),
  async pagina_chegou({ tab }, { pede_senha: again }) {
    if (!again) return offerFor(tab);
    // Voltou a pedir senha: a anterior não serviu. O usuário da primeira etapa
    // continua valendo.
    const capture = await readCapture(tab);
    if (capture?.senha) await writeCapture(tab, { origin: capture.origin, usuario: capture.usuario });
    return null;
  },
  oferta_respondida: ({ tab }, { resposta }) => answerOffer(tab, resposta),
};

export function watchPages() {
  onFlashEnd(showCount);
  api.runtime.onMessage.addListener((message, sender, reply) => {
    const handle = Object.hasOwn(HANDLERS, message?.tipo) && HANDLERS[message.tipo];
    // Só o quadro principal de uma aba nossa conhecida.
    if (!handle || sender.id !== api.runtime.id || !sender.tab || sender.frameId !== 0) return false;
    const origin = originOf(sender.tab);
    // A aba pode já estar em outro site que o documento que pediu.
    if (!origin || originOf(sender) !== origin) return false;
    loadPrefs()
      .then(() => handle({ tab: sender.tab, origin }, message))
      .then((answer) => reply(answer ?? null))
      .catch((error) => {
        console.error(error);
        reply(null);
      });
    return true;
  });

  // O pedido de permissão fecha a janela; quem conclui é o fundo. Vale também
  // para a permissão dada ou tirada nas telas do navegador.
  // Um de cada vez: dois avisos juntos registrariam o mesmo script.
  let syncing = Promise.resolve();
  const sync = () => (syncing = syncing.then(syncPages).catch(console.error));
  for (const event of [api.permissions.onAdded, api.permissions.onRemoved, api.runtime.onInstalled]) {
    event.addListener(sync);
  }
  api.storage.onChanged.addListener((changes, area) => {
    if (area === "local" && changes.preferencias) sync();
  });

  api.tabs.onUpdated.addListener((_id, change, tab) => {
    if (change.status !== "complete") return;
    loadPrefs()
      .then(() => showCount(tab))
      .catch(() => {}); // aba fechada no meio
  });
  api.tabs.onRemoved.addListener((id) => dropCapture({ id }));
}

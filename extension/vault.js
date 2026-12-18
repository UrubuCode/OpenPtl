// Tela do cofre: sugestões do site aberto e a lista inteira com busca.

import { api } from "./api.js";
import { openDetail } from "./detail.js";
import { takePending } from "./draft.js";
import { bindEditor, openEditor, resumeDraft } from "./editor.js";
import { activeTab, fillTab, originOf } from "./fill-tab.js";
import { finishPairing } from "./link.js";
import { ACTIONS } from "./quick.js";
import { anySecret, ensureReady, listAll, listLogins, lockVault, Problem, secretOf, setFavorite } from "./requests.js";
import { bindStatus, showState, waitForApp } from "./status.js";
import { $, copyPassword, copyUser, toast } from "./ui.js";

const RESULT = {
  preenchido: ["Preenchido. Confira e entre."],
  so_senha: ["Preenchi a senha."],
  so_usuario: ["Preenchi o usuário. Avance e preencha de novo na tela da senha."],
  codigo: ["Código 2FA preenchido."],
  sem_codigo: ["A página pede um código, mas este login não tem chave 2FA.", true],
  cadastro: ["Esta página parece de cadastro. Use o Gerador para criar uma senha nova.", true],
  sem_campo: ["Não achei campos de login nesta página.", true],
  origem_mudou: ["A página mudou de endereço. Nada foi preenchido.", true],
};

/** O que a última leitura do cofre trouxe. Sem senhas. */
let view = { tab: null, origin: null, here: [], all: [] };

function showError(error) {
  if (error instanceof Problem) {
    toast(error.message, true);
    return;
  }
  waitForApp(error, startVault);
}

/** Um clique por vez, com o erro mostrado na tela. */
function guard(action) {
  return async (event) => {
    const button = event.currentTarget;
    button.disabled = true;
    try {
      await action();
    } catch (error) {
      showError(error);
    }
    button.disabled = false;
  };
}

async function fillAndTell(login) {
  const { tab, origin } = view;
  const { outcome, codeCopied } = await fillTab(tab.id, origin, login);
  const [text, problem] = RESULT[outcome] ?? ["Não foi possível preencher.", true];
  toast(codeCopied ? `${text} O código 2FA está copiado.` : text, problem);
}

/** Depois de salvar ou excluir: refaz a lista e, se pedido, preenche. */
async function afterEdit(login, fill) {
  startVault();
  if (login && fill) await fillAndTell(login);
}

const isHere = (login) => view.here.some(({ id }) => id === login.id);

/**
 * O que dá para fazer com um login. Do site aberto, a senha vem direto; de
 * outro, só depois de confirmar no OpenPtl.
 */
function actionsFor(login) {
  const here = isHere(login);
  const { origin } = view;
  const asking = () => toast("Confirme na janela do OpenPtl. Se esta fechar, abra e peça de novo.");
  return {
    here,
    origin,
    guard,
    secret: () => (here ? secretOf(origin, login.id) : anySecret(login.id, asking)),
    fill: () => fillAndTell(login),
    edit: () => openEditor(origin, login.id, afterEdit),
    open: () => api.tabs.create({ url: login.sites[0] }),
    favorite: async () => {
      await setFavorite(login.id, !login.favorito);
      startVault();
    },
  };
}

/** Do site aberto, clicar preenche; de outro, abre os detalhes. */
function row(login) {
  const actions = actionsFor(login);
  const root = $("login").content.cloneNode(true).firstElementChild;
  root.querySelector(".avatar").textContent = [...login.titulo][0]?.toUpperCase() ?? "?";
  root.querySelector("strong").textContent = login.titulo;
  root.querySelector("small").textContent =
    login.usuario || login.sites.map((site) => new URL(site).host).join(", ");
  root
    .querySelector(".fill")
    .setAttribute("aria-label", `${actions.here ? "Preencher" : "Ver"} ${login.titulo}, ${login.usuario}`);

  const on = (selector, action) =>
    root.querySelector(selector).addEventListener("click", guard(action));
  const details = async () => openDetail(login, actions);
  on(".fill", actions.here ? actions.fill : details);
  on(".copy-user", () => copyUser(login.usuario));
  on(".copy-password", async () => copyPassword((await actions.secret()).senha));
  on(".open", details);
  return root;
}

const plain = (text) =>
  text
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase();

/** Todas as palavras, em qualquer ordem, no nome, no usuário ou no endereço. */
function search(text) {
  const words = plain(text).split(/\s+/).filter(Boolean);
  return view.all.filter((login) => {
    const everything = plain([login.titulo, login.usuario, ...login.sites].join(" "));
    return words.every((word) => everything.includes(word));
  });
}

function fillList(name, logins) {
  $(name).hidden = !logins.length;
  $(`${name}-list`).replaceChildren(...logins.map(row));
  $(`${name}-count`).textContent = logins.length;
}

function render() {
  const text = $("search").value.trim();
  const { origin, here, all } = view;
  $("notice").hidden = true;
  $("browse").hidden = false;

  $("suggestions").hidden = Boolean(text) || !origin;
  if (origin) {
    const { host } = new URL(origin);
    $("site").textContent = here.length ? `${host} · clique para preencher` : `Nenhum login para ${host}.`;
    $("logins").hidden = !here.length;
    $("first").hidden = Boolean(here.length);
    $("logins").replaceChildren(...here.map(row));
  }
  const rest = text ? search(text) : all;
  fillList("favorites", text ? [] : all.filter((login) => login.favorito && !isHere(login)));
  fillList("everything", rest);
  $("everything-title").textContent = text ? "Resultados" : "Todos os logins";
  $("nothing").hidden = Boolean(rest.length) || (!text && Boolean(origin));
  $("nothing").textContent = text ? `Nada encontrado para “${text}”.` : "O cofre ainda não tem logins.";
  $("count").textContent = all.length === 1 ? "1 login" : `${all.length} logins`;
  $("count").hidden = $("vault").hidden;
}

async function load() {
  const tab = await activeTab();
  const origin = originOf(tab);
  await ensureReady();
  await finishPairing();
  const matching = origin ? await listLogins(origin) : [];
  const all = await listAll();
  // Da lista completa vêm os endereços e o favorito de cada um.
  const byId = new Map(all.map((login) => [login.id, login]));
  const here = matching.map(({ id }) => byId.get(id)).filter(Boolean);
  view = { tab, origin, here, all };
  showState(origin ? "aberto" : "sem_site");
  render();
  if (!origin) return;

  const action = await takePending(tab, origin);
  // Na própria janela já retomada, a tela está certa.
  if ($("editor").hidden) await resumeDraft(origin, afterEdit);
  if (action && here.length === 1) {
    const done = await ACTIONS[action](tab, origin, here[0]);
    toast(done ? "Feito, como você tinha pedido." : "Não deu para concluir o que você pediu.", !done);
  }
}

export function startVault() {
  load().catch(showError);
}

/** Some com a lista ao trancar: nomes e usuários também são do cofre. */
export function forgetVault() {
  view = { tab: null, origin: null, here: [], all: [] };
  for (const name of ["logins", "favorites-list", "everything-list"]) $(name).replaceChildren();
  $("search").value = "";
  $("browse").hidden = true;
}

export function bindVault() {
  bindEditor(guard);
  bindStatus(guard, startVault);
  $("search").addEventListener("input", render);
  $("add").onclick = $("first").onclick = guard(() => openEditor(view.origin, "", afterEdit));
  $("lock").addEventListener(
    "click",
    guard(async () => {
      await lockVault();
      startVault();
    }),
  );
}

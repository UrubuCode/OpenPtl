/**
 * The vault screen: suggestions for the open site, and the whole list
 * with search.
 */
import { api } from "../browser.ts";
import {
  anySecret,
  ensureReady,
  listAll,
  listLogins,
  lockVault,
  secretOf,
  setFavorite,
} from "../api/client.ts";
import { Problem } from "../api/errors.ts";
import type { LoginSummary } from "../api/types.ts";
import { activeTab, fillTab, originOf } from "../background/fill-tab.ts";
import { takePending } from "../background/memory.ts";
import { ACTIONS } from "../background/quick.ts";
import { finishPairing } from "../link/pairing.ts";
import { openDetail, type LoginActions } from "./detail.ts";
import { bindEditor, openEditor, resumeDraft } from "./editor.ts";
import { bindStatus, showState, waitForApp } from "./status.ts";
import { $, copyPassword, copyUser, toast } from "./dom.ts";

const RESULT: Record<string, [string, boolean?]> = {
  preenchido: ["Preenchido. Confira e entre."],
  so_senha: ["Preenchi a password."],
  so_usuario: ["Preenchi o usuário. Avance e preencha de novo na tela da password."],
  code: ["Código 2FA preenchido."],
  drop_code: ["A página pede um código, mas este login não tem chave 2FA.", true],
  cadastro: ["Esta página parece de cadastro. Use o Gerador para criar uma password nova.", true],
  sem_campo: ["Não achei campos de login nesta página.", true],
  origem_mudou: ["A página mudou de endereço. Nada foi preenchido.", true],
};

interface View {
  tab: chrome.tabs.Tab | null;
  origin: string | null;
  here: LoginSummary[];
  all: LoginSummary[];
}

/** What the last read of the vault brought. No passwords. */
let view: View = { tab: null, origin: null, here: [], all: [] };

function showError(error: unknown): void {
  if (error instanceof Problem) {
    toast(error.message, true);
    return;
  }
  waitForApp(error, startVault);
}

/** One click at a time, with the error shown on screen. */
export function guard(action: () => Promise<void>): (event: Event) => void {
  return async (event: Event) => {
    const button = event.currentTarget as HTMLButtonElement;
    button.disabled = true;
    try {
      await action();
    } catch (error) {
      showError(error);
    }
    button.disabled = false;
  };
}

async function fillAndTell(login: LoginSummary): Promise<void> {
  const { tab, origin } = view;
  if (!tab || !origin) return;
  const { outcome, codeCopied } = await fillTab(tab.id!, origin, login);
  const [text, problem] = RESULT[outcome] ?? ["Não foi possível preencher.", true];
  toast(codeCopied ? `${text} O código 2FA está copiado.` : text, problem);
}

/** After saving or deleting: rebuild the list and, if asked, fill. */
async function afterEdit(login: LoginSummary | null, fill: boolean): Promise<void> {
  startVault();
  if (login && fill) await fillAndTell(login);
}

const isHere = (login: LoginSummary): boolean =>
  view.here.some(({ item }) => item === login.item);

/**
 * What can be done with a login. For the open site the password comes
 * straight back; for any other, only after confirming in OpenPtl.
 */
function actionsFor(login: LoginSummary): LoginActions {
  const here = isHere(login);
  const origin = view.origin ?? "";
  const asking = (): void =>
    toast("Confirme na janela do OpenPtl. Se esta fechar, abra e peça de novo.");

  return {
    here,
    origin,
    guard,
    secret: () => (here ? secretOf(origin, login.item) : anySecret(login.item, asking)),
    fill: () => fillAndTell(login),
    edit: () => openEditor(origin, login.item, afterEdit),
    open: async () => {
      await api.tabs.create({ url: login.sites?.[0] ?? "" });
    },
    favorite: async () => {
      await setFavorite(login.item, !login.favorite);
      startVault();
    },
  };
}

/** On the open site, clicking fills; elsewhere it opens the details. */
function row(login: LoginSummary): HTMLElement {
  const actions = actionsFor(login);
  const template = $<HTMLTemplateElement>("login");
  const root = (template.content.cloneNode(true) as DocumentFragment)
    .firstElementChild as HTMLElement;

  root.querySelector(".avatar")!.textContent = [...login.title][0]?.toUpperCase() ?? "?";
  root.querySelector("strong")!.textContent = login.title;
  root.querySelector("small")!.textContent =
    login.username || (login.sites ?? []).map((site) => new URL(site).host).join(", ");
  root
    .querySelector(".fill")!
    .setAttribute(
      "aria-label",
      `${actions.here ? "Preencher" : "Ver"} ${login.title}, ${login.username}`,
    );

  const on = (selector: string, action: () => Promise<void>): void => {
    root.querySelector(selector)!.addEventListener("click", guard(action));
  };
  const details = async (): Promise<void> => {
    openDetail(login, actions);
  };

  on(".fill", actions.here ? actions.fill : details);
  on(".copy-user", () => copyUser(login.username));
  on(".copy-password", async () => copyPassword((await actions.secret()).password));
  on(".open", details);
  return root;
}

const plain = (text: string): string =>
  text
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase();

/** Every word, in any order, in the name, the user or the address. */
function search(text: string): LoginSummary[] {
  const words = plain(text).split(/\s+/).filter(Boolean);
  return view.all.filter((login) => {
    const everything = plain([login.title, login.username, ...(login.sites ?? [])].join(" "));
    return words.every((word) => everything.includes(word));
  });
}

function fillList(name: string, logins: LoginSummary[]): void {
  $(name).hidden = !logins.length;
  $(`${name}-list`).replaceChildren(...logins.map(row));
  $(`${name}-count`).textContent = String(logins.length);
}

function render(): void {
  const text = $<HTMLInputElement>("search").value.trim();
  const { origin, here, all } = view;
  $("notice").hidden = true;
  $("browse").hidden = false;

  $("suggestions").hidden = Boolean(text) || !origin;
  if (origin) {
    const { host } = new URL(origin);
    $("site").textContent = here.length
      ? `${host} · clique para preencher`
      : `Nenhum login para ${host}.`;
    $("logins").hidden = !here.length;
    $("first").hidden = Boolean(here.length);
    $("logins").replaceChildren(...here.map(row));
  }

  const rest = text ? search(text) : all;
  fillList("favorites", text ? [] : all.filter((login) => login.favorite && !isHere(login)));
  fillList("everything", rest);
  $("everything-title").textContent = text ? "Resultados" : "Todos os logins";
  $("nothing").hidden = Boolean(rest.length) || (!text && Boolean(origin));
  $("nothing").textContent = text
    ? `Nada encontrado para “${text}”.`
    : "O cofre ainda não tem logins.";
  $("count").textContent = all.length === 1 ? "1 login" : `${all.length} logins`;
  $("count").hidden = $("vault").hidden;
}

async function load(): Promise<void> {
  const tab = await activeTab();
  const origin = originOf(tab);
  await ensureReady();
  await finishPairing();

  const matching = origin ? (await listLogins(origin)).logins : [];
  const all = (await listAll()).logins;
  // The full list is where each one's addresses and favourite flag live.
  const byId = new Map(all.map((login) => [login.item, login]));
  const here = matching
    .map(({ item }) => byId.get(item))
    .filter((login): login is LoginSummary => Boolean(login));

  view = { tab: tab ?? null, origin, here, all };
  showState(origin ? "aberto" : "sem_site");
  render();
  if (!origin || !tab) return;

  const action = await takePending(tab.id!, origin);
  // In a window that was already resumed, the screen is right.
  if ($("editor").hidden) await resumeDraft(origin, afterEdit);
  if (action && here.length === 1) {
    const run = ACTIONS[action];
    const done = run ? await run(tab, origin, here[0]!) : false;
    toast(
      done ? "Feito, como você tinha pedido." : "Não deu para concluir o que você pediu.",
      !done,
    );
  }
}

export function startVault(): void {
  load().catch(showError);
}

/** Clears the list on lock: names and users belong to the vault too. */
export function forgetVault(): void {
  view = { tab: null, origin: null, here: [], all: [] };
  for (const name of ["logins", "favorites-list", "everything-list"]) {
    $(name).replaceChildren();
  }
  $<HTMLInputElement>("search").value = "";
  $("browse").hidden = true;
}

export function bindVault(): void {
  bindEditor(guard);
  bindStatus(guard, startVault);
  $("search").addEventListener("input", render);

  const add = guard(() => openEditor(view.origin ?? "", "", afterEdit));
  ($("add") as HTMLButtonElement).onclick = add;
  ($("first") as HTMLButtonElement).onclick = add;

  $("lock").addEventListener(
    "click",
    guard(async () => {
      await lockVault();
      startVault();
    }),
  );
}

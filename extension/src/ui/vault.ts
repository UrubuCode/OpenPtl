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
import { t, tArgs, tN } from "../lang/index.ts";
import { finishPairing } from "../link/pairing.ts";
import { openDetail, type LoginActions } from "./detail.ts";
import { bindEditor, openEditor, resumeDraft } from "./editor.ts";
import { bindStatus, showState, waitForApp } from "./status.ts";
import { $, copyPassword, copyUser, toast } from "./dom.ts";

/**
 * What a fill said, in words. The keys are the codes `fill()` in
 * `content/detect.ts` and `fillTab` return. A function and not a constant,
 * so nothing is translated before the language is in force.
 */
function resultOf(outcome: string): [string, boolean?] {
  switch (outcome) {
    case "filled":
      return [t("Filled. Check it and sign in.")];
    case "password_only":
      return [t("Password filled.")];
    case "username_only":
      return [t("Username filled. Move on and fill again on the password screen.")];
    case "code":
      return [t("2FA code filled.")];
    case "drop_code":
      return [t("The page asks for a code, but this login has no 2FA key."), true];
    case "signup":
      return [t("This page looks like a signup. Use the Generator to create a new password."), true];
    case "no_field":
      return [t("I found no login fields on this page."), true];
    case "origin_changed":
      return [t("The page changed address. Nothing was filled."), true];
    default:
      return [t("Could not fill."), true];
  }
}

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
  const [text, problem] = resultOf(outcome);
  toast(codeCopied ? tArgs("{} The 2FA code is copied.", text) : text, problem);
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
    toast(t("Confirm in the OpenPtl window. If it closes, open it and ask again."));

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
      actions.here
        ? tArgs("Fill {0}, {1}", login.title, login.username)
        : tArgs("View {0}, {1}", login.title, login.username),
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
      ? tArgs("{} · click to fill", host)
      : tArgs("No login for {}.", host);
    $("logins").hidden = !here.length;
    $("first").hidden = Boolean(here.length);
    $("logins").replaceChildren(...here.map(row));
  }

  const rest = text ? search(text) : all;
  fillList("favorites", text ? [] : all.filter((login) => login.favorite && !isHere(login)));
  fillList("everything", rest);
  $("everything-title").textContent = text ? t("Results") : t("All logins");
  $("nothing").hidden = Boolean(rest.length) || (!text && Boolean(origin));
  $("nothing").textContent = text
    ? tArgs("Nothing found for “{}”.", text)
    : t("The vault has no logins yet.");
  $("count").textContent = tN("{n} login", "{n} logins", all.length);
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
  showState(origin ? "open" : "no_site");
  render();
  if (!origin || !tab) return;

  const action = await takePending(tab.id!, origin);
  // In a window that was already resumed, the screen is right.
  if ($("editor").hidden) await resumeDraft(origin, afterEdit);
  if (action && here.length === 1) {
    const run = ACTIONS[action];
    const done = run ? await run(tab, origin, here[0]!) : false;
    toast(
      done ? t("Done, as you asked.") : t("Could not finish what you asked."),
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

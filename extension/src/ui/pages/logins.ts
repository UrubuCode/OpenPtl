/**
 * The logins for the site in front of the person.
 *
 * # What this screen cannot do
 *
 * It never shows a password. OpenPtl serves no route that reveals one —
 * `websites.reveal` is in the catalogue and has no route — so filling and
 * copying are the whole surface. That is not a missing feature to work
 * around: a password on screen is a password in a screenshot, in a shared
 * window and in whatever is recording, and the extension has no need of it
 * in order to put it in a form.
 */
import { ask } from "../ask.ts";
import { ensureSiteAccess } from "../site-access.ts";
import { $, text, toast } from "../dom.ts";
import { t, tArgs } from "../../lang/index.ts";
import type { LoginSummary } from "../../protocol/index.ts";
import type { Overview } from "../../background/messages.ts";
import { sentenceFor } from "./refusal.ts";

/** Draws the list, and returns nothing: the screen owns no state. */
export function paintLogins(overview: Overview, refresh: () => void): void {
  const list = $("logins-list");
  list.replaceChildren();

  text($("logins-host"), overview.host ?? t("this page"));

  if (overview.logins.length === 0) {
    list.append(emptyRow(overview));
    return;
  }
  for (const login of overview.logins) {
    list.append(rowFor(login, overview.canFill, refresh));
  }
}

function emptyRow(overview: Overview): HTMLElement {
  const row = document.createElement("p");
  row.className = "empty";
  row.textContent = overview.host
    ? tArgs("No login stored for {}.", overview.host)
    : t("This page is not a site with a login.");
  return row;
}

function rowFor(login: LoginSummary, canFill: boolean, refresh: () => void): HTMLElement {
  const row = ($("login-row") as HTMLTemplateElement).content.firstElementChild!.cloneNode(
    true,
  ) as HTMLElement;

  text(row.querySelector(".title")!, login.title);
  text(row.querySelector(".username")!, login.username);

  const fill = row.querySelector<HTMLButtonElement>("[data-action='fill']")!;
  const copy = row.querySelector<HTMLButtonElement>("[data-action='copy']")!;
  const user = row.querySelector<HTMLButtonElement>("[data-action='user']")!;

  // Without `websites.fill` the two buttons that need a password are
  // disabled rather than hidden: a button that vanishes looks like a
  // missing feature, and the title says what to do about it.
  for (const button of [fill, copy]) {
    button.disabled = !canFill;
    if (!canFill) button.title = t("OpenPtl has not been given permission to fill passwords.");
  }

  fill.addEventListener("click", () => void run(() => fillLogin(login.id), refresh));
  copy.addEventListener("click", () => void run(() => copyPassword(login.id), refresh));
  user.addEventListener("click", () => void run(() => copyUsername(login.username), refresh));

  if (login.has_code) {
    // Said plainly, because the person will look for it here. The seed is a
    // permanent secret and no route serves it, so OpenPtl is where the code
    // is read.
    text(row.querySelector(".code")!, t("Has a code — read it in OpenPtl"));
  } else {
    row.querySelector(".code")!.remove();
  }
  return row;
}

/** Runs one action, showing whatever came back. */
async function run(action: () => Promise<string>, refresh: () => void): Promise<void> {
  try {
    toast(await action());
  } catch (error) {
    console.error("openptl: action failed", error);
    toast(t("That did not work."), true);
    refresh();
  }
}

/**
 * Fills, asking for access to pages the first time.
 *
 * The request comes before the password is fetched, deliberately: asking
 * OpenPtl for a secret and then discovering there is nowhere to put it
 * would have spent a `websites.fill` call, and put a password in memory,
 * for nothing.
 */
async function fillLogin(id: string): Promise<string> {
  if (!(await ensureSiteAccess())) {
    return t("Filling needs access to the page. The browser will ask once.");
  }
  const answer = await ask({ type: "fill", id });
  if (answer.type === "refused") return sentenceFor(answer.code, answer.scope);
  return answer.filled ? t("Filled.") : t("No login form found on this page.");
}

async function copyPassword(id: string): Promise<string> {
  const answer = await ask({ type: "copyPassword", id });
  if (answer.type === "refused") return sentenceFor(answer.code, answer.scope);
  return t("Password copied. It disappears from the clipboard shortly.");
}

async function copyUsername(username: string): Promise<string> {
  const answer = await ask({ type: "copyText", text: username });
  if (answer.type === "refused") return sentenceFor(answer.code, answer.scope);
  return t("Username copied.");
}

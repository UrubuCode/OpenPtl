/**
 * Pieces shared by the popup's screens.
 */
import { copySecret, copyText } from "../background/clipboard.ts";
import { pref } from "../background/prefs.ts";

export const $ = <T extends HTMLElement = HTMLElement>(id: string): T =>
  document.getElementById(id) as T;

export function icon(root: ParentNode, name: string): void {
  root.querySelector("use")?.setAttribute("href", `#i-${name}`);
}

export interface ShowOptions {
  title?: string;
  /** Where the arrow goes back to; with none, there is no arrow. */
  back?: (() => void) | null;
}

export function show(name: string, { title, back }: ShowOptions = {}): void {
  const screen = $(name);
  for (const other of document.querySelectorAll("main")) {
    (other as HTMLElement).hidden = other !== screen;
  }
  document.querySelector("h1")!.textContent = title ?? screen.dataset["title"] ?? "";
  $("count").hidden = name !== "vault" || $("browse").hidden;
  $("back").hidden = !back;
  ($("back") as HTMLButtonElement).onclick = back ?? null;
  $("toast").hidden = true;
  document.body.dataset["screen"] = name;

  for (const tab of document.querySelectorAll("nav button")) {
    if ((tab as HTMLElement).dataset["tab"] === screen.dataset["tab"]) {
      tab.setAttribute("aria-current", "page");
    } else {
      tab.removeAttribute("aria-current");
    }
  }
}

const TOAST_MS = 4000;
let hiding: ReturnType<typeof setTimeout> | undefined;

export function toast(text: string, problem = false): void {
  const box = $("toast");
  icon(box, problem ? "warning" : "check");
  box.dataset["kind"] = problem ? "problem" : "ok";
  box.querySelector("span")!.textContent = text;
  box.hidden = false;
  clearTimeout(hiding);
  hiding = setTimeout(() => {
    box.hidden = true;
  }, TOAST_MS);
}

export async function copyUser(text: string): Promise<void> {
  await copyText(text);
  toast("Usuário copiado.");
}

/** Serves the 2FA code too: it disappears the same way. */
export async function copyPassword(text: string, done = "Senha copiada"): Promise<void> {
  const seconds = pref("clear");
  await copySecret(text, seconds);
  toast(seconds ? `${done}. Some em ${seconds} segundos.` : `${done}.`);
}

/** A row with a password in plain sight and the copy button. */
export function passwordRow(label: string, password: string): HTMLElement {
  const template = $<HTMLTemplateElement>("generated");
  const row = template.content.cloneNode(true) as DocumentFragment;
  const element = row.firstElementChild as HTMLElement;
  element.querySelector("small")!.textContent = label;
  paintPassword(element.querySelector(".secret")!, password);
  element.querySelector("button")!.addEventListener("click", () => void copyPassword(password));
  return element;
}

export function emptyRow(text: string): HTMLElement {
  const row = document.createElement("div");
  row.textContent = text;
  return row;
}

/**
 * A password with digits and symbols coloured, without interpreting it as
 * HTML.
 *
 * One span per character and `textContent`: a password is attacker-chosen
 * text, and putting it through `innerHTML` would be the one place in this
 * extension where a stored value becomes markup.
 */
export function paintPassword(box: Element, password: string): void {
  box.replaceChildren(
    ...[...password].map((char) => {
      const span = document.createElement("span");
      span.textContent = char;
      if (/\d/.test(char)) span.className = "digit";
      else if (/[^\p{L}]/u.test(char)) span.className = "symbol";
      return span;
    }),
  );
}

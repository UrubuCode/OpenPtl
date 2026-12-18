// Peças comuns às telas do popup.

import { copySecret, copyText } from "./clipboard.js";
import { pref } from "./prefs.js";

export const $ = (id) => document.getElementById(id);

export function icon(root, name) {
  root.querySelector("use").setAttribute("href", `#i-${name}`);
}

/** Troca de tela. `back` é para onde a seta volta; sem ele, não há seta. */
export function show(name, { title, back } = {}) {
  const screen = $(name);
  for (const other of document.querySelectorAll("main")) other.hidden = other !== screen;
  document.querySelector("h1").textContent = title ?? screen.dataset.title;
  $("count").hidden = name !== "vault" || $("suggestions").hidden;
  $("back").hidden = !back;
  $("back").onclick = back ?? null;
  $("toast").hidden = true;
  document.body.dataset.screen = name;
  for (const tab of document.querySelectorAll("nav button")) {
    if (tab.dataset.tab === screen.dataset.tab) tab.setAttribute("aria-current", "page");
    else tab.removeAttribute("aria-current");
  }
}

const TOAST_MS = 4000;
let hiding;

export function toast(text, problem = false) {
  const box = $("toast");
  icon(box, problem ? "warning" : "check");
  box.dataset.kind = problem ? "problem" : "ok";
  box.querySelector("span").textContent = text;
  box.hidden = false;
  clearTimeout(hiding);
  hiding = setTimeout(() => (box.hidden = true), TOAST_MS);
}

export async function copyUser(text) {
  await copyText(text);
  toast("Usuário copiado.");
}

/** Também serve ao código 2FA: some do mesmo jeito. */
export async function copyPassword(text, done = "Senha copiada") {
  const seconds = pref("clear");
  await copySecret(text, seconds);
  toast(seconds ? `${done}. Some em ${seconds} segundos.` : `${done}.`);
}

/** Linha com uma senha à vista e o botão de copiar. */
export function passwordRow(label, password) {
  const row = $("generated").content.cloneNode(true).firstElementChild;
  row.querySelector("small").textContent = label;
  paintPassword(row.querySelector(".secret"), password);
  row.querySelector("button").addEventListener("click", () => copyPassword(password));
  return row;
}

export function emptyRow(text) {
  const row = document.createElement("div");
  row.textContent = text;
  return row;
}

/** Uma senha com números e símbolos coloridos, sem interpretar como HTML. */
export function paintPassword(box, password) {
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

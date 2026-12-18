// Peças comuns às telas do popup.

import { copySecret } from "./clipboard.js";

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

export async function copyText(text, done) {
  await navigator.clipboard.writeText(text);
  toast(done);
}

export const DEFAULT_CLEAR_SECONDS = 30;

export async function copyPassword(text) {
  const seconds = recall("clear") ?? DEFAULT_CLEAR_SECONDS;
  await copySecret(text, seconds);
  toast(seconds ? `Senha copiada. Some em ${seconds} segundos.` : "Senha copiada.");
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

/** Preferências deste navegador. Nunca um login nem uma senha. */
export function remember(key, value) {
  localStorage.setItem(key, JSON.stringify(value));
}

export function recall(key) {
  try {
    return JSON.parse(localStorage.getItem(key));
  } catch {
    return null;
  }
}

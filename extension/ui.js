// Peças comuns às telas do popup.

export const $ = (id) => document.getElementById(id);

export function icon(root, name) {
  root.querySelector("use").setAttribute("href", `#i-${name}`);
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

export async function copy(text, done) {
  await navigator.clipboard.writeText(text);
  toast(done);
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

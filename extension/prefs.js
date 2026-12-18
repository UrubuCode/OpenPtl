// Preferências deste navegador, lidas pelo popup e pelo fundo. Nunca um login
// nem uma senha.

import { api } from "./api.js";

const DEFAULTS = {
  /** Segundos até apagar a senha copiada; zero nunca apaga. */
  clear: 30,
  /** Copiar o código 2FA depois de preencher. */
  copyCode: true,
  generator: { length: 20, upper: true, lower: true, digits: true, symbols: true, clear: false },
};

let saved = {};

/** Precisa terminar antes do primeiro `pref`. */
export async function loadPrefs() {
  saved = (await api.storage.local.get("preferencias")).preferencias ?? {};
}

export function pref(name) {
  return saved[name] ?? DEFAULTS[name];
}

export function setPref(name, value) {
  saved = { ...saved, [name]: value };
  return api.storage.local.set({ preferencias: saved });
}

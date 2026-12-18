// Preferências deste navegador, lidas pelo popup e pelo fundo. Nunca um login
// nem uma senha.

import { api } from "./api.js";

const DEFAULTS = {
  /** Segundos até apagar a senha copiada; zero nunca apaga. */
  clear: 30,
  /** Copiar o código 2FA depois de preencher. */
  copyCode: true,
  // Os três só valem com a permissão de rodar nos sites.
  /** Ícone e lista nos campos de login. */
  icon: true,
  /** Perguntar se salva ou atualiza a senha. */
  offerSave: true,
  /** Criar e usar chaves de acesso. */
  passkeys: true,
  /** Número de logins do site no ícone da barra. */
  count: true,
  /** Sites em que não se pergunta. */
  ignored: [],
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

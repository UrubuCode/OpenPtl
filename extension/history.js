// Senhas geradas há pouco. Quem gera por atalho e esquece de salvar ainda a
// encontra. `storage.session` é memória: some ao fechar o navegador, e página
// nenhuma lê.

import { api } from "./api.js";

const KEY = "geradas";
const LIMIT = 20;

export async function generatedHistory() {
  return (await api.storage.session.get(KEY))[KEY] ?? [];
}

/** A mais nova primeiro, sem repetir. */
export async function rememberGenerated(password) {
  const others = (await generatedHistory()).filter((entry) => entry.password !== password);
  const entry = { password, at: Date.now() };
  await api.storage.session.set({ [KEY]: [entry, ...others].slice(0, LIMIT) });
}

export function clearHistory() {
  return api.storage.session.remove(KEY);
}

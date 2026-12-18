// O que sobrevive ao fechamento da janela: o formulário pela metade e a ação
// que esbarrou no cofre trancado. Só em memória (`storage.session`), e por
// pouco tempo.

import { api } from "./api.js";

const DRAFT = "rascunho";
const PENDING = "acao_pendente";
const DRAFT_MS = 10 * 60 * 1000;
const PENDING_MS = 2 * 60 * 1000;

async function take(key, limit) {
  const { [key]: saved } = await api.storage.session.get(key);
  return saved && Date.now() - saved.at < limit ? saved : null;
}

/** `draft` é `{ origin, item, values }`. */
export function saveDraft(draft) {
  return api.storage.session.set({ [DRAFT]: { ...draft, at: Date.now() } });
}

export function readDraft() {
  return take(DRAFT, DRAFT_MS);
}

export function dropDraft() {
  return api.storage.session.remove(DRAFT);
}

/** Um atalho ou item de menu que pediu algo com o cofre trancado. */
export function savePending(name, tab, origin) {
  return api.storage.session.set({ [PENDING]: { name, tabId: tab.id, origin, at: Date.now() } });
}

/** Vale uma vez, e só para a mesma aba no mesmo site. */
export async function takePending(tab, origin) {
  const pending = await take(PENDING, PENDING_MS);
  await api.storage.session.remove(PENDING);
  return pending?.tabId === tab.id && pending.origin === origin ? pending.name : null;
}

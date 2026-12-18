// Fundo: só acorda quando há algo a fazer e não guarda estado.

import { api } from "./api.js";
import { watchAlarms } from "./clipboard.js";
import { ALL_SITES } from "./inline-option.js";
import { openWindow, watchQuickActions } from "./quick.js";

const SCRIPT = { id: "icone-nos-campos", matches: ALL_SITES, js: ["detect.js", "inline.js"], runAt: "document_idle" };

/** Deixa o ícone nos campos de acordo com a permissão que existe agora. */
async function syncInline() {
  const allowed = await api.permissions.contains({ origins: ALL_SITES });
  const [registered] = await api.scripting.getRegisteredContentScripts({ ids: [SCRIPT.id] });
  if (allowed && !registered) {
    await api.scripting.registerContentScripts([SCRIPT]);
    // As abas já abertas não recarregam sozinhas.
    for (const tab of await api.tabs.query({ url: ALL_SITES })) {
      api.scripting
        .executeScript({ target: { tabId: tab.id }, files: SCRIPT.js })
        .catch(() => {}); // loja de extensões e afins não aceitam script
    }
  } else if (!allowed && registered) {
    await api.scripting.unregisterContentScripts({ ids: [SCRIPT.id] });
  }
}

// O pedido de permissão fecha o popup; quem conclui é o fundo. Vale também
// para a permissão dada ou tirada nas telas do navegador.
for (const event of [api.permissions.onAdded, api.permissions.onRemoved, api.runtime.onInstalled]) {
  event.addListener(() => syncInline().catch(console.error));
}

api.runtime.onMessage.addListener((message, sender, reply) => {
  if (message?.tipo !== "abrir" || !sender.tab?.active) return false;
  openWindow(sender.tab)
    .then(() => reply(true))
    .catch((error) => {
      console.error(error);
      reply(false);
    });
  return true;
});

watchAlarms();
watchQuickActions();

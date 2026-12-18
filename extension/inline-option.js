// Opção do ícone nos campos. Ligada quer dizer: a permissão foi concedida. Não
// há outra marca guardada que possa discordar dela.

import { api } from "./api.js";

export const ALL_SITES = ["https://*/*", "http://*/*"];

export async function bindInlineOption(checkbox) {
  checkbox.addEventListener("change", async () => {
    // Sem `await` antes: o navegador só aceita o pedido dentro do clique.
    const change = checkbox.checked
      ? api.permissions.request({ origins: ALL_SITES })
      : api.permissions.remove({ origins: ALL_SITES });
    await change.catch(console.error);
    checkbox.checked = await api.permissions.contains({ origins: ALL_SITES });
  });
  checkbox.checked = await api.permissions.contains({ origins: ALL_SITES });
}

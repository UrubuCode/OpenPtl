// Acesso aos sites. O navegador o concede ao instalar, mas o usuário pode
// tirá-lo depois, e sem ele nada aparece dentro das páginas.

import { api } from "./api.js";

export const ALL_SITES = ["https://*/*", "http://*/*"];

export const hasAccess = () => api.permissions.contains({ origins: ALL_SITES });

/** Aviso na tela do cofre, que só aparece enquanto falta o acesso. */
export async function bindAccessNotice(notice) {
  const refresh = async () => (notice.hidden = await hasAccess());
  notice.querySelector("button").addEventListener("click", () => {
    // Sem `await` antes do pedido: o navegador só o aceita dentro do clique.
    api.permissions.request({ origins: ALL_SITES }).catch(console.error).finally(refresh);
  });
  await refresh();
}

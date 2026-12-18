// Preencher uma aba. Usado pelo popup, pelos atalhos e pelo menu do botão
// direito.

import { api } from "./api.js";
import { copySecret } from "./clipboard.js";
import { fillLogin } from "./fill.js";
import { pref } from "./prefs.js";
import { codeOf, secretOf } from "./requests.js";

export async function activeTab() {
  const [tab] = await api.tabs.query({ active: true, currentWindow: true });
  return tab;
}

export function originOf(tab) {
  const url = URL.parse(tab?.url ?? "");
  return url && ["http:", "https:"].includes(url.protocol) ? url.origin : null;
}

/**
 * Devolve `{ outcome, codeCopied }`. `outcome` é o código de `fillLogin`, ou
 * nada se o navegador não deixou rodar na página.
 */
export async function fillTab(tabId, origin, login) {
  const secret = await secretOf(origin, login.id);
  // A aba pode ter mudado de site enquanto o OpenPtl respondia.
  if (originOf(await api.tabs.get(tabId)) !== origin) return { outcome: "origem_mudou" };
  // Sem `allFrames`: só o quadro principal.
  const [frame] = await api.scripting.executeScript({
    target: { tabId },
    func: fillLogin,
    args: [origin, secret.usuario, secret.senha],
  });
  const outcome = frame?.result;
  const filled = ["preenchido", "so_senha"].includes(outcome);
  const codeCopied = Boolean(filled && login.tem_codigo && pref("copyCode"));
  if (codeCopied) await copySecret((await codeOf(origin, login.id)).codigo, pref("clear"));
  return { outcome, codeCopied };
}

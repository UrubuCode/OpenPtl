// Preencher uma aba. Usado pelo popup, pelos atalhos e pelo menu do botão
// direito.

import { api } from "./api.js";
import { copySecret } from "./clipboard.js";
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

/** Em que quadro está o formulário, do mais útil para o menos. */
const ORDER = ["login", "codigo", "troca", "usuario", "cadastro"];

async function findForm(tabId, origin) {
  const everywhere = { tabId, allFrames: true };
  await api.scripting.executeScript({ target: everywhere, files: ["detect.js"] });
  const frames = await api.scripting.executeScript({
    target: everywhere,
    func: (site) => globalThis.openptlForms?.look(site),
    args: [origin],
  });
  return frames
    .filter(({ result }) => result)
    .sort((left, right) => ORDER.indexOf(left.result) - ORDER.indexOf(right.result))[0];
}

/** Há segredo aqui: vai só para o quadro escolhido. */
async function write(tabId, frameId, origin, data) {
  // A aba pode ter mudado de site enquanto o OpenPtl respondia.
  if (originOf(await api.tabs.get(tabId)) !== origin) return "origem_mudou";
  const [frame] = await api.scripting.executeScript({
    target: { tabId, frameIds: [frameId] },
    func: (site, values) => globalThis.openptlForms.fill(site, values),
    args: [origin, data],
  });
  return frame?.result;
}

/**
 * Devolve `{ outcome, codeCopied }`. `outcome` é o código de `fill`, em
 * `detect.js`.
 */
export async function fillTab(tabId, origin, login) {
  const form = await findForm(tabId, origin);
  if (!form) return { outcome: "sem_campo" };
  if (form.result === "cadastro") return { outcome: "cadastro" };
  if (form.result === "codigo") {
    if (!login.tem_codigo) return { outcome: "sem_codigo" };
    const { codigo } = await codeOf(origin, login.id);
    return { outcome: await write(tabId, form.frameId, origin, { code: codigo }) };
  }

  const { usuario, senha } = await secretOf(origin, login.id);
  const outcome = await write(tabId, form.frameId, origin, { user: usuario, password: senha });
  const filled = ["preenchido", "so_senha"].includes(outcome);
  const codeCopied = Boolean(filled && login.tem_codigo && pref("copyCode"));
  if (codeCopied) await copySecret((await codeOf(origin, login.id)).codigo, pref("clear"));
  return { outcome, codeCopied };
}

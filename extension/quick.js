// Atalhos de teclado e menu do botão direito. Agem direto quando há um só login
// para o site; com mais de um, ou cofre fechado, abrem a janela.

import { api } from "./api.js";
import { copySecret, copyText } from "./clipboard.js";
import { savePending } from "./draft.js";
import { fillTab, originOf } from "./fill-tab.js";
import { rememberGenerated } from "./history.js";
import { generate } from "./password.js";
import { loadPrefs, pref } from "./prefs.js";
import { codeOf, listLogins, lockVault, NotReady, secretOf } from "./requests.js";

const MENU = [
  ["preencher", "Preencher login"],
  ["copiar_usuario", "Copiar usuário"],
  ["copiar_senha", "Copiar senha"],
  ["copiar_codigo", "Copiar código 2FA"],
  ["gerar_senha", "Gerar e copiar uma senha"],
];

const FILLED = ["preenchido", "so_senha", "so_usuario", "codigo"];

/** Uma ação sobre o único login do site. Devolve se deu certo. */
export const ACTIONS = {
  preencher: async (tab, origin, login) => FILLED.includes((await fillTab(tab.id, origin, login)).outcome),
  copiar_usuario: async (_tab, _origin, login) => {
    await copyText(login.usuario);
    return true;
  },
  copiar_senha: async (_tab, origin, login) => {
    await copySecret((await secretOf(origin, login.id)).senha, pref("clear"));
    return true;
  },
  copiar_codigo: async (_tab, origin, login) => {
    if (!login.tem_codigo) return false;
    await copySecret((await codeOf(origin, login.id)).codigo, pref("clear"));
    return true;
  },
};

const BADGE_MS = 2500;
let clearing;
/** O que volta ao ícone depois do aviso: a contagem de logins. */
let after = async () => {};

export function onFlashEnd(restore) {
  after = restore;
}

/** Sem janela aberta, o ícone da barra é onde dá para responder. */
async function flash(tab, ok) {
  const tabId = tab.id;
  // Senão o prazo do aviso anterior apagaria este.
  clearTimeout(clearing);
  await api.action.setBadgeBackgroundColor({ tabId, color: ok ? "#13824f" : "#b3261e" });
  await api.action.setBadgeText({ tabId, text: ok ? "ok" : "!" });
  clearing = setTimeout(() => after(tab).catch(() => {}), BADGE_MS);
}

export function openWindow(tab) {
  return api.action.openPopup({ windowId: tab.windowId });
}

async function run(name, tab) {
  await loadPrefs();
  if (name === "trancar") {
    await lockVault();
    return flash(tab, true);
  }
  if (name === "gerar_senha") {
    const { password } = generate(pref("generator"));
    await rememberGenerated(password);
    await copySecret(password, pref("clear"));
    return flash(tab, true);
  }

  const origin = originOf(tab);
  if (!origin) return flash(tab, false);
  let logins;
  try {
    logins = await listLogins(origin);
  } catch (error) {
    if (error instanceof NotReady) {
      // Destrancou, a janela conclui o pedido.
      await savePending(name, tab, origin);
      return openWindow(tab);
    }
    throw error;
  }
  if (logins.length !== 1) return openWindow(tab);
  return flash(tab, await ACTIONS[name](tab, origin, logins[0]));
}

function start(name, tab) {
  run(name, tab).catch((error) => {
    console.error(error);
    flash(tab, false).catch(() => {});
  });
}

export function watchQuickActions() {
  api.runtime.onInstalled.addListener(async () => {
    await api.contextMenus.removeAll();
    api.contextMenus.create({ id: "openptl", title: "OpenPtl", contexts: ["page", "editable"] });
    for (const [id, title] of MENU) {
      api.contextMenus.create({ id, title, parentId: "openptl", contexts: ["page", "editable"] });
    }
  });
  api.contextMenus.onClicked.addListener((info, tab) => start(info.menuItemId, tab));
  api.commands.onCommand.addListener((command, tab) => start(command, tab));
}

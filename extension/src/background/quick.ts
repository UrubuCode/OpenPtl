/**
 * Keyboard shortcuts and the right-click menu.
 *
 * They act straight away when the site has exactly one login; with more
 * than one, or a locked vault, they open the window — a shortcut must
 * never guess which credential the person meant.
 */
import { api } from "../browser.ts";
import { listLogins, lockVault, secretOf, codeOf } from "../api/client.ts";
import { NotReady } from "../api/errors.ts";
import type { LoginSummary } from "../api/types.ts";
import { t } from "../lang/index.ts";
import { copySecret, copyText } from "./clipboard.ts";
import { fillTab, originOf } from "./fill-tab.ts";
import { rememberGenerated, savePending } from "./memory.ts";
import { generate } from "./password.ts";
import { loadPrefs, pref } from "./prefs.ts";

/** Menu entries: the action's name, and its title in the language in force. */
const menu = (): Array<[string, string]> => [
  ["fill", t("Fill login")],
  ["copy_user", t("Copy username")],
  ["copy_password", t("Copy password")],
  ["copy_code", t("Copy 2FA code")],
  ["generate_password", t("Generate and copy a password")],
];

const FILLED = ["filled", "password_only", "username_only", "code"];

type Action = (
  tab: chrome.tabs.Tab,
  origin: string,
  login: LoginSummary,
) => Promise<boolean>;

/** One action on the site's single login. Says whether it worked. */
export const ACTIONS: Record<string, Action> = {
  fill: async (tab, origin, login) =>
    FILLED.includes((await fillTab(tab.id!, origin, login)).outcome),
  copy_user: async (_tab, _origin, login) => {
    await copyText(login.username);
    return true;
  },
  copy_password: async (_tab, origin, login) => {
    await copySecret((await secretOf(origin, login.item)).password, pref("clear"));
    return true;
  },
  copy_code: async (_tab, origin, login) => {
    if (!login.has_code) return false;
    await copySecret((await codeOf(origin, login.item)).code, pref("clear"));
    return true;
  },
};

const BADGE_MS = 2500;
let clearing: ReturnType<typeof setTimeout> | undefined;

/** What goes back on the badge after the flash: the login count. */
let after: (tab: chrome.tabs.Tab) => Promise<void> = async () => {};

export function onFlashEnd(restore: (tab: chrome.tabs.Tab) => Promise<void>): void {
  after = restore;
}

/** With no window open, the toolbar badge is the only place to answer. */
async function flash(tab: chrome.tabs.Tab, ok: boolean): Promise<void> {
  const tabId = tab.id!;
  // Otherwise the previous flash's timer would clear this one.
  clearTimeout(clearing);
  await api.action.setBadgeBackgroundColor({ tabId, color: ok ? "#13824f" : "#b3261e" });
  await api.action.setBadgeText({ tabId, text: ok ? "ok" : "!" });
  clearing = setTimeout(() => {
    after(tab).catch(() => {});
  }, BADGE_MS);
}

export function openWindow(tab: chrome.tabs.Tab): Promise<void> {
  return api.action.openPopup({ windowId: tab.windowId });
}

async function run(name: string, tab: chrome.tabs.Tab): Promise<void> {
  await loadPrefs();

  if (name === "lock") {
    await lockVault();
    return flash(tab, true);
  }
  if (name === "generate_password") {
    const { password } = generate(pref("generator"));
    await rememberGenerated(password);
    await copySecret(password, pref("clear"));
    return flash(tab, true);
  }

  const origin = originOf(tab);
  if (!origin) return flash(tab, false);

  let logins: LoginSummary[];
  try {
    logins = (await listLogins(origin)).logins;
  } catch (error) {
    if (error instanceof NotReady) {
      // Once unlocked, the window finishes what was asked.
      await savePending(name, tab.id!, origin);
      return openWindow(tab);
    }
    throw error;
  }

  if (logins.length !== 1) return openWindow(tab);
  const action = ACTIONS[name];
  if (!action) return flash(tab, false);
  return flash(tab, await action(tab, origin, logins[0]!));
}

function start(name: string, tab?: chrome.tabs.Tab): void {
  if (!tab) return;
  run(name, tab).catch((error: unknown) => {
    console.error(error);
    flash(tab, false).catch(() => {});
  });
}

/**
 * (Re)creates the right-click menu. The titles are text the person reads, so
 * this waits for `loadPrefs()` — the language is not in force before it.
 */
async function buildMenu(): Promise<void> {
  await loadPrefs();
  await api.contextMenus.removeAll();
  api.contextMenus.create({
    id: "openptl",
    title: "OpenPtl",
    contexts: ["page", "editable"],
  });
  for (const [id, title] of menu()) {
    api.contextMenus.create({
      id,
      title,
      parentId: "openptl",
      contexts: ["page", "editable"],
    });
  }
}

export function watchQuickActions(): void {
  api.runtime.onInstalled.addListener(() => void buildMenu().catch(console.error));
  // The menu does not follow a language switch on its own.
  api.storage.onChanged.addListener((changes, area) => {
    const before = (changes["preferences"]?.oldValue as { language?: string } | undefined)?.language;
    const after = (changes["preferences"]?.newValue as { language?: string } | undefined)?.language;
    if (area === "local" && changes["preferences"] && before !== after) {
      void buildMenu().catch(console.error);
    }
  });
  api.contextMenus.onClicked.addListener((info, tab) => start(String(info.menuItemId), tab));
  api.commands.onCommand.addListener((command, tab) => start(command, tab));
}

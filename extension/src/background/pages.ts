/**
 * The background's side of whatever runs inside pages: which scripts go in,
 * the list in the fields, the offer to save, and the toolbar count.
 *
 * A page script NEVER receives a stored password, and the origin always
 * comes from the tab rather than from what the script claims — a content
 * script shares a process with the page, so anything it says about itself
 * is as trustworthy as the page.
 */
import { api, sessionStore } from "../browser.ts";
import {
  compareLogin,
  listLogins,
  passkey,
  saveLogin,
  updatePassword,
} from "../api/client.ts";
import { NotReady } from "../api/errors.ts";
import { t } from "../lang/index.ts";
import type { LoginSummary } from "../api/types.ts";
import { fillTab, originOf } from "./fill-tab.ts";
import { rememberGenerated, saveDraft } from "./memory.ts";
import { generate } from "./password.ts";
import { loadPrefs, pref, setPref } from "./prefs.ts";
import { onFlashEnd, openWindow } from "./quick.ts";
import { ALL_SITES, hasAccess } from "./site-access.ts";

const CAPTURE_MS = 2 * 60 * 1000;

// --- Scripts in pages -------------------------------------------------------

interface WantedScript {
  id: string;
  js: string[];
  runAt: chrome.scripting.RegisteredContentScript["runAt"];
  world?: "MAIN" | "ISOLATED";
}

function wantedScripts(): WantedScript[] {
  const scripts: WantedScript[] = [];
  if (pref("icon") || pref("offerSave")) {
    // One bundle, because the detection and the overlay are inside it now.
    scripts.push({ id: "field-icon", js: ["inline.js"], runAt: "document_idle" });
  }
  if (pref("passkeys")) {
    // Before the site, which may keep the original function on load.
    scripts.push({ id: "passkeys", js: ["passkeys.js"], runAt: "document_start" });
    scripts.push({
      id: "passkeys-page",
      js: ["passkeys-page.js"],
      runAt: "document_start",
      world: "MAIN",
    });
  }
  return scripts;
}

/** Brings the pages in line with the permission and the current settings. */
async function syncPages(): Promise<void> {
  await loadPrefs();
  const wanted = (await hasAccess()) ? wantedScripts() : [];
  const same = (left: { id: string; js?: string[] | undefined }, right: { id: string; js?: string[] | undefined }) =>
    left.id === right.id && (left.js ?? []).join() === (right.js ?? []).join();

  const registered = await api.scripting.getRegisteredContentScripts();
  const old = registered.filter((script) => !wanted.some((other) => same(script, other)));
  const fresh = wanted.filter((script) => !registered.some((other) => same(script, other)));

  if (old.length) {
    await api.scripting.unregisterContentScripts({ ids: old.map(({ id }) => id) });
  }
  if (!fresh.length) return;

  await api.scripting.registerContentScripts(
    fresh.map((script) => ({ ...script, matches: [...ALL_SITES] })),
  );
  // Tabs that are already open do not reload on their own.
  for (const tab of await api.tabs.query({ url: [...ALL_SITES] })) {
    for (const { js, world = "ISOLATED" } of fresh) {
      api.scripting
        .executeScript({ target: { tabId: tab.id! }, files: js, world })
        .catch(() => {}); // an extension store page refuses injection
    }
  }
}

// --- The offer to save ------------------------------------------------------

interface Capture {
  origin: string;
  username?: string;
  password?: string;
  item?: string;
  at: number;
}

const key = (tabId: number): string => `capture:${tabId}`;

async function readCapture(tabId: number): Promise<Capture | null> {
  const stored = await sessionStore().get(key(tabId));
  const saved = stored[key(tabId)] as Capture | undefined;
  return saved && Date.now() - saved.at < CAPTURE_MS ? saved : null;
}

const writeCapture = (tabId: number, capture: Omit<Capture, "at">): Promise<void> =>
  sessionStore().set({ [key(tabId)]: { ...capture, at: Date.now() } });

const dropCapture = (tabId: number): Promise<void> => sessionStore().remove(key(tabId));

/** Compares with the vault and says what to ask, or nothing. */
async function offerFor(tabId: number): Promise<unknown> {
  const capture = await readCapture(tabId);
  if (!capture?.password) return null;

  const { origin, username = "", password } = capture;
  const { host } = new URL(origin);
  if (pref("ignored").includes(host)) {
    await dropCapture(tabId);
    return null;
  }

  let found: { result: string; item?: string; title?: string } = { result: "new" };
  try {
    found = await compareLogin(origin, username, password);
  } catch (error) {
    // Locked still allows the offer: saving will ask to unlock.
    if (!(error instanceof NotReady) || !error.state.startsWith("locked")) throw error;
  }
  if (found.result === "same") {
    await dropCapture(tabId);
    return null;
  }

  await writeCapture(tabId, { ...capture, item: found.item ?? "" });
  return { action: found.item ? "update" : "save", username, host, title: found.title };
}

/** Carries what was typed into the extension window's form. */
async function review(tab: chrome.tabs.Tab, capture: Capture): Promise<void> {
  const { origin, item, username = "", password = "" } = capture;
  const values: Record<string, string> = {
    title: "",
    username,
    password,
    totp: "",
    notes: "",
    sites: origin.startsWith("http:") ? origin : new URL(origin).host,
  };
  // Editing: only the password changes; the rest comes from the vault.
  await saveDraft({ origin, ...(item ? { item } : {}), values: item ? { password } : values });
  await openWindow(tab);
}

async function answerOffer(tab: chrome.tabs.Tab, answer: string): Promise<string | null> {
  const capture = await readCapture(tab.id!);
  await dropCapture(tab.id!);
  if (!capture?.password) return null;

  const { origin, item, username = "", password } = capture;
  if (answer === "never") {
    await setPref("ignored", [...pref("ignored"), new URL(origin).host]);
    return t("I will not ask again on this site. You can undo it in Settings.");
  }
  if (answer === "review") await review(tab, capture);
  if (answer !== "yes") return null;

  try {
    if (item) {
      await updatePassword(origin, item, password);
      return t("Password updated. The previous one was kept.");
    }
    const login = {
      item: "",
      title: "",
      username,
      password,
      notes: "",
      sites: [origin],
      exact: false,
    };
    const { message } = await saveLogin(origin, login);
    counts.clear();
    return message ?? t("Login saved in OpenPtl.");
  } catch (error) {
    if (!(error instanceof NotReady)) throw error;
    await review(tab, capture);
    return null;
  }
}

// --- The list in the fields -------------------------------------------------

async function menuFor(origin: string): Promise<{ logins?: unknown[]; state?: string }> {
  try {
    const { logins } = await listLogins(origin);
    return {
      logins: logins.map(({ item, title, username }) => ({ id: item, title, username })),
    };
  } catch (error) {
    if (error instanceof NotReady) return { state: error.state };
    throw error;
  }
}

async function useLogin(tabId: number, origin: string, id: string): Promise<string | null> {
  const logins: LoginSummary[] = (await listLogins(origin)).logins;
  const login = logins.find((found) => found.item === id);
  return login ? (await fillTab(tabId, origin, login)).outcome : null;
}

async function newPassword(): Promise<string> {
  const { password } = generate(pref("generator"));
  await rememberGenerated(password);
  return password;
}

// --- Passkeys ---------------------------------------------------------------

const list = (value: unknown): string[] => (Array.isArray(value) ? value.map(String) : []);

/** `{ domain, passkeys }`, `{ state }`, or nothing when the page may not ask. */
async function passkeysFor(origin: string, message: Record<string, unknown>): Promise<unknown> {
  try {
    const reply = await passkey("list_passkeys", {
      origin,
      domain: message["domain"],
      allowed: list(message["allowed"]),
    });
    return reply.kind === "passkeys" ? reply.data : null;
  } catch (error) {
    if (error instanceof NotReady) return { state: error.state };
    throw error;
  }
}

// Field by field: the request comes from the page and does not get to
// choose the origin.
const createPasskey = (origin: string, m: Record<string, unknown>) =>
  passkey("create_passkey", {
    origin,
    domain: m["domain"],
    site_name: m["site_name"],
    account: m["account"],
    username: m["username"],
    display_name: m["display_name"],
    challenge: m["challenge"],
    excluded: list(m["excluded"]),
    verify: m["verify"],
  });

const usePasskey = (origin: string, m: Record<string, unknown>) =>
  passkey("use_passkey", {
    origin,
    domain: m["domain"],
    item: m["item"],
    challenge: m["challenge"],
    verify: m["verify"],
  });

// --- The number on the icon -------------------------------------------------

/** Each query opens the bridge; browsing the same site need not reopen it. */
const COUNT_MS = 30_000;
const counts = new Map<string, { at: number; total: number }>();

async function showCount(tab: chrome.tabs.Tab): Promise<void> {
  const origin = originOf(tab);
  if (!origin || !pref("count")) {
    await api.action.setBadgeText({ tabId: tab.id!, text: "" });
    return;
  }
  let known = counts.get(origin);
  if (!known || Date.now() - known.at > COUNT_MS) {
    const { logins = [] } = await menuFor(origin);
    known = { at: Date.now(), total: logins.length };
    counts.set(origin, known);
  }
  await api.action.setBadgeBackgroundColor({ tabId: tab.id!, color: "#1f62d0" });
  await api.action.setBadgeText({
    tabId: tab.id!,
    text: known.total ? String(known.total) : "",
  });
}

// --- Wiring -----------------------------------------------------------------

interface Where {
  tab: chrome.tabs.Tab;
  origin: string;
}

type Handler = (where: Where, message: Record<string, unknown>) => Promise<unknown> | unknown;

const HANDLERS: Record<string, Handler> = {
  open: ({ tab }) => openWindow(tab).then(() => true),
  list: ({ origin }) => menuFor(origin),
  use: ({ tab, origin }, message) => useLogin(tab.id!, origin, String(message["item"])),
  generate: () => newPassword(),
  passkeys: ({ origin }, message) => passkeysFor(origin, message),
  create_passkey: ({ origin }, message) => createPasskey(origin, message),
  use_passkey: ({ origin }, message) => usePasskey(origin, message),
  username_submitted: ({ tab, origin }, message) =>
    writeCapture(tab.id!, { origin, username: String(message["username"] ?? "") }),
  async login_submitted({ tab, origin }, message) {
    const before = await readCapture(tab.id!);
    // Two-step login: the user came on the previous screen.
    const earlier = before?.origin === origin ? before.username : "";
    await writeCapture(tab.id!, {
      origin,
      username: String(message["username"] ?? "") || (earlier ?? ""),
      password: String(message["password"] ?? ""),
    });
  },
  login_gone: ({ tab }) => offerFor(tab.id!),
  async page_arrived({ tab }, message) {
    if (!message["asks_password"]) return offerFor(tab.id!);
    // Asking for a password again means the last one did not work. The
    // user from the first step still stands.
    const capture = await readCapture(tab.id!);
    if (capture?.password) {
      await writeCapture(tab.id!, { origin: capture.origin, username: capture.username ?? "" });
    }
    return null;
  },
  offer_answered: ({ tab }, message) => answerOffer(tab, String(message["answer"] ?? "")),
};

export function watchPages(): void {
  onFlashEnd(showCount);

  api.runtime.onMessage.addListener((message: Record<string, unknown>, sender, reply) => {
    const name = String(message?.["kind"] ?? "");
    const handle = Object.hasOwn(HANDLERS, name) && HANDLERS[name];
    // Only the main frame of a tab of ours that we recognize.
    if (!handle || sender.id !== api.runtime.id || !sender.tab || sender.frameId !== 0) {
      return false;
    }
    const origin = originOf(sender.tab);
    // The tab may already be on a different site than the document that asked.
    if (!origin || originOf(sender as unknown as chrome.tabs.Tab) !== origin) return false;

    loadPrefs()
      .then(() => handle({ tab: sender.tab!, origin }, message))
      .then((answer) => reply(answer ?? null))
      .catch((error: unknown) => {
        console.error(error);
        reply(null);
      });
    return true;
  });

  // The permission prompt closes the window, so the background finishes the
  // job. One at a time: two notices together would register the same script.
  let syncing: Promise<void> = Promise.resolve();
  const sync = (): Promise<void> => (syncing = syncing.then(syncPages).catch(console.error));
  for (const event of [
    api.permissions.onAdded,
    api.permissions.onRemoved,
    api.runtime.onInstalled,
  ]) {
    event.addListener(sync);
  }
  api.storage.onChanged.addListener((changes, area) => {
    if (area === "local" && changes["preferences"]) void sync();
  });

  api.tabs.onUpdated.addListener((_id, change, tab) => {
    if (change.status !== "complete") return;
    loadPrefs()
      .then(() => showCount(tab))
      .catch(() => {}); // the tab closed midway
  });
  api.tabs.onRemoved.addListener((id) => void dropCapture(id));
}

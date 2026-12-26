/**
 * Copying a login, and wiping it afterwards.
 *
 * The popup starts the copy and is destroyed as soon as it loses focus, so
 * whoever wipes has to be the service worker, woken by an alarm. That split
 * is the whole reason this file is in `background/` and not in `ui/`.
 */
import { api, offscreen, sessionStore } from "../browser.ts";
import { t } from "../lang/index.ts";

const ALARM = "wipe-clipboard";
const PENDING = "copied";

/** How long a copied password stays. Zero turns the wipe off. */
export const DEFAULT_WIPE_SECONDS = 30;

interface Pending {
  readonly salt: string;
  readonly hash: string;
}

/**
 * A salted digest of what was copied.
 *
 * The point is to recognize our own text later WITHOUT keeping it: storing
 * the password in order to compare it would mean the thing about to be
 * wiped lives in a second place for the whole countdown — and that place is
 * session storage, which is exactly where it should not be.
 */
async function digestOf(text: string, salt: string): Promise<string> {
  const bytes = new TextEncoder().encode(salt + text);
  return [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].join();
}

export async function isOurs(text: string, pending: Pending): Promise<boolean> {
  return (await digestOf(text, pending.salt)) === pending.hash;
}

const hasPage = typeof document !== "undefined";

/**
 * Runs one job in an offscreen document, one at a time.
 *
 * Only a single offscreen document may exist per extension, so a second
 * `createDocument` while one is open throws. The queue is not an
 * optimization: without it, two quick copies lose one of them.
 */
let queue: Promise<void> = Promise.resolve();

function viaOffscreen(message: unknown): Promise<void> {
  const run = async (): Promise<void> => {
    const page = offscreen();
    if (!page) throw new Error("offscreen documents are not available");
    await page.createDocument({
      url: "offscreen.html",
      reasons: ["CLIPBOARD"],
      justification: t("Copy a login and wipe the copied password after the deadline."),
    });
    try {
      await api.runtime.sendMessage(message);
    } finally {
      // Closed even when the copy threw: a document left open is a
      // permission the person can see in the browser's task manager for as
      // long as the browser lives.
      await page.closeDocument();
    }
  };
  queue = queue.then(run, run);
  return queue;
}

export function copyText(text: string): Promise<void> {
  return hasPage ? navigator.clipboard.writeText(text) : viaOffscreen({ kind: "copy", text });
}

/** Copies and schedules the wipe. */
export async function copySecret(text: string, seconds = DEFAULT_WIPE_SECONDS): Promise<void> {
  await copyText(text);
  await api.alarms.clear(ALARM);
  if (!seconds) {
    await sessionStore().remove(PENDING);
    return;
  }
  const salt = crypto.randomUUID();
  await sessionStore().set({ [PENDING]: { salt, hash: await digestOf(text, salt) } });
  await api.alarms.create(ALARM, { when: Date.now() + seconds * 1000 });
}

/**
 * Wipes only if what was copied is still there.
 *
 * The person may have copied something else in the meantime, and clearing
 * their clipboard out from under them is a worse surprise than a password
 * that stayed a minute too long.
 */
async function wipeIfOurs(): Promise<void> {
  const stored = await sessionStore().get(PENDING);
  const pending = stored[PENDING] as Pending | undefined;
  await sessionStore().remove(PENDING);
  if (!pending) return;

  if (!hasPage) {
    await viaOffscreen({ kind: "wipe", pending });
    return;
  }
  if (await isOurs(await navigator.clipboard.readText(), pending)) {
    await navigator.clipboard.writeText("");
  }
}

export function watchAlarms(): void {
  api.alarms.onAlarm.addListener((alarm) => {
    // Never swallowed: a wipe that failed silently is a password sitting in
    // the clipboard with nobody coming back for it.
    if (alarm.name === ALARM) void wipeIfOurs().catch(console.error);
  });
}

/**
 * Copying a secret, and wiping it afterwards.
 *
 * Used by the popup and by the background: the popup closes before the
 * deadline, so whoever wipes has to be the background, woken by an alarm.
 */
import { api, sessionStore } from "../browser.ts";
import { t } from "../lang/index.ts";

const ALARM = "wipe-clipboard";
const PENDING = "copied";

interface Pending {
  salt: string;
  hash: string;
}

/**
 * A digest of what was copied, with a random salt.
 *
 * The point is to recognize our own text later WITHOUT keeping it: storing
 * the password in order to compare it would mean the thing we are about to
 * wipe lives in a second place for the whole countdown.
 */
async function digest(text: string, salt: string): Promise<string> {
  const bytes = new TextEncoder().encode(salt + text);
  return [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].join();
}

export async function matches(text: string, pending: Pending): Promise<boolean> {
  return (await digest(text, pending.salt)) === pending.hash;
}

// --- Chrome: a service worker has no page, and no page means no clipboard.

let queue: Promise<void> = Promise.resolve();

/** Only one offscreen document may exist, so requests line up. */
function viaOffscreen(message: unknown): Promise<void> {
  const run = async (): Promise<void> => {
    await (api as unknown as {
      offscreen: {
        createDocument(options: {
          url: string;
          reasons: string[];
          justification: string;
        }): Promise<void>;
        closeDocument(): Promise<void>;
      };
    }).offscreen.createDocument({
      url: "offscreen.html",
      reasons: ["CLIPBOARD"],
      justification: t("Copy a login and wipe the copied password after the deadline."),
    });
    try {
      await api.runtime.sendMessage(message);
    } finally {
      await (api as unknown as { offscreen: { closeDocument(): Promise<void> } })
        .offscreen.closeDocument();
    }
  };
  queue = queue.then(run, run);
  return queue;
}

const hasPage = typeof document !== "undefined";

export function copyText(text: string): Promise<void> {
  return hasPage
    ? navigator.clipboard.writeText(text)
    : viaOffscreen({ kind: "copy", text });
}

/** Copies and schedules the wipe. Zero seconds turns the wipe off. */
export async function copySecret(text: string, seconds: number): Promise<void> {
  await copyText(text);
  await api.alarms.clear(ALARM);
  if (!seconds) {
    await sessionStore().remove(PENDING);
    return;
  }
  const salt = crypto.randomUUID();
  await sessionStore().set({ [PENDING]: { salt, hash: await digest(text, salt) } });
  await api.alarms.create(ALARM, { when: Date.now() + seconds * 1000 });
}

/**
 * Wipes only if what we copied is still there.
 *
 * The person may have copied something else in the meantime, and clearing
 * their clipboard out from under them would be a worse surprise than a
 * password that stayed one minute too long.
 */
async function clearIfOurs(): Promise<void> {
  const stored = await sessionStore().get(PENDING);
  const pending = stored[PENDING] as Pending | undefined;
  await sessionStore().remove(PENDING);
  if (!pending) return;

  if (!hasPage) {
    await viaOffscreen({ kind: "wipe", pending });
  } else if (await matches(await navigator.clipboard.readText(), pending)) {
    await navigator.clipboard.writeText("");
  }
}

export function watchAlarms(): void {
  api.alarms.onAlarm.addListener((alarm) => {
    if (alarm.name === ALARM) clearIfOurs().catch(console.error);
  });
}

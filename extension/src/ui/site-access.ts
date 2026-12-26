/**
 * Asking for access to pages, from the click that needs it.
 *
 * `permissions.request` only works inside a user gesture, which is why this
 * lives in `ui/` and not in the service worker: the worker has no gesture to
 * be inside of. The popup asks the first time the person fills something,
 * and the browser shows its own prompt.
 *
 * Granted once, it stays granted. Nothing here revokes it — removing a
 * permission the person agreed to, on their behalf and without saying so,
 * would be a worse surprise than leaving it. The browser's own settings are
 * where it is taken back.
 */
import { api } from "../browser.ts";
import { OPTIONAL_SITES } from "../manifest.ts";

const WANTED = { origins: [...OPTIONAL_SITES] };

export async function hasSiteAccess(): Promise<boolean> {
  return api.permissions.contains(WANTED);
}

/**
 * Asks for it if it is not held yet.
 *
 * @returns whether it is held once this resolves — `false` means the person
 * said no, which is an answer and not a failure.
 */
export async function ensureSiteAccess(): Promise<boolean> {
  if (await hasSiteAccess()) return true;
  return api.permissions.request(WANTED);
}

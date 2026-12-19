/**
 * Access to pages.
 *
 * Asked for at runtime, not at install: see `src/manifest.ts`. Without it
 * nothing of the extension appears inside a page, and that is a working
 * state — the popup still lists and copies.
 */
import { api } from "../browser.ts";
import { ALL_SITES } from "../manifest.ts";

export { ALL_SITES };

export const hasAccess = (): Promise<boolean> =>
  api.permissions.contains({ origins: [...ALL_SITES] });

/**
 * Asks for it. Must be called straight from a click: the browser refuses a
 * permission request that comes after an `await`, because it can no longer
 * tell it was the person who asked.
 */
export const requestAccess = (): Promise<boolean> =>
  api.permissions.request({ origins: [...ALL_SITES] });

/**
 * The active tab, and running a fill inside it.
 *
 * # The origin is the browser's answer, never the page's
 *
 * `tab.url` is written by the browser. A page asked for its own origin
 * would answer whatever served it best, and "which logins are yours" would
 * be decided by the site. Every origin in this extension comes from here.
 */
import { api } from "../browser.ts";
import { fillFields } from "../content/fill.ts";

/** The tab the person is looking at, or null. */
export async function activeTab(): Promise<chrome.tabs.Tab | null> {
  const [tab] = await api.tabs.query({ active: true, currentWindow: true });
  return tab ?? null;
}

/**
 * Injects the fill into `tabId` and reports what it did.
 *
 * The password travels as an argument to the injected function and is never
 * written into the page's DOM beyond the field itself, never logged, and
 * never put on `window`. `func` + `args` is what keeps it out of a string
 * that would have to be built — there is no code generation here, which is
 * also what lets the extension ship without `unsafe-eval`.
 */
export async function fillIn(
  tabId: number,
  username: string,
  password: string,
): Promise<boolean> {
  const [result] = await api.scripting.executeScript({
    target: { tabId },
    func: fillFields,
    args: [username, password],
  });
  return result?.result === true;
}

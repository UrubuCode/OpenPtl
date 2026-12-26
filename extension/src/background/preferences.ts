/**
 * What the person chose, outside the vault.
 *
 * Only the language so far. It lives in `storage.local` and not in the
 * vault for the reason the application keeps its own there: the first
 * screen has to be drawn in the right language, and at that moment there
 * is no key and no open vault to read anything from.
 */
import { api } from "../browser.ts";
import { resolveLanguage, useLanguage } from "../lang/index.ts";

const LANGUAGE = "language";

export interface Preferences {
  /** Empty means "follow the browser". */
  readonly language: string;
}

/**
 * Reads the preferences and puts the language in force.
 *
 * Every entry point awaits this before it paints. A `t()` that runs first
 * returns English, which is a correct sentence in the wrong language — the
 * failure is invisible, so the ordering is a rule and not a hope.
 */
export async function loadPreferences(): Promise<Preferences> {
  const stored = await api.storage.local.get(LANGUAGE);
  const language = String(stored[LANGUAGE] ?? "");
  useLanguage(resolveLanguage(language));
  return { language };
}

export async function chooseLanguage(tag: string): Promise<void> {
  await api.storage.local.set({ [LANGUAGE]: tag });
  useLanguage(resolveLanguage(tag));
}

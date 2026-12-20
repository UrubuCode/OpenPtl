/**
 * This browser's preferences, read by the popup and by the background.
 * Never a login and never a password.
 */
import { api } from "../browser.ts";
import { resolveLanguage, useLanguage } from "../lang/index.ts";

export interface GeneratorOptions {
  length: number;
  upper: boolean;
  lower: boolean;
  digits: boolean;
  symbols: boolean;
  /** Drop characters that look alike: I, l, 1, O, 0, o. */
  clear: boolean;
}

export interface Prefs {
  /** Seconds until a copied password is wiped; zero never wipes. */
  clear: number;
  /** Copy the 2FA code after filling. */
  copyCode: boolean;
  // The next four only apply once access to pages has been granted.
  /** Icon and list inside login fields. */
  icon: boolean;
  /** Offer to save or update the password. */
  offerSave: boolean;
  /** Create and use passkeys. */
  passkeys: boolean;
  /** Number of logins for the site on the toolbar badge. */
  count: boolean;
  /** Sites where nothing is offered. */
  ignored: string[];
  /**
   * The interface language, as a BCP 47 tag. Empty follows the browser.
   * Kept here and not asked of the application: that would cost a route and
   * a permission scope for nothing.
   */
  language: string;
  generator: GeneratorOptions;
}

const DEFAULTS: Prefs = {
  clear: 30,
  copyCode: true,
  icon: true,
  offerSave: true,
  passkeys: true,
  count: true,
  ignored: [],
  language: "",
  generator: { length: 20, upper: true, lower: true, digits: true, symbols: true, clear: false },
};

const KEY = "preferences";

let saved: Partial<Prefs> = {};

/**
 * Has to finish before the first `pref` and before the first `t()`.
 *
 * It is also what puts the language in force: the preference lives here, so
 * this is the one place that can know it. A sentence rendered before this
 * resolves is English, which is why every entry point awaits it before it
 * paints anything.
 */
export async function loadPrefs(): Promise<void> {
  const stored = await api.storage.local.get(KEY);
  saved = (stored[KEY] as Partial<Prefs> | undefined) ?? {};
  useLanguage(resolveLanguage(pref("language")));
}

let first: Promise<void> | undefined;

/**
 * `loadPrefs()` once per script, for the content scripts: they load once
 * per page and have no entry point that can `await` at the top. They await
 * this before the first sentence they show.
 */
export const prefsReady = (): Promise<void> => (first ??= loadPrefs());

export function pref<K extends keyof Prefs>(name: K): Prefs[K] {
  return (saved[name] ?? DEFAULTS[name]) as Prefs[K];
}

export function setPref<K extends keyof Prefs>(name: K, value: Prefs[K]): Promise<void> {
  saved = { ...saved, [name]: value };
  return api.storage.local.set({ [KEY]: saved });
}

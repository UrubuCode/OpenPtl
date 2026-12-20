/**
 * Translating what the person reads.
 *
 * The English sentence is the key. `t("Unlock vault")` returns the
 * translation when there is one and the sentence itself when there is not,
 * so a screen is never blank and never shows a raw identifier. This is the
 * same design as the application's `src/lang/`, and the two catalogues keep
 * the same shape so a sentence has one spelling on both sides.
 *
 * **Logs are never translated.** `console.error` and friends stay English
 * always, and so does everything on the wire: an error code is an
 * identifier, not a sentence.
 *
 * **Ordering.** Nothing here reads the stored preference. The language in
 * force starts as English, and `loadPrefs()` (which is what knows the
 * preference) calls `useLanguage` once it has read it. So no `t()` may run
 * before `loadPrefs()` has resolved — a sentence rendered earlier is simply
 * English, and every entry point awaits `loadPrefs()` before it paints.
 */
import { api } from "../browser.ts";
import { available, ENGLISH, pluralOf, textOf } from "./catalog.ts";
import { render } from "./format.ts";

export { available, ENGLISH, labelOf } from "./catalog.ts";

/** The language in force. Module state: each bundle holds its own copy. */
let current = ENGLISH;

/** Puts a language in force. Unknown tags mean English. */
export function useLanguage(tag: string): void {
  current = available().includes(tag) ? tag : ENGLISH;
}

/** The tag in force, for the places that format dates and times. */
export function inForce(): string {
  return current;
}

/**
 * Which language to use, given what the person chose.
 *
 * An empty choice means "follow the browser". The browser's tag is matched
 * whole first and then by its language part, so a `pt-PT` browser lands on
 * `pt-BR` rather than on English — the wrong dialect is far closer than the
 * wrong language. Anything still unmatched is English.
 */
export function resolveLanguage(chosen: string): string {
  const wanted = chosen || api.i18n.getUILanguage();
  const normalized = wanted.replace("_", "-").toLowerCase();
  const tags = available();

  const exact = tags.find((tag) => tag.toLowerCase() === normalized);
  if (exact) return exact;

  const language = normalized.split("-")[0];
  return tags.find((tag) => tag.toLowerCase().split("-")[0] === language) ?? ENGLISH;
}

/** Translates a sentence. */
export function t(english: string): string {
  return textOf(current, english) ?? english;
}

/**
 * Translates a sentence and fills its placeholders.
 *
 * Values are things the person is already looking at — a host, a count.
 * Never a credential: a translated sentence is still a sentence that can
 * end up on a screenshot.
 */
export function tArgs(english: string, ...values: unknown[]): string {
  return render(textOf(current, english) ?? english, values);
}

/**
 * Translates a sentence that counts something.
 *
 * `singular` is written with `{n}` and `plural` is the English plural. The
 * catalogue key is the two joined by ` | `, exactly as the application
 * writes one. Extra `values` fill `{}` and `{0}` as in `tArgs`.
 */
export function tN(singular: string, plural: string, count: number, ...values: unknown[]): string {
  const template =
    pluralOf(current, `${singular} | ${plural}`, count) ?? (count === 1 ? singular : plural);
  return render(template, values, count);
}

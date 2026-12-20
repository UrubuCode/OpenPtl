/**
 * The catalogues, bundled into every entry point.
 *
 * Every language ships inside the extension, and none is fetched. A JSON
 * import is inlined by Bun into each of the six entry bundles, so the
 * strings are there before the first paint with no `fetch` and no `await`
 * — and for the same reason the application gives: a question the person
 * is answering must not be rewordable by a file somebody else can write.
 *
 * English is never a catalogue. It is the key, so it cannot be missing, and
 * an entry nobody translated falls back to it one sentence at a time.
 *
 * Adding a language: drop `<tag>.json` next to this file, import it, and add
 * one line to `BUNDLED` and one to `NAMES`.
 */
import ptBR from "./pt-BR.json";

/** What English is called. It is the key, never a file. */
export const ENGLISH = "en";

/** The key carrying a catalogue's plural rule rather than a sentence. */
export const PLURAL_KEY = "@plural";

/** One value is one sentence; an array is the plural forms in rule order. */
export type Catalogue = Record<string, string | string[]>;

/** Every language the extension carries, by BCP 47 tag. */
export const BUNDLED: Record<string, Catalogue> = { "pt-BR": ptBR };

/**
 * How each language names itself.
 *
 * In its own language on purpose: someone who opened the extension in a
 * language they cannot read still recognizes "Português" in the list.
 */
export const NAMES: Record<string, string> = {
  en: "English",
  "pt-BR": "Português (Brasil)",
};

/** The tags the person may choose from: English first, then the catalogues. */
export function available(): string[] {
  return [ENGLISH, ...Object.keys(BUNDLED)];
}

/** The name of a tag, or the tag itself for one nobody named. */
export function labelOf(tag: string): string {
  return NAMES[tag] ?? tag;
}

/** The translation of a sentence, or `undefined` so the caller keeps English. */
export function textOf(tag: string, english: string): string | undefined {
  const entry = BUNDLED[tag]?.[english];
  const first = Array.isArray(entry) ? entry[0] : entry;
  return first || undefined;
}

/**
 * Which plural form a count selects.
 *
 * Only the rules the shipped catalogues declare are understood, matched on
 * the whole header with whitespace removed. A rule nobody recognizes behaves
 * like English, which is wrong in a visible, reportable way rather than
 * wrong silently in the arithmetic.
 */
function pluralIndex(rule: string, count: number): number {
  const compact = rule.replace(/\s+/g, "");
  // Portuguese, French: zero goes with the singular.
  if (compact === "nplurals=2;plural=(n>1);") return Number(count > 1);
  return Number(count !== 1);
}

/** The plural form this count calls for, or `undefined` to keep English. */
export function pluralOf(tag: string, english: string, count: number): string | undefined {
  const catalogue = BUNDLED[tag];
  const forms = catalogue?.[english];
  if (!catalogue || !Array.isArray(forms) || !forms.length) return undefined;
  const rule = catalogue[PLURAL_KEY];
  const index = Math.min(pluralIndex(typeof rule === "string" ? rule : "", count), forms.length - 1);
  return forms[index] || undefined;
}

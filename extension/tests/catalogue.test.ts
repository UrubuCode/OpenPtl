/**
 * The catalogue against the source, the way `src/lang/catalog_tests.rs` does
 * it for the application.
 *
 * Two failures this catches, both invisible at runtime: an entry whose
 * English sentence no longer exists anywhere (dead weight that makes the
 * file look maintained when it is not), and a translation that dropped a
 * placeholder (the value simply disappears from the sentence, and the
 * person reads "No login stored for ." with nothing after it).
 */
import { describe, expect, test } from "bun:test";
import { Glob } from "bun";
import { BUNDLED, PLURAL_KEY } from "../src/lang/catalog.ts";
import { MANIFEST_TEXT } from "../src/manifest.ts";

/** Every sentence the source asks the catalogue for. */
async function sentencesInSource(): Promise<Set<string>> {
  const found = new Set<string>(Object.values(MANIFEST_TEXT));

  // `t("...")`, `tArgs("...")` and `tN("...", "...")`, with the call
  // possibly broken across lines. The lookbehind keeps `createElement("li")`
  // out: without it, every identifier ending in `t` is a hit.
  const calls = /(?<![A-Za-z0-9_$])t(?:Args|N)?\(\s*((?:"(?:\\.|[^"\\])*"\s*,?\s*)+)/g;
  const literals = /"((?:\\.|[^"\\])*)"/g;

  for await (const file of new Glob("src/**/*.ts").scan(".")) {
    const source = await Bun.file(file).text();
    // The doc comments explain `t()` with examples, which are not sentences
    // this extension renders. Stripped before matching.
    const code = source.replace(/\/\*\*[\s\S]*?\*\//g, "");
    for (const call of code.matchAll(calls)) {
      for (const literal of call[1]!.matchAll(literals)) {
        found.add(unescape(literal[1]!));
      }
    }
  }

  // The scope explanations are a table read through `t()` at the call site.
  const status = await Bun.file("src/ui/pages/status.ts").text();
  for (const row of status.matchAll(/\[SCOPES\.\w+\]:\s*"((?:\\.|[^"\\])*)"/g)) {
    found.add(unescape(row[1]!));
  }

  // The popup's static text carries its sentence as the attribute value.
  const html = await Bun.file("public/popup.html").text();
  for (const attribute of html.matchAll(/data-i18n(?:-[a-z-]+)?="([^"]*)"/g)) {
    found.add(attribute[1]!);
  }
  return found;
}

const unescape = (value: string): string => value.replace(/\\(.)/g, "$1");

const placeholders = (text: string): string[] =>
  [...text.matchAll(/\{(\w*)\}/g)].map((match) => match[1]!).sort();

describe.each(Object.entries(BUNDLED))("%s", (tag, catalogue) => {
  test("has no entry whose English sentence is gone from the source", async () => {
    const source = await sentencesInSource();
    const dead = Object.keys(catalogue).filter((key) => key !== PLURAL_KEY && !source.has(key));
    expect({ tag, dead }).toEqual({ tag, dead: [] });
  });

  test("keeps every placeholder of the sentence it translates", () => {
    const dropped: string[] = [];
    for (const [english, entry] of Object.entries(catalogue)) {
      if (english === PLURAL_KEY) continue;
      for (const form of Array.isArray(entry) ? entry : [entry]) {
        // `{n}` may be spelled out in words — "one login" reads better than
        // "1 login", and a language that needs that must be allowed it.
        const wanted = placeholders(english).filter((name) => name !== "n");
        const got = placeholders(form).filter((name) => name !== "n");
        // Compared as JSON and not with `join`: an anonymous `{}` has the
        // empty string for a name, so `[""].join()` and `[].join()` are
        // both "" -- and `{}` is the placeholder this catalogue uses most.
        // A mutation test with a sentence whose `{}` had been dropped
        // passed against that version of this check.
        if (JSON.stringify(wanted) !== JSON.stringify(got)) dropped.push(english);
      }
    }
    expect(dropped).toEqual([]);
  });

  test("declares a plural rule, so a count is not guessed at", () => {
    expect(typeof catalogue[PLURAL_KEY]).toBe("string");
  });
});

/**
 * Not an error, and deliberately not a failing test: English is the key, so
 * an untranslated sentence falls back to it one sentence at a time. A
 * half-translated catalogue is a mixed screen, never a broken one. This
 * only reports the gap, so somebody can see how big it is.
 */
test("reports how much of the source each catalogue covers", async () => {
  const source = await sentencesInSource();
  for (const [tag, catalogue] of Object.entries(BUNDLED)) {
    const missing = [...source].filter((sentence) => !(sentence in catalogue));
    console.log(`${tag}: ${source.size - missing.length}/${source.size} sentences`);
    if (missing.length) console.log(`  untranslated: ${missing.join(" | ")}`);
  }
  expect(source.size).toBeGreaterThan(0);
});

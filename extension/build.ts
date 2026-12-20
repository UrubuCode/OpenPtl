/**
 * The build. `bun run build` writes `dist/`, loadable as an unpacked
 * extension.
 *
 * Bun and not a bundler config file: there are six entry points and a
 * folder to copy, and anything that can be said in fifty lines of a real
 * language should not become a configuration dialect.
 */
import { cp, mkdir, rename, rm, writeFile } from "node:fs/promises";
import { BUNDLED, ENGLISH, textOf } from "./src/lang/catalog.ts";
import { MANIFEST_TEXT, manifest } from "./src/manifest.ts";

const OUT = "dist";

/**
 * Each entry becomes one file at the root of `dist`, because a manifest
 * names files, not modules. The value is the name it has to end up with.
 */
const ENTRIES: Record<string, string> = {
  "src/background/index.ts": "background.js",
  "src/ui/popup.ts": "popup.js",
  "src/ui/offscreen.ts": "offscreen.js",
  // The field icon, the detection and the save offer are one bundle: they
  // read the same form, and splitting them is how they drift apart.
  "src/content/inline.ts": "inline.js",
  "src/content/passkeys-entry.ts": "passkeys.js",
  "src/content/passkeys-page.ts": "passkeys-page.js",
};

await rm(OUT, { recursive: true, force: true });
await mkdir(OUT, { recursive: true });

const built = await Bun.build({
  entrypoints: Object.keys(ENTRIES),
  outdir: OUT,
  target: "browser",
  format: "esm",
  // Readable in the browser's debugger, which is where an extension is
  // actually debugged; the size difference is irrelevant here.
  minify: false,
  sourcemap: "linked",
  // Flat, so nothing lands in a folder the manifest does not know about.
  naming: { entry: "[name].[ext]", chunk: "[name]-[hash].[ext]" },
});

if (!built.success) {
  for (const log of built.logs) console.error(log);
  process.exit(1);
}

// Bun names the output after the source file; the manifest names something
// else for two of them.
for (const [entry, wanted] of Object.entries(ENTRIES)) {
  const base = entry.split("/").pop()!.replace(/\.ts$/, "");
  for (const suffix of ["js", "js.map"]) {
    const from = `${OUT}/${base}.${suffix}`;
    const to = `${OUT}/${wanted.replace(/\.js$/, "")}.${suffix}`;
    if (from !== to && (await Bun.file(from).exists())) await rename(from, to);
  }
}

await cp("public", OUT, { recursive: true });

/**
 * The text the browser reads itself, as `_locales/<lang>/messages.json`.
 *
 * English is the default locale and comes from the sentences in the
 * manifest module; every other language comes from the same catalogue the
 * extension's own screens use, so a sentence has one translation. Browsers
 * name locale folders with an underscore (`pt_BR`).
 */
const localeFolders: Record<string, string> = { [ENGLISH]: ENGLISH };
for (const tag of Object.keys(BUNDLED)) localeFolders[tag] = tag.replace("-", "_");

for (const [tag, folder] of Object.entries(localeFolders)) {
  const messages = Object.fromEntries(
    Object.entries(MANIFEST_TEXT).map(([name, english]) => [
      name,
      { message: tag === ENGLISH ? english : (textOf(tag, english) ?? english) },
    ]),
  );
  await mkdir(`${OUT}/_locales/${folder}`, { recursive: true });
  await writeFile(
    `${OUT}/_locales/${folder}/messages.json`,
    `${JSON.stringify(messages, null, 2)}\n`,
  );
}
await writeFile(`${OUT}/manifest.json`, `${JSON.stringify(manifest, null, 2)}\n`);

const names = Object.values(ENTRIES).join(", ");
console.log(`dist/ ready: ${names}, the manifest and the locales.`);

/**
 * The popup's entry point: theme, settings, tabs, and the vault screen.
 */
import { api } from "../browser.ts";
import { loadPrefs, pref, setPref, type Prefs } from "../background/prefs.ts";
import { requestAccess, hasAccess } from "../background/site-access.ts";
import { translateDocument } from "../lang/dom.ts";
import { available, labelOf, t } from "../lang/index.ts";
import { startGenerator } from "./generator.ts";
import { setForget } from "./status.ts";
import { $, show } from "./dom.ts";
import { bindVault, forgetVault, startVault } from "./vault.ts";

/**
 * Theme lives in `localStorage`, which answers immediately.
 *
 * `storage.local` is a promise, and the window would paint in the wrong
 * theme and then flip — the one place where a synchronous store is the
 * right tool.
 */
function startTheme(): void {
  const apply = (theme: string): void => {
    document.documentElement.dataset["theme"] = theme;
  };
  const theme = localStorage.getItem("theme") ?? "system";
  apply(theme);

  const form = $<HTMLFormElement>("theme");
  (form.elements.namedItem("theme") as HTMLInputElement).value = theme;
  form.addEventListener("change", (event) => {
    const value = (event.target as HTMLInputElement).value;
    apply(value);
    localStorage.setItem("theme", value);
  });
}

/** The language picker: a change reloads the window, which is the simplest honest redraw. */
function startLanguage(): void {
  const select = $<HTMLSelectElement>("language");
  select.replaceChildren(
    new Option(t("Follow the browser"), ""),
    ...available().map((tag) => new Option(labelOf(tag), tag)),
  );
  select.value = pref("language");
  select.addEventListener("change", () => {
    setPref("language", select.value).then(() => location.reload(), console.error);
  });
}

function startSettings(): void {
  const clear = $<HTMLInputElement>("clear");
  clear.value = String(pref("clear"));
  clear.addEventListener("change", (event) =>
    setPref("clear", Number((event.target as HTMLInputElement).value)),
  );

  const copyCode = $<HTMLInputElement>("copy-code");
  copyCode.checked = pref("copyCode");
  copyCode.addEventListener("change", (event) =>
    setPref("copyCode", (event.target as HTMLInputElement).checked),
  );

  $("version").textContent = api.runtime.getManifest().version;
}

function startPageSettings(): void {
  for (const box of document.querySelectorAll<HTMLInputElement>("[data-pref]")) {
    const name = box.dataset["pref"] as keyof Prefs;
    box.checked = Boolean(pref(name));
    box.addEventListener("change", () => void setPref(name, box.checked as never));
  }

  const showIgnored = (): void => {
    const sites = pref("ignored");
    $("ignored").hidden = !sites.length;
    $("ignored-list").replaceChildren(
      ...sites.map((site) => {
        const template = $<HTMLTemplateElement>("ignored-site");
        const row = (template.content.cloneNode(true) as DocumentFragment)
          .firstElementChild as HTMLElement;
        row.querySelector(".field")!.textContent = site;
        row.querySelector("button")!.addEventListener("click", async () => {
          await setPref(
            "ignored",
            pref("ignored").filter((other) => other !== site),
          );
          showIgnored();
        });
        return row;
      }),
    );
  };
  showIgnored();
}

/**
 * The notice about access to pages, shown only while it is missing.
 *
 * The request runs with no `await` before it: the browser only accepts a
 * permission request inside the click that asked for it.
 */
async function bindAccessNotice(notice: HTMLElement): Promise<void> {
  const refresh = async (): Promise<void> => {
    notice.hidden = await hasAccess();
  };
  notice.querySelector("button")!.addEventListener("click", () => {
    requestAccess().catch(console.error).finally(refresh);
  });
  await refresh();
}

/** Shows the real key: the person may have changed it in the browser. */
async function showShortcuts(): Promise<void> {
  const rows = (await api.commands.getAll()).map(({ name, description, shortcut }) => {
    const row = document.createElement("div");
    const term = document.createElement("dt");
    const keys = document.createElement("dd");
    term.textContent = name === "_execute_action" ? t("Open this window") : description ?? "";
    keys.textContent = shortcut || t("no key");
    row.append(term, keys);
    return row;
  });
  $("shortcuts").replaceChildren(...rows);
}

function startTabs(): void {
  for (const tab of document.querySelectorAll<HTMLElement>("nav button")) {
    tab.addEventListener("click", () => {
      // Leaving through the tabs also wipes the password on screen.
      if (!$("back").hidden) ($("back") as HTMLButtonElement).click();
      show(tab.dataset["tab"]!);
    });
  }
}

startTheme();
// Nothing below may call `t()` until the preference has put the language in
// force, and nothing reads the DOM text until it has been translated.
await loadPrefs();
translateDocument();
startLanguage();
startSettings();
startPageSettings();
startTabs();
startGenerator();
bindAccessNotice($("access")).catch(console.error);
showShortcuts().catch(console.error);
setForget(forgetVault);
bindVault();
startVault();

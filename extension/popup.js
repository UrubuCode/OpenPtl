import { api } from "./api.js";
import { startGenerator } from "./generator.js";
import { bindInlineOption } from "./inline-option.js";
import { loadPrefs, pref, setPref } from "./prefs.js";
import { setForget } from "./status.js";
import { $, show } from "./ui.js";
import { bindVault, forgetVault, startVault } from "./vault.js";

/** Fica em `localStorage`, que responde na hora: senão a janela piscaria. */
function startTheme() {
  const apply = (theme) => (document.documentElement.dataset.theme = theme);
  const theme = localStorage.getItem("tema") ?? "system";
  apply(theme);
  $("theme").elements.theme.value = theme;
  $("theme").addEventListener("change", (event) => {
    apply(event.target.value);
    localStorage.setItem("tema", event.target.value);
  });
}

function startSettings() {
  $("clear").value = pref("clear");
  $("clear").addEventListener("change", (event) => setPref("clear", Number(event.target.value)));
  $("copy-code").checked = pref("copyCode");
  $("copy-code").addEventListener("change", (event) => setPref("copyCode", event.target.checked));
  $("version").textContent = api.runtime.getManifest().version;
}

function startPageSettings() {
  for (const box of document.querySelectorAll("[data-pref]")) {
    const { pref: name } = box.dataset;
    box.checked = pref(name);
    box.addEventListener("change", () => setPref(name, box.checked));
  }
  const showIgnored = () => {
    const sites = pref("ignored");
    $("ignored").hidden = !sites.length;
    $("ignored-list").replaceChildren(
      ...sites.map((site) => {
        const row = $("ignored-site").content.cloneNode(true).firstElementChild;
        row.querySelector(".field").textContent = site;
        row.querySelector("button").addEventListener("click", async () => {
          await setPref("ignored", pref("ignored").filter((other) => other !== site));
          showIgnored();
        });
        return row;
      }),
    );
  };
  showIgnored();
}

/** Mostra a tecla de verdade: o usuário pode ter trocado no navegador. */
async function showShortcuts() {
  const rows = (await api.commands.getAll()).map(({ name, description, shortcut }) => {
    const row = document.createElement("div");
    const term = document.createElement("dt");
    const keys = document.createElement("dd");
    term.textContent = name === "_execute_action" ? "Abrir esta janela" : description;
    keys.textContent = shortcut || "sem tecla";
    row.append(term, keys);
    return row;
  });
  $("shortcuts").replaceChildren(...rows);
}

function startTabs() {
  for (const tab of document.querySelectorAll("nav button")) {
    tab.addEventListener("click", () => {
      // Sair pela navegação também apaga a senha que estava na tela.
      if (!$("back").hidden) $("back").click();
      show(tab.dataset.tab);
    });
  }
}

startTheme();
await loadPrefs();
startSettings();
startPageSettings();
startTabs();
startGenerator();
bindInlineOption($("inline")).catch(console.error);
showShortcuts().catch(console.error);
setForget(forgetVault);
bindVault();
startVault();

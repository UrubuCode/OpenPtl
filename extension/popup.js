import { api } from "./api.js";
import { startGenerator } from "./generator.js";
import { $, DEFAULT_CLEAR_SECONDS, recall, remember, show } from "./ui.js";
import { bindInlineOption } from "./inline-option.js";
import { bindVault, startVault } from "./vault.js";

function applyTheme(theme) {
  document.documentElement.dataset.theme = theme;
}

function startSettings() {
  const theme = recall("theme") ?? "system";
  applyTheme(theme);
  $("theme").elements.theme.value = theme;
  $("theme").addEventListener("change", (event) => {
    applyTheme(event.target.value);
    remember("theme", event.target.value);
  });

  $("clear").value = recall("clear") ?? DEFAULT_CLEAR_SECONDS;
  $("clear").addEventListener("change", (event) => remember("clear", Number(event.target.value)));
  $("version").textContent = api.runtime.getManifest().version;
}

function startTabs() {
  for (const tab of document.querySelectorAll("nav button")) {
    tab.addEventListener("click", () => {
      // Sair pela navegação também oculta a senha que estava na tela.
      if (!$("detail").hidden) $("back").click();
      show(tab.dataset.tab);
    });
  }
}

startSettings();
startTabs();
startGenerator();
bindInlineOption($("inline")).catch(console.error);
bindVault();
startVault();

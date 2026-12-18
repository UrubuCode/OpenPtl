import { api } from "./api.js";
import { startGenerator } from "./generator.js";
import { $, recall, remember } from "./ui.js";
import { startVault } from "./vault.js";

function applyTheme(theme) {
  document.documentElement.dataset.theme = theme;
}

function startTheme() {
  const theme = recall("theme") ?? "system";
  applyTheme(theme);
  $("theme").elements.theme.value = theme;
  $("theme").addEventListener("change", (event) => {
    applyTheme(event.target.value);
    remember("theme", event.target.value);
  });
}

function startTabs() {
  const tabs = document.querySelectorAll("nav button");
  for (const tab of tabs) {
    tab.addEventListener("click", () => {
      for (const other of tabs) {
        const chosen = other === tab;
        const screen = $(other.dataset.tab);
        screen.hidden = !chosen;
        if (chosen) {
          other.setAttribute("aria-current", "page");
          document.querySelector("h1").textContent = screen.dataset.title;
        } else {
          other.removeAttribute("aria-current");
        }
      }
      $("toast").hidden = true;
    });
  }
}

startTheme();
startTabs();
startGenerator();
$("version").textContent = api.runtime.getManifest().version;
startVault();

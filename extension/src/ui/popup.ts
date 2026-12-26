/**
 * The popup. Which screen to show, and nothing else.
 *
 * One state decides everything, and it arrives in one message — see
 * `background/overview.ts` for why it is one round trip and not four. This
 * file holds no copy of it: every action that could change something calls
 * `refresh()`, which asks again. A cached overview is a screen that says
 * the vault is open after the person locked it.
 */
import { loadPreferences } from "../background/preferences.ts";
import { t } from "../lang/index.ts";
import { translateDocument } from "../lang/dom.ts";
import { ask } from "./ask.ts";
import { $, show, toast } from "./dom.ts";
import { bindEnrol, paintEnrol } from "./pages/enrol.ts";
import { paintLogins } from "./pages/logins.ts";
import { paintConnections, paintStatus } from "./pages/status.ts";
import { sentenceFor } from "./pages/refusal.ts";

async function refresh(): Promise<void> {
  const answer = await ask({ type: "overview" });
  if (answer.type === "refused") {
    toast(sentenceFor(answer.code, answer.scope), true);
    show("unavailable");
    return;
  }

  const { overview } = answer;
  paintStatus(overview);

  switch (overview.state) {
    case "ready":
      paintLogins(overview, () => void refresh());
      show("logins");
      // Not awaited: the servers are a detail at the bottom of another
      // screen, and making the popup wait for a second round trip to paint
      // the first one is how a window opens empty.
      void paintConnections();
      return;

    case "locked":
      show("locked");
      return;

    case "not_enrolled":
      paintEnrol();
      show("enrol");
      return;

    case "unavailable":
      show("unavailable");
  }
}

function bindChrome(): void {
  $("lock").addEventListener("click", () => {
    void ask({ type: "lock" }).then((answer) => {
      if (answer.type === "refused") {
        toast(sentenceFor(answer.code, answer.scope), true);
        return;
      }
      toast(t("Vault closed."));
      void refresh();
    });
  });

  for (const button of document.querySelectorAll<HTMLButtonElement>("nav button")) {
    button.addEventListener("click", () => show(button.dataset["screen"]!));
  }
}

/**
 * The language goes in force before anything is painted.
 *
 * A `t()` that runs first returns English, which is a correct sentence in
 * the wrong language — a failure nobody sees. So the whole popup waits for
 * one read from local storage.
 */
async function start(): Promise<void> {
  await loadPreferences();
  translateDocument();
  bindEnrol(() => void refresh());
  bindChrome();
  await refresh();
}

void start().catch((error: unknown) => {
  console.error("openptl: the popup failed to start", error);
  show("unavailable");
});

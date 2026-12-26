/**
 * The service worker. Wiring only.
 *
 * A service worker is stopped and restarted whenever the browser decides,
 * so this file must be safe to run again from nothing: it registers
 * listeners and holds no state between them. Anything worth remembering
 * goes to `storage.session` — see `clipboard.ts`, which is the one thing
 * here that outlives a single message.
 */
import { api } from "../browser.ts";
import { loadPreferences } from "./preferences.ts";
import { answer } from "./router.ts";
import { watchAlarms } from "./clipboard.ts";
import type { Request } from "./messages.ts";

watchAlarms();
watchCommands();

api.runtime.onMessage.addListener((message: Request, _sender, reply) => {
  // Messages from the offscreen document are its own business and are
  // answered there. Anything without a known `type` is not ours.
  if (!message || typeof message.type !== "string") return false;

  // The language has to be in force before any sentence is built, and the
  // preference lives in storage, so every answer waits for it. It is one
  // read from local storage and it is cached by the browser.
  void loadPreferences()
    .then(() => answer(message))
    .then(reply)
    .catch((error: unknown) => {
      console.error("openptl: answering failed", error);
      reply({ type: "refused", code: "not_ready" });
    });

  // `true` keeps the channel open for the async reply. Returning nothing
  // here closes it, and the popup waits forever for an answer that was
  // already computed.
  return true;
});

/**
 * The keyboard shortcut.
 *
 * Declared in the manifest, so it has to do something: a command a person
 * can press and that answers with nothing is worse than no command at all,
 * because they will press it again. Only `lock` is handled here —
 * `_execute_action` opens the popup and is the browser's own business.
 */
function watchCommands(): void {
  api.commands.onCommand.addListener((command) => {
    if (command !== "lock") return;
    void loadPreferences()
      .then(() => answer({ type: "lock" }))
      .catch((error: unknown) => console.error("openptl: lock failed", error));
  });
}

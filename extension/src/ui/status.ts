/**
 * What shows while the vault cannot answer: application closed, locked,
 * not paired, or waiting for the pairing code.
 */
import { t } from "../lang/index.ts";
import { finishPairing, pairingCode, startPairing } from "../link/pairing.ts";
import { unlock, unlockWithLedger } from "../api/client.ts";
import { NotReady } from "../api/errors.ts";
import { $, icon } from "./dom.ts";

/** With the window open, check again whether something changed. */
const RETRY_MS = 2000;

/** Icon, kind, title and text — already translated, so build it per use. */
type Notice = [string, string, string, string];

/**
 * The state names are the application's own (`locked`, `not_paired`,
 * `waiting`, and `app_closed` from the bridge), plus `locked_unpaired`,
 * which is only a locked vault seen from an extension that has never been
 * paired.
 *
 * Built by a function and not held in a constant: a table at module level
 * would be translated before `loadPrefs()` has put the language in force.
 */
function notice(name: string): Notice | undefined {
  switch (name) {
    case "app_closed":
      return [
        "app",
        "closed",
        t("OpenPtl is closed"),
        t("Open the application on this computer to use your logins."),
      ];
    case "locked":
      return [
        "lock",
        "locked",
        t("The vault is locked"),
        t("Unlock it here or in the OpenPtl window."),
      ];
    case "locked_unpaired":
      return [
        "lock",
        "locked",
        t("The vault is locked"),
        t("On the first visit, connect this extension. Then you type the master password right here."),
      ];
    case "not_paired":
      return [
        "app",
        "empty",
        t("Connect the extension to OpenPtl"),
        t("This extension only sees your logins after you confirm it in the application."),
      ];
    case "waiting":
      return [
        "key",
        "empty",
        t("Type this code in OpenPtl"),
        t("The application window is asking. If you close this, the code stays valid."),
      ];
    default:
      return undefined;
  }
}

/** The badge in the header: its kind, and its label. */
function stateLabel(name: string): [string, string] {
  switch (name) {
    case "app_closed":
      return ["closed", t("Closed")];
    case "locked":
    case "locked_unpaired":
      return ["locked", t("Locked")];
    case "not_paired":
      return ["closed", t("Not connected")];
    case "waiting":
      return ["locked", t("Waiting")];
    case "open":
    case "no_site":
      return ["open", t("Open")];
    default:
      return ["closed", t("No connection")];
  }
}

export function showState(name: string): void {
  clearTimeout(retry);
  if (name === "open" || name === "no_site") shown = "";
  const [kind, label] = stateLabel(name);
  $("state").dataset["kind"] = kind;
  $("state").textContent = label;
  $("state").hidden = false;
  $("app-state").textContent = label;
  // The CSS shows "new" and "lock" only with the vault open.
  document.body.dataset["vault"] = name;
}

let forget: () => void = () => {};

/** `extra` is the part of the screen under the notice. */
export function showNotice([name, kind, title, text]: Notice, extra?: string): void {
  const notice = $("notice");
  icon(notice, name);
  notice.dataset["kind"] = kind;
  notice.querySelector("h2")!.textContent = title;
  notice.querySelector("p")!.textContent = text;
  for (const part of ["connect", "code", "unlock"]) $(part).hidden = part !== extra;
  notice.hidden = false;

  // Locked with a login open on screen: leave it and wipe what it showed.
  if (!$("back").hidden) ($("back") as HTMLButtonElement).click();
  forget();
  $("count").hidden = true;
}

let retry: ReturnType<typeof setTimeout> | undefined;
let shown = "";

/** Waits for the person to act in OpenPtl, without rebuilding the screen
 * they are typing into. */
async function wait(error: NotReady, again: () => void): Promise<void> {
  let state = error.state;
  const code = await pairingCode();
  if (state === "locked" && !("ledger" in error.data)) state = "locked_unpaired";
  if (state === "waiting" && !code) state = "not_paired";

  if (shown !== state + code) {
    showState(state);
    shown = state + code;
    const extra = {
      not_paired: "connect",
      locked_unpaired: "connect",
      waiting: "code",
      locked: "unlock",
    }[state];
    showNotice(notice(state)!, extra);

    if (extra === "code" && code) {
      $("code").textContent = `${code.slice(0, 3)} ${code.slice(3)}`;
    }
    if (extra === "unlock") {
      $("unlock-ledger").hidden = !error.data["ledger"];
      $("unlock-error").textContent = "";
      $("master").focus();
    }
  }
  clearTimeout(retry);
  retry = setTimeout(again, RETRY_MS);
}

/** Shows why the vault did not answer, and tries again with `again`. */
export function waitForApp(error: unknown, again: () => void): void {
  clearTimeout(retry);
  if (error instanceof NotReady && notice(error.state)) {
    wait(error, again).catch(console.error);
    return;
  }
  console.error(error);
  showState("failed");
  shown = "";
  showNotice([
    "warning",
    "error",
    t("I could not talk to OpenPtl"),
    error instanceof Error ? error.message : String(error),
  ]);
}

/** `onForget` wipes from the screen whatever came out of the vault. */
export function setForget(onForget: () => void): void {
  forget = onForget;
}

export function bindStatus(
  guard: (action: () => Promise<void>) => (event: Event) => void,
  again: () => void,
): void {
  const tryUnlock = async (action: () => Promise<string>): Promise<void> => {
    clearTimeout(retry);
    const controls = $("unlock").querySelectorAll("input, button");
    for (const control of controls) (control as HTMLInputElement).disabled = true;
    try {
      const problem = await action();
      $("unlock-error").textContent = problem;
      if (!problem) shown = "";
    } catch (error) {
      $("unlock-error").textContent = error instanceof Error ? error.message : String(error);
    }
    for (const control of controls) (control as HTMLInputElement).disabled = false;
    again();
  };

  $("connect").addEventListener(
    "click",
    guard(async () => {
      await finishPairing();
      const reply = await startPairing();
      const data = (reply.data ?? {}) as Record<string, unknown>;
      throw new NotReady(String(data["state"] ?? "not_paired"), data);
    }),
  );

  $("unlock").addEventListener("submit", (event) => {
    event.preventDefault();
    const field = $<HTMLInputElement>("master");
    const password = field.value;
    // Out of the field before anything else happens.
    field.value = "";
    if (password) void tryUnlock(() => unlock(password));
  });

  $("unlock-ledger").addEventListener("click", () => {
    $("unlock-error").textContent = t("Confirm on the Ledger.");
    void tryUnlock(unlockWithLedger);
  });
}

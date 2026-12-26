/**
 * Registering this extension with OpenPtl.
 *
 * The person makes a code in the OpenPtl window — Applications, then this
 * extension — and pastes it here. The code binds the key this extension
 * generated on first run, which never leaves the browser, to the entry they
 * named and gave permissions to.
 *
 * # Why the person goes to OpenPtl first
 *
 * Because the permissions are decided there, by them, before this extension
 * can ask for anything. An extension that could register itself and then
 * request permissions would be deciding its own reach in two steps instead
 * of one, and the window would be asking about a client it had never heard
 * of. Naming it first is also what puts a label on the row they will later
 * recognize.
 */
import { ask } from "../ask.ts";
import { $, show, text, toast } from "../dom.ts";
import { t, tArgs } from "../../lang/index.ts";

/** Wires the form. Called once, when the popup opens. */
export function bindEnrol(refresh: () => void): void {
  const form = $<HTMLFormElement>("enrol-form");
  const field = $<HTMLInputElement>("enrol-code");
  const button = form.querySelector("button")!;

  form.addEventListener("submit", (event) => {
    event.preventDefault();
    void submit(field, button, refresh);
  });
}

async function submit(
  field: HTMLInputElement,
  button: HTMLButtonElement,
  refresh: () => void,
): Promise<void> {
  const code = field.value.trim();
  if (!code) return;

  // Disabled while it is in flight: the channel carries one request at a
  // time, and a second submit would spend a code the first one is using.
  button.disabled = true;
  try {
    const answer = await ask({ type: "enrol", code });
    if (answer.type === "refused") {
      toast(t("OpenPtl is not responding. Check that it is running."), true);
      return;
    }
    report(answer.result, field, refresh);
  } finally {
    button.disabled = false;
  }
}

function report(
  result: Extract<Awaited<ReturnType<typeof ask>>, { type: "enrol" }>["result"],
  field: HTMLInputElement,
  refresh: () => void,
): void {
  switch (result.outcome) {
    case "enrolled":
      field.value = "";
      toast(tArgs("Registered with OpenPtl as {}.", result.label));
      refresh();
      return;

    case "invalid_code":
      // Invalid and already spent are one answer on purpose, in OpenPtl:
      // telling them apart would say which codes once existed. So the
      // sentence covers both, and says how to get out of it.
      toast(t("That code is not valid, or it has already been used. Make a new one in OpenPtl."), true);
      return;

    case "vault_locked":
      // Not folded into the sentence above, because retyping a correct
      // code would not help: the codes live inside the vault.
      toast(t("The OpenPtl vault is closed. Open OpenPtl and unlock it to carry on."), true);
      return;

    case "unavailable":
      toast(t("OpenPtl is not responding. Check that it is running."), true);
      show("unavailable");
  }
}

/** Puts the instructions on the screen, with the extension's own name. */
export function paintEnrol(): void {
  text(
    $("enrol-help"),
    t("In OpenPtl, open Applications, add this extension, and paste the code it gives you."),
  );
}

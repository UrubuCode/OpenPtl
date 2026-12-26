/**
 * What this extension is allowed to do, in the person's words.
 *
 * It exists because a permission the person cannot see is a permission they
 * cannot withdraw. The list here is OpenPtl's answer to `apps/me` — not a
 * copy kept on this side, which would go stale exactly when it mattered,
 * the moment they changed something in the window.
 */
import { ask } from "../ask.ts";
import { $, text } from "../dom.ts";
import { t, tArgs } from "../../lang/index.ts";
import { SCOPES } from "../../protocol/index.ts";
import type { Overview } from "../../background/messages.ts";

/** One line per permission, with what it actually reaches. */
const EXPLAINED: Record<string, string> = {
  [SCOPES.websitesList]: "See the names, users and addresses of your logins — never a password.",
  [SCOPES.websitesFill]: "Read the password of a login, to fill it in.",
  [SCOPES.vaultsList]: "See which vaults exist, by name.",
};

export function paintStatus(overview: Overview): void {
  const list = $("status-list");
  list.replaceChildren();

  if (!overview.identity) {
    text($("status-label"), t("Not registered with OpenPtl."));
    return;
  }

  text($("status-label"), tArgs("Registered as {}.", overview.identity.label));

  if (overview.identity.scopes.length === 0) {
    const none = document.createElement("p");
    none.className = "empty";
    // A registered extension with no permission is the normal state right
    // after enrolment, not a fault: the person ticks what they want.
    none.textContent = t("No permission given yet. Tick what you want in OpenPtl.");
    list.append(none);
    return;
  }

  for (const scope of overview.identity.scopes) {
    const row = document.createElement("li");
    const name = document.createElement("code");
    name.textContent = scope;
    const what = document.createElement("span");
    // A scope this extension does not know about is still shown, by id. It
    // means OpenPtl granted something a newer version uses, and hiding it
    // would be hiding a reach the person agreed to.
    what.textContent = EXPLAINED[scope] ? t(EXPLAINED[scope]) : t("Granted in OpenPtl.");
    row.append(name, what);
    list.append(row);
  }
}

/**
 * The servers released to this extension, listed so they can be seen.
 *
 * Listed and not opened: opening one is confirmed in the OpenPtl window
 * every time, whatever this extension holds, because it is the moment a
 * stored credential gets used in the person's name.
 */
export async function paintConnections(): Promise<void> {
  const box = $("status-connections");
  const answer = await ask({ type: "connections" });
  if (answer.type === "refused") {
    // Not an error worth a warning: no `connections.ssh.exec` is the
    // ordinary case for a browser extension.
    box.hidden = true;
    return;
  }
  if (answer.connections.length === 0) {
    box.hidden = true;
    return;
  }
  box.hidden = false;
  const list = box.querySelector("ul")!;
  list.replaceChildren(
    ...answer.connections.map((connection) => {
      const row = document.createElement("li");
      row.textContent = connection.name;
      return row;
    }),
  );
}

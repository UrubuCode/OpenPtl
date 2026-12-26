/**
 * Turning OpenPtl's refusal codes into the one sentence that helps.
 *
 * Every sentence here says WHERE to go, because every one of these is fixed
 * somewhere the extension cannot reach: the OpenPtl window. A refusal that
 * only says "denied" sends the person looking for a switch in the wrong
 * program, which is the failure this file exists to prevent.
 */
import { ERRORS } from "../../protocol/index.ts";
import { t, tArgs } from "../../lang/index.ts";

/**
 * @param code OpenPtl's stable error code.
 * @param scope the permission id, set only on `missing_scope`. It is in the
 * sentence because it is the only thing that tells the person which of a
 * dozen switches to tick.
 */
export function sentenceFor(code: string, scope?: string): string {
  switch (code) {
    case ERRORS.missingScope:
      return scope
        ? tArgs(
            "OpenPtl has not been given this permission: {}. Tick it in OpenPtl, on the Applications page, under this extension's Permissions.",
            scope,
          )
        : t("OpenPtl has not been given the permission this needs.");

    case ERRORS.vaultLocked:
      return t("The OpenPtl vault is closed. Open OpenPtl and unlock it to carry on.");

    case ERRORS.unauthorizedApp:
      return t("This extension is not registered with OpenPtl yet.");

    case ERRORS.waitingForPerson:
      return t("OpenPtl is waiting for you to answer in its window.");

    case ERRORS.notReady:
      return t("OpenPtl is not responding. Check that it is running.");

    case ERRORS.unknownRoute:
      return t("This version of OpenPtl does not serve that yet. Update it.");

    default:
      // Never a raw code on screen: it means nothing to the person and
      // looks like a crash. The code still reaches the console, in English.
      console.warn("openptl: unmapped refusal", code);
      return t("OpenPtl refused that.");
  }
}

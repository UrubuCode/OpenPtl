/**
 * The popup's one round trip.
 *
 * It is one call and not four because the popup has to paint immediately:
 * four sequential round trips over a named pipe, each opening its own
 * channel, is a visibly empty window. It is also the only place that turns
 * a `RouteError` into a state, so every screen reasons about the same four
 * words instead of each one catching its own exception.
 */
import { whoAmI } from "../domain/apps/index.ts";
import { loginsForAddress, hostOf } from "../domain/logins/index.ts";
import { RouteError, SCOPES } from "../protocol/index.ts";
import type { Overview } from "./messages.ts";

const EMPTY: Overview = {
  identity: null,
  state: "unavailable",
  logins: [],
  host: null,
  canFill: false,
};

/**
 * Builds the overview for `address`, the URL of the active tab.
 *
 * @param address the tab's own URL, read from `tab.url` — never from the
 * page, which could name any origin it liked.
 */
export async function overviewFor(address: string | undefined): Promise<Overview> {
  const host = address ? hostOf(address) : null;
  try {
    const identity = await whoAmI();
    const canFill = identity.scopes.includes(SCOPES.websitesFill);
    // Listing is a separate permission from filling, so a grant can be
    // short of it. Asking anyway would turn the popup into a failure
    // screen when the honest answer is "no permission for this yet".
    const logins = identity.scopes.includes(SCOPES.websitesList)
      ? await loginsForAddress(address ?? "")
      : [];
    return { identity, state: "ready", logins, host, canFill };
  } catch (error) {
    return { ...EMPTY, host, state: stateOf(error) };
  }
}

function stateOf(error: unknown): Overview["state"] {
  if (!(error instanceof RouteError)) return "unavailable";
  if (error.isLocked) return "locked";
  if (error.needsEnrolment) return "not_enrolled";
  return "unavailable";
}

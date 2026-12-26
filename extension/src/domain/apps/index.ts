/**
 * What this extension is, from OpenPtl's side.
 *
 * `GET /v1/apps/me` needs no permission — an application is always allowed
 * to ask what it may do, because refusing would only make it probe every
 * route to find out. It is how the popup can say "you have not given this
 * permission yet" instead of showing a failure after the person clicks.
 */
import { call } from "../../link/index.ts";
import { routes, type Identity } from "../../protocol/index.ts";

export async function whoAmI(): Promise<Identity> {
  return call(routes.apps.me());
}

/** Whether the grant reaches `scope`. */
export function holds(identity: Identity, scope: string): boolean {
  return identity.scopes.includes(scope);
}

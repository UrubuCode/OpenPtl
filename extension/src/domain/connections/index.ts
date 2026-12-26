/**
 * The servers released to this extension.
 *
 * Listed, and nothing more. Opening one always answers
 * `waiting_for_person`, because it is the moment a stored credential is
 * used in the person's name and the moment a visible terminal block is
 * born in the OpenPtl window — a token cannot stand in for that. The
 * popup shows the list so the person can see what this extension can
 * reach; the opening itself is not part of a browser extension's job.
 */
import { call } from "../../link/index.ts";
import { routes, type ConnectionSummary } from "../../protocol/index.ts";

export async function released(): Promise<readonly ConnectionSummary[]> {
  const { connections } = await call(routes.connections.list());
  return connections;
}

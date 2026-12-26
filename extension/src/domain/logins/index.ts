/**
 * The site logins, as this extension uses them.
 *
 * Thin on purpose: every rule that decides WHO may see a password lives in
 * OpenPtl. What is here is the order of the two calls — list, then the one
 * secret — and the fact that the secret is fetched for a single id and
 * never for a list.
 */
import { call } from "../../link/index.ts";
import { routes, type LoginSecret, type LoginSummary } from "../../protocol/index.ts";
import { hostOf, loginsFor } from "./match.ts";

export { hostOf, loginsFor } from "./match.ts";

/** Every login in the open vault, without passwords. Needs `websites.list`. */
export async function allLogins(): Promise<readonly LoginSummary[]> {
  const { logins } = await call(routes.websites.list());
  return logins;
}

/** The logins stored for the site in `address`. Empty when it is not a site. */
export async function loginsForAddress(address: string): Promise<readonly LoginSummary[]> {
  const host = hostOf(address);
  if (!host) return [];
  return loginsFor(await allLogins(), host);
}

/**
 * The user name and password of one login. Needs `websites.fill`.
 *
 * **One id per call, always.** There is no route that returns several, and
 * there must not be a helper here that loops over ids either: a loop is how
 * "fill this form" quietly becomes "read the vault", and the rate limit on
 * the OpenPtl side exists precisely because that loop is easy to write.
 */
export async function secretOf(id: string): Promise<LoginSecret> {
  return call(routes.websites.secret(id));
}
